//! Lirik tersinkron (.lrc): membaca file `.lrc` lokal (`%APPDATA%\wictop\lyrics`), lalu opsional
//! LRCLIB lewat HTTPS bila `[lyrics] online = true`. Disimpan di RAM saja (maks 32 lagu).

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Mutex;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use crate::system::http;

const MAX_CACHE: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LyricLine {
    pub time_ms: u64,
    pub text: String,
}

#[derive(Clone, Debug, Default)]
pub struct TrackLyrics {
    pub key: String,
    pub lines: Vec<LyricLine>,
}

static CACHE: Mutex<VecDeque<TrackLyrics>> = Mutex::new(VecDeque::new());

pub fn track_key(artist: &str, title: &str) -> String {
    format!("{} — {}", artist.trim(), title.trim())
}

/// Cari lirik di cache RAM.
pub fn cached(key: &str) -> Option<Vec<LyricLine>> {
    let guard = CACHE.lock().ok()?;
    guard.iter().find(|e| e.key == key).map(|e| e.lines.clone())
}

fn store(key: String, lines: Vec<LyricLine>) {
    if let Ok(mut guard) = CACHE.lock() {
        guard.retain(|e| e.key != key);
        if guard.len() >= MAX_CACHE {
            guard.pop_front();
        }
        guard.push_back(TrackLyrics { key, lines });
    }
}

/// Muat lirik secara asinkron (lokal `.lrc`, lalu LRCLIB hanya jika `online == true`).
pub fn fetch_async(artist: String, title: String, online: bool, notify: HWND, msg: u32) {
    let key = track_key(&artist, &title);
    if cached(&key).is_some() {
        return;
    }
    let target = notify.0 as usize;
    let _ = std::thread::Builder::new()
        .name("wictop-lyrics".into())
        .spawn(move || {
            let mut lines = load_local_lrc(&artist, &title).unwrap_or_default();
            if lines.is_empty() && online {
                if let Some(lrc) = fetch_lrclib(&artist, &title) {
                    lines = parse_lrc(&lrc);
                }
            }
            store(key, lines);
            // SAFETY: HWND valid untuk PostMessageW.
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(target as *mut core::ffi::c_void)),
                    msg,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
}

/// Baris lirik aktif pada posisi `pos_ms`.
pub fn line_at(lines: &[LyricLine], pos_ms: u64) -> Option<&str> {
    if lines.is_empty() {
        return None;
    }
    let idx = lines.partition_point(|l| l.time_ms <= pos_ms);
    if idx == 0 {
        return None;
    }
    let text = lines[idx - 1].text.trim();
    (!text.is_empty()).then_some(text)
}

/// Parse format LRC standar (`[mm:ss.xx]` atau `[mm:ss.xxx]`, mendukung beberapa tag per baris).
pub fn parse_lrc(input: &str) -> Vec<LyricLine> {
    let mut out = Vec::new();
    for raw_line in input.lines() {
        let mut rest = raw_line.trim();
        let mut times = Vec::new();
        while let Some(after_open) = rest.strip_prefix('[') {
            let Some(close) = after_open.find(']') else {
                break;
            };
            let tag = &after_open[..close];
            if let Some(ms) = parse_timestamp(tag) {
                times.push(ms);
            }
            rest = &after_open[close + 1..];
        }
        let text = rest.trim().to_string();
        for time_ms in times {
            out.push(LyricLine {
                time_ms,
                text: text.clone(),
            });
        }
    }
    out.sort_by_key(|l| l.time_ms);
    out
}

fn parse_timestamp(tag: &str) -> Option<u64> {
    let (min_s, sec_part) = tag.split_once(':')?;
    let min: u64 = min_s.trim().parse().ok()?;
    let (sec_s, frac_s) = match sec_part.split_once('.') {
        Some((s, f)) => (s, Some(f)),
        None => (sec_part, None),
    };
    let sec: u64 = sec_s.trim().parse().ok()?;
    let ms: u64 = match frac_s {
        Some(f) => {
            let digits: String = f.chars().take(3).filter(|c| c.is_ascii_digit()).collect();
            match digits.len() {
                0 => 0,
                1 => digits.parse::<u64>().ok()? * 100,
                2 => digits.parse::<u64>().ok()? * 10,
                _ => digits.parse::<u64>().ok()?,
            }
        }
        None => 0,
    };
    Some((min * 60 + sec) * 1000 + ms)
}

fn sanitize_name(s: &str) -> String {
    s.chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect::<String>()
        .trim()
        .to_string()
}

fn load_local_lrc(artist: &str, title: &str) -> Option<Vec<LyricLine>> {
    let dir =
        std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("wictop").join("lyrics"))?;
    if !dir.is_dir() {
        return None;
    }
    let a = sanitize_name(artist);
    let t = sanitize_name(title);
    let candidates = [
        dir.join(format!("{a} - {t}.lrc")),
        dir.join(format!("{t}.lrc")),
    ];
    for path in candidates {
        if let Ok(text) = std::fs::read_to_string(&path) {
            let lines = parse_lrc(&text);
            if !lines.is_empty() {
                return Some(lines);
            }
        }
    }
    None
}

fn fetch_lrclib(artist: &str, title: &str) -> Option<String> {
    if title.trim().is_empty() {
        return None;
    }
    let path = format!(
        "/api/get?artist_name={}&track_name={}",
        http::url_encode(artist.trim()),
        http::url_encode(title.trim())
    );
    let body = http::https_get("lrclib.net", &path)?;
    extract_json_string(&body, "\"syncedLyrics\"")
}

/// Ekstrak nilai string JSON (mendukung `\n`, `\"`, `\\`) untuk satu kunci.
pub fn extract_json_string(json: &str, key: &str) -> Option<String> {
    let pos = json.find(key)?;
    let after = json[pos + key.len()..]
        .trim_start()
        .strip_prefix(':')?
        .trim_start();
    let rest = after.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                other => out.push(other),
            },
            other => out.push(other),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lrc_and_looks_up_by_time() {
        let lrc = "\
[ar:Artist]
[00:10.50]Line one
[00:20.00][00:40.250]Chorus
[00:15.0]Line two
";
        let lines = parse_lrc(lrc);
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0].time_ms, 10_500);
        assert_eq!(lines[1].time_ms, 15_000);
        assert_eq!(lines[2].time_ms, 20_000);
        assert_eq!(lines[3].time_ms, 40_250);
        assert_eq!(line_at(&lines, 5_000), None);
        assert_eq!(line_at(&lines, 10_500), Some("Line one"));
        assert_eq!(line_at(&lines, 19_999), Some("Line two"));
        assert_eq!(line_at(&lines, 45_000), Some("Chorus"));
    }

    #[test]
    fn extracts_lrclib_synced_lyrics() {
        let body = r#"{"id":1,"syncedLyrics":"[00:01.00]Hello\n[00:05.00]\"World\""}"#;
        let s = extract_json_string(body, "\"syncedLyrics\"").unwrap();
        let lines = parse_lrc(&s);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "Hello");
        assert_eq!(lines[1].text, "\"World\"");
    }
}
