//! Nama aplikasi aktif. Digerakkan WinEvent (foreground, selesai minimize, uncloak), tanpa polling.
//!
//! Urutan nama: AppUserModelID (properti jendela, lalu proses berpaket) dicari di folder Apps
//! (nama tampilan aplikasi), lalu FileDescription dari resource versi exe, lalu nama file exe.

use std::collections::HashMap;
use std::ffi::c_void;
use std::path::Path;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};

use windows::core::{Owned, HSTRING, PWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::{
    FOLDERID_AppsFolder, IShellItem, SHCreateItemInKnownFolder, KF_FLAG_DEFAULT,
    SIGDN_NORMALDISPLAY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetAncestor, GetClassNameW, GetForegroundWindow, GetShellWindow,
    GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible, IsZoomed, PostMessageW,
    EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_UNCLOAKED, EVENT_SYSTEM_FOREGROUND,
    EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MOVESIZEEND, GA_ROOTOWNER, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS,
};

use crate::system::from_wide;

/// Jendela shell yang ditampilkan sebagai "Explorer".
const SHELL_CLASSES: [&str; 5] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "CabinetWClass",
];
/// Panel sistem sesaat (Start, Search, Quick Settings, ...): nama sebelumnya dipertahankan.
const TRANSIENT: [&str; 6] = [
    "ShellExperienceHost",
    "StartMenuExperienceHost",
    "SearchHost",
    "SearchApp",
    "ShellHost",
    "LockApp",
];
const MENU_CLASS: &str = "#32768";

static TARGET: AtomicIsize = AtomicIsize::new(0);
static MESSAGE: AtomicU32 = AtomicU32::new(0);
static MOVED: AtomicU32 = AtomicU32::new(0);
static WINDOW_MOVED: AtomicU32 = AtomicU32::new(0);

/// Langganan WinEvent; dilepas saat di-drop.
pub struct Hooks(Vec<HWINEVENTHOOK>);

/// Kirim `message` ke `hwnd` setiap kali jendela depan mungkin berganti.
pub fn hook(hwnd: HWND, message: u32) -> Hooks {
    TARGET.store(hwnd.0 as isize, Ordering::Relaxed);
    MESSAGE.store(message, Ordering::Relaxed);
    let events = [
        EVENT_SYSTEM_FOREGROUND,
        EVENT_SYSTEM_MINIMIZEEND,
        EVENT_SYSTEM_MOVESIZEEND,
        EVENT_OBJECT_UNCLOAKED,
    ];
    Hooks(
        events
            .iter()
            .map(|&e| {
                // SAFETY: callback statis, dipanggil di thread ini lewat message loop.
                unsafe {
                    SetWinEventHook(
                        e,
                        e,
                        None,
                        Some(on_event),
                        0,
                        0,
                        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                    )
                }
            })
            .filter(|h| !h.is_invalid())
            .collect(),
    )
}

impl Drop for Hooks {
    fn drop(&mut self) {
        for h in self.0.drain(..) {
            // SAFETY: handle dari SetWinEventHook.
            unsafe {
                let _ = UnhookWinEvent(h);
            }
        }
    }
}

