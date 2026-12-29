//! Win32 helpers: screen capture, mouse/keyboard injection, window show/hide
//! and the system-wide hotkeys (RegisterHotKey + a dedicated message-loop thread).

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::time::Duration;

use windows::core::PCWSTR;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, RGBQUAD,
    SRCCOPY,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MOUSEINPUT, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, VIRTUAL_KEY, VK_BACK, VK_ESCAPE,
    VK_RETURN, VK_SPACE, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetForegroundWindow, GetMessageW, GetSystemMetrics, GetWindowTextLengthW,
    GetWindowThreadProcessId, IsWindow, SetCursorPos, SetForegroundWindow, ShowWindow, MSG,
    SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN, SW_HIDE, SW_SHOWNOACTIVATE, WM_HOTKEY,
};

/// A screenshot of the Windows virtual desktop, stored as tightly packed RGB8
/// rows (top-left origin). It lives only in memory.
pub struct Capture {
    /// Left edge of the captured virtual screen, in physical screen pixels.
    pub x: i32,
    /// Top edge of the captured virtual screen, in physical screen pixels.
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

// ---------------------------------------------------------------------------
// Screen metrics
// ---------------------------------------------------------------------------

/// Bounding box of all monitors: (left, top, width, height) in physical pixels.
pub fn virtual_screen_rect() -> (i32, i32, i32, i32) {
    unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    }
}

/// Primary monitor size in physical pixels.
pub fn primary_screen_size() -> (i32, i32) {
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

// ---------------------------------------------------------------------------
// Screen capture (GDI BitBlt -> RGB bytes)
// ---------------------------------------------------------------------------

pub fn capture_virtual_screen() -> Result<Capture, String> {
    let (vx, vy, vw, vh) = virtual_screen_rect();
    if vw <= 0 || vh <= 0 {
        return Err("Could not read the screen size.".to_string());
    }

    unsafe {
        let hdc_screen = GetDC(HWND::default());
        if hdc_screen.is_invalid() {
            return Err("GetDC failed.".to_string());
        }
        let hdc_mem = CreateCompatibleDC(hdc_screen);
        let hbitmap = CreateCompatibleBitmap(hdc_screen, vw, vh);
        if hbitmap.is_invalid() {
            let _ = DeleteDC(hdc_mem);
            ReleaseDC(HWND::default(), hdc_screen);
            return Err("CreateCompatibleBitmap failed.".to_string());
        }

        let old = SelectObject(hdc_mem, hbitmap);
        let blt = BitBlt(hdc_mem, 0, 0, vw, vh, hdc_screen, vx, vy, SRCCOPY);

        let mut rgb: Option<Vec<u8>> = None;
        if blt.is_ok() {
            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: vw,
                    // Negative height requests top-down rows.
                    biHeight: -vh,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                },
                bmiColors: [RGBQUAD::default()],
            };
            let mut bgra = vec![0u8; vw as usize * vh as usize * 4];
            let lines = GetDIBits(
                hdc_mem,
                hbitmap,
                0,
                vh as u32,
                Some(bgra.as_mut_ptr() as *mut core::ffi::c_void),
                &mut bmi,
                DIB_RGB_COLORS,
            );
            if lines == vh {
                let mut out = Vec::with_capacity(vw as usize * vh as usize * 3);
                for px in bgra.chunks_exact(4) {
                    out.push(px[2]); // R
                    out.push(px[1]); // G
                    out.push(px[0]); // B
                }
                rgb = Some(out);
            }
        }

        SelectObject(hdc_mem, old);
        let _ = DeleteObject(hbitmap);
        let _ = DeleteDC(hdc_mem);
        ReleaseDC(HWND::default(), hdc_screen);

        match rgb {
            Some(rgb) => Ok(Capture {
                x: vx,
                y: vy,
                width: vw as u32,
                height: vh as u32,
                rgb,
            }),
            None => Err("The screen could not be captured (BitBlt/GetDIBits failed).".to_string()),
        }
    }
}

