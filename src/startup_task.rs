//! High-priority startup: one scheduled task per user, triggered when that user logs on (no delay), run with
//! their interactive token (`InteractiveToken`, `LeastPrivilege`). No admin/UAC: a non-admin user may
//! register a task for themselves as long as the logon trigger points to them (MS-TSCH 3.2.5.1.1). The Run
//! key is started by Explorer after the desktop is ready and queued with other startup apps; this task is
//! started by the Task Scheduler service right at logon.
//!
//! Only touches the task named [`name`] in the root folder. No service, no SYSTEM.

use std::path::Path;

use windows::core::{Result, BSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, VARIANT_FALSE};
use windows::Win32::Security::Authentication::Identity::{GetUserNameExW, NameSamCompatible};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::TaskScheduler::{
    ITaskFolder, ITaskService, TaskScheduler, TASK_CREATE_OR_UPDATE, TASK_LOGON_INTERACTIVE_TOKEN,
};
use windows::Win32::System::Variant::VARIANT;

/// State of the registered task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registered {
    /// `false` if the user disabled it in Task Scheduler.
    pub enabled: bool,
    /// Exe path in the task action (empty if unreadable).
    pub exe: String,
}

/// `DOMAIN\user` of the user running this process.
fn account() -> Option<String> {
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    // SAFETY: buf and len are valid; len receives the character count without the NUL.
    let ok = unsafe { GetUserNameExW(NameSamCompatible, Some(PWSTR(buf.as_mut_ptr())), &mut len) };
    (ok && len > 0).then(|| String::from_utf16_lossy(&buf[..len as usize]))
}

/// Task name: per user so other accounts on the same PC don't collide.
fn name_for(account: &str) -> String {
    let user = account.rsplit('\\').next().unwrap_or(account);
    format!("wictop ({user})")
}

