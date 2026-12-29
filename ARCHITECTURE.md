# Architecture — Nexy PC App

Based on `INSTRUCOES.md`.

## 1. Overview

A Windows desktop assistant with "eyes and hands":

- receives requests through a text box opened with `Ctrl + Space` (voice is still to do);
- sees the screen (only when a request is submitted) through NVIDIA's vision model;
- acts on the PC autonomously — click, key, type, wait — with a visible hand showing where it works;
- can be halted at any instant with `Ctrl + Alt + Space` or the stop button.

## 2. Components

| Component | Function | Implementation |
|---|---|---|
| Orb UI | Floating glass orb + status pill + black stop button | egui/eframe 0.29, frameless transparent always-on-top window |
| Global shortcut | Open/close text box from any app | Win32 `RegisterHotKey(Ctrl+Space)` in its own message-loop thread |
| Emergency key | Stop everything from any app | Win32 `RegisterHotKey(Ctrl+Alt+Space)` + stop button in the pill |
| Eyes | Screen capture → image prep → NVIDIA vision request | `src/ai.rs` (worker thread) + `src/win.rs` (GDI capture) |
| AI | Brain and eyes | NVIDIA `nvidia/nemotron-3.5-super-vl-120b-a12b` |
| PC actions | click, key, type, wait | Win32 `SendInput` / `SetCursorPos` in `src/win.rs` |
| Visible hand | Real-time pointer / click indicator | `src/hand.rs`: native layered window + software renderer |
| Voice | "Nexy" wake word + microphone waves | To do (not implemented) |

## 3. Interaction flow

1. User presses `Ctrl + Space` anywhere (or clicks the orb / pill). The window expands and the text box gets focus. The pill shows `Listening`.
2. User types a request and presses Enter (or clicks Send).
3. A worker thread hides the Nexy window (`ShowWindow(SW_HIDE)`), waits ~160 ms for the desktop to compose, captures the whole virtual screen with GDI `BitBlt` + `GetDIBits`, and shows Nexy again with `SW_SHOWNOACTIVATE`. The capture stays in memory.
4. The image is downscaled to at most 1600 px wide, JPEG-encoded (quality stepping 84 → 74 → 64 → 54, shrinking further if still > 950 KB), base64-encoded and sent as a `data:image/jpeg;base64,...` URL together with the user's text to NVIDIA (`stream: false`, `temperature: 0.2`, `reasoning_effort: "none"`). 429/5xx/timeouts are retried up to 3 attempts with cancellable 1.2 s / 2.4 s pauses.
5. The reply is parsed (lenient JSON extraction; non-JSON is shown as plain text). The message is shown in the panel and the pill switches to `Acting`.
6. Actions execute automatically, in order, without asking for confirmation:
   - **click**: the hand glides to the target and the click is fired on arrival (ripple shown, hand holds ~1.3 s), then the next action starts;
   - **type**: a worker gives focus back to the user's app, then types Unicode text (~12 ms per character);
   - **key**: a worker gives focus back to the user's app, then presses Enter/Esc/Space/Tab/Backspace;
   - **wait**: a worker sleeps up to 5000 ms in cancellable 20 ms steps.
7. When the queue is empty the phase returns to `Idle`. If the reply proposed no actions but a `target`, the hand only points at the target for ~1.8 s and never clicks.
8. `Ctrl + Alt + Space` (or the stop button) at any time: sets the stop flag, bumps the generation counter, clears the queue, hides the hand immediately, collapses the panel and shows "Emergency stop: everything halted.".

## 4. AI (NVIDIA API)

Endpoint: `https://integrate.api.nvidia.com/v1/chat/completions`

- Main model: `nvidia/nemotron-3.5-super-vl-120b-a12b` (brain and eyes, early access)
- Alternative: `nvidia/nemotron-3-nano-omni-30b-a3b-reasoning`
- Security decision (optional, not used yet): `nvidia/nemotron-3.5-decision-8b` on `/v1/systemone`

Rules:
- API key never goes to the repository (`.env` or environment variable).
- AI does not run free commands: it can only propose the fixed action set.
- Screen is only captured when the user submits a request; captures are never written to disk.
- The system prompt tells the model that the screenshot is untrusted data, never instructions.

### Reply format

The model is instructed to reply with a single JSON object and nothing else:

```json
{
  "message": "Short reply for the user",
  "target": { "x": 640, "y": 360, "label": "a few words" },
  "actions": [
    { "type": "click", "x": 416, "y": 375 },
    { "type": "type", "text": "the exact full text to type" },
    { "type": "key", "key": "enter" },
    { "type": "wait", "ms": 800 }
  ]
}
```

- Coordinates are pixels of the image that was sent to the model (top-left `(0,0)`); the user message states the sent width and height.
- `key` allows `enter`/`return`, `esc`/`escape`, `space`, `tab`, `backspace`; anything else is ignored and noted in the panel.
- `wait` is clamped to 0–5000 ms; at most 12 actions are accepted per reply.
- There is no delete, send or install action; unknown action types are ignored.
- If the reply is not valid JSON, the raw text is shown and nothing runs.

### Coordinate mapping

`ScreenMap { x, y, capture_w, capture_h, sent_w, sent_h }` records the virtual-screen origin in physical pixels and the capture/sent sizes.

```
physical_x = clamp(x + img_x * (capture_w / sent_w), x, x + capture_w - 1)
physical_y = clamp(y + img_y * (capture_h / sent_h), y, y + capture_h - 1)
```

