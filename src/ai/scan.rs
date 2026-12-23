//! Pemindai log lokal: menelusuri `.claude\projects` dan `.codex\sessions`, membaca hanya byte yang
//! baru ditambahkan (posisi per berkas), dan mengumpulkan agregat ke `model::Usage`. Tidak ada
//! jaringan; teks percakapan tidak disimpan. Berkas yang gagal dibuka dilewati diam-diam.

use super::model::{self, Limit, Snapshot, Tool, ToolSummary, Usage, KEEP_MS};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Baris lebih panjang dari ini (mis. blob permintaan) dibuang tanpa diurai.
const MAX_LINE: usize = 8 << 20;
/// Batas telusur folder bersarang di bawah akar log.
const MAX_DEPTH: usize = 6;
const CHUNK: usize = 256 << 10;

/// Memecah aliran byte menjadi baris utuh; sisa baris yang belum selesai ditahan sampai berikutnya.
#[derive(Default)]
pub struct LineReader {
    carry: Vec<u8>,
    skipping: bool,
}

impl LineReader {
    pub fn feed(&mut self, data: &[u8], mut f: impl FnMut(&str)) {
        let mut rest = data;
        while !rest.is_empty() {
            let Some(i) = rest.iter().position(|&b| b == b'\n') else {
                if !self.skipping {
                    if self.carry.len() + rest.len() > MAX_LINE {
                        self.carry.clear();
                        self.skipping = true;
                    } else {
                        self.carry.extend_from_slice(rest);
                    }
                }
                return;
            };
            let (line, tail) = (&rest[..i], &rest[i + 1..]);
            if self.skipping {
                self.skipping = false;
            } else if self.carry.is_empty() {
                if line.len() <= MAX_LINE {
                    emit(line, &mut f);
                }
            } else {
                if self.carry.len() + line.len() <= MAX_LINE {
                    self.carry.extend_from_slice(line);
                    emit(&self.carry, &mut f);
                }
                self.carry.clear();
            }
            rest = tail;
        }
    }
}

fn emit(bytes: &[u8], f: &mut impl FnMut(&str)) {
    let bytes = bytes.strip_suffix(b"\r").unwrap_or(bytes);
    if let Ok(s) = std::str::from_utf8(bytes) {
        if !s.is_empty() {
            f(s);
        }
    }
}

#[derive(Default)]
struct FileState {
    pos: u64,
    lines: LineReader,
    /// Total kumulatif terakhir (Codex) untuk membuang baris token_count yang berulang.
    last_total: u64,
    root: usize,
    seen_scan: u64,
}

#[derive(Default)]
pub struct Scanner {
    files: HashMap<PathBuf, FileState>,
    claude: Usage,
    codex: Usage,
    /// Kunci dedupe pesan Claude -> waktu (dipangkas bersama event).
    seen: HashMap<u64, i64>,
    /// Limit Codex terbaru per slot: (waktu baris, limit).
    limits: [Option<(i64, Limit)>; 2],
    detected: [bool; 2],
    scan_no: u64,
}

impl Scanner {
    /// Satu putaran: temukan berkas, baca byte baru, kembalikan ringkasan. `wsl_awake` hanya
    /// dipanggil bila ada akar WSL; akar WSL tidak disentuh sama sekali saat WSL mati.
    pub fn scan(
        &mut self,
        roots: &[String],
        now_ms: i64,
        midnight_ms: i64,
        mut wsl_awake: impl FnMut() -> bool,
        cancel: &dyn Fn() -> bool,
    ) -> Snapshot {
        self.scan_no += 1;
        let cutoff = now_ms - KEEP_MS;
        let mut wsl_skipped = false;
        let mut awake: Option<bool> = None;
        let mut scanned = HashSet::new();
        self.detected = [false; 2];
        for (ri, root) in roots.iter().enumerate() {
            if model::is_wsl_unc(root) {
                let a = *awake.get_or_insert_with(&mut wsl_awake);
                if !model::root_allowed(root, a) {
                    wsl_skipped = true;
                    continue;
                }
            }
            scanned.insert(ri);
            for (tool, sub) in [
                (Tool::Claude, [".claude", "projects"]),
                (Tool::Codex, [".codex", "sessions"]),
            ] {
                let dir: PathBuf = [Path::new(root), Path::new(sub[0]), Path::new(sub[1])]
                    .iter()
                    .collect();
                if !dir.is_dir() {
                    continue;
                }
                self.detected[tool as usize] = true;
                let mut found = Vec::new();
                collect(&dir, 0, cutoff, &mut found);
                for path in found {
                    if cancel() {
                        return Snapshot::default();
                    }
                    self.read_file(path, ri, tool, cutoff);
                }
            }
        }
        // Berkas yang hilang dari akar yang dipindai dilupakan; akar yang dilewati tidak disentuh.
        let no = self.scan_no;
        self.files
            .retain(|_, s| s.seen_scan == no || !scanned.contains(&s.root));
        self.prune(cutoff);
        self.summary(now_ms, midnight_ms, wsl_skipped)
    }

