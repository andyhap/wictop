//! Pilihan baris Settings yang nilainya bukan enum sederhana: tabel opsi bertipe, format jam
//! (compose/parse murni), dan deteksi "Custom" bila nilai config tidak cocok dengan preset.
//! Tanpa Win32 sehingga seluruhnya bisa diuji.

use crate::config::{Highlight, Rgb};

/// Satu opsi Cycle: label di tombol dan nilai TOML yang ditulis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Opt {
    pub label: &'static str,
    pub toml: &'static str,
}

const fn opt(label: &'static str, toml: &'static str) -> Opt {
    Opt { label, toml }
}

pub const INPUT_LABEL: &[Opt] = &[
    opt("Country", "\"country\""),
    opt("Language", "\"language\""),
];
pub const TEXT_SIZE: &[Opt] = &[
    opt("Small", "12.5"),
    opt("Default", "13.5"),
    opt("Large", "15.0"),
];
pub const TRANSPARENCY: &[Opt] = &[
    opt("Clear", "0.25"),
    opt("Default", "0.5"),
    opt("Frosted", "0.75"),
    opt("Solid", "1.0"),
];
pub const POWER_TIMEOUT: &[Opt] = &[
    opt("Off", "0"),
    opt("30 s", "30"),
    opt("60 s", "60"),
    opt("120 s", "120"),
];
pub const GREETING_MS: &[Opt] = &[
    opt("Short", "2000"),
    opt("Default", "3200"),
    opt("Long", "5000"),
];
pub const BAR_HEIGHT: &[Opt] = &[opt("Compact", "24"), opt("Tall", "30")];
pub const CLEAR_TEXT: &[Opt] = &[
    opt("Automatic", "\"auto\""),
    opt("White", "\"white\""),
    opt("Black", "\"black\""),
];
pub const CORNER_FULLSCREEN: &[Opt] = &[opt("Hide", "\"hide\""), opt("Keep", "\"keep\"")];

/// Indeks opsi bila nilai angka `v` cocok (toleransi kecil untuk float).
pub fn index_of_num(table: &[Opt], v: f64) -> Option<usize> {
    table
        .iter()
        .position(|o| o.toml.parse::<f64>().is_ok_and(|n| (n - v).abs() < 1e-4))
}

/// Indeks opsi bila nilai string TOML `t` (dengan tanda kutip) cocok.
pub fn index_of_str(table: &[Opt], t: &str) -> Option<usize> {
    table.iter().position(|o| o.toml == t)
}

/// Format jam: komponen yang bisa dipilih.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockFmt {
    pub hour12: bool,
    pub seconds: bool,
    pub date: DateFmt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateFmt {
    Off,
    Short,
    Long,
}

impl DateFmt {
    pub const ALL: [DateFmt; 3] = [DateFmt::Short, DateFmt::Long, DateFmt::Off];

    fn code(self) -> &'static str {
        match self {
            DateFmt::Off => "",
            DateFmt::Short => "%a %d %b",
            DateFmt::Long => "%A %d %B",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            DateFmt::Off => "Off",
            DateFmt::Short => "Short",
            DateFmt::Long => "Long",
        }
    }
}

impl Default for ClockFmt {
    /// Sama dengan `%a %d %b  %H:%M` bawaan.
    fn default() -> Self {
        Self {
            hour12: false,
            seconds: false,
            date: DateFmt::Short,
        }
    }
}