pub fn name() -> Option<String> {
    account().map(|a| name_for(&a))
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Task definition (Task Scheduler schema 1.2). Values deliberately changed from the defaults:
/// - `DisallowStartIfOnBatteries`/`StopIfGoingOnBatteries` = false (default true: a laptop on battery
///   wouldn't run wictop).
/// - `ExecutionTimeLimit` = PT0S (default PT72H: wictop would be killed after 3 days).
/// - `Priority` = 5 (NORMAL_PRIORITY_CLASS; default 7 = BELOW_NORMAL). Not High/Realtime.
fn xml_for(exe: &Path, account: &str) -> String {
    let user = escape(account);
    let cmd = escape(&exe.display().to_string());
    let dir = exe
        .parent()
        .map(|d| escape(&d.display().to_string()))
        .unwrap_or_default();
    let workdir = if dir.is_empty() {
        String::new()
    } else {
        format!("<WorkingDirectory>{dir}</WorkingDirectory>")
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Author>wictop</Author>
    <Description>Starts wictop right when you sign in. Created by wictop (Settings, High Priority Startup); turning it off there removes this task.</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>{user}</UserId>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{cmd}</Command>
      {workdir}
    </Exec>
  </Actions>
</Task>
"#
    )
}

/// Exe path from the task XML (content of the first `<Command>`).
fn command_of(xml: &str) -> Option<String> {
    let start = xml.find("<Command>")? + "<Command>".len();
    let end = start + xml[start..].find("</Command>")?;
    let raw = xml[start..end].trim();
    let raw = raw.trim_matches('"');
    (!raw.is_empty()).then(|| unescape(raw))
}

/// Runs `f` with the Task Scheduler root folder on its own MTA thread. The calling (UI) thread only waits on
/// `join` and pumps no messages, so there is no reentrancy.
fn with_root<R: Send>(f: impl FnOnce(&ITaskFolder) -> Result<R> + Send) -> Result<R> {
    std::thread::scope(|s| {
        s.spawn(|| {
            // SAFETY: COM is initialized and released on this thread.
            unsafe {
                let init = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
                let out = (|| {
                    let svc: ITaskService =
                        CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
                    let none = VARIANT::default();
                    svc.Connect(&none, &none, &none, &none)?;
                    let root = svc.GetFolder(&BSTR::from("\\"))?;
                    f(&root)
                })();
                if init {
                    CoUninitialize();
                }
                out
            }
        })
        .join()
        .unwrap_or_else(|_| {
            Err(windows::core::Error::from(
                windows::Win32::Foundation::E_FAIL,
            ))
        })
    })
}

fn is_not_found(e: &windows::core::Error) -> bool {
    e.code() == ERROR_FILE_NOT_FOUND.to_hresult()
}

/// This user's task, if any.
pub fn query() -> Option<Registered> {
    let name = name()?;
    with_root(move |root| {
        // SAFETY: ordinary COM calls; objects are released by Drop.
        unsafe {
            let task = root.GetTask(&BSTR::from(name.as_str()))?;
            let enabled = task.Enabled().map(|v| v != VARIANT_FALSE).unwrap_or(true);
            let exe = task
                .Xml()
                .ok()
                .and_then(|x| command_of(&x.to_string()))
                .unwrap_or_default();
            Ok(Registered { enabled, exe })
        }
    })
    .ok()
}

/// Create/update the task for `exe` (enabled).
pub fn install(exe: &Path) -> Result<()> {
    let account = account().ok_or_else(windows::core::Error::from_win32)?;
    let name = name_for(&account);
    let xml = xml_for(exe, &account);
    with_root(move |root| {
        let none = VARIANT::default();
        // SAFETY: all arguments live for the duration of the call.
        unsafe {
            root.RegisterTask(
                &BSTR::from(name.as_str()),
                &BSTR::from(xml.as_str()),
                TASK_CREATE_OR_UPDATE.0,
                &none,
                &none,
                TASK_LOGON_INTERACTIVE_TOKEN,
                &none,
            )?;
        }
        Ok(())
    })
}

/// Delete this user's task; none = already clean.
pub fn remove() -> Result<()> {
    let Some(name) = name() else {
        return Ok(());
    };
    with_root(move |root| {
        // SAFETY: ordinary COM call.
        match unsafe { root.DeleteTask(&BSTR::from(name.as_str()), 0) } {
            Err(e) if !is_not_found(&e) => Err(e),
            _ => Ok(()),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn task_name_is_per_user() {
        assert_eq!(name_for(r"LAPTOP\andy"), "wictop (andy)");
        assert_eq!(name_for("andy"), "wictop (andy)");
    }

    #[test]
    fn xml_targets_own_logon_without_limits() {
        let exe = PathBuf::from(r"C:\Users\a & b\wictop\wictop.exe");
        let x = xml_for(&exe, r"PC\a&b");
        // Logon trigger and principal = the user themselves (required to work without admin).
        assert_eq!(x.matches("<UserId>PC\\a&amp;b</UserId>").count(), 2);
        assert!(x.contains("<LogonType>InteractiveToken</LogonType>"));
        assert!(x.contains("<RunLevel>LeastPrivilege</RunLevel>"));
        assert!(!x.contains("HighestAvailable"));
        assert!(!x.contains("<Delay>"));
        // Defaults that are harmful for an app meant to keep running on a laptop.
        assert!(x.contains("<DisallowStartIfOnBatteries>false"));
        assert!(x.contains("<StopIfGoingOnBatteries>false"));
        assert!(x.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
        assert!(x.contains("<Priority>5</Priority>"));
        assert!(x.contains(r"<WorkingDirectory>C:\Users\a &amp; b\wictop</WorkingDirectory>"));
        assert_eq!(command_of(&x).unwrap(), exe.display().to_string());
    }

    #[test]
    fn command_is_read_back_with_or_without_quotes() {
        assert_eq!(
            command_of(r#"<Exec><Command>"C:\x y\wictop.exe"</Command></Exec>"#).unwrap(),
            r"C:\x y\wictop.exe"
        );
        assert!(command_of("<Exec><Command></Command></Exec>").is_none());
        assert!(command_of("<Exec/>").is_none());
    }

    /// Touches the real Task Scheduler (creates then deletes this user's task): manual only.
    #[test]
    #[ignore]
    fn real_install_query_remove_roundtrip() {
        let exe = std::env::current_exe().unwrap();
        install(&exe).unwrap();
        let q = query().unwrap();
        assert!(q.enabled);
        assert_eq!(q.exe, exe.display().to_string());
        remove().unwrap();
        assert!(query().is_none());
        remove().unwrap();
    }
}
