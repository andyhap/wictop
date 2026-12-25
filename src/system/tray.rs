//! Daftar aplikasi tray latar belakang secara aman (read-only) untuk Windows 11.
//! Membaca `HKCU\Control Panel\NotifyIconSettings` dan mencocokkannya dengan proses yang sedang
//! berjalan lewat `CreateToolhelp32Snapshot`. Tidak pernah menyentuh taskbar bawah atau
//! menyuntikkan kode ke `explorer.exe`, dan hanya dijalankan saat menu tray dibuka.

use std::collections::HashMap;
use std::path::Path;

use windows::core::Interface;
use windows::core::{w, BOOL, HSTRING, PCWSTR};
use windows::Win32::Foundation::SIZE;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{DeleteObject, HPALETTE};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICBitmapUseAlpha, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, IStream, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER,
    KEY_ENUMERATE_SUB_KEYS, KEY_READ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ,
};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SHGetKnownFolderPath, KF_FLAG_DEFAULT,
    SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, IsIconic, IsWindowVisible, PostMessageW,
    SetForegroundWindow, ShowWindow, SW_RESTORE, WM_CLOSE,
};

use super::open;

const NOTIFY_KEY: PCWSTR = w!("Control Panel\\NotifyIconSettings");

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayApp {
    pub name: String,
    pub exe_name: String,
    pub exe_path: String,
    pub pid: u32,
    /// Tooltip awal dari registry (bisa kosong).
    pub tooltip: String,
    /// ProductName dan FileDescription dari info versi exe (bisa kosong).
    pub product: String,
    pub description: String,
    /// Ikon terakhir yang dicatat Windows (`IconSnapshot`), sudah di-decode.
    pub icon: Option<TrayIcon>,
}

/// Piksel ikon tray 32bpp PBGRA berukuran `size`×`size`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayIcon {
    pub size: u32,
    pub pixels: std::sync::Arc<[u8]>,
}

/// Ukuran ikon hasil decode (cukup tajam untuk 18 pt hingga skala 175%).
pub const ICON_PX: u32 = 32;