    fn read_file(&mut self, path: PathBuf, root: usize, tool: Tool, cutoff: i64) {
        let Ok(mut f) = File::open(&path) else { return };
        let Ok(len) = f.metadata().map(|m| m.len()) else {
            return;
        };
        let st = self.files.entry(path).or_default();
        st.root = root;
        st.seen_scan = self.scan_no;
        if len < st.pos {
            // Berkas dipotong/diganti: mulai dari awal.
            *st = FileState {
                root,
                seen_scan: self.scan_no,
                ..Default::default()
            };
        }
        if len == st.pos || f.seek(SeekFrom::Start(st.pos)).is_err() {
            return;
        }
        let mut todo = len - st.pos;
        let mut buf = vec![0u8; CHUNK];
        while todo > 0 {
            let want = buf.len().min(todo as usize);
            let n = match f.read(&mut buf[..want]) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            st.pos += n as u64;
            todo -= n as u64;
            let (claude, codex, seen, limits) = (
                &mut self.claude,
                &mut self.codex,
                &mut self.seen,
                &mut self.limits,
            );
            let last_total = &mut st.last_total;
            st.lines.feed(&buf[..n], |line| match tool {
                Tool::Claude => ingest_claude(line, cutoff, seen, claude),
                Tool::Codex => ingest_codex(line, cutoff, last_total, codex, limits),
            });
        }
    }

    fn prune(&mut self, cutoff: i64) {
        self.claude.prune(cutoff);
        self.codex.prune(cutoff);
        self.seen.retain(|_, ts| *ts >= cutoff);
    }

    fn summary(&mut self, now_ms: i64, midnight_ms: i64, wsl_skipped: bool) -> Snapshot {
        let mut tools = Vec::new();
        for (tool, usage) in [
            (Tool::Claude, &mut self.claude),
            (Tool::Codex, &mut self.codex),
        ] {
            if !self.detected[tool as usize] && usage.len() == 0 {
                continue;
            }
            let (m5, m30, today, block) = usage.summary(now_ms, midnight_ms);
            let limits = if tool == Tool::Codex {
                // Limit yang sudah lewat waktu reset tidak lagi berlaku.
                self.limits
                    .iter()
                    .flatten()
                    .map(|(_, l)| *l)
                    .filter(|l| l.resets_at == 0 || l.resets_at * 1000 > now_ms)
                    .collect()
            } else {
                Vec::new()
            };
            tools.push(ToolSummary {
                tool,
                m5,
                m30,
                today,
                block,
                limits,
            });
        }
        Snapshot {
            tools,
            wsl_skipped,
            at_ms: now_ms,
        }
    }
}

fn ingest_claude(line: &str, cutoff: i64, seen: &mut HashMap<u64, i64>, usage: &mut Usage) {
    if !line.contains("\"usage\"") {
        return;
    }
    if let Some(l) = model::parse_claude_line(line) {
        if l.ts_ms >= cutoff && seen.insert(l.key, l.ts_ms).is_none() {
            usage.add(l.ts_ms, l.tokens);
        }
    }
}

fn ingest_codex(
    line: &str,
    cutoff: i64,
    last_total: &mut u64,
    usage: &mut Usage,
    limits: &mut [Option<(i64, Limit)>; 2],
) {
    if !line.contains("token_count") {
        return;
    }
    let Some(l) = model::parse_codex_line(line) else {
        return;
    };
    for lim in &l.limits {
        let slot = &mut limits[usize::from(lim.slot.min(1))];
        if slot.is_none_or(|(ts, _)| l.ts_ms >= ts) {
            *slot = Some((l.ts_ms, *lim));
        }
    }
    // Baris dengan total kumulatif yang tidak naik adalah pengulangan; jangan dihitung lagi.
    if let Some(total) = l.total {
        if total > *last_total {
            *last_total = total;
            if l.ts_ms >= cutoff {
                usage.add(l.ts_ms, l.tokens);
            }
        }
    }
}

