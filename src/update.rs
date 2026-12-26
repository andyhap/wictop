//! Version check against GitHub releases (only when the About button is clicked; no background polling).
//! wictop does not replace its own exe: installing uses the release's `wictop-setup.exe` (`update_install`).
//! The pure parts (version, release JSON, errors, status/button) are kept apart from the network part so they
//! can be tested without a network or token.
//!
//! The GitHub token is optional: a public repo is checked without one. If a token is stored (Credential
//! Manager, see `system::cred`), it is sent too (private repo, looser rate limit).
//! It is read on the worker thread, used for one request, then zeroed; it is never
//! formatted into text or logs.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::secret::{wipe_u16, Secret};
use crate::system::{cred, http};

/// Author (GitHub username) shown in About; a constant, not read from the computer.
pub const AUTHOR: &str = "@andyhap";
pub(crate) const REPO: &str = "andyhap/wictop";
pub(crate) const API_HOST: &str = "api.github.com";
/// Posted to the About window when a check result is ready.
pub const WM_UPDATE_DONE: u32 = WM_APP + 21;

// ---------- version ----------

/// major.minor.patch; the tuple's derived order is plain semver order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    pub fn text(self) -> String {
        format!("{}.{}.{}", self.0, self.1, self.2)
    }
}

/// "v0.1.1" / "0.1" / "1" -> Version. None for odd tags (letters, pre-release suffix, empty, ...).
pub fn parse_version(tag: &str) -> Option<Version> {
    let t = tag.trim();
    let t = t.strip_prefix(['v', 'V']).unwrap_or(t);
    let parts: Vec<&str> = t.split('.').collect();
    if parts.is_empty() || parts.len() > 3 {
        return None;
    }
    let mut n = [0u32; 3];
    for (i, p) in parts.iter().enumerate() {
        if p.is_empty() || p.len() > 9 || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        n[i] = p.parse().ok()?;
    }
    Some(Version(n[0], n[1], n[2]))
}

// ---------- release JSON ----------

/// Installer file name among the release assets (built by `installer/build.sh`, uploaded per docs/rilis.md).
pub const SETUP_ASSET: &str = "wictop-setup.exe";
/// Largest installer we will download (the wictop exe is a few MB).
pub const MAX_SETUP_BYTES: u64 = 64 * 1024 * 1024;

/// The installer asset of a release: API id, size, and SHA-256 (lowercase hex) if GitHub provides a `digest`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub id: u64,
    pub size: u64,
    pub sha256: Option<String>,
}

/// The parts of the latest release we use: tag, page URL and installer asset (if any).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub tag: String,
    pub url: String,
    pub asset: Option<Asset>,
}

