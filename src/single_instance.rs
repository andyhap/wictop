//! Satu instance per sesi login lewat named mutex.

use windows::core::{w, Owned};
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;

/// None kalau instance lain sudah jalan. Simpan hasilnya selama program hidup.
pub fn acquire() -> Option<Owned<HANDLE>> {
    // SAFETY: GetLastError dibaca tepat setelah CreateMutexW; handle ditutup oleh Owned.
    unsafe {
        let handle = CreateMutexW(None, false, w!("Local\\wictop-single-instance")).ok()?;
        let existed = GetLastError() == ERROR_ALREADY_EXISTS;
        let handle = Owned::new(handle);
        (!existed).then_some(handle)
    }
}
