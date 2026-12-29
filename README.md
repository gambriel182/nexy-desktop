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
[![cpal](https://img.shields.io/badge/Audio-cpal-6E4C13?style=for-the-badge)](#roadmap)

<br>

[Features](#features) · [Tech Stack](#tech-stack) · [How It Works](#how-it-works) · [Getting Started](#getting-started) · [Safety](#safety) · [Architecture](ARCHITECTURE.md) · [License](LICENSE)

</div>

---

## About

**Nexy** is a desktop assistant written in **Rust** for Windows. It sees the screen, takes actions on the PC, and shows a hand moving in real time while it works.

You can talk to it in two ways:

- **Keyboard shortcut** → opens a text box
- **Say "Nexy"** → opens the microphone waves with a send button (text-simulation panel available for testing)

> Built from the project rules (no invented features, safety first).

---

## Features

| | Feature | Status |
|---|---|---|
| ⌨️ | Global-style shortcut `Ctrl + Space` to open the text box | ✅ Works (window focused) |
| 🎙️ | Voice keyword "Nexy" + microphone waves | 🧪 Text-simulation panel available |
| 👁️ | Screen capture via Windows API (`BitBlt`) | ✅ Captures (pixels API ready) |
| 🤖 | NVIDIA Nemotron AI connection | ✅ Works |
| 🖐️ | Visible hand animation moving to targets | ✅ Works |
| 🖱️ | PC actions: click, keys, type, wait | ✅ Works |
| 🛑 | Emergency key `Ctrl + Alt + Space` stops everything | ✅ Works |
| ✅ | Confirmation before delete / send / install | ✅ Works |
| 🔒 | API key never stored in the repository | ✅ Works |

---

## Tech Stack

<div align="center">

| Technology | What it is used for |
|---|---|
| [![Rust](https://img.shields.io/badge/Rust-000000?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org/) | Language of the whole app |
| [![egui / eframe](https://img.shields.io/badge/egui%20%2F%20eframe-0.29-FF7A00?style=flat-square)](https://github.com/emilk/egui) | Light GUI, text box, overlay, visible hand |
| [![NVIDIA Nemotron](https://img.shields.io/badge/NVIDIA%20Nemotron-76B900?style=flat-square&logo=nvidia&logoColor=white)](https://integrate.api.nvidia.com/) | Brain and eyes (API) |
| [![Windows API](https://img.shields.io/badge/Windows%20API-0078D6?style=flat-square&logo=windows&logoColor=white)](#) | Screen capture and keyboard/mouse input |
| [![reqwest](https://img.shields.io/badge/reqwest-HTTP%20client-2B6CB0?style=flat-square)](#) | Calls to the NVIDIA API |
| [![cpal](https://img.shields.io/badge/cpal-Audio-6E4C13?style=flat-square)](#) | Microphone capture (voice) |
| [![dotenvy](https://img.shields.io/badge/dotenvy-.env-4B8BBE?style=flat-square)](#) | Loads the API key from `.env` |

</div>

---

## How It Works

```text
  User
   │   Ctrl + Space  ──▶  text box
   │   "Nexy"        ──▶  microphone waves (text test panel)
   ▼
┌──────────────┐      ┌──────────────────────────┐
│   Nexy app   │ ───▶ │ NVIDIA API               │
│  (egui GUI)  │      │ nemotron-3.5-super-vl    │
└──────────────┘      └──────────────────────────┘
       │                         │
       │   JSON: message + actions
       ▼
┌───────────────────────────────────────────────┐
│  Safe actions → executed immediately          │
│    click · key · type · wait                  │
│                                               │
│  Dangerous actions → confirmation modal       │
│    delete · send · install                    │
└───────────────────────────────────────────────┘
```

The AI is instructed to reply only with a JSON object:

```json
{
  "message": "Short reply for the user",
  "actions": [
    { "type": "click", "x": 123, "y": 456 },
    { "type": "key", "key": "enter" },
    { "type": "type", "text": "some text" },
    { "type": "wait", "ms": 500 },
    { "type": "delete", "target": "something" }
  ]
}
```

- `click`, `key`, `type`, `wait` → **executed immediately**
- `delete`, `send`, `install` → **queued for confirmation** (Yes/No modal)

Full details in [`ARCHITECTURE.md`](ARCHITECTURE.md).

---

## Getting Started

### Requirements

- [Rust](https://rustup.rs/) (stable toolchain)
- Windows 10/11
- An NVIDIA API key

### Build & Run

```sh
cd nexy-desktop
cargo build
cargo run
```

### Configuration

Create a `.env` file next to `Cargo.toml` (it is already ignored by Git):

```env
NEXY_API_KEY=your_nvidia_api_key_here
```

> ⚠️ **Never** commit your API key. The `.env` file is in `.gitignore`.

---

## Keyboard Shortcuts

| Shortcut | Action |
|---|---|
| `Ctrl + Space` | Open / close the text box |
| `Ctrl + Alt + Space` | 🛑 Emergency stop — stops everything |

> For now the shortcuts work while the Nexy window is focused. Global system-wide hotkeys are on the [roadmap](#roadmap).

---

## Safety

- 🛑 **Emergency key** (`Ctrl + Alt + Space`) stops everything.
- ✅ **Confirmation** is asked before **deleting**, **sending** or **installing**.
- 👁️ The screen is **only seen when asked**.
- 🚫 The AI **does not run free commands** — only the fixed action set above.
- 🔒 The **API key never goes to the repository**.

---

## Project Structure

```text
nexy-desktop/
├── src/
│   └── main.rs          # egui app, AI connection, PC actions, visible hand
├── Cargo.toml           # Dependencies
├── Cargo.lock
├── ARCHITECTURE.md      # Architecture, decisions, AI JSON protocol
├── README.md            # This file
├── LICENSE              # GNU GPL v3
└── .gitignore           # Ignores /target, .env, ...
```

---

## Roadmap

- [x] egui window + text box + shortcuts
- [x] NVIDIA API connection
- [x] Visible hand animation
- [x] Screen capture (Windows API)
- [x] PC actions (click / key / type / wait)
- [x] Confirmations for dangerous actions
- [x] AI JSON responses wired to PC actions
- [ ] Real voice detection ("Nexy" keyword) + microphone waves (`cpal`)
- [ ] Send screen image to the vision model
- [ ] System-wide global hotkeys
- [ ] Mobile app in Rust (eyes + mouth) — second app

---

## Model

- **Endpoint:** `https://integrate.api.nvidia.com/v1/chat/completions`
- **Brain & eyes:** `nvidia/nemotron-3.5-super-vl-120b-a12b` (early access)
- **Alternative:** `nvidia/nemotron-3-nano-omni-30b-a3b-reasoning`
- **Security decision (optional):** `nvidia/nemotron-3.5-decision-8b` on `/v1/systemone`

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
