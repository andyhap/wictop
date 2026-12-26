//! Auto-start per pengguna, dua mode, tanpa admin/UAC:
//! - **Normal**: `HKCU\...\Run`. Hanya menyentuh nilai "wictop" di Run dan di
//!   `Explorer\StartupApproved\Run`; tidak pernah HKLM atau nilai aplikasi lain.
//! - **High priority**: scheduled task milik pengguna ini (`startup_task`), dimulai saat logon tanpa
//!   antrean startup Explorer. Saat mode ini aktif, nilai Run dihapus supaya wictop tidak dimulai dua kali.
//!
//! `StartupApproved\Run` dipakai Windows (Task Manager > Startup) untuk menyala/matikan entri Run:
//! nilai biner dengan byte pertama genap (02/06) = diaktifkan, ganjil (03/07) = dimatikan
//! pengguna. Tanpa nilai = diaktifkan. `enabled()` mencerminkan itu.

use std::path::Path;

use windows::core::{Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ,
    RRF_RT_REG_BINARY, RRF_RT_REG_SZ,
};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APPROVED_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const VALUE: &str = "wictop";

/// Lokasi registry; produksi memakai kunci Windows sungguhan, tes memakai kunci sementara.
struct Target {
    run: HSTRING,
    approved: HSTRING,
    value: HSTRING,
}

impl Target {
    fn system() -> Self {
        Self {
            run: HSTRING::from(RUN_KEY),
            approved: HSTRING::from(APPROVED_KEY),
            value: HSTRING::from(VALUE),
        }
    }
}

/// Perintah Run untuk `exe`: path diapit kutip supaya spasi aman.
fn command_for(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

/// Path exe dari isi nilai Run (dengan atau tanpa kutip, argumen sesudahnya diabaikan).
fn exe_of(command: &str) -> &str {
    let c = command.trim();
    if let Some(rest) = c.strip_prefix('"') {
        rest.split('"').next().unwrap_or(rest)
    } else {
        c.split_whitespace().next().unwrap_or(c)
    }
}

fn same_path(a: &str, b: &str) -> bool {
    a.replace('/', "\\")
        .eq_ignore_ascii_case(&b.replace('/', "\\"))
}

/// Byte pertama nilai StartupApproved ganjil = dimatikan pengguna.
fn approved_disabled(first_byte: Option<u8>) -> bool {
    first_byte.is_some_and(|b| b & 1 == 1)
}

fn read_string(key: &HSTRING, value: &HSTRING) -> Option<String> {
    let mut size = 0u32;
    // SAFETY: hanya menanyakan ukuran; semua penunjuk valid selama pemanggilan.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
    };
    if status != ERROR_SUCCESS || size == 0 {
        return None;
    }
    let mut buf = vec![0u16; (size as usize).div_ceil(2)];
    // SAFETY: buf cukup besar untuk `size` byte.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

fn first_byte(key: &HSTRING, value: &HSTRING) -> Option<u8> {
    let mut buf = [0u8; 16];
    let mut size = buf.len() as u32;
    // SAFETY: buf dan size valid; data lebih panjang dari buf menghasilkan error (diabaikan).
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    (status == ERROR_SUCCESS && size > 0).then_some(buf[0])
}

fn delete_value(key: &HSTRING, value: &HSTRING) -> Result<()> {
    // SAFETY: string valid selama pemanggilan.
    let status = unsafe {
        RegDeleteKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(value.as_ptr()),
        )
    };
    // Tidak ada nilai/kunci = sudah bersih.
    if status == ERROR_FILE_NOT_FOUND || status == ERROR_SUCCESS {
        Ok(())
    } else {
        status.ok()
    }
}

fn write_run(t: &Target, command: &str) -> Result<()> {
    let wide: Vec<u16> = command.encode_utf16().chain([0]).collect();
    // SAFETY: panjang dalam byte termasuk NUL penutup.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(t.run.as_ptr()),
            PCWSTR(t.value.as_ptr()),
            REG_SZ.0,
            Some(wide.as_ptr().cast()),
            (wide.len() * 2) as u32,
        )
        .ok()
    }
}

fn is_enabled(t: &Target) -> bool {
    read_string(&t.run, &t.value).is_some() && !approved_disabled(first_byte(&t.approved, &t.value))
}

fn set_for(t: &Target, on: bool, exe: &Path) -> Result<()> {
    if !on {
        // Hanya nilai Run milik wictop; nilai StartupApproved dibiarkan (tidak berbahaya) tetapi
        // dibersihkan juga supaya tidak tertinggal.
        delete_value(&t.run, &t.value)?;
        return delete_value(&t.approved, &t.value);
    }
    write_run(t, &command_for(exe))?;
    // Tanpa nilai = diaktifkan; ini juga membatalkan "Disabled" dari Task Manager untuk wictop.
    delete_value(&t.approved, &t.value)
}

