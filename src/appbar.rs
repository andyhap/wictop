//! Reservasi ruang di tepi atas monitor utama lewat SHAppBarMessage. Taskbar/dock bawah tidak disentuh.

use std::cell::Cell;
use std::sync::atomic::{AtomicIsize, Ordering};

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::Shell::{
    SHAppBarMessage, ABE_TOP, ABM_ACTIVATE, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS,
    ABM_WINDOWPOSCHANGED, APPBARDATA,
};

/// HWND yang sedang terdaftar, untuk dilepas dari panic hook.
static REGISTERED: AtomicIsize = AtomicIsize::new(0);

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
                REGISTERED.store(self.hwnd.0 as isize, Ordering::SeqCst);
            }
        }
        self.registered.get()
    }

    /// Explorer yang restart sudah lupa semua AppBar: buang status lokal lalu daftar ulang.
    pub fn forget(&self) {
        self.registered.set(false);
    }

    /// Memesan strip setinggi `height` piksel fisik dan mengembalikan area yang diberikan shell.
    pub fn reserve(&self, height: i32) -> RECT {
        let monitor = primary_monitor();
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
            release();
        }
    }
}

impl Drop for AppBar {
    fn drop(&mut self) {
        self.remove();
    }
}

/// Aman dipanggil berkali-kali.
pub fn release() {
    let hwnd = REGISTERED.swap(0, Ordering::SeqCst);
    if hwnd != 0 {
        send(ABM_REMOVE, &mut data(HWND(hwnd as *mut _)));
    }
}

fn primary_monitor() -> RECT {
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
fn strip(area: RECT, height: i32) -> RECT {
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
