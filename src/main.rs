//! Nexy - a Windows PC assistant with eyes and hands.
//!
//! Floating orb UI (top center of the screen):
//!   - glass orb: click it (or press Ctrl+Space anywhere) to open/close the text box
//!   - pill below it: shows the current state and a black stop button
//!     (same as the Ctrl+Alt+Space global emergency hotkey)
//!
//! Flow of a request:
//!   1. the user types a request and presses Enter
//!   2. a worker thread hides Nexy, captures the screen, sends it with the
//!      request to NVIDIA's vision model and restores Nexy
//!   3. the reply is shown; the proposed PC actions (click / key / type / wait)
//!      then run automatically, one after another, without asking
//!   4. for clicks the visible hand glides to the target and clicks on arrival;
//!      when the reply only points at something (`target`), the hand moves there
//!      without clicking
//!   5. Ctrl+Alt+Space (or the stop button) halts everything immediately

// GUI app: no console window is created or attached when Nexy is launched.
#![windows_subsystem = "windows"]

mod ai;
mod hand;
mod win;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, FontId, Pos2, Rect, RichText, Stroke};
use reqwest::blocking::Client;

use ai::AiDone;
use win::HotkeyEvent;

// ---------------------------------------------------------------------------
// Layout (all in egui logical points)
// ---------------------------------------------------------------------------

const WIN_W: f32 = 440.0;
const COLLAPSED_H: f32 = 140.0;
const EXPANDED_H: f32 = 500.0;
const TOP_Y: f32 = 10.0;
const ORB_R: f32 = 36.0;
const ORB_CY: f32 = TOP_Y + ORB_R;
const PILL_H: f32 = 36.0;
const PILL_TOP: f32 = ORB_CY + ORB_R + 10.0;
const CARD_TOP: f32 = PILL_TOP + PILL_H + 10.0;
const CARD_W: f32 = 400.0;
const CARD_H: f32 = EXPANDED_H - CARD_TOP - 10.0;

// ---------------------------------------------------------------------------
// Events coming from background threads
// ---------------------------------------------------------------------------

enum AppEvent {
    Hotkey(HotkeyEvent),
    AiResult {
        generation: u64,
        result: Result<AiDone, String>,
    },
    ActionDone {
        generation: u64,
        note: String,
    },
}

// ---------------------------------------------------------------------------
// App state
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    /// Waiting for the user.
    Idle,
    /// Eyes are capturing/calling the AI.
    Thinking,
    /// The proposed actions are running (hand moving in to click, typing, key, wait).
    Acting,
}

/// One PC action proposed by the model, already converted to real screen pixels.
#[derive(Clone, Debug)]
enum PcAction {
    Click { phys_x: i32, phys_y: i32 },
    Key { name: String, vk: u16 },
    Type { text: String },
    Wait { ms: u64 },
}

impl PcAction {
    /// Full description of an action, used in the activity log.
    fn describe(&self) -> String {
        match self {
            PcAction::Click { phys_x, phys_y } => {
                format!("Click at screen position ({phys_x}, {phys_y})")
            }
            PcAction::Key { name, .. } => format!("Press the key: {name}"),
            PcAction::Type { text } => format!(
                "Type this text ({} characters):\n\"{}\"",
                text.chars().count(),
                text
            ),
            PcAction::Wait { ms } => format!("Wait {ms} ms"),
        }
    }
}

enum AfterArrival {
    Click {
        phys_x: i32,
        phys_y: i32,
        note: String,
    },
}

struct HandAnim {
    from_tip: Pos2,
    to_tip: Pos2,
    /// Current fingertip position, in screen logical points of the main viewport.
    tip: Pos2,
    start: Instant,
    duration: f32,
    arrived: bool,
    hold_until: Option<Instant>,
    after_arrival: Option<AfterArrival>,
    click_at: Option<Instant>,
}

struct NexyApp {
    phase: Phase,
    expanded: bool,
    input_text: String,
    output_text: String,
    input_focused: bool,
    focus_input: bool,

    api_key: Option<String>,
    client: Client,

    tx: Sender<AppEvent>,
    rx: Receiver<AppEvent>,

    /// Bumped whenever the current task must be abandoned (new prompt or
    /// emergency stop). Results from older generations are ignored.
    generation: u64,
    /// Stop flag of the current generation; checked by workers and animations.
    stop: Arc<AtomicBool>,

    action_queue: Vec<PcAction>,
    hand: Option<HandAnim>,
    hotkey_warnings: Vec<String>,

    /// Native layered, click-through window that shows the hand.
    hand_overlay: Option<hand::HandOverlay>,
    hand_overlay_error: Option<String>,

    applied_layout: Option<bool>,
    applied_ppp: f32,
    applied_screen_w: f32,
}