// ---------------------------------------------------------------------------
// Finding and hiding our own windows (so Nexy is not in its own screenshot)
// ---------------------------------------------------------------------------

/// Finds a top-level window by its exact title.
pub fn find_window(title: &str) -> HWND {
    let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { FindWindowW(PCWSTR::null(), PCWSTR(wide.as_ptr())) }
}

/// Shows or hides a window without activating it.
pub fn set_window_visible(hwnd: HWND, visible: bool) {
    if hwnd.0 != 0 {
        unsafe {
            let _ = ShowWindow(hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }
}

// ---------------------------------------------------------------------------
// Mouse and keyboard injection (SendInput)
// ---------------------------------------------------------------------------

fn mouse_input(flags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn key_input(vk: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn unicode_input(unit: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(0),
                wScan: unit,
                dwFlags: flags | KEYEVENTF_UNICODE,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn send_inputs(inputs: &[INPUT]) {
    unsafe {
        SendInput(inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

/// Moves the real mouse cursor to (x, y) in physical screen pixels and left-clicks.
pub fn click_at(x: i32, y: i32) {
    unsafe {
        let _ = SetCursorPos(x, y);
    }
    // Give the target window a moment to process the cursor move before the click.
    std::thread::sleep(Duration::from_millis(40));
    send_inputs(&[
        mouse_input(MOUSEEVENTF_LEFTDOWN),
        mouse_input(MOUSEEVENTF_LEFTUP),
    ]);
}

/// Maps an allow-listed key name to its virtual-key code.
pub fn key_to_vk(name: &str) -> Option<u16> {
    let vk = match name.trim().to_lowercase().as_str() {
        "enter" | "return" => VK_RETURN,
        "esc" | "escape" => VK_ESCAPE,
        "space" => VK_SPACE,
        "tab" => VK_TAB,
        "backspace" => VK_BACK,
        _ => return None,
    };
    Some(vk.0)
}

/// Human-readable key name for logs and activity messages.
pub fn key_display_name(name: &str) -> String {
    match name.trim().to_lowercase().as_str() {
        "enter" | "return" => "Enter".to_string(),
        "esc" | "escape" => "Esc".to_string(),
        "space" => "Space".to_string(),
        "tab" => "Tab".to_string(),
        "backspace" => "Backspace".to_string(),
        other => other.to_string(),
    }
}

/// Presses and releases one virtual key.
pub fn press_vkey(vk: u16) {
    send_inputs(&[
        key_input(vk, KEYBD_EVENT_FLAGS(0)),
        key_input(vk, KEYEVENTF_KEYUP),
    ]);
}

/// Types real Unicode text with SendInput (KEYEVENTF_UNICODE), so any character
/// works regardless of keyboard layout. Stops within one character when `stop`
/// becomes true (emergency stop).
pub fn type_text(text: &str, stop: &AtomicBool) {
    for unit in text.encode_utf16() {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        match unit {
            0x000A => press_vkey(VK_RETURN.0), // newline
            0x000D => {}                      // CRLF: the LF already pressed Enter
            0x0009 => press_vkey(VK_TAB.0),   // tab
            other => send_inputs(&[
                unicode_input(other, KEYBD_EVENT_FLAGS(0)),
                unicode_input(other, KEYEVENTF_KEYUP),
            ]),
        }
        std::thread::sleep(Duration::from_millis(12));
    }
}

// ---------------------------------------------------------------------------
// Remembering the user's app so keys/text can be delivered to it
// ---------------------------------------------------------------------------

/// Handle of the most recent foreground window that belongs to another app.
static LAST_FOREIGN: AtomicIsize = AtomicIsize::new(0);

/// Watches which window is in the foreground and remembers the last one that
/// belongs to another application (with a title, so the taskbar, desktop and
/// tooltips are skipped).
///
/// Needed because sending a request from Nexy makes Nexy the foreground
/// window; before typing text or pressing a key for the user, focus is handed
/// back to the app they were actually using.
pub fn spawn_foreground_tracker() {
    let _ = std::thread::Builder::new()
        .name("nexy-focus-tracker".to_string())
        .spawn(|| loop {
            std::thread::sleep(Duration::from_millis(80));
            unsafe {
                let fg = GetForegroundWindow();
                if fg.0 == 0 {
                    continue;
                }
                let mut pid = 0u32;
                GetWindowThreadProcessId(fg, Some(&mut pid));
                if pid == GetCurrentProcessId() {
                    continue; // one of Nexy's own windows
                }
                if GetWindowTextLengthW(fg) == 0 {
                    continue;
                }
                LAST_FOREIGN.store(fg.0, Ordering::Relaxed);
            }
        });
}

/// Gives keyboard focus back to the last app that was in the foreground before
/// Nexy, so keys and typed text land in the user's app instead of Nexy's own
/// window. Polls in short steps until that app really owns the foreground, and
/// gives up early if `stop` becomes true (emergency stop).
pub fn focus_previous_app(stop: &AtomicBool) -> bool {
    let target = LAST_FOREIGN.load(Ordering::Relaxed);
    if target == 0 {
        return false;
    }
    unsafe {
        let hwnd = HWND(target);
        if !IsWindow(hwnd).as_bool() {
            return false;
        }
        if GetForegroundWindow() == hwnd {
            return true;
        }
        let _ = SetForegroundWindow(hwnd);
        for _ in 0..30 {
            if stop.load(Ordering::Relaxed) {
                return false;
            }
            if GetForegroundWindow() == hwnd {
                return true;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        GetForegroundWindow() == hwnd
    }
}

// ---------------------------------------------------------------------------
// System-wide hotkeys
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub enum HotkeyEvent {
    /// Ctrl + Space: open/focus (or close) the text box.
    ToggleInput,
    /// Ctrl + Alt + Space: emergency stop.
    EmergencyStop,
    /// A hotkey could not be registered (usually another app already owns it).
    RegistrationFailed(String),
}

const ID_TOGGLE: i32 = 1;
const ID_EMERGENCY: i32 = 2;

/// Registers Ctrl+Space and Ctrl+Alt+Space system-wide and reports presses
/// through `on_event`. Works whether or not Nexy has focus, because the hotkeys
/// are registered with the OS (RegisterHotKey) and delivered to this thread's
/// own message queue.
pub fn spawn_hotkey_listener(on_event: impl Fn(HotkeyEvent) + Send + 'static) {
    let _ = std::thread::Builder::new()
        .name("nexy-hotkeys".to_string())
        .spawn(move || unsafe {
            let toggle = RegisterHotKey(
                HWND::default(),
                ID_TOGGLE,
                MOD_CONTROL | MOD_NOREPEAT,
                VK_SPACE.0 as u32,
            );
            let emergency = RegisterHotKey(
                HWND::default(),
                ID_EMERGENCY,
                MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
                VK_SPACE.0 as u32,
            );

            let toggle_ok = toggle.is_ok();
            let emergency_ok = emergency.is_ok();
            if let Err(e) = &toggle {
                on_event(HotkeyEvent::RegistrationFailed(format!(
                    "Ctrl+Space is not active: another app already uses it ({e})."
                )));
            }
            if let Err(e) = &emergency {
                on_event(HotkeyEvent::RegistrationFailed(format!(
                    "Ctrl+Alt+Space is not active: another app already uses it ({e})."
                )));
            }
            if !toggle_ok && !emergency_ok {
                return;
            }

            let mut msg = MSG::default();
            loop {
                // Blocking message loop: RegisterHotKey with a NULL hwnd posts
                // WM_HOTKEY messages to this thread's queue.
                let ret = GetMessageW(&mut msg, HWND::default(), 0, 0);
                if ret.0 <= 0 {
                    break; // WM_QUIT or error
                }
                if msg.message == WM_HOTKEY {
                    let id = msg.wParam.0 as i32;
                    if id == ID_TOGGLE && toggle_ok {
                        on_event(HotkeyEvent::ToggleInput);
                    } else if id == ID_EMERGENCY && emergency_ok {
                        on_event(HotkeyEvent::EmergencyStop);
                    }
                }
            }
        });
}
