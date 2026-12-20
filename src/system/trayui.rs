//! Aksi asli ikon tray (klik kiri = Invoke, klik kanan = menu konteks milik aplikasi) lewat
//! UI Automation pada area notifikasi Windows 11, tanpa injeksi dan tanpa mengubah taskbar.
//!
//! Di Windows 11 ikon yang tersembunyi hanya ada di flyout overflow ("Show hidden icons") dan
//! jendela flyout itu baru dibuat saat dibuka. Karena itu, hanya saat pengguna memilih item di
//! dropdown wictop, flyout dibuka sesaat, dipindah ke luar layar begitu muncul, aksi dijalankan,
//! lalu flyout ditutup lagi. Posisi asli flyout dikembalikan di semua jalur (sukses, gagal,
//! batas waktu); salinannya juga dicatat di `MOVED` agar ikut dipulihkan saat wictop keluar.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::core::{w, Interface, BSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, POINT, RECT, WAIT_OBJECT_0};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, IUIAutomation, IUIAutomationElement, IUIAutomationElement3,
    IUIAutomationInvokePattern, SetWinEventHook, TreeScope_Descendants, UIA_AutomationIdPropertyId,
    UIA_ClassNamePropertyId, UIA_InvokePatternId, UnhookWinEvent, HWINEVENTHOOK,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, DispatchMessageW, FindWindowW, GetAncestor, GetClassNameW,
    GetCursorPos, GetForegroundWindow, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId,
    IsWindow, IsWindowVisible, MsgWaitForMultipleObjects, PeekMessageW, SetForegroundWindow,
    SetWindowPos, TranslateMessage, EVENT_OBJECT_HIDE, EVENT_OBJECT_LOCATIONCHANGE,
    EVENT_OBJECT_SHOW, EVENT_SYSTEM_MENUPOPUPEND, EVENT_SYSTEM_MENUPOPUPSTART, GA_ROOT, GWL_STYLE,
    MSG, OBJID_WINDOW, PM_REMOVE, QS_ALLINPUT, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WS_POPUP,
};

const OVERFLOW_CLASS: windows::core::PCWSTR = w!("TopLevelWindowForOverflowXamlIsland");
const OFFSCREEN: i32 = -32_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    /// Klik kiri: pola Invoke pada tombol ikon (Windows meneruskannya ke aplikasi).
    Left,
    /// Klik kanan: `ShowContextMenu` (Windows meminta aplikasi menampilkan menunya sendiri).
    Right,
}

/// Hasil aksi, untuk ditampilkan jujur bila ikon tidak terjangkau.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Ikon ditemukan di area tray yang terlihat.
    DoneVisible(String),
    /// Ikon ditemukan di flyout overflow yang dibuka sesaat.
    DoneOverflow(String),
    NotFound,
    Failed(String),
}

/// Flyout overflow yang sedang kita pindahkan + posisi aslinya (dipulihkan juga saat keluar).
static MOVED: Mutex<Option<(isize, RECT)>> = Mutex::new(None);

/// Nama tombol UIA cocok dengan salah satu petunjuk (nama tampilan, tooltip, nama exe)?
/// Perbandingan tanpa huruf besar, hanya baris pertama nama, petunjuk minimal 3 huruf.
pub fn matches(uia_name: &str, hints: &[String]) -> bool {
    let name = normalize(uia_name.lines().next().unwrap_or(""));
    if name.is_empty() {
        return false;
    }
    hints.iter().any(|h| {
        let h = normalize(h);
        // Deskripsi exe sering berakhiran " Tray" ("Vanguard Tray") sedangkan tombolnya tidak
        // ("Riot Vanguard"): coba juga tanpa akhiran itu.
        let short = h.strip_suffix(" tray").unwrap_or(&h).trim().to_string();
        let hit = [h.as_str(), short.as_str()].into_iter().any(|h| {
            // Nama tombol memuat petunjuk ("Tailscale: Connected…" ⊇ "tailscale"), atau petunjuk
            // yang lebih panjang memuat nama tombol (deskripsi exe ⊇ nama tombol).
            h.chars().count() >= 3
                && (name.contains(h) || (name.chars().count() >= 5 && h.contains(name.as_str())))
        });
        hit
    })
}