/// Perbarui Run hanya bila exe yang terdaftar sudah TIDAK ADA di disk (path usang, mis. exe
/// dipindah). Exe terdaftar yang masih ada tidak diubah walau berbeda dengan exe yang berjalan,
/// supaya build uji/salinan lain tidak membajak auto-start.
fn refresh_for(t: &Target, exe: &Path) -> Result<bool> {
    let Some(current) = read_string(&t.run, &t.value) else {
        return Ok(false);
    };
    let registered = exe_of(&current);
    if Path::new(registered).exists() || same_path(registered, &exe.display().to_string()) {
        return Ok(false);
    }
    write_run(t, &command_for(exe))?;
    Ok(true)
}

/// Mode auto-start yang sedang berlaku.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Off,
    Normal,
    High,
}

/// Mode dari keadaan Windows: task aktif = High; nilai Run aktif = Normal.
fn mode_from(task_enabled: bool, run_enabled: bool) -> Mode {
    if task_enabled {
        Mode::High
    } else if run_enabled {
        Mode::Normal
    } else {
        Mode::Off
    }
}

pub fn mode() -> Mode {
    let task = crate::startup_task::query().is_some_and(|t| t.enabled);
    mode_from(task, run_enabled())
}

/// Auto-start aktif (mode apa pun).
pub fn enabled() -> bool {
    mode() != Mode::Off
}

/// Hanya nilai Run (dipakai pembaruan: pemasang hanya mengurus Run).
pub fn run_enabled() -> bool {
    is_enabled(&Target::system())
}

/// Nyala/mati dari menu: menyalakan memakai Normal, kecuali High sudah aktif.
pub fn set(on: bool) -> Result<()> {
    match (on, mode()) {
        (true, Mode::High) => Ok(()),
        (true, _) => set_mode(Mode::Normal),
        (false, _) => set_mode(Mode::Off),
    }
}

pub fn set_mode(m: Mode) -> Result<()> {
    let exe = std::env::current_exe()?;
    let run = Target::system();
    match m {
        Mode::Off => {
            // Run tetap dihapus walau task gagal dihapus; error task dilaporkan sesudahnya.
            let task = crate::startup_task::remove();
            set_for(&run, false, &exe)?;
            task
        }
        Mode::Normal => {
            set_for(&run, true, &exe)?;
            crate::startup_task::remove()
        }
        Mode::High => {
            // Run baru dihapus setelah task pasti terdaftar: gagal = mode lama tetap utuh.
            crate::startup_task::install(&exe)?;
            set_for(&run, false, &exe)
        }
    }
}

/// Untuk pencopot: hapus task hanya bila menunjuk exe ini (task salinan lain dibiarkan).
pub fn remove_own_task() -> Result<()> {
    let exe = std::env::current_exe()?;
    match crate::startup_task::query() {
        Some(t) if same_path(&t.exe, &exe.display().to_string()) => crate::startup_task::remove(),
        _ => Ok(()),
    }
}

