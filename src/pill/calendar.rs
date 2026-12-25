//! Tab Calendar: logika tanggal murni (kalender sipil Gregorian, tanpa crate) dan keadaan tampilan.
//!
//! Hanya `today()`, `system_week_start()` dan `Labels::load` menyentuh Win32; sisanya murni sehingga
//! tes tidak bergantung jam atau bahasa Windows. Hari dalam pekan memakai angka 0 = Minggu .. 6 = Sabtu.

use crate::bar::clock;

/// Batas bulan yang bisa dilihat: awal rentang SYSTEMTIME (1601) sampai tahun empat digit terakhir.
pub const MIN_YEAR: i32 = 1601;
pub const MAX_YEAR: i32 = 9999;

/// Tinggi isi tab di bawah header: judul, nama hari, 6 baris grid, dan sedikit ruang. Panel terbuka
/// dibesarkan sampai muat ini bila tab Calendar aktif (`Sizes::tall_open`).
pub const BODY_H: f32 = 196.0;

/// Jumlah sel grid: 6 pekan x 7 hari (cukup untuk bulan mana pun).
pub const CELLS: usize = 42;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Date {
    pub year: i32,
    /// 1..=12
    pub month: u32,
    /// 1..=31
    pub day: u32,
}

/// Bulan yang sedang dilihat.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Month {
    pub year: i32,
    /// 1..=12
    pub month: u32,
}

/// Satu sel grid.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Cell {
    pub date: Date,
    /// Tanggal bulan sebelumnya/berikutnya (digambar redup).
    pub other: bool,
    /// Hari dalam pekan, 0 = Minggu .. 6 = Sabtu.
    pub weekday: u32,
}

pub fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// Jumlah hari dalam bulan; bulan di luar 1..=12 dijepit.
pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month.clamp(1, 12) {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Hari sejak 1970-01-01 (algoritma tanggal sipil; valid untuk tahun berapa pun).
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Hari dalam pekan, 0 = Minggu .. 6 = Sabtu.
pub fn weekday(year: i32, month: u32, day: u32) -> u32 {
    // 1970-01-01 adalah Kamis (4).
    (days_from_civil(year, month, day) + 4).rem_euclid(7) as u32
}

pub fn is_weekend(weekday: u32) -> bool {
    weekday == 0 || weekday == 6
}

/// Bulan sebelum/sesudah `m` (boleh melewati batas tahun; tahun 1600 dan 10000 hanya muncul sebagai
/// tanggal redup di sel grid, tidak pernah sebagai bulan yang dilihat).
fn neighbour(m: Month, delta: i32) -> Month {
    let index = i64::from(m.year) * 12 + i64::from(m.month) - 1 + i64::from(delta);
    Month {
        year: index.div_euclid(12) as i32,
        month: index.rem_euclid(12) as u32 + 1,
    }
}

/// Geser `m` sebanyak `delta` bulan, dijepit ke Januari 1601 .. Desember 9999.
pub fn shift(m: Month, delta: i32) -> Month {
    let first = i64::from(MIN_YEAR) * 12;
    let last = i64::from(MAX_YEAR) * 12 + 11;
    let index =
        (i64::from(m.year) * 12 + i64::from(m.month) - 1 + i64::from(delta)).clamp(first, last);
    Month {
        year: index.div_euclid(12) as i32,
        month: index.rem_euclid(12) as u32 + 1,
    }
}

/// Grid 6x7 untuk bulan `m`; kolom pertama = `week_start` (0 = Minggu .. 6 = Sabtu).
pub fn grid(m: Month, week_start: u32) -> [Cell; CELLS] {
    let week_start = week_start % 7;
    let first = weekday(m.year, m.month, 1);
    let lead = ((first + 7 - week_start) % 7) as i32;
    let (prev, next) = (neighbour(m, -1), neighbour(m, 1));
    let prev_days = days_in_month(prev.year, prev.month) as i32;
    let days = days_in_month(m.year, m.month) as i32;
    let mut cells = [Cell {
        date: Date {
            year: m.year,
            month: m.month,
            day: 1,
        },
        other: false,
        weekday: 0,
    }; CELLS];
    for (i, cell) in cells.iter_mut().enumerate() {
        let offset = i as i32 - lead + 1; // tanggal pada bulan `m`; <= 0 atau > days = bulan lain
        let (month, day, other) = if offset < 1 {
            (prev, (prev_days + offset) as u32, true)
        } else if offset > days {
            (next, (offset - days) as u32, true)
        } else {
            (m, offset as u32, false)
        };
        *cell = Cell {
            date: Date {
                year: month.year,
                month: month.month,
                day,
            },
            other,
            weekday: (week_start + i as u32) % 7,
        };
    }
    cells
}

/// Awal pekan dari `LOCALE_IFIRSTDAYOFWEEK` (0 = Senin .. 6 = Minggu) ke penomoran 0 = Minggu.
/// Nilai di luar rentang atau tak terbaca -> Senin (bawaan ISO 8601).
pub fn week_start_from_windows(value: Option<u32>) -> u32 {
    match value {
        Some(v) if v <= 6 => (v + 1) % 7,
        _ => 1,
    }
}

/// Milidetik sampai tengah malam berikutnya plus sedikit cadangan, dari jam lokal sekarang.
pub fn until_midnight(hour: u32, minute: u32, second: u32, millis: u32) -> u32 {
    let into =
        ((hour.min(23) * 60 + minute.min(59)) * 60 + second.min(59)) * 1000 + millis.min(999);
    86_400_000 - into + 15
}

/// Tampilan kalender: hari ini, bulan yang dilihat, dan awal pekan.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Calendar {
    pub today: Date,
    pub view: Month,
    /// Kolom pertama, 0 = Minggu .. 6 = Sabtu.
    pub week_start: u32,
}