impl TrayApp {
    /// Petunjuk untuk mencocokkan tombol ikon di area notifikasi (nama tombol = tooltip saat ini).
    pub fn hints(&self) -> Vec<String> {
        let stem = Path::new(&self.exe_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        let first = stem
            .split(['-', '_', '.', ' '])
            .next()
            .unwrap_or("")
            .to_string();
        let tip = self.tooltip.lines().next().unwrap_or("").trim().to_string();
        let mut out = vec![
            self.name.clone(),
            tip,
            self.product.clone(),
            self.description.clone(),
            stem.to_string(),
            first,
        ];
        out.retain(|h| h.trim().chars().count() >= 3);
        out.dedup();
        out
    }
}

/// True bila proses sistem yang tidak boleh ditampilkan atau ditutup dari menu tray.
pub fn is_excluded(exe_lower: &str) -> bool {
    matches!(
        exe_lower,
        "explorer.exe"
            | "wictop.exe"
            | "svchost.exe"
            | "sihost.exe"
            | "shellhost.exe"
            | "shellexperiencehost.exe"
            | "startmenuexperiencehost.exe"
            | "searchhost.exe"
            | "textinputhost.exe"
            | "ctfmon.exe"
            | "securityhealthsystray.exe"
            | "systemsettings.exe"
            | "runtimebroker.exe"
    )
}

/// Ambil nama ramah aplikasi dari tooltip atau nama file exe.
pub fn display_name(tooltip: &str, exe_path: &str) -> String {
    let tip = tooltip.lines().next().unwrap_or("").trim();
    if !tip.is_empty() {
        return tip.chars().take(40).collect();
    }
    Path::new(exe_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("App")
        .to_string()
}

/// Nama tampilan: tooltip yang dirapikan (tanpa status " - …"/": …" dan nomor versi di ujung, yang
/// di registry bisa basi), lalu nama produk exe (kecuali nama generik OS), lalu deskripsi exe tanpa
/// akhiran " Tray", lalu nama file.
pub fn friendly_name(tooltip: &str, description: &str, product: &str, exe_path: &str) -> String {
    let tooltip = strip_marks(tooltip);
    let tip = tooltip.lines().next().unwrap_or("").trim();
    let tip = tip.split(" - ").next().unwrap_or(tip);
    let tip = tip.split(": ").next().unwrap_or(tip).trim();
    let words: Vec<&str> = tip.split_whitespace().collect();
    let end = words
        .iter()
        .rposition(|w| !w.chars().all(|c| c.is_ascii_digit() || c == '.'))
        .map_or(0, |i| i + 1);
    let cleaned = words[..end].join(" ");
    let product = strip_marks(product);
    let product = if product.to_lowercase().contains("operating system") {
        String::new()
    } else {
        product
    };
    let description = strip_marks(description);
    let pick = [cleaned.as_str(), product.as_str(), description.as_str()]
        .into_iter()
        .map(|s| strip_tray(s.trim()))
        .find(|s| s.chars().count() >= 2);
    match pick {
        Some(p) => p.chars().take(40).collect(),
        None => display_name("", exe_path),
    }
}

/// "Vanguard Tray" → "Vanguard": akhiran itu menamai prosesnya, bukan aplikasinya.
fn strip_tray(s: &str) -> &str {
    match s.len().checked_sub(5) {
        Some(cut) if s.is_char_boundary(cut) && s[cut..].eq_ignore_ascii_case(" tray") => {
            s[..cut].trim_end()
        }
        _ => s,
    }
}

/// Buang tanda arah teks (U+200E/U+200F, U+202A–U+202E) yang kadang ada di tooltip registry.
fn strip_marks(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}'))
        .collect()
}

/// Path exe yang bisa dibuka. Registry menyimpan sebagian path dengan awalan GUID known folder
/// (`{6D809377-…}\\Riot Vanguard\\vgtray.exe`) yang tidak dipahami API berkas; pakai path citra
/// proses yang sedang berjalan sebagai gantinya.
fn resolve_exe(raw: &str, pid: u32) -> String {
    if Path::new(raw).is_file() {
        return raw.to_string();
    }
    process_image(pid)
        .or_else(|| expand_known_folder(raw))
        .unwrap_or_else(|| raw.to_string())
}

/// `{GUID}\\sisa\\path` → path known folder + sisa (proses sistem yang tidak bisa dibuka citranya).
fn expand_known_folder(raw: &str) -> Option<String> {
    let close = raw.find('}')?;
    if !raw.starts_with('{') {
        return None;
    }
    let id = windows::core::GUID::try_from(&raw[1..close]).ok()?;
    // SAFETY: string hasil dibebaskan dengan CoTaskMemFree.
    let base = unsafe {
        let p = SHGetKnownFolderPath(&id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s?
    };
    let full = format!("{base}{}", &raw[close + 1..]);
    Path::new(&full).is_file().then_some(full)
}

fn process_image(pid: u32) -> Option<String> {
    // SAFETY: handle proses ditutup sebelum kembali; buffer lokal.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            h,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut size,
        );
        let _ = CloseHandle(h);
        ok.ok()?;
        Some(String::from_utf16_lossy(&buf[..size as usize]))
    }
}

/// ProductName dan FileDescription dari resource versi exe (hanya dibaca).
fn version_strings(exe: &str) -> (String, String) {
    let path = HSTRING::from(exe);
    // SAFETY: buffer seukuran yang diminta; pointer hasil VerQueryValueW menunjuk ke dalam buffer.
    unsafe {
        let size = GetFileVersionInfoSizeW(&path, None);
        if size == 0 {
            return Default::default();
        }
        let mut buf = vec![0u8; size as usize];
        if GetFileVersionInfoW(&path, None, size, buf.as_mut_ptr().cast()).is_err() {
            return Default::default();
        }
        let mut ptr = std::ptr::null_mut();
        let mut len = 0u32;
        let mut langs = vec![(0x0409u16, 0x04B0u16)];
        if VerQueryValueW(
            buf.as_ptr().cast(),
            w!("\\VarFileInfo\\Translation"),
            &mut ptr,
            &mut len,
        )
        .as_bool()
            && len >= 4
        {
            let p = ptr as *const u16;
            langs.insert(0, (*p, *p.add(1)));
        }
        let query = |name: &str| -> String {
            for (lang, cp) in &langs {
                let key = HSTRING::from(format!("\\StringFileInfo\\{lang:04x}{cp:04x}\\{name}"));
                let mut v = std::ptr::null_mut();
                let mut n = 0u32;
                if VerQueryValueW(buf.as_ptr().cast(), &key, &mut v, &mut n).as_bool() && n > 1 {
                    let slice = std::slice::from_raw_parts(v as *const u16, n as usize);
                    let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
                    let s = String::from_utf16_lossy(&slice[..end]).trim().to_string();
                    if !s.is_empty() {
                        return s;
                    }
                }
            }
            String::new()
        };
        (query("ProductName"), query("FileDescription"))
    }
}

