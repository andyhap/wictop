//! Menyembunyikan popup bawaan Windows (OSD Volume/Kecerahan & banner notifikasi toast) secara
//! event-driven selama wictop berjalan, sehingga semuanya ditangani langsung oleh wictop.
//!
//! Menggunakan 3 `SetWinEventHook` out-of-context (`SHOW`, `LOCATIONCHANGE`, `UNCLOAKED`) dan
//! memindahkan popup ke luar layar (`-32000, -32000`) + `SW_HIDE` agar Windows tidak bisa
//! membuatnya berkedip saat menganimasikan ulang posisinya. 0% CPU saat diam, tanpa mengubah
//! registry, tanpa menyentuh taskbar bawah, dan otomatis pulih saat wictop ditutup.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
    SetThreadPriority, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    THREAD_PRIORITY_HIGHEST,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, FindWindowExW, GetClassNameW, GetMessageW, GetWindowRect, GetWindowTextW,
    GetWindowThreadProcessId, IsWindow, PeekMessageW, PostThreadMessageW, SetWindowPos,
    ShowWindowAsync, EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_SHOW, EVENT_OBJECT_UNCLOAKED, MSG,
    OBJID_WINDOW, PM_NOREMOVE, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    SW_HIDE, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_QUIT,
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

/// Jendela Windows yang kita pindah ke luar layar + posisi aslinya, untuk dikembalikan saat
/// penyembunyian dimatikan, wictop keluar, atau panic (global agar hook panic bisa memakainya).
static MOVED: Mutex<Vec<(isize, RECT)>> = Mutex::new(Vec::new());

static HIDE_OSD: AtomicBool = AtomicBool::new(false);
static HIDE_TOASTS: AtomicBool = AtomicBool::new(false);
/// Thread hook khusus: (id thread, handle). Hook out-of-context dikirim lewat antrean pesan thread
/// pemasangnya; di thread UI, callback bisa tertunda satu frame saat pill/menu sedang beranimasi
/// (cukup untuk membuat flyout Windows sempat tampil sekejap saat volume diubah cepat).
static WORKER: Mutex<Option<(u32, std::thread::JoinHandle<()>)>> = Mutex::new(None);

/// Aktifkan atau nonaktifkan penyembunyian popup bawaan Windows secara langsung.
pub fn configure(hide_osd: bool, hide_toasts: bool) {
    HIDE_OSD.store(hide_osd, Ordering::Release);
    HIDE_TOASTS.store(hide_toasts, Ordering::Release);
    let want = hide_osd || hide_toasts;
    let active = WORKER.lock().is_ok_and(|w| w.is_some());
    if want && !active {
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("wictop-suppress".into())
            .spawn(move || hook_thread(&tx));
        if let (Ok(handle), Ok(tid)) = (spawned, rx.recv()) {
            if let Ok(mut w) = WORKER.lock() {
                *w = Some((tid, handle));
            }
        }
    } else if !want && active {
        stop();
    } else if !hide_osd || !hide_toasts {
        // Salah satu dimatikan: kembalikan yang sempat dipindah (yang masih dipakai akan
        // disembunyikan lagi saat muncul berikutnya).
        restore_moved();
    }
}

fn hook_thread(tx: &std::sync::mpsc::Sender<u32>) {
    // SAFETY: hook dipasang, dipompa, dan dilepas di thread ini saja.
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        let hooks = EVENTS.map(|ev| {
            SetWinEventHook(
                ev,
                ev,
                None,
                Some(on_event),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        });
        // Pastikan antrean pesan ada sebelum id thread diumumkan (PostThreadMessage butuh itu).
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        let _ = tx.send(GetCurrentThreadId());
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            DispatchMessageW(&msg);
        }
        for h in hooks {
            if !h.is_invalid() {
                let _ = UnhookWinEvent(h);
            }
        }
    }
}

