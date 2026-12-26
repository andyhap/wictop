//! Update from About: download the release's `wictop-setup.exe` (no token for a public repo; a stored token
//! is used as in the version check), verify it, then run it silently (`/S --run`). The installer closes
//! wictop, overwrites the exe and starts it again; wictop itself never writes to its own exe.
//!
//! Security rules:
//! - Only a wictop installed BY the installer (exe folder = `InstallLocation` in the registry) offers
//!   "Install Update"; portable/dev copies still open the release page, so such a copy has no way to
//!   overwrite another installation.
//! - The token is only sent to `api.github.com`. GitHub redirects the asset to a signed CDN URL; the redirect
//!   is read manually, its host must be `*.githubusercontent.com` (HTTPS), and the CDN request carries NO
//!   token.
//! - The file must be exactly the size listed in the release, start with `MZ`, and (when the release has a
//!   `digest`) match its SHA-256. The installer is written to `%TEMP%\wictop-update` via a temporary file.
//! - The pure parts (SHA-256, redirect validation, arguments, folder comparison) need no network to test.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND, LPARAM, WPARAM};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::secret::wipe_u16;
use crate::system::{cred, http};
use crate::update::{self, Asset, CheckError};

/// Posted to the About window when there is install progress or a result.
pub const WM_INSTALL_STEP: u32 = WM_APP + 22;

const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\wictop";
const TEMP_DIR_NAME: &str = "wictop-update";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const DETACHED_PROCESS: u32 = 0x0000_0008;

// ---------- SHA-256 ----------

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// SHA-256 (FIPS 180-4) as 64 lowercase hex digits.
pub fn sha256_hex(data: &[u8]) -> String {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut block = |chunk: &[u8]| {
        let mut w = [0u32; 64];
        for (i, c) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes([c[0], c[1], c[2], c[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7]
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [
                t1.wrapping_add(t2),
                v[0],
                v[1],
                v[2],
                v[3].wrapping_add(t1),
                v[4],
                v[5],
                v[6],
            ];
        }
        for (a, b) in h.iter_mut().zip(v) {
            *a = a.wrapping_add(b);
        }
    };
    let (full, rest) = data.as_chunks::<64>();
    for c in full {
        block(c);
    }
    let mut tail = [0u8; 128];
    tail[..rest.len()].copy_from_slice(rest);
    tail[rest.len()] = 0x80;
    let total = if rest.len() < 56 { 64 } else { 128 };
    tail[total - 8..total].copy_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for c in &tail.as_chunks::<64>().0[..total / 64] {
        block(c);
    }
    h.iter().map(|x| format!("{x:08x}")).collect()
}

// ---------- pure checks ----------

/// A download is valid when the size matches exactly, it starts with `MZ` and the SHA-256 (if known) matches.
pub fn verify(bytes: &[u8], asset: &Asset) -> bool {
    bytes.len() as u64 == asset.size
        && bytes.starts_with(b"MZ")
        && asset
            .sha256
            .as_deref()
            .is_none_or(|want| sha256_hex(bytes) == want)
}

/// Allowed asset CDN hosts: subdomains of `githubusercontent.com`.
pub fn is_cdn_host(host: &str) -> bool {
    host.strip_suffix(".githubusercontent.com")
        .is_some_and(|label| {
            !label.is_empty()
                && label.split('.').all(|l| {
                    !l.is_empty() && l.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
                })
        })
}

/// Asset redirect URL -> (host, path+query) if it is HTTPS to the GitHub CDN with no port/userinfo/fragment.
pub fn cdn_target(location: &str) -> Option<(String, String)> {
    let rest = location.strip_prefix("https://")?;
    let (host, tail) = rest.split_once('/')?;
    let path = format!("/{tail}");
    (is_cdn_host(host)
        && path.len() <= 4096
        && path.bytes().all(|c| c.is_ascii_graphic() && c != b'#'))
    .then(|| (host.to_string(), path))
}

/// Silent installer arguments. `--run` relaunches wictop afterwards. User choices are kept: an update does
/// not re-enable autostart or the shortcut if they are off. `autostart` is the Run value only: in High
/// priority mode the installer writes no Run value and the task stays (the exe is replaced at the same path).
pub fn installer_args(autostart: bool, shortcut: bool) -> Vec<&'static str> {
    let mut a = vec!["/S", "--run"];
    if !autostart {
        a.push("--no-autostart");
    }
    if !shortcut {
        a.push("--no-shortcut");
    }
    a
}

/// Same folder, ignoring case, `/` vs `\` and a trailing slash.
pub fn same_dir(a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        s.replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase()
    };
    let (a, b) = (norm(a), norm(b));
    !a.is_empty() && a == b
}

// ---------- registry / system ----------

