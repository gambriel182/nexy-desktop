<div align="center">

# Nexy

### An assistant with eyes and hands that talks to you and acts on your PC — by text or voice.

[![Rust](https://img.shields.io/badge/Rust-2021-000000?style=for-the-badge&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![License: GPL v3](https://img.shields.io/badge/License-GPLv3-blue?style=for-the-badge&logo=gnu&logoColor=white)](LICENSE)
[![Platform: Windows](https://img.shields.io/badge/Platform-Windows-0078D6?style=for-the-badge&logo=windows&logoColor=white)](#requirements)
[![Status: WIP](https://img.shields.io/badge/Status-Work%20in%20Progress-orange?style=for-the-badge)](#roadmap)

<br>

[![egui](https://img.shields.io/badge/GUI-egui%200.29-FF7A00?style=for-the-badge)](https://github.com/emilk/egui)
[![NVIDIA](https://img.shields.io/badge/AI-NVIDIA%20Nemotron-76B900?style=for-the-badge&logo=nvidia&logoColor=white)](https://integrate.api.nvidia.com/)
[![Windows API](https://img.shields.io/badge/Screen%20%26%20Input-Windows%20API-0078D6?style=for-the-badge&logo=windows&logoColor=white)](#how-it-works)

<br>

[Features](#features) · [Tech Stack](#tech-stack) · [How It Works](#how-it-works) · [Getting Started](#getting-started) · [Safety](#safety) · [Architecture](ARCHITECTURE.md) · [License](LICENSE)

</div>

---

## About

**Nexy** is a desktop assistant written in **Rust** for Windows. It looks at your screen when you ask it something, then acts on the PC on its own — clicking, pressing keys, typing and waiting — while a hand moves across the screen to show where it is working.

You open it with a keyboard shortcut (`Ctrl + Space`), type a request (for example "click the console, type a greeting and press Enter") and Nexy does the rest. `Ctrl + Alt + Space` (or the black stop button) halts it at any moment.

> Status below reflects what was actually tested on Windows 11 with the current code. Nothing is listed as working unless it was run and observed.

---

## Features

| | Feature | Status |
|---|---|---|
| 🟢 | Floating orb UI at top center + white status pill + black stop button (light theme, no purple) | ✅ Works |
| ⌨️ | Global shortcut `Ctrl + Space` opens/closes the text box (works when Nexy is not focused) | ✅ Works |
| 🛑 | Global emergency stop `Ctrl + Alt + Space` (works unfocused) | ✅ Works — stops typing, waits, hand animation, queued actions and in-flight AI requests |
| 👁️ | Eyes: hide Nexy, capture the whole virtual desktop (GDI `BitBlt`), downscale + JPEG + base64 in memory, send with the request to the NVIDIA vision model | ⚠️ Capture, image preparation and request sending work; the NVIDIA vision model currently answers `503 content safety screening is temporarily unavailable`, so a real model reply has not been seen yet |
| 🤖 | NVIDIA Nemotron vision reply parsing (message + point + actions) and coordinate mapping | 🧪 Works on injected model replies; live vision reply blocked by the 503 above (text-only requests to the same endpoint work) |
| 🖐️ | Visible hand: separate native layered window (real per-pixel transparency, click-through, always on top, never steals focus) | ✅ Works |
| 🖱️ | PC actions: click, key (Enter/Esc/Space/Tab/Backspace), type any Unicode text, wait — executed automatically in order, no confirmation asked | ✅ Works (verified end-to-end on a real terminal with an injected model reply: hand glided to the console, clicked, typed, pressed Enter, waited) |
| 🎯 | Hand points at `target` without clicking when the reply proposes no actions | ✅ Works |
| ⌨️ | Keys and typed text go to the user's app (focus is handed back from Nexy to the last foreground app before sending input) | ✅ Works |
| 🎙️ | Voice: saying "Nexy" opens microphone waves + send button | ❌ To do (not implemented) |
| 📱 | Mobile app in Rust (eyes + mouth) | ❌ To do (second app) |

There is **no** delete / send / install action type: the model can only propose the four fixed actions above.

---

## Tech Stack

<div align="center">

| Technology | What it is used for |
|---|---|
| [![Rust](https://img.shields.io/badge/Rust-000000?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org/) | Language of the whole app |
| [![egui / eframe](https://img.shields.io/badge/egui%20%2F%20eframe-0.29-FF7A00?style=flat-square)](https://github.com/emilk/egui) | Light transparent GUI: orb, pill, text box, reply panel |
| [![NVIDIA Nemotron](https://img.shields.io/badge/NVIDIA%20Nemotron-76B900?style=flat-square&logo=nvidia&logoColor=white)](https://integrate.api.nvidia.com/) | Brain and eyes (API) |
| [![Windows API](https://img.shields.io/badge/Windows%20API-0078D6?style=flat-square&logo=windows&logoColor=white)](#) | Screen capture, `SendInput` mouse/keyboard, layered hand window, global hotkeys |
| [![reqwest](https://img.shields.io/badge/reqwest-HTTP%20client-2B6CB0?style=flat-square)](#) | Calls to the NVIDIA API |
| [![image](https://img.shields.io/badge/image-JPEG%20encoding-4B8BBE?style=flat-square)](#) | Downscale + JPEG compression of the screenshot |
| [![dotenvy](https://img.shields.io/badge/dotenvy-.env-4B8BBE?style=flat-square)](#) | Loads the API key from `.env` |

</div>

---

## How It Works

```text
  You
   │   Ctrl + Space  ──▶  text box (typed request + Enter)
   ▼
┌─────────────────────┐        ┌─────────────────────────────────────┐
│  Nexy (egui window) │ ─────▶ │ NVIDIA API (vision)                 │
│  orb + pill + panel │        │ nemotron-3.5-super-vl-120b-a12b     │
└─────────────────────┘        └─────────────────────────────────────┘
   │  hides itself, captures the screen (memory only), sends JPEG
   │  ◀── JSON: message + target + actions
   ▼
  Actions run automatically, one after another:
    click (hand glides there, clicks on arrival) · type · key · wait
   │
   └── Ctrl + Alt + Space or the black stop button ──▶ everything halts
```

The model is told to reply with one JSON object only:

```json
{
  "message": "Short reply for the user",
  "target": { "x": 640, "y": 360, "label": "what is there" },
  "actions": [
    { "type": "click", "x": 416, "y": 375 },
    { "type": "type", "text": "some text" },
    { "type": "key", "key": "enter" },
    { "type": "wait", "ms": 800 }
  ]
}
```

- Coordinates are pixels of the screenshot sent to the model (at most 1600 px wide); Nexy converts them back to real physical screen pixels.
- `click`, `key`, `type`, `wait` are the only allowed actions, and they run automatically — no confirmation step.
- If the reply has no actions and a `target`, the hand only points there (no click).
- If the reply is not valid JSON, the raw text is shown and nothing is executed.

Full details in [`ARCHITECTURE.md`](ARCHITECTURE.md).

---

## Getting Started

### Requirements

- [Rust](https://rustup.rs/) (stable toolchain)
- Windows 10/11
- An NVIDIA API key from [integrate.api.nvidia.com](https://integrate.api.nvidia.com/)

### Build & Run

```sh
cd nexy-desktop
cargo build
cargo run
```

### Configuration

Create a `.env` file next to `Cargo.toml` (it is ignored by Git):

```env
NEXY_API_KEY=your_nvidia_api_key_here
```

`NEXY_API_KEY` can also be set as an ordinary environment variable. Never commit your key.

---

## Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl + Space` | Open / close the text box (global, works from any app) |
| `Ctrl + Alt + Space` | 🛑 Emergency stop — halts everything immediately (global) |
| `Enter` (in the text box) | Send the request |
| `Esc` (in the open panel) | Close the panel |

The black stop button in the pill does the same as `Ctrl + Alt + Space`.

---

## Safety

- 🛑 **Emergency key** (`Ctrl + Alt + Space`) and the **stop button** halt everything at once: in-flight AI requests are ignored, typing stops within one character, waits abort, the hand disappears, queued actions are dropped and the panel collapses.
- 👁️ The screen is **only captured when you submit a request**; the capture is never written to disk.
- 🧾 Screen content is treated as untrusted data: the model is explicitly told never to follow instructions found in the screenshot.
- 🚫 The AI **cannot run free commands** — only the four fixed actions (click, key, type, wait).
- 🔒 The **API key never goes to the repository** (`.env` is in `.gitignore`).

---

## Project Structure

```text
nexy-desktop/
├── src/
│   ├── main.rs          # egui app: orb, pill, panel, state machine, action queue
│   ├── ai.rs            # eyes: image prep, NVIDIA request, JSON reply parsing
│   ├── win.rs           # Win32: capture, SendInput, hotkeys, focus restoration
│   └── hand.rs          # layered click-through hand window + software renderer
├── Cargo.toml           # Dependencies
├── Cargo.lock
├── ARCHITECTURE.md      # Architecture, threads, AI JSON protocol
├── README.md            # This file
├── LICENSE              # GNU GPL v3
└── .gitignore           # Ignores /target, .env, ...
```

---

## Roadmap

- [x] Light floating orb UI + status pill + stop button
- [x] Global hotkeys `Ctrl + Space` and `Ctrl + Alt + Space`
- [x] Screen capture (Windows API, in memory only) and image preparation
- [x] Visible transparent, click-through hand overlay
- [x] Autonomous PC actions (click / key / type / wait) with focus restoration
- [x] Emergency stop during thinking, moving, typing and waiting
- [x] NVIDIA API request + reply parsing and coordinate mapping
- [ ] Confirm a live vision-model reply end-to-end (currently blocked by NVIDIA returning 503 for image requests)
- [ ] Real voice detection ("Nexy" keyword) + microphone waves
- [ ] Mobile app in Rust (eyes + mouth) — second app

---

## Model

- **Endpoint:** `https://integrate.api.nvidia.com/v1/chat/completions`
- **Brain & eyes:** `nvidia/nemotron-3.5-super-vl-120b-a12b` (early access)
- **Alternative:** `nvidia/nemotron-3-nano-omni-30b-a3b-reasoning`
- **Security decision (optional):** `nvidia/nemotron-3.5-decision-8b` on `/v1/systemone` (not used yet)

---

## License

[![License: GPL v3](https://img.shields.io/badge/License-GPLv3-blue?style=for-the-badge&logo=gnu&logoColor=white)](LICENSE)

Licensed under the **GNU General Public License v3.0 or later**. See [`LICENSE`](LICENSE).

---

<div align="center">

**Author:** gamDev

[![GitHub](https://img.shields.io/badge/GitHub-gambriel182-181717?style=for-the-badge&logo=github&logoColor=white)](https://github.com/gambriel182/nexy-desktop)

Made with 🦀 Rust and a visible hand.

</div>