/// Kembalikan daftar aplikasi tray yang sedang berjalan saat ini (diurutkan alfabetis).
pub fn running_tray_apps() -> Vec<TrayApp> {
    let running = running_processes();
    if running.is_empty() {
        return Vec::new();
    }
    let mut by_exe: HashMap<String, TrayApp> = HashMap::new();
    // SAFETY: baca registry HKCU read-only.
    unsafe {
        let mut root = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            NOTIFY_KEY,
            None,
            KEY_ENUMERATE_SUB_KEYS | KEY_READ,
            &mut root,
        )
        .is_err()
        {
            return Vec::new();
        }
        let mut idx = 0u32;
        let mut name_buf = [0u16; 256];
        loop {
            let mut len = name_buf.len() as u32;
            let err = RegEnumKeyExW(
                root,
                idx,
                Some(windows::core::PWSTR(name_buf.as_mut_ptr())),
                &mut len,
                None,
                None,
                None,
                None,
            );
            if err.is_err() {
                break;
            }
            idx += 1;
            let sub_name = String::from_utf16_lossy(&name_buf[..len as usize]);
            let sub_w = HSTRING::from(&sub_name);
            let mut sub = HKEY::default();
            if RegOpenKeyExW(root, &sub_w, None, KEY_READ, &mut sub).is_ok() {
                let exe_path = read_reg_sz(sub, w!("ExecutablePath")).unwrap_or_default();
                let tip = read_reg_sz(sub, w!("InitialTooltip")).unwrap_or_default();
                let snapshot = read_reg_binary(sub, w!("IconSnapshot"));
                let _ = RegCloseKey(sub);

                if !exe_path.is_empty() {
                    if let Some(fname) = Path::new(&exe_path).file_name().and_then(|s| s.to_str()) {
                        let lower = fname.to_ascii_lowercase();
                        if !is_excluded(&lower) {
                            if let Some(&pid) = running.get(&lower) {
                                let exe_name = fname.to_string();
                                by_exe.entry(lower).or_insert_with(|| {
                                    let exe_path = resolve_exe(&exe_path, pid);
                                    let (product, description) = version_strings(&exe_path);
                                    TrayApp {
                                        name: friendly_name(
                                            &tip,
                                            &description,
                                            &product,
                                            &exe_path,
                                        ),
                                        exe_name,
                                        exe_path,
                                        pid,
                                        tooltip: tip,
                                        product,
                                        description,
                                        icon: snapshot.as_deref().and_then(decode_icon),
                                    }
                                });
                            }
                        }
                    }
                }
            }
        }
        let _ = RegCloseKey(root);
    }

    let mut out: Vec<TrayApp> = by_exe.into_values().collect();
    out.sort_by_key(|a| a.name.to_lowercase());
    // Beberapa exe berbagi satu ikon bernama sama (mis. dua proses NVIDIA): tampilkan sekali.
    out.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));
    out
}

/// Fokuskan jendela utama aplikasi tray bila ada; jika tersembunyi di tray, luncurkan exe-nya.
pub fn activate(app: &TrayApp) {
    if let Some(hwnd) = find_app_window(app.pid) {
        // SAFETY: jendela milik proses lain; ShowWindow/SetForegroundWindow aman dipanggil.
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    } else if !app.exe_path.is_empty() {
        open(&app.exe_path, None);
    }
}

/// Kirim `WM_CLOSE` ke jendela atas milik proses ini (penutupan sopan, bukan paksa).
pub fn quit(pid: u32) {
    if let Some(hwnd) = find_app_window(pid) {
        // SAFETY: kirim WM_CLOSE standar.
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

fn find_app_window(target_pid: u32) -> Option<HWND> {
    struct Ctx {
        pid: u32,
        found: Option<HWND>,
    }
    unsafe extern "system" fn cb(hwnd: HWND, lp: LPARAM) -> BOOL {
        let ctx = &mut *(lp.0 as *mut Ctx);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == ctx.pid && IsWindowVisible(hwnd).as_bool() {
            ctx.found = Some(hwnd);
            return BOOL(0);
        }
        BOOL(1)
    }
    let mut ctx = Ctx {
        pid: target_pid,
        found: None,
    };
    // SAFETY: pointer ke struct lokal hidup selama EnumWindows.
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut ctx as *mut Ctx as isize));
    }
    ctx.found
}

