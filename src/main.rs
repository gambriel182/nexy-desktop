use eframe::egui;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use std::time::Instant;

const API_URL: &str = "https://integrate.api.nvidia.com/v1/chat/completions";
const MODEL: &str = "nvidia/nemotron-3.5-super-vl-120b-a12b";

/// AI-requested PC actions are disabled for now (eyes/emergency phase).
/// Do not enable until the hands phase is approved.
const AI_ACTIONS_ENABLED: bool = false;

#[derive(Serialize)]
struct NvidiaRequest {
    model: String,
    messages: Vec<NvidiaMessage>,
    temperature: f32,
    max_tokens: usize,
    stream: bool,
}

#[derive(Serialize, Deserialize, Clone)]
struct NvidiaMessage {
    role: String,
    content: String,
}

#[derive(Deserialize, Default)]
struct NvidiaResponse {
    choices: Vec<NvidiaChoice>,
}

#[derive(Deserialize)]
struct NvidiaChoice {
    message: NvidiaMessage,
}

// ---------------------------------------------------------------------------
// Structured AI response (the model replies with message + action list)
// ---------------------------------------------------------------------------

#[derive(Deserialize, Debug, Clone)]
struct AiResponse {
    #[serde(default)]
    message: String,
    #[serde(default)]
    actions: Vec<AiAction>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(tag = "type", rename_all = "lowercase")]
enum AiAction {
    Click { x: i32, y: i32 },
    Key { key: String },
    Type { text: String },
    Wait { ms: u64 },
    Delete { target: String },
    Send { target: String },
    Install { package: String },
}

impl AiAction {
    fn is_dangerous(&self) -> bool {
        matches!(
            self,
            AiAction::Delete { .. } | AiAction::Send { .. } | AiAction::Install { .. }
        )
    }

    fn describe(&self) -> String {
        match self {
            AiAction::Click { x, y } => format!("Click at ({}, {})", x, y),
            AiAction::Key { key } => format!("Press key: {}", key),
            AiAction::Type { text } => format!("Type: {}", text),
            AiAction::Wait { ms } => format!("Wait {} ms", ms),
            AiAction::Delete { target } => format!("Delete: {}", target),
            AiAction::Send { target } => format!("Send: {}", target),
            AiAction::Install { package } => format!("Install: {}", package),
        }
    }
}

/// Extract a JSON object from the model's raw text (may be wrapped in ```json ... ```).
fn extract_json(raw: &str) -> String {
    if let Some(start) = raw.find("```json") {
        let rest = &raw[start + 7..];
        if let Some(end) = rest.find("```") {
            return rest[..end].trim().to_string();
        }
    }
    if let Some(start) = raw.find("```") {
        let rest = &raw[start + 3..];
        if let Some(end) = rest.find("```") {
            let body = rest[..end].trim();
            if body.starts_with('{') {
                return body.to_string();
            }
        }
    }
    if let Some(start) = raw.find('{') {
        if let Some(end) = raw.rfind('}') {
            if end > start {
                return raw[start..=end].to_string();
            }
        }
    }
    raw.trim().to_string()
}

#[derive(Default, Clone, PartialEq, Debug)]
enum AppState {
    #[default]
    Idle,
    ListeningVoice,
    Typing,
    Thinking,
    Acting,
    Confirming,
}

struct ScreenCapture {
    width: u32,
    height: u32,
    captured_at: Instant,
}

struct NexyApp {
    state: AppState,
    input_text: String,
    voice_test_text: String,
    click_coords: String,
    type_text: String,
    output_text: String,
    api_key: Option<String>,
    http_client: Client,
    hand_x: f32,
    hand_y: f32,
    hand_target_x: f32,
    hand_target_y: f32,
    hand_moving: bool,
    confirmation_prompt: Option<String>,
    pending_confirmation: Option<AiAction>,
    pending_actions: Vec<AiAction>,
    screen_captured: Option<ScreenCapture>,
    show_voice_panel: bool,
}

