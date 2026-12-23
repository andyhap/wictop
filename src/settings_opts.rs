//! Pilihan baris Settings yang nilainya bukan enum sederhana: tabel opsi bertipe, format jam
//! (compose/parse murni), dan deteksi "Custom" bila nilai config tidak cocok dengan preset.
//! Tanpa Win32 sehingga seluruhnya bisa diuji.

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
        let sections: [(&str, &str, &[Opt]); 6] = [
            ("items", "input_label", INPUT_LABEL),
            ("text", "size", TEXT_SIZE),
            ("appearance", "transparency", TRANSPARENCY),
            ("power", "confirm_timeout_s", POWER_TIMEOUT),
            ("startup", "hello_duration_ms", GREETING_MS),
            ("bar", "height", BAR_HEIGHT),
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
}
