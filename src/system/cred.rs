//! Token di Windows Credential Manager (CRED_TYPE_GENERIC, per-pengguna di mesin ini). Token tidak
//! pernah ditulis ke config.toml, log, atau crash.log; buffer dari sistem dinolkan sebelum dilepas.

use windows::core::{HSTRING, PWSTR};
use windows::Win32::Security::Credentials::{
    CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
    CRED_TYPE_GENERIC,
};

use crate::secret::{wipe, Secret};

/// Nama entri token GitHub.
pub const GITHUB_TARGET: &str = "wictop/github-token";

/// Simpan (timpa bila sudah ada). True bila berhasil.
pub fn save(target: &str, secret: &Secret) -> bool {
    if secret.is_empty() {
        return false;
    }
    let name = HSTRING::from(target);
    let cred = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(name.as_ptr() as *mut u16),
        CredentialBlobSize: secret.len() as u32,
        CredentialBlob: secret.as_bytes().as_ptr() as *mut u8,
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    // SAFETY: struktur dan nama hidup selama panggilan; CredWriteW hanya membaca blob.
    unsafe { CredWriteW(&cred, 0).is_ok() }
}

/// Baca token; None bila belum ada atau tak terbaca.
pub fn load(target: &str) -> Option<Secret> {
    let name = HSTRING::from(target);
    let mut p: *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: CredReadW mengisi `p` dengan buffer milik sistem; dinolkan lalu dilepas CredFree.
    unsafe {
        CredReadW(&name, CRED_TYPE_GENERIC, None, &mut p).ok()?;
        if p.is_null() {
            return None;
        }
        let c = &*p;
        let secret = if c.CredentialBlob.is_null() {
            None
        } else {
            let blob =
                std::slice::from_raw_parts_mut(c.CredentialBlob, c.CredentialBlobSize as usize);
            let s = Secret::from_bytes(blob);
            wipe(blob);
            s
        };
        CredFree(p as *const core::ffi::c_void);
        secret
    }
}

/// Apakah token tersimpan (isi tidak dibawa keluar).
pub fn exists(target: &str) -> bool {
    load(target).is_some()
}

/// Hapus token. True bila hilang (juga bila memang tidak ada).
pub fn delete(target: &str) -> bool {
    let name = HSTRING::from(target);
    // SAFETY: nama hidup selama panggilan.
    unsafe { CredDeleteW(&name, CRED_TYPE_GENERIC, None).is_ok() || !exists(target) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Memakai target uji TERPISAH dan membersihkannya sendiri; jangan dijalankan otomatis.
    /// `./build.sh test --release -- --ignored credential_manager_roundtrip`
    #[test]
    #[ignore]
    fn credential_manager_roundtrip() {
        const T: &str = "wictop/test-token";
        let _ = delete(T);
        assert!(!exists(T));
        let s = Secret::from_bytes(b"test-value-123").unwrap();
        assert!(save(T, &s));
        assert_eq!(load(T).unwrap().as_bytes(), b"test-value-123");
        assert!(delete(T));
        assert!(!exists(T));
    }
}
