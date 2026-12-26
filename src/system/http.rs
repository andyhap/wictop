//! Very light HTTPS GET client over the WinHTTP built into Windows (no external dependency).
//! Called only from worker threads while an online feature (Weather / online lyrics) is enabled.

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetOption, WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_OPTION_REDIRECT_POLICY,
    WINHTTP_OPTION_REDIRECT_POLICY_NEVER, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_LOCATION,
    WINHTTP_QUERY_STATUS_CODE,
};

const MAX_BODY: usize = 256 * 1024;

/// Sends an HTTPS GET to `host` and `path` (e.g. `"/v1/forecast?..."`).
/// Returns `Some(body)` only for HTTP status 200.
pub fn https_get(host: &str, path: &str) -> Option<String> {
    get(host, path, true, (5000, 5000, 8000, 8000))
}

/// Plain HTTP GET (port 80) with a short timeout (ms): only for the captive portal check.
pub fn http_get_short(host: &str, path: &str, timeout_ms: i32) -> Option<String> {
    get(
        host,
        path,
        false,
        (timeout_ms, timeout_ms, timeout_ms, timeout_ms),
    )
}

fn get(host: &str, path: &str, secure: bool, timeouts: (i32, i32, i32, i32)) -> Option<String> {
    let raw = fetch(host, path, secure, timeouts, "wictop/0.1", None, MAX_BODY)?;
    if raw.status == 200 && !raw.body.is_empty() {
        String::from_utf8(raw.body).ok()
    } else {
        None
    }
}

/// HTTPS GET result with status code: `body` is filled only for status 200.
pub struct Reply {
    pub status: u32,
    pub body: Option<String>,
}

/// HTTPS GET with `User-Agent` and extra headers (UTF-16, "Name: value\r\n..."; may carry secrets, so
/// the caller zeroes them). The server certificate is ALWAYS validated (WinHTTP security flags are never
/// relaxed) and redirects are not followed, so headers never reach another host.
/// Timeouts 5/5/10/10 s, body capped at 256 KB.
pub fn https_get_with_headers(
    host: &str,
    path: &str,
    user_agent: &str,
    headers: &[u16],
) -> Option<Reply> {
    let raw = fetch(
        host,
        path,
        true,
        (5000, 5000, 10_000, 10_000),
        user_agent,
        Some(headers),
        MAX_BODY,
    )?;
    Some(Reply {
        status: raw.status,
        body: (raw.status == 200 && !raw.body.is_empty())
            .then(|| String::from_utf8(raw.body).ok())
            .flatten(),
    })
}

/// Download GET result: status, `Location` (for 301/302/303/307/308) and binary body (200 only).
pub struct Download {
    pub status: u32,
    pub location: Option<String>,
    pub body: Vec<u8>,
}

/// HTTPS GET for large files (up to `max_body` bytes, 30 s receive timeout per read). Like
/// `https_get_with_headers`: the certificate is always validated and redirects are NOT followed; the caller
/// reads `location`, checks its host, then requests again WITHOUT secret headers. `headers` may be empty.
pub fn https_download(
    host: &str,
    path: &str,
    user_agent: &str,
    headers: &[u16],
    max_body: usize,
) -> Option<Download> {
    let raw = fetch(
        host,
        path,
        true,
        (5000, 5000, 15_000, 30_000),
        user_agent,
        Some(headers),
        max_body,
    )?;
    Some(Download {
        status: raw.status,
        location: raw.location,
        body: raw.body,
    })
}

struct Raw {
    status: u32,
    location: Option<String>,
    body: Vec<u8>,
}

/// Core request: `None` = no response (network/TLS failure); otherwise (status, body), the body read only
/// for status 200. `headers` = Some means a request carrying identity: redirects are disabled.
fn fetch(
    host: &str,
    path: &str,
    secure: bool,
    timeouts: (i32, i32, i32, i32),
    user_agent: &str,
    headers: Option<&[u16]>,
    max_body: usize,
) -> Option<Raw> {
    let host_w = HSTRING::from(host);
    let path_w = HSTRING::from(path);
    let agent = HSTRING::from(user_agent);
    // SAFETY: all WinHTTP handles are closed before the function returns.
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
        let mut location = None;
        if ok && matches!(status, 301 | 302 | 303 | 307 | 308) {
            let mut len = 0u32;
            let _ = WinHttpQueryHeaders(
                req,
                WINHTTP_QUERY_LOCATION,
                PCWSTR::null(),
                None,
                &mut len,
                std::ptr::null_mut(),
            );
            if (2..=16_384).contains(&len) {
                let mut buf = vec![0u16; (len as usize).div_ceil(2) + 1];
                let mut got = (buf.len() * 2) as u32;
                if WinHttpQueryHeaders(
                    req,
                    WINHTTP_QUERY_LOCATION,
                    PCWSTR::null(),
                    Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
                    &mut got,
                    std::ptr::null_mut(),
                )
                .is_ok()
                {
                    let n = (got as usize / 2).min(buf.len());
                    location = String::from_utf16(&buf[..n]).ok();
                }
            }
        }
        if ok && status == 200 {
            loop {
                let mut avail = 0u32;
                if WinHttpQueryDataAvailable(req, &mut avail).is_err() || avail == 0 {
                    break;
                }
                let want = (avail as usize).min(max_body.saturating_sub(body.len()));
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
        ok.then_some(Raw {
            status,
            location,
            body,
        })
    }
}

/// Simple URL query component encoding (UTF-8 percent-encoding).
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