/// Maksimalkan lewat tombol tidak memicu peristiwa di `hook`; pantau perubahan posisi jendela
/// depan. Sering sekali, jadi hanya dipasang saat `hide_on_maximized` aktif.
pub fn watch_moves(hwnd: HWND, message: u32) -> Hooks {
    TARGET.store(hwnd.0 as isize, Ordering::Relaxed);
    MOVED.store(message, Ordering::Relaxed);
    // SAFETY: callback statis, dipanggil di thread ini lewat message loop.
    let hook = unsafe {
        SetWinEventHook(
            EVENT_OBJECT_LOCATIONCHANGE,
            EVENT_OBJECT_LOCATIONCHANGE,
            None,
            Some(on_moved),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    };
    Hooks(vec![hook])
}

/// Pantau perubahan posisi/ukuran satu jendela (mis. keluar dari fullscreen tanpa pindah fokus).
/// Langganan dibatasi ke proses + thread pemilik jendela itu, jadi hanya peristiwanya yang datang;
/// `message` dikirim ke `target` dengan `wParam` = jendela yang berubah.
pub fn watch_window(target: HWND, message: u32, window: HWND) -> Hooks {
    TARGET.store(target.0 as isize, Ordering::Relaxed);
    WINDOW_MOVED.store(message, Ordering::Relaxed);
    let mut pid = 0;
    // SAFETY: out-pointer lokal.
    let tid = unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    if tid == 0 {
        return Hooks(Vec::new());
    }
    // SAFETY: callback statis, dipanggil di thread ini lewat message loop.
    let hook = unsafe {
        SetWinEventHook(
            EVENT_OBJECT_LOCATIONCHANGE,
            EVENT_OBJECT_LOCATIONCHANGE,
            None,
            Some(on_window_moved),
            pid,
            tid,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    };
    Hooks(if hook.is_invalid() {
        Vec::new()
    } else {
        vec![hook]
    })
}

unsafe extern "system" fn on_window_moved(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    // Kursor/caret/kontrol anak juga memicu peristiwa ini: hanya jendelanya sendiri.
    if object != 0 || child != 0 || hwnd.is_invalid() {
        return;
    }
    let target = HWND(TARGET.load(Ordering::Relaxed) as *mut _);
    // SAFETY: pesan tanpa pointer (handle jendela sebagai angka).
    unsafe {
        let _ = PostMessageW(
            Some(target),
            WINDOW_MOVED.load(Ordering::Relaxed),
            WPARAM(hwnd.0 as usize),
            LPARAM(0),
        );
    }
}

unsafe extern "system" fn on_moved(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    // Kursor dan kontrol di dalam jendela juga memicu peristiwa ini: hanya jendela depannya.
    // SAFETY: tanpa prasyarat.
    if object != 0 || child != 0 || hwnd != unsafe { GetForegroundWindow() } {
        return;
    }
    let target = HWND(TARGET.load(Ordering::Relaxed) as *mut _);
    // SAFETY: pesan tanpa pointer.
    unsafe {
        let _ = PostMessageW(
            Some(target),
            MOVED.load(Ordering::Relaxed),
            WPARAM(0),
            LPARAM(0),
        );
    }
}

unsafe extern "system" fn on_event(
    _: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    // Uncloak terjadi untuk semua jendela; yang penting hanya jendela depan.
    // SAFETY: tanpa prasyarat.
    if object != 0 || (event == EVENT_OBJECT_UNCLOAKED && hwnd != unsafe { GetForegroundWindow() })
    {
        return;
    }
    let target = HWND(TARGET.load(Ordering::Relaxed) as *mut _);
    // SAFETY: pesan tanpa pointer.
    unsafe {
        let _ = PostMessageW(
            Some(target),
            MESSAGE.load(Ordering::Relaxed),
            WPARAM(0),
            LPARAM(0),
        );
    }
}

/// Hasil pengenalan satu jendela.
struct Found {
    name: String,
    pid: u32,
    path: String,
    shell: bool,
}

#[derive(Default)]
pub struct Apps {
    /// Jendela akar aplikasi yang namanya ditampilkan (sasaran menu aplikasi dan bahasa input).
    pub window: HWND,
    /// Jendela depan sebenarnya (bisa dialog milik `window`); fokus dikembalikan ke sini.
    pub focus: HWND,
    pub name: String,
    pub pid: u32,
    /// Path exe (kosong untuk shell).
    pub path: String,
    /// Desktop atau jendela Explorer.
    pub shell: bool,
    /// Nama per AppUserModelID atau path exe; None = tidak ditemukan.
    names: HashMap<String, Option<String>>,
}

impl Apps {
    /// Baca ulang jendela depan; true kalau nama atau jendelanya berganti.
    pub fn update(&mut self) -> bool {
        // SAFETY: tanpa prasyarat.
        let foreground = unsafe { GetForegroundWindow() };
        if foreground.is_invalid() {
            return false;
        }
        // SAFETY: handle jendela boleh sudah hilang; hasilnya hanya kosong.
        let root = unsafe { GetAncestor(foreground, GA_ROOTOWNER) };
        let root = if root.is_invalid() { foreground } else { root };
        let Some(found) = self.resolve(root) else {
            return false;
        };
        let changed = found.name != self.name || root != self.window;
        self.window = root;
        self.focus = foreground;
        self.name = found.name;
        self.pid = found.pid;
        self.path = found.path;
        self.shell = found.shell;
        changed
    }

    /// Saat boot/login belum ada jendela depan yang bisa dikenali (fokus di desktop, jendela milik
    /// wictop sendiri, panel shell sesaat): jangan biarkan nama kosong, pakai Explorer/desktop
    /// seperti Finder di macOS supaya nama app dan menu standarnya tetap tampil.
    pub fn ensure_name(&mut self, shell_window: HWND) {
        if self.name.is_empty() {
            self.name = "Explorer".into();
            self.shell = true;
            self.path.clear();
            self.window = shell_window;
            self.focus = shell_window;
        }
    }

    /// `update`, lalu pastikan nama tidak kosong.
    pub fn update_or_desktop(&mut self) -> bool {
        let changed = self.update();
        // SAFETY: tanpa prasyarat.
        self.ensure_name(unsafe { GetShellWindow() });
        changed
    }

    /// Nama exe tanpa folder dan ekstensi.
    pub fn exe(&self) -> String {
        Path::new(&self.path)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// None = abaikan jendela ini dan pertahankan nama sebelumnya.
    fn resolve(&mut self, root: HWND) -> Option<Found> {
        let class = class_name(root);
        let pid = process_id(root);
        // SAFETY: tanpa prasyarat.
        if class == MENU_CLASS || pid == 0 || pid == unsafe { GetCurrentProcessId() } {
            return None;
        }
        if SHELL_CLASSES.contains(&class.as_str()) {
            return Some(Found {
                name: "Explorer".into(),
                pid,
                path: String::new(),
                shell: true,
            });
        }
        if !shown(root) {
            return None;
        }
        // UWP: bingkai milik ApplicationFrameHost, isinya CoreWindow milik proses aplikasi.
        let pid = if class == "ApplicationFrameWindow" {
            core_window_process(root, pid).unwrap_or(pid)
        } else {
            pid
        };
        let path = process_path(pid)?;
        let stem = Path::new(&path)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let is = |name: &str| stem.eq_ignore_ascii_case(name);
        if is("explorer") || TRANSIENT.iter().any(|t| is(t)) {
            return None; // Alt+Tab, panel shell, dll.
        }
        let found = |name: String| Found {
            name,
            pid,
            path: path.clone(),
            shell: false,
        };
        let id = window_app_id(root).or_else(|| process_app_id(pid));
        if let Some(name) = id.and_then(|id| self.cached(format!("id:{id}"), || apps_name(&id))) {
            return Some(found(name));
        }
        if is("ApplicationFrameHost") {
            return None;
        }
        let described = self.cached(format!("exe:{path}"), || description(&path));
        Some(found(described.unwrap_or(stem)))
    }

    fn cached(&mut self, key: String, find: impl FnOnce() -> Option<String>) -> Option<String> {
        if self.names.len() > 256 {
            self.names.clear();
        }
        self.names.entry(key).or_insert_with(find).clone()
    }
}

fn class_name(hwnd: HWND) -> String {
    let mut buffer = [0u16; 128];
    // SAFETY: buffer lokal.
    let n = unsafe { GetClassNameW(hwnd, &mut buffer) }.max(0) as usize;
    String::from_utf16_lossy(&buffer[..n])
}

fn process_id(hwnd: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: keluaran ke variabel lokal.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

/// True bila ada jendela aplikasi (bukan shell/wictop) yang dimaksimalkan dan terlihat di `monitor`.
pub(crate) fn has_maximized_on(monitor: RECT) -> bool {
    struct Probe {
        monitor: RECT,
        found: bool,
    }
    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
        // SAFETY: lparam menunjuk Probe selama enumerasi sinkron.
        let p = unsafe { &mut *(lparam.0 as *mut Probe) };
        if !shown(hwnd) || !unsafe { IsZoomed(hwnd) }.as_bool() {
            return true.into();
        }
        let cls = class_name(hwnd);
        if SHELL_CLASSES.contains(&cls.as_str()) || cls.starts_with("Wictop") {
            return true.into();
        }
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        if unsafe { GetMonitorInfoW(mon, &mut info) }.as_bool() && info.rcMonitor == p.monitor {
            p.found = true;
            return false.into();
        }
        true.into()
    }
    let mut probe = Probe {
        monitor,
        found: false,
    };
    // SAFETY: probe hidup selama EnumWindows sinkron.
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&mut probe as *mut Probe as isize));
    }
    probe.found
}