impl NexyApp {
    fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        let http_client = Client::new();
        // Load .env (if present) and also accept the variable from the environment.
        let _ = dotenvy::dotenv();
        let api_key = std::env::var("NEXY_API_KEY")
            .ok()
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty() && k != "PASTE_YOUR_NVIDIA_API_KEY_HERE");

        Self {
            state: AppState::Idle,
            input_text: String::new(),
            voice_test_text: String::new(),
            click_coords: String::new(),
            type_text: String::new(),
            output_text: String::new(),
            api_key,
            http_client,
            hand_x: 100.0,
            hand_y: 100.0,
            hand_target_x: 100.0,
            hand_target_y: 100.0,
            hand_moving: false,
            confirmation_prompt: None,
            pending_confirmation: None,
            pending_actions: Vec::new(),
            screen_captured: None,
            show_voice_panel: false,
        }
    }

    /// Send a prompt to the AI (shared by the text box and the voice test panel).
    fn submit_prompt(&mut self, prompt: String) {
        let prompt = prompt.trim().to_string();
        if prompt.is_empty() {
            return;
        }
        self.output_text = "Thinking...".to_string();
        self.state = AppState::Thinking;
        self.send_to_nvidia(prompt);
    }

    /// Emergency stop (Ctrl + Alt + Space or the red button).
    fn emergency_stop(&mut self) {
        self.state = AppState::Idle;
        self.hand_moving = false;
        self.confirmation_prompt = None;
        self.output_text = "Emergency: everything stopped.".to_string();
    }

    fn send_to_nvidia(&mut self, prompt: String) {
        let api_key = match self.api_key.clone() {
            Some(k) => k,
            None => {
                self.output_text = "Error: NEXY_API_KEY not configured. Create a .env file or set the environment variable.".to_string();
                self.state = AppState::Idle;
                return;
            }
        };

        let system_prompt = r#"You are Nexy, a PC assistant with eyes and hands. Reply in English.
You do not run free commands on the PC. You only return a JSON object, with no extra text, in this exact format:
{"message": "short reply for the user", "actions": [ ... ]}
Available actions:
- {"type": "click", "x": 123, "y": 456}
- {"type": "key", "key": "enter"}  (allowed keys: enter, esc, space, tab)
- {"type": "type", "text": "some text"}
- {"type": "wait", "ms": 500}
- {"type": "delete", "target": "something"}  (requires user confirmation)
- {"type": "send", "target": "something"}  (requires user confirmation)
- {"type": "install", "package": "something"}  (requires user confirmation)
If no action is needed, use "actions": [].
Never claim you did something you did not do. For delete, send or install, emit the action and the app will ask the user for confirmation."#;

        let request = NvidiaRequest {
            model: MODEL.to_string(),
            messages: vec![
                NvidiaMessage {
                    role: "system".to_string(),
                    content: system_prompt.to_string(),
                },
                NvidiaMessage {
                    role: "user".to_string(),
                    content: prompt,
                },
            ],
            temperature: 0.7,
            max_tokens: 1024,
            stream: false,
        };

        match self.http_client
            .post(API_URL)
            .bearer_auth(&api_key)
            .json(&request)
            .send()
        {
            Ok(resp) => {
                if resp.status().is_success() {
                    let parsed: NvidiaResponse = resp.json().unwrap_or_default();
                    if let Some(choice) = parsed.choices.first() {
                        let content = choice.message.content.clone();
                        self.handle_ai_response(&content);
                    }
                } else {
                    self.output_text = format!("NVIDIA API error: {}", resp.status());
                }
            }
            Err(e) => {
                self.output_text = format!("Error contacting NVIDIA API: {}", e);
            }
        }

        if self.state != AppState::Confirming && self.state != AppState::Acting {
            self.state = AppState::Idle;
        }
    }

    /// Parse the AI reply as JSON (message + actions) and execute the safe actions.
    fn handle_ai_response(&mut self, raw: &str) {
        let json = extract_json(raw);
        match serde_json::from_str::<AiResponse>(&json) {
            Ok(parsed) => {
                self.output_text = if parsed.message.trim().is_empty() {
                    "(no message)".to_string()
                } else {
                    parsed.message.clone()
                };

                // Point 1: AI actions are disabled. Nothing is executed or queued.
                if !AI_ACTIONS_ENABLED {
                    self.pending_actions.clear();
                    self.pending_confirmation = None;
                    if !parsed.actions.is_empty() {
                        self.output_text.push_str(&format!(
                            "\n[AI actions disabled: {} action(s) ignored]",
                            parsed.actions.len()
                        ));
                    }
                    return;
                }

                let mut danger: Vec<AiAction> = Vec::new();
                for action in parsed.actions {
                    if action.is_dangerous() {
                        danger.push(action);
                    } else {
                        self.execute_action(&action);
                    }
                }

                if !danger.is_empty() {
                    self.pending_actions = danger;
                    self.ask_next_pending();
                }
            }
            Err(_) => {
                // Model did not return JSON: keep the plain text reply.
                self.output_text = raw.to_string();
            }
        }
    }

    /// Execute one non-dangerous action on the PC.
    fn execute_action(&mut self, action: &AiAction) {
        match action {
            AiAction::Click { x, y } => {
                unsafe {
                    click_mouse(*x, *y);
                }
                self.output_text.push_str(&format!("\n{} (done)", action.describe()));
                self.move_hand_towards(*x as f32, *y as f32);
            }
            AiAction::Key { key } => {
                let name = key.to_lowercase();
                unsafe {
                    match name.as_str() {
                        "enter" => press_key(0x0D),
                        "esc" | "escape" => press_key(0x1B),
                        "space" => press_key(0x20),
                        "tab" => press_key(0x09),
                        _ => {
                            self.output_text.push_str(&format!("\nUnknown key: {}", key));
                            return;
                        }
                    }
                }
                self.output_text.push_str(&format!("\n{} (done)", action.describe()));
            }
            AiAction::Type { text } => {
                unsafe {
                    type_string(text);
                }
                self.output_text.push_str(&format!("\n{} (done)", action.describe()));
            }
            AiAction::Wait { ms } => {
                std::thread::sleep(std::time::Duration::from_millis((*ms).min(5000)));
                self.output_text.push_str(&format!("\n{} (done)", action.describe()));
            }
            AiAction::Delete { .. } | AiAction::Send { .. } | AiAction::Install { .. } => {
                // Dangerous actions are queued for confirmation, not executed here.
                self.pending_actions.push(action.clone());
            }
        }
    }

    /// Show the confirmation modal for the next dangerous action in the queue.
    fn ask_next_pending(&mut self) {
        if let Some(action) = self.pending_actions.first().cloned() {
            self.confirmation_prompt = Some(format!("{}?", action.describe()));
            self.pending_confirmation = Some(action);
            self.state = AppState::Confirming;
        } else {
            self.pending_confirmation = None;
            self.confirmation_prompt = None;
            self.state = AppState::Idle;
        }
    }

    fn capture_screen(&mut self) {
        match unsafe { capture_screen_windows() } {
            Some(sc) => {
                self.screen_captured = Some(sc);
                self.output_text = "Screen captured successfully.".to_string();
            }
            None => {
                self.output_text = "Failed to capture screen.".to_string();
            }
        }
        self.state = AppState::Idle;
    }

    fn move_hand_towards(&mut self, target_x: f32, target_y: f32) {
        self.hand_target_x = target_x;
        self.hand_target_y = target_y;
        self.hand_moving = true;
        self.state = AppState::Acting;
    }

    fn update_hand(&mut self) {
        if self.hand_moving {
            let dx = self.hand_target_x - self.hand_x;
            let dy = self.hand_target_y - self.hand_y;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist < 2.0 {
                self.hand_x = self.hand_target_x;
                self.hand_y = self.hand_target_y;
                self.hand_moving = false;
                if self.state == AppState::Acting {
                    self.state = AppState::Idle;
                }
            } else {
                let step: f32 = 5.0;
                self.hand_x += dx.signum() * step.min(dist);
                self.hand_y += dy.signum() * step.min(dist);
            }
        }
    }

    fn perform_pc_action(&mut self, action_type: &str, detail: &str) {
        match action_type {
            "click" => {
                if let Some((x, y)) = detail.split_once(',') {
                    if let (Ok(x), Ok(y)) = (x.trim().parse::<i32>(), y.trim().parse::<i32>()) {
                        unsafe {
                            click_mouse(x, y);
                        }
                        self.output_text = format!("Clicked at ({}, {})", x, y);
                        self.move_hand_towards(x as f32, y as f32);
                    } else {
                        self.output_text = format!("Invalid coordinates: {}", detail);
                    }
                } else {
                    self.output_text = format!("Click needs coordinates 'x,y': {}", detail);
                }
            }
            "key" => {
                unsafe {
                    match detail {
                        "enter" => press_key(0x0D),
                        "esc" => press_key(0x1B),
                        "space" => press_key(0x20),
                        "tab" => press_key(0x09),
                        _ => {
                            self.output_text = format!("Unknown key: {}", detail);
                            return;
                        }
                    }
                }
                self.output_text = format!("Pressed key: {}", detail);
            }
            "type" => {
                unsafe {
                    type_string(detail);
                }
                self.output_text = format!("Typed: {}", detail);
            }
            _ => {
                self.output_text = format!("Unknown action type: {}", action_type);
            }
        }
        self.state = AppState::Idle;
    }

    fn request_confirmation(&mut self, prompt: String) {
        // Manual confirmation button (from the UI, not from the AI).
        self.confirmation_prompt = Some(prompt);
        self.pending_confirmation = None;
        self.state = AppState::Confirming;
    }

    fn confirm_action(&mut self, accepted: bool) {
        if let Some(prompt) = self.confirmation_prompt.take() {
            if let Some(action) = self.pending_confirmation.take() {
                // Consume the head of the queue.
                if !self.pending_actions.is_empty() {
                    self.pending_actions.remove(0);
                }
                if accepted {
                    self.output_text = format!("Confirmed: {}", action.describe());
                    if let AiAction::Click { x, y } = action {
                        unsafe {
                            click_mouse(x, y);
                        }
                    }
                } else {
                    self.output_text = format!("Cancelled: {}", action.describe());
                }
                // Continue with the next dangerous action, if any.
                self.ask_next_pending();
            } else {
                // Manual confirmation flow.
                if accepted {
                    self.output_text = format!("Confirmed: {}", prompt);
                    self.state = AppState::Acting;
                    self.move_hand_towards(400.0, 300.0);
                } else {
                    self.output_text = format!("Cancelled: {}", prompt);
                    self.state = AppState::Idle;
                }
            }
        }
    }
}

