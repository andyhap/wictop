//! Reservasi ruang di tepi atas monitor lewat SHAppBarMessage. Taskbar/dock bawah tidak disentuh.
//! Mendukung banyak monitor; semua AppBar terdaftar dicatat dalam tabel atomik tetap agar
//! panic hook dan setiap jalur keluar selalu melepas semua reservasi.

use std::cell::Cell;
use std::sync::atomic::{AtomicIsize, Ordering};

use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, HDC, HMONITOR, MONITORINFO,
    MONITORINFOEXW, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::Shell::{
    SHAppBarMessage, ABE_TOP, ABM_ACTIVATE, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS,
    ABM_WINDOWPOSCHANGED, APPBARDATA,
};

use crate::system::from_wide;

/// Hingga 16 HWND AppBar terdaftar (tanpa mutex: aman dari panic hook).
const MAX_BARS: usize = 16;
static REGISTERED: [AtomicIsize; MAX_BARS] = [const { AtomicIsize::new(0) }; MAX_BARS];

/// Informasi satu monitor yang terpasang.
#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    pub rect: RECT,
    pub primary: bool,
    pub device: String,
}

fn track(hwnd: HWND) {
    let raw = hwnd.0 as isize;
    if raw == 0 {
        return;
    }
    for slot in &REGISTERED {
        if slot.load(Ordering::Relaxed) == raw {
            return;
        }
    }
    for slot in &REGISTERED {
        if slot
            .compare_exchange(0, raw, Ordering::SeqCst, Ordering::Relaxed)
            .is_ok()
        {
            return;
        }
    }
}

fn untrack(hwnd: HWND) {
    let raw = hwnd.0 as isize;
    if raw == 0 {
        return;
    }
    for slot in &REGISTERED {
        let _ = slot.compare_exchange(raw, 0, Ordering::SeqCst, Ordering::Relaxed);
    }
}

fn data(hwnd: HWND) -> APPBARDATA {
    APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        ..Default::default()
    }
}

fn send(message: u32, data: &mut APPBARDATA) -> usize {
    // SAFETY: `data` valid selama panggilan dan cbSize sudah diisi.
    unsafe { SHAppBarMessage(message, data) }
}

pub struct AppBar {
    hwnd: HWND,
    registered: Cell<bool>,
}

impl AppBar {
    pub fn new(hwnd: HWND) -> Self {
        Self {
            hwnd,
            registered: Cell::new(false),
        }
    }

    pub fn register(&self, callback_message: u32) -> bool {
        if !self.registered.get() {
            let mut d = data(self.hwnd);
            d.uCallbackMessage = callback_message;
            let ok = send(ABM_NEW, &mut d) != 0;
            self.registered.set(ok);
            if ok {
                track(self.hwnd);
            }
        }
        self.registered.get()
    }

    /// Explorer yang restart sudah lupa semua AppBar: buang status lokal lalu daftar ulang.
    pub fn forget(&self) {
        self.registered.set(false);
        untrack(self.hwnd);
    }

    /// Memesan strip setinggi `height` piksel fisik di monitor utama.
    pub fn reserve(&self, height: i32) -> RECT {
        self.reserve_on(primary_monitor(), height)
    }

    /// Memesan strip setinggi `height` piksel fisik di monitor `monitor`.
    pub fn reserve_on(&self, monitor: RECT, height: i32) -> RECT {
        let mut d = data(self.hwnd);
        d.uEdge = ABE_TOP;
        d.rc = strip(monitor, height);
        if self.registered.get() {
            send(ABM_QUERYPOS, &mut d);
            d.rc = strip(
                RECT {
                    top: d.rc.top,
                    ..monitor
                },
                height,
            );
            send(ABM_SETPOS, &mut d);
        }
        d.rc
    }

    pub fn activate(&self) {
        if self.registered.get() {
            send(ABM_ACTIVATE, &mut data(self.hwnd));
        }
    }

    pub fn window_pos_changed(&self) {
        if self.registered.get() {
            send(ABM_WINDOWPOSCHANGED, &mut data(self.hwnd));
        }
    }

    pub fn remove(&self) {
        if self.registered.replace(false) {
            untrack(self.hwnd);
            send(ABM_REMOVE, &mut data(self.hwnd));
        }
    }
}

impl Drop for AppBar {
    fn drop(&mut self) {
        self.remove();
    }
}

/// Lepas semua AppBar terdaftar (dipanggil dari panic hook). Aman dipanggil berkali-kali.
pub fn release() {
    for slot in &REGISTERED {
        let hwnd = slot.swap(0, Ordering::SeqCst);
        if hwnd != 0 {
            send(ABM_REMOVE, &mut data(HWND(hwnd as *mut _)));
        }
    }
}

/// Daftar semua monitor yang terpasang saat ini.
pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn visit(hmon: HMONITOR, _: HDC, _: *mut RECT, lparam: LPARAM) -> BOOL {
        // SAFETY: lparam menunjuk Vec<Monitor> milik pemanggil selama enumerasi sinkron.
        let out = unsafe { &mut *(lparam.0 as *mut Vec<Monitor>) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(hmon, &mut info.monitorInfo as *mut MONITORINFO) }.as_bool() {
            const MONITORINFOF_PRIMARY: u32 = 1;
            out.push(Monitor {
                rect: info.monitorInfo.rcMonitor,
                primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
                device: from_wide(&info.szDevice),
            });
        }
        true.into()
    }
    let mut out = Vec::new();
    // SAFETY: `out` hidup selama enumerasi sinkron.
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(visit),
            LPARAM(&mut out as *mut Vec<Monitor> as isize),
        );
    }
    out
}

pub fn primary_monitor() -> RECT {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` diinisialisasi dengan cbSize yang benar.
    unsafe {
        let monitor = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        let _ = GetMonitorInfoW(monitor, &mut info);
    }
    info.rcMonitor
}

/// Strip selebar `area` mulai dari tepi atasnya.
pub fn strip(area: RECT, height: i32) -> RECT {
    RECT {
        bottom: area.top + height,
        ..area
    }
}

/// Jendela di dalam strip: diberi jarak atas dan samping (bar mengambang).
pub fn inset(strip: RECT, top: i32, side: i32) -> RECT {
    RECT {
        left: strip.left + side,
        top: strip.top + top,
        right: strip.right - side,
        bottom: strip.bottom,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_and_inset() {
        let monitor = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let s = strip(monitor, 36);
        assert_eq!((s.left, s.top, s.right, s.bottom), (0, 0, 1920, 36));
        let w = inset(s, 8, 12);
        assert_eq!((w.left, w.top, w.right, w.bottom), (12, 8, 1908, 36));
    }
}
