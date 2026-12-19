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

pub fn lock() {
    // SAFETY: tanpa prasyarat.
    unsafe {
        let _ = LockWorkStation();
    }
}

pub fn sleep() {
    allow_shutdown();
    // SAFETY: tidur biasa (bukan hibernasi), aplikasi boleh menolak.
    unsafe {
        SetSuspendState(false, false, false);
    }
}

pub fn sign_out() {
    // SAFETY: tanpa prasyarat.
    unsafe {
        let _ = ExitWindowsEx(EWX_LOGOFF, SHTDN_REASON_MAJOR_OTHER);
    }
}

pub fn restart() {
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