impl NexyApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        // .env is gitignored; NEXY_API_KEY may also come from the environment.
        let _ = dotenvy::dotenv();
        let api_key = std::env::var("NEXY_API_KEY")
            .ok()
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty() && k != "PASTE_YOUR_NVIDIA_API_KEY_HERE");

        let (tx, rx) = channel();

        // Global hotkeys: Ctrl+Space (open/close text box) and
        // Ctrl+Alt+Space (emergency stop). They work even when Nexy is not focused.
        let repaint = cc.egui_ctx.clone();
        let hotkey_tx = tx.clone();
        win::spawn_hotkey_listener(move |ev| {
            let _ = hotkey_tx.send(AppEvent::Hotkey(ev));
            repaint.request_repaint();
        });

        // Remembers the user's app so keys/text can be sent to it.
        win::spawn_foreground_tracker();

        // Native layered, click-through window for the visible hand.
        let (hand_overlay, hand_overlay_error) = match hand::HandOverlay::new() {
            Ok(overlay) => (Some(overlay), None),
            Err(message) => (None, Some(message)),
        };

        Self {
            phase: Phase::Idle,
            expanded: false,
            input_text: String::new(),
            output_text: String::new(),
            input_focused: false,
            focus_input: false,
            api_key,
            client: ai::http_client(),
            tx,
            rx,
            generation: 0,
            stop: Arc::new(AtomicBool::new(false)),
            action_queue: Vec::new(),
            hand: None,
            hotkey_warnings: Vec::new(),
            hand_overlay,
            hand_overlay_error,
            applied_layout: None,
            applied_ppp: 0.0,
            applied_screen_w: 0.0,
        }
    }

    fn status_label(&self) -> &'static str {
        match self.phase {
            Phase::Thinking => "Thinking...",
            Phase::Acting => "Acting",
            Phase::Idle => {
                if self.expanded {
                    "Listening"
                } else {
                    "Ready"
                }
            }
        }
    }

    fn status_dot_color(&self) -> Color32 {
        match self.phase {
            Phase::Thinking => palette::AMBER,
            Phase::Acting => palette::TEAL,
            Phase::Idle => {
                if self.expanded {
                    palette::ACCENT
                } else {
                    palette::GREEN
                }
            }
        }
    }

    // ----- Events ---------------------------------------------------------

    fn handle_event(&mut self, ctx: &egui::Context, event: AppEvent) {
        match event {
            AppEvent::Hotkey(HotkeyEvent::ToggleInput) => self.toggle_input(ctx),
            AppEvent::Hotkey(HotkeyEvent::EmergencyStop) => self.emergency_stop(ctx),
            AppEvent::Hotkey(HotkeyEvent::RegistrationFailed(message)) => {
                if !self.hotkey_warnings.contains(&message) {
                    self.hotkey_warnings.push(message);
                }
            }
            AppEvent::AiResult { generation, result } => {
                if generation != self.generation || self.phase != Phase::Thinking {
                    return; // stale result (cancelled by stop or by a newer prompt)
                }
                match result {
                    Ok(done) => self.on_ai_done(ctx, done),
                    Err(message) => {
                        self.phase = Phase::Idle;
                        self.output_text = message;
                    }
                }
            }
            AppEvent::ActionDone { generation, note } => {
                if generation != self.generation || self.phase != Phase::Acting {
                    return;
                }
                self.output_text.push_str(&format!("\n{note}"));
                self.run_next_action(ctx);
            }
        }
    }

    // ----- User intents ---------------------------------------------------

    /// Ctrl+Space or a click on the orb / pill label.
    fn toggle_input(&mut self, ctx: &egui::Context) {
        self.expanded = !self.expanded;
        if self.expanded {
            self.focus_input = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        ctx.request_repaint();
    }

    /// Emergency stop: halts everything right now.
    fn emergency_stop(&mut self, ctx: &egui::Context) {
        // Invalidate every in-flight task and tell the workers to stop.
        self.stop.store(true, Ordering::Relaxed);
        self.generation = self.generation.wrapping_add(1);

        self.phase = Phase::Idle;
        self.action_queue.clear();
        self.hand = None; // cancels a click that has not happened yet
        if let Some(overlay) = self.hand_overlay.as_mut() {
            overlay.hide(); // hide the overlay window right now
        }
        self.expanded = false;
        self.focus_input = false;
        self.output_text = "Emergency stop: everything halted.".to_string();
        ctx.request_repaint();
    }

    /// Sends the typed request to the eyes worker.
    fn submit_prompt(&mut self, ctx: &egui::Context, prompt: String) {
        let prompt = prompt.trim().to_string();
        if prompt.is_empty() || self.phase == Phase::Thinking {
            return;
        }
        let Some(api_key) = self.api_key.clone() else {
            self.output_text = "NEXY_API_KEY is not configured. Put your NVIDIA API key in nexy-desktop/.env (NEXY_API_KEY=...) and restart Nexy.".to_string();
            self.expanded = true;
            return;
        };

        // Abandon anything the previous generation was doing.
        self.stop.store(true, Ordering::Relaxed);
        self.stop = Arc::new(AtomicBool::new(false));
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let stop = self.stop.clone();

        self.action_queue.clear();
        self.hand = None;
        if let Some(overlay) = self.hand_overlay.as_mut() {
            // Make sure the hand window is gone before the screen is captured.
            overlay.hide();
        }
        self.phase = Phase::Thinking;
        self.expanded = true;
        self.output_text = "Looking at your screen...".to_string();

        let tx = self.tx.clone();
        let repaint = ctx.clone();
        let client = self.client.clone();
        std::thread::spawn(move || {
            let result = ai::run_vision_task(&client, &api_key, &prompt, &stop);
            let _ = tx.send(AppEvent::AiResult { generation, result });
            repaint.request_repaint();
        });
    }

    // ----- AI result ------------------------------------------------------

    fn on_ai_done(&mut self, ctx: &egui::Context, done: AiDone) {
        let ppp = ctx.pixels_per_point().max(0.1);
        let AiDone { reply, screen } = done;

        self.phase = Phase::Idle;
        self.output_text = reply.message.clone();

        // Convert the proposed actions from screenshot pixels to real screen pixels.
        let mut actions = Vec::new();
        let mut ignored_keys = Vec::new();
        for raw in reply.actions {
            match raw {
                ai::RawAction::Click { x, y } => {
                    let (px, py) = screen.to_physical(x, y);
                    actions.push(PcAction::Click {
                        phys_x: px,
                        phys_y: py,
                    });
                }
                ai::RawAction::Key { key } => match win::key_to_vk(&key) {
                    Some(vk) => actions.push(PcAction::Key {
                        name: win::key_display_name(&key),
                        vk,
                    }),
                    None => ignored_keys.push(key),
                },
                ai::RawAction::Type { text } => {
                    if !text.is_empty() {
                        actions.push(PcAction::Type { text });
                    }
                }
                ai::RawAction::Wait { ms } => actions.push(PcAction::Wait { ms }),
            }
        }
        if !ignored_keys.is_empty() {
            self.output_text.push_str(&format!(
                "\n[Ignored unsupported key(s) proposed by the model: {}]",
                ignored_keys.join(", ")
            ));
        }

        self.action_queue = actions;
        if !self.action_queue.is_empty() {
            // Run the proposed actions right away, one after another. Clicks
            // glide the hand there themselves, so `target` is not needed.
            self.run_next_action(ctx);
        } else {
            // Point only: the hand glides to the place the model pointed at, no click.
            self.phase = Phase::Idle;
            if let Some(target) = &reply.target {
                let (px, py) = screen.to_physical(target.x, target.y);
                let logical = Pos2::new(px as f32 / ppp, py as f32 / ppp);
                self.start_hand_move(logical, None);
                if let Some(label) = &target.label {
                    self.output_text
                        .push_str(&format!("\n[Pointing at: {label}]"));
                }
            }
        }
    }

    /// Starts the next action in the queue, or goes back to idle when empty.
    fn run_next_action(&mut self, ctx: &egui::Context) {
        if self.action_queue.is_empty() {
            self.phase = Phase::Idle;
            return;
        }
        let action = self.action_queue.remove(0);
        self.phase = Phase::Acting;
        let ppp = ctx.pixels_per_point().max(0.1);
        let generation = self.generation;
        let stop = self.stop.clone();
        let tx = self.tx.clone();
        let repaint = ctx.clone();

        self.output_text.push_str(&format!("\n{}", action.describe()));

        match action {
            PcAction::Click { phys_x, phys_y } => {
                // Glide the visible hand to the target and click when it arrives.
                let logical = Pos2::new(phys_x as f32 / ppp, phys_y as f32 / ppp);
                self.start_hand_move(
                    logical,
                    Some(AfterArrival::Click {
                        phys_x,
                        phys_y,
                        note: format!("Clicked at screen position ({phys_x}, {phys_y})."),
                    }),
                );
            }
            PcAction::Key { name, vk } => {
                std::thread::spawn(move || {
                    // Focus goes back to the user's app first: keys sent while
                    // Nexy's own box is focused would go nowhere.
                    let note = if win::focus_previous_app(&stop) {
                        if stop.load(Ordering::Relaxed) {
                            "Stopped.".to_string()
                        } else {
                            win::press_vkey(vk);
                            format!("Pressed the key: {name}.")
                        }
                    } else if stop.load(Ordering::Relaxed) {
                        "Stopped.".to_string()
                    } else {
                        format!("Could not focus the previous app, so the key {name} was NOT pressed.")
                    };
                    let _ = tx.send(AppEvent::ActionDone { generation, note });
                    repaint.request_repaint();
                });
            }
            PcAction::Type { text } => {
                let count = text.chars().count();
                std::thread::spawn(move || {
                    let note = if win::focus_previous_app(&stop) {
                        win::type_text(&text, &stop);
                        if stop.load(Ordering::Relaxed) {
                            "Typing stopped.".to_string()
                        } else {
                            format!("Typing finished ({count} characters).")
                        }
                    } else if stop.load(Ordering::Relaxed) {
                        "Stopped.".to_string()
                    } else {
                        "Could not focus the previous app, so nothing was typed.".to_string()
                    };
                    let _ = tx.send(AppEvent::ActionDone { generation, note });
                    repaint.request_repaint();
                });
            }
            PcAction::Wait { ms } => {
                std::thread::spawn(move || {
                    let mut waited = 0u64;
                    while waited < ms {
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        let step = 20.min(ms - waited);
                        std::thread::sleep(Duration::from_millis(step));
                        waited += step;
                    }
                    let note = if stop.load(Ordering::Relaxed) {
                        "Wait interrupted.".to_string()
                    } else {
                        format!("Waited {ms} ms.")
                    };
                    let _ = tx.send(AppEvent::ActionDone { generation, note });
                    repaint.request_repaint();
                });
            }
        }
    }

    // ----- Visible hand ---------------------------------------------------

    fn start_hand_move(&mut self, to: Pos2, after: Option<AfterArrival>) {
        // If the hand is already on screen, glide from where it is; otherwise
        // bring it in from a little above the target.
        let from = self
            .hand
            .as_ref()
            .map(|h| h.tip)
            .unwrap_or_else(|| Pos2::new(to.x, (to.y - 110.0).max(30.0)));
        let dist = from.distance(to);
        let duration = if dist < 2.0 {
            0.15
        } else {
            (0.35 + dist / 1700.0).clamp(0.35, 0.95)
        };
        self.hand = Some(HandAnim {
            from_tip: from,
            to_tip: to,
            tip: from,
            start: Instant::now(),
            duration,
            arrived: false,
            hold_until: None,
            after_arrival: after,
            click_at: None,
        });
    }

    /// Advances the hand animation. When a click is waiting for the hand to
    /// arrive, the click happens here (once) and the next action starts.
    fn update_hand(&mut self, ctx: &egui::Context) {
        let mut click_note: Option<String> = None;
        let mut hide = false;

        if let Some(hand) = self.hand.as_mut() {
            let now = Instant::now();
            let t = (now.saturating_duration_since(hand.start).as_secs_f32()
                / hand.duration.max(0.01))
            .clamp(0.0, 1.0);
            let eased = 1.0 - (1.0 - t).powi(3);
            hand.tip = hand.from_tip + (hand.to_tip - hand.from_tip) * eased;

            if !hand.arrived && t >= 1.0 {
                hand.arrived = true;
                hand.tip = hand.to_tip;
                match hand.after_arrival.take() {
                    Some(AfterArrival::Click {
                        phys_x,
                        phys_y,
                        note,
                    }) => {
                        win::click_at(phys_x, phys_y);
                        click_note = Some(note);
                        hand.click_at = Some(Instant::now());
                        hand.hold_until = Some(now + Duration::from_millis(1300));
                    }
                    None => {
                        hand.hold_until = Some(now + Duration::from_millis(1800));
                    }
                }
            }

            if hand.after_arrival.is_none() {
                if let Some(until) = hand.hold_until {
                    if now >= until {
                        hide = true;
                    }
                }
            }
        }

        if let Some(note) = click_note {
            self.output_text.push_str(&format!("\n{note}"));
            self.run_next_action(ctx);
        }
        if hide {
            self.hand = None;
        }
    }

    // ----- Expanded panel -------------------------------------------------

    fn panel_ui(
        &mut self,
        ui: &mut egui::Ui,
        card_rect: Rect,
        submit_now: &mut bool,
    ) {
        egui::Frame::none()
            .fill(Color32::from_rgba_unmultiplied(252, 253, 255, 242))
            .rounding(egui::Rounding::same(20.0))
            .stroke(Stroke::new(
                1.0_f32,
                Color32::from_rgba_unmultiplied(255, 255, 255, 255),
            ))
            .shadow(egui::Shadow {
                offset: egui::vec2(0.0, 10.0),
                blur: 28.0,
                spread: 0.0,
                color: Color32::from_black_alpha(40),
            })
            .inner_margin(egui::Margin::same(14.0))
            .show(ui, |ui| {
                let inner_w = card_rect.width() - 28.0;
                let inner_h = card_rect.height() - 28.0;
                ui.set_min_size(egui::vec2(inner_w, inner_h));
                ui.set_max_size(egui::vec2(inner_w, inner_h));

                // ----- Text box + Send -----
                let field_stroke = Stroke::new(
                    1.0_f32,
                    if self.input_focused {
                        palette::ACCENT
                    } else {
                        palette::BORDER
                    },
                );
                egui::Frame::none()
                    .fill(Color32::from_rgba_unmultiplied(240, 244, 249, 235))
                    .stroke(field_stroke)
                    .rounding(egui::Rounding::same(14.0))
                    .inner_margin(egui::Margin::symmetric(10.0, 5.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let send_w = 58.0;
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut self.input_text)
                                    .id(egui::Id::new("nexy_input"))
                                    .hint_text(
                                        RichText::new("Ask Nexy anything...")
                                            .color(palette::MUTED),
                                    )
                                    .desired_width(
                                        (ui.available_width() - send_w - 4.0).max(80.0),
                                    )
                                    .frame(false)
                                    .margin(egui::Margin::symmetric(4.0, 7.0)),
                            );
                            self.input_focused = resp.has_focus();
                            if self.focus_input {
                                resp.request_focus();
                                self.input_focused = true;
                                self.focus_input = false;
                            }
                            let enter = resp.lost_focus()
                                && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            let can_send = !self.input_text.trim().is_empty()
                                && self.phase != Phase::Thinking;
                            if accent_button(ui, "Send", can_send).clicked()
                                || (enter && can_send)
                            {
                                *submit_now = true;
                            }
                        });
                    });

                ui.add_space(8.0);

                // ----- Response bubble (fills the remaining height) -----
                let reserved_for_hint = 22.0;
                let bubble_outer_h = (ui.available_height() - reserved_for_hint).max(52.0);
                let bubble_inner_h = (bubble_outer_h - 20.0).max(30.0);
                egui::Frame::none()
                    .fill(Color32::from_rgba_unmultiplied(243, 247, 252, 235))
                    .stroke(Stroke::new(1.0_f32, palette::BORDER_SOFT))
                    .rounding(egui::Rounding::same(14.0))
                    .inner_margin(egui::Margin::same(10.0))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.set_min_height(bubble_inner_h);
                        egui::ScrollArea::vertical()
                            .id_salt("nexy_response_scroll")
                            .max_height(bubble_inner_h)
                            .auto_shrink([false, false])
                            .stick_to_bottom(true)
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                if self.output_text.trim().is_empty() {
                                    ui.label(
                                        RichText::new("Nexy's reply will appear here.")
                                            .size(13.0)
                                            .italics()
                                            .color(palette::MUTED),
                                    );
                                } else {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&self.output_text)
                                                .size(13.5)
                                                .color(palette::TEXT),
                                        )
                                        .wrap(),
                                    );
                                }
                            });
                    });

                ui.add_space(4.0);

                // ----- Footer: shortcut hint, or a hotkey warning if one failed -----
                if let Some(warning) = self.hotkey_warnings.first() {
                    ui.add(
                        egui::Label::new(
                            RichText::new(warning).size(10.0).color(palette::RED),
                        )
                        .wrap(),
                    );
                } else {
                    ui.label(
                        RichText::new(
                            "Ctrl+Space open / close  ·  Ctrl+Alt+Space emergency stop",
                        )
                        .size(10.5)
                        .color(palette::MUTED),
                    );
                }
            });
    }
}