unsafe fn click_mouse(x: i32, y: i32) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT,
    };
    use windows::Win32::UI::WindowsAndMessaging::SetCursorPos;

    let _ = SetCursorPos(x, y);

    let inputs = [
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: windows::Win32::UI::Input::KeyboardAndMouse::INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: 0,
                    dwFlags: MOUSEEVENTF_LEFTDOWN,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: windows::Win32::UI::Input::KeyboardAndMouse::INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: 0,
                    dwFlags: MOUSEEVENTF_LEFTUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
    ];
    SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
}

unsafe fn press_key(vkey: u16) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
        VIRTUAL_KEY,
    };

    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: windows::Win32::UI::Input::KeyboardAndMouse::INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(vkey),
                    wScan: 0,
                    dwFlags: KEYBD_EVENT_FLAGS(0),
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: windows::Win32::UI::Input::KeyboardAndMouse::INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(vkey),
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
    ];
    SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
}

unsafe fn type_string(text: &str) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
        VIRTUAL_KEY,
    };

    for ch in text.chars() {
        let vkey = char_to_vkey(ch);
        if vkey == 0 {
            continue;
        }
        let inputs = [
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: windows::Win32::UI::Input::KeyboardAndMouse::INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(vkey),
                        wScan: 0,
                        dwFlags: KEYBD_EVENT_FLAGS(0),
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: windows::Win32::UI::Input::KeyboardAndMouse::INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(vkey),
                        wScan: 0,
                        dwFlags: KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
        ];
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
}

fn char_to_vkey(ch: char) -> u16 {
    match ch {
        'a'..='z' => ch as u16 - 32,
        'A'..='Z' => ch as u16,
        '0'..='9' => ch as u16,
        ' ' => 0x20,
        '\n' => 0x0D,
        '\t' => 0x09,
        '.' => 0xBE,
        ',' => 0xBC,
        _ => 0,
    }
}

