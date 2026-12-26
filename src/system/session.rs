//! Kunci, tidur, keluar, mulai ulang, matikan. Konfirmasi diurus pemanggil.

use windows::core::w;
use windows::core::Owned;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::Foundation::{HANDLE, LUID};
use windows::Win32::Security::{
    AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED,
    SE_SHUTDOWN_NAME, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES,
};
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD};
use windows::Win32::System::Shutdown::{
    ExitWindowsEx, LockWorkStation, EWX_ARSO, EWX_HYBRID_SHUTDOWN, EWX_LOGOFF, EWX_POWEROFF,
    EWX_REBOOT, EWX_SHUTDOWN, EXIT_WINDOWS_FLAGS, SHTDN_REASON_FLAG_PLANNED,
    SHTDN_REASON_MAJOR_OTHER, SHTDN_REASON_MINOR_OTHER,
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
        let _ = ExitWindowsEx(EWX_LOGOFF, REASON);
    }
}

/// Alasan yang dicatat di log System (event 1074): "Other (Planned)". Dokumentasi ExitWindowsEx melarang 0
/// (tercatat sebagai alasan tak dikenal), jadi bendera PLANNED dipakai untuk aksi yang dipilih pengguna.
const REASON: windows::Win32::System::Shutdown::SHUTDOWN_REASON =
    windows::Win32::System::Shutdown::SHUTDOWN_REASON(
        SHTDN_REASON_MAJOR_OTHER.0 | SHTDN_REASON_MINOR_OTHER.0 | SHTDN_REASON_FLAG_PLANNED.0,
    );

/// Bendera ExitWindowsEx untuk restart/matikan: (utama, cadangan bila Windows menolak yang utama).
///
/// - Restart: `EWX_REBOOT | EWX_ARSO`. ARSO (Automatic Restart Sign-On) = Windows masuk otomatis lalu mengunci
///   sesi seperti restart dari menu Start, sehingga layar kunci yang tampil milik pengguna. Windows tetap
///   menerapkan kebijakan ARSO-nya sendiri (bila dimatikan/tidak aman, restart biasa).
/// - Matikan: `EWX_SHUTDOWN | EWX_POWEROFF`, ditambah `EWX_HYBRID_SHUTDOWN` bila Fast Startup aktif (atau
///   tidak terbaca; sama dengan perilaku lama), dan `EWX_ARSO` (padanan `shutdown /sg`).
/// - Cadangan: bendera yang sama tanpa ARSO.
pub fn exit_flags(kind: PowerKind, fast_startup: Option<bool>) -> Option<(u32, u32)> {
    let base = match kind {
        PowerKind::Restart => EWX_REBOOT.0,
        PowerKind::ShutDown => {
            let hybrid = if fast_startup.unwrap_or(true) {
                EWX_HYBRID_SHUTDOWN.0
            } else {
                0
            };
            EWX_SHUTDOWN.0 | EWX_POWEROFF.0 | hybrid
        }
        PowerKind::SignOut => return None,
    };
    Some((base | EWX_ARSO.0, base))
}

/// Pengaturan Fast Startup Windows (`HiberbootEnabled`, hanya dibaca). None bila tak terbaca.
fn fast_startup() -> Option<bool> {
    let mut value = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: buffer DWORD lokal dengan ukuran yang benar.
    let st = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SYSTEM\CurrentControlSet\Control\Session Manager\Power"),
            w!("HiberbootEnabled"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut core::ffi::c_void),
            Some(&mut size),
        )
    };
    (st == ERROR_SUCCESS).then_some(value != 0)
}

fn exit_windows(kind: PowerKind, action: &str) {
    let Some((main, fallback)) = exit_flags(kind, fast_startup()) else {
        return;
    };
    if dry_run(&format!(
        "{action} flags=0x{main:08x} fallback=0x{fallback:08x} reason=0x{:08x}",
        REASON.0
    )) {
        return;
    }
    allow_shutdown();
    // SAFETY: hak shutdown sudah diminta; ExitWindowsEx asinkron dan hanya memulai prosesnya.
    unsafe {
        if ExitWindowsEx(EXIT_WINDOWS_FLAGS(main), REASON).is_err() {
            let _ = ExitWindowsEx(EXIT_WINDOWS_FLAGS(fallback), REASON);
        }
    }
}

pub fn restart() {
    exit_windows(PowerKind::Restart, "restart");
}

pub fn shut_down() {
    exit_windows(PowerKind::ShutDown, "shut_down");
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_and_shutdown_request_arso_with_plain_fallback() {
        let (main, fallback) = exit_flags(PowerKind::Restart, Some(true)).unwrap();
        assert_eq!(main, 0x0000_0002 | 0x0400_0000, "EWX_REBOOT | EWX_ARSO");
        assert_eq!(fallback, 0x0000_0002);
        let (main, fallback) = exit_flags(PowerKind::ShutDown, Some(true)).unwrap();
        assert_eq!(main, 0x0000_0001 | 0x0000_0008 | 0x0040_0000 | 0x0400_0000);
        assert_eq!(fallback, 0x0000_0001 | 0x0000_0008 | 0x0040_0000);
        assert!(exit_flags(PowerKind::SignOut, Some(true)).is_none());
    }

    #[test]
    fn shutdown_follows_fast_startup_setting() {
        let off = exit_flags(PowerKind::ShutDown, Some(false)).unwrap();
        assert_eq!(off.1 & 0x0040_0000, 0, "Fast Startup mati = shutdown penuh");
        let unknown = exit_flags(PowerKind::ShutDown, None).unwrap();
        assert_ne!(
            unknown.1 & 0x0040_0000,
            0,
            "tak terbaca = hybrid seperti sebelumnya"
        );
        // Restart tidak pernah hybrid.
        assert_eq!(
            exit_flags(PowerKind::Restart, Some(true)).unwrap().0 & 0x0040_0000,
            0
        );
    }

    #[test]
    fn reason_is_other_planned_never_zero() {
        assert_eq!(REASON.0, 0x8000_0000);
    }
}