// ---------------------------------------------------------------------------
// Theme
// ---------------------------------------------------------------------------

mod palette {
    use eframe::egui::Color32;

    pub const INK: Color32 = Color32::from_rgb(20, 29, 43);
    pub const TEXT: Color32 = Color32::from_rgb(26, 36, 48);
    pub const MUTED: Color32 = Color32::from_rgb(108, 122, 140);
    pub const ACCENT: Color32 = Color32::from_rgb(43, 125, 233);
    pub const ACCENT_DARK: Color32 = Color32::from_rgb(28, 95, 190);
    pub const SOFT: Color32 = Color32::from_rgb(240, 244, 249);
    pub const SOFT_HOVER: Color32 = Color32::from_rgb(232, 238, 246);
    pub const BORDER: Color32 = Color32::from_rgb(214, 224, 236);
    pub const BORDER_SOFT: Color32 = Color32::from_rgb(228, 235, 243);
    pub const GREEN: Color32 = Color32::from_rgb(34, 150, 100);
    pub const AMBER: Color32 = Color32::from_rgb(196, 126, 22);
    pub const TEAL: Color32 = Color32::from_rgb(18, 140, 150);
    pub const RED: Color32 = Color32::from_rgb(196, 56, 56);
}

fn apply_style(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.visuals = egui::Visuals::light();
    style.visuals.override_text_color = Some(palette::TEXT);
    style.visuals.panel_fill = Color32::TRANSPARENT;
    style.visuals.window_fill = Color32::from_rgb(252, 253, 255);
    style.visuals.window_stroke = Stroke::new(1.0_f32, palette::BORDER);
    style.visuals.window_rounding = egui::Rounding::same(18.0);
    style.visuals.menu_rounding = egui::Rounding::same(12.0);
    style.visuals.extreme_bg_color = Color32::from_rgb(240, 244, 249);
    style.visuals.faint_bg_color = Color32::from_rgb(244, 248, 252);
    style.visuals.widgets.noninteractive.bg_stroke =
        Stroke::new(1.0_f32, palette::BORDER_SOFT);
    style.visuals.widgets.inactive.bg_fill = palette::SOFT;
    style.visuals.widgets.inactive.weak_bg_fill = palette::SOFT;
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, palette::BORDER);
    style.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, palette::TEXT);
    style.visuals.widgets.hovered.bg_fill = palette::SOFT_HOVER;
    style.visuals.widgets.hovered.weak_bg_fill = palette::SOFT_HOVER;
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, palette::BORDER);
    style.visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, palette::TEXT);
    style.visuals.widgets.active.bg_fill = palette::SOFT_HOVER;
    style.visuals.widgets.active.weak_bg_fill = palette::SOFT_HOVER;
    style.visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, palette::ACCENT);
    style.visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, palette::TEXT);
    style.visuals.widgets.open.bg_fill = palette::SOFT;
    style.visuals.widgets.open.weak_bg_fill = palette::SOFT;
    style.visuals.selection.bg_fill = Color32::from_rgb(205, 226, 252);
    style.visuals.selection.stroke = Stroke::new(1.0_f32, palette::ACCENT_DARK);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.interact_size.y = 28.0;
    ctx.set_style(style);
}

