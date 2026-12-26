//! Tokens in Windows Credential Manager (CRED_TYPE_GENERIC, per user on this machine). Tokens are never
//! written to config.toml, logs or crash.log; system buffers are zeroed before being freed.

use windows::core::{HSTRING, PWSTR};
use windows::Win32::Security::Credentials::{
    CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
    CRED_TYPE_GENERIC,
};

use crate::secret::{wipe, Secret};

/// Entry name of the GitHub token.
pub const GITHUB_TARGET: &str = "wictop/github-token";

/// Saves (overwrites if present). True on success.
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
    // SAFETY: the struct and name live for the call; CredWriteW only reads the blob.
    unsafe { CredWriteW(&cred, 0).is_ok() }
}

/// Reads a token; None if missing or unreadable.
pub fn load(target: &str) -> Option<Secret> {
    let name = HSTRING::from(target);
    let mut p: *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: CredReadW fills `p` with a system-owned buffer; it is zeroed, then freed with CredFree.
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

/// Whether a token is stored (the value is not returned).
pub fn exists(target: &str) -> bool {
    load(target).is_some()
}

/// Deletes a token. True if it is gone (including when it never existed).
pub fn delete(target: &str) -> bool {
    let name = HSTRING::from(target);
    // SAFETY: the name lives for the call.
    unsafe { CredDeleteW(&name, CRED_TYPE_GENERIC, None).is_ok() || !exists(target) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Uses a SEPARATE test target and cleans it up; do not run automatically.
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