/// Dipanggil saat start: perbarui path usang, dan rapikan Run bila mode High aktif (mis. pemasang
/// manual mencentang "Run at login" lagi untuk exe yang sama).
pub fn refresh_path() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let run = Target::system();
    if let Some(task) = crate::startup_task::query().filter(|t| t.enabled) {
        if !task.exe.is_empty() && !Path::new(&task.exe).exists() {
            let _ = crate::startup_task::install(&exe);
        }
        // Hanya Run yang menunjuk exe yang sama dengan task: salinan uji tidak menyentuh milik lain.
        let duplicate =
            read_string(&run.run, &run.value).is_some_and(|cmd| same_path(exe_of(&cmd), &task.exe));
        if duplicate {
            let _ = set_for(&run, false, &exe);
        }
        return;
    }
    let _ = refresh_for(&run, &exe);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use windows::Win32::System::Registry::RegDeleteTreeW;

    /// Kunci uji sementara di HKCU\Software\wictop-test-<pid>; dihapus saat di-drop.
    struct TestKey(String);

    impl TestKey {
        fn new(tag: &str) -> (Self, Target) {
            let root = format!("Software\\wictop-test-{}-{tag}", std::process::id());
            let t = Target {
                run: HSTRING::from(format!("{root}\\Run")),
                approved: HSTRING::from(format!("{root}\\StartupApproved\\Run")),
                value: HSTRING::from("wictop"),
            };
            (Self(root), t)
        }
    }

    impl Drop for TestKey {
        fn drop(&mut self) {
            // SAFETY: string valid; hanya kunci uji milik tes ini.
            unsafe {
                let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(HSTRING::from(&self.0).as_ptr()));
            }
        }
    }

    fn write_approved(t: &Target, bytes: &[u8]) {
        // SAFETY: data valid selama pemanggilan.
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                PCWSTR(t.approved.as_ptr()),
                PCWSTR(t.value.as_ptr()),
                windows::Win32::System::Registry::REG_BINARY.0,
                Some(bytes.as_ptr().cast()),
                bytes.len() as u32,
            )
            .ok()
            .unwrap();
        }
    }

    #[test]
    fn command_is_quoted_and_parsed_back() {
        let exe = PathBuf::from(r"C:\Program Files\wic top\wictop.exe");
        let cmd = command_for(&exe);
        assert_eq!(cmd, r#""C:\Program Files\wic top\wictop.exe""#);
        assert_eq!(exe_of(&cmd), r"C:\Program Files\wic top\wictop.exe");
        assert_eq!(exe_of(r"C:\a\b.exe --x"), r"C:\a\b.exe");
        assert!(same_path(r"c:\A\b.exe", r"C:/a/B.exe"));
    }

    #[test]
    fn task_wins_over_run_and_disabled_task_falls_back() {
        assert_eq!(mode_from(true, true), Mode::High);
        assert_eq!(mode_from(true, false), Mode::High);
        assert_eq!(mode_from(false, true), Mode::Normal);
        assert_eq!(mode_from(false, false), Mode::Off);
    }

    #[test]
    fn approved_byte_parity() {
        assert!(!approved_disabled(None));
        assert!(!approved_disabled(Some(0x02)));
        assert!(!approved_disabled(Some(0x06)));
        assert!(approved_disabled(Some(0x03)));
        assert!(approved_disabled(Some(0x07)));
    }

    #[test]
    fn set_on_off_is_idempotent_and_clean() {
        let (_guard, t) = TestKey::new("onoff");
        let exe = PathBuf::from(r"C:\tools\wictop\wictop.exe");
        assert!(!is_enabled(&t));
        set_for(&t, false, &exe).unwrap(); // tidak ada apa-apa: tidak error
        set_for(&t, true, &exe).unwrap();
        set_for(&t, true, &exe).unwrap();
        assert!(is_enabled(&t));
        assert_eq!(
            read_string(&t.run, &t.value).unwrap(),
            r#""C:\tools\wictop\wictop.exe""#
        );
        set_for(&t, false, &exe).unwrap();
        set_for(&t, false, &exe).unwrap();
        assert!(!is_enabled(&t));
        assert!(read_string(&t.run, &t.value).is_none());
    }

    #[test]
    fn startup_approved_disabled_is_respected_and_cleared_on_enable() {
        let (_guard, t) = TestKey::new("approved");
        let exe = PathBuf::from(r"C:\tools\wictop\wictop.exe");
        set_for(&t, true, &exe).unwrap();
        write_approved(&t, &[0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(!is_enabled(&t), "dimatikan lewat Task Manager");
        write_approved(&t, &[0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(is_enabled(&t));
        write_approved(&t, &[0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        set_for(&t, true, &exe).unwrap(); // menyalakan lagi dari wictop
        assert!(is_enabled(&t));
    }

    #[test]
    fn existing_registered_exe_is_not_hijacked() {
        let (_guard, t) = TestKey::new("keep");
        // Exe terdaftar = exe tes ini (pasti ada), exe yang berjalan = path lain.
        let registered = std::env::current_exe().unwrap();
        let other = PathBuf::from(r"D:\wictop-testoot\wictop.exe");
        set_for(&t, true, &registered).unwrap();
        assert!(!refresh_for(&t, &other).unwrap());
        assert_eq!(
            read_string(&t.run, &t.value).unwrap(),
            command_for(&registered)
        );
    }

    #[test]
    fn missing_registered_exe_is_updated() {
        let (_guard, t) = TestKey::new("stale");
        let old = PathBuf::from(r"C:\wictop-test-tidak-ada\wictop.exe");
        let new = std::env::current_exe().unwrap();
        set_for(&t, true, &old).unwrap();
        assert!(refresh_for(&t, &new).unwrap());
        assert_eq!(read_string(&t.run, &t.value).unwrap(), command_for(&new));
        assert!(!refresh_for(&t, &new).unwrap(), "sudah benar: tak menulis");
    }

    #[test]
    fn disabled_autostart_is_never_written() {
        let (_guard, t) = TestKey::new("off");
        let new = std::env::current_exe().unwrap();
        assert!(!refresh_for(&t, &new).unwrap());
        assert!(read_string(&t.run, &t.value).is_none());
    }
}
