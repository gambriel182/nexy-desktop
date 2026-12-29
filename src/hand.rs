//! The visible hand: a small native Win32 layered window (true per-pixel
//! transparency, click-through, always on top, never takes focus) plus a tiny
//! software rasterizer that draws the hand into a premultiplied BGRA bitmap.
//!
//! Why not an egui viewport: eframe's secondary windows turned the transparent
//! background black on Windows and blocked clicks on the app underneath. A
//! layered window updated with `UpdateLayeredWindow` is drawn by the DWM with
//! a real alpha channel, and `WS_EX_TRANSPARENT` + `WS_EX_LAYERED` makes every
//! click and hover pass straight through to the windows below.

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    COLORREF, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC,
    HGDIOBJ, RGBQUAD,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, ShowWindow, UpdateLayeredWindow,
    HMENU, ULW_ALPHA, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP, SW_HIDE, SW_SHOWNOACTIVATE,
};

/// Overlay window size and fingertip position inside it (logical points).
pub const HAND_WIN_W: f32 = 124.0;
pub const HAND_WIN_H: f32 = 148.0;
pub const HAND_TIP_X: f32 = 62.0;
pub const HAND_TIP_Y: f32 = 26.0;

// Colours (RGB).
const ACCENT: [u8; 3] = [43, 125, 233];
const ACCENT_DARK: [u8; 3] = [28, 95, 190];
const SKIN: [u8; 3] = [255, 208, 168];
const SKIN_SHADE: [u8; 3] = [246, 188, 145];
const OUTLINE: [u8; 3] = [176, 116, 78];
const CREASE: [u8; 3] = [214, 150, 110];
const ARM_FILL: [u8; 3] = [236, 242, 250];
const ARM_STROKE: [u8; 3] = [190, 204, 222];
const SHADOW: [u8; 3] = [10, 20, 35];

/// Owns the layered overlay window and the off-screen bitmap shown in it.
pub struct HandOverlay {
    hwnd: HWND,
    mem_dc: HDC,
    bitmap: HBITMAP,
    old_bitmap: HGDIOBJ,
    bits: *mut u32,
    bmp_w: usize,
    bmp_h: usize,
    buffer: Vec<u32>,
    visible: bool,
}

impl HandOverlay {
    /// Creates the hidden overlay window. Call once, on the UI thread.
    pub fn new() -> Result<Self, String> {
        unsafe {
            let hmodule =
                GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW failed: {e}"))?;
            let hinstance = HINSTANCE(hmodule.0);
            let class_name = w!("NexyHandOverlay");

            let wc = WNDCLASSW {
                style: Default::default(),
                lpfnWndProc: Some(wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinstance,
                hIcon: Default::default(),
                hCursor: Default::default(),
                hbrBackground: Default::default(),
                lpszMenuName: PCWSTR::null(),
                lpszClassName: class_name,
            };
            // Fails harmlessly if the class is already registered.
            RegisterClassW(&wc);

            let hwnd = CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOPMOST,
                class_name,
                w!("Nexy Hand"),
                WS_POPUP,
                0,
                0,
                16,
                16,
                HWND::default(),
                HMENU::default(),
                hinstance,
                None,
            );
            if hwnd.0 == 0 {
                return Err("Could not create the hand overlay window.".to_string());
            }

            let mem_dc = CreateCompatibleDC(HDC::default());
            if mem_dc.is_invalid() {
                let _ = DestroyWindow(hwnd);
                return Err("CreateCompatibleDC failed for the hand overlay.".to_string());
            }

            Ok(Self {
                hwnd,
                mem_dc,
                bitmap: HBITMAP::default(),
                old_bitmap: HGDIOBJ::default(),
                bits: ptr::null_mut(),
                bmp_w: 0,
                bmp_h: 0,
                buffer: Vec::new(),
                visible: false,
            })
        }
    }

