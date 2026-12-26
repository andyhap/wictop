//! Synced lyrics (.lrc): reads local `.lrc` files (`%APPDATA%\wictop\lyrics`), then optionally LRCLIB over
//! HTTPS when `[lyrics] online = true`. Cached in RAM only (max 32 songs).
//! Empty results are cached too (so they are not searched over and over), flagged with whether an online
//! search ran: an empty result without one is searched again once `online` is turned on.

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
    /// An online search ran when this entry was created.
    pub online: bool,
}

/// Lyrics loading stage for the song on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Load {
    /// Not searched yet.
    Pending,
    /// A search is running on a background thread.
    Searching,
    /// Finished; `online` = an online search ran.
    Done { online: bool },
}

/// Content of the lyric row in the notch player.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row<'a> {
    /// Active lyric line.
    Line(&'a str),
    /// Lyrics exist but no line is active yet (intro, pause): show the artist name.
    Artist,
    /// Short status message (English UI text).
    Notice(&'static str),
}

pub const NOTICE_SEARCHING: &str = "Searching lyrics\u{2026}";
pub const NOTICE_NOT_FOUND: &str = "No lyrics found";
pub const NOTICE_TURN_ON: &str = "Turn on Find Lyrics Online in Settings";

/// Picks the lyric row content. `active` = line at the playback position (if any), `has_lines` = lyrics
/// loaded, `load` = loading stage, `online` = current `[lyrics] online`.
pub fn row(active: Option<&str>, has_lines: bool, load: Load, online: bool) -> Row<'_> {
    if let Some(line) = active {
        return Row::Line(line);
    }
    if has_lines {
        return Row::Artist;
    }
    match load {
        // A brief local-only lookup is not shown as "searching".
        Load::Pending | Load::Searching if online => Row::Notice(NOTICE_SEARCHING),
        Load::Done { .. } if online => Row::Notice(NOTICE_NOT_FOUND),
        _ => Row::Notice(NOTICE_TURN_ON),
    }
}

/// Whether lyrics need (re)searching: never searched, or an empty result found without online search
/// while `online` is now on. An empty result with online search is final for the session.
pub fn needs_load(load: Load, has_lines: bool, online: bool) -> bool {
    match load {
        Load::Pending => true,
        Load::Searching => false,
        Load::Done { online: used } => !has_lines && online && !used,
    }
}

static CACHE: Mutex<VecDeque<TrackLyrics>> = Mutex::new(VecDeque::new());

pub fn track_key(artist: &str, title: &str) -> String {
    format!("{} — {}", artist.trim(), title.trim())
}

/// RAM cache entry: (lyric lines, whether an online search ran).
pub fn entry(key: &str) -> Option<(Vec<LyricLine>, bool)> {
    let guard = CACHE.lock().ok()?;
    guard
        .iter()
        .find(|e| e.key == key)
        .map(|e| (e.lines.clone(), e.online))
}

fn store(key: String, lines: Vec<LyricLine>, online: bool) {
    if let Ok(mut guard) = CACHE.lock() {
        guard.retain(|e| e.key != key);
        if guard.len() >= MAX_CACHE {
            guard.pop_front();
        }
        guard.push_back(TrackLyrics { key, lines, online });
    }
}