impl ClockFmt {
    /// Bagian jam: dari kode jam pertama sampai terakhir (aturan pemecahan pill `clock = "notch"`).
    pub fn time_part(self) -> &'static str {
        match (self.hour12, self.seconds) {
            (false, false) => "%H:%M",
            (false, true) => "%H:%M:%S",
            (true, false) => "%I:%M %p",
            (true, true) => "%I:%M:%S %p",
        }
    }

    /// Format penuh untuk `[clock] format`: tanggal, dua spasi, lalu jam (tanpa tanggal: jam saja).
    pub fn compose(self) -> String {
        match self.date {
            DateFmt::Off => self.time_part().to_string(),
            d => format!("{}  {}", d.code(), self.time_part()),
        }
    }

    /// Cocokkan format dengan salah satu preset; None = Custom.
    pub fn parse(format: &str) -> Option<ClockFmt> {
        [false, true].into_iter().find_map(|hour12| {
            [false, true].into_iter().find_map(|seconds| {
                DateFmt::ALL.into_iter().find_map(|date| {
                    let f = ClockFmt {
                        hour12,
                        seconds,
                        date,
                    };
                    (f.compose() == format).then_some(f)
                })
            })
        })
    }

    pub fn toml(self) -> String {
        format!("\"{}\"", self.compose())
    }
}

/// Hasil menilai teks kode warna yang sedang diketik.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HexStatus {
    /// Kode lengkap dan sah.
    Valid(Rgb),
    /// Baru sebagian: hanya digit heksa, kurang dari 6 (belum galat saat masih diketik).
    Partial,
    /// Karakter bukan heksa, atau terlalu panjang.
    Invalid,
}

/// Menilai `#RRGGBB` secara toleran: spasi di tepi dibuang, '#' boleh tidak ada, huruf besar/kecil sama.
pub fn hex_status(text: &str) -> HexStatus {
    let t = text.trim();
    let digits = t.strip_prefix('#').unwrap_or(t);
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) || digits.len() > 6 {
        return HexStatus::Invalid;
    }
    if digits.len() < 6 {
        return HexStatus::Partial;
    }
    match u32::from_str_radix(digits, 16) {
        Ok(n) => HexStatus::Valid(Rgb((n >> 16) as u8, (n >> 8) as u8, n as u8)),
        Err(_) => HexStatus::Invalid,
    }
}

/// Warna dari teks kode heksa; `None` bila belum lengkap atau tak sah.
pub fn parse_hex(text: &str) -> Option<Rgb> {
    match hex_status(text) {
        HexStatus::Valid(c) => Some(c),
        _ => None,
    }
}

/// "#RRGGBB" huruf besar.
pub fn hex_string(c: Rgb) -> String {
    format!("#{:02X}{:02X}{:02X}", c.0, c.1, c.2)
}

/// Panjang maksimum ketikan/tempelan kolom (cukup untuk "#RRGGBB" plus sedikit salah ketik).
pub const HEX_MAX_CHARS: usize = 12;

/// Jenis kolom ketik di Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    /// Kode warna `#RRGGBB` (`[menu] highlight`).
    Hex,
    /// Radius sudut layar dalam px (`[corners] radius`).
    Radius,
}

/// Hasil menilai isi kolom yang sedang diketik (umum untuk semua jenis kolom).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldState {
    Valid,
    /// Belum lengkap tapi masih bisa menjadi sah (belum galat saat masih diketik).
    Partial,
    Invalid,
}

/// Menilai radius sudut: hanya digit, nilai di `CORNER_RADIUS_RANGE`. Kosong atau satu digit di bawah
/// batas bawah = masih diketik.
pub fn radius_status(text: &str) -> FieldState {
    let t = text.trim();
    let (lo, hi) = crate::config::CORNER_RADIUS_RANGE;
    if t.is_empty() {
        return FieldState::Partial;
    }
    if !t.bytes().all(|b| b.is_ascii_digit()) || t.len() > 3 {
        return FieldState::Invalid;
    }
    match t.parse::<u32>() {
        Ok(n) if (lo..=hi).contains(&n) => FieldState::Valid,
        Ok(n) if n < lo && t.len() == 1 => FieldState::Partial,
        _ => FieldState::Invalid,
    }
}

/// Radius dari teks kolom; `None` bila belum lengkap atau di luar batas.
pub fn parse_radius(text: &str) -> Option<u32> {
    match radius_status(text) {
        FieldState::Valid => text.trim().parse().ok(),
        _ => None,
    }
}

