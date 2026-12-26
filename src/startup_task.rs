//! Startup prioritas tinggi: satu scheduled task per pengguna, trigger saat pengguna itu sendiri
//! masuk (tanpa jeda), dijalankan dengan token interaktifnya (`InteractiveToken`, `LeastPrivilege`).
//! Tanpa admin/UAC: pengguna non-admin boleh mendaftarkan task untuk dirinya sendiri asalkan trigger
//! logon menunjuk dirinya (MS-TSCH 3.2.5.1.1). Run key dimulai Explorer setelah desktop siap dan
//! diantrekan bersama aplikasi startup lain; task ini dimulai layanan Task Scheduler begitu logon.
//!
//! Hanya menyentuh task bernama [`name`] di folder akar. Tidak ada service, tidak ada SYSTEM.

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

/// Status task yang terdaftar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registered {
    /// Dimatikan pengguna lewat Task Scheduler = `false`.
    pub enabled: bool,
    /// Path exe di aksi task (kosong bila tidak terbaca).
    pub exe: String,
}

/// `DOMAIN\user` pengguna yang menjalankan proses ini.
fn account() -> Option<String> {
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    // SAFETY: buf dan len valid; len diisi jumlah karakter tanpa NUL.
    let ok = unsafe { GetUserNameExW(NameSamCompatible, Some(PWSTR(buf.as_mut_ptr())), &mut len) };
    (ok && len > 0).then(|| String::from_utf16_lossy(&buf[..len as usize]))
}

/// Nama task: per pengguna supaya akun lain di PC yang sama tidak bertabrakan.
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

/// Definisi task (skema Task Scheduler 1.2). Nilai yang sengaja diubah dari bawaan:
/// - `DisallowStartIfOnBatteries`/`StopIfGoingOnBatteries` = false (bawaan true: laptop di baterai
///   tidak akan menjalankan wictop).
/// - `ExecutionTimeLimit` = PT0S (bawaan PT72H: wictop dimatikan setelah 3 hari).
/// - `Priority` = 5 (NORMAL_PRIORITY_CLASS; bawaan 7 = BELOW_NORMAL). Bukan High/Realtime.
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

/// Path exe dari XML task (isi `<Command>` pertama).
fn command_of(xml: &str) -> Option<String> {
    let start = xml.find("<Command>")? + "<Command>".len();
    let end = start + xml[start..].find("</Command>")?;
    let raw = xml[start..end].trim();
    let raw = raw.trim_matches('"');
    (!raw.is_empty()).then(|| unescape(raw))
}

/// Jalankan `f` dengan folder akar Task Scheduler di thread MTA tersendiri. Thread pemanggil (UI)
/// hanya menunggu `join`, tidak memompa pesan, jadi tidak ada reentrancy.
fn with_root<R: Send>(f: impl FnOnce(&ITaskFolder) -> Result<R> + Send) -> Result<R> {
    std::thread::scope(|s| {
        s.spawn(|| {
            // SAFETY: COM diinisialisasi dan dilepas di thread ini sendiri.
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

/// Task milik pengguna ini, bila ada.
pub fn query() -> Option<Registered> {
    let name = name()?;
    with_root(move |root| {
        // SAFETY: panggilan COM biasa; objek dilepas oleh Drop.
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

/// Buat/perbarui task untuk `exe` (aktif).
pub fn install(exe: &Path) -> Result<()> {
    let account = account().ok_or_else(windows::core::Error::from_win32)?;
    let name = name_for(&account);
    let xml = xml_for(exe, &account);
    with_root(move |root| {
        let none = VARIANT::default();
        // SAFETY: semua argumen hidup selama panggilan.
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

/// Hapus task pengguna ini; tidak ada = sudah bersih.
pub fn remove() -> Result<()> {
    let Some(name) = name() else {
        return Ok(());
    };
    with_root(move |root| {
        // SAFETY: panggilan COM biasa.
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
        // Trigger logon dan principal = pengguna sendiri (syarat tanpa admin).
        assert_eq!(x.matches("<UserId>PC\\a&amp;b</UserId>").count(), 2);
        assert!(x.contains("<LogonType>InteractiveToken</LogonType>"));
        assert!(x.contains("<RunLevel>LeastPrivilege</RunLevel>"));
        assert!(!x.contains("HighestAvailable"));
        assert!(!x.contains("<Delay>"));
        // Bawaan yang berbahaya untuk aplikasi yang jalan terus di laptop.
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

    /// Menyentuh Task Scheduler sungguhan (membuat lalu menghapus task pengguna ini): hanya manual.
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