/// Kumpulkan `*.jsonl` yang diubah dalam jendela simpan; kedalaman dan jumlah dibatasi.
fn collect(dir: &Path, depth: usize, cutoff: i64, out: &mut Vec<PathBuf>) {
    if depth > MAX_DEPTH || out.len() > 20_000 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let p = e.path();
        if ft.is_dir() {
            collect(&p, depth + 1, cutoff, out);
        } else if p
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("jsonl"))
        {
            let fresh = e
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .is_some_and(|d| d.as_millis() as i64 >= cutoff);
            if fresh {
                out.push(p);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn lines_of(chunks: &[&[u8]]) -> Vec<String> {
        let mut r = LineReader::default();
        let mut out = Vec::new();
        for c in chunks {
            r.feed(c, |l| out.push(l.to_string()));
        }
        out
    }

    #[test]
    fn line_reader_joins_split_lines_and_holds_partial() {
        assert_eq!(lines_of(&[b"ab", b"c\nde", b"f\ng"]), ["abc", "def"]);
        assert_eq!(lines_of(&[b"a\r\n\n b\n"]), ["a", " b"]);
        // Baris belum selesai tidak dikeluarkan.
        assert!(lines_of(&[b"tanpa newline"]).is_empty());
    }

    #[test]
    fn line_reader_drops_oversized_lines_and_recovers() {
        let mut big = vec![b'x'; MAX_LINE + 10];
        big.push(b'\n');
        let mut out = Vec::new();
        let mut r = LineReader::default();
        r.feed(&big[..MAX_LINE / 2], |l| out.push(l.len()));
        r.feed(&big[MAX_LINE / 2..], |l| out.push(l.len()));
        r.feed(b"ok\n", |l| out.push(l.len()));
        assert_eq!(out, [2]);
    }

    #[test]
    fn corrupt_lines_are_ignored() {
        let mut usage = Usage::default();
        let mut seen = HashMap::new();
        for l in [
            "{ rusak \"usage\"",
            "\"usage\"",
            "",
            "{\"type\":\"assistant\",\"usage\":",
        ] {
            ingest_claude(l, 0, &mut seen, &mut usage);
        }
        assert_eq!(usage.len(), 0);
    }

    fn claude_line(id: &str, ts: &str, out: u64) -> String {
        format!(
            r#"{{"type":"assistant","requestId":"r","timestamp":"{ts}","message":{{"id":"{id}","usage":{{"input_tokens":1,"output_tokens":{out}}}}}}}"#
        )
    }

    #[test]
    fn claude_dedupe_counts_message_once() {
        let mut usage = Usage::default();
        let mut seen = HashMap::new();
        let a = claude_line("m1", "2026-01-01T12:00:00Z", 9);
        let b = claude_line("m1", "2026-01-01T12:00:03Z", 9);
        let c = claude_line("m2", "2026-01-01T12:01:00Z", 4);
        for l in [&a, &b, &c] {
            ingest_claude(l, 0, &mut seen, &mut usage);
        }
        assert_eq!(usage.len(), 2);
        let (_, _, today, _) = usage.summary(1_767_268_900_000, 0);
        assert_eq!(today, 10 + 5);
    }

    fn codex_line(ts: &str, total: u64, inp: u64, cached: u64, out: u64, pct: f64) -> String {
        format!(
            r#"{{"timestamp":"{ts}","payload":{{"type":"token_count","info":{{"total_token_usage":{{"total_tokens":{total}}},"last_token_usage":{{"input_tokens":{inp},"cached_input_tokens":{cached},"output_tokens":{out}}}}},"rate_limits":{{"primary":{{"used_percent":{pct},"window_minutes":300,"resets_at":1767290000}}}}}}}}"#
        )
    }

    #[test]
    fn codex_repeated_total_counts_once_and_keeps_latest_limit() {
        let mut usage = Usage::default();
        let mut limits = [None; 2];
        let mut last = 0;
        let l1 = codex_line("2026-01-01T12:00:00Z", 100, 80, 30, 20, 10.0);
        let l2 = codex_line("2026-01-01T12:00:01Z", 100, 80, 30, 20, 11.0); // total sama: pengulangan
        let l3 = codex_line("2026-01-01T12:05:00Z", 160, 50, 0, 10, 12.5);
        for l in [&l1, &l2, &l3] {
            ingest_codex(l, 0, &mut last, &mut usage, &mut limits);
        }
        assert_eq!(usage.len(), 2);
        let (_, _, today, _) = usage.summary(1_767_269_400_000, 0);
        assert_eq!(today, (80 - 30 + 20) + 60);
        assert_eq!(limits[0].unwrap().1.used_percent, 12.5);
    }

    fn temp_root(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wictop-ai-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join(".claude").join("projects").join("p")).unwrap();
        d
    }

    #[test]
    fn incremental_reads_only_appended_bytes_and_handles_truncation() {
        let root = temp_root("inc");
        let file = root
            .join(".claude")
            .join("projects")
            .join("p")
            .join("a.jsonl");
        let mid = 1_767_225_600_000;
        let roots = vec![root.to_string_lossy().into_owned()];
        let mut sc = Scanner::default();
        // Waktu berkas = sekarang (nyata), jadi pakai jam nyata agar berkas dianggap segar.
        let real_now = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        let iso = |ms: i64| {
            // Bangun ISO dari ms dengan memakai tanggal sipil via pencarian mundur sederhana.
            let secs = ms / 1000;
            let days = secs.div_euclid(86_400);
            let rem = secs.rem_euclid(86_400);
            // Konversi hari -> tanggal (Hinnant).
            let z = days + 719_468;
            let era = z.div_euclid(146_097);
            let doe = z - era * 146_097;
            let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
            let y = yoe + era * 400;
            let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
            let mp = (5 * doy + 2) / 153;
            let d = doy - (153 * mp + 2) / 5 + 1;
            let m = if mp < 10 { mp + 3 } else { mp - 9 };
            let y = if m <= 2 { y + 1 } else { y };
            format!(
                "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
                rem / 3600,
                (rem / 60) % 60,
                rem % 60
            )
        };
        let mut f = File::create(&file).unwrap();
        writeln!(f, "{}", claude_line("a", &iso(real_now - 60_000), 100)).unwrap();
        write!(f, "{{\"type\":\"assistant\",\"parti").unwrap(); // baris setengah tertulis
        f.flush().unwrap();
        let s1 = sc.scan(&roots, real_now, real_now - 3_600_000, || false, &|| false);
        let t = &s1.tools[0];
        assert_eq!((t.tool, t.m5), (Tool::Claude, 101));
        // Lanjutan baris + baris baru: hanya yang baru dihitung.
        let rest = format!(
            "al\"}}\n{}\n",
            claude_line("b", &iso(real_now - 30_000), 50)
        );
        f.write_all(rest.as_bytes()).unwrap();
        f.flush().unwrap();
        let s2 = sc.scan(&roots, real_now, mid, || false, &|| false);
        assert_eq!(s2.tools[0].m5, 101 + 51);
        // Dipindai lagi tanpa perubahan: tidak ada hitung ganda.
        let s3 = sc.scan(&roots, real_now, mid, || false, &|| false);
        assert_eq!(s3.tools[0].m5, 152);
        // Dipotong: dibaca ulang dari awal, dedupe mencegah hitung ganda.
        drop(f);
        std::fs::write(
            &file,
            format!("{}\n", claude_line("c", &iso(real_now - 10_000), 7)),
        )
        .unwrap();
        let s4 = sc.scan(&roots, real_now, mid, || false, &|| false);
        assert_eq!(s4.tools[0].m5, 152 + 8);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn wsl_root_is_never_touched_while_wsl_is_off() {
        let mut sc = Scanner::default();
        let roots = vec![r"\\wsl.localhost\Ubuntu\home\x".to_string()];
        let mut asked = 0;
        let s = sc.scan(
            &roots,
            1_767_268_800_000,
            0,
            || {
                asked += 1;
                false
            },
            &|| false,
        );
        assert!(s.wsl_skipped && s.tools.is_empty());
        assert_eq!(asked, 1);
        // Tanpa akar WSL, pengecekan proses tidak pernah dipanggil.
        let s = sc.scan(
            &[],
            1_767_268_800_000,
            0,
            || panic!("tak boleh dicek"),
            &|| false,
        );
        assert!(!s.wsl_skipped && s.tools.is_empty());
    }

    #[test]
    fn no_tools_found_in_empty_root() {
        let root =
            std::env::temp_dir().join(format!("wictop-ai-test-empty-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let mut sc = Scanner::default();
        let s = sc.scan(
            &[root.to_string_lossy().into_owned()],
            1_767_268_800_000,
            0,
            || false,
            &|| false,
        );
        assert!(s.tools.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
