//! Klien HTTPS GET sangat ringan di atas WinHTTP bawaan Windows (tanpa dependensi eksternal).
//! Hanya dipanggil dari thread pekerja saat fitur daring (Cuaca / lirik daring) diaktifkan.

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetOption, WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_OPTION_REDIRECT_POLICY,
    WINHTTP_OPTION_REDIRECT_POLICY_NEVER, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};

const MAX_BODY: usize = 256 * 1024;

/// Kirim permintaan HTTPS GET ke `host` dan `path` (mis. `"/v1/forecast?..."`).
/// Mengembalikan `Some(body)` hanya untuk status HTTP 200.
pub fn https_get(host: &str, path: &str) -> Option<String> {
    get(host, path, true, (5000, 5000, 8000, 8000))
}

/// GET HTTP polos (port 80) dengan timeout pendek (ms): hanya untuk pemeriksaan portal tawanan.
pub fn http_get_short(host: &str, path: &str, timeout_ms: i32) -> Option<String> {
    get(
        host,
        path,
        false,
        (timeout_ms, timeout_ms, timeout_ms, timeout_ms),
    )
}

fn get(host: &str, path: &str, secure: bool, timeouts: (i32, i32, i32, i32)) -> Option<String> {
    let (status, body) = fetch(host, path, secure, timeouts, "wictop/0.1", None)?;
    if status == 200 && !body.is_empty() {
        String::from_utf8(body).ok()
    } else {
        None
    }
}

/// Hasil GET HTTPS dengan kode status: `body` hanya terisi untuk status 200.
pub struct Reply {
    pub status: u32,
    pub body: Option<String>,
}

/// GET HTTPS dengan `User-Agent` dan header tambahan (UTF-16, "Nama: nilai\r\n..."; boleh membawa
/// rahasia, jadi pemanggil yang menolkannya). Sertifikat server SELALU divalidasi (bendera
/// keamanan WinHTTP tidak pernah dilonggarkan) dan pengalihan (redirect) tidak diikuti, supaya
/// header tidak ikut terkirim ke host lain. Timeout 5/5/10/10 dtk, isi maksimal 256 KB.
pub fn https_get_with_headers(
    host: &str,
    path: &str,
    user_agent: &str,
    headers: &[u16],
) -> Option<Reply> {
    let (status, body) = fetch(
        host,
        path,
        true,
        (5000, 5000, 10_000, 10_000),
        user_agent,
        Some(headers),
    )?;
    Some(Reply {
        status,
        body: (status == 200 && !body.is_empty())
            .then(|| String::from_utf8(body).ok())
            .flatten(),
    })
}

/// Inti permintaan: `None` = tak ada respons (jaringan/TLS gagal); selain itu (status, isi) dengan isi
/// hanya dibaca untuk status 200. `headers` = Some berarti permintaan beridentitas: redirect dimatikan.
fn fetch(
    host: &str,
    path: &str,
    secure: bool,
    timeouts: (i32, i32, i32, i32),
    user_agent: &str,
    headers: Option<&[u16]>,
) -> Option<(u32, Vec<u8>)> {
    let host_w = HSTRING::from(host);
    let path_w = HSTRING::from(path);
    let agent = HSTRING::from(user_agent);
    // SAFETY: semua handle WinHTTP ditutup sebelum fungsi kembali.
    unsafe {
        let session = WinHttpOpen(
            &agent,
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return None;
        }
        let _ = WinHttpSetTimeouts(session, timeouts.0, timeouts.1, timeouts.2, timeouts.3);
        let conn = WinHttpConnect(session, &host_w, if secure { 443 } else { 80 }, 0);
        if conn.is_null() {
            let _ = WinHttpCloseHandle(session);
            return None;
        }
        let req = WinHttpOpenRequest(
            conn,
            w!("GET"),
            &path_w,
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            if secure {
                WINHTTP_FLAG_SECURE
            } else {
                WINHTTP_OPEN_REQUEST_FLAGS(0)
            },
        );
        if req.is_null() {
            let _ = WinHttpCloseHandle(conn);
            let _ = WinHttpCloseHandle(session);
            return None;
        }
        if headers.is_some() {
            let never = WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes();
            let _ = WinHttpSetOption(Some(req), WINHTTP_OPTION_REDIRECT_POLICY, Some(&never));
        }

        let mut body = Vec::new();
        let ok = WinHttpSendRequest(req, headers, None, 0, 0, 0).is_ok()
            && WinHttpReceiveResponse(req, std::ptr::null_mut()).is_ok();
        let mut status = 0u32;
        if ok {
            let mut len = std::mem::size_of::<u32>() as u32;
            let _ = WinHttpQueryHeaders(
                req,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut status as *mut u32 as *mut core::ffi::c_void),
                &mut len,
                std::ptr::null_mut(),
            );
        }
        if ok && status == 200 {
            loop {
                let mut avail = 0u32;
                if WinHttpQueryDataAvailable(req, &mut avail).is_err() || avail == 0 {
                    break;
                }
                let want = (avail as usize).min(MAX_BODY.saturating_sub(body.len()));
                if want == 0 {
                    break;
                }
                let start = body.len();
                body.resize(start + want, 0);
                let mut read = 0u32;
                if WinHttpReadData(
                    req,
                    body[start..].as_mut_ptr() as *mut core::ffi::c_void,
                    want as u32,
                    &mut read,
                )
                .is_err()
                    || read == 0
                {
                    body.truncate(start);
                    break;
                }
                body.truncate(start + read as usize);
            }
        }
        let _ = WinHttpCloseHandle(req);
        let _ = WinHttpCloseHandle(conn);
        let _ = WinHttpCloseHandle(session);
        ok.then_some((status, body))
    }
}

/// Encode komponen query URL sederhana (UTF-8 percent-encoding).
pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else if b == b' ' {
            out.push_str("%20");
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}