// ---------------------------------------------------------------------------
// Custom painted widgets
// ---------------------------------------------------------------------------

fn accent_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> egui::Response {
    let (base, hover) = if enabled {
        (palette::ACCENT, Color32::from_rgb(32, 108, 214))
    } else {
        (
            Color32::from_rgb(198, 212, 230),
            Color32::from_rgb(198, 212, 230),
        )
    };
    let text_color = Color32::WHITE;
    ui.scope(|ui| {
        let w = &mut ui.style_mut().visuals.widgets;
        w.inactive.bg_fill = base;
        w.inactive.weak_bg_fill = base;
        w.inactive.bg_stroke = Stroke::NONE;
        w.inactive.fg_stroke = Stroke::new(1.0_f32, text_color);
        w.hovered.bg_fill = hover;
        w.hovered.weak_bg_fill = hover;
        w.hovered.bg_stroke = Stroke::NONE;
        w.hovered.fg_stroke = Stroke::new(1.0_f32, text_color);
        w.active.bg_fill = hover;
        w.active.weak_bg_fill = hover;
        w.active.bg_stroke = Stroke::NONE;
        w.active.fg_stroke = Stroke::new(1.0_f32, text_color);
        w.open.bg_fill = base;
        w.open.weak_bg_fill = base;
        w.open.bg_stroke = Stroke::NONE;
        w.open.fg_stroke = Stroke::new(1.0_f32, text_color);
        ui.add_enabled(
            enabled,
            egui::Button::new(
                RichText::new(label)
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

/// The glass orb with the dark play/cursor glyph.
fn paint_orb(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    hovered: bool,
    thinking: bool,
    time: f32,
) {
    let pulse = if thinking {
        1.0 + 0.035 * (time * 5.0).sin()
    } else if hovered {
        1.04
    } else {
        1.0
    };
    let r = radius * pulse;

    // Soft drop shadow
    for i in 0..5 {
        let rr = r + 1.0 + i as f32 * 2.5;
        let alpha = 16 - i * 3;
        painter.circle_filled(
            center + egui::vec2(0.0, 6.0),
            rr,
            Color32::from_rgba_unmultiplied(20, 35, 60, alpha),
        );
    }

    // Outer glass rim
    painter.circle_filled(
        center,
        r + 2.5,
        Color32::from_rgba_unmultiplied(255, 255, 255, 130),
    );

    // Glass body: triangle fan whose center vertex is shifted to the top-left,
    // so the fill fades from a bright core to a bluish rim.
    let lit = center + egui::vec2(-r * 0.30, -r * 0.34);
    let core = if hovered {
        Color32::from_rgba_unmultiplied(255, 255, 255, 252)
    } else {
        Color32::from_rgba_unmultiplied(246, 250, 255, 246)
    };
    let rim_color = Color32::from_rgba_unmultiplied(186, 204, 224, 238);
    let segments = 48usize;
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(lit, core);
    for i in 0..segments {
        let a = i as f32 / segments as f32 * std::f32::consts::TAU;
        mesh.colored_vertex(center + egui::vec2(a.cos(), a.sin()) * r, rim_color);
    }
    for i in 0..segments {
        mesh.add_triangle(0, 1 + i as u32, 1 + ((i + 1) % segments) as u32);
    }
    painter.add(egui::Shape::mesh(mesh));

    // Rim highlights
    painter.circle_stroke(
        center,
        r - 0.8,
        Stroke::new(1.6_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 210)),
    );
    painter.circle_stroke(
        center,
        r - 4.5,
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 90)),
    );

    // Bottom inner shade (gives the glass some thickness)
    let arc: Vec<Pos2> = (0..=20)
        .map(|i| {
            let a = std::f32::consts::PI * (0.12 + 0.76 * i as f32 / 20.0);
            center + egui::vec2(a.cos(), a.sin()) * (r - 5.0)
        })
        .collect();
    painter.add(egui::Shape::line(
        arc,
        Stroke::new(2.2_f32, Color32::from_rgba_unmultiplied(120, 146, 178, 70)),
    ));

    // Specular highlights
    painter.circle_filled(
        center + egui::vec2(-r * 0.36, -r * 0.42),
        r * 0.22,
        Color32::from_rgba_unmultiplied(255, 255, 255, 215),
    );
    painter.circle_filled(
        center + egui::vec2(r * 0.34, r * 0.10),
        r * 0.09,
        Color32::from_rgba_unmultiplied(255, 255, 255, 120),
    );

    // Dark cursor/play glyph with rounded corners
    let ink = palette::INK;
    let g = center + egui::vec2(r * 0.05, 0.0);
    let s = r * 0.30;
    let pts = vec![
        g + egui::vec2(-s * 0.72, -s),
        g + egui::vec2(-s * 0.72, s),
        g + egui::vec2(s * 1.05, 0.0),
    ];
    for p in &pts {
        painter.circle_filled(*p, 2.4, ink);
    }
    painter.add(egui::Shape::convex_polygon(pts, ink, Stroke::NONE));

    // Spinner while the AI is thinking
    if thinking {
        let start = time * 4.5;
        let pts: Vec<Pos2> = (0..=28)
            .map(|i| {
                let a = start + (i as f32 / 28.0) * 1.7;
                center + egui::vec2(a.cos(), a.sin()) * (r + 8.0)
            })
            .collect();
        painter.add(egui::Shape::line(
            pts,
            Stroke::new(3.2_f32, palette::ACCENT),
        ));
    }
}

/// The white pill below the orb: status dot + label + black stop-circle button.
fn paint_pill(
    painter: &egui::Painter,
    rect: Rect,
    stop_center: Pos2,
    galley: &Arc<egui::Galley>,
    dot_color: Color32,
    hovered: bool,
    stop_hovered: bool,
    stop_pressed: bool,
) {
    let rounding = egui::Rounding::same(rect.height() * 0.5);

    // Soft shadow
    painter.rect_filled(
        rect.translate(egui::vec2(0.0, 5.0)),
        rounding,
        Color32::from_rgba_unmultiplied(15, 25, 40, 20),
    );
    painter.rect_filled(
        rect.translate(egui::vec2(0.0, 2.0)),
        rounding,
        Color32::from_rgba_unmultiplied(15, 25, 40, 26),
    );

    // White pill
    let fill = if hovered {
        Color32::from_rgba_unmultiplied(255, 255, 255, 253)
    } else {
        Color32::from_rgba_unmultiplied(255, 255, 255, 240)
    };
    painter.rect_filled(rect, rounding, fill);
    painter.rect_stroke(
        rect,
        rounding,
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 255)),
    );

    // Status dot
    let dot = egui::pos2(rect.left() + 18.5, rect.center().y);
    painter.circle_filled(
        dot,
        6.0,
        Color32::from_rgba_unmultiplied(dot_color.r(), dot_color.g(), dot_color.b(), 44),
    );
    painter.circle_filled(dot, 3.2, dot_color);

    // Label
    painter.galley(
        egui::pos2(rect.left() + 30.0, rect.center().y - galley.size().y * 0.5),
        galley.clone(),
        palette::INK,
    );

    // Black stop-circle button with a white square
    let r = if stop_pressed {
        10.0
    } else if stop_hovered {
        11.8
    } else {
        11.0
    };
    let stop_fill = if stop_hovered {
        Color32::from_rgb(48, 52, 60)
    } else {
        Color32::from_rgb(17, 19, 24)
    };
    painter.circle_filled(
        stop_center + egui::vec2(0.0, 1.5),
        r + 1.0,
        Color32::from_rgba_unmultiplied(10, 15, 25, 40),
    );
    painter.circle_filled(stop_center, r, stop_fill);
    painter.rect_filled(
        Rect::from_center_size(stop_center, egui::vec2(8.0, 8.0)),
        egui::Rounding::same(1.6),
        Color32::WHITE,
    );
}

