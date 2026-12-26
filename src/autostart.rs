//! Per-user auto-start, two modes, no admin/UAC:
//! - **Normal**: `HKCU\...\Run`. Only touches the "wictop" value in Run and in
//!   `Explorer\StartupApproved\Run`; never HKLM or another app's values.
//! - **High priority**: a scheduled task owned by this user (`startup_task`), started at logon without
//!   waiting in Explorer's startup queue. In this mode the Run value is removed so wictop isn't started twice.
//!
//! Windows uses `StartupApproved\Run` (Task Manager > Startup) to enable/disable Run entries: a binary value
//! with an even first byte (02/06) = enabled, odd (03/07) = disabled by the user. No value = enabled.
//! `enabled()` reflects that.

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

/// Registry locations; production uses the real Windows keys, tests use temporary ones.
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

/// Run command for `exe`: the path is quoted so spaces are safe.
fn command_for(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

/// Exe path from a Run value (quoted or not; arguments after it are ignored).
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

/// An odd first byte in the StartupApproved value = disabled by the user.
fn approved_disabled(first_byte: Option<u8>) -> bool {
    first_byte.is_some_and(|b| b & 1 == 1)
}

fn read_string(key: &HSTRING, value: &HSTRING) -> Option<String> {
    let mut size = 0u32;
    // SAFETY: only queries the size; all pointers are valid for the duration of the call.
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
    // SAFETY: buf is large enough for `size` bytes.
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
    // SAFETY: buf and size are valid; data longer than buf yields an error (ignored).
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
    // SAFETY: the strings are valid for the duration of the call.
    let status = unsafe {
        RegDeleteKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(value.as_ptr()),
        )
    };
    // No value/key = already clean.
    if status == ERROR_FILE_NOT_FOUND || status == ERROR_SUCCESS {
        Ok(())
    } else {
        status.ok()
    }
}

fn write_run(t: &Target, command: &str) -> Result<()> {
    let wide: Vec<u16> = command.encode_utf16().chain([0]).collect();
    // SAFETY: the byte length includes the terminating NUL.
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
        // Only wictop's Run value matters; a leftover StartupApproved value is harmless but is removed too.
        delete_value(&t.run, &t.value)?;
        return delete_value(&t.approved, &t.value);
    }
    write_run(t, &command_for(exe))?;
    // No value = enabled; this also undoes a Task Manager "Disabled" for wictop.
    delete_value(&t.approved, &t.value)
}

/// Updates Run only if the registered exe no longer exists on disk (stale path, e.g. the exe was moved).
/// A registered exe that still exists is kept even if it differs from the running one, so a test build or
/// another copy doesn't take over auto-start.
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

/// The auto-start mode in effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Off,
    Normal,
    High,
}

/// Mode from the Windows state: task enabled = High; Run value enabled = Normal.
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

/// Auto-start is on (either mode).
pub fn enabled() -> bool {
    mode() != Mode::Off
}

/// Run value only (used by updates: the installer manages only Run).
pub fn run_enabled() -> bool {
    is_enabled(&Target::system())
}

/// On/off from the menu: turning on uses Normal unless High is already active.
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
            // Run is removed even if deleting the task fails; the task error is reported afterwards.
            let task = crate::startup_task::remove();
            set_for(&run, false, &exe)?;
            task
        }
        Mode::Normal => {
            set_for(&run, true, &exe)?;
            crate::startup_task::remove()
        }
        Mode::High => {
            // Remove Run only once the task is surely registered: on failure the old mode stays intact.
            crate::startup_task::install(&exe)?;
            set_for(&run, false, &exe)
        }
    }
}

/// For the uninstaller: removes the task only if it points to this exe (another copy's task is left).
pub fn remove_own_task() -> Result<()> {
    let exe = std::env::current_exe()?;
    match crate::startup_task::query() {
        Some(t) if same_path(&t.exe, &exe.display().to_string()) => crate::startup_task::remove(),
        _ => Ok(()),
    }
}

/// Called at startup: updates a stale path, and tidies Run while High is active (e.g. the manual installer
/// ticked "Run at login" again for the same exe).
pub fn refresh_path() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let run = Target::system();
    if let Some(task) = crate::startup_task::query().filter(|t| t.enabled) {
        if !task.exe.is_empty() && !Path::new(&task.exe).exists() {
            let _ = crate::startup_task::install(&exe);
        }
        // Only a Run value pointing to the same exe as the task: a test copy doesn't touch another's.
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

    /// Temporary test key at HKCU\Software\wictop-test-<pid>; deleted on drop.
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
            // SAFETY: valid string; only this test's own key.
            unsafe {
                let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(HSTRING::from(&self.0).as_ptr()));
            }
        }
    }

    fn write_approved(t: &Target, bytes: &[u8]) {
        // SAFETY: data is valid for the duration of the call.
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
        set_for(&t, false, &exe).unwrap(); // nothing there: not an error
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
        set_for(&t, true, &exe).unwrap(); // turned on again from wictop
        assert!(is_enabled(&t));
    }

    #[test]
    fn existing_registered_exe_is_not_hijacked() {
        let (_guard, t) = TestKey::new("keep");
        // Registered exe = this test exe (surely exists), running exe = another path.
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