impl Calendar {
    /// Menampilkan bulan dari `today`.
    pub fn new(today: Date, week_start: u32) -> Self {
        Self {
            today,
            view: Month {
                year: today.year,
                month: today.month,
            },
            week_start: week_start % 7,
        }
    }

    fn current(&self) -> Month {
        Month {
            year: self.today.year,
            month: self.today.month,
        }
    }

    /// Sedang melihat bulan dari hari ini.
    pub fn is_current(&self) -> bool {
        self.view == self.current()
    }

    /// Pindah `delta` bulan (negatif = mundur). Mengembalikan true bila tampilan berubah.
    pub fn step(&mut self, delta: i32) -> bool {
        let next = shift(self.view, delta);
        let changed = next != self.view;
        self.view = next;
        changed
    }

    pub fn can_step(&self, delta: i32) -> bool {
        shift(self.view, delta) != self.view
    }

    /// Kembali ke bulan hari ini.
    pub fn go_today(&mut self) {
        self.view = self.current();
    }

    /// Hari berganti: tampilan ikut pindah bulan hanya bila sedang melihat bulan hari lama.
    pub fn roll(&mut self, today: Date) {
        let following = self.is_current();
        self.today = today;
        if following {
            self.go_today();
        }
    }

    pub fn grid(&self) -> [Cell; CELLS] {
        grid(self.view, self.week_start)
    }

    pub fn is_today(&self, cell: &Cell) -> bool {
        cell.date == self.today
    }
}

/// Hari ini dari jam lokal Windows.
pub fn today() -> Date {
    let (m, _) = clock::now();
    Date {
        year: i32::from(m.year),
        month: u32::from(m.month),
        day: u32::from(m.day),
    }
}

/// Milidetik sampai tengah malam berikutnya menurut jam lokal Windows.
pub fn ms_until_midnight() -> u32 {
    let (m, _) = clock::now();
    until_midnight(
        u32::from(m.hour),
        u32::from(m.minute),
        u32::from(m.second),
        u32::from(m.millis),
    )
}

/// Awal pekan sesuai pengaturan Windows pengguna (0 = Minggu .. 6 = Sabtu); Senin bila gagal.
pub fn system_week_start() -> u32 {
    week_start_from_windows(clock::first_day_of_week())
}

/// Teks yang bergantung bahasa Windows: judul bulan dan nama hari mulai dari kolom pertama.
#[derive(Clone, Default, Debug)]
pub struct Labels {
    pub title: String,
    pub weekdays: [String; 7],
}

