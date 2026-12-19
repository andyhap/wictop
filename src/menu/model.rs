//! Isi menu, ukuran baris (Sequoia), tata letak, hit test, navigasi keyboard, dan penempatan di
//! layar. Logika murni: satuan piksel logis kecuali penempatan (piksel layar).

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Item,
    Separator,
    /// Judul bagian (tidak bisa dipilih). Belum dipakai menu bar; disiapkan untuk menu status
    /// berikutnya (mis. "Output" di menu suara).
    #[cfg_attr(not(test), allow(dead_code))]
    Header,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub kind: Kind,
    pub label: String,
    /// Teks pintasan di kanan (mis. "Ctrl+T").
    pub shortcut: String,
    /// Dikembalikan ke pemilik saat dipilih; 0 = tidak ada aksi.
    pub id: u32,
    pub enabled: bool,
    pub checked: bool,
    /// Baris yang bisa dicentang: menu mendapat kolom centang.
    pub checkable: bool,
    pub submenu: Option<Menu>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Menu {
    pub rows: Vec<Row>,
}

impl Row {
    pub fn item(id: u32, label: impl Into<String>) -> Self {
        Self {
            kind: Kind::Item,
            label: label.into(),
            shortcut: String::new(),
            id,
            enabled: true,
            checked: false,
            checkable: false,
            submenu: None,
        }
    }

    pub fn separator() -> Self {
        Self {
            kind: Kind::Separator,
            ..Self::item(0, "")
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn header(label: impl Into<String>) -> Self {
        Self {
            kind: Kind::Header,
            enabled: false,
            ..Self::item(0, label)
        }
    }

    pub fn submenu(label: impl Into<String>, menu: Menu) -> Self {
        Self {
            submenu: Some(menu),
            ..Self::item(0, label)
        }
    }

    pub fn shortcut(mut self, text: impl Into<String>) -> Self {
        self.shortcut = text.into();
        self
    }

    pub fn checked(mut self, on: bool) -> Self {
        self.checkable = true;
        self.checked = on;
        self
    }

    pub fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }

    /// Bisa disorot dan dipilih (dengan mouse atau keyboard).
    pub fn selectable(&self) -> bool {
        self.kind == Kind::Item && self.enabled
    }
}

impl Menu {
    pub fn new(rows: Vec<Row>) -> Self {
        Self { rows }
    }

    /// Pemisah di awal/akhir dan pemisah ganda dibuang (menu hasil susunan otomatis).
    pub fn tidy(mut self) -> Self {
        let mut rows: Vec<Row> = Vec::with_capacity(self.rows.len());
        for row in self.rows.drain(..) {
            let sep = row.kind == Kind::Separator;
            if sep && rows.last().is_none_or(|r| r.kind == Kind::Separator) {
                continue;
            }
            rows.push(row);
        }
        while rows.last().is_some_and(|r| r.kind == Kind::Separator) {
            rows.pop();
        }
        Self { rows }
    }
}

/// Ukuran menu, piksel logis (Sequoia).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub row: f32,
    pub header: f32,
    pub separator: f32,
    /// Jarak atas/bawah di dalam kartu.
    pub pad: f32,
    /// Garis pemisah menjorok dari kiri dan kanan.
    pub separator_inset: f32,
    /// Sorotan menjorok dari kiri dan kanan.
    pub highlight_inset: f32,
    pub highlight_radius: f32,
    pub radius: f32,
    pub min_width: f32,
    pub max_width: f32,
    pub text_x: f32,
    /// Awal teks kalau ada kolom centang.
    pub text_x_check: f32,
    /// Pintasan rata kanan sejauh ini dari tepi kanan.
    pub shortcut_right: f32,
    /// Jarak minimum teks ke pintasan atau panah submenu.
    pub shortcut_gap: f32,
    pub chevron_right: f32,
    pub chevron_width: f32,
    pub chevron_height: f32,
    /// Jarak kanan untuk baris tanpa pintasan/panah.
    pub right_pad: f32,
    /// Zona panah gulir atas/bawah pada menu yang terlalu tinggi.
    pub scroll_zone: f32,
    /// Ruang bayangan di sekeliling kartu.
    pub margin: f32,
    /// Submenu menumpuk induknya sebesar ini.
    pub overlap: f32,
    /// Jarak minimum dari tepi layar.
    pub edge: f32,
    pub font: f32,
    pub header_font: f32,
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            row: 22.0,
            header: 20.0,
            separator: 11.0,
            pad: 5.0,
            separator_inset: 14.5,
            highlight_inset: 5.5,
            highlight_radius: 4.0,
            radius: 6.0,
            min_width: 190.0,
            max_width: 380.0,
            text_x: 15.0,
            text_x_check: 26.0,
            shortcut_right: 16.0,
            shortcut_gap: 28.0,
            chevron_right: 18.0,
            chevron_width: 5.5,
            chevron_height: 9.0,
            right_pad: 20.0,
            scroll_zone: 14.0,
            margin: 24.0,
            overlap: 3.0,
            edge: 5.0,
            font: 13.0,
            header_font: 11.0,
        }
    }
}

