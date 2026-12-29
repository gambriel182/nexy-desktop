# Nexy — PC App (Rust)

An assistant with "eyes and hands" that converses and acts on the PC, by text or voice.

## Project rules (INSTRUCOES.md)

- Do not invent features. What is not here, ask before doing.
- First app to do: PC app in Rust.
- Second app (after): mobile app in Rust, with eyes and mouth.
- AI: NVIDIA API (`https://integrate.api.nvidia.com/v1/chat/completions`).
  - Brain and eyes: `nvidia/nemotron-3.5-super-vl-120b-a12b` (early access).
  - Alternative: `nvidia/nemotron-3-nano-omni-30b-a3b-reasoning`.
  - Optional, security decision: `nvidia/nemotron-3.5-decision-8b` (`/v1/systemone`).
- Security:
  - Emergency key stops everything.
  - Ask confirmation before delete, send or install.
  - Screen only visible when asked.
  - AI does not run free commands.
  - API key never goes to the repository.
- Repository: GitHub, GPL-3.0 or later.

## How to start

```sh
cd nexy-desktop
cargo build
cargo run
```

> ⚠️ The NVIDIA API key must never be committed. Create a `.env` file (already in `.gitignore`) with:
> ```
> NEXY_API_KEY=your_key_here
> ```

## Architecture decisions (see ARCHITECTURE.md)

- Shortcut to open text box: `ctrl + space`
- Emergency key: `ctrl + alt + space`
- GUI: egui (light, nice, no purple)
- Voice: "Nexy" detection + microphone waves (cpal)
- Screen capture: direct Windows API (windows crate)
- PC automation: inputbot
- Visible hand: real-time animation on screen

## License

GPL-3.0-or-later. See the `LICENSE` file.

**Author:** gamDev  
**Repository:** https://github.com/gambriel182/nexy-desktop