impl Labels {
    pub fn load(view: Month, week_start: u32) -> Self {
        Self {
            title: clock::month_title(view.year, view.month),
            weekdays: std::array::from_fn(|i| clock::weekday_name((week_start + i as u32) % 7)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(year: i32, month: u32) -> Month {
        Month { year, month }
    }

    fn day(c: &Cell) -> u32 {
        c.date.day
    }

    #[test]
    fn leap_years_and_month_lengths() {
        for (year, leap) in [
            (2024, true),
            (2025, false),
            (2000, true),
            (1900, false),
            (2100, false),
            (1604, true),
            (9996, true),
        ] {
            assert_eq!(is_leap(year), leap, "{year}");
        }
        let table = [
            (2024, 1, 31),
            (2024, 2, 29),
            (2025, 2, 28),
            (2025, 4, 30),
            (2025, 6, 30),
            (2025, 9, 30),
            (2025, 11, 30),
            (2025, 12, 31),
            (1900, 2, 28),
            (2000, 2, 29),
        ];
        for (year, month, days) in table {
            assert_eq!(days_in_month(year, month), days, "{year}-{month}");
        }
        assert_eq!(days_in_month(2025, 0), 31, "bulan 0 dijepit ke Januari");
        assert_eq!(days_in_month(2025, 99), 31, "bulan 99 dijepit ke Desember");
    }

    #[test]
    fn weekday_of_known_dates() {
        // 0 = Minggu.
        let table = [
            (1970, 1, 1, 4),
            (2000, 1, 1, 6),
            (2024, 2, 29, 4),
            (2025, 2, 1, 6),
            (2026, 12, 24, 4),
            (1601, 1, 1, 1),
            (9999, 12, 31, 5),
            (2023, 1, 1, 0),
            (1900, 3, 1, 4),
        ];
        for (y, mo, d, want) in table {
            assert_eq!(weekday(y, mo, d), want, "{y}-{mo}-{d}");
        }
    }

    #[test]
    fn weekday_advances_by_one_per_day() {
        let base = (2023, 12, 25); // Senin
        for (y, mo, d) in [(2023, 12, 26), (2023, 12, 31), (2024, 1, 1), (2024, 3, 1)] {
            let steps = days_from_civil(y, mo, d) - days_from_civil(base.0, base.1, base.2);
            let expected = (1 + steps).rem_euclid(7) as u32;
            assert_eq!(weekday(y, mo, d), expected, "{y}-{mo}-{d}");
        }
    }

    #[test]
    fn february_2024_leap_sunday_start() {
        // 1 Feb 2024 = Kamis. Awal pekan Minggu: 4 sel Januari di depan.
        let g = grid(m(2024, 2), 0);
        assert_eq!(g.len(), 42);
        assert!(g[..4].iter().all(|c| c.other && c.date.month == 1));
        assert_eq!(g[..4].iter().map(day).collect::<Vec<_>>(), [28, 29, 30, 31]);
        assert_eq!(
            (g[4].date, g[4].other),
            (
                Date {
                    year: 2024,
                    month: 2,
                    day: 1
                },
                false
            )
        );
        assert_eq!(g[4].weekday, 4);
        // 29 Feb ada (kabisat) di indeks 4 + 28.
        assert_eq!(
            g[32].date,
            Date {
                year: 2024,
                month: 2,
                day: 29
            }
        );
        assert!(!g[32].other);
        assert_eq!(
            g[33].date,
            Date {
                year: 2024,
                month: 3,
                day: 1
            }
        );
        assert!(g[33].other);
        assert_eq!(
            g[41].date,
            Date {
                year: 2024,
                month: 3,
                day: 9
            }
        );
        // Kolom pertama = Minggu.
        assert_eq!(g[0].weekday, 0);
        assert_eq!(g[6].weekday, 6);
    }

    #[test]
    fn february_2025_not_leap_monday_start() {
        // 1 Feb 2025 = Sabtu. Awal pekan Senin: 5 sel Januari di depan.
        let g = grid(m(2025, 2), 1);
        assert_eq!(g[0].weekday, 1);
        assert_eq!(
            g[..5].iter().map(day).collect::<Vec<_>>(),
            [27, 28, 29, 30, 31]
        );
        assert!(g[..5].iter().all(|c| c.other && c.date.month == 1));
        assert_eq!(
            g[5].date,
            Date {
                year: 2025,
                month: 2,
                day: 1
            }
        );
        assert_eq!(g[5].weekday, 6);
        // 28 Feb = indeks 5 + 27; sesudahnya Maret (tanpa 29 Feb).
        assert_eq!(
            g[32].date,
            Date {
                year: 2025,
                month: 2,
                day: 28
            }
        );
        assert!(!g[32].other);
        assert_eq!(
            g[33].date,
            Date {
                year: 2025,
                month: 3,
                day: 1
            }
        );
        assert!(g[33].other);
    }

    #[test]
    fn grid_never_starts_a_full_week_early() {
        // Bulan yang diawali tepat di kolom pertama: tanpa sel bulan lalu di depan.
        // 1 Sep 2024 = Minggu; 1 Apr 2024 = Senin.
        let sunday = grid(m(2024, 9), 0);
        assert!(!sunday[0].other && sunday[0].date.day == 1);
        let monday = grid(m(2024, 4), 1);
        assert!(!monday[0].other && monday[0].date.day == 1);
        // Februari 2026 (28 hari, mulai Minggu) dengan awal pekan Minggu: 4 baris penuh + 2 baris Maret.
        let feb = grid(m(2026, 2), 0);
        assert_eq!(feb.iter().filter(|c| !c.other).count(), 28);
        assert_eq!(
            feb[28].date,
            Date {
                year: 2026,
                month: 3,
                day: 1
            }
        );
    }

    #[test]
    fn grid_covers_every_month_consistently() {
        // Tiap bulan, tiap awal pekan: sel berurutan hari demi hari dan jumlah tanggal bulan itu pas.
        for year in [1601, 1900, 2000, 2024, 2025, 2026, 9999] {
            for month in 1..=12 {
                for start in 0..7 {
                    let g = grid(m(year, month), start);
                    assert_eq!(
                        g.iter().filter(|c| !c.other).count() as u32,
                        days_in_month(year, month),
                        "{year}-{month} start {start}"
                    );
                    assert!(!g[0].other || g[0].date.day > 20, "sel pertama");
                    for pair in g.windows(2) {
                        let (a, b) = (pair[0], pair[1]);
                        assert_eq!(b.weekday, (a.weekday + 1) % 7);
                        assert_eq!(
                            days_from_civil(b.date.year, b.date.month, b.date.day)
                                - days_from_civil(a.date.year, a.date.month, a.date.day),
                            1
                        );
                    }
                    for c in &g {
                        assert_eq!(weekday(c.date.year, c.date.month, c.date.day), c.weekday);
                    }
                    assert_eq!(g[0].weekday, start);
                    // Selalu ada tanggal 1 pada baris pertama (tidak ada baris bulan lalu penuh).
                    assert!(g[..7].iter().any(|c| !c.other && c.date.day == 1));
                }
            }
        }
    }

    #[test]
    fn december_to_january_and_back() {
        assert_eq!(shift(m(2025, 12), 1), m(2026, 1));
        assert_eq!(shift(m(2026, 1), -1), m(2025, 12));
        assert_eq!(shift(m(2025, 11), 14), m(2027, 1));
        assert_eq!(shift(m(2025, 1), -13), m(2023, 12));
        assert_eq!(shift(m(2025, 6), 0), m(2025, 6));
        // Grid Desember memakai Januari berikutnya untuk sel akhir.
        let g = grid(m(2025, 12), 1);
        assert_eq!(g[41].date.year, 2026);
        assert_eq!(g[41].date.month, 1);
        // Grid Januari memakai Desember lalu untuk sel awal.
        let g = grid(m(2026, 1), 1);
        assert_eq!((g[0].date.year, g[0].date.month), (2025, 12));
    }

    #[test]
    fn shift_is_clamped_to_the_supported_range() {
        assert_eq!(shift(m(1601, 1), -1), m(1601, 1));
        assert_eq!(shift(m(1601, 3), -100), m(1601, 1));
        assert_eq!(shift(m(9999, 12), 1), m(9999, 12));
        assert_eq!(shift(m(9999, 10), 1000), m(9999, 12));
        assert_eq!(shift(m(1601, 1), 1), m(1601, 2));
        assert_eq!(shift(m(9999, 12), -1), m(9999, 11));
        assert_eq!(shift(m(2025, 1), i32::MAX), m(9999, 12));
        assert_eq!(shift(m(2025, 1), i32::MIN), m(1601, 1));
        // Grid di batas tidak panic.
        let lo = grid(m(1601, 1), 0);
        let hi = grid(m(9999, 12), 6);
        assert_eq!(lo.len() + hi.len(), 84);
        assert_eq!((lo[0].date.year, lo[0].date.month), (1600, 12));
    }

    #[test]
    fn week_start_from_windows_locale() {
        // LOCALE_IFIRSTDAYOFWEEK: 0 = Senin .. 6 = Minggu.
        assert_eq!(week_start_from_windows(Some(0)), 1);
        assert_eq!(week_start_from_windows(Some(5)), 6);
        assert_eq!(week_start_from_windows(Some(6)), 0);
        assert_eq!(week_start_from_windows(Some(7)), 1);
        assert_eq!(week_start_from_windows(None), 1);
    }

    #[test]
    fn midnight_countdown() {
        assert_eq!(until_midnight(0, 0, 0, 0), 86_400_000 + 15);
        assert_eq!(until_midnight(23, 59, 59, 999), 1 + 15);
        assert_eq!(until_midnight(12, 0, 0, 0), 43_200_000 + 15);
        assert_eq!(until_midnight(23, 59, 0, 0), 60_000 + 15);
        // Nilai tak wajar dijepit, tidak underflow.
        assert!(until_midnight(99, 99, 99, 9999) >= 15);
    }

    fn date(year: i32, month: u32, day: u32) -> Date {
        Date { year, month, day }
    }

    #[test]
    fn view_navigation_and_today() {
        let mut c = Calendar::new(date(2026, 12, 24), 1);
        assert!(c.is_current());
        assert!(c.step(1));
        assert_eq!(c.view, m(2027, 1));
        assert!(!c.is_current());
        c.go_today();
        assert_eq!(c.view, m(2026, 12));
        assert!(c.step(-12));
        assert_eq!(c.view, m(2025, 12));
        c.go_today();
        let cells = c.grid();
        assert_eq!(cells.iter().filter(|x| c.is_today(x)).count(), 1);
        // Tanggal 24 Des 2026 di bulan lain tidak ikut ditandai.
        c.step(1);
        assert!(c.grid().iter().all(|x| !c.is_today(x)));
    }

    #[test]
    fn view_stops_at_the_range_limits() {
        let mut c = Calendar::new(date(1601, 1, 5), 0);
        assert!(!c.step(-1));
        assert!(!c.can_step(-1));
        assert!(c.can_step(1));
        let mut c = Calendar::new(date(9999, 12, 31), 0);
        assert!(!c.step(1));
        assert!(!c.can_step(1));
        assert!(c.can_step(-1));
        assert_eq!(c.grid().len(), 42);
    }

    #[test]
    fn rolling_past_midnight_follows_only_the_current_month() {
        // Melihat bulan hari ini: ikut pindah saat bulan berganti.
        let mut c = Calendar::new(date(2026, 12, 31), 1);
        c.roll(date(2027, 1, 1));
        assert_eq!(c.today, date(2027, 1, 1));
        assert_eq!(c.view, m(2027, 1));
        // Bulan sama: tampilan tetap, hari ini bergeser.
        let mut c = Calendar::new(date(2026, 12, 10), 1);
        c.roll(date(2026, 12, 11));
        assert_eq!((c.today.day, c.view), (11, m(2026, 12)));
        // Sedang melihat bulan lain: tetap di sana.
        let mut c = Calendar::new(date(2026, 12, 31), 1);
        c.step(-3);
        c.roll(date(2027, 1, 1));
        assert_eq!(c.view, m(2026, 9));
        assert!(!c.is_current());
    }

    #[test]
    fn new_wraps_week_start() {
        assert_eq!(Calendar::new(date(2026, 1, 1), 8).week_start, 1);
    }
}