/// Huruf kecil, tanpa simbol merek (®, ™, ©) dan spasi ganda: nama tombol "Intel® Driver …"
/// harus cocok dengan ProductName "Intel Driver …".
fn normalize(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .filter(|c| !matches!(c, '®' | '™' | '©'))
        .collect::<String>()
        .to_lowercase();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Jejak waktu per langkah (`WICTOP_TRAY_TRACE=1` → `%TEMP%\\wictop-tray-trace.log`).
fn trace(start: Instant, step: &str) {
    use std::io::Write;
    if std::env::var_os("WICTOP_TRAY_TRACE").is_none() {
        return;
    }
    let path = std::env::temp_dir().join("wictop-tray-trace.log");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{:>6} ms  {step}", start.elapsed().as_millis());
    }
}

/// Jalankan aksi pada ikon tray yang cocok dengan `hints`. Memblokir hingga ~1,5 s; panggil di
/// thread pekerja (bukan thread UI).
pub fn perform(hints: &[String], action: Action) -> Outcome {
    // SAFETY: COM MTA di thread pekerja ini; dilepas di akhir.
    let init = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
    let t0 = Instant::now();
    let prev = focus_before_action();
    trace(t0, "focus recorded");
    let out = run(hints, action, prev, t0).unwrap_or_else(|e| Outcome::Failed(e.message()));
    trace(t0, &format!("run done: {out:?}"));
    restore_overflow();
    give_back_focus(prev, action);
    trace(t0, "focus given back");
    if init {
        // SAFETY: pasangan CoInitializeEx di atas.
        unsafe { CoUninitialize() };
    }
    out
}