/// Keadaan ketikan kolom (hanya ada saat kolom sedang diedit). Murni: tanpa Win32.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldEdit {
    pub kind: FieldKind,
    pub buf: String,
    /// Isi terpilih semua: karakter pertama/Backspace menggantinya.
    pub selected: bool,
    /// Enter pada isi yang belum lengkap: tampilkan galat sampai diketik lagi.
    pub bad: bool,
}

impl FieldEdit {
    /// Mulai dari nilai sekarang, terpilih semua.
    pub fn new(kind: FieldKind, current: &str) -> Self {
        Self {
            kind,
            buf: current.to_string(),
            selected: true,
            bad: false,
        }
    }

    pub fn state(&self) -> FieldState {
        match self.kind {
            FieldKind::Hex => match hex_status(&self.buf) {
                HexStatus::Valid(_) => FieldState::Valid,
                HexStatus::Partial => FieldState::Partial,
                HexStatus::Invalid => FieldState::Invalid,
            },
            FieldKind::Radius => radius_status(&self.buf),
        }
    }

    /// Indikator galat: isi tak sah, atau Enter pada isi yang belum lengkap.
    pub fn error(&self) -> bool {
        self.bad || self.state() == FieldState::Invalid
    }

    /// Karakter diketik. Kontrol dan spasi diabaikan (Enter/Spasi yang memulai edit juga mengirim
    /// karakter); true bila isi berubah.
    pub fn type_char(&mut self, ch: char) -> bool {
        if ch.is_control() || ch == ' ' {
            return false;
        }
        if self.selected {
            self.buf.clear();
            self.selected = false;
        }
        if self.buf.chars().count() >= HEX_MAX_CHARS {
            return false;
        }
        self.buf.push(ch);
        self.bad = false;
        true
    }

    /// Backspace: isi terpilih terhapus semua, selain itu satu karakter.
    pub fn backspace(&mut self) {
        if self.selected {
            self.buf.clear();
        } else {
            self.buf.pop();
        }
        self.selected = false;
        self.bad = false;
    }

    /// Delete: kosongkan isi.
    pub fn clear(&mut self) {
        self.buf.clear();
        self.selected = false;
        self.bad = false;
    }

    /// Tempel: baris pertama saja, spasi tepi dibuang, dipotong ke `HEX_MAX_CHARS`; mengganti isi.
    pub fn paste(&mut self, text: &str) {
        let line = text.lines().next().unwrap_or("").trim();
        self.buf = line.chars().take(HEX_MAX_CHARS).collect();
        self.selected = false;
        self.bad = false;
    }

    /// Enter: true = isi sah, edit selesai; isi belum lengkap menyalakan indikator galat.
    pub fn enter(&mut self) -> bool {
        match self.state() {
            FieldState::Valid => true,
            FieldState::Partial => {
                self.bad = true;
                false
            }
            FieldState::Invalid => false,
        }
    }
}

/// Pilihan baris "Accent Color" di Settings; dipetakan ke `[menu] highlight`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccentChoice {
    Blue,
    Windows,
    Custom,
}

impl AccentChoice {
    /// Pilihan yang sesuai nilai config (`Fixed(_)` = Custom).
    pub fn of(h: Highlight) -> Self {
        match h {
            Highlight::Blue => Self::Blue,
            Highlight::Accent => Self::Windows,
            Highlight::Fixed(_) => Self::Custom,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Blue => "Blue",
            Self::Windows => "Windows Accent",
            Self::Custom => "Custom",
        }
    }

    /// Urutan klik: Blue -> Windows Accent -> Custom -> Blue.
    pub fn next(self) -> Self {
        match self {
            Self::Blue => Self::Windows,
            Self::Windows => Self::Custom,
            Self::Custom => Self::Blue,
        }
    }
}

/// Warna efektif sekarang; jadi nilai awal saat pindah ke Custom (tampilan tidak berubah dulu).
pub fn custom_seed(h: Highlight, windows: Rgb) -> Rgb {
    match h {
        Highlight::Blue => crate::theme::BLUE_ACCENT,
        Highlight::Accent => windows,
        Highlight::Fixed(c) => c,
    }
}