    /// Draws a frame with the fingertip at `tip_phys` (physical screen
    /// pixels) and shows the window without activating it.
    ///
    /// - `scale`: physical pixels per logical point (DPI scale).
    /// - `time`: seconds since the hand started moving (drives the pulse).
    /// - `moving`: pulsing blue ring while gliding, static target ring on arrival.
    /// - `click_elapsed`: seconds since the click fired (0.5 s ripple).
    pub fn show(
        &mut self,
        tip_phys: (f32, f32),
        scale: f32,
        time: f32,
        moving: bool,
        click_elapsed: Option<f32>,
    ) -> Result<(), String> {
        let scale = scale.clamp(0.5, 4.0);
        let w = (HAND_WIN_W * scale).ceil().max(8.0) as usize;
        let h = (HAND_WIN_H * scale).ceil().max(8.0) as usize;
        self.ensure_surface(w, h)?;

        let flash = click_elapsed.map(|s| (s / 0.5).clamp(0.0, 1.0));
        rasterize(&mut self.buffer, w, h, scale, time, moving, flash);

        unsafe {
            ptr::copy_nonoverlapping(self.buffer.as_ptr(), self.bits, w * h);

            let pt_dst = POINT {
                x: (tip_phys.0 - HAND_TIP_X * scale).round() as i32,
                y: (tip_phys.1 - HAND_TIP_Y * scale).round() as i32,
            };
            let pt_src = POINT { x: 0, y: 0 };
            let size = SIZE {
                cx: w as i32,
                cy: h as i32,
            };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            UpdateLayeredWindow(
                self.hwnd,
                HDC::default(),
                Some(&pt_dst),
                Some(&size),
                self.mem_dc,
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
            .map_err(|e| format!("UpdateLayeredWindow failed: {e}"))?;

            if !self.visible {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                self.visible = true;
            }
        }
        Ok(())
    }

    /// Hides the overlay window immediately.
    pub fn hide(&mut self) {
        if self.visible {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.visible = false;
        }
    }

    fn ensure_surface(&mut self, w: usize, h: usize) -> Result<(), String> {
        if self.bmp_w == w && self.bmp_h == h && !self.bitmap.is_invalid() {
            return Ok(());
        }
        unsafe {
            if !self.bitmap.is_invalid() {
                SelectObject(self.mem_dc, self.old_bitmap);
                let _ = DeleteObject(self.bitmap);
                self.bitmap = HBITMAP::default();
            }

            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    // Negative height = top-down rows, matching the pixel buffer.
                    biHeight: -(h as i32),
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
            let mut bits: *mut c_void = ptr::null_mut();
            let bitmap = CreateDIBSection(
                self.mem_dc,
                &bmi,
                DIB_RGB_COLORS,
                &mut bits,
                HANDLE::default(),
                0,
            )
            .map_err(|e| format!("CreateDIBSection failed for the hand overlay: {e}"))?;
            if bits.is_null() {
                let _ = DeleteObject(bitmap);
                return Err("The hand overlay bitmap has no pixel memory.".to_string());
            }
            let old = SelectObject(self.mem_dc, bitmap);

            self.bitmap = bitmap;
            self.old_bitmap = old;
            self.bits = bits as *mut u32;
            self.bmp_w = w;
            self.bmp_h = h;
            self.buffer.resize(w * h, 0);
        }
        Ok(())
    }
}

impl Drop for HandOverlay {
    fn drop(&mut self) {
        unsafe {
            if !self.bitmap.is_invalid() {
                SelectObject(self.mem_dc, self.old_bitmap);
                let _ = DeleteObject(self.bitmap);
            }
            let _ = DeleteDC(self.mem_dc);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

// ---------------------------------------------------------------------------
// Software rasterizer (signed distance fields, premultiplied BGRA output)
// ---------------------------------------------------------------------------

struct Surface<'a> {
    buf: &'a mut [u32],
    w: usize,
    h: usize,
    scale: f32,
    /// Fingertip position inside the buffer, in pixels.
    tip_x: f32,
    tip_y: f32,
}

impl Surface<'_> {
    /// Paints `color` wherever `dist(x, y)` (signed distance in logical units,
    /// negative inside) is within half a pixel of zero, anti-aliased over one
    /// pixel. Coordinates passed to `dist` are logical units relative to the
    /// fingertip.
    fn paint<F>(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, color: [u8; 3], alpha: f32, dist: F)
    where
        F: Fn(f32, f32) -> f32,
    {
        let pad = 2.0;
        let clamp = |v: f32, max: usize| v.clamp(0.0, max as f32) as usize;
        let px0 = clamp((self.tip_x + (x0 - pad) * self.scale).floor(), self.w);
        let py0 = clamp((self.tip_y + (y0 - pad) * self.scale).floor(), self.h);
        let px1 = clamp((self.tip_x + (x1 + pad) * self.scale).ceil(), self.w);
        let py1 = clamp((self.tip_y + (y1 + pad) * self.scale).ceil(), self.h);

        for py in py0..py1 {
            for px in px0..px1 {
                let lx = (px as f32 + 0.5 - self.tip_x) / self.scale;
                let ly = (py as f32 + 0.5 - self.tip_y) / self.scale;
                let d_px = dist(lx, ly) * self.scale;
                let cov = (0.5 - d_px).clamp(0.0, 1.0) * alpha;
                if cov > 0.0 {
                    blend(&mut self.buf[py * self.w + px], color, cov);
                }
            }
        }
    }

    fn fill_round_rect(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        rad: f32,
        color: [u8; 3],
        alpha: f32,
    ) {
        self.paint(x0, y0, x1, y1, color, alpha, |x, y| {
            sd_round_rect(x, y, x0, y0, x1, y1, rad)
        });
    }

    fn stroke_round_rect(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        rad: f32,
        width: f32,
        color: [u8; 3],
        alpha: f32,
    ) {
        let hw = width * 0.5;
        self.paint(x0 - hw, y0 - hw, x1 + hw, y1 + hw, color, alpha, |x, y| {
            sd_round_rect(x, y, x0, y0, x1, y1, rad).abs() - hw
        });
    }
}

/// Source-over composite of an unmultiplied colour with coverage `cov`
/// (0..=1) onto a premultiplied BGRA pixel packed as 0xAARRGGBB.
#[inline]
fn blend(dst: &mut u32, color: [u8; 3], cov: f32) {
    let d = *dst;
    let da = ((d >> 24) & 0xFF) as f32;
    let dr = ((d >> 16) & 0xFF) as f32;
    let dg = ((d >> 8) & 0xFF) as f32;
    let db = (d & 0xFF) as f32;
    let inv = 1.0 - cov;
    let r = (color[0] as f32 * cov + dr * inv + 0.5) as u32;
    let g = (color[1] as f32 * cov + dg * inv + 0.5) as u32;
    let b = (color[2] as f32 * cov + db * inv + 0.5) as u32;
    let a = (255.0 * cov + da * inv + 0.5) as u32;
    *dst = (a.min(255) << 24) | (r.min(255) << 16) | (g.min(255) << 8) | b.min(255);
}

#[inline]
fn sd_circle(x: f32, y: f32, cx: f32, cy: f32, r: f32) -> f32 {
    ((x - cx) * (x - cx) + (y - cy) * (y - cy)).sqrt() - r
}

#[inline]
fn sd_round_rect(x: f32, y: f32, x0: f32, y0: f32, x1: f32, y1: f32, rad: f32) -> f32 {
    let cx = (x0 + x1) * 0.5;
    let cy = (y0 + y1) * 0.5;
    let hx = (x1 - x0) * 0.5;
    let hy = (y1 - y0) * 0.5;
    let qx = (x - cx).abs() - (hx - rad);
    let qy = (y - cy).abs() - (hy - rad);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - rad
}

#[inline]
fn sd_segment(x: f32, y: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let pax = x - ax;
    let pay = y - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let h = ((pax * bax + pay * bay) / (bax * bax + bay * bay).max(1e-6)).clamp(0.0, 1.0);
    let dx = pax - bax * h;
    let dy = pay - bay * h;
    (dx * dx + dy * dy).sqrt()
}

/// Draws the hand (same shapes as before: shadow, arm, blue cuff, fingers,
/// thumb, palm, creases, fingertip marker, click ripple) into `buf`.
/// Everything is positioned relative to the fingertip at (0, 0).
fn rasterize(
    buf: &mut [u32],
    w: usize,
    h: usize,
    scale: f32,
    time: f32,
    moving: bool,
    flash: Option<f32>,
) {
    buf.fill(0);
    let mut s = Surface {
        buf,
        w,
        h,
        scale,
        tip_x: HAND_TIP_X * scale,
        tip_y: HAND_TIP_Y * scale,
    };

    // Soft shadow so the hand reads on any background.
    s.paint(-12.0, 34.0, 44.0, 102.0, SHADOW, 30.0 / 255.0, |x, y| {
        sd_circle(x, y, 16.0, 74.0, 24.0)
    });
    s.paint(-8.0, 38.0, 36.0, 94.0, SHADOW, 26.0 / 255.0, |x, y| {
        sd_circle(x, y, 14.0, 70.0, 18.0)
    });

    // Arm + blue cuff (drawn first, behind the fingers and palm).
    s.fill_round_rect(1.0, 62.0, 22.0, 116.0, 7.0, ARM_FILL, 1.0);
    s.stroke_round_rect(1.0, 62.0, 22.0, 116.0, 7.0, 1.4, ARM_STROKE, 1.0);
    s.fill_round_rect(-2.0, 53.0, 24.0, 65.0, 4.5, ACCENT, 1.0);
    s.stroke_round_rect(-2.0, 53.0, 24.0, 65.0, 4.5, 1.4, ACCENT_DARK, 1.0);

    // Pinky, ring, middle, index (index in front).
    let fingers: [(f32, f32, f32, f32, [u8; 3]); 4] = [
        (23.0, 20.0, 44.0, 6.4, SKIN_SHADE),
        (15.5, 12.0, 44.0, 7.0, SKIN_SHADE),
        (8.0, 8.0, 44.0, 7.2, SKIN),
        (0.0, -1.0, 44.0, 7.4, SKIN),
    ];
    for (cx, top, bottom, fw, color) in fingers {
        let (x0, y0, x1, y1) = (cx - fw * 0.5, top, cx + fw * 0.5, bottom);
        let rad = fw * 0.5;
        s.fill_round_rect(x0, y0, x1, y1, rad, color, 1.0);
        s.stroke_round_rect(x0, y0, x1, y1, rad, 1.6, OUTLINE, 1.0);
    }

    // Thumb.
    s.fill_round_rect(-20.0, 22.0, -9.0, 44.0, 5.5, SKIN, 1.0);
    s.stroke_round_rect(-20.0, 22.0, -9.0, 44.0, 5.5, 1.6, OUTLINE, 1.0);

    // Palm.
    s.fill_round_rect(-7.0, 28.0, 28.0, 58.0, 11.0, SKIN, 1.0);
    s.stroke_round_rect(-7.0, 28.0, 28.0, 58.0, 11.0, 1.6, OUTLINE, 1.0);

    // Creases.
    s.paint(-3.0, 35.0, 13.0, 47.0, CREASE, 1.0, |x, y| {
        sd_segment(x, y, -1.0, 38.0, 10.0, 44.0) - 0.6
    });
    s.paint(11.0, 34.0, 22.0, 49.0, CREASE, 1.0, |x, y| {
        sd_segment(x, y, 14.0, 37.0, 19.0, 46.0) - 0.6
    });

    // Marker at the fingertip.
    let (mx, my) = (0.0, 1.5);
    if moving {
        // Pulsing ring while gliding to the target (no click).
        let pulse = 0.5 + 0.5 * (time * 9.0).sin();
        let radius = 11.0 + 3.0 * pulse;
        s.paint(
            mx - radius - 3.0,
            my - radius - 3.0,
            mx + radius + 3.0,
            my + radius + 3.0,
            ACCENT,
            28.0 / 255.0,
            |x, y| sd_circle(x, y, mx, my, radius),
        );
        s.paint(
            mx - radius - 3.0,
            my - radius - 3.0,
            mx + radius + 3.0,
            my + radius + 3.0,
            ACCENT,
            190.0 / 255.0,
            |x, y| (sd_circle(x, y, mx, my, radius) + 1.0).abs() - 1.0,
        );
    } else {
        // Ring resting on the target the hand is pointing at.
        s.paint(
            mx - 18.0,
            my - 18.0,
            mx + 18.0,
            my + 18.0,
            ACCENT,
            36.0 / 255.0,
            |x, y| sd_circle(x, y, mx, my, 15.0),
        );
        s.paint(
            mx - 19.0,
            my - 19.0,
            mx + 19.0,
            my + 19.0,
            ACCENT,
            1.0,
            |x, y| (sd_circle(x, y, mx, my, 15.0) + 1.3).abs() - 1.3,
        );
    }

    // Expanding ripple right after the click.
    if let Some(p) = flash {
        let radius = 12.0 + 30.0 * p;
        let alpha = (1.0 - p) * 230.0 / 255.0;
        s.paint(
            mx - radius - 4.0,
            my - radius - 4.0,
            mx + radius + 4.0,
            my + radius + 4.0,
            ACCENT,
            alpha,
            |x, y| (sd_circle(x, y, mx, my, radius) + 1.5).abs() - 1.5,
        );
    }
}