unsafe fn capture_screen_windows() -> Option<ScreenCapture> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
        GetDeviceCaps, ReleaseDC, SelectObject, SRCCOPY, HORZRES, VERTRES,
    };

    let hdc_screen = GetDC(HWND::default());
    if hdc_screen.is_invalid() {
        return None;
    }

    let width = GetDeviceCaps(hdc_screen, HORZRES);
    let height = GetDeviceCaps(hdc_screen, VERTRES);

    if width <= 0 || height <= 0 {
        ReleaseDC(HWND::default(), hdc_screen);
        return None;
    }

    let hdc_mem = CreateCompatibleDC(hdc_screen);
    let hbitmap = CreateCompatibleBitmap(hdc_screen, width, height);

    if hbitmap.is_invalid() {
        DeleteDC(hdc_mem);
        ReleaseDC(HWND::default(), hdc_screen);
        return None;
    }

    let _old = SelectObject(hdc_mem, hbitmap);
    let success = BitBlt(hdc_mem, 0, 0, width, height, hdc_screen, 0, 0, SRCCOPY);

    SelectObject(hdc_mem, _old);
    DeleteObject(hbitmap);
    DeleteDC(hdc_mem);
    ReleaseDC(HWND::default(), hdc_screen);

    if success.is_ok() {
        Some(ScreenCapture {
            width: width as u32,
            height: height as u32,
            captured_at: Instant::now(),
        })
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Light "floating" theme (no purple)
// ---------------------------------------------------------------------------

mod palette {
    use eframe::egui::Color32;

    pub const CARD: Color32 = Color32::from_rgb(250, 252, 255);
    pub const BORDER: Color32 = Color32::from_rgb(214, 224, 236);
    pub const BORDER_SOFT: Color32 = Color32::from_rgb(228, 235, 243);
    pub const TEXT: Color32 = Color32::from_rgb(26, 36, 48);
    pub const MUTED: Color32 = Color32::from_rgb(108, 122, 140);
    pub const ACCENT: Color32 = Color32::from_rgb(43, 125, 233);
    pub const ACCENT_DARK: Color32 = Color32::from_rgb(28, 95, 190);
    pub const ACCENT_SOFT: Color32 = Color32::from_rgb(226, 238, 255);
    pub const SOFT: Color32 = Color32::from_rgb(240, 244, 249);
    pub const SOFT_HOVER: Color32 = Color32::from_rgb(232, 238, 246);
    pub const SOFT_ACTIVE: Color32 = Color32::from_rgb(220, 229, 240);
    pub const PANEL: Color32 = Color32::from_rgb(244, 248, 253);
    pub const GREEN: Color32 = Color32::from_rgb(34, 150, 100);
    pub const AMBER: Color32 = Color32::from_rgb(196, 126, 22);
    pub const TEAL: Color32 = Color32::from_rgb(18, 140, 150);
    pub const ORANGE: Color32 = Color32::from_rgb(214, 92, 44);
    pub const RED: Color32 = Color32::from_rgb(196, 56, 56);
    pub const DANGER_BG: Color32 = Color32::from_rgb(255, 240, 240);
    pub const DANGER_HOVER: Color32 = Color32::from_rgb(255, 226, 226);
    pub const DANGER_BORDER: Color32 = Color32::from_rgb(244, 196, 196);
    pub const SKIN: Color32 = Color32::from_rgb(255, 207, 168);
    pub const SKIN_LINE: Color32 = Color32::from_rgb(212, 146, 102);
}

fn pill_button(ui: &mut egui::Ui, label: &str, active: bool) -> bool {
    let (base, hover, text_color, stroke_color) = if active {
        (
            palette::ACCENT_SOFT,
            egui::Color32::from_rgb(214, 231, 255),
            palette::ACCENT_DARK,
            palette::ACCENT,
        )
    } else {
        (palette::SOFT, palette::SOFT_HOVER, palette::TEXT, palette::BORDER)
    };
    ui.scope(|ui| {
        let w = &mut ui.style_mut().visuals.widgets;
        let stroke = egui::Stroke::new(1.0_f32, stroke_color);
        w.inactive.bg_fill = base;
        w.inactive.weak_bg_fill = base;
        w.inactive.bg_stroke = stroke;
        w.hovered.bg_fill = hover;
        w.hovered.weak_bg_fill = hover;
        w.hovered.bg_stroke = stroke;
        w.active.bg_fill = hover;
        w.active.weak_bg_fill = hover;
        w.active.bg_stroke = stroke;
        ui.add(
            egui::Button::new(egui::RichText::new(label).size(12.5).color(text_color))
                .rounding(egui::Rounding::same(12.0))
                .min_size(egui::vec2(0.0, 30.0)),
        )
    })
    .inner
    .clicked()
}

fn accent_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> egui::Response {
    let (base, hover) = if enabled {
        (palette::ACCENT, egui::Color32::from_rgb(32, 108, 214))
    } else {
        (
            egui::Color32::from_rgb(198, 212, 230),
            egui::Color32::from_rgb(198, 212, 230),
        )
    };
    let text_color = egui::Color32::WHITE;
    ui.scope(|ui| {
        let w = &mut ui.style_mut().visuals.widgets;
        w.inactive.bg_fill = base;
        w.inactive.weak_bg_fill = base;
        w.inactive.bg_stroke = egui::Stroke::NONE;
        w.inactive.fg_stroke = egui::Stroke::new(1.0_f32, text_color);
        w.hovered.bg_fill = hover;
        w.hovered.weak_bg_fill = hover;
        w.hovered.bg_stroke = egui::Stroke::NONE;
        w.hovered.fg_stroke = egui::Stroke::new(1.0_f32, text_color);
        w.active.bg_fill = hover;
        w.active.weak_bg_fill = hover;
        w.active.bg_stroke = egui::Stroke::NONE;
        w.active.fg_stroke = egui::Stroke::new(1.0_f32, text_color);
        w.open.bg_fill = base;
        w.open.weak_bg_fill = base;
        w.open.bg_stroke = egui::Stroke::NONE;
        w.open.fg_stroke = egui::Stroke::new(1.0_f32, text_color);
        ui.add_enabled(
            enabled,
            egui::Button::new(
                egui::RichText::new(label)
                    .size(13.0)
                    .strong()
                    .color(text_color),
            )
            .rounding(egui::Rounding::same(12.0))
            .min_size(egui::vec2(0.0, 32.0)),
        )
    })
    .inner
}

fn danger_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.scope(|ui| {
        let w = &mut ui.style_mut().visuals.widgets;
        let stroke = egui::Stroke::new(1.0_f32, palette::DANGER_BORDER);
        w.inactive.bg_fill = palette::DANGER_BG;
        w.inactive.weak_bg_fill = palette::DANGER_BG;
        w.inactive.bg_stroke = stroke;
        w.hovered.bg_fill = palette::DANGER_HOVER;
        w.hovered.weak_bg_fill = palette::DANGER_HOVER;
        w.hovered.bg_stroke = egui::Stroke::new(1.0_f32, palette::RED);
        w.active.bg_fill = palette::DANGER_HOVER;
        w.active.weak_bg_fill = palette::DANGER_HOVER;
        w.active.bg_stroke = stroke;
        ui.add(
            egui::Button::new(egui::RichText::new(label).size(12.0).color(palette::RED))
                .rounding(egui::Rounding::same(12.0))
                .min_size(egui::vec2(0.0, 28.0)),
        )
    })
    .inner
}

