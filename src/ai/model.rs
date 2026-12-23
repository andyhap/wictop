//! Model pemakaian AI: parser baris log (Claude Code, Codex), dedupe, agregasi jendela waktu, blok
//! 5 jam, dan format teks. Semua murni dan diuji dengan baris sintetis (bukan data nyata). Hanya
//! agregat (waktu + jumlah token) yang disimpan; teks percakapan tidak pernah disimpan.

use super::json;

pub const MIN_MS: i64 = 60_000;
pub const HOUR_MS: i64 = 60 * MIN_MS;
pub const BLOCK_MS: i64 = 5 * HOUR_MS;
/// Riwayat yang disimpan/dipindai: cukup untuk "hari ini" dan awal blok 5 jam yang aktif.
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

/// Batas pemakaian dari server (hanya Codex): persen terpakai, jendela, kapan direset.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Limit {
    /// 0 = primer, 1 = sekunder.
    pub slot: u8,
    pub used_percent: f32,
    pub window_min: u32,
    /// Detik Unix; 0 = tak diketahui.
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
    /// Ada akar WSL yang dilewati karena WSL tidak berjalan.
    pub wsl_skipped: bool,
    pub at_ms: i64,
}

// ---------- waktu ----------

/// "2026-05-01T12:34:56.789Z" (juga tanpa pecahan, atau offset ±HH:MM) -> ms sejak epoch Unix.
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

/// Hari sejak 1970-01-01 untuk tanggal sipil (algoritma Howard Hinnant, domain publik).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

// ---------- parser ----------

/// FNV-1a 64 bit untuk kunci dedupe.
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

/// Baris Claude Code berisi pemakaian satu pesan API. Token = input + cache_creation + output
/// (cache read tidak dihitung). Tanpa message.id baris diabaikan (tak bisa dedupe).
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
    /// Total kumulatif sesi (untuk dedupe baris berulang); None bila baris hanya memuat limit.
    pub total: Option<u64>,
    /// Token baris ini: input di luar cache + output.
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

// ---------- agregasi ----------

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

    /// Buang event lebih tua dari `cutoff_ms`.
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

    /// (5 menit, 30 menit, hari ini, blok aktif). `midnight_ms` = awal hari lokal.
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

/// Blok 5 jam yang masih berjalan pada `now_ms`. Blok dimulai pada jam penuh (UTC) pesan pertamanya
/// dan berlangsung 5 jam; pesan yang jatuh setelah akhir blok, atau lebih dari 5 jam sesudah pesan
/// terakhir, memulai blok baru. `events` harus terurut.
pub fn active_block(events: &[Event], now_ms: i64) -> Option<Block> {
    let mut cur: Option<(Block, i64)> = None; // (blok, ts pesan terakhir)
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

// ---------- WSL ----------

/// Path UNC milik WSL (`\\wsl.localhost\Distro\...` atau `\\wsl$\Distro\...`).
pub fn is_wsl_unc(path: &str) -> bool {
    let p = path.replace('/', "\\").to_ascii_lowercase();
    p.starts_with("\\\\wsl.localhost\\") || p.starts_with("\\\\wsl$\\") || p == "\\\\wsl$"
}

/// Akar boleh dibaca? Akar WSL hanya bila WSL sedang berjalan; menyentuhnya saat mati akan
/// membangunkan distro, jadi tidak ada panggilan berkas sama sekali sebelum keputusan ini.
pub fn root_allowed(path: &str, wsl_awake: bool) -> bool {
    !is_wsl_unc(path) || wsl_awake
}

// ---------- format ----------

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

/// Nama jendela limit: 300 -> "5 h", 10080 -> "Weekly", lainnya menit/jam/hari.
pub fn limit_label(window_min: u32) -> String {
    match window_min {
        0 => "Limit".into(),
        10_080 => "Weekly".into(),
        m if m % 1440 == 0 => format!("{} d", m / 1440),
        m if m % 60 == 0 => format!("{} h", m / 60),
        m => format!("{m} min"),
    }
}

/// Angka kecil di bar: total token blok 5 jam yang aktif (semua alat); None bila tak ada blok.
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
        // Kunci dedupe: id + requestId.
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
        assert!(parse_claude_line("{ rusak").is_none());
        assert!(parse_claude_line(r#"{"type":"assistant","timestamp":"2026-01-01T12:00:00Z","message":{"usage":{"input_tokens":1}}}"#).is_none(), "tanpa id");
        assert!(
            parse_claude_line(
                r#"{"type":"assistant","message":{"id":"a","usage":{"output_tokens":1}}}"#
            )
            .is_none(),
            "tanpa input_tokens/timestamp"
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
            "resets_in_seconds relatif ke waktu baris"
        );
        // Baris hanya-limit (info null): tanpa token.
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
        u.add(now - 2 * MIN_MS, 100); // dalam 5 menit
        u.add(now - 20 * MIN_MS, 1_000); // dalam 30 menit
        u.add(now - 3 * HOUR_MS, 10_000); // hari ini
        u.add(now - 20 * HOUR_MS, 100_000); // kemarin (sebelum tengah malam)
        let midnight = now - 8 * HOUR_MS;
        let (m5, m30, today, _) = u.summary(now, midnight);
        assert_eq!((m5, m30, today), (100, 1_100, 11_100));
        u.prune(now - 10 * HOUR_MS);
        assert_eq!(u.len(), 3);
        u.add(now, 0);
        assert_eq!(u.len(), 3, "event nol token tidak disimpan");
    }

    #[test]
    fn five_hour_blocks() {
        let ev = |t: i64, k: u64| Event {
            ts_ms: t,
            tokens: k,
        };
        let h0 = T0 - T0.rem_euclid(HOUR_MS);
        // Pesan pertama 12:20 -> blok 12:00-17:00; pesan 16:59 masuk; pesan 17:30 blok baru.
        let events = [
            ev(h0 + 20 * MIN_MS, 10),
            ev(h0 + 4 * HOUR_MS + 59 * MIN_MS, 20),
            ev(h0 + 5 * HOUR_MS + 30 * MIN_MS, 5),
        ];
        let b = active_block(&events[..2], h0 + 4 * HOUR_MS + 59 * MIN_MS).unwrap();
        assert_eq!((b.start_ms, b.end_ms, b.tokens), (h0, h0 + BLOCK_MS, 30));
        let b2 = active_block(&events, h0 + 6 * HOUR_MS).unwrap();
        assert_eq!((b2.start_ms, b2.tokens), (h0 + 5 * HOUR_MS, 5));
        // Blok sudah berakhir pada `now`: tidak ada blok aktif.
        assert!(active_block(&events[..2], h0 + 5 * HOUR_MS + 1).is_none());
        assert!(active_block(&[], h0).is_none());
        // Jeda > 5 jam di dalam blok yang sama mustahil; jeda dari pesan terakhir memulai blok baru.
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
