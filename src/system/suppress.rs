//! Menyembunyikan popup bawaan Windows (OSD Volume/Kecerahan & banner notifikasi toast) secara
//! event-driven selama wictop berjalan, sehingga semuanya ditangani langsung oleh wictop.
//!
//! Menggunakan 3 `SetWinEventHook` out-of-context (`SHOW`, `LOCATIONCHANGE`, `UNCLOAKED`) dan
//! memindahkan popup ke luar layar (`-32000, -32000`) + `SW_HIDE` agar Windows tidak bisa
//! membuatnya berkedip saat menganimasikan ulang posisinya. 0% CPU saat diam, tanpa mengubah
//! registry, tanpa menyentuh taskbar bawah, dan otomatis pulih saat wictop ditutup.

use std::cell::Cell;
use std::path::Path;

use windows::Win32::Foundation::{CloseHandle, HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetClassNameW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
    SetWindowPos, ShowWindowAsync, EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_SHOW,
    EVENT_OBJECT_UNCLOAKED, OBJID_WINDOW, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOSIZE,
    SWP_NOZORDER, SW_HIDE, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    Toast,
    Osd,
}

const EVENTS: [u32; 3] = [
    EVENT_OBJECT_SHOW,
    EVENT_OBJECT_LOCATIONCHANGE,
    EVENT_OBJECT_UNCLOAKED,
];

thread_local! {
    static HOOKS: Cell<[HWINEVENTHOOK; 3]> = const {
        Cell::new([
            HWINEVENTHOOK(std::ptr::null_mut()),
            HWINEVENTHOOK(std::ptr::null_mut()),
            HWINEVENTHOOK(std::ptr::null_mut()),
        ])
    };
    static HIDE_OSD: Cell<bool> = const { Cell::new(false) };
    static HIDE_TOASTS: Cell<bool> = const { Cell::new(false) };
}

/// Aktifkan atau nonaktifkan penyembunyian popup bawaan Windows secara langsung.
pub fn configure(hide_osd: bool, hide_toasts: bool) {
    HIDE_OSD.set(hide_osd);
    HIDE_TOASTS.set(hide_toasts);
    let want = hide_osd || hide_toasts;
    let current = HOOKS.get();
    let active = current.iter().any(|h| !h.0.is_null());
    if want && !active {
        let mut next = [HWINEVENTHOOK(std::ptr::null_mut()); 3];
        for (slot, &ev) in next.iter_mut().zip(EVENTS.iter()) {
            // SAFETY: hook out-of-context di thread UI; dilepas lewat `stop()`.
            *slot = unsafe {
                SetWinEventHook(
                    ev,
                    ev,
                    None,
                    Some(on_event),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                )
            };
        }
        HOOKS.set(next);
    } else if !want && active {
        stop();
    }
}

/// Lepas semua hook (dipanggil saat wictop keluar).
pub fn stop() {
    HIDE_OSD.set(false);
    HIDE_TOASTS.set(false);
    let hooks = HOOKS.replace([HWINEVENTHOOK(std::ptr::null_mut()); 3]);
    for h in hooks {
        if !h.0.is_null() {
            // SAFETY: handle berasal dari SetWinEventHook pada thread ini.
            unsafe {
                let _ = UnhookWinEvent(h);
            }
        }
    }
}

/// Klasifikasi murni (dipakai juga oleh unit test) apakah jendela ini adalah toast banner atau
/// OSD volume/kecerahan bawaan Windows. Tidak pernah cocok dengan taskbar, Alt+Tab, atau Start.
pub fn classify(
    class: &str,
    title: &str,
    proc_lower: &str,
    has_directui_child: bool,
    dip_w: f32,
    dip_h: f32,
    in_lower_half: bool,
) -> Option<Target> {
    if class == "Windows.UI.Core.CoreWindow" {
        let t = title.trim().to_ascii_lowercase();
        let is_shell = matches!(proc_lower, "shellexperiencehost.exe" | "shellhost.exe");
        if is_shell
            && (t == "new notification"
                || t == "pemberitahuan baru"
                || ((t.contains("notification") || t.contains("pemberitahuan"))
                    && !t.contains("center")
                    && !t.contains("pusat")))
        {
            return Some(Target::Toast);
        }
        return None;
    }

    if class == "NativeHWNDHost" && has_directui_child && proc_lower == "explorer.exe" {
        return Some(Target::Osd);
    }

    if class == "XamlExplorerHostIslandWindow"
        && title.trim().is_empty()
        && proc_lower == "explorer.exe"
        && in_lower_half
        && (100.0..=420.0).contains(&dip_w)
        && (30.0..=160.0).contains(&dip_h)
    {
        return Some(Target::Osd);
    }

    None
}

unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if id_object != OBJID_WINDOW.0 || id_child != 0 || hwnd.is_invalid() {
        return;
    }
    let want_osd = HIDE_OSD.get();
    let want_toasts = HIDE_TOASTS.get();
    if !want_osd && !want_toasts {
        return;
    }

    // Jalur cepat: hanya cek 3 kelas jendela milik OSD/toast Windows.
    let mut cls_buf = [0u16; 64];
    let cls_len = GetClassNameW(hwnd, &mut cls_buf) as usize;
    if cls_len == 0 {
        return;
    }
    let class = String::from_utf16_lossy(&cls_buf[..cls_len]);
    let interesting = (want_toasts && class == "Windows.UI.Core.CoreWindow")
        || (want_osd && (class == "XamlExplorerHostIslandWindow" || class == "NativeHWNDHost"));
    if !interesting {
        return;
    }

    // Sudah di luar layar: hentikan agar tidak memicu LOCATIONCHANGE berulang.
    let mut r = RECT::default();
    if GetWindowRect(hwnd, &mut r).is_err() || r.left <= -30_000 {
        return;
    }

    let mut title_buf = [0u16; 128];
    let title_len = GetWindowTextW(hwnd, &mut title_buf) as usize;
    let title = String::from_utf16_lossy(&title_buf[..title_len]);

    let proc_lower = process_exe_lower(hwnd).unwrap_or_default();
    let has_directui = class == "NativeHWNDHost"
        && FindWindowExW(Some(hwnd), None, windows::core::w!("DirectUIHWND"), None)
            .is_ok_and(|c| !c.is_invalid());

    let dpi = GetDpiForWindow(hwnd);
    let scale = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
    let dip_w = (r.right - r.left) as f32 / scale;
    let dip_h = (r.bottom - r.top) as f32 / scale;
    let mid_y = (r.top + r.bottom) / 2;
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    let in_lower_half = if GetMonitorInfoW(mon, &mut mi).as_bool() {
        mid_y >= (mi.rcMonitor.top + mi.rcMonitor.bottom) / 2
    } else {
        false
    };

    let matched = classify(
        &class,
        &title,
        &proc_lower,
        has_directui,
        dip_w,
        dip_h,
        in_lower_half,
    );
    let hide = match matched {
        Some(Target::Toast) => want_toasts,
        Some(Target::Osd) => want_osd,
        None => false,
    };
    if hide {
        let _ = SetWindowPos(
            hwnd,
            None,
            -32_000,
            -32_000,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
        );
        let _ = ShowWindowAsync(hwnd, SW_HIDE);
    }
}

unsafe fn process_exe_lower(hwnd: HWND) -> Option<String> {
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 {
        return None;
    }
    let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
    let mut buf = [0u16; 260];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(
        handle,
        PROCESS_NAME_WIN32,
        windows::core::PWSTR(buf.as_mut_ptr()),
        &mut len,
    )
    .is_ok();
    let _ = CloseHandle(handle);
    if !ok {
        return None;
    }
    let full = String::from_utf16_lossy(&buf[..len as usize]);
    Path::new(&full)
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_osd_and_toast_without_touching_shell_ui() {
        assert_eq!(
            classify(
                "Windows.UI.Core.CoreWindow",
                "New notification",
                "shellexperiencehost.exe",
                false,
                364.0,
                110.0,
                true
            ),
            Some(Target::Toast)
        );
        assert_eq!(
            classify(
                "Windows.UI.Core.CoreWindow",
                "Pemberitahuan baru",
                "shellhost.exe",
                false,
                364.0,
                110.0,
                true
            ),
            Some(Target::Toast)
        );
        assert_eq!(
            classify(
                "Windows.UI.Core.CoreWindow",
                "Notification Center",
                "shellexperiencehost.exe",
                false,
                380.0,
                900.0,
                true
            ),
            None
        );
        assert_eq!(
            classify(
                "XamlExplorerHostIslandWindow",
                "",
                "explorer.exe",
                false,
                200.0,
                52.0,
                true
            ),
            Some(Target::Osd)
        );
        assert_eq!(
            classify(
                "XamlExplorerHostIslandWindow",
                "Task Switching",
                "explorer.exe",
                false,
                200.0,
                52.0,
                true
            ),
            None
        );
        assert_eq!(
            classify(
                "Shell_TrayWnd",
                "",
                "explorer.exe",
                false,
                1920.0,
                48.0,
                true
            ),
            None
        );
        assert_eq!(
            classify(
                "NativeHWNDHost",
                "",
                "explorer.exe",
                true,
                120.0,
                140.0,
                false
            ),
            Some(Target::Osd)
        );
    }
}
