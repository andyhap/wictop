//! One instance per login session, via a named mutex.

use windows::core::{w, Owned};
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows::Win32::System::Threading::CreateMutexW;

/// None if another instance is running. Keep the result for the lifetime of the program.
pub fn acquire() -> Option<Owned<HANDLE>> {
    // SAFETY: GetLastError is read right after CreateMutexW; the handle is closed by Owned.
    unsafe {
        let handle = CreateMutexW(None, false, w!("Local\\wictop-single-instance")).ok()?;
        let existed = GetLastError() == ERROR_ALREADY_EXISTS;
        let handle = Owned::new(handle);
        (!existed).then_some(handle)
    }
}