fn icon_button(ui: &mut egui::Ui, glyph: &str) -> bool {
    ui.scope(|ui| {
        let w = &mut ui.style_mut().visuals.widgets;
        w.inactive.bg_fill = palette::SOFT;
        w.inactive.weak_bg_fill = palette::SOFT;
        w.inactive.bg_stroke = egui::Stroke::NONE;
        w.hovered.bg_fill = palette::DANGER_BG;
        w.hovered.weak_bg_fill = palette::DANGER_BG;
        w.hovered.bg_stroke = egui::Stroke::NONE;
        w.active.bg_fill = palette::DANGER_BORDER;
        w.active.weak_bg_fill = palette::DANGER_BORDER;
        w.active.bg_stroke = egui::Stroke::NONE;
        ui.add(
            egui::Button::new(
                egui::RichText::new(glyph)
                    .size(15.0)
                    .color(palette::MUTED),
            )
            .rounding(egui::Rounding::same(9.0))
            .min_size(egui::vec2(26.0, 26.0)),
        )
    })
    .inner
    .clicked()
}

fn small_input(ui: &mut egui::Ui, value: &mut String, hint: &str, width: f32) -> egui::Response {
    ui.add(
        egui::TextEdit::singleline(value)
            .hint_text(egui::RichText::new(hint).color(palette::MUTED))
            .desired_width(width)
            .margin(egui::Margin::symmetric(8.0, 5.0)),
    )
}

fn state_pill(ui: &mut egui::Ui, state: &AppState) {
    let (label, color) = match state {
        AppState::Idle => ("Ready", palette::GREEN),
        AppState::ListeningVoice => ("Listening", palette::ACCENT),
        AppState::Typing => ("Typing", palette::ACCENT),
        AppState::Thinking => ("Thinking...", palette::AMBER),
        AppState::Acting => ("Acting", palette::TEAL),
        AppState::Confirming => ("Confirm?", palette::ORANGE),
    };
    let bg = egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 24);
    egui::Frame::none()
        .fill(bg)
        .rounding(egui::Rounding::same(10.0))
        .inner_margin(egui::Margin::symmetric(8.0, 3.0))
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new(label)
                    .size(11.0)
                    .strong()
                    .color(color),
            );
        });
}

fn paint_hand(painter: &egui::Painter, pos: egui::Pos2, moving: bool) {
    if moving {
        painter.circle_filled(
            pos,
            19.0,
            egui::Color32::from_rgba_unmultiplied(43, 125, 233, 34),
        );
    }
    // Fingers (index, middle, ring, pinky)
    let fingers = [
        (-5.2_f32, 10.0_f32, -7.0_f32),
        (-1.8, 12.5, -9.0),
        (1.7, 11.5, -8.0),
        (5.1, 9.0, -6.0),
    ];
    for (dx, h, top_dy) in fingers {
        let r = egui::Rect::from_min_size(
            pos + egui::vec2(dx - 1.6, top_dy - 1.0),
            egui::vec2(3.2, h),
        );
        painter.rect_filled(r, egui::Rounding::same(1.6), palette::SKIN);
        painter.rect_stroke(
            r,
            egui::Rounding::same(1.6),
            egui::Stroke::new(1.0_f32, palette::SKIN_LINE),
        );
    }
    // Thumb
    let thumb = egui::Rect::from_center_size(pos + egui::vec2(-8.5, 4.0), egui::vec2(4.5, 8.0));
    painter.rect_filled(thumb, egui::Rounding::same(2.2), palette::SKIN);
    painter.rect_stroke(
        thumb,
        egui::Rounding::same(2.2),
        egui::Stroke::new(1.0_f32, palette::SKIN_LINE),
    );
    // Palm
    let palm = egui::Rect::from_center_size(pos + egui::vec2(0.0, 5.0), egui::vec2(15.0, 13.0));
    painter.rect_filled(palm, egui::Rounding::same(5.0), palette::SKIN);
    painter.rect_stroke(
        palm,
        egui::Rounding::same(5.0),
        egui::Stroke::new(1.0_f32, palette::SKIN_LINE),
    );
}

fn hand_stage(
    ui: &mut egui::Ui,
    hand_x: f32,
    hand_y: f32,
    target_x: f32,
    target_y: f32,
    moving: bool,
) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), 84.0),
        egui::Sense::hover(),
    );
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, egui::Rounding::same(16.0), palette::PANEL);
    painter.rect_stroke(
        rect,
        egui::Rounding::same(16.0),
        egui::Stroke::new(1.0_f32, palette::BORDER_SOFT),
    );

    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let map = |x: f32, y: f32| -> egui::Pos2 {
        let nx = (x / 1920.0).clamp(0.0, 1.0);
        let ny = (y / 1080.0).clamp(0.0, 1.0);
        egui::pos2(
            lerp(rect.left() + 26.0, rect.right() - 26.0, nx),
            lerp(rect.top() + 20.0, rect.bottom() - 20.0, ny),
        )
    };

    // Subtle dot grid (a mini map of the screen)
    let cols = 13;
    let rows = 4;
    for cx in 0..cols {
        for cy in 0..rows {
            let p = egui::pos2(
                lerp(
                    rect.left() + 20.0,
                    rect.right() - 20.0,
                    cx as f32 / (cols - 1) as f32,
                ),
                lerp(
                    rect.top() + 16.0,
                    rect.bottom() - 16.0,
                    cy as f32 / (rows - 1) as f32,
                ),
            );
            painter.circle_filled(p, 1.2, egui::Color32::from_rgb(205, 218, 232));
        }
    }

    if moving {
        let target = map(target_x, target_y);
        painter.circle_stroke(target, 9.0, egui::Stroke::new(1.5_f32, palette::ACCENT));
        painter.circle_filled(target, 2.5, palette::ACCENT);
    }
    let pos = map(hand_x, hand_y);
    paint_hand(&painter, pos, moving);
}