/// Proses yang berjalan di session login pengguna ini (nama exe huruf kecil → pid).
/// Service Windows (session 0, mis. `OfficeClickToRun.exe`) sengaja diabaikan: ia selalu jalan
/// walau ikon trayinya sudah lama tidak ada, dan entri registry lamanya akan tampak "aktif".
fn running_processes() -> HashMap<String, u32> {
    let mut procs: Vec<(String, u32, Option<u32>)> = Vec::new();
    // SAFETY: snapshot proses Win32 standar; handle ditutup sebelum kembali.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return HashMap::new();
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let end = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..end]).to_ascii_lowercase();
                procs.push((name, entry.th32ProcessID, session_of(entry.th32ProcessID)));
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    let mine = session_of(unsafe { GetCurrentProcessId() });
    pick_session_processes(procs, mine)
}

/// Session id sebuah proses, atau `None` bila tidak bisa dibaca.
fn session_of(pid: u32) -> Option<u32> {
    let mut session = 0u32;
    // SAFETY: hanya membaca session id dari pid; tidak memerlukan handle proses.
    unsafe {
        ProcessIdToSessionId(pid, &mut session)
            .ok()
            .map(|_| session)
    }
}

/// Ambil proses yang berada di session `mine`. Bila session sendiri tidak diketahui, filter
/// dilewati (perilaku lama) agar daftar tidak kosong total. Pid pertama per nama yang dipakai.
fn pick_session_processes(
    procs: impl IntoIterator<Item = (String, u32, Option<u32>)>,
    mine: Option<u32>,
) -> HashMap<String, u32> {
    let mut map = HashMap::new();
    for (name, pid, session) in procs {
        if mine.is_some() && session != mine {
            continue;
        }
        map.entry(name).or_insert(pid);
    }
    map
}

fn read_reg_binary(hkey: HKEY, value: PCWSTR) -> Option<Vec<u8>> {
    let mut bytes = 0u32;
    // SAFETY: query ukuran lalu baca nilai biner dari registry (read-only).
    unsafe {
        if RegGetValueW(
            hkey,
            None,
            value,
            RRF_RT_REG_BINARY,
            None,
            None,
            Some(&mut bytes),
        )
        .is_err()
            || bytes == 0
            || bytes > 512 * 1024
        {
            return None;
        }
        let mut buf = vec![0u8; bytes as usize];
        RegGetValueW(
            hkey,
            None,
            value,
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
        .ok()
        .ok()?;
        buf.truncate(bytes as usize);
        Some(buf)
    }
}

/// Decode `IconSnapshot` (PNG) ke PBGRA `ICON_PX`×`ICON_PX` dengan WIC.
fn decode_icon(png: &[u8]) -> Option<TrayIcon> {
    // SAFETY: objek WIC lokal; buffer `png` hidup selama decode; COM sudah aktif di thread UI.
    unsafe {
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = wic.CreateStream().ok()?;
        stream.InitializeFromMemory(png).ok()?;
        decode_with(&wic, &stream.cast().ok()?, ICON_PX)
    }
}

/// Decode gambar apa pun dari `IStream` ke PBGRA `px`×`px` (dipakai juga untuk logo aplikasi
/// pengirim notifikasi). Panggil di thread yang COM-nya sudah aktif.
pub fn decode_istream(stream: &IStream, px: u32) -> Option<TrayIcon> {
    // SAFETY: objek WIC lokal.
    unsafe {
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        decode_with(&wic, stream, px)
    }
}

unsafe fn decode_with(wic: &IWICImagingFactory, stream: &IStream, px: u32) -> Option<TrayIcon> {
    let decoder = wic
        .CreateDecoderFromStream(stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
        .ok()?;
    let frame: IWICBitmapSource = decoder.GetFrame(0).ok()?.cast().ok()?;
    scale_source(wic, &frame, px)
}

/// Ikon aplikasi dari shell (`shell:AppsFolder\<AppUserModelId>`), untuk aplikasi Win32 maupun
/// paket. Ikon saja (tanpa pelat), sehingga logo paket tidak tampak kecil di tengah bingkai kosong.
pub fn shell_app_icon(aumid: &str, px: u32) -> Option<TrayIcon> {
    let path = HSTRING::from(format!("shell:AppsFolder\\{aumid}"));
    // SAFETY: COM sudah aktif di thread pemanggil; HBITMAP dihapus setelah disalin oleh WIC.
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&path, None).ok()?;
        let hbm = factory
            .GetImage(
                SIZE {
                    cx: px as i32,
                    cy: px as i32,
                },
                SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK,
            )
            .ok()?;
        let wic: Option<IWICImagingFactory> =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok();
        let out = wic.and_then(|wic| {
            let bmp = wic
                .CreateBitmapFromHBITMAP(hbm, HPALETTE::default(), WICBitmapUseAlpha)
                .ok()?;
            scale_source(&wic, &bmp.cast().ok()?, px)
        });
        let _ = DeleteObject(hbm.into());
        out
    }
}