fn skip_ws(b: &[u8], mut i: usize) -> usize {
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

/// Read a JSON string just after the opening quote; returns (content, index after the closing quote).
fn read_string(b: &[u8], mut i: usize) -> Option<(String, usize)> {
    let mut out: Vec<u8> = Vec::new();
    while i < b.len() {
        match b[i] {
            b'"' => return Some((String::from_utf8(out).ok()?, i + 1)),
            b'\\' => {
                i += 1;
                match *b.get(i)? {
                    b'"' => out.push(b'"'),
                    b'\\' => out.push(b'\\'),
                    b'/' => out.push(b'/'),
                    b'b' => out.push(8),
                    b'f' => out.push(12),
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'u' => {
                        let hex = |at: usize| -> Option<u32> {
                            u32::from_str_radix(std::str::from_utf8(b.get(at..at + 4)?).ok()?, 16)
                                .ok()
                        };
                        let mut cp = hex(i + 1)?;
                        i += 4;
                        if (0xD800..0xDC00).contains(&cp)
                            && b.get(i + 1) == Some(&b'\\')
                            && b.get(i + 2) == Some(&b'u')
                        {
                            if let Some(lo) = hex(i + 3).filter(|l| (0xDC00..0xE000).contains(l)) {
                                cp = 0x10000 + ((cp - 0xD800) << 10) + (lo - 0xDC00);
                                i += 6;
                            }
                        }
                        let c = char::from_u32(cp).unwrap_or('\u{FFFD}');
                        let mut buf = [0u8; 4];
                        out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                    }
                    _ => return None,
                }
                i += 1;
            }
            c if c < 0x20 => return None,
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    None
}

/// Skip one JSON value starting at `i`; returns the index after it.
fn skip_value(b: &[u8], mut i: usize) -> Option<usize> {
    match *b.get(i)? {
        b'"' => read_string(b, i + 1).map(|(_, e)| e),
        b'{' | b'[' => {
            let mut depth = 0usize;
            while i < b.len() {
                match b[i] {
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(i + 1);
                        }
                    }
                    b'"' => {
                        i = read_string(b, i + 1)?.1;
                        continue;
                    }
                    _ => {}
                }
                i += 1;
            }
            None
        }
        _ => {
            while i < b.len() && !matches!(b[i], b',' | b'}' | b']') {
                i += 1;
            }
            Some(i)
        }
    }
}

/// String value of a TOP-LEVEL key of a JSON object (nested keys such as `author.html_url` do not
/// count). None if this is not a complete JSON object.
pub fn top_level_strings(json: &str, keys: &[&str]) -> Option<Vec<Option<String>>> {
    let b = json.as_bytes();
    let mut found: Vec<Option<String>> = vec![None; keys.len()];
    let mut i = skip_ws(b, 0);
    if b.get(i) != Some(&b'{') {
        return None;
    }
    i = skip_ws(b, i + 1);
    if b.get(i) == Some(&b'}') {
        return Some(found);
    }
    loop {
        i = skip_ws(b, i);
        if b.get(i) != Some(&b'"') {
            return None;
        }
        let (key, e) = read_string(b, i + 1)?;
        i = skip_ws(b, e);
        if b.get(i) != Some(&b':') {
            return None;
        }
        i = skip_ws(b, i + 1);
        if b.get(i) == Some(&b'"') {
            let (val, e) = read_string(b, i + 1)?;
            if let Some(k) = keys.iter().position(|k| *k == key) {
                found[k].get_or_insert(val);
            }
            i = e;
        } else {
            i = skip_value(b, i)?;
        }
        i = skip_ws(b, i);
        match b.get(i) {
            Some(b',') => i += 1,
            Some(b'}') => return Some(found),
            _ => return None,
        }
    }
}

/// (key, value start, value end) of each top-level member; None if this is not a complete object.
fn members(json: &str) -> Option<Vec<(String, usize, usize)>> {
    let b = json.as_bytes();
    let mut out = Vec::new();
    let mut i = skip_ws(b, 0);
    if b.get(i) != Some(&b'{') {
        return None;
    }
    i = skip_ws(b, i + 1);
    if b.get(i) == Some(&b'}') {
        return Some(out);
    }
    loop {
        i = skip_ws(b, i);
        if b.get(i) != Some(&b'"') {
            return None;
        }
        let (key, e) = read_string(b, i + 1)?;
        i = skip_ws(b, e);
        if b.get(i) != Some(&b':') {
            return None;
        }
        i = skip_ws(b, i + 1);
        let end = skip_value(b, i)?;
        out.push((key, i, end));
        i = skip_ws(b, end);
        match b.get(i) {
            Some(b',') => i += 1,
            Some(b'}') => return Some(out),
            _ => return None,
        }
    }
}

/// Text of each element of a JSON array (None if this is not a complete array).
fn array_items(json: &str) -> Option<Vec<&str>> {
    let b = json.as_bytes();
    let mut out = Vec::new();
    let mut i = skip_ws(b, 0);
    if b.get(i) != Some(&b'[') {
        return None;
    }
    i = skip_ws(b, i + 1);
    if b.get(i) == Some(&b']') {
        return Some(out);
    }
    loop {
        i = skip_ws(b, i);
        let end = skip_value(b, i)?;
        out.push(json.get(i..end)?.trim());
        i = skip_ws(b, end);
        match b.get(i) {
            Some(b',') => i += 1,
            Some(b']') => return Some(out),
            _ => return None,
        }
    }
}

/// An object field as text: strings are decoded, numbers and literals are returned as is.
fn field_text(json: &str, key: &str) -> Option<String> {
    let (_, s, e) = members(json)?.into_iter().find(|(k, _, _)| k == key)?;
    let raw = json.get(s..e)?.trim();
    if raw.starts_with('"') {
        read_string(raw.as_bytes(), 1).map(|(v, _)| v)
    } else {
        Some(raw.to_string())
    }
}

/// "sha256:<64 hex>" -> lowercase hex; None for any other shape.
pub fn parse_digest(d: &str) -> Option<String> {
    let h = d.strip_prefix("sha256:")?;
    (h.len() == 64 && h.bytes().all(|c| c.is_ascii_hexdigit())).then(|| h.to_ascii_lowercase())
}

/// The uploaded `wictop-setup.exe` asset from the `assets` array. A digest that is present but malformed
/// rejects the asset (safer than silently skipping the check).
pub fn parse_setup_asset(assets_json: &str) -> Option<Asset> {
    for item in array_items(assets_json)? {
        if field_text(item, "name").as_deref() != Some(SETUP_ASSET) {
            continue;
        }
        if field_text(item, "state").is_some_and(|s| s != "uploaded") {
            return None;
        }
        let id: u64 = field_text(item, "id")?.parse().ok().filter(|&i| i > 0)?;
        let size: u64 = field_text(item, "size")?
            .parse()
            .ok()
            .filter(|&n| (1..=MAX_SETUP_BYTES).contains(&n))?;
        let sha256 = match field_text(item, "digest") {
            Some(d) if d != "null" => Some(parse_digest(&d)?),
            _ => None,
        };
        return Some(Asset { id, size, sha256 });
    }
    None
}

/// A release page URL that may be opened: HTTPS to github.com, with no spaces, quotes or control characters.
pub fn safe_release_url(url: &str) -> bool {
    url.starts_with("https://github.com/")
        && url.len() <= 300
        && url
            .chars()
            .all(|c| c.is_ascii_graphic() && !matches!(c, '"' | '<' | '>' | '\\' | '^' | '`'))
}

/// Take `tag_name` and `html_url` from a `releases/latest` response; None if the shape is unexpected.
pub fn parse_release(json: &str) -> Option<Release> {
    let v = top_level_strings(json, &["tag_name", "html_url"])?;
    let tag = v[0].clone().filter(|t| !t.is_empty() && t.len() <= 64)?;
    let url = v[1].clone().filter(|u| safe_release_url(u))?;
    let asset = members(json).and_then(|m| {
        let (_, s, e) = m.into_iter().find(|(k, _, _)| k == "assets")?;
        parse_setup_asset(json.get(s..e)?)
    });
    Some(Release { tag, url, asset })
}

// ---------- errors and status ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckError {
    Unauthorized,
    Forbidden,
    NotFound,
    Network,
    Unexpected,
    /// The token could not be stored in Credential Manager.
    Storage,
    /// Installer download failed (network, status, invalid redirect).
    Download,
    /// The downloaded file does not match the release's size or SHA-256.
    Verify,
    /// The installer could not be written or run, or it exited with an error.
    Install,
}