/// Jenis teks untuk mengukur lebar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Font {
    Row,
    Header,
}

/// Posisi baris di dalam kartu (sebelum digulir).
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub width: f32,
    /// Tinggi seluruh isi, termasuk `pad` atas dan bawah.
    pub height: f32,
    /// (atas, bawah) tiap baris.
    pub rows: Vec<(f32, f32)>,
    pub text_x: f32,
}

pub fn layout(menu: &Menu, m: &Metrics, measure: &dyn Fn(&str, Font) -> f32) -> Layout {
    let check = menu.rows.iter().any(|r| r.checkable || r.checked);
    let text_x = if check { m.text_x_check } else { m.text_x };
    let mut width = m.min_width;
    let mut rows = Vec::with_capacity(menu.rows.len());
    let mut y = m.pad;
    for row in &menu.rows {
        let height = match row.kind {
            Kind::Item => m.row,
            Kind::Header => m.header,
            Kind::Separator => m.separator,
        };
        rows.push((y, y + height));
        y += height;
        let need = match row.kind {
            Kind::Separator => 0.0,
            Kind::Header => text_x + measure(&row.label, Font::Header) + m.right_pad,
            Kind::Item => {
                let label = text_x + measure(&row.label, Font::Row);
                if !row.shortcut.is_empty() {
                    label + m.shortcut_gap + measure(&row.shortcut, Font::Row) + m.shortcut_right
                } else if row.submenu.is_some() {
                    label + m.shortcut_gap + m.chevron_width + m.chevron_right
                } else {
                    label + m.right_pad
                }
            }
        };
        width = width.max(need.ceil());
    }
    Layout {
        width: width.min(m.max_width),
        height: y + m.pad,
        rows,
        text_x,
    }
}

impl Layout {
    /// Baris di ketinggian `y` (koordinat kartu). `offset` = isi yang tergulir ke atas.
    pub fn hit(&self, y: f32, offset: f32) -> Option<usize> {
        let y = y + offset;
        self.rows
            .iter()
            .position(|&(top, bottom)| y >= top && y < bottom)
    }

    /// Bisa digulir dalam kartu setinggi `view`?
    pub fn scrolls(&self, view: f32) -> bool {
        self.height > view + 0.5
    }

    /// Rentang `offset` untuk kartu setinggi `view`. Menu yang digulir memakai zona panah setinggi
    /// `zone` di atas dan bawah sebagai pengganti `pad`, jadi baris pertama/terakhir tepat di
    /// bawah/atas zona itu.
    pub fn offsets(&self, view: f32, zone: f32, pad: f32) -> (f32, f32) {
        if !self.scrolls(view) {
            return (0.0, 0.0);
        }
        (pad - zone, self.height - view + zone - pad)
    }

    /// `offset` supaya baris `index` terlihat penuh di antara zona panah.
    pub fn reveal(&self, index: usize, offset: f32, view: f32, zone: f32, pad: f32) -> f32 {
        let (min, max) = self.offsets(view, zone, pad);
        let Some(&(top, bottom)) = self.rows.get(index) else {
            return offset;
        };
        if min == max {
            return min;
        }
        let o = if top - offset < zone {
            top - zone
        } else if bottom - offset > view - zone {
            bottom - view + zone
        } else {
            offset
        };
        o.clamp(min, max)
    }
}

/// Baris yang bisa dipilih berikutnya ke arah `dir` (+1 / -1), berputar dan melewati pemisah,
/// judul, dan baris nonaktif. `from` None: mulai dari ujung.
pub fn step(menu: &Menu, from: Option<usize>, dir: i32) -> Option<usize> {
    let n = menu.rows.len();
    if n == 0 {
        return None;
    }
    let start = match from {
        Some(i) => i as i64,
        None if dir > 0 => -1,
        None => n as i64,
    };
    (1..=n as i64)
        .map(|k| (start + k * dir.signum() as i64).rem_euclid(n as i64) as usize)
        .find(|&i| menu.rows[i].selectable())
}

