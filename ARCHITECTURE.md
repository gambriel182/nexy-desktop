# Architecture — Nexy PC App

Based on `INSTRUCOES.md`.

## 1. Overview

An assistant with "eyes and hands" that:
- receives requests by text (text box) or voice (saying "Nexy");
- sees the screen and acts on the PC;
- shows the hand moving while working.

## 2. Components

| Component | Function | Decision |
|---|---|---|
| Keyboard shortcut | Opens text box | `ctrl + space` |
| Text box | Written request input | GUI: egui (light, nice, no purple) |
| Voice detection "Nexy" | Opens microphone waves + send button | Voice: dev's choice (see section 5) |
| Screen capture | Sees the screen (only when asked) | Windows API directly |
| PC actions | Keyboard, mouse, open files, etc. | Automation: dev's choice (see section 5) |
| AI / brain and eyes | NVIDIA API `nemotron-3.5-super-vl-120b` | Defined (see section 4) |
| AI / security decision | Optional `nemotron-3.5-decision-8b` | Defined (see section 4) |
| Emergency key | Stops everything | `ctrl + alt + space` |
| Confirmations | Before delete/send/install | UI flow (see section 5) |
| Visible hand | Animation / action in progress indicator | Hand in real time moving (e.g. going to button) |

## 3. Interaction flow

1. User presses `ctrl + space` **OR** says "Nexy".
2. Opens text box **or** microphone waves with send button.
3. The request goes to NVIDIA API (brain and eyes).
4. If the request involves a PC action, decide if it is safe (optional: decision model).
5. Ask for confirmation if delete, send or install.
6. Execute the PC action and show the hand moving in real time.
7. `ctrl + alt + space` stops everything at any time.

## 4. AI (NVIDIA API)

Endpoint: `https://integrate.api.nvidia.com/v1/chat/completions`

- Main model: `nvidia/nemotron-3.5-super-vl-120b-a12b` (brain and eyes, early access)
- Alternative: `nvidia/nemotron-3-nano-omni-30b-a3b-reasoning`
- Security decision (optional): `nvidia/nemotron-3.5-decision-8b` on `/v1/systemone` — only decides, does not converse or see images.

**Rules:**
- API key never goes to the repository (uses `.env` or environment variable).
- AI does not run free commands on the PC.
- Screen is only visible when asked.

### AI response format (actions)

The model is instructed to reply with a JSON object only:

```json
{
  "message": "Short reply for the user",
  "actions": [
    { "type": "click", "x": 123, "y": 456 },
    { "type": "key", "key": "enter" },
    { "type": "type", "text": "some text" },
    { "type": "wait", "ms": 500 },
    { "type": "delete", "target": "something" },
    { "type": "send", "target": "something" },
    { "type": "install", "package": "something" }
  ]
}
```

- `click`, `key` (enter/esc/space/tab), `type`, `wait` are executed immediately.
- `delete`, `send`, `install` are queued and require confirmation in the app
  (confirmation modal with Yes/No) before anything happens.
- If the reply is not valid JSON, it is shown to the user as plain text.

## 5. Library choices (to be confirmed/implemented)

### GUI — egui (Recommended)
Reason: light, immediate, easy to control colors (avoid purple), good for screen overlay and text box.

Alternatives: `iced`, `slint`.

### Voice — "Nexy" keyword detection + microphone waves (dev's choice)
Suggestion:
- `cpal` — real-time microphone audio capture (waves).
- `vosk` or `snowboy` — offline keyword detection "Nexy".
- Or send audio to NVIDIA API for processing.

### PC automation — keyboard and mouse (dev's choice)
Suggestion:
- `inputbot` — simple keyboard and mouse simulation.
- `windows` crate — direct Windows API (already used for screen capture).

### Confirmations
Confirmation dialog in the GUI (egui) before any delete, send or install action.

### Visible hand
Screen overlay with hand animation moving towards the target (button, text field, etc.) while the action is running.

## 6. Security

- Emergency key `ctrl + alt + space` stops everything.
- Confirmation before delete, send or install.
- Screen only visible when asked.
- AI does not run free commands.
- API key outside the repository (`.env` already in `.gitignore`).

## 7. License

GPL-3.0-or-later. See `LICENSE` file.

**Author:** gamDev

## 8. GitHub Repository

User: `gambriel182`  
Repository: `nexy-desktop`

> Git not installed on this machine. To initialize the repository, install Git and run:
> ```sh
> cd D:\Projetos\NexyDive\nexy-desktop
> git init
> git add -A
> git commit -m "Initialize Nexy PC app project (Rust)"
> ```