fn reg_str(key: &str, name: &str) -> Option<String> {
    let (k, n) = (HSTRING::from(key), HSTRING::from(name));
    let mut size = 0u32;
    // SAFETY: size query only.
    let st = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(k.as_ptr()),
            PCWSTR(n.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
    };
    if st != ERROR_SUCCESS || size == 0 || size > 8192 {
        return None;
    }
    let mut buf = vec![0u16; (size as usize).div_ceil(2)];
    // SAFETY: buf holds `size` bytes.
    let st = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(k.as_ptr()),
            PCWSTR(n.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
            Some(&mut size),
        )
    };
    if st != ERROR_SUCCESS {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

/// Is this wictop running from the folder the installer recorded? Only then may it update via the installer.
pub fn installable() -> bool {
    let Some(loc) = reg_str(UNINSTALL_KEY, "InstallLocation") else {
        return false;
    };
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|p| p.display().to_string()))
        .is_some_and(|dir| same_dir(&dir, &loc))
}

fn start_menu_shortcut() -> Option<PathBuf> {
    std::env::var_os("APPDATA")
        .map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Start Menu\Programs\wictop.lnk"))
}

fn update_dir() -> PathBuf {
    std::env::temp_dir().join(TEMP_DIR_NAME)
}

/// Remove leftover installers in %TEMP% (at start; failures ignored, e.g. the installer is still running).
pub fn cleanup_leftovers() {
    let _ = std::fs::remove_dir_all(update_dir());
}

// ---------- worker thread results ----------

/// Progress or result from the install thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The download passed verification and the installer was started.
    Launched,
    /// Ok means the installer exited with code 0 (it has usually closed wictop by then).
    Done(Result<(), CheckError>),
}

static STEP: Mutex<Option<(u64, Step)>> = Mutex::new(None);

/// Drop stale progress (About closed or reopened).
pub fn clear() {
    if let Ok(mut s) = STEP.lock() {
        *s = None;
    }
}

/// Take the latest progress if it belongs to generation `gen`.
pub fn take_step(gen: u64) -> Option<Step> {
    let mut g = STEP.lock().ok()?;
    match g.take() {
        Some((id, s)) if id == gen => Some(s),
        _ => None,
    }
}

fn publish(hwnd: isize, gen: u64, step: Step) {
    if let Ok(mut s) = STEP.lock() {
        *s = Some((gen, step));
    }
    // SAFETY: PostMessageW is thread safe; a dead handle only makes it fail.
    unsafe {
        let _ = PostMessageW(
            Some(HWND(hwnd as *mut core::ffi::c_void)),
            WM_INSTALL_STEP,
            WPARAM(0),
            LPARAM(0),
        );
    }
}

// ---------- network + install ----------

fn agent() -> String {
    format!("wictop/{}", env!("CARGO_PKG_VERSION"))
}

/// Download the asset: API (token if any, redirect read manually), then the CDN (no token).
fn download(asset: &Asset) -> Result<Vec<u8>, CheckError> {
    let max = asset.size as usize;
    let token = cred::load(cred::GITHUB_TARGET);
    let mut headers = update::build_headers(token.as_ref(), "application/octet-stream");
    drop(token);
    let path = format!("/repos/{}/releases/assets/{}", update::REPO, asset.id);
    let first = http::https_download(update::API_HOST, &path, &agent(), &headers, max);
    wipe_u16(&mut headers);
    let first = first.ok_or(CheckError::Network)?;
    match first.status {
        200 => Ok(first.body),
        301 | 302 | 303 | 307 | 308 => {
            let (host, cdn_path) = first
                .location
                .as_deref()
                .and_then(cdn_target)
                .ok_or(CheckError::Download)?;
            let plain: Vec<u16> = "Accept: application/octet-stream\r\n"
                .encode_utf16()
                .collect();
            let second = http::https_download(&host, &cdn_path, &agent(), &plain, max)
                .ok_or(CheckError::Network)?;
            if second.status == 200 {
                Ok(second.body)
            } else {
                Err(CheckError::Download)
            }
        }
        s => Err(update::http_error(s).unwrap_or(CheckError::Download)),
    }
}

/// Write the installer to %TEMP%\wictop-update via a temporary file and a rename.
fn stage(bytes: &[u8]) -> std::io::Result<PathBuf> {
    let dir = update_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let exe = dir.join(update::SETUP_ASSET);
    let tmp = dir.join(format!("{}.tmp", update::SETUP_ASSET));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, &exe)?;
    Ok(exe)
}

fn run_installer(exe: &Path) -> std::io::Result<std::process::ExitStatus> {
    use std::os::windows::process::CommandExt;
    let shortcut = start_menu_shortcut().is_some_and(|p| p.is_file());
    let mut child = std::process::Command::new(exe)
        .args(installer_args(crate::autostart::run_enabled(), shortcut))
        .creation_flags(DETACHED_PROCESS | CREATE_NO_WINDOW)
        .spawn()?;
    child.wait()
}

