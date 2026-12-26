//! AI usage model: log line parsers (Claude Code, Codex), dedupe, time-window aggregation, 5-hour
//! blocks and text formatting. All pure and tested with synthetic lines (no real data). Only aggregates
//! (time + token counts) are kept; conversation text is never stored.

use super::json;

pub const MIN_MS: i64 = 60_000;
pub const HOUR_MS: i64 = 60 * MIN_MS;
pub const BLOCK_MS: i64 = 5 * HOUR_MS;
/// History kept and scanned: enough for "today" and the start of the active 5-hour block.
pub const KEEP_MS: i64 = 48 * HOUR_MS;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Claude,
    Codex,
}

impl Tool {
    pub fn name(self) -> &'static str {
        match self {
            Tool::Claude => "Claude Code",
            Tool::Codex => "Codex",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Event {
    pub ts_ms: i64,
    pub tokens: u64,
}

/// Server-side usage limit (Codex only): percent used, window, reset time.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Limit {
    /// 0 = primary, 1 = secondary.
    pub slot: u8,
    pub used_percent: f32,
    pub window_min: u32,
    /// Unix seconds; 0 = unknown.
    pub resets_at: i64,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Block {
    pub start_ms: i64,
    pub end_ms: i64,
    pub tokens: u64,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ToolSummary {
    pub tool: Tool,
    pub m5: u64,
    pub m30: u64,
    pub today: u64,
    pub block: Option<Block>,
    pub limits: Vec<Limit>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Snapshot {
    pub tools: Vec<ToolSummary>,
    /// A WSL root was skipped because WSL is not running.
    pub wsl_skipped: bool,
    pub at_ms: i64,
}

// Time

/// "2026-05-01T12:34:56.789Z" (also without the fraction, or with a ±HH:MM offset) -> ms since Unix epoch.
pub fn parse_iso_ms(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't' | b' ') {
        return None;
    }
    let num = |a: usize, n: usize| -> Option<i64> {
        let t = s.get(a..a + n)?;
        t.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| t.parse().ok())?
    };
    let (y, mo, d) = (num(0, 4)?, num(5, 2)?, num(8, 2)?);
    let (h, mi, sec) = (num(11, 2)?, num(14, 2)?, num(17, 2)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || sec > 60 {
        return None;
    }
    let mut i = 19;
    let mut ms = 0;
    if b.get(i) == Some(&b'.') {
        i += 1;
        let mut digits = 0;
        while let Some(c) = b.get(i).filter(|c| c.is_ascii_digit()) {
            if digits < 3 {
                ms = ms * 10 + i64::from(c - b'0');
                digits += 1;
            }
            i += 1;
        }
        while digits < 3 {
            ms *= 10;
            digits += 1;
        }
    }
    let offset_min = match b.get(i) {
        None | Some(b'Z') | Some(b'z') => 0,
        Some(&sign @ (b'+' | b'-')) => {
            let (oh, om) = (num(i + 1, 2)?, num(i + 4, 2).unwrap_or(0));
            let v = oh * 60 + om;
            if sign == b'+' {
                v
            } else {
                -v
            }
        }
        _ => return None,
    };
    let days = days_from_civil(y, mo, d);
    Some(((days * 86_400 + h * 3600 + mi * 60 + sec) - offset_min * 60) * 1000 + ms)
}

/// Days since 1970-01-01 for a civil date (Howard Hinnant's algorithm, public domain).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

// Parser

/// 64-bit FNV-1a for dedupe keys.
pub fn fnv(parts: &[&str]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for p in parts {
        for b in p.bytes().chain(std::iter::once(0xFF)) {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x100_0000_01b3);
        }
    }
    h
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ClaudeLine {
    pub key: u64,
    pub ts_ms: i64,
    pub tokens: u64,
}

/// A Claude Code line holding one API message's usage. Tokens = input + cache_creation + output
/// (cache reads are not counted). Lines without message.id are ignored (they cannot be deduplicated).
pub fn parse_claude_line(line: &str) -> Option<ClaudeLine> {
    let j = json::parse(line)?;
    if j.get("type").as_str() != Some("assistant") {
        return None;
    }
    let msg = j.get("message");
    let usage = msg.get("usage");
    let tokens = usage.get("input_tokens").as_u64()?
        + usage
            .get("cache_creation_input_tokens")
            .as_u64()
            .unwrap_or(0)
        + usage.get("output_tokens").as_u64().unwrap_or(0);
    let id = msg.get("id").as_str()?;
    let req = j.get("requestId").as_str().unwrap_or("");
    Some(ClaudeLine {
        key: fnv(&[id, req]),
        ts_ms: parse_iso_ms(j.get("timestamp").as_str()?)?,
        tokens,
    })
}

#[derive(Clone, PartialEq, Debug)]
pub struct CodexLine {
    pub ts_ms: i64,
    /// Cumulative session total (to dedupe repeated lines); None if the line only carries limits.
    pub total: Option<u64>,
    /// This line's tokens: uncached input + output.
    pub tokens: u64,
    pub limits: Vec<Limit>,
}

pub fn parse_codex_line(line: &str) -> Option<CodexLine> {
    let j = json::parse(line)?;
    let p = j.get("payload");
    if p.get("type").as_str() != Some("token_count") {
        return None;
    }
    let ts_ms = parse_iso_ms(j.get("timestamp").as_str()?)?;
    let info = p.get("info");
    let total = info.get("total_token_usage").get("total_tokens").as_u64();
    let last = info.get("last_token_usage");
    let tokens = last
        .get("input_tokens")
        .as_u64()
        .unwrap_or(0)
        .saturating_sub(last.get("cached_input_tokens").as_u64().unwrap_or(0))
        + last.get("output_tokens").as_u64().unwrap_or(0);
    let mut limits = Vec::new();
    for (slot, name) in [(0u8, "primary"), (1, "secondary")] {
        let w = p.get("rate_limits").get(name);
        if let Some(used) = w.get("used_percent").as_f64() {
            let resets_at = w.get("resets_at").as_i64().unwrap_or_else(|| {
                w.get("resets_in_seconds")
                    .as_i64()
                    .map_or(0, |s| ts_ms / 1000 + s)
            });
            limits.push(Limit {
                slot,
                used_percent: used.clamp(0.0, 100.0) as f32,
                window_min: w.get("window_minutes").as_u64().unwrap_or(0) as u32,
                resets_at,
            });
        }
    }
    Some(CodexLine {
        ts_ms,
        total,
        tokens: if total.is_some() { tokens } else { 0 },
        limits,
    })
}

// Aggregation

#[derive(Default)]
pub struct Usage {
    events: Vec<Event>,
    sorted: bool,
}

impl Usage {
    pub fn add(&mut self, ts_ms: i64, tokens: u64) {
        if tokens > 0 {
            self.sorted = false;
            self.events.push(Event { ts_ms, tokens });
        }
    }

    /// Drops events older than `cutoff_ms`.
    pub fn prune(&mut self, cutoff_ms: i64) {
        self.events.retain(|e| e.ts_ms >= cutoff_ms);
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    fn sort(&mut self) {
        if !self.sorted {
            self.events.sort_by_key(|e| e.ts_ms);
            self.sorted = true;
        }
    }

    /// (5 minutes, 30 minutes, today, active block). `midnight_ms` = start of the local day.
    pub fn summary(&mut self, now_ms: i64, midnight_ms: i64) -> (u64, u64, u64, Option<Block>) {
        self.sort();
        let sum = |from: i64| {
            self.events
                .iter()
                .filter(|e| e.ts_ms >= from && e.ts_ms <= now_ms)
                .map(|e| e.tokens)
                .sum()
        };
        (
            sum(now_ms - 5 * MIN_MS),
            sum(now_ms - 30 * MIN_MS),
            sum(midnight_ms),
            active_block(&self.events, now_ms),
        )
    }
}

/// The 5-hour block still running at `now_ms`. A block starts on the full hour (UTC) of its first message
/// and lasts 5 hours; a message after the block's end, or more than 5 hours after the previous one,
/// starts a new block. `events` must be sorted.
pub fn active_block(events: &[Event], now_ms: i64) -> Option<Block> {
    let mut cur: Option<(Block, i64)> = None; // (block, ts of the last message)
    for e in events.iter().filter(|e| e.ts_ms <= now_ms) {
        match &mut cur {
            Some((b, last)) if e.ts_ms < b.end_ms && e.ts_ms - *last < BLOCK_MS => {
                b.tokens += e.tokens;
                *last = e.ts_ms;
            }
            _ => {
                let start = e.ts_ms - e.ts_ms.rem_euclid(HOUR_MS);
                cur = Some((
                    Block {
                        start_ms: start,
                        end_ms: start + BLOCK_MS,
                        tokens: e.tokens,
                    },
                    e.ts_ms,
                ));
            }
        }
    }
    cur.map(|(b, _)| b).filter(|b| now_ms < b.end_ms)
}

// WSL

/// A WSL UNC path (`\\wsl.localhost\Distro\...` or `\\wsl$\Distro\...`).
pub fn is_wsl_unc(path: &str) -> bool {
    let p = path.replace('/', "\\").to_ascii_lowercase();
    p.starts_with("\\\\wsl.localhost\\") || p.starts_with("\\\\wsl$\\") || p == "\\\\wsl$"
}

/// May this root be read? WSL roots only while WSL is running: touching one otherwise would boot the
/// distro, so no file call at all happens before this decision.
pub fn root_allowed(path: &str, wsl_awake: bool) -> bool {
    !is_wsl_unc(path) || wsl_awake
}

// Format

pub fn fmt_tokens(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=9_999 => format!("{:.2}K", n as f64 / 1e3),
        10_000..=99_999 => format!("{:.1}K", n as f64 / 1e3),
        100_000..=999_999 => format!("{}K", n / 1000),
        1_000_000..=9_999_999 => format!("{:.2}M", n as f64 / 1e6),
        10_000_000..=99_999_999 => format!("{:.1}M", n as f64 / 1e6),
        _ => format!("{}M", n / 1_000_000),
    }
}

/// "2h 05m", "45m", "<1m", "3d 2h".
pub fn fmt_remaining(ms: i64) -> String {
    let m = ms.max(0) / MIN_MS;
    match m {
        0 => "<1m".into(),
        1..=59 => format!("{m}m"),
        60..=1439 => format!("{}h {:02}m", m / 60, m % 60),
        _ => format!("{}d {}h", m / 1440, m % 1440 / 60),
    }
}

/// Limit window name: 300 -> "5 h", 10080 -> "Weekly", otherwise minutes/hours/days.
pub fn limit_label(window_min: u32) -> String {
    match window_min {
        0 => "Limit".into(),
        10_080 => "Weekly".into(),
        m if m % 1440 == 0 => format!("{} d", m / 1440),
        m if m % 60 == 0 => format!("{} h", m / 60),
        m => format!("{m} min"),
    }
}

/// The small number on the bar: total tokens of the active 5-hour block (all tools); None if no block.
pub fn bar_text(s: &Snapshot) -> Option<String> {
    let blocks: Vec<u64> = s
        .tools
        .iter()
        .filter_map(|t| t.block.map(|b| b.tokens))
        .collect();
    (!blocks.is_empty()).then(|| fmt_tokens(blocks.iter().sum()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 1_767_268_800_000; // 2026-01-01T12:00:00Z

    fn claude(id: &str, req: &str, ts: &str, i: u64, cc: u64, cr: u64, o: u64) -> String {
        format!(
            r#"{{"type":"assistant","requestId":"{req}","timestamp":"{ts}","message":{{"id":"{id}","usage":{{"input_tokens":{i},"cache_creation_input_tokens":{cc},"cache_read_input_tokens":{cr},"output_tokens":{o}}}}}}}"#
        )
    }

    #[test]
    fn iso_timestamps() {
        assert_eq!(parse_iso_ms("2026-01-01T12:00:00Z"), Some(T0));
        assert_eq!(parse_iso_ms("2026-01-01T12:00:00.250Z"), Some(T0 + 250));
        assert_eq!(parse_iso_ms("2026-01-01T12:00:00.5Z"), Some(T0 + 500));
        assert_eq!(parse_iso_ms("2026-01-01T14:00:00+02:00"), Some(T0));
        assert_eq!(parse_iso_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            parse_iso_ms("2024-02-29T00:00:00Z"),
            Some(1_709_164_800_000)
        );
        for bad in [
            "",
            "2026-13-01T00:00:00Z",
            "2026-01-01",
            "abc",
            "2026-01-01T25:00:00Z",
        ] {
            assert_eq!(parse_iso_ms(bad), None, "{bad}");
        }
    }

    #[test]
    fn claude_tokens_exclude_cache_read() {
        let l = parse_claude_line(&claude(
            "m1",
            "r1",
            "2026-01-01T12:00:00Z",
            10,
            200,
            99_999,
            30,
        ))
        .unwrap();
        assert_eq!(l.tokens, 240);
        assert_eq!(l.ts_ms, T0);
        // Dedupe key: id + requestId.
        let same =
            parse_claude_line(&claude("m1", "r1", "2026-01-01T12:00:05Z", 10, 200, 0, 30)).unwrap();
        let other =
            parse_claude_line(&claude("m1", "r2", "2026-01-01T12:00:00Z", 10, 200, 0, 30)).unwrap();
        assert_eq!(l.key, same.key);
        assert_ne!(l.key, other.key);
    }

    #[test]
    fn claude_ignores_other_and_broken_lines() {
        assert!(parse_claude_line(r#"{"type":"user","message":{"content":"x"}}"#).is_none());
        assert!(parse_claude_line("{ broken").is_none());
        assert!(parse_claude_line(r#"{"type":"assistant","timestamp":"2026-01-01T12:00:00Z","message":{"usage":{"input_tokens":1}}}"#).is_none(), "no id");
        assert!(
            parse_claude_line(
                r#"{"type":"assistant","message":{"id":"a","usage":{"output_tokens":1}}}"#
            )
            .is_none(),
            "no input_tokens/timestamp"
        );
    }

    #[test]
    fn codex_line_tokens_and_limits() {
        let line = r#"{"timestamp":"2026-01-01T12:00:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"total_tokens":500},"last_token_usage":{"input_tokens":300,"cached_input_tokens":100,"output_tokens":50}},"rate_limits":{"primary":{"used_percent":42.5,"window_minutes":300,"resets_at":1767286800},"secondary":{"used_percent":10,"window_minutes":10080,"resets_in_seconds":3600}}}}"#;
        let c = parse_codex_line(line).unwrap();
        assert_eq!(c.total, Some(500));
        assert_eq!(c.tokens, 250);
        assert_eq!(c.limits.len(), 2);
        assert_eq!(
            c.limits[0],
            Limit {
                slot: 0,
                used_percent: 42.5,
                window_min: 300,
                resets_at: 1_767_286_800
            }
        );
        assert_eq!(
            c.limits[1].resets_at,
            T0 / 1000 + 3600,
            "resets_in_seconds is relative to the line time"
        );
        // Limits-only line (info null): no tokens.
        let only = r#"{"timestamp":"2026-01-01T12:00:00Z","payload":{"type":"token_count","info":null,"rate_limits":{"primary":{"used_percent":5,"window_minutes":300}}}}"#;
        let o = parse_codex_line(only).unwrap();
        assert_eq!((o.total, o.tokens, o.limits.len()), (None, 0, 1));
        assert!(parse_codex_line(
            r#"{"timestamp":"2026-01-01T12:00:00Z","payload":{"type":"agent_message"}}"#
        )
        .is_none());
    }

    #[test]
    fn windows_and_midnight() {
        let mut u = Usage::default();
        let now = T0 + 10 * HOUR_MS;
        u.add(now - 2 * MIN_MS, 100); // within 5 minutes
        u.add(now - 20 * MIN_MS, 1_000); // within 30 minutes
        u.add(now - 3 * HOUR_MS, 10_000); // today
        u.add(now - 20 * HOUR_MS, 100_000); // yesterday (before midnight)
        let midnight = now - 8 * HOUR_MS;
        let (m5, m30, today, _) = u.summary(now, midnight);
        assert_eq!((m5, m30, today), (100, 1_100, 11_100));
        u.prune(now - 10 * HOUR_MS);
        assert_eq!(u.len(), 3);
        u.add(now, 0);
        assert_eq!(u.len(), 3, "zero-token event is not stored");
    }

    #[test]
    fn five_hour_blocks() {
        let ev = |t: i64, k: u64| Event {
            ts_ms: t,
            tokens: k,
        };
        let h0 = T0 - T0.rem_euclid(HOUR_MS);
        // First message 12:20 -> block 12:00-17:00; a 16:59 message falls in it; 17:30 starts a new block.
        let events = [
            ev(h0 + 20 * MIN_MS, 10),
            ev(h0 + 4 * HOUR_MS + 59 * MIN_MS, 20),
            ev(h0 + 5 * HOUR_MS + 30 * MIN_MS, 5),
        ];
        let b = active_block(&events[..2], h0 + 4 * HOUR_MS + 59 * MIN_MS).unwrap();
        assert_eq!((b.start_ms, b.end_ms, b.tokens), (h0, h0 + BLOCK_MS, 30));
        let b2 = active_block(&events, h0 + 6 * HOUR_MS).unwrap();
        assert_eq!((b2.start_ms, b2.tokens), (h0 + 5 * HOUR_MS, 5));
        // The block has ended by `now`: no active block.
        assert!(active_block(&events[..2], h0 + 5 * HOUR_MS + 1).is_none());
        assert!(active_block(&[], h0).is_none());
        // A gap > 5 h inside one block is impossible; a gap since the last message starts a new block.
        let gap = [ev(h0, 1), ev(h0 + 4 * HOUR_MS, 1), ev(h0 + 9 * HOUR_MS, 7)];
        assert_eq!(active_block(&gap, h0 + 9 * HOUR_MS).unwrap().tokens, 7);
    }

    #[test]
    fn wsl_rule_never_touches_unc_when_asleep() {
        assert!(is_wsl_unc(r"\\wsl.localhost\Ubuntu\home\me"));
        assert!(is_wsl_unc(r"\\WSL$\Ubuntu"));
        assert!(is_wsl_unc("//wsl.localhost/Ubuntu/home/me"));
        assert!(!is_wsl_unc(r"C:\Users\me"));
        assert!(!is_wsl_unc(r"\\server\share"));
        assert!(!root_allowed(r"\\wsl.localhost\Ubuntu\home\me", false));
        assert!(root_allowed(r"\\wsl.localhost\Ubuntu\home\me", true));
        assert!(root_allowed(r"C:\Users\me", false));
        assert!(root_allowed(r"\\server\share\x", false));
    }

    #[test]
    fn formatting() {
        assert_eq!(fmt_tokens(950), "950");
        assert_eq!(fmt_tokens(1_234), "1.23K");
        assert_eq!(fmt_tokens(12_345), "12.3K");
        assert_eq!(fmt_tokens(123_456), "123K");
        assert_eq!(fmt_tokens(1_234_567), "1.23M");
        assert_eq!(fmt_tokens(250_000_000), "250M");
        assert_eq!(fmt_remaining(125 * MIN_MS), "2h 05m");
        assert_eq!(fmt_remaining(45 * MIN_MS), "45m");
        assert_eq!(fmt_remaining(10_000), "<1m");
        assert_eq!(fmt_remaining((3 * 24 * 60 + 130) * MIN_MS), "3d 2h");
        assert_eq!(fmt_remaining(-5), "<1m");
        assert_eq!(limit_label(300), "5 h");
        assert_eq!(limit_label(10_080), "Weekly");
        assert_eq!(limit_label(1440), "1 d");
        assert_eq!(limit_label(0), "Limit");
        assert_eq!(limit_label(45), "45 min");
    }

    #[test]
    fn bar_text_sums_active_blocks() {
        let mut s = Snapshot::default();
        assert_eq!(bar_text(&s), None);
        let b = |t| {
            Some(Block {
                start_ms: 0,
                end_ms: 1,
                tokens: t,
            })
        };
        let mk = |tool, block| ToolSummary {
            tool,
            m5: 0,
            m30: 0,
            today: 0,
            block,
            limits: vec![],
        };
        s.tools = vec![mk(Tool::Claude, b(12_000)), mk(Tool::Codex, None)];
        assert_eq!(bar_text(&s).as_deref(), Some("12.0K"));
        s.tools.push(mk(Tool::Codex, b(500)));
        assert_eq!(bar_text(&s).as_deref(), Some("12.5K"));
    }
}
