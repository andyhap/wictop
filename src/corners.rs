//! Rounded screen corners: four small windows per monitor, each the black part of a quarter circle that lies
//! outside the arc, painted once with `UpdateLayeredWindow`. After that there are no repaints, timers or GPU
//! work until the monitor, DPI or radius changes. Click-through (`WS_EX_TRANSPARENT` + `HTTRANSPARENT`),
//! never activated, not shown in the taskbar or Alt+Tab. Touches no other window or process.

use std::sync::Once;

use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, MonitorFromRect, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SetWindowPos, ShowWindow,
    UpdateLayeredWindow, HTTRANSPARENT, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOOWNERZORDER, SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WM_NCHITTEST, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::appbar::Monitor;
use crate::config::{CornerFullscreen, Corners as CornersConfig};

const CLASS: windows::core::PCWSTR = w!("WictopCorner");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

const ALL: [Corner; 4] = [
    Corner::TopLeft,
    Corner::TopRight,
    Corner::BottomLeft,
    Corner::BottomRight,
];

/// Alpha (0..255) of each pixel in the `r` x `r` top-left corner box: covered = outside the arc centered
/// at (r, r). Anti-aliased with 4x4 subsamples; computed once per radius.
fn mask(r: u32) -> Vec<u8> {
    let n = r as usize;
    let rf = r as f32;
    let mut out = vec![0u8; n * n];
    for y in 0..n {
        for x in 0..n {
            let mut outside = 0u32;
            for sy in 0..4 {
                for sx in 0..4 {
                    let px = x as f32 + (sx as f32 + 0.5) / 4.0;
                    let py = y as f32 + (sy as f32 + 0.5) / 4.0;
                    let (dx, dy) = (rf - px, rf - py);
                    if dx * dx + dy * dy > rf * rf {
                        outside += 1;
                    }
                }
            }
            out[y * n + x] = ((outside * 255 + 8) / 16) as u8;
        }
    }
    out
}

/// Alpha of pixel (x, y) for corner `c`, mirrored from the top-left mask.
fn alpha_at(mask: &[u8], r: usize, c: Corner, x: usize, y: usize) -> u8 {
    let mx = match c {
        Corner::TopLeft | Corner::BottomLeft => x,
        Corner::TopRight | Corner::BottomRight => r - 1 - x,
    };
    let my = match c {
        Corner::TopLeft | Corner::TopRight => y,
        Corner::BottomLeft | Corner::BottomRight => r - 1 - y,
    };
    mask[my * r + mx]
}

/// Top-left position of the window for corner `c` on monitor `m`.
fn origin(m: RECT, r: i32, c: Corner) -> POINT {
    let x = match c {
        Corner::TopLeft | Corner::BottomLeft => m.left,
        Corner::TopRight | Corner::BottomRight => m.right - r,
    };
    let y = match c {
        Corner::TopLeft | Corner::TopRight => m.top,
        Corner::BottomLeft | Corner::BottomRight => m.bottom - r,
    };
    POINT { x, y }
}

/// Physical radius for a logical radius and monitor DPI; at most half the monitor's shorter side.
fn physical_radius(logical: u32, dpi: u32, m: RECT) -> u32 {
    let r = (logical * dpi.max(96) + 48) / 96;
    let half = ((m.right - m.left).min(m.bottom - m.top) / 2).max(1) as u32;
    r.clamp(1, half)
}

fn dpi_of(m: RECT) -> u32 {
    let (mut x, mut y) = (96u32, 96u32);
    // SAFETY: only reads the monitor DPI.
    unsafe {
        let mon = MonitorFromRect(&m, MONITOR_DEFAULTTONEAREST);
        if GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut x, &mut y).is_err() {
            return 96;
        }
    }
    x
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCHITTEST {
        return LRESULT(HTTRANSPARENT as isize);
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

fn register() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: static class, static procedure.
        unsafe {
            let Ok(module) = GetModuleHandleW(None) else {
                return;
            };
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: module.into(),
                lpszClassName: CLASS,
                ..Default::default()
            };
            RegisterClassW(&wc);
        }
    });
}