/// Loads lyrics asynchronously (local `.lrc`, then LRCLIB only if `online == true`). The caller decides
/// with `needs_load` whether a search is needed.
pub fn fetch_async(artist: String, title: String, online: bool, notify: HWND, msg: u32) {
    let key = track_key(&artist, &title);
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
            store(key, lines, online);
            // SAFETY: the HWND is valid for PostMessageW.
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

/// Active lyric line at position `pos_ms`.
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

/// Index of the active lyric line at `pos_ms` (the last line whose time has passed). Unlike `line_at`,
/// blank lines (instrumental breaks) still count as the active line.
pub fn active_index(lines: &[LyricLine], pos_ms: u64) -> Option<usize> {
    lines
        .partition_point(|l| l.time_ms <= pos_ms)
        .checked_sub(1)
}

/// "Split" lyrics view in the open Home tab panel: only on the Home tab, with lyrics on, a song and lyrics
/// actually loaded. Searching / not found / hint / lyrics off use the normal player.
pub fn split_active(home_tab: bool, lyrics_on: bool, has_track: bool, has_lines: bool) -> bool {
    home_tab && lyrics_on && has_track && has_lines
}

/// Target scroll position (unit: index of the line at the column center). Before the first line (intro) the
/// list stops one row below center so the first line shows as "next", dimmed.
pub fn scroll_target(active: Option<usize>) -> f32 {
    active.map_or(-1.0, |i| i as f32)
}

/// Largest scroll distance that is still animated: far jumps (seeks) are cut so a long list does not
/// fly past.
pub const MAX_SCROLL_JUMP: f32 = 5.0;

/// Starting scroll position for animating to `target`: `from` clamped within `MAX_SCROLL_JUMP`.
pub fn clamp_scroll_start(from: f32, target: f32) -> f32 {
    target - (target - from).clamp(-MAX_SCROLL_JUMP, MAX_SCROLL_JUMP)
}

/// How many rows above and below the scroll position are drawn (the rest is outside the column).
pub const WINDOW_RADIUS: f32 = 3.0;

/// Visible line index range for scroll position `focus` (half-open: `start..end`).
pub fn visible_range(len: usize, focus: f32) -> std::ops::Range<usize> {
    if len == 0 || !focus.is_finite() {
        return 0..0;
    }
    let top = (focus + WINDOW_RADIUS).ceil();
    if top < 0.0 {
        return 0..0;
    }
    let lo = (focus - WINDOW_RADIUS).floor().max(0.0) as usize;
    let hi = (top as usize + 1).min(len);
    lo.min(len)..hi
}

/// Emphasis 0..1 of a line by its distance (in rows) from the scroll position: 1 = active line.
pub fn emphasis(distance: f32) -> f32 {
    (1.0 - distance.abs()).clamp(0.0, 1.0)
}

/// Line opacity by distance: active 1.0; one row away 0.5; then down to 0.35.
pub fn line_alpha(distance: f32) -> f32 {
    let d = distance.abs();
    if d <= 1.0 {
        1.0 - 0.5 * d
    } else {
        (0.5 - 0.15 * (d - 1.0)).max(0.35)
    }
}

/// Opacity multiplier at the column's top and bottom edges: full inside, fading linearly to 0 over the
/// last `fade` before the `top`/`bottom` edge. `y` = row center.
pub fn edge_fade(y: f32, top: f32, bottom: f32, fade: f32) -> f32 {
    if fade <= 0.0 {
        return if y >= top && y <= bottom { 1.0 } else { 0.0 };
    }
    (((y - top) / fade).min((bottom - y) / fade)).clamp(0.0, 1.0)
}

/// Line text to draw: a blank line (instrumental break) becomes three dots.
pub fn display(text: &str) -> &str {
    let t = text.trim();
    if t.is_empty() {
        "\u{2022} \u{2022} \u{2022}"
    } else {
        t
    }
}

/// Parses standard LRC (`[mm:ss.xx]` or `[mm:ss.xxx]`, several tags per line allowed).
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

/// Extracts the JSON string value of one key (handles `\n`, `\"`, `\\`).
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

/// Config text after the lyrics button is pressed: `[pill] lyrics` is always set; turning on also turns
/// on `[lyrics] online`, turning off leaves `online` alone.
pub fn switch_toml(text: &str, on: bool) -> String {
    let updated = crate::settings::update_toml_key(text, "pill", "lyrics", &on.to_string());
    if on {
        crate::settings::update_toml_key(&updated, "lyrics", "online", "true")
    } else {
        updated
    }
}

/// Saves the lyrics button result to the config (atomically, same path as Settings). Returns `true` when
/// saved. Tests do not touch the user's disk.
#[cfg(not(test))]
pub fn persist_switch(on: bool) -> bool {
    let path = crate::config::Config::path();
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    crate::persist::save_config(&switch_toml(&text, on)).is_ok()
}

#[cfg(test)]
pub fn persist_switch(_on: bool) -> bool {
    false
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

    #[test]
    fn row_shows_line_artist_or_status() {
        use Load::*;
        // The active line always wins.
        assert_eq!(
            row(Some("hi"), true, Done { online: true }, true),
            Row::Line("hi")
        );
        // Lyrics loaded but no line active yet: artist.
        assert_eq!(row(None, true, Done { online: false }, false), Row::Artist);
        // Online on: searching, then not found.
        assert_eq!(
            row(None, false, Pending, true),
            Row::Notice(NOTICE_SEARCHING)
        );
        assert_eq!(
            row(None, false, Searching, true),
            Row::Notice(NOTICE_SEARCHING)
        );
        assert_eq!(
            row(None, false, Done { online: true }, true),
            Row::Notice(NOTICE_NOT_FOUND)
        );
        // Online off and no local .lrc: the hint, also while the local lookup runs.
        assert_eq!(
            row(None, false, Searching, false),
            Row::Notice(NOTICE_TURN_ON)
        );
        assert_eq!(
            row(None, false, Done { online: false }, false),
            Row::Notice(NOTICE_TURN_ON)
        );
        // Online just turned on, old result empty without online: "searching" again during the retry.
        assert_eq!(
            row(None, false, Done { online: false }, true),
            Row::Notice(NOTICE_NOT_FOUND)
        );
    }

    #[test]
    fn empty_offline_result_is_retried_when_online_turns_on() {
        use Load::*;
        assert!(needs_load(Pending, false, false));
        assert!(!needs_load(Searching, false, true));
        // Empty without online: not retried while online is off, retried once it is on.
        assert!(!needs_load(Done { online: false }, false, false));
        assert!(needs_load(Done { online: false }, false, true));
        // Empty with online: final for the session, and no new network request.
        assert!(!needs_load(Done { online: true }, false, true));
        assert!(!needs_load(Done { online: true }, false, false));
        // Existing lyrics are never searched again.
        assert!(!needs_load(Done { online: false }, true, true));
    }

    #[test]
    fn cache_keeps_online_flag_and_replaces_entry() {
        let key = "tes — lirik cache".to_string();
        store(key.clone(), Vec::new(), false);
        assert_eq!(entry(&key), Some((Vec::new(), false)));
        let line = LyricLine {
            time_ms: 1,
            text: "x".into(),
        };
        store(key.clone(), vec![line.clone()], true);
        assert_eq!(entry(&key), Some((vec![line], true)));
        assert_eq!(entry("tidak ada"), None);
    }

    #[test]
    fn switch_on_enables_pill_and_online_off_leaves_online() {
        let base = "[pill]\nlyrics = false\n\n[lyrics]\nonline = false # LRCLIB\n";
        let on = switch_toml(base, true);
        assert!(on.contains("lyrics = true"));
        assert!(on.contains("online = true  # LRCLIB"));
        let off = switch_toml(&on, false);
        assert!(off.contains("lyrics = false"));
        assert!(off.contains("online = true"));
        // Missing section: added.
        let fresh = switch_toml("", true);
        assert!(fresh.contains("[pill]\nlyrics = true"));
        assert!(fresh.contains("[lyrics]\nonline = true"));
        // Turning off does not create the [lyrics] section.
        assert!(!switch_toml("", false).contains("[lyrics]"));
    }

    fn lines(times: &[u64]) -> Vec<LyricLine> {
        times
            .iter()
            .map(|&t| LyricLine {
                time_ms: t,
                text: format!("l{t}"),
            })
            .collect()
    }

    #[test]
    fn active_index_follows_position_and_keeps_blank_lines() {
        let mut l = lines(&[1000, 2000, 3000]);
        l[1].text.clear();
        assert_eq!(active_index(&[], 5000), None);
        assert_eq!(active_index(&l, 0), None);
        assert_eq!(active_index(&l, 999), None);
        assert_eq!(active_index(&l, 1000), Some(0));
        // A blank line stays active (line_at hides it, the split view shows dots).
        assert_eq!(active_index(&l, 2500), Some(1));
        assert_eq!(line_at(&l, 2500), None);
        assert_eq!(active_index(&l, 99_999), Some(2));
    }

    #[test]
    fn split_mode_decision_table() {
        // (Home tab, lyrics on, has song, lyrics loaded) -> active
        let table = [
            (true, true, true, true, true),
            (true, false, true, true, false), // lyrics off
            (false, true, true, true, false), // other tab
            (true, true, false, true, false), // no song
            (true, true, true, false, false), // no lyrics (searching / none / hint)
            (false, false, false, false, false),
        ];
        for (home, on, track, has, want) in table {
            assert_eq!(
                split_active(home, on, track, has),
                want,
                "{home} {on} {track} {has}"
            );
        }
    }

    #[test]
    fn scroll_target_and_jump_clamp() {
        assert_eq!(scroll_target(Some(7)), 7.0);
        assert_eq!(
            scroll_target(None),
            -1.0,
            "intro: baris pertama di bawah tengah"
        );
        // A short jump is unchanged; a long jump is cut to the limit.
        assert_eq!(clamp_scroll_start(3.0, 4.0), 3.0);
        assert_eq!(clamp_scroll_start(0.0, 40.0), 40.0 - MAX_SCROLL_JUMP);
        assert_eq!(clamp_scroll_start(40.0, 0.0), MAX_SCROLL_JUMP);
    }

    #[test]
    fn visible_range_is_clamped_to_the_list() {
        assert_eq!(visible_range(0, 0.0), 0..0);
        assert_eq!(visible_range(10, f32::NAN), 0..0);
        // At the start: no negative rows.
        assert_eq!(visible_range(10, 0.0), 0..4);
        assert_eq!(visible_range(10, -1.0), 0..3);
        // In the middle: full radius on both sides (3 before + active + 3 after).
        assert_eq!(visible_range(20, 10.0), 7..14);
        // Between two rows while scrolling: one row wider at the edge.
        assert_eq!(visible_range(20, 10.5), 7..15);
        // At the end, and short lyrics.
        assert_eq!(visible_range(10, 9.0), 6..10);
        assert_eq!(visible_range(2, 1.0), 0..2);
        assert_eq!(visible_range(3, 50.0), 3..3, "jauh di luar daftar = kosong");
        assert_eq!(visible_range(3, -20.0), 0..0);
    }

    #[test]
    fn alpha_and_emphasis_decrease_with_distance() {
        assert_eq!(emphasis(0.0), 1.0);
        assert_eq!(emphasis(0.5), 0.5);
        assert_eq!(emphasis(-1.0), 0.0);
        assert_eq!(emphasis(3.0), 0.0);
        assert_eq!(line_alpha(0.0), 1.0);
        assert_eq!(line_alpha(1.0), 0.5);
        assert_eq!(line_alpha(-1.0), 0.5);
        let mut prev = 1.0;
        for step in 0..=40 {
            let a = line_alpha(step as f32 * 0.1);
            assert!(a <= prev + 1e-6 && a >= 0.35, "{step}: {a}");
            prev = a;
        }
        assert_eq!(line_alpha(10.0), 0.35);
    }

    #[test]
    fn edge_fade_is_full_inside_and_zero_outside() {
        // Column 0..100, 20 fade at each edge.
        assert_eq!(edge_fade(50.0, 0.0, 100.0, 20.0), 1.0);
        assert_eq!(edge_fade(20.0, 0.0, 100.0, 20.0), 1.0);
        assert!((edge_fade(10.0, 0.0, 100.0, 20.0) - 0.5).abs() < 1e-6);
        assert!((edge_fade(90.0, 0.0, 100.0, 20.0) - 0.5).abs() < 1e-6);
        assert_eq!(edge_fade(0.0, 0.0, 100.0, 20.0), 0.0);
        assert_eq!(edge_fade(-30.0, 0.0, 100.0, 20.0), 0.0);
        assert_eq!(edge_fade(130.0, 0.0, 100.0, 20.0), 0.0);
        // No fade: hard clip.
        assert_eq!(edge_fade(50.0, 0.0, 100.0, 0.0), 1.0);
        assert_eq!(edge_fade(101.0, 0.0, 100.0, 0.0), 0.0);
    }

    #[test]
    fn blank_line_is_shown_as_dots() {
        assert_eq!(display("  "), "\u{2022} \u{2022} \u{2022}");
        assert_eq!(display(""), "\u{2022} \u{2022} \u{2022}");
        assert_eq!(display(" hi "), "hi");
    }
}