/// Terlihat, tidak diminimalkan, berukuran, dan tidak disembunyikan DWM.
fn shown(hwnd: HWND) -> bool {
    let mut rect = RECT::default();
    let mut cloaked = 0u32;
    // SAFETY: keluaran ke variabel lokal dengan ukuran yang benar.
    unsafe {
        IsWindowVisible(hwnd).as_bool()
            && !IsIconic(hwnd).as_bool()
            && GetWindowRect(hwnd, &mut rect).is_ok()
            && rect.right > rect.left
            && rect.bottom > rect.top
            && (DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                &mut cloaked as *mut u32 as *mut c_void,
                4,
            )
            .is_err()
                || cloaked == 0)
    }
}

/// Proses pemilik CoreWindow di dalam bingkai UWP (bukan ApplicationFrameHost).
fn core_window_process(frame: HWND, frame_pid: u32) -> Option<u32> {
    struct Search {
        frame_pid: u32,
        found: u32,
    }
    unsafe extern "system" fn visit(child: HWND, lparam: LPARAM) -> windows::core::BOOL {
        // SAFETY: lparam menunjuk `Search` milik pemanggil selama enumerasi.
        let search = unsafe { &mut *(lparam.0 as *mut Search) };
        let pid = process_id(child);
        if pid != search.frame_pid && class_name(child) == "Windows.UI.Core.CoreWindow" {
            search.found = pid;
            return false.into();
        }
        true.into()
    }
    let mut search = Search {
        frame_pid,
        found: 0,
    };
    // SAFETY: `search` hidup selama enumerasi yang sinkron.
    unsafe {
        let _ = EnumChildWindows(
            Some(frame),
            Some(visit),
            LPARAM(&mut search as *mut Search as isize),
        );
    }
    (search.found != 0).then_some(search.found)
}