impl CheckError {
    /// Short, honest text for the "Updates" row.
    pub fn text(self) -> &'static str {
        match self {
            Self::Unauthorized => "Token rejected or expired",
            Self::Forbidden => "Access denied or rate limited",
            Self::NotFound => "No release found (or no access)",
            Self::Network => "Couldn't reach GitHub",
            Self::Unexpected => "Unexpected response",
            Self::Storage => "Couldn't save the token",
            Self::Download => "Download failed",
            Self::Verify => "Download didn't verify",
            Self::Install => "Couldn't run the installer",
        }
    }
}

/// HTTP status -> error (None = 200, carry on). 429 = rate limit, treated like 403.
pub fn http_error(status: u32) -> Option<CheckError> {
    match status {
        200 => None,
        401 => Some(CheckError::Unauthorized),
        403 | 429 => Some(CheckError::Forbidden),
        404 => Some(CheckError::NotFound),
        _ => Some(CheckError::Unexpected),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateState {
    NotChecked,
    Checking,
    UpToDate,
    /// `asset` is set only if this wictop was installed by the installer AND the release ships one.
    Available {
        version: String,
        url: String,
        asset: Option<Asset>,
    },
    Downloading,
    /// The installer is running; it will close wictop and reopen it.
    Installing,
    Failed(CheckError),
}

impl UpdateState {
    pub fn text(&self) -> String {
        match self {
            Self::NotChecked => "Not checked".into(),
            Self::Checking => "Checking…".into(),
            Self::UpToDate => "Up to date".into(),
            Self::Available { version, .. } => format!("Version {version} available"),
            Self::Downloading => "Downloading…".into(),
            Self::Installing => "Installing…".into(),
            Self::Failed(e) => e.text().into(),
        }
    }

    pub fn is_error(&self) -> bool {
        matches!(self, Self::Failed(_))
    }
}

/// What a click on the main button does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Click {
    Check,
    OpenRelease(String),
    Install(Asset),
    Ignore,
}

pub fn button_label(s: &UpdateState) -> &'static str {
    match s.click() {
        Click::Install(_) => "Install Update",
        Click::OpenRelease(_) => "Open Release Page",
        _ => "Check for Updates",
    }
}