/// Download, verify and run the installer on a background thread, reporting through `WM_INSTALL_STEP`.
/// The installer closes wictop (`--quit`); if wictop is still alive when the installer exits with an error,
/// the result is `Done(Err(Install))`.
pub fn spawn_install(hwnd: HWND, gen: u64, asset: Asset) {
    let target = hwnd.0 as isize;
    let _ = std::thread::Builder::new()
        .name("wictop-update-install".into())
        .spawn(move || {
            let bytes = match download(&asset) {
                Ok(b) => b,
                Err(e) => return publish(target, gen, Step::Done(Err(e))),
            };
            if !verify(&bytes, &asset) {
                return publish(target, gen, Step::Done(Err(CheckError::Verify)));
            }
            let exe = match stage(&bytes) {
                Ok(p) => p,
                Err(_) => return publish(target, gen, Step::Done(Err(CheckError::Install))),
            };
            drop(bytes);
            publish(target, gen, Step::Launched);
            let result = match run_installer(&exe) {
                Ok(st) if st.success() => Ok(()),
                _ => Err(CheckError::Install),
            };
            publish(target, gen, Step::Done(result));
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_known_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        // 56 bytes: the padding spills into a second block.
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        // Several full blocks.
        assert_eq!(
            sha256_hex(&vec![b'a'; 1_000_000]),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
        // Exactly 64 bytes.
        assert_eq!(sha256_hex(&[0u8; 64]).len(), 64);
        assert_ne!(sha256_hex(&[0u8; 63]), sha256_hex(&[0u8; 64]));
    }

    fn asset(size: u64, sha: Option<&str>) -> Asset {
        Asset {
            id: 1,
            size,
            sha256: sha.map(str::to_string),
        }
    }

    #[test]
    fn verify_checks_size_header_and_digest() {
        let good = b"MZ-fake-installer".to_vec();
        let hash = sha256_hex(&good);
        assert!(verify(&good, &asset(good.len() as u64, Some(&hash))));
        assert!(verify(&good, &asset(good.len() as u64, None)));
        // wrong size (truncated / too long)
        assert!(!verify(&good, &asset(good.len() as u64 + 1, Some(&hash))));
        assert!(!verify(&good[..5], &asset(good.len() as u64, None)));
        // wrong digest
        let wrong = "0".repeat(64);
        assert!(!verify(&good, &asset(good.len() as u64, Some(&wrong))));
        // not an exe
        let html = b"<html>Not Found</html>".to_vec();
        assert!(!verify(&html, &asset(html.len() as u64, None)));
    }

    #[test]
    fn redirect_must_stay_on_github_cdn_over_https() {
        let ok = "https://release-assets.githubusercontent.com/github-production-release-asset/1/2?sp=r&sig=a%2Bb&se=2026";
        let (h, p) = cdn_target(ok).unwrap();
        assert_eq!(h, "release-assets.githubusercontent.com");
        assert!(p.starts_with("/github-production") && p.contains("sig=a%2Bb"));
        assert!(cdn_target("https://objects.githubusercontent.com/x").is_some());
        for bad in [
            "http://objects.githubusercontent.com/x",
            "https://githubusercontent.com/x",
            "https://evilgithubusercontent.com/x",
            "https://objects.githubusercontent.com.evil.example/x",
            "https://evil.example/x",
            "https://api.github.com/x",
            "https://objects.githubusercontent.com:8443/x",
            "https://user@objects.githubusercontent.com/x",
            "https://objects.githubusercontent.com",
            "https://.githubusercontent.com/x",
            "https://a..githubusercontent.com/x",
            "https://objects.githubusercontent.com/x y",
            "https://objects.githubusercontent.com/x#frag",
            "//objects.githubusercontent.com/x",
            "/relative",
            "",
        ] {
            assert_eq!(cdn_target(bad), None, "{bad}");
        }
        assert!(cdn_target(&format!(
            "https://objects.githubusercontent.com/{}",
            "a".repeat(5000)
        ))
        .is_none());
    }

    #[test]
    fn installer_args_keep_user_choices() {
        assert_eq!(installer_args(true, true), ["/S", "--run"]);
        assert_eq!(
            installer_args(false, true),
            ["/S", "--run", "--no-autostart"]
        );
        assert_eq!(
            installer_args(false, false),
            ["/S", "--run", "--no-autostart", "--no-shortcut"]
        );
        assert_eq!(
            installer_args(true, false),
            ["/S", "--run", "--no-shortcut"]
        );
    }

    #[test]
    fn same_dir_ignores_case_and_trailing_slash() {
        assert!(same_dir(
            r"C:\Users\a\AppData\Local\Programs\wictop",
            r"c:\users\A\appdata\local\programs\wictop\"
        ));
        assert!(same_dir("C:/x/wictop", r"C:\x\wictop"));
        assert!(!same_dir(
            r"C:\Windows\Temp\wictop-dev",
            r"C:\Users\a\wictop"
        ));
        assert!(!same_dir("", ""));
        assert!(!same_dir(r"C:\x\wictop2", r"C:\x\wictop"));
    }

    #[test]
    fn step_slot_is_per_generation_and_taken_once() {
        clear();
        *STEP.lock().unwrap() = Some((5, Step::Launched));
        assert_eq!(take_step(6), None, "other generation dropped");
        *STEP.lock().unwrap() = Some((6, Step::Done(Err(CheckError::Verify))));
        assert_eq!(take_step(6), Some(Step::Done(Err(CheckError::Verify))));
        assert_eq!(take_step(6), None);
    }
}
