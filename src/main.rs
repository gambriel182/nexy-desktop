use eframe::egui;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------

const API_URL: &str = "https://integrate.api.nvidia.com/v1/chat/completions";
const MODEL: &str = "nvidia/nemotron-3.5-super-vl-120b-a12b";

// ---------------------------------------------------------------------------
// NVIDIA API data models
// ---------------------------------------------------------------------------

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
// Application state
// ---------------------------------------------------------------------------

#[derive(Default, Clone, PartialEq, Debug)]
enum AppState {
    #[default]
    Idle,
    ListeningVoice,      // microphone waves detecting "Nexy"
    Typing,              // text box open
    Thinking,            // asking the AI
    Acting,              // visible hand executing PC action
    Confirming,          // waiting for confirmation (delete/send/install)
}

struct NexyApp {
    state: AppState,
    input_text: String,
    output_text: String,
    api_key: Option<String>,
    http_client: Client,
    hand_x: f32,
    hand_y: f32,
    hand_target_x: f32,
    hand_target_y: f32,
    hand_moving: bool,
    confirmation_prompt: Option<String>,
    screen_captured: Option<Vec<u8>>, // placeholder for screen capture
}

impl NexyApp {
    fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        let http_client = Client::new();

        // Load API key from .env or environment variable
        let api_key = dotenvy::dotenv().ok().and_then(|_| {
            std::env::var("NEXY_API_KEY").ok()
        }).or_else(|| std::env::var("NEXY_API_KEY").ok());

        Self {
            state: AppState::Idle,
            input_text: String::new(),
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
                    content: "You reply in English. You do not run free commands on the PC. If the user asks to delete, send or install something, ask for confirmation first.".to_string(),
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
}

impl eframe::App for NexyApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Update hand animation
        self.update_hand();

        // Shortcut ctrl + space: open text box (toggle Idle <-> Typing)
        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Space)) {
            match self.state {
                AppState::Idle => self.state = AppState::Typing,
                AppState::Typing => self.state = AppState::Idle,
                _ => {}
            }
        }

        // Emergency key ctrl + alt + space: stop everything
        if ctx.input(|i| i.modifiers.ctrl && i.modifiers.alt && i.key_pressed(egui::Key::Space)) {
            self.state = AppState::Idle;
            self.hand_moving = false;
            self.confirmation_prompt = None;
            self.output_text = "Emergency: everything stopped.".to_string();
        }

        // Apply visual style (neutral colors, no purple)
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

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Nexy — PC Assistant");

            // Status bar
            ui.separator();
            ui.label(format!("State: {:?}", self.state));
            if self.api_key.is_none() {
                ui.colored_label(egui::Color32::from_rgb(200, 50, 50), "⚠ NEXY_API_KEY not configured");
            }
            ui.separator();

            // Text box (only when Typing)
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

            // Button to open text box (when Idle)
            if self.state == AppState::Idle {
                if ui.button("Open text box (ctrl + space)").clicked() {
                    self.state = AppState::Typing;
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

            // Quick action buttons
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Capture screen").clicked() {
                    self.state = AppState::Thinking;
                    self.output_text = "Screen capture: to be implemented with Windows API.".to_string();
                    self.state = AppState::Idle;
                }
                if ui.button("Hand: go to button").clicked() {
                    self.move_hand_towards(400.0, 300.0);
                }
                if ui.button("Hand: return to start").clicked() {
                    self.move_hand_towards(100.0, 100.0);
                }
            });

            // Visible hand (simple drawing in UI)
            ui.separator();
            ui.label("Visible hand:");
            egui::Frame::none()
                .fill(egui::Color32::from_rgb(255, 220, 180)) // neutral skin tone, not purple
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

            // Emergency stop button
            ui.separator();
            if ui.button("🚨 STOP EVERYTHING (ctrl + alt + space)").clicked() {
                self.state = AppState::Idle;
                self.hand_moving = false;
                self.confirmation_prompt = None;
                self.output_text = "Emergency: everything stopped.".to_string();
            }
        });

        // Request continuous repaint while hand moves
        if self.hand_moving {
            ctx.request_repaint_after(std::time::Duration::from_millis(30));
        }
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([900.0, 700.0])
            .with_title("Nexy — PC Assistant"),
        ..Default::default()
    };
    eframe::run_native(
        "Nexy",
        options,
        Box::new(|cc| Ok(Box::new(NexyApp::new(cc)))),
    )
}