impl UpdateState {
    pub fn click(&self) -> Click {
        match self {
            Self::Checking | Self::Downloading | Self::Installing => Click::Ignore,
            Self::Available { asset: Some(a), .. } => Click::Install(a.clone()),
            Self::Available { url, .. } => Click::OpenRelease(url.clone()),
            _ => Click::Check,
        }
    }

    /// Offer the secondary "Set Token" button only when a token can help (401, 404, or a 403/429
    /// rate limit).
    pub fn offers_token(&self) -> bool {
        matches!(
            self,
            Self::Failed(CheckError::Unauthorized | CheckError::Forbidden | CheckError::NotFound)
        )
    }
}

/// The button is disabled during "Checking…", "Downloading…" and "Installing…".
pub fn button_enabled(s: &UpdateState) -> bool {
    !matches!(
        s,
        UpdateState::Checking | UpdateState::Downloading | UpdateState::Installing
    )
}

/// Compare the local version with the release: "available" only if the remote is NEWER. `installable` =
/// wictop was installed by the installer (see `update_install::installable`); otherwise the button
/// still opens the release page.
pub fn decide(local: &str, rel: &Release, installable: bool) -> UpdateState {
    let (Some(l), Some(r)) = (parse_version(local), parse_version(&rel.tag)) else {
        return UpdateState::Failed(CheckError::Unexpected);
    };
    if r > l {
        UpdateState::Available {
            version: r.text(),
            url: rel.url.clone(),
            asset: rel.asset.clone().filter(|_| installable),
        }
    } else {
        UpdateState::UpToDate
    }
}

/// HTTP response -> release or error (pure; used by the network path and tests).
pub fn interpret(reply: Option<(u32, Option<String>)>) -> Result<Release, CheckError> {
    let (status, body) = reply.ok_or(CheckError::Network)?;
    if let Some(e) = http_error(status) {
        return Err(e);
    }
    body.as_deref()
        .and_then(parse_release)
        .ok_or(CheckError::Unexpected)
}