impl eframe::App for NexyApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // Transparent around the rounded card (floating window).
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.update_hand();

        let mut request_input_focus = false;

        if ctx.input(|i| i.modifiers.ctrl && i.modifiers.alt && i.key_pressed(egui::Key::Space)) {
            self.emergency_stop();
        } else if ctx.input(|i| {
            i.modifiers.ctrl && !i.modifiers.alt && i.key_pressed(egui::Key::Space)
        }) {
            match self.state {
                AppState::Idle => {
                    self.state = AppState::Typing;
                    request_input_focus = true;
                }
                AppState::Typing => self.state = AppState::Idle,
                _ => {}
            }
        }

        // ----- Light style, no purple -----
        let mut style = (*ctx.style()).clone();
        style.visuals = egui::Visuals::light();
        style.visuals.override_text_color = Some(palette::TEXT);
        style.visuals.panel_fill = egui::Color32::TRANSPARENT;
        style.visuals.window_fill = palette::CARD;
        style.visuals.window_stroke = egui::Stroke::new(1.0_f32, palette::BORDER);
        style.visuals.window_rounding = egui::Rounding::same(18.0);
        style.visuals.menu_rounding = egui::Rounding::same(12.0);
        style.visuals.window_shadow = egui::Shadow {
            offset: egui::vec2(0.0, 10.0),
            blur: 30.0,
            spread: 0.0,
            color: egui::Color32::from_black_alpha(40),
        };
        style.visuals.extreme_bg_color = egui::Color32::from_rgb(243, 247, 252);
        style.visuals.faint_bg_color = palette::PANEL;
        style.visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, palette::BORDER_SOFT);
        style.visuals.widgets.inactive.bg_fill = palette::SOFT;
        style.visuals.widgets.inactive.weak_bg_fill = palette::SOFT;
        style.visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, palette::BORDER);
        style.visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, palette::TEXT);
        style.visuals.widgets.hovered.bg_fill = palette::SOFT_HOVER;
        style.visuals.widgets.hovered.weak_bg_fill = palette::SOFT_HOVER;
        style.visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, palette::BORDER);
        style.visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0_f32, palette::TEXT);
        style.visuals.widgets.active.bg_fill = palette::SOFT_ACTIVE;
        style.visuals.widgets.active.weak_bg_fill = palette::SOFT_ACTIVE;
        style.visuals.widgets.active.bg_stroke = egui::Stroke::new(1.0_f32, palette::ACCENT);
        style.visuals.widgets.active.fg_stroke = egui::Stroke::new(1.0_f32, palette::TEXT);
        style.visuals.widgets.open.bg_fill = palette::SOFT;
        style.visuals.widgets.open.weak_bg_fill = palette::SOFT;
        style.visuals.selection.bg_fill = egui::Color32::from_rgb(205, 226, 252);
        style.visuals.selection.stroke = egui::Stroke::new(1.0_f32, palette::ACCENT_DARK);
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.interact_size.y = 28.0;
        ctx.set_style(style);

        // ----- Confirmation modal -----
        if self.state == AppState::Confirming {
            if let Some(prompt) = self.confirmation_prompt.clone() {
                egui::Window::new("Confirm action")
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                    .default_width(300.0)
                    .show(ctx, |ui| {
                        ui.add_space(2.0);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&prompt)
                                    .size(14.0)
                                    .color(palette::TEXT),
                            )
                            .wrap(),
                        );
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            if accent_button(ui, "Yes", true).clicked() {
                                self.confirm_action(true);
                            }
                            if pill_button(ui, "No", false) {
                                self.confirm_action(false);
                            }
                        });
                    });
            }
        }

        // ----- Floating card -----
        egui::CentralPanel::default()
            .frame(egui::Frame::none().inner_margin(egui::Margin::same(14.0)))
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(palette::CARD)
                    .rounding(egui::Rounding::same(22.0))
                    .stroke(egui::Stroke::new(1.0_f32, palette::BORDER))
                    .shadow(egui::Shadow {
                        offset: egui::vec2(0.0, 8.0),
                        blur: 26.0,
                        spread: 0.0,
                        color: egui::Color32::from_black_alpha(44),
                    })
                    .inner_margin(egui::Margin::same(18.0))
                    .show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                // Header (draggable, except the close button)
                                let header_rect = ui
                                    .horizontal(|ui| {
                                        let (dot, _) = ui.allocate_exact_size(
                                            egui::vec2(28.0, 28.0),
                                            egui::Sense::hover(),
                                        );
                                        let c = dot.center();
                                        ui.painter().circle_filled(c, 13.0, palette::ACCENT);
                                        ui.painter().circle_filled(
                                            c + egui::vec2(3.5, -3.0),
                                            4.0,
                                            egui::Color32::from_rgb(120, 185, 255),
                                        );
                                        ui.painter().circle_filled(c, 4.0, egui::Color32::WHITE);
                                        ui.add_space(2.0);
                                        ui.label(
                                            egui::RichText::new("Nexy")
                                                .size(18.0)
                                                .strong()
                                                .color(palette::TEXT),
                                        );
                                        state_pill(ui, &self.state);
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if icon_button(ui, "Ã—") {
                                                    ctx.send_viewport_cmd(
                                                        egui::ViewportCommand::Close,
                                                    );
                                                }
                                            },
                                        );
                                    })
                                    .response
                                    .rect;
                                let drag_rect = egui::Rect::from_min_max(
                                    header_rect.min,
                                    egui::pos2(
                                        (header_rect.max.x - 40.0).max(header_rect.min.x),
                                        header_rect.max.y,
                                    ),
                                );
                                let drag = ui.interact(
                                    drag_rect,
                                    egui::Id::new("nexy_header_drag"),
                                    egui::Sense::click_and_drag(),
                                );
                                if drag.drag_started() {
                                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                                }

                                ui.add_space(2.0);

                                if self.api_key.is_none() {
                                    egui::Frame::none()
                                        .fill(egui::Color32::from_rgb(255, 246, 232))
                                        .stroke(egui::Stroke::new(
                                            1.0_f32,
                                            egui::Color32::from_rgb(250, 219, 170),
                                        ))
                                        .rounding(egui::Rounding::same(12.0))
                                        .inner_margin(egui::Margin::symmetric(12.0, 8.0))
                                        .show(ui, |ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(
                                                        "NEXY_API_KEY is missing. Add it to nexy-desktop/.env and restart.",
                                                    )
                                                    .size(12.0)
                                                    .color(egui::Color32::from_rgb(156, 96, 20)),
                                                )
                                                .wrap(),
                                            );
                                        });
                                    ui.add_space(2.0);
                                }

                                // Prompt input
                                let input_active = self.state == AppState::Typing;
                                egui::Frame::none()
                                    .fill(palette::SOFT)
                                    .stroke(egui::Stroke::new(
                                        1.0_f32,
                                        if input_active {
                                            palette::ACCENT
                                        } else {
                                            palette::BORDER
                                        },
                                    ))
                                    .rounding(egui::Rounding::same(14.0))
                                    .inner_margin(egui::Margin::symmetric(12.0, 7.0))
                                    .show(ui, |ui| {
                                        let send_enabled = !self.input_text.trim().is_empty();
                                        let mut send_clicked = false;
                                        let mut enter_pressed = false;
                                        ui.horizontal(|ui| {
                                            let button_w = 62.0;
                                            let resp = ui.add(
                                                egui::TextEdit::singleline(&mut self.input_text)
                                                    .id(egui::Id::new("nexy_input"))
                                                    .hint_text(
                                                        egui::RichText::new(
                                                            "Ask Nexy anything...",
                                                        )
                                                        .color(palette::MUTED),
                                                    )
                                                    .desired_width(
                                                        (ui.available_width() - button_w - 6.0)
                                                            .max(80.0),
                                                    )
                                                    .frame(false)
                                                    .margin(egui::Margin::symmetric(2.0, 6.0)),
                                            );
                                            if request_input_focus {
                                                resp.request_focus();
                                            }
                                            if resp.lost_focus()
                                                && ui.input(|i| {
                                                    i.key_pressed(egui::Key::Enter)
                                                })
                                            {
                                                enter_pressed = true;
                                            }
                                            send_clicked =
                                                accent_button(ui, "Send", send_enabled).clicked();
                                        });
                                        if send_clicked || enter_pressed {
                                            let prompt = self.input_text.trim().to_string();
                                            if !prompt.is_empty() {
                                                self.input_text.clear();
                                                self.submit_prompt(prompt);
                                            }
                                        }
                                    });

                                ui.add_space(2.0);
                                ui.label(
                                    egui::RichText::new(
                                        "Ctrl + Space focus  Â·  Ctrl + Alt + Space emergency",
                                    )
                                    .size(10.5)
                                    .color(palette::MUTED),
                                );
                                ui.add_space(2.0);

                                // Response bubble
                                ui.label(
                                    egui::RichText::new("RESPONSE")
                                        .size(10.5)
                                        .strong()
                                        .color(palette::MUTED),
                                );
                                egui::Frame::none()
                                    .fill(palette::PANEL)
                                    .stroke(egui::Stroke::new(1.0_f32, palette::BORDER_SOFT))
                                    .rounding(egui::Rounding::same(16.0))
                                    .inner_margin(egui::Margin::same(12.0))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.set_min_height(56.0);
                                        egui::ScrollArea::vertical()
                                            .max_height(150.0)
                                            .auto_shrink([false, true])
                                            .show(ui, |ui| {
                                                if self.output_text.trim().is_empty() {
                                                    ui.label(
                                                        egui::RichText::new(
                                                            "Nexy's reply will appear here.",
                                                        )
                                                        .size(13.0)
                                                        .italics()
                                                        .color(palette::MUTED),
                                                    );
                                                } else {
                                                    ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(&self.output_text)
                                                                .size(13.5)
                                                                .color(palette::TEXT),
                                                        )
                                                        .wrap(),
                                                    );
                                                }
                                            });
                                    });

                                ui.add_space(2.0);

                                // Quick actions
                                ui.horizontal_wrapped(|ui| {
                                    if pill_button(ui, "Capture screen", false) {
                                        self.capture_screen();
                                    }
                                    if pill_button(ui, "Voice test", self.show_voice_panel) {
                                        self.show_voice_panel = !self.show_voice_panel;
                                    }
                                    if pill_button(ui, "Hand: button", false) {
                                        self.move_hand_towards(400.0, 300.0);
                                    }
                                    if pill_button(ui, "Hand: home", false) {
                                        self.move_hand_towards(100.0, 100.0);
                                    }
                                });
                                if let Some(sc) = &self.screen_captured {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "Screen captured: {}x{} ({:.1}s ago, not saved to disk)",
                                            sc.width,
                                            sc.height,
                                            sc.captured_at.elapsed().as_secs_f32()
                                        ))
                                        .size(11.0)
                                        .color(palette::MUTED),
                                    );
                                }

                                // Voice test panel (type to simulate speaking)
                                if self.show_voice_panel
                                    || self.state == AppState::ListeningVoice
                                {
                                    ui.add_space(2.0);
                                    egui::Frame::none()
                                        .fill(egui::Color32::from_rgb(246, 250, 254))
                                        .stroke(egui::Stroke::new(1.0_f32, palette::BORDER_SOFT))
                                        .rounding(egui::Rounding::same(14.0))
                                        .inner_margin(egui::Margin::same(12.0))
                                        .show(ui, |ui| {
                                            ui.label(
                                                egui::RichText::new(
                                                    "Voice test (type to simulate)",
                                                )
                                                .size(12.0)
                                                .strong()
                                                .color(palette::TEXT),
                                            );
                                            let resp = ui.add(
                                                egui::TextEdit::singleline(
                                                    &mut self.voice_test_text,
                                                )
                                                .hint_text(
                                                    egui::RichText::new(
                                                        "What you would say...",
                                                    )
                                                    .color(palette::MUTED),
                                                )
                                                .desired_width(f32::INFINITY)
                                                .margin(egui::Margin::symmetric(10.0, 6.0)),
                                            );
                                            let enter = resp.lost_focus()
                                                && ui.input(|i| {
                                                    i.key_pressed(egui::Key::Enter)
                                                });
                                            let can_send =
                                                !self.voice_test_text.trim().is_empty();
                                            let mut send = false;
                                            ui.horizontal(|ui| {
                                                send = accent_button(
                                                    ui,
                                                    "Send as voice",
                                                    can_send,
                                                )
                                                .clicked();
                                                if pill_button(ui, "Hide", false) {
                                                    self.show_voice_panel = false;
                                                }
                                            });
                                            if enter || send {
                                                let prompt =
                                                    self.voice_test_text.trim().to_string();
                                                if !prompt.is_empty() {
                                                    self.voice_test_text.clear();
                                                    self.submit_prompt(prompt);
                                                }
                                            }
                                        });
                                }

                                // Visible hand (mini map + animated hand)
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new("Visible hand")
                                            .size(12.5)
                                            .strong()
                                            .color(palette::TEXT),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            let status = if self.hand_moving {
                                                "moving..."
                                            } else {
                                                "idle"
                                            };
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "({:.0}, {:.0})  {status}",
                                                    self.hand_x, self.hand_y
                                                ))
                                                .size(11.0)
                                                .color(if self.hand_moving {
                                                    palette::ACCENT_DARK
                                                } else {
                                                    palette::MUTED
                                                }),
                                            );
                                        },
                                    );
                                });
                                hand_stage(
                                    ui,
                                    self.hand_x,
                                    self.hand_y,
                                    self.hand_target_x,
                                    self.hand_target_y,
                                    self.hand_moving,
                                );

                                // Manual controls (kept out of the way)
                                ui.add_space(2.0);
                                egui::CollapsingHeader::new(
                                    egui::RichText::new("Manual controls (testing)")
                                        .size(12.5)
                                        .color(palette::MUTED),
                                )
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new("Click at x,y:")
                                                .size(12.5)
                                                .color(palette::TEXT),
                                        );
                                        small_input(ui, &mut self.click_coords, "x,y", 96.0);
                                        if pill_button(ui, "Click", false) {
                                            let coords = self.click_coords.trim().to_string();
                                            self.perform_pc_action("click", &coords);
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        if pill_button(ui, "Key: Enter", false) {
                                            self.perform_pc_action("key", "enter");
                                        }
                                        if pill_button(ui, "Key: Esc", false) {
                                            self.perform_pc_action("key", "esc");
                                        }
                                        if pill_button(ui, "Key: Space", false) {
                                            self.perform_pc_action("key", "space");
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new("Type text:")
                                                .size(12.5)
                                                .color(palette::TEXT),
                                        );
                                        small_input(ui, &mut self.type_text, "text to type", 130.0);
                                        if pill_button(ui, "Type", false) {
                                            let t = self.type_text.trim().to_string();
                                            if !t.is_empty() {
                                                self.perform_pc_action("type", &t);
                                                self.type_text.clear();
                                            }
                                        }
                                    });
                                    ui.label(
                                        egui::RichText::new(
                                            "Dangerous actions (require confirmation):",
                                        )
                                        .size(11.0)
                                        .color(palette::MUTED),
                                    );
                                    ui.horizontal_wrapped(|ui| {
                                        if danger_button(ui, "Delete file example.txt").clicked() {
                                            self.request_confirmation(
                                                "Delete file example.txt?".to_string(),
                                            );
                                        }
                                        if danger_button(ui, "Send email").clicked() {
                                            self.request_confirmation(
                                                "Send email?".to_string(),
                                            );
                                        }
                                        if danger_button(ui, "Install package").clicked() {
                                            self.request_confirmation(
                                                "Install package?".to_string(),
                                            );
                                        }
                                    });
                                });

                                // Emergency stop
                                ui.add_space(4.0);
                                let stop_clicked = ui
                                    .scope(|ui| {
                                        let w = &mut ui.style_mut().visuals.widgets;
                                        w.inactive.bg_fill = palette::DANGER_BG;
                                        w.inactive.weak_bg_fill = palette::DANGER_BG;
                                        w.inactive.bg_stroke = egui::Stroke::new(
                                            1.0_f32,
                                            palette::DANGER_BORDER,
                                        );
                                        w.hovered.bg_fill = palette::DANGER_HOVER;
                                        w.hovered.weak_bg_fill = palette::DANGER_HOVER;
                                        w.hovered.bg_stroke =
                                            egui::Stroke::new(1.0_f32, palette::RED);
                                        w.active.bg_fill =
                                            egui::Color32::from_rgb(250, 210, 210);
                                        w.active.weak_bg_fill =
                                            egui::Color32::from_rgb(250, 210, 210);
                                        w.active.bg_stroke =
                                            egui::Stroke::new(1.0_f32, palette::RED);
                                        ui.add_sized(
                                            egui::vec2(ui.available_width(), 36.0),
                                            egui::Button::new(
                                                egui::RichText::new(
                                                    "Stop everything   (Ctrl + Alt + Space)",
                                                )
                                                .size(13.0)
                                                .strong()
                                                .color(palette::RED),
                                            )
                                            .rounding(egui::Rounding::same(13.0)),
                                        )
                                    })
                                    .inner
                                    .clicked();
                                if stop_clicked {
                                    self.emergency_stop();
                                }
                            });
                    });
            });

        if self.hand_moving {
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
        }
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([460.0, 680.0])
            .with_title("Nexy")
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false)
            .with_always_on_top(),
        ..Default::default()
    };
    eframe::run_native(
        "Nexy",
        options,
        Box::new(|cc| Ok(Box::new(NexyApp::new(cc)))),
    )
}