/// Nilai TOML (dengan kutip) untuk pilihan `to`; `seed` hanya dipakai oleh Custom.
pub fn accent_toml(to: AccentChoice, seed: Rgb) -> String {
    match to {
        AccentChoice::Blue => "\"blue\"".to_string(),
        AccentChoice::Windows => "\"accent\"".to_string(),
        AccentChoice::Custom => format!("\"{}\"", hex_string(seed)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn all_fmts() -> Vec<ClockFmt> {
        let mut v = Vec::new();
        for hour12 in [false, true] {
            for seconds in [false, true] {
                for date in DateFmt::ALL {
                    v.push(ClockFmt {
                        hour12,
                        seconds,
                        date,
                    });
                }
            }
        }
        v
    }

    #[test]
    fn every_clock_combination_round_trips() {
        for f in all_fmts() {
            assert_eq!(ClockFmt::parse(&f.compose()), Some(f), "{}", f.compose());
        }
        // Bawaan config.
        assert_eq!(
            ClockFmt::parse(&crate::config::Clock::default().format),
            Some(ClockFmt::default())
        );
        assert_eq!(ClockFmt::default().compose(), "%a %d %b  %H:%M");
    }

    #[test]
    fn composed_formats_split_as_the_notch_clock_expects() {
        for f in all_fmts() {
            let (date, time) = crate::bar::clock::split(&f.compose());
            assert_eq!(time, f.time_part(), "{}", f.compose());
            // Tanpa kode tanggal, bar memakai tanggal bawaan "%a %d %b".
            let want = match f.date {
                DateFmt::Off => "%a %d %b",
                d => d.code(),
            };
            assert_eq!(date, want, "{}", f.compose());
            assert_eq!(
                crate::bar::clock::shows_seconds(&f.compose()),
                f.seconds,
                "{}",
                f.compose()
            );
        }
    }

    #[test]
    fn custom_formats_are_not_recognised() {
        for custom in [
            "%d/%m/%Y %H:%M",
            "%H:%M",
            "%a %d %b %H:%M",
            "%a %d %b  %H:%M ",
            "%A, %e %B  %I:%M %p",
            "",
        ] {
            let f = ClockFmt::parse(custom);
            // "%H:%M" sendiri adalah preset 24 jam tanpa tanggal; selain itu Custom.
            if custom == "%H:%M" {
                assert_eq!(f.map(|x| x.date), Some(DateFmt::Off));
            } else {
                assert_eq!(f, None, "{custom:?}");
            }
        }
    }

    #[test]
    fn every_written_value_is_accepted_by_config_parse() {
        let sections: [(&str, &str, &[Opt]); 8] = [
            ("items", "input_label", INPUT_LABEL),
            ("text", "size", TEXT_SIZE),
            ("appearance", "transparency", TRANSPARENCY),
            ("power", "confirm_timeout_s", POWER_TIMEOUT),
            ("startup", "hello_duration_ms", GREETING_MS),
            ("bar", "height", BAR_HEIGHT),
            ("corners", "fullscreen", CORNER_FULLSCREEN),
            ("appearance", "clear_text", CLEAR_TEXT),
        ];
        for (section, key, table) in sections {
            for o in table {
                let src = format!("[{section}]\n{key} = {}\n", o.toml);
                Config::parse(&src).unwrap_or_else(|e| panic!("{src}: {e}"));
            }
        }
        for f in all_fmts() {
            let src = format!("[clock]\nformat = {}\n", f.toml());
            let c = Config::parse(&src).unwrap();
            assert_eq!(c.clock.format, f.compose());
        }
    }

    #[test]
    fn defaults_map_to_a_named_option() {
        let c = Config::default();
        assert_eq!(index_of_num(TEXT_SIZE, f64::from(c.text.size)), Some(1));
        assert_eq!(
            index_of_num(TRANSPARENCY, f64::from(c.appearance.transparency)),
            Some(1)
        );
        assert_eq!(
            index_of_num(POWER_TIMEOUT, f64::from(c.power.confirm_timeout_s)),
            Some(2)
        );
        assert_eq!(
            index_of_num(GREETING_MS, f64::from(c.startup.hello_duration_ms)),
            Some(1)
        );
        assert_eq!(index_of_num(BAR_HEIGHT, f64::from(c.bar.height)), Some(0));
        assert_eq!(index_of_num(TEXT_SIZE, 14.0), None);
    }

    #[test]
    fn hex_input_is_parsed_leniently() {
        let red = Some(Rgb(255, 0, 0));
        for ok in [
            "#FF0000",
            "ff0000",
            " #ff0000 ",
            "#Ff0000",
            "FF0000\n",
            "\t#fF0000",
        ] {
            assert_eq!(parse_hex(ok), red, "{ok:?}");
        }
        assert_eq!(parse_hex("#0A85FF"), Some(Rgb(10, 133, 255)));
        assert_eq!(parse_hex("#000000"), Some(Rgb(0, 0, 0)));
        // Belum lengkap bukan galat; tak sah atau kepanjangan galat.
        for partial in ["", "#", "#F", "#FF000", "ff00"] {
            assert_eq!(hex_status(partial), HexStatus::Partial, "{partial:?}");
            assert_eq!(parse_hex(partial), None);
        }
        for bad in [
            "#GG0000", "#FF00000", "red", "#FF 000", "##FF0000", "#12345G", "#ff00ff1",
        ] {
            assert_eq!(hex_status(bad), HexStatus::Invalid, "{bad:?}");
            assert_eq!(parse_hex(bad), None);
        }
        // Tidak panik pada Unicode.
        assert_eq!(hex_status("#ÿÿÿÿÿÿ"), HexStatus::Invalid);
        assert_eq!(hex_string(Rgb(10, 133, 255)), "#0A85FF");
        assert_eq!(hex_string(Rgb(0, 0, 0)), "#000000");
    }

    #[test]
    fn accent_choice_maps_config_both_ways() {
        let cases = [
            ("blue", AccentChoice::Blue),
            ("accent", AccentChoice::Windows),
            ("#FF7A00", AccentChoice::Custom),
            ("#ff7a00", AccentChoice::Custom),
        ];
        for (v, want) in cases {
            let c = Config::parse(&format!("[menu]\nhighlight = \"{v}\"\n")).unwrap();
            assert_eq!(AccentChoice::of(c.menu.highlight), want, "{v}");
        }
        assert_eq!(
            AccentChoice::of(Config::default().menu.highlight),
            AccentChoice::Blue
        );
        // Siklus tertutup dan tiap nilai yang ditulis diterima config.
        let seed = Rgb(255, 122, 0);
        let mut c = AccentChoice::Blue;
        for _ in 0..3 {
            let to = c.next();
            let src = format!("[menu]\nhighlight = {}\n", accent_toml(to, seed));
            let parsed = Config::parse(&src).unwrap_or_else(|e| panic!("{src}: {e}"));
            assert_eq!(AccentChoice::of(parsed.menu.highlight), to);
            c = to;
        }
        assert_eq!(c, AccentChoice::Blue);
        assert_eq!(accent_toml(AccentChoice::Blue, seed), "\"blue\"");
        assert_eq!(accent_toml(AccentChoice::Windows, seed), "\"accent\"");
        assert_eq!(accent_toml(AccentChoice::Custom, seed), "\"#FF7A00\"");
        assert_eq!(
            [
                AccentChoice::Blue,
                AccentChoice::Windows,
                AccentChoice::Custom
            ]
            .map(|a| a.label()),
            ["Blue", "Windows Accent", "Custom"]
        );
    }

    #[test]
    fn custom_starts_from_the_current_colour() {
        let win = Rgb(0, 120, 215);
        assert_eq!(custom_seed(Highlight::Blue, win), crate::theme::BLUE_ACCENT);
        assert_eq!(custom_seed(Highlight::Accent, win), win);
        assert_eq!(
            custom_seed(Highlight::Fixed(Rgb(1, 2, 3)), win),
            Rgb(1, 2, 3)
        );
    }

    #[test]
    fn hex_edit_types_replaces_and_validates() {
        let mut e = FieldEdit::new(FieldKind::Hex, "#0A85FF");
        assert!(e.selected && !e.error());
        // Ketikan pertama mengganti isi terpilih; kontrol dan spasi diabaikan.
        assert!(!e.type_char('\r') && !e.type_char(' ') && !e.type_char('\u{16}'));
        assert_eq!(e.buf, "#0A85FF");
        for ch in "#ff7a0".chars() {
            assert!(e.type_char(ch));
        }
        assert_eq!(e.buf, "#ff7a0");
        assert_eq!((hex_status(&e.buf), e.error()), (HexStatus::Partial, false));
        // Enter pada kode belum lengkap: galat sampai diketik lagi, tidak selesai.
        assert!(!e.enter() && e.error());
        assert!(e.type_char('0'));
        assert!(!e.error());
        assert_eq!(hex_status(&e.buf), HexStatus::Valid(Rgb(255, 122, 0)));
        assert!(e.enter());
        // Karakter salah/terlalu panjang: galat, bukan Valid.
        assert!(e.type_char('1'));
        assert_eq!((hex_status(&e.buf), e.error()), (HexStatus::Invalid, true));
        e.backspace();
        assert!(!e.error());
        let mut g = FieldEdit::new(FieldKind::Hex, "");
        for ch in "zz".chars() {
            g.type_char(ch);
        }
        assert!(g.error());
    }

    #[test]
    fn hex_edit_backspace_clear_paste_and_cap() {
        let mut e = FieldEdit::new(FieldKind::Hex, "#0A85FF");
        e.backspace(); // terpilih: kosong sekaligus
        assert_eq!((e.buf.as_str(), e.selected), ("", false));
        e.type_char('a');
        e.type_char('b');
        e.backspace();
        assert_eq!(e.buf, "a");
        e.clear();
        assert_eq!(e.buf, "");
        e.paste("  #FF7A00 \nbaris kedua");
        assert_eq!(e.buf, "#FF7A00");
        assert_eq!(hex_status(&e.buf), HexStatus::Valid(Rgb(255, 122, 0)));
        e.paste(&"f".repeat(100));
        assert_eq!(e.buf.chars().count(), HEX_MAX_CHARS);
        assert_eq!(hex_status(&e.buf), HexStatus::Invalid);
        // Batas panjang: karakter lebih ditolak, tidak panik pada Unicode.
        let mut u = FieldEdit::new(FieldKind::Hex, "x");
        for _ in 0..30 {
            u.type_char('é');
        }
        assert_eq!(u.buf.chars().count(), HEX_MAX_CHARS);
        u.paste("");
        assert_eq!(u.buf, "");
    }

    #[test]
    fn radius_field_accepts_only_whole_px_in_range() {
        use FieldState::*;
        for (t, want) in [
            ("", Partial),
            ("1", Partial),
            ("0", Partial),
            ("2", Valid),
            ("12", Valid),
            (" 48 ", Valid),
            ("05", Valid),
            ("49", Invalid),
            ("00", Invalid),
            ("100", Invalid),
            ("1000", Invalid),
            ("1.5", Invalid),
            ("-4", Invalid),
            ("12px", Invalid),
        ] {
            assert_eq!(radius_status(t), want, "{t:?}");
        }
        assert_eq!(parse_radius("05"), Some(5));
        assert_eq!(parse_radius("1"), None);
        // Config menerima setiap nilai yang lolos kolom.
        for n in 2..=48 {
            let v = parse_radius(&n.to_string()).unwrap();
            Config::parse(&format!("[corners]\nradius = {v}\n")).unwrap();
        }
        let mut e = FieldEdit::new(FieldKind::Radius, "12");
        assert!(e.type_char('1') && e.state() == Partial && !e.error());
        assert!(!e.enter() && e.error());
        assert!(e.type_char('6') && e.state() == Valid && !e.error());
        assert!(e.type_char('0') && e.error());
    }
}