// ---------- network (worker thread) ----------

static GEN: AtomicU64 = AtomicU64::new(0);
type Outcome = Result<Release, CheckError>;
static RESULT: Mutex<Option<(u64, Outcome)>> = Mutex::new(None);

/// New generation number; results from older ones are discarded (window reopened, check repeated).
pub fn next_generation() -> u64 {
    GEN.fetch_add(1, Ordering::SeqCst) + 1
}

/// Drop a stale result (About closed while a check was running).
pub fn reset() -> u64 {
    if let Ok(mut r) = RESULT.lock() {
        *r = None;
    }
    crate::update_install::clear();
    next_generation()
}

/// Take the result if it belongs to generation `gen`; other generations are discarded.
pub fn take_result(gen: u64) -> Option<Outcome> {
    let mut g = RESULT.lock().ok()?;
    match g.take() {
        Some((g_id, r)) if g_id == gen => Some(r),
        _ => None,
    }
}

/// API request headers; `accept` is the Accept value (API JSON, or `application/octet-stream`
/// for asset downloads). `Authorization` is present only with a token.
pub(crate) fn build_headers(token: Option<&Secret>, accept: &str) -> Vec<u16> {
    // Enough capacity up front: no reallocation that would leave a copy of the token behind.
    let mut h: Vec<u16> = Vec::with_capacity(256 + token.map_or(0, Secret::len));
    if let Some(token) = token {
        h.extend("Authorization: Bearer ".encode_utf16());
        h.extend(token.as_bytes().iter().map(|&b| u16::from(b)));
        h.extend("\r\n".encode_utf16());
    }
    h.extend(format!("Accept: {accept}\r\nX-GitHub-Api-Version: 2022-11-28\r\n").encode_utf16());
    h
}

fn run_check() -> Outcome {
    let token = cred::load(cred::GITHUB_TARGET);
    let mut headers = build_headers(token.as_ref(), "application/vnd.github+json");
    drop(token);
    let agent = format!("wictop/{}", env!("CARGO_PKG_VERSION"));
    let path = format!("/repos/{REPO}/releases/latest");
    let reply = http::https_get_with_headers(API_HOST, &path, &agent, &headers);
    wipe_u16(&mut headers);
    interpret(reply.map(|r| (r.status, r.body)))
}