/// Nama tampilan proses dari PID (AppUserModelID -> FileDescription -> nama file exe).
pub(crate) fn name_for_pid(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    if let Some(name) = process_app_id(pid).and_then(|id| apps_name(&id)) {
        return Some(name);
    }
    let path = process_path(pid)?;
    description(&path).or_else(|| {
        Path::new(&path)
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
    })
}

fn process_path(pid: u32) -> Option<String> {
    // SAFETY: handle ditutup oleh Owned; buffer lokal.
    unsafe {
        let process = Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        let mut buffer = [0u16; 1024];
        let mut size = buffer.len() as u32;
        QueryFullProcessImageNameW(
            *process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut size,
        )
        .ok()?;
        Some(String::from_utf16_lossy(&buffer[..size as usize]))
    }
}

/// AppUserModelID yang dipasang di jendela (aplikasi UWP, Chrome, Explorer, ...).
fn window_app_id(hwnd: HWND) -> Option<String> {
    // SAFETY: PROPVARIANT dibersihkan; string dari PropVariantToStringAlloc dibebaskan.
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(hwnd).ok()?;
        let mut value = store.GetValue(&PKEY_AppUserModel_ID).ok()?;
        let text = PropVariantToStringAlloc(&value);
        let _ = PropVariantClear(&mut value);
        let text = text.ok()?;
        let id = text.to_string().ok();
        CoTaskMemFree(Some(text.0 as *const c_void));
        id.filter(|s| !s.is_empty())
    }
}