fn run(
    hints: &[String],
    action: Action,
    prev: HWND,
    t0: Instant,
) -> windows::core::Result<Outcome> {
    // SAFETY: panggilan COM/Win32 standar; elemen UIA dipakai di thread ini saja.
    unsafe {
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
        let tray = FindWindowW(w!("Shell_TrayWnd"), None)?;
        let tray_el = uia.ElementFromHandle(tray)?;
        let mut explorer = 0u32;
        GetWindowThreadProcessId(tray, Some(&mut explorer));
        // Pengguna baru saja mengklik dropdown wictop, jadi wictop yang memegang hak foreground.
        // Teruskan ke explorer supaya ia (dan aplikasi tray lewat explorer) boleh menampilkan menu
        // di depan; tanpa ini, saat foreground terkunci menu bisa tertunda beberapa detik.
        let _ = AllowSetForegroundWindow(explorer);
        // Klik kanan: pantau menu popup Win32 yang muncul (milik aplikasi) selama aksi ini saja.
        MENU.set(MenuWatch::default());
        let _menu_hook = (action == Action::Right).then(|| {
            Unhook1(SetWinEventHook(
                EVENT_SYSTEM_MENUPOPUPSTART,
                EVENT_SYSTEM_MENUPOPUPEND,
                None,
                Some(on_menu),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            ))
        });

        trace(t0, "uia ready");
        // 1) Ikon yang sudah terlihat di taskbar: langsung.
        let visible = find_item(&uia, &tray_el, hints)?;
        trace(t0, "searched taskbar");
        if let Some((el, name)) = visible {
            act(&el, action)?;
            return Ok(Outcome::DoneVisible(name));
        }

        // 2) Flyout overflow sudah dibuka pengguna: pakai apa adanya, jangan dipindah.
        if let Ok(h) = FindWindowW(OVERFLOW_CLASS, None) {
            if IsWindowVisible(h).as_bool() {
                if let Some((el, name)) = find_item(&uia, &uia.ElementFromHandle(h)?, hints)? {
                    act(&el, action)?;
                    return Ok(Outcome::DoneOverflow(name));
                }
                return Ok(Outcome::NotFound);
            }
        }

        // 3) Buka flyout sesaat di luar layar.
        let Some(chevron) = find_chevron(&uia, &tray_el)? else {
            return Ok(Outcome::NotFound);
        };
        let hooks = [EVENT_OBJECT_SHOW, EVENT_OBJECT_LOCATIONCHANGE].map(|ev| {
            SetWinEventHook(
                ev,
                ev,
                None,
                Some(on_event),
                explorer,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        });
        let _unhook = Unhook(hooks);
        // Penjaga terpisah: bila wictop dimatikan paksa selagi flyout tersembunyi di luar layar,
        // ia menutup flyout itu supaya chevron Windows tetap sekali klik.
        spawn_guard(prev);
        trace(t0, "guard spawned");
        invoke(&chevron)?;
        trace(t0, "chevron invoked");

        let deadline = Instant::now() + Duration::from_millis(900);
        let mut found = None;
        while Instant::now() < deadline {
            pump(Duration::from_millis(15));
            if let Ok(h) = FindWindowW(OVERFLOW_CLASS, None) {
                hide_overflow(h);
                if let Some(hit) = find_item(&uia, &uia.ElementFromHandle(h)?, hints)? {
                    found = Some(hit);
                    break;
                }
            }
        }
        let Some((el, name)) = found else {
            close_overflow(&chevron);
            return Ok(Outcome::NotFound);
        };
        // Klik kanan: pantau jendela popup aplikasi (menu WinForms/XAML, bukan milik explorer) yang
        // muncul sesudah aksi; begitu semuanya hilang, menu selesai dan flyout bisa ditutup.
        POPUPS.with_borrow_mut(|p| {
            *p = PopupWatch {
                explorer,
                ..Default::default()
            }
        });
        let _popup_hook = (action == Action::Right).then(|| {
            Unhook1(SetWinEventHook(
                EVENT_OBJECT_SHOW,
                EVENT_OBJECT_HIDE,
                None,
                Some(on_popup),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            ))
        });
        trace(t0, "item found");
        let acted = act(&el, action);
        trace(t0, "acted");
        if action == Action::Right {
            // Menu konteks aplikasi sedang terbuka: menutup flyout lewat chevron akan memindah fokus
            // dan menutup menu itu. Biarkan flyout (tetap di luar layar) tertutup sendiri saat menu
            // selesai dipakai; batas 15 s, setelah itu ditutup paksa lewat chevron.
            // Bila menunya menu Win32 (#32768), flyout ditutup begitu menu selesai, supaya chevron
            // Windows tidak perlu diklik dua kali.
            // Menu non-Win32 (WinForms, XAML) tidak memicu event menu, tetapi aplikasinya memegang
            // foreground selama menu terbuka; begitu foreground kembali ke taskbar, menu sudah selesai.
            let end = Instant::now() + Duration::from_secs(15);
            let mut app_focused = false;
            while Instant::now() < end && overflow_open() {
                let m = MENU.get();
                if m.seen && m.open <= 0 {
                    break;
                }
                let fg = GetForegroundWindow();
                if !fg.is_invalid() && !is_shell_tray(fg) {
                    app_focused = true;
                } else if app_focused && is_shell_tray(fg) {
                    break;
                }
                if POPUPS.with_borrow(|p| p.seen && p.open.is_empty()) {
                    break;
                }
                pump(Duration::from_millis(50));
            }
        } else {
            // Beri waktu aplikasi menerima pesan dari Windows sebelum flyout ditutup.
            pump(Duration::from_millis(120));
        }
        trace(t0, "wait done");
        close_overflow(&chevron);
        acted?;
        Ok(Outcome::DoneOverflow(name))
    }
}

/// Invoke lewat UI Automation menjadikan taskbar jendela foreground dan memberi chevron fokus
/// keyboard (tooltip "Show hidden icons" lalu tertinggal di layar). Bila sesudah aksi fokus masih
/// di taskbar, kembalikan ke jendela sebelumnya. Klik kiri diberi waktu dulu, karena aplikasi
/// biasanya membuka jendelanya sendiri sesaat kemudian dan jendela itu harus tetap di depan.
fn give_back_focus(prev: HWND, action: Action) {
    // SAFETY: hanya membaca kelas jendela dan memanggil SetForegroundWindow pada jendela yang ada.
    unsafe {
        if prev.is_invalid() || !IsWindow(Some(prev)).as_bool() || is_shell_tray(prev) {
            return;
        }
        let wait = match action {
            Action::Left => Duration::from_millis(500),
            Action::Right => Duration::ZERO,
        };
        let end = Instant::now() + wait;
        loop {
            if !is_shell_tray(GetForegroundWindow()) {
                return;
            }
            if Instant::now() >= end {
                break;
            }
            pump(Duration::from_millis(25));
        }
        let _ = SetForegroundWindow(prev);
    }
}

/// Jendela foreground milik pengguna sebelum aksi. Dropdown wictop yang baru diklik masih aktif
/// sesaat lalu mengembalikan fokus ke jendela sebelumnya saat ditutup; tunggu sebentar agar yang
/// dicatat jendela itu, bukan dropdown yang akan hilang.
fn focus_before_action() -> HWND {
    let own = std::process::id();
    let end = Instant::now() + Duration::from_millis(300);
    loop {
        // SAFETY: hanya membaca handle jendela foreground dan pid pemiliknya.
        let (fg, pid) = unsafe {
            let fg = GetForegroundWindow();
            let mut pid = 0u32;
            GetWindowThreadProcessId(fg, Some(&mut pid));
            (fg, pid)
        };
        if pid != own || Instant::now() >= end {
            return fg;
        }
        pump(Duration::from_millis(10));
    }
}

fn spawn_guard(prev: HWND) {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let _ = std::process::Command::new(exe)
        .args([
            "--tray-guard".to_string(),
            std::process::id().to_string(),
            (prev.0 as isize).to_string(),
        ])
        .spawn();
}

/// Proses penjaga (`wictop --tray-guard <pid> <hwnd-fokus>`): menunggu proses wictop `pid`. Bila
/// proses itu berakhir sementara flyout overflow masih terbuka di luar layar, flyout ditutup lewat
/// chevron dan fokus dikembalikan ke jendela pengguna. Keluar sendiri begitu flyout sudah tidak
/// tersembunyi (aksi selesai normal), bila flyout tidak pernah muncul dalam 3 s, atau setelah 30 s.
pub fn guard(pid: u32, prev: HWND) {
    // SAFETY: handle proses hanya untuk menunggu; ditutup sebelum keluar.
    unsafe {
        let Ok(proc) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else {
            return;
        };
        let start = Instant::now();
        let mut seen = false;
        let died = loop {
            if WaitForSingleObject(proc, 100) == WAIT_OBJECT_0 {
                break true;
            }
            let hidden = hidden_overflow();
            if hidden {
                seen = true;
            } else if seen || start.elapsed() > Duration::from_secs(3) {
                break false;
            }
            if start.elapsed() > Duration::from_secs(30) {
                break false;
            }
        };
        let _ = CloseHandle(proc);
        if !died || !hidden_overflow() {
            return;
        }
        let init = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        if let Ok(uia) =
            CoCreateInstance::<_, IUIAutomation>(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
        {
            if let Ok(tray) = FindWindowW(w!("Shell_TrayWnd"), None) {
                if let Ok(Some(chevron)) = uia
                    .ElementFromHandle(tray)
                    .and_then(|el| find_chevron(&uia, &el))
                {
                    let _ = invoke(&chevron);
                    pump(Duration::from_millis(200));
                }
            }
        }
        give_back_focus(prev, Action::Right);
        if init {
            CoUninitialize();
        }
    }
}

/// Flyout overflow terlihat tetapi berada di luar layar (dipindah oleh wictop).
fn hidden_overflow() -> bool {
    // SAFETY: FindWindowW/IsWindowVisible/GetWindowRect tanpa prasyarat.
    unsafe {
        let Ok(h) = FindWindowW(OVERFLOW_CLASS, None) else {
            return false;
        };
        let mut r = RECT::default();
        IsWindowVisible(h).as_bool()
            && GetWindowRect(h, &mut r).is_ok()
            && r.left <= OFFSCREEN + 2_000
    }
}

/// Jendela taskbar/flyout milik shell (bukan jendela aplikasi).
fn is_shell_tray(hwnd: HWND) -> bool {
    if hwnd.is_invalid() {
        return false;
    }
    let mut buf = [0u16; 64];
    // SAFETY: buffer lokal.
    let n = unsafe { GetClassNameW(hwnd, &mut buf) } as usize;
    let class = String::from_utf16_lossy(&buf[..n]);
    matches!(
        class.as_str(),
        "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "TopLevelWindowForOverflowXamlIsland"
    )
}

/// Status menu popup aplikasi selama satu aksi klik kanan.
#[derive(Clone, Copy, Default)]
struct MenuWatch {
    seen: bool,
    open: i32,
}

thread_local! {
    static MENU: std::cell::Cell<MenuWatch> = const { std::cell::Cell::new(MenuWatch { seen: false, open: 0 }) };
}

/// Jendela popup tingkat atas milik aplikasi (bukan explorer) yang tampil selama aksi klik kanan.
#[derive(Default)]
struct PopupWatch {
    explorer: u32,
    seen: bool,
    open: Vec<isize>,
}

thread_local! {
    static POPUPS: std::cell::RefCell<PopupWatch> = std::cell::RefCell::new(PopupWatch::default());
}

unsafe extern "system" fn on_popup(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    if id_object != OBJID_WINDOW.0 || id_child != 0 || hwnd.is_invalid() {
        return;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    POPUPS.with_borrow_mut(|p| {
        if pid == 0 || pid == p.explorer {
            return;
        }
        let key = hwnd.0 as isize;
        if event == EVENT_OBJECT_SHOW {
            let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
            if style & WS_POPUP.0 != 0
                && GetAncestor(hwnd, GA_ROOT) == hwnd
                && !p.open.contains(&key)
            {
                p.seen = true;
                p.open.push(key);
            }
        } else if event == EVENT_OBJECT_HIDE {
            p.open.retain(|&h| h != key);
        }
    });
}

struct Unhook1(HWINEVENTHOOK);

impl Drop for Unhook1 {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: hook dibuat di thread ini.
            unsafe {
                let _ = UnhookWinEvent(self.0);
            }
        }
    }
}

/// Menu konteks aplikasi muncul/selesai. Sebagian aplikasi (mis. Tailscale) menaruh menunya di
/// posisi ikon tray; ikon overflow sedang di luar layar sehingga menu jatuh ke pojok layar. Menu
/// yang muncul jauh dari kursor dipindah ke posisi kursor (di dalam area kerja monitornya).
unsafe extern "system" fn on_menu(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    let mut m = MENU.get();
    if event == EVENT_SYSTEM_MENUPOPUPSTART {
        (m.seen, m.open) = (true, m.open + 1);
        MENU.set(m);
        if !hwnd.is_invalid() {
            place_menu_near_cursor(hwnd);
        }
    } else if event == EVENT_SYSTEM_MENUPOPUPEND {
        m.open -= 1;
        MENU.set(m);
    }
}

unsafe fn place_menu_near_cursor(menu: HWND) {
    let mut cur = POINT::default();
    let mut r = RECT::default();
    if GetCursorPos(&mut cur).is_err() || GetWindowRect(menu, &mut r).is_err() {
        return;
    }
    let near = cur.x >= r.left - 64
        && cur.x <= r.right + 64
        && cur.y >= r.top - 64
        && cur.y <= r.bottom + 64;
    if near {
        return;
    }
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !GetMonitorInfoW(MonitorFromPoint(cur, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() {
        return;
    }
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let work = mi.rcWork;
    let x = if cur.x + w > work.right {
        (cur.x - w).max(work.left)
    } else {
        cur.x
    };
    let y = if cur.y + h > work.bottom {
        (work.bottom - h).max(work.top)
    } else {
        cur.y
    };
    let _ = SetWindowPos(
        menu,
        None,
        x,
        y,
        0,
        0,
        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
    );
}

struct Unhook([HWINEVENTHOOK; 2]);

impl Drop for Unhook {
    fn drop(&mut self) {
        for h in self.0 {
            if !h.is_invalid() {
                // SAFETY: hook dibuat di thread ini.
                unsafe {
                    let _ = UnhookWinEvent(h);
                }
            }
        }
    }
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
    let mut buf = [0u16; 48];
    let n = GetClassNameW(hwnd, &mut buf) as usize;
    if String::from_utf16_lossy(&buf[..n]) == "TopLevelWindowForOverflowXamlIsland" {
        hide_overflow(hwnd);
    }
}

/// Pindahkan flyout ke luar layar dan ingat posisi aslinya (sekali per pembukaan).
fn hide_overflow(h: HWND) {
    // SAFETY: jendela milik explorer; GetWindowRect/SetWindowPos aman untuk HWND apa pun.
    unsafe {
        let mut r = RECT::default();
        if GetWindowRect(h, &mut r).is_err() || r.left <= OFFSCREEN + 2_000 {
            return;
        }
        if let Ok(mut slot) = MOVED.lock() {
            *slot = Some((h.0 as isize, r));
        }
        let _ = SetWindowPos(
            h,
            None,
            OFFSCREEN,
            OFFSCREEN,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

fn overflow_open() -> bool {
    // SAFETY: FindWindowW/IsWindowVisible tanpa prasyarat.
    unsafe { FindWindowW(OVERFLOW_CLASS, None).is_ok_and(|h| IsWindowVisible(h).as_bool()) }
}

/// Tutup flyout lewat chevron bila masih terlihat, lalu pulihkan posisinya.
fn close_overflow(chevron: &IUIAutomationElement) {
    if overflow_open() {
        let _ = invoke(chevron);
        let end = Instant::now() + Duration::from_millis(600);
        while overflow_open() && Instant::now() < end {
            pump(Duration::from_millis(15));
        }
    }
    restore_overflow();
}

/// Kembalikan flyout yang kita pindahkan ke posisi aslinya (bila jendelanya masih ada dan masih
/// di luar layar). Aman dipanggil berkali-kali dan dari thread mana pun (juga saat wictop keluar).
pub fn restore_overflow() {
    let Some((raw, orig)) = MOVED.lock().ok().and_then(|mut s| s.take()) else {
        return;
    };
    let h = HWND(raw as *mut core::ffi::c_void);
    // SAFETY: lihat hide_overflow.
    unsafe {
        if !IsWindow(Some(h)).as_bool() {
            return;
        }
        let mut r = RECT::default();
        if GetWindowRect(h, &mut r).is_ok() && r.left <= OFFSCREEN + 2_000 {
            let _ = SetWindowPos(
                h,
                None,
                orig.left,
                orig.top,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}

/// Proses pesan (hook WinEvent out-of-context dikirim lewat antrean thread ini).
fn pump(d: Duration) {
    let end = Instant::now() + d;
    // SAFETY: loop pesan biasa milik thread ini.
    unsafe {
        loop {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let now = Instant::now();
            if now >= end {
                break;
            }
            let left = (end - now).as_millis().min(50) as u32;
            MsgWaitForMultipleObjects(None, false, left.max(1), QS_ALLINPUT);
        }
    }
}

unsafe fn find_item(
    uia: &IUIAutomation,
    root: &IUIAutomationElement,
    hints: &[String],
) -> windows::core::Result<Option<(IUIAutomationElement, String)>> {
    let cond = uia.CreatePropertyCondition(
        UIA_AutomationIdPropertyId,
        &VARIANT::from(BSTR::from("NotifyItemIcon")),
    )?;
    let all = root.FindAll(TreeScope_Descendants, &cond)?;
    // Ambil kecocokan terakhir: ikon yang ditinggalkan proses yang mati (belum dibersihkan explorer)
    // berada sebelum ikon baru aplikasi yang sama, dan aksi pada ikon hantu tidak sampai ke mana pun.
    let mut found = None;
    for i in 0..all.Length()? {
        let el = all.GetElement(i)?;
        let name = el.CurrentName().map(|b| b.to_string()).unwrap_or_default();
        if matches(&name, hints) {
            found = Some((el, name));
        }
    }
    Ok(found)
}

/// Daftar nama tombol ikon tray yang saat ini terjangkau tanpa membuka flyout (untuk diagnosis).
pub fn visible_names() -> Vec<String> {
    // SAFETY: lihat run().
    unsafe {
        let init = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let names = (|| -> windows::core::Result<Vec<String>> {
            let uia: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            let tray = uia.ElementFromHandle(FindWindowW(w!("Shell_TrayWnd"), None)?)?;
            let cond = uia.CreatePropertyCondition(
                UIA_AutomationIdPropertyId,
                &VARIANT::from(BSTR::from("NotifyItemIcon")),
            )?;
            let all = tray.FindAll(TreeScope_Descendants, &cond)?;
            let mut out = Vec::new();
            for i in 0..all.Length()? {
                out.push(all.GetElement(i)?.CurrentName()?.to_string());
            }
            Ok(out)
        })()
        .unwrap_or_default();
        if init {
            CoUninitialize();
        }
        names
    }
}

/// Chevron "Show hidden icons": tombol SystemTray.NormalButton ber-AutomationId SystemTrayIcon
/// (nama tombol dilokalkan, jadi tidak dipakai).
unsafe fn find_chevron(
    uia: &IUIAutomation,
    tray: &IUIAutomationElement,
) -> windows::core::Result<Option<IUIAutomationElement>> {
    let cond = uia.CreateAndCondition(
        &uia.CreatePropertyCondition(
            UIA_ClassNamePropertyId,
            &VARIANT::from(BSTR::from("SystemTray.NormalButton")),
        )?,
        &uia.CreatePropertyCondition(
            UIA_AutomationIdPropertyId,
            &VARIANT::from(BSTR::from("SystemTrayIcon")),
        )?,
    )?;
    tray.FindFirst(TreeScope_Descendants, &cond)
        .map(Some)
        .or(Ok(None))
}

fn invoke(el: &IUIAutomationElement) -> windows::core::Result<()> {
    // SAFETY: pola Invoke milik elemen ini.
    unsafe {
        el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)?
            .Invoke()
    }
}

fn act(el: &IUIAutomationElement, action: Action) -> windows::core::Result<()> {
    match action {
        Action::Left => invoke(el),
        // SAFETY: IUIAutomationElement3 tersedia sejak Windows 8.1.
        Action::Right => unsafe { el.cast::<IUIAutomationElement3>()?.ShowContextMenu() },
    }
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn tray_names_match_hints() {
        let h = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(matches(
            "Tailscale: Connected. Click for options.",
            &h(&["tailscale-ipn", "Tailscale"])
        ));
        assert!(matches("NVIDIA Settings", &h(&["NVIDIA Settings"])));
        assert!(matches("Limusic", &h(&["Limusic Beta", "limusic"])));
        assert!(!matches("Riot Vanguard", &h(&["vgtray", ""])));
        assert!(matches("Riot Vanguard", &h(&["vgtray", "Riot Vanguard"])));
        assert!(matches(
            "Intel® Driver & Support Assistant",
            &h(&["DSATray", "Intel® Driver & Support Assistant Tray"])
        ));
        // Nilai nyata dari info versi exe (tanpa "®", berakhiran " Tray").
        assert!(matches(
            "Intel® Driver & Support Assistant",
            &h(&["DSATray", "Intel Driver & Support Assistant"])
        ));
        assert!(matches("Riot Vanguard", &h(&["vgtray", "Vanguard Tray"])));
        assert!(!matches("", &h(&["abc"])));
        assert!(!matches("Steam", &h(&["st"])));
    }
}