/// Start a check on a background thread; the result arrives by PostMessage to `hwnd` (dropped if the
/// window has closed or the generation changed).
pub fn spawn_check(hwnd: HWND, gen: u64) {
    let target = hwnd.0 as isize;
    let _ = std::thread::Builder::new()
        .name("wictop-update-check".into())
        .spawn(move || {
            let outcome = run_check();
            if let Ok(mut r) = RESULT.lock() {
                *r = Some((gen, outcome));
            }
            // SAFETY: PostMessageW is safe to call across threads; a dead handle only makes it fail.
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(target as *mut core::ffi::c_void)),
                    WM_UPDATE_DONE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(tag: &str) -> Release {
        Release {
            tag: tag.into(),
            url: "https://github.com/andyhap/wictop/releases/tag/x".into(),
            asset: None,
        }
    }

    #[test]
    fn version_parse_and_order() {
        assert_eq!(parse_version("v0.1.1"), Some(Version(0, 1, 1)));
        assert_eq!(parse_version("0.1"), Some(Version(0, 1, 0)));
        assert_eq!(parse_version("V2"), Some(Version(2, 0, 0)));
        assert!(Version(0, 1, 1) > Version(0, 1, 0));
        assert_eq!(parse_version("0.1.0"), parse_version("v0.1.0"));
        assert!(parse_version("0.10").unwrap() > parse_version("0.2").unwrap());
        for bad in [
            "",
            "v",
            "latest",
            "1.2.3.4",
            "1..2",
            "1.x",
            "v1.2.3-rc1",
            "1.2.3+b",
            "-1",
            "9999999999",
        ] {
            assert_eq!(parse_version(bad), None, "{bad}");
        }
    }

    #[test]
    fn decide_only_reports_strictly_newer() {
        assert_eq!(
            decide("0.1.0", &rel("v0.1.0"), false),
            UpdateState::UpToDate
        );
        assert_eq!(
            decide("0.1.1", &rel("v0.1.0"), false),
            UpdateState::UpToDate
        );
        assert!(matches!(
            decide("0.1.0", &rel("v0.1.1"), false),
            UpdateState::Available { ref version, .. } if version == "0.1.1"
        ));
        assert!(matches!(
            decide("0.2.0", &rel("v0.10.0"), false),
            UpdateState::Available { .. }
        ));
        assert_eq!(
            decide("0.1.0", &rel("nightly"), false),
            UpdateState::Failed(CheckError::Unexpected)
        );
    }

    #[test]
    fn release_json_top_level_only() {
        let ok = r#"{"url":"x","author":{"login":"a","html_url":"https://evil.example/x"},
            "html_url":"https://github.com/andyhap/wictop/releases/tag/v0.2.0",
            "tag_name":"v0.2.0","name":"Release \"two\"","assets":[{"name":"wictop.exe","html_url":"q"}],
            "draft":false,"body":null}"#;
        let r = parse_release(ok).unwrap();
        assert_eq!(r.tag, "v0.2.0");
        assert_eq!(
            r.url,
            "https://github.com/andyhap/wictop/releases/tag/v0.2.0"
        );
        // Without a top-level html_url, a nested html_url is NOT used.
        assert!(
            parse_release(r#"{"tag_name":"v1","author":{"html_url":"https://github.com/a"}}"#)
                .is_none()
        );
        assert_eq!(
            parse_release(r#"{"tag_name":"v\u0031.0","html_url":"https://github.com/a/b"}"#)
                .unwrap()
                .tag,
            "v1.0"
        );
    }

    #[test]
    fn unexpected_payloads_are_rejected() {
        for bad in [
            "",
            "[]",
            "null",
            "{",
            r#"{"tag_name":"v1""#,
            r#"{"tag_name":1,"html_url":2}"#,
            r#"{"tag_name":"v1","html_url":"http://github.com/a"}"#,
            r#"{"tag_name":"v1","html_url":"https://example.com/a"}"#,
            r#"{"tag_name":"v1","html_url":"https://github.com/a b"}"#,
            r#"{"tag_name":"","html_url":"https://github.com/a"}"#,
            "<html>rate limited</html>",
        ] {
            assert!(parse_release(bad).is_none(), "{bad}");
        }
        assert_eq!(top_level_strings("{}", &["a"]), Some(vec![None]));
    }

    #[test]
    fn http_status_maps_to_short_honest_text() {
        assert_eq!(http_error(200), None);
        assert_eq!(http_error(401), Some(CheckError::Unauthorized));
        assert_eq!(http_error(403), Some(CheckError::Forbidden));
        assert_eq!(http_error(429), Some(CheckError::Forbidden));
        assert_eq!(http_error(404), Some(CheckError::NotFound));
        assert_eq!(http_error(302), Some(CheckError::Unexpected));
        assert_eq!(http_error(500), Some(CheckError::Unexpected));
        assert_eq!(interpret(None), Err(CheckError::Network));
        assert_eq!(interpret(Some((401, None))), Err(CheckError::Unauthorized));
        assert_eq!(interpret(Some((200, None))), Err(CheckError::Unexpected));
        assert_eq!(
            interpret(Some((200, Some("nope".into())))),
            Err(CheckError::Unexpected)
        );
        let good = r#"{"tag_name":"v0.3.0","html_url":"https://github.com/andyhap/wictop/releases/tag/v0.3.0"}"#;
        assert_eq!(
            interpret(Some((200, Some(good.into())))).unwrap().tag,
            "v0.3.0"
        );
        assert_eq!(CheckError::Network.text(), "Couldn't reach GitHub");
        assert_eq!(CheckError::Unauthorized.text(), "Token rejected or expired");
        for e in [
            CheckError::Forbidden,
            CheckError::NotFound,
            CheckError::Unexpected,
            CheckError::Storage,
        ] {
            assert!(e.text().len() <= 34 && !e.text().contains('\\'));
        }
    }

    #[test]
    fn button_and_status_state_logic() {
        let avail = UpdateState::Available {
            version: "0.2.0".into(),
            url: "https://github.com/a/b".into(),
            asset: None,
        };
        assert_eq!(UpdateState::NotChecked.text(), "Not checked");
        assert_eq!(UpdateState::Checking.text(), "Checking…");
        assert_eq!(UpdateState::UpToDate.text(), "Up to date");
        assert_eq!(avail.text(), "Version 0.2.0 available");
        assert_eq!(button_label(&UpdateState::NotChecked), "Check for Updates");
        assert_eq!(button_label(&avail), "Open Release Page");
        assert_eq!(
            avail.click(),
            Click::OpenRelease("https://github.com/a/b".into())
        );
        assert!(!button_enabled(&UpdateState::Checking));
        assert_eq!(UpdateState::Checking.click(), Click::Ignore);
        assert!(button_enabled(&UpdateState::UpToDate) && button_enabled(&avail));
        // Set Token is only a secondary button; the main button still checks again.
        for e in [
            CheckError::Unauthorized,
            CheckError::Forbidden,
            CheckError::NotFound,
        ] {
            let st = UpdateState::Failed(e);
            assert!(st.offers_token());
            assert_eq!(st.click(), Click::Check);
        }
        assert!(!UpdateState::Failed(CheckError::Network).offers_token());
        assert!(!UpdateState::NotChecked.offers_token() && !avail.offers_token());
        assert_eq!(
            UpdateState::Failed(CheckError::Network).click(),
            Click::Check
        );
        assert!(UpdateState::Failed(CheckError::Network).is_error() && !avail.is_error());
    }

    #[test]
    fn stale_results_are_dropped_by_generation() {
        let g1 = reset();
        *RESULT.lock().unwrap() = Some((g1, Err(CheckError::Network)));
        let g2 = next_generation();
        assert_eq!(take_result(g2), None, "old generation dropped");
        *RESULT.lock().unwrap() = Some((g2, Err(CheckError::Network)));
        assert_eq!(take_result(g2), Some(Err(CheckError::Network)));
        assert_eq!(take_result(g2), None, "result is taken only once");
    }

    #[test]
    fn headers_carry_token_only_in_the_authorization_line() {
        let t = Secret::from_bytes(b"tok123").unwrap();
        let mut h = build_headers(Some(&t), "application/vnd.github+json");
        let s = String::from_utf16(&h).unwrap();
        assert!(s.starts_with("Authorization: Bearer tok123\r\n"));
        assert!(s.contains("Accept: application/vnd.github+json\r\n"));
        assert!(s.contains("X-GitHub-Api-Version: 2022-11-28\r\n"));
        assert_eq!(s.matches("tok123").count(), 1);
        wipe_u16(&mut h);
        assert!(h.iter().all(|&c| c == 0));
    }

    #[test]
    fn headers_without_token_have_no_authorization() {
        let h = build_headers(None, "application/octet-stream");
        assert_eq!(
            String::from_utf16(&h).unwrap(),
            "Accept: application/octet-stream\r\nX-GitHub-Api-Version: 2022-11-28\r\n"
        );
    }

    const ASSETS: &str = r#"[
        {"name":"wictop.exe","id":11,"size":5,"state":"uploaded","digest":null},
        {"url":"u","id":22,"name":"wictop-setup.exe","state":"uploaded","size":4096,
         "digest":"sha256:ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef0123456789"}]"#;

    #[test]
    fn setup_asset_is_found_by_name() {
        let a = parse_setup_asset(ASSETS).unwrap();
        assert_eq!(a.id, 22);
        assert_eq!(a.size, 4096);
        assert_eq!(
            a.sha256.as_deref(),
            Some("abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789")
        );
        // No digest (old asset): still accepted, only the size is checked.
        let no_digest = r#"[{"name":"wictop-setup.exe","id":7,"size":10,"state":"uploaded"}]"#;
        assert_eq!(
            parse_setup_asset(no_digest),
            Some(Asset {
                id: 7,
                size: 10,
                sha256: None
            })
        );
    }

    #[test]
    fn bad_assets_are_rejected() {
        for bad in [
            "[]",
            "null",
            "{}",
            r#"[{"name":"wictop.exe","id":1,"size":1}]"#,
            r#"[{"name":"wictop-setup.exe","id":0,"size":1}]"#,
            r#"[{"name":"wictop-setup.exe","id":1,"size":0}]"#,
            r#"[{"name":"wictop-setup.exe","id":1,"size":99999999999}]"#,
            r#"[{"name":"wictop-setup.exe","id":-1,"size":1}]"#,
            r#"[{"name":"wictop-setup.exe","id":1,"size":1,"state":"starter"}]"#,
            r#"[{"name":"wictop-setup.exe","id":1,"size":1,"digest":"sha1:abc"}]"#,
            r#"[{"name":"wictop-setup.exe","id":1,"size":1,"digest":"sha256:zz"}]"#,
            r#"[{"name":"wictop-setup.exe","id":1,"size":1"#,
        ] {
            assert_eq!(parse_setup_asset(bad), None, "{bad}");
        }
    }

    #[test]
    fn release_json_carries_the_asset_and_install_needs_installable() {
        let json = format!(
            r#"{{"tag_name":"v0.3.0","html_url":"https://github.com/andyhap/wictop/releases/tag/v0.3.0","assets":{ASSETS}}}"#
        );
        let r = parse_release(&json).unwrap();
        assert_eq!(r.asset.as_ref().map(|a| a.id), Some(22));
        // Installed by the installer: Install button; otherwise (portable/dev): open the release page.
        let st = decide("0.2.2", &r, true);
        assert!(matches!(st.click(), Click::Install(ref a) if a.id == 22));
        assert_eq!(button_label(&st), "Install Update");
        let st = decide("0.2.2", &r, false);
        assert!(matches!(st.click(), Click::OpenRelease(_)));
        // A release without an installer still opens the release page.
        let no_asset = r#"{"tag_name":"v0.3.0","html_url":"https://github.com/a/b","assets":[]}"#;
        let st = decide("0.2.2", &parse_release(no_asset).unwrap(), true);
        assert!(matches!(st.click(), Click::OpenRelease(_)));
        // Malformed `assets` does not fail the version check.
        let bad = r#"{"tag_name":"v0.3.0","html_url":"https://github.com/a/b","assets":"x"}"#;
        assert_eq!(parse_release(bad).unwrap().asset, None);
    }

    #[test]
    fn busy_states_block_the_button() {
        for s in [
            UpdateState::Downloading,
            UpdateState::Installing,
            UpdateState::Checking,
        ] {
            assert!(!button_enabled(&s));
            assert_eq!(s.click(), Click::Ignore);
        }
        assert_eq!(UpdateState::Downloading.text(), "Downloading…");
        assert_eq!(UpdateState::Installing.text(), "Installing…");
        for e in [
            CheckError::Download,
            CheckError::Verify,
            CheckError::Install,
        ] {
            let st = UpdateState::Failed(e);
            assert!(st.is_error() && st.click() == Click::Check);
            assert!(e.text().len() <= 34);
        }
    }
}