/// Puts the corner image on the layered window (the system keeps a copy; the DIB is freed at once).
fn paint(hwnd: HWND, at: POINT, r: u32, c: Corner, mask: &[u8]) {
    let n = r as usize;
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: r as i32,
            biHeight: -(r as i32), // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // SAFETY: local DC/DIB, freed at the end; `bits` is n*n*4 bytes while the DIB lives.
    unsafe {
        let dc = CreateCompatibleDC(None);
        let mut bits = std::ptr::null_mut();
        let Ok(dib) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(dc);
            return;
        };
        let px = std::slice::from_raw_parts_mut(bits.cast::<u8>(), n * n * 4);
        for y in 0..n {
            for x in 0..n {
                // Premultiplied black: B=G=R=0, alpha only.
                let i = (y * n + x) * 4;
                px[i..i + 3].fill(0);
                px[i + 3] = alpha_at(mask, n, c, x, y);
            }
        }
        let old = SelectObject(dc, dib.into());
        let size = SIZE {
            cx: r as i32,
            cy: r as i32,
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
            ..Default::default()
        };
        let _ = UpdateLayeredWindow(
            hwnd,
            None,
            Some(&at),
            Some(&size),
            Some(dc),
            Some(&POINT::default()),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
        SelectObject(dc, old);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(dc);
    }
}

/// The four corner windows of one monitor.
struct Screen {
    device: String,
    rect: RECT,
    radius: u32,
    windows: Vec<HWND>,
    /// The fullscreen window tracked on this monitor.
    covered: Option<HWND>,
    shown: bool,
}

impl Screen {
    fn new(m: &Monitor, logical: u32) -> Option<Self> {
        register();
        let radius = physical_radius(logical, dpi_of(m.rect), m.rect);
        let mut windows = Vec::with_capacity(4);
        // SAFETY: registered class; the windows are ours and destroyed in Drop.
        unsafe {
            let module = GetModuleHandleW(None).ok()?;
            for _ in ALL {
                let hwnd = CreateWindowExW(
                    WS_EX_LAYERED
                        | WS_EX_TRANSPARENT
                        | WS_EX_TOPMOST
                        | WS_EX_TOOLWINDOW
                        | WS_EX_NOACTIVATE,
                    CLASS,
                    w!("wictop corner"),
                    WS_POPUP,
                    0,
                    0,
                    0,
                    0,
                    None,
                    None,
                    Some(module.into()),
                    None,
                )
                .ok()?;
                windows.push(hwnd);
            }
        }
        let s = Self {
            device: m.device.clone(),
            rect: m.rect,
            radius,
            windows,
            covered: None,
            shown: false,
        };
        let mask = mask(radius);
        for (&hwnd, c) in s.windows.iter().zip(ALL) {
            paint(hwnd, origin(s.rect, radius as i32, c), radius, c, &mask);
        }
        Some(s)
    }

    fn show(&mut self, on: bool) {
        if self.shown == on {
            return;
        }
        self.shown = on;
        for &h in &self.windows {
            // SAFETY: our own window; no activation.
            unsafe {
                let _ = ShowWindow(h, if on { SW_SHOWNOACTIVATE } else { SW_HIDE });
            }
        }
        if on {
            self.raise();
        }
    }

    /// Move to the top of the topmost layer (above a taskbar/bar that just raised itself). No activation.
    fn raise(&self) {
        if !self.shown {
            return;
        }
        for &h in &self.windows {
            // SAFETY: our own window; z-order only.
            unsafe {
                let _ = SetWindowPos(
                    h,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                );
            }
        }
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        for h in self.windows.drain(..) {
            // SAFETY: our own window.
            unsafe {
                let _ = DestroyWindow(h);
            }
        }
    }
}

/// Corners of all monitors. Empty when the feature is off.
#[derive(Default)]
pub struct Corners {
    screens: Vec<Screen>,
    fullscreen: Option<CornerFullscreen>,
}

impl Corners {
    /// Match the config and monitor list: create/remove/replace only what changed.
    pub fn sync(&mut self, cfg: &CornersConfig, monitors: &[Monitor]) {
        if !cfg.enabled {
            self.screens.clear();
            self.fullscreen = None;
            return;
        }
        self.fullscreen = Some(cfg.fullscreen);
        let logical = cfg.radius_logical();
        self.screens.retain(|s| {
            monitors.iter().any(|m| {
                m.device == s.device
                    && m.rect == s.rect
                    && physical_radius(logical, dpi_of(m.rect), m.rect) == s.radius
            })
        });
        for m in monitors {
            if !self.screens.iter().any(|s| s.device == m.device) {
                if let Some(s) = Screen::new(m, logical) {
                    self.screens.push(s);
                }
            }
        }
        self.apply_visibility();
    }