unsafe fn scale_source(
    wic: &IWICImagingFactory,
    source: &IWICBitmapSource,
    px: u32,
) -> Option<TrayIcon> {
    let scaler = wic.CreateBitmapScaler().ok()?;
    scaler
        .Initialize(source, px, px, WICBitmapInterpolationModeFant)
        .ok()?;
    let converter = wic.CreateFormatConverter().ok()?;
    converter
        .Initialize(
            &scaler,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
        .ok()?;
    let mut pixels = vec![0u8; (px * px * 4) as usize];
    converter
        .CopyPixels(std::ptr::null(), px * 4, &mut pixels)
        .ok()?;
    Some(TrayIcon {
        size: px,
        pixels: pixels.into(),
    })
}

fn read_reg_sz(hkey: HKEY, value: PCWSTR) -> Option<String> {
    let mut bytes = 0u32;
    // SAFETY: query ukuran lalu baca string UTF-16 dari registry.
    unsafe {
        if RegGetValueW(
            hkey,
            None,
            value,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut bytes),
        )
        .is_err()
            || bytes < 2
        {
            return None;
        }
        let mut buf = vec![0u16; (bytes as usize) / 2];
        if RegGetValueW(
            hkey,
            None,
            value,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
            Some(&mut bytes),
        )
        .is_err()
        {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..end]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_in_session_zero_is_not_a_tray_app() {
        let procs = vec![
            ("officeclicktorun.exe".to_string(), 7240, Some(0)),
            ("discord.exe".to_string(), 100, Some(1)),
            ("unknown.exe".to_string(), 200, None),
        ];
        let m = pick_session_processes(procs, Some(1));
        assert_eq!(m.get("discord.exe"), Some(&100));
        assert!(!m.contains_key("officeclicktorun.exe"));
        assert!(!m.contains_key("unknown.exe"));
    }

    #[test]
    fn same_name_prefers_the_process_in_my_session() {
        let procs = vec![
            ("foo.exe".to_string(), 1, Some(0)),
            ("foo.exe".to_string(), 2, Some(1)),
        ];
        assert_eq!(
            pick_session_processes(procs, Some(1)).get("foo.exe"),
            Some(&2)
        );
    }

    #[test]
    fn unknown_own_session_keeps_old_behaviour() {
        let procs = vec![("a.exe".to_string(), 1, Some(0))];
        assert_eq!(pick_session_processes(procs, None).get("a.exe"), Some(&1));
    }

    #[test]
    fn tray_names_and_exclusions() {
        assert!(is_excluded("explorer.exe"));
        assert!(is_excluded("wictop.exe"));
        assert!(!is_excluded("discord.exe"));
        assert_eq!(
            display_name("Discord\nOnline", r"C:\Apps\Discord.exe"),
            "Discord"
        );
        assert_eq!(display_name("", r"C:\Apps\Telegram.exe"), "Telegram");
        assert_eq!(
            friendly_name("Mister Download Manager 0.5.2", "", "", r"C:\m.exe"),
            "Mister Download Manager"
        );
        assert_eq!(
            friendly_name("Steam - synchronizing", "", "", "s.exe"),
            "Steam"
        );
        assert_eq!(
            friendly_name("", "Riot Vanguard tray", "Riot Vanguard", r"C:\vgtray.exe"),
            "Riot Vanguard"
        );
        assert_eq!(
            friendly_name("", "Vanguard Tray", "", r"C:\vgtray.exe"),
            "Vanguard"
        );
        assert_eq!(
            friendly_name(
                "",
                "Tailscale GUI client",
                "Tailscale",
                r"C:\tailscale-ipn.exe"
            ),
            "Tailscale"
        );
        assert_eq!(
            friendly_name("\u{202a}Office", "", "", r"C:\o.exe"),
            "Office"
        );
        assert_eq!(friendly_name("", "", "", r"C:\Apps\vgtray.exe"), "vgtray");
    }
}