/// Baris berikutnya (setelah `from`, berputar) yang teksnya diawali huruf `c`.
pub fn find_letter(menu: &Menu, from: Option<usize>, c: char) -> Option<usize> {
    let n = menu.rows.len();
    let start = from.map_or(0, |i| i + 1);
    (0..n).map(|k| (start + k) % n).find(|&i| {
        let row = &menu.rows[i];
        row.selectable()
            && row
                .label
                .chars()
                .next()
                .is_some_and(|f| f.to_lowercase().eq(c.to_lowercase()))
    })
}

/// Persegi piksel layar.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
}

/// Kartu menu utama: tepi kiri di `x`, tepi atas di `y` (bawah bar), digeser masuk layar kalau
/// melewati tepi kanan/kiri, tingginya dipotong (lalu bisa digulir) kalau melewati tepi bawah.
pub fn place_root(x: i32, y: i32, size: (i32, i32), area: Rect, edge: i32) -> Rect {
    let (w, h) = size;
    let left = x.min(area.right - edge - w).max(area.left + edge);
    let top = y.max(area.top);
    let bottom = (top + h).min(area.bottom - edge).max(top + 1);
    Rect {
        left,
        top,
        right: left + w,
        bottom,
    }
}

/// Kartu submenu di samping kartu induk `parent`, baris pertamanya sejajar baris induk yang
/// atasnya `row_top` (`pad` = jarak atas isi). Pindah ke kiri kalau tidak muat di kanan; naik
/// kalau melewati tepi bawah; dipotong kalau lebih tinggi dari layar.
pub fn place_sub(
    parent: Rect,
    row_top: i32,
    size: (i32, i32),
    area: Rect,
    overlap: i32,
    pad: i32,
    edge: i32,
) -> Rect {
    let (w, h) = size;
    let right_side = parent.right - overlap;
    let left = if right_side + w <= area.right - edge {
        right_side
    } else {
        (parent.left + overlap - w).max(area.left + edge)
    };
    let h = h.min(area.height() - 2 * edge).max(1);
    let top = (row_top - pad)
        .min(area.bottom - edge - h)
        .max(area.top + edge);
    Rect {
        left,
        top,
        right: left + w,
        bottom: top + h,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 7 px per huruf.
    fn measure(s: &str, _: Font) -> f32 {
        s.chars().count() as f32 * 7.0
    }

    fn sample() -> Menu {
        Menu::new(vec![
            Row::item(1, "About This PC"),
            Row::separator(),
            Row::header("Section"),
            Row::item(2, "Disabled").enabled(false),
            Row::item(3, "New Tab").shortcut("Ctrl+T"),
            Row::submenu("Recent Items", Menu::new(vec![Row::item(9, "x")])),
        ])
    }

    #[test]
    fn rows_and_height() {
        let m = Metrics::default();
        let l = layout(&sample(), &m, &measure);
        assert_eq!(l.rows[0], (5.0, 27.0));
        assert_eq!(l.rows[1], (27.0, 38.0));
        assert_eq!(l.rows[2], (38.0, 58.0));
        assert_eq!(l.height, 5.0 + 22.0 + 11.0 + 20.0 + 22.0 * 3.0 + 5.0);
        assert_eq!(l.text_x, 15.0);
        assert_eq!(l.width, 190.0); // teks pendek: lebar minimum
    }

    #[test]
    fn width_grows_with_shortcut_and_is_capped() {
        let m = Metrics::default();
        let long = Menu::new(vec![Row::item(1, "x".repeat(20)).shortcut("Ctrl+Shift+T")]);
        let l = layout(&long, &m, &measure);
        assert_eq!(l.width, 15.0 + 140.0 + 28.0 + 84.0 + 16.0);
        let huge = Menu::new(vec![Row::item(1, "x".repeat(100))]);
        assert_eq!(layout(&huge, &m, &measure).width, 380.0);
        let checks = Menu::new(vec![Row::item(1, "a").checked(false)]);
        assert_eq!(layout(&checks, &m, &measure).text_x, 26.0);
    }

    #[test]
    fn hit_testing_and_scroll() {
        let m = Metrics::default();
        let l = layout(&sample(), &m, &measure);
        assert_eq!(l.hit(4.0, 0.0), None);
        assert_eq!(l.hit(5.0, 0.0), Some(0));
        assert_eq!(l.hit(30.0, 0.0), Some(1));
        assert_eq!(l.hit(10.0, 20.0), Some(1));
        assert_eq!(l.hit(500.0, 0.0), None);
        assert!(!l.scrolls(l.height));
        assert_eq!(l.offsets(1000.0, 14.0, 5.0), (0.0, 0.0));
        let view = 60.0;
        let (min, max) = l.offsets(view, 14.0, 5.0);
        assert_eq!((min, max), (-9.0, l.height - 60.0 + 9.0));
        // Di offset terkecil baris pertama tepat di bawah zona atas.
        assert_eq!(l.rows[0].0 - min, 14.0);
        // Di offset terbesar baris terakhir tepat di atas zona bawah.
        let last = l.rows.len() - 1;
        assert_eq!(l.rows[last].1 - max, view - 14.0);
        assert_eq!(l.reveal(last, min, view, 14.0, 5.0), max);
        assert_eq!(l.reveal(0, max, view, 14.0, 5.0), min);
        assert_eq!(l.reveal(0, 0.0, 1000.0, 14.0, 5.0), 0.0);
        // Baris yang sudah terlihat tidak menggeser.
        assert_eq!(l.reveal(0, min, view, 14.0, 5.0), min);
    }

    #[test]
    fn keyboard_steps_skip_and_wrap() {
        let menu = sample();
        assert_eq!(step(&menu, None, 1), Some(0));
        assert_eq!(step(&menu, Some(0), 1), Some(4));
        assert_eq!(step(&menu, Some(4), 1), Some(5));
        assert_eq!(step(&menu, Some(5), 1), Some(0));
        assert_eq!(step(&menu, None, -1), Some(5));
        assert_eq!(step(&menu, Some(0), -1), Some(5));
        assert_eq!(step(&Menu::new(vec![Row::separator()]), None, 1), None);
        assert_eq!(step(&Menu::default(), None, 1), None);
        assert_eq!(find_letter(&menu, None, 'r'), Some(5));
        assert_eq!(find_letter(&menu, Some(0), 'a'), Some(0));
        assert_eq!(find_letter(&menu, None, 'd'), None); // nonaktif
    }

    #[test]
    fn tidy_separators() {
        let menu = Menu::new(vec![
            Row::separator(),
            Row::item(1, "a"),
            Row::separator(),
            Row::separator(),
            Row::item(2, "b"),
            Row::separator(),
        ])
        .tidy();
        let kinds: Vec<Kind> = menu.rows.iter().map(|r| r.kind).collect();
        assert_eq!(kinds, [Kind::Item, Kind::Separator, Kind::Item]);
    }

    const SCREEN: Rect = Rect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };

    #[test]
    fn root_placement() {
        let r = place_root(100, 24, (200, 300), SCREEN, 5);
        assert_eq!(
            r,
            Rect {
                left: 100,
                top: 24,
                right: 300,
                bottom: 324
            }
        );
        // Tepi kanan: digeser masuk.
        let r = place_root(1850, 24, (200, 300), SCREEN, 5);
        assert_eq!((r.left, r.right), (1715, 1915));
        // Terlalu tinggi: dipotong di tepi bawah.
        let r = place_root(0, 24, (200, 2000), SCREEN, 5);
        assert_eq!((r.left, r.top, r.bottom), (5, 24, 1075));
        // Monitor kedua di kanan.
        let second = Rect {
            left: 1920,
            right: 3840,
            ..SCREEN
        };
        assert_eq!(place_root(3800, 24, (300, 100), second, 5).right, 3835);
    }

    #[test]
    fn submenu_placement() {
        let parent = Rect {
            left: 100,
            top: 24,
            right: 300,
            bottom: 400,
        };
        let r = place_sub(parent, 60, (200, 100), SCREEN, 3, 5, 5);
        assert_eq!(
            r,
            Rect {
                left: 297,
                top: 55,
                right: 497,
                bottom: 155
            }
        );
        // Tidak muat di kanan: ke kiri induk.
        let near = Rect {
            left: 1700,
            top: 24,
            right: 1900,
            bottom: 400,
        };
        let r = place_sub(near, 60, (200, 100), SCREEN, 3, 5, 5);
        assert_eq!((r.left, r.right), (1503, 1703));
        // Dekat bawah: naik.
        let r = place_sub(parent, 1050, (200, 100), SCREEN, 3, 5, 5);
        assert_eq!((r.top, r.bottom), (975, 1075));
        // Lebih tinggi dari layar: dipotong.
        let r = place_sub(parent, 60, (200, 5000), SCREEN, 3, 5, 5);
        assert_eq!((r.top, r.bottom), (5, 1075));
    }
}