    pub fn is_empty(&self) -> bool {
        self.screens.is_empty()
    }

    /// (monitor, tracked fullscreen window) for refreshing the tracking.
    pub fn tracked(&self) -> Vec<(RECT, Option<HWND>)> {
        self.screens.iter().map(|s| (s.rect, s.covered)).collect()
    }

    /// Store tracking results (same order as `tracked`), then show or hide.
    pub fn set_tracked(&mut self, covered: &[Option<HWND>]) {
        for (s, &c) in self.screens.iter_mut().zip(covered) {
            s.covered = c;
        }
        self.apply_visibility();
    }

    fn apply_visibility(&mut self) {
        let hide_fs = self.fullscreen == Some(CornerFullscreen::Hide);
        for s in &mut self.screens {
            let on = !(hide_fs && s.covered.is_some());
            s.show(on);
        }
    }

    /// Fullscreen windows to watch so the corners come back once they leave fullscreen (Hide mode only;
    /// Keep changes nothing during fullscreen).
    pub fn watched(&self) -> Vec<HWND> {
        if self.fullscreen != Some(CornerFullscreen::Hide) {
            return Vec::new();
        }
        let mut out: Vec<HWND> = Vec::new();
        for w in self.screens.iter().filter_map(|s| s.covered) {
            if !out.contains(&w) {
                out.push(w);
            }
        }
        out
    }

    pub fn raise(&self) {
        for s in &self.screens {
            s.raise();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_is_opaque_outside_and_clear_inside_the_arc() {
        let r = 12;
        let m = mask(r);
        let n = r as usize;
        assert_eq!(m[0], 255, "outer corner fully covered");
        assert_eq!(m[(n - 1) * n + (n - 1)], 0, "clear near the arc center");
        // The top/left edges at the far end of the box border the visible part of the screen.
        assert_eq!(m[n - 1], 0);
        assert_eq!(m[(n - 1) * n], 0);
        // There are partial (anti-aliased) pixels along the arc.
        assert!(m.iter().any(|&a| a > 0 && a < 255));
        // Symmetric about the diagonal.
        for y in 0..n {
            for x in 0..n {
                assert_eq!(m[y * n + x], m[x * n + y]);
            }
        }
    }

    #[test]
    fn corners_are_mirrored_and_placed_on_each_monitor_edge() {
        let r = 8usize;
        let m = mask(r as u32);
        assert_eq!(alpha_at(&m, r, Corner::TopLeft, 0, 0), 255);
        assert_eq!(alpha_at(&m, r, Corner::TopRight, r - 1, 0), 255);
        assert_eq!(alpha_at(&m, r, Corner::BottomLeft, 0, r - 1), 255);
        assert_eq!(alpha_at(&m, r, Corner::BottomRight, r - 1, r - 1), 255);
        assert_eq!(alpha_at(&m, r, Corner::BottomRight, 0, 0), 0);

        let mon = RECT {
            left: -1920,
            top: 100,
            right: 0,
            bottom: 1180,
        };
        assert_eq!(origin(mon, 8, Corner::TopLeft), POINT { x: -1920, y: 100 });
        assert_eq!(origin(mon, 8, Corner::TopRight), POINT { x: -8, y: 100 });
        assert_eq!(
            origin(mon, 8, Corner::BottomLeft),
            POINT { x: -1920, y: 1172 }
        );
        assert_eq!(
            origin(mon, 8, Corner::BottomRight),
            POINT { x: -8, y: 1172 }
        );
    }

    #[test]
    fn radius_scales_with_dpi_and_never_exceeds_half_the_screen() {
        let mon = RECT {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1600,
        };
        assert_eq!(physical_radius(12, 96, mon), 12);
        assert_eq!(physical_radius(12, 144, mon), 18);
        assert_eq!(physical_radius(12, 192, mon), 24);
        let tiny = RECT {
            left: 0,
            top: 0,
            right: 20,
            bottom: 10,
        };
        assert_eq!(physical_radius(48, 96, tiny), 5);
    }
}