// ---------------------------------------------------------------------------
// eframe app
// ---------------------------------------------------------------------------

impl eframe::App for NexyApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // Fully transparent around the floating orb, pill and panel.
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // 1. Events from background threads (hotkeys, AI worker, action workers).
        let mut events = Vec::new();
        while let Ok(event) = self.rx.try_recv() {
            events.push(event);
        }
        for event in events {
            self.handle_event(ctx, event);
        }

        // 2. Advance the hand (may perform a click on arrival and start the next action).
        self.update_hand(ctx);

        // 3. Anchor the window at the top center of the primary monitor and
        //    resize between the compact orb and the expanded panel.
        let ppp = ctx.pixels_per_point().max(0.1);
        let (screen_w_px, _) = win::primary_screen_size();
        let screen_w = screen_w_px as f32 / ppp;
        let want_h = if self.expanded { EXPANDED_H } else { COLLAPSED_H };
        let layout_changed = self.applied_layout != Some(self.expanded)
            || (self.applied_ppp - ppp).abs() > 0.01
            || (self.applied_screen_w - screen_w).abs() > 1.0;
        if layout_changed {
            let x = ((screen_w - WIN_W) * 0.5).max(0.0);
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(x, TOP_Y)));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(WIN_W, want_h)));
            self.applied_layout = Some(self.expanded);
            self.applied_ppp = ppp;
            self.applied_screen_w = screen_w;
        }

        // 4. Light style (no purple).
        apply_style(ctx);

        // Esc closes the panel (emergency stop has its own hotkey).
        if self.expanded
            && self.phase != Phase::Thinking
            && ctx.input(|i| i.key_pressed(egui::Key::Escape))
        {
            self.expanded = false;
            ctx.request_repaint();
        }

        let now = ctx.input(|i| i.time) as f32;
        let mut orb_clicked = false;
        let mut pill_clicked = false;
        let mut stop_clicked = false;
        let mut submit_now = false;

        egui::CentralPanel::default()
            .frame(egui::Frame::none())
            .show(ctx, |ui| {
                let full = ui.max_rect();
                let cx = full.center().x;

                // ----- Orb -----
                let orb_center = egui::pos2(cx, ORB_CY);
                let orb_rect = Rect::from_center_size(orb_center, egui::vec2(96.0, 96.0));
                let orb_resp = ui
                    .interact(orb_rect, ui.id().with("nexy_orb"), egui::Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                let thinking = self.phase == Phase::Thinking;
                paint_orb(
                    ui.painter(),
                    orb_center,
                    ORB_R,
                    orb_resp.hovered(),
                    thinking,
                    now,
                );
                if orb_resp.clicked() {
                    orb_clicked = true;
                }

                // ----- Pill (status + stop button) -----
                let status = self.status_label();
                let galley = ui.painter().layout_no_wrap(
                    status.to_string(),
                    FontId::proportional(13.5),
                    palette::INK,
                );
                let pill_w = (galley.size().x + 71.0).max(150.0);
                let pill_rect = Rect::from_center_size(
                    egui::pos2(cx, PILL_TOP + PILL_H * 0.5),
                    egui::vec2(pill_w, PILL_H),
                );
                let stop_center =
                    egui::pos2(pill_rect.right() - 9.0 - 11.0, pill_rect.center().y);
                let stop_rect = Rect::from_center_size(stop_center, egui::vec2(30.0, 30.0));

                // The stop button is registered after the pill so it sits on top
                // of it for mouse hit-testing.
                let pill_resp = ui
                    .interact(pill_rect, ui.id().with("nexy_pill"), egui::Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                let stop_resp = ui
                    .interact(stop_rect, ui.id().with("nexy_stop"), egui::Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);

                let pointer = ui.ctx().pointer_interact_pos();
                let over_stop = pointer
                    .map(|p| stop_rect.contains(p))
                    .unwrap_or(false)
                    || stop_resp.is_pointer_button_down_on();
                paint_pill(
                    ui.painter(),
                    pill_rect,
                    stop_center,
                    &galley,
                    self.status_dot_color(),
                    pill_resp.hovered() && !over_stop,
                    stop_resp.hovered() || stop_resp.is_pointer_button_down_on(),
                    stop_resp.is_pointer_button_down_on(),
                );
                if stop_resp.clicked() {
                    stop_clicked = true;
                } else if pill_resp.clicked() && !over_stop {
                    pill_clicked = true;
                }

                // ----- Expanded panel -----
                if self.expanded {
                    let card_rect = Rect::from_min_size(
                        egui::pos2(cx - CARD_W * 0.5, CARD_TOP),
                        egui::vec2(CARD_W, CARD_H),
                    );
                    ui.scope_builder(egui::UiBuilder::new().max_rect(card_rect), |ui| {
                        self.panel_ui(ui, card_rect, &mut submit_now);
                    });
                }
            });

        // 5. Apply the intents collected from the UI.
        if stop_clicked {
            self.emergency_stop(ctx);
        } else {
            if orb_clicked || pill_clicked {
                self.toggle_input(ctx);
            }
            if submit_now {
                let prompt = self.input_text.trim().to_string();
                if !prompt.is_empty() && self.phase != Phase::Thinking {
                    self.input_text.clear();
                    self.submit_prompt(ctx, prompt);
                }
            }
        }

        // 6. Visible hand: native layered, click-through overlay window.
        if let Some(overlay) = self.hand_overlay.as_mut() {
            match &self.hand {
                Some(h) => {
                    let tip_phys = (h.tip.x * ppp, h.tip.y * ppp);
                    let elapsed = h.start.elapsed().as_secs_f32();
                    let click_elapsed = h.click_at.map(|t| t.elapsed().as_secs_f32());
                    let result = overlay.show(tip_phys, ppp, elapsed, !h.arrived, click_elapsed);
                    if let Err(err) = result {
                        if self.hand_overlay_error.as_deref() != Some(err.as_str()) {
                            self.output_text.push_str(&format!("\n[Hand overlay error: {err}]"));
                            self.hand_overlay_error = Some(err);
                        }
                    }
                }
                None => overlay.hide(),
            }
        }

        // 7. Keep animating while something moves or spins.
        if self.hand.is_some() {
            ctx.request_repaint_after(Duration::from_millis(16));
        } else if self.phase == Phase::Thinking {
            ctx.request_repaint_after(Duration::from_millis(33));
        }
    }
}

fn main() -> eframe::Result {
    // If anything panics, leave a note in %TEMP%\nexy-crash.log (the release
    // build has no console to print to).
    std::panic::set_hook(Box::new(|info| {
        let path = std::env::temp_dir().join("nexy-crash.log");
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            use std::io::Write;
            let _ = writeln!(file, "[{:?}] {info}", std::time::SystemTime::now());
        }
    }));

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([WIN_W, COLLAPSED_H])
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