/// AppUserModelID proses berpaket (MSIX/UWP); None untuk exe biasa.
fn process_app_id(pid: u32) -> Option<String> {
    // SAFETY: handle ditutup oleh Owned; buffer lokal dengan panjang yang dikirim.
    unsafe {
        let process = Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        let mut buffer = [0u16; 256];
        let mut size = buffer.len() as u32;
        GetApplicationUserModelId(*process, &mut size, Some(PWSTR(buffer.as_mut_ptr())))
            .ok()
            .ok()?;
        Some(from_wide(&buffer)).filter(|s| !s.is_empty())
    }
}

/// Nama tampilan dari folder Apps (sama seperti di menu Start).
fn apps_name(id: &str) -> Option<String> {
    // SAFETY: COM sudah diinisialisasi di thread UI; string hasil dibebaskan.
    unsafe {
        let item: IShellItem =
            SHCreateItemInKnownFolder(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, &HSTRING::from(id))
                .ok()?;
        let name = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let text = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const c_void));
        text.filter(|s| !s.is_empty() && s != id)
    }
}

/// FileDescription dari resource versi exe.
fn description(path: &str) -> Option<String> {
    version_string(path, "FileDescription")
}

/// Versi untuk dialog "About <App>": ProductVersion, lalu FileVersion.
pub fn version(path: &str) -> Option<String> {
    version_string(path, "ProductVersion").or_else(|| version_string(path, "FileVersion"))
}

fn version_string(path: &str, field: &str) -> Option<String> {
    let path = HSTRING::from(path);
    // SAFETY: blok versi disalin ke Vec lokal; pointer hasil VerQueryValueW menunjuk ke dalamnya.
    unsafe {
        let size = GetFileVersionInfoSizeW(&path, None);
        if size == 0 {
            return None;
        }
        let mut block = vec![0u8; size as usize];
        GetFileVersionInfoW(&path, None, size, block.as_mut_ptr().cast()).ok()?;
        let query = |sub: &str| -> Option<(*const u16, usize)> {
            let (mut ptr, mut len) = (std::ptr::null_mut::<c_void>(), 0u32);
            VerQueryValueW(
                block.as_ptr().cast(),
                &HSTRING::from(sub),
                &mut ptr,
                &mut len,
            )
            .as_bool()
            .then_some((ptr as *const u16, len as usize))
            .filter(|(p, _)| !p.is_null())
        };
        let mut languages = vec![(0x0409u16, 0x04B0u16), (0x0409, 0x04E4)];
        if let Some((ptr, bytes)) = query(r"\VarFileInfo\Translation") {
            let pairs = std::slice::from_raw_parts(ptr, bytes / 2);
            let found = pairs.as_chunks::<2>().0.iter().map(|&[l, c]| (l, c));
            languages.splice(0..0, found);
        }
        languages.into_iter().find_map(|(language, codepage)| {
            let sub = format!(r"\StringFileInfo\{language:04x}{codepage:04x}\{field}");
            let (ptr, chars) = query(&sub)?;
            let text = from_wide(std::slice::from_raw_parts(ptr, chars));
            let text = text.trim();
            (!text.is_empty()).then(|| text.to_string())
        })
    }
}

#[cfg(test)]
mod fallback_tests {
    use super::*;

    #[test]
    fn empty_state_falls_back_to_explorer_desktop() {
        let mut apps = Apps::default();
        apps.ensure_name(HWND(0x1234 as *mut _));
        assert_eq!(apps.name, "Explorer");
        assert!(apps.shell);
        assert_eq!(apps.window.0 as usize, 0x1234);
    }

    #[test]
    fn known_app_is_not_replaced_by_fallback() {
        let mut apps = Apps {
            name: "Notepad".into(),
            ..Default::default()
        };
        apps.ensure_name(HWND(0x1234 as *mut _));
        assert_eq!(apps.name, "Notepad");
        assert!(!apps.shell);
    }
}