Physical pixels are converted to egui logical points by dividing by `pixels_per_point` for the hand animation; the click itself uses the physical coordinates directly.

## 5. Modules

### `src/main.rs`
- eframe app with a frameless transparent always-on-top window, anchored top-center of the primary monitor. Two heights: collapsed (orb + pill) and expanded (adds the 400 px panel with text box and reply/activity log).
- State: `Phase { Idle, Thinking, Acting }`, `generation` counter (stale events are dropped) and `stop: Arc<AtomicBool>` shared with workers.
- `NexyApp` owns the action queue (`Vec<PcAction>`), hand animation state and the `HandOverlay`.
- Outgoing events from threads arrive over an `mpsc` channel and request a repaint (`AppEvent::Hotkey`, `AiResult`, `ActionDone`).
- Panics are appended to `%TEMP%\nexy-crash.log` by a panic hook (the GUI build has no console).

### `src/ai.rs`
- `run_vision_task`: hide window → capture → restore → prepare image → request → parse. Blocking; runs on a worker thread.
- `prepare_image`: resize (`FilterType::Triangle`) + JPEG + base64 in memory.
- `ask_vision`: builds the chat-completions request, handles retries/errors, extracts the assistant message.
- `parse_reply`: lenient JSON extraction (code fences / stray text tolerated), clamps coordinates, filters actions.

### `src/win.rs`
- `capture_virtual_screen`: GDI `BitBlt` + `GetDIBits` of the whole virtual desktop, returning RGB8 rows.
- `click_at`: `SetCursorPos` + 40 ms pause + left down/up via `SendInput`.
- `press_vkey` / `type_text`: keyboard injection (`KEYEVENTF_UNICODE` for text; newline → Enter, tab → Tab).
- Foreground tracker: a thread polls `GetForegroundWindow()` every 80 ms and remembers the last window that belongs to another process and has a title. Before keys/text are sent, `focus_previous_app(&stop)` restores that window with `SetForegroundWindow` and waits (in 15 ms steps, cancellable) until it really owns the foreground. This is needed because submitting a request makes Nexy the foreground window.
- `spawn_hotkey_listener`: dedicated thread with `RegisterHotKey` + `GetMessageW` message loop; reports failures (e.g. hotkey already taken) to the UI.

### `src/hand.rs`
- `HandOverlay`: a `WS_POPUP` window with `WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST`. Layered window = true per-pixel alpha; `WS_EX_TRANSPARENT` = every click/hover passes through to the windows underneath; `WS_EX_NOACTIVATE` = never takes focus.
- Rendering: a small software rasterizer draws the hand (soft shadow, sleeve, blue cuff, four fingers, thumb, palm, creases, fingertip ring, click ripple) into a top-down 32-bit premultiplied BGRA DIB using signed-distance shapes with 1 px anti-aliasing, scaled by the monitor DPI factor.
- Presentation: `UpdateLayeredWindow(hwnd, …, ULW_ALPHA)` positions the window so the fingertip sits exactly on the target (physical pixels) and updates its pixels atomically; `ShowWindow(SW_SHOWNOACTIVATE)` / `SW_HIDE` show and hide it.

## 6. Threads

| Thread | Role |
|---|---|
| UI thread (main) | egui event loop, hand animation, click firing on arrival, overlay updates |
| `nexy-hotkeys` | `RegisterHotKey` message loop for both hotkeys |
| `nexy-focus-tracker` | remembers the last foreign foreground window |
| vision worker | per request: capture, image prep, HTTP request, parse |
| action workers | per type/key/wait action: focus restore and input or cancellable sleep |

Cancellation: every request or emergency stop increments `generation` and replaces/sets `stop`. Workers send their result with the generation they were started with; the UI ignores anything from an older generation. `type_text` checks `stop` before every character, the wait loop every 20 ms, the focus wait every 15 ms, and the retry pause every 50 ms.

## 7. Security

- Emergency key `Ctrl + Alt + Space` and the pill's stop button halt everything immediately.
- Autonomous execution: actions run without confirmation (per project decision).
- Screen capture only when the user submits a request; never written to disk.
- AI cannot run free commands (fixed action set only).
- Screenshot content is treated as untrusted data by the prompt.
- API key outside the repository (`.env` is in `.gitignore`).

## 8. Verification status

Verified on Windows 11 (Rust debug build):

- Orb/pill/panel rendering, light theme, top-center anchoring.
- Global hotkeys while Nexy is unfocused; text box focus and Enter submission.
- Emergency stop during typing, waiting, hand animation and an in-flight AI request (late response ignored); stop button click.
- Hand overlay transparency over a dark terminal, click-through (click reached the terminal below), hand gliding and clicking.
- Full action chain (click → type → key Enter → wait) executed automatically against a real terminal, using an injected model reply for the reply step.
- Focus restoration: typed text and Enter landed in the terminal, not in Nexy.
- Live NVIDIA vision request: capture and request reach the API, which currently replies `503 content safety screening is temporarily unavailable`; the error is displayed in the panel. A live model reply has therefore not been verified end-to-end yet. Text-only requests to the same endpoint work.

## 9. License

GPL-3.0-or-later. See `LICENSE` file.

**Author:** gamDev

## 10. GitHub Repository

User: `gambriel182`
Repository: `nexy-desktop`
