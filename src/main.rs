use eframe::egui;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use std::time::Instant;

const API_URL: &str = "https://integrate.api.nvidia.com/v1/chat/completions";
const MODEL: &str = "nvidia/nemotron-3.5-super-vl-120b-a12b";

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
    screen_captured: Option<ScreenCapture>,
    show_voice_panel: bool,
}

impl NexyApp {
    fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        let http_client = Client::new();
        let api_key = dotenvy::dotenv().ok().and_then(|_| std::env::var("NEXY_API_KEY").ok())
            .or_else(|| std::env::var("NEXY_API_KEY").ok());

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
            screen_captured: None,
            show_voice_panel: false,
        }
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

        let request = NvidiaRequest {
            model: MODEL.to_string(),
            messages: vec![
                NvidiaMessage {
                    role: "system".to_string(),
                    content: "You are Nexy, a PC assistant. Reply in English. Do not run free commands on the PC. If the user asks to delete, send or install something, ask for confirmation first. Keep responses short and actionable.".to_string(),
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
                        self.output_text = choice.message.content.clone();
                    }
                } else {
                    self.output_text = format!("NVIDIA API error: {}", resp.status());
                }
            }
            Err(e) => {
                self.output_text = format!("Error contacting NVIDIA API: {}", e);
            }
        }

        self.state = AppState::Idle;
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
        self.confirmation_prompt = Some(prompt);
        self.state = AppState::Confirming;
    }

    fn confirm_action(&mut self, accepted: bool) {
        if let Some(prompt) = self.confirmation_prompt.take() {
            if accepted {
                self.output_text = format!("Confirmed: {}", prompt);
                self.state = AppState::Acting;
                self.move_hand_towards(400.0, 300.0);
            } else {
                self.output_text = format!("Cancelled: {}", prompt);
            }
        }
        if self.state != AppState::Acting {
            self.state = AppState::Idle;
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

impl eframe::App for NexyApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.update_hand();

        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Space)) {
            match self.state {
                AppState::Idle => self.state = AppState::Typing,
                AppState::Typing => self.state = AppState::Idle,
                _ => {}
            }
        }

        if ctx.input(|i| i.modifiers.ctrl && i.modifiers.alt && i.key_pressed(egui::Key::Space)) {
            self.state = AppState::Idle;
            self.hand_moving = false;
            self.confirmation_prompt = None;
            self.output_text = "Emergency: everything stopped.".to_string();
        }

        let mut style = (*ctx.style()).clone();
        style.visuals.window_fill = egui::Color32::from_rgb(240, 240, 245);
        style.visuals.panel_fill = egui::Color32::from_rgb(245, 245, 250);
        style.visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(230, 230, 235);
        style.visuals.widgets.active.bg_fill = egui::Color32::from_rgb(200, 200, 210);
        style.visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(215, 215, 225);
        style.visuals.widgets.open.bg_fill = egui::Color32::from_rgb(200, 200, 210);
        style.visuals.selection.bg_fill = egui::Color32::from_rgb(100, 150, 200);
        style.spacing.button_padding = egui::vec2(16.0, 8.0);
        ctx.set_style(style);

        // Confirmation modal
        if self.state == AppState::Confirming {
            if let Some(prompt) = self.confirmation_prompt.clone() {
                egui::Window::new("Confirm Action")
                    .collapsible(false)
                    .resizable(false)
                    .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                    .show(ctx, |ui| {
                        ui.label(&prompt);
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button("Yes").clicked() {
                                self.confirm_action(true);
                            }
                            if ui.button("No").clicked() {
                                self.confirm_action(false);
                            }
                        });
                    });
            }
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Nexy — PC Assistant");

            ui.separator();
            ui.label(format!("State: {:?}", self.state));
            if self.api_key.is_none() {
                ui.colored_label(egui::Color32::from_rgb(200, 50, 50), "NEXY_API_KEY not configured");
            }
            ui.separator();

            // Voice test panel (text field to simulate without speaking)
            if self.show_voice_panel || self.state == AppState::ListeningVoice {
                egui::CollapsingHeader::new("Voice Test (type to simulate)")
                    .default_open(true)
                    .show(ui, |ui| {
                        ui.label("Type what you would say, then send:");
                        ui.text_edit_singleline(&mut self.voice_test_text);
                        if ui.button("Send as voice command").clicked() {
                            let prompt = self.voice_test_text.trim().to_string();
                            if !prompt.is_empty() {
                                self.output_text = "Thinking (voice)...".to_string();
                                self.state = AppState::Thinking;
                                self.voice_test_text.clear();
                                self.send_to_nvidia(prompt);
                            }
                        }
                        if ui.button("Hide voice panel").clicked() {
                            self.show_voice_panel = false;
                        }
                    });
                ui.separator();
            }

            // Typed text box
            if self.state == AppState::Typing {
                ui.label("Write your request:");
                let response = ui.text_edit_singleline(&mut self.input_text);
                if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    let prompt = self.input_text.trim().to_string();
                    if !prompt.is_empty() {
                        self.output_text = "Thinking...".to_string();
                        self.state = AppState::Thinking;
                        self.input_text.clear();
                        self.send_to_nvidia(prompt);
                    }
                }
                if ui.button("Send").clicked() {
                    let prompt = self.input_text.trim().to_string();
                    if !prompt.is_empty() {
                        self.output_text = "Thinking...".to_string();
                        self.state = AppState::Thinking;
                        self.input_text.clear();
                        self.send_to_nvidia(prompt);
                    }
                }
            }

            if self.state == AppState::Idle {
                if ui.button("Open text box (ctrl + space)").clicked() {
                    self.state = AppState::Typing;
                }
                if ui.button("Show voice test panel").clicked() {
                    self.show_voice_panel = true;
                }
            }

            // AI response
            ui.separator();
            ui.label("Nexy's response:");
            egui::ScrollArea::vertical()
                .max_height(200.0)
                .show(ui, |ui| {
                    ui.label(&self.output_text);
                });

            // PC actions
            ui.separator();
            ui.label("PC Actions:");
            ui.horizontal(|ui| {
                if ui.button("Capture screen").clicked() {
                    self.capture_screen();
                }
                if ui.button("Hand: go to button").clicked() {
                    self.move_hand_towards(400.0, 300.0);
                }
                if ui.button("Hand: return to start").clicked() {
                    self.move_hand_towards(100.0, 100.0);
                }
            });

            // Click at coordinates
            ui.horizontal(|ui| {
                ui.label("Click at x,y:");
                ui.text_edit_singleline(&mut self.click_coords);
                if ui.button("Click").clicked() {
                    let coords = self.click_coords.trim().to_string();
                    self.perform_pc_action("click", &coords);
                }
            });

            // Keys
            ui.horizontal(|ui| {
                if ui.button("Key: Enter").clicked() {
                    self.perform_pc_action("key", "enter");
                }
                if ui.button("Key: Esc").clicked() {
                    self.perform_pc_action("key", "esc");
                }
                if ui.button("Key: Space").clicked() {
                    self.perform_pc_action("key", "space");
                }
            });

            // Type text
            ui.horizontal(|ui| {
                ui.label("Type text:");
                ui.text_edit_singleline(&mut self.type_text);
                if ui.button("Type").clicked() {
                    let t = self.type_text.trim().to_string();
                    if !t.is_empty() {
                        self.perform_pc_action("type", &t);
                        self.type_text.clear();
                    }
                }
            });

            // Dangerous actions (require confirmation)
            ui.separator();
            ui.label("Dangerous actions (require confirmation):");
            ui.horizontal(|ui| {
                if ui.button("Delete file example.txt").clicked() {
                    self.request_confirmation("Delete file example.txt?".to_string());
                }
                if ui.button("Send email").clicked() {
                    self.request_confirmation("Send email?".to_string());
                }
                if ui.button("Install package").clicked() {
                    self.request_confirmation("Install package?".to_string());
                }
            });

            // Screen capture info
            if let Some(sc) = &self.screen_captured {
                ui.separator();
                ui.label(format!(
                    "Screen captured: {}x{} at {:?}",
                    sc.width,
                    sc.height,
                    sc.captured_at.elapsed()
                ));
            }

            // Visible hand
            ui.separator();
            ui.label("Visible hand:");
            egui::Frame::none()
                .fill(egui::Color32::from_rgb(255, 220, 180))
                .rounding(8.0)
                .inner_margin(10.0)
                .show(ui, |ui| {
                    ui.label(format!("Hand at ({:.0}, {:.0})", self.hand_x, self.hand_y));
                    if self.hand_moving {
                        ui.label("Moving towards target...");
                    } else {
                        ui.label("Stopped.");
                    }
                });

            // Emergency
            ui.separator();
            if ui.button("STOP EVERYTHING (ctrl + alt + space)").clicked() {
                self.state = AppState::Idle;
                self.hand_moving = false;
                self.confirmation_prompt = None;
                self.output_text = "Emergency: everything stopped.".to_string();
            }
        });

        if self.hand_moving {
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
        }
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1000.0, 800.0])
            .with_title("Nexy — PC Assistant"),
        ..Default::default()
    };
    eframe::run_native(
        "Nexy",
        options,
        Box::new(|cc| Ok(Box::new(NexyApp::new(cc)))),
    )
}