/// Lepas semua hook dan kembalikan jendela Windows yang kita pindahkan (dipanggil saat wictop
/// keluar, saat logoff, dan saat penyembunyian dimatikan dari Settings).
pub fn stop() {
    HIDE_OSD.store(false, Ordering::Release);
    HIDE_TOASTS.store(false, Ordering::Release);
    let worker = WORKER.lock().ok().and_then(|mut w| w.take());
    if let Some((tid, handle)) = worker {
        // SAFETY: WM_QUIT ke thread hook kita sendiri.
        unsafe {
            let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        let _ = handle.join();
    }
    restore_moved();
}

/// Kembalikan jendela yang masih berada di posisi luar layar kita ke posisi aslinya, tanpa
/// menampilkannya (Windows sendiri yang menampilkan saat popup berikutnya muncul).
pub fn restore_moved() {
    let moved = MOVED
        .lock()
        .map(|mut v| std::mem::take(&mut *v))
        .unwrap_or_default();
    for (raw, orig) in moved {
        let hwnd = HWND(raw as *mut core::ffi::c_void);
        // SAFETY: jendela milik proses lain; IsWindow/GetWindowRect/SetWindowPos aman untuk HWND
        // yang mungkin sudah tidak ada.
        unsafe {
            if !IsWindow(Some(hwnd)).as_bool() {
                continue;
            }
            let mut r = RECT::default();
            if GetWindowRect(hwnd, &mut r).is_ok() && r.left <= -30_000 {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    orig.left,
                    orig.top,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
                );
            }
        }
    }
}

/// Ingat posisi asli jendela sebelum dipindah (sekali per jendela; diperbarui bila Windows
/// memindahkannya ke posisi baru di layar).
fn remember(hwnd: HWND, r: RECT) {
    if let Ok(mut v) = MOVED.lock() {
        let raw = hwnd.0 as isize;
        match v.iter_mut().find(|(h, _)| *h == raw) {
            Some(slot) => slot.1 = r,
            None => v.push((raw, r)),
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
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    time: u32,
) {
    if id_object != OBJID_WINDOW.0 || id_child != 0 || hwnd.is_invalid() {
        return;
    }
    let want_osd = HIDE_OSD.load(Ordering::Acquire);
    let want_toasts = HIDE_TOASTS.load(Ordering::Acquire);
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
        if event == EVENT_OBJECT_SHOW || event == EVENT_OBJECT_UNCLOAKED {
            let mut r = RECT::default();
            let _ = GetWindowRect(hwnd, &mut r);
            log::event(event, hwnd, &class, "", &r, time, "other-class");
        }
        return;
    }

    // Sudah di luar layar: hentikan agar tidak memicu LOCATIONCHANGE berulang.
    let mut r = RECT::default();
    if GetWindowRect(hwnd, &mut r).is_err() || r.left <= -30_000 {
        log::event(event, hwnd, &class, "", &r, time, "offscreen-skip");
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
        remember(hwnd, r);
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
    let verdict = match (matched, hide) {
        (Some(Target::Toast), true) => "HIDE toast",
        (Some(Target::Osd), true) => "HIDE osd",
        (Some(_), false) => "match-not-wanted",
        (None, _) => "no-match",
    };
    log::event(event, hwnd, &class, &title, &r, time, verdict);
}

/// Catatan diagnosis (hanya dengan `WICTOP_SUPPRESS_LOG=1`) ke `%TEMP%\wictop-suppress.log`:
/// setiap event untuk kelas OSD/toast, rect, keputusan, dan latensi sejak event terjadi.
mod log {
    use std::io::Write;
    use std::sync::OnceLock;

    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::UI::WindowsAndMessaging::{
        IsWindowVisible, EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_SHOW, EVENT_OBJECT_UNCLOAKED,
    };

    fn on() -> bool {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| std::env::var_os("WICTOP_SUPPRESS_LOG").is_some_and(|v| v != "0"))
    }

    pub fn event(
        ev: u32,
        hwnd: HWND,
        class: &str,
        title: &str,
        r: &RECT,
        time: u32,
        verdict: &str,
    ) {
        if !on() {
            return;
        }
        let name = match ev {
            EVENT_OBJECT_SHOW => "SHOW",
            EVENT_OBJECT_LOCATIONCHANGE => "LOC",
            EVENT_OBJECT_UNCLOAKED => "UNCLOAK",
            _ => "?",
        };
        // SAFETY: tanpa prasyarat.
        let (now, visible) = unsafe { (GetTickCount(), IsWindowVisible(hwnd).as_bool()) };
        static START: OnceLock<std::time::Instant> = OnceLock::new();
        let us = START
            .get_or_init(std::time::Instant::now)
            .elapsed()
            .as_micros();
        let line = format!(
            "{now} t={us}us lat={}ms {name} {:#x} {class} \"{title}\" [{},{} {}x{}] vis={visible} -> {verdict}\n",
            now.wrapping_sub(time),
            hwnd.0 as usize,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
        );
        let path = std::env::temp_dir().join("wictop-suppress.log");
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = f.write_all(line.as_bytes());
        }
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
