//! Daftar aplikasi tray latar belakang secara aman (read-only) untuk Windows 11.
//! Membaca `HKCU\Control Panel\NotifyIconSettings` dan mencocokkannya dengan proses yang sedang
//! berjalan lewat `CreateToolhelp32Snapshot`. Tidak pernah menyentuh taskbar bawah atau
//! menyuntikkan kode ke `explorer.exe`, dan hanya dijalankan saat menu tray dibuka.

use std::collections::HashMap;
use std::path::Path;

use windows::core::{w, BOOL, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER,
    KEY_ENUMERATE_SUB_KEYS, KEY_READ, RRF_RT_REG_SZ,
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
                let _ = RegCloseKey(sub);

                if !exe_path.is_empty() {
                    if let Some(fname) = Path::new(&exe_path).file_name().and_then(|s| s.to_str()) {
                        let lower = fname.to_ascii_lowercase();
                        if !is_excluded(&lower) {
                            if let Some(&pid) = running.get(&lower) {
                                let name = display_name(&tip, &exe_path);
                                by_exe.entry(lower).or_insert(TrayApp {
                                    name,
                                    exe_name: fname.to_string(),
                                    exe_path,
                                    pid,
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

fn running_processes() -> HashMap<String, u32> {
    let mut map = HashMap::new();
    // SAFETY: snapshot proses Win32 standar; handle ditutup sebelum kembali.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return map;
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
                map.entry(name).or_insert(entry.th32ProcessID);
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    map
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
    fn tray_names_and_exclusions() {
        assert!(is_excluded("explorer.exe"));
        assert!(is_excluded("wictop.exe"));
        assert!(!is_excluded("discord.exe"));
        assert_eq!(
            display_name("Discord\nOnline", r"C:\Apps\Discord.exe"),
            "Discord"
        );
        assert_eq!(display_name("", r"C:\Apps\Telegram.exe"), "Telegram");
    }
}
