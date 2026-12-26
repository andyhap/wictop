//! Mendeteksi dan menghentikan wictop yang berjalan DARI folder pasang tertentu. Tidak pernah
//! membunuh proses: wictop diminta keluar sendiri (`wictop.exe --quit`), lalu ditunggu.

use std::os::windows::process::CommandExt;
use std::path::Path;
use std::time::{Duration, Instant};

use windows::core::PWSTR;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};

use crate::plan::{same_path, EXE};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Ada proses `wictop.exe` yang berkas exe-nya tepat `dir\wictop.exe`?
pub fn running_from(dir: &Path) -> bool {
    let target = dir.join(EXE).display().to_string();
    // SAFETY: snapshot dan handle proses ditutup sebelum kembali.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return false;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = false;
        let mut ok = Process32FirstW(snap, &mut entry).is_ok();
        while ok && !found {
            let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
            let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
            if name.eq_ignore_ascii_case(EXE) {
                if let Ok(h) = OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION,
                    false,
                    entry.th32ProcessID,
                ) {
                    let mut buf = [0u16; 1024];
                    let mut n = buf.len() as u32;
                    if QueryFullProcessImageNameW(
                        h,
                        PROCESS_NAME_WIN32,
                        PWSTR(buf.as_mut_ptr()),
                        &mut n,
                    )
                    .is_ok()
                    {
                        let path = String::from_utf16_lossy(&buf[..n as usize]);
                        found = same_path(&path, &target);
                    }
                    let _ = CloseHandle(h);
                }
            }
            ok = Process32NextW(snap, &mut entry).is_ok();
        }
        let _ = CloseHandle(snap);
        found
    }
}

/// Minta wictop dari `dir` berhenti lalu tunggu sampai hilang. Err bila tetap hidup.
pub fn stop(dir: &Path, timeout: Duration) -> Result<(), String> {
    if !running_from(dir) {
        return Ok(());
    }
    let _ = std::process::Command::new(dir.join(EXE))
        .arg("--quit")
        .creation_flags(CREATE_NO_WINDOW)
        .status();
    let start = Instant::now();
    while start.elapsed() < timeout {
        if !running_from(dir) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Err("wictop is still running and did not close. Quit it from its menu and try again.".into())
}

/// Jalankan `dir\wictop.exe` terlepas dari pemasang (dipakai `--run` setelah pembaruan senyap). Bila
/// wictop lama masih hidup (pemasangan gagal sebelum menutupnya), salinan baru keluar sendiri karena
/// kunci instance.
pub fn launch(dir: &Path) {
    use windows::Win32::System::Threading::DETACHED_PROCESS;
    let exe = dir.join(EXE);
    if exe.is_file() {
        let _ = std::process::Command::new(&exe)
            .current_dir(dir)
            .creation_flags(DETACHED_PROCESS.0)
            .spawn();
    }
}

/// `wictop.exe --remove-startup-task`: wictop menghapus task startup High priority miliknya (hanya bila
/// task menunjuk exe ini). Ditunggu paling lama `timeout`; macet = dibiarkan, pencopotan lanjut.
pub fn remove_startup_task(exe: &Path, timeout: Duration) {
    if !exe.is_file() {
        return;
    }
    let Ok(mut child) = std::process::Command::new(exe)
        .arg("--remove-startup-task")
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
    else {
        return;
    };
    let end = Instant::now() + timeout;
    while Instant::now() < end {
        if !matches!(child.try_wait(), Ok(None)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
}
