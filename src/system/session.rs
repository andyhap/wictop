//! Kunci, tidur, keluar, mulai ulang, matikan. Konfirmasi diurus pemanggil.

use windows::core::Owned;
use windows::Win32::Foundation::{HANDLE, LUID};
use windows::Win32::Security::{
    AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED,
    SE_SHUTDOWN_NAME, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
};
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Shutdown::{
    ExitWindowsEx, LockWorkStation, EWX_HYBRID_SHUTDOWN, EWX_LOGOFF, EWX_POWEROFF, EWX_REBOOT,
    EWX_SHUTDOWN, SHTDN_REASON_FLAG_PLANNED, SHTDN_REASON_MAJOR_OTHER,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// Aksi daya yang meminta konfirmasi.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PowerKind {
    Restart,
    ShutDown,
    SignOut,
}

/// Pelaksana aksi daya; tes memakai yang palsu supaya tidak pernah memanggil Windows sungguhan.
pub trait PowerBackend {
    fn run(&self, kind: PowerKind);
}

/// Pelaksana sungguhan (menghormati `WICTOP_POWER_DRYRUN=1`).
pub struct SystemPower;

impl PowerBackend for SystemPower {
    fn run(&self, kind: PowerKind) {
        match kind {
            PowerKind::Restart => restart(),
            PowerKind::ShutDown => shut_down(),
            PowerKind::SignOut => sign_out(),
        }
    }
}

/// `WICTOP_POWER_DRYRUN=1`: semua aksi daya (kunci, tidur, keluar, mulai ulang, matikan) hanya
/// ditulis ke `%TEMP%\wictop-power-dryrun.log`, tidak dijalankan. Untuk pengujian.
fn dry_run(action: &str) -> bool {
    if std::env::var("WICTOP_POWER_DRYRUN").as_deref() != Ok("1") {
        return false;
    }
    use std::io::Write;
    let path = std::env::temp_dir().join("wictop-power-dryrun.log");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "dry-run: {action}");
    }
    true
}

pub fn lock() {
    if dry_run("lock") {
        return;
    }
    // SAFETY: tanpa prasyarat.
    unsafe {
        let _ = LockWorkStation();
    }
}

pub fn sleep() {
    if dry_run("sleep") {
        return;
    }
    allow_shutdown();
    // SAFETY: tidur biasa (bukan hibernasi), aplikasi boleh menolak.
    unsafe {
        SetSuspendState(false, false, false);
    }
}

pub fn sign_out() {
    if dry_run("sign_out") {
        return;
    }
    // SAFETY: tanpa prasyarat.
    unsafe {
        let _ = ExitWindowsEx(EWX_LOGOFF, SHTDN_REASON_MAJOR_OTHER);
    }
}

pub fn restart() {
    if dry_run("restart") {
        return;
    }
    allow_shutdown();
    // SAFETY: hak shutdown sudah diminta.
    unsafe {
        let _ = ExitWindowsEx(
            EWX_REBOOT,
            SHTDN_REASON_MAJOR_OTHER | SHTDN_REASON_FLAG_PLANNED,
        );
    }
}

pub fn shut_down() {
    if dry_run("shut_down") {
        return;
    }
    allow_shutdown();
    // SAFETY: seperti di atas. Hybrid = ikut pengaturan "fast startup" seperti menu Start.
    unsafe {
        let _ = ExitWindowsEx(
            EWX_SHUTDOWN | EWX_POWEROFF | EWX_HYBRID_SHUTDOWN,
            SHTDN_REASON_MAJOR_OTHER | SHTDN_REASON_FLAG_PLANNED,
        );
    }
}

/// Hak SeShutdownPrivilege dimiliki setiap pengguna, tapi harus diaktifkan dulu.
fn allow_shutdown() {
    // SAFETY: token proses sendiri; struct diisi lengkap.
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token).is_err() {
            return;
        }
        let token = Owned::new(token);
        let mut luid = LUID::default();
        if LookupPrivilegeValueW(None, SE_SHUTDOWN_NAME, &mut luid).is_err() {
            return;
        }
        let privileges = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        let _ = AdjustTokenPrivileges(*token, false, Some(&privileges), 0, None, None);
    }
}
