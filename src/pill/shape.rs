//! Geometri pulau dan notch. Logika murni, piksel logis; y = 0 tepi atas layar.
//!
//! Tiap gaya punya bentuknya sendiri di semua keadaan: pulau (semua sudut cembung, mengambang di
//! tengah bar) atau notch (menempel di tepi atas, "telinga" cekung di sudut atas). Antarkeadaan
//! dalam satu gaya, ukuran dan radiusnya dipegaskan; gaya tidak pernah berubah jadi gaya lain.

use super::spring::Spring;
use super::state::Mode;
use crate::config::{self, Eared, PillStyle, Rounded};

/// Bentuk di satu saat. Lebar notch termasuk kedua telinga. Pulau: `ear` = 0; notch: `radius` = 0.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Shape {
    pub top: f32,
    pub width: f32,
    pub height: f32,
    /// Lebar telinga cekung di sudut atas (notch).
    pub ear: f32,
    /// Radius sudut atas cembung (pulau).
    pub radius: f32,
    pub bottom: f32,
    /// Keburaman bentuk dan isinya 0..1.
    pub alpha: f32,
}

/// Posisi bar di dalam jendela pill: jarak dari tepi atas layar dan tingginya.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Bar {
    pub top: f32,
    pub height: f32,
}

impl Bar {
    /// Tinggi notch tertutup: dari tepi layar sampai bawah bar.
    pub fn strip(self) -> f32 {
        self.top + self.height
    }
}

/// Bentuk yang sudah dijepit supaya selalu bisa digambar.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Resolved {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub height: f32,
    pub ear: f32,
    pub round: f32,
    pub bottom: f32,
}

impl Resolved {
    /// Tepi kiri dan kanan badan (di antara telinga).
    pub fn body(&self) -> (f32, f32) {
        (self.left + self.ear, self.right - self.ear)
    }
}

/// Kotak isi satu keadaan.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Shape {
    /// Jepit: telinga <= W/4, radius bawah <= min(H - telinga, badan/2), sudut atas <= H/2.
    pub fn resolve(&self, cx: f32) -> Resolved {
        let w = self.width.max(2.0);
        let h = self.height.max(1.0);
        let ear = self.ear.max(0.0).min(w / 4.0).min(h);
        let round = if ear > 0.0 {
            0.0
        } else {
            self.radius.max(0.0).min(w / 2.0).min(h / 2.0)
        };
        let body = w - 2.0 * ear;
        let bottom = self
            .bottom
            .max(0.0)
            .min(h - ear - round)
            .min(body / 2.0)
            .max(0.0);
        Resolved {
            left: cx - w / 2.0,
            right: cx + w / 2.0,
            top: self.top,
            height: h,
            ear,
            round,
            bottom,
        }
    }

    /// Lebih besar/kecil `d` ke segala arah, kecuali tepi atas yang menempel layar.
    pub fn grown(&self, d: f32) -> Shape {
        let attached = self.top <= 0.01;
        Shape {
            top: if attached { self.top } else { self.top - d },
            width: self.width + 2.0 * d,
            height: self.height + if attached { d } else { 2.0 * d },
            ear: self.ear,
            radius: if self.radius > 0.0 {
                (self.radius + d).max(0.0)
            } else {
                0.0
            },
            bottom: (self.bottom + d).max(0.0),
            alpha: self.alpha,
        }
    }

    /// Titik keliling. Mulai dari sisi kiri tepat di bawah sudut atas, turun, lewat bawah, naik di
    /// kanan; `split` titik pertama itu bagian yang selalu bergaris tepi. Sisanya sudut atas dan tepi atas.
    pub fn outline(&self, cx: f32) -> (Vec<(f32, f32)>, usize) {
        let o = self.resolve(cx);
        let (l, r, t) = (o.left, o.right, o.top);
        let b = t + o.height;
        let (sl, sr) = o.body();
        let a = o.ear.max(o.round);
        let bot = o.bottom;
        let mut p = Vec::with_capacity(48);
        p.push((sl, t + a));
        p.push((sl, b - bot));
        arc(&mut p, (sl + bot, b - bot), bot, 180.0, 90.0);
        p.push((sr - bot, b));
        arc(&mut p, (sr - bot, b - bot), bot, 90.0, 0.0);
        p.push((sr, t + a));
        let split = p.len();
        if o.ear > 0.0 {
            arc(&mut p, (r, t + o.ear), o.ear, 180.0, 270.0);
            p.push((l, t));
            arc(&mut p, (l, t + o.ear), o.ear, -90.0, 0.0);
        } else {
            arc(&mut p, (r - o.round, t + o.round), o.round, 0.0, -90.0);
            p.push((l + o.round, t));
            arc(&mut p, (l + o.round, t + o.round), o.round, -90.0, -180.0);
        }
        // Titik terakhir sama dengan yang pertama.
        if p.len() > split && near(p[p.len() - 1], p[0]) {
            p.pop();
        }
        (p, split)
    }
}

fn near(a: (f32, f32), b: (f32, f32)) -> bool {
    (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3
}

/// Ruas per seperempat lingkaran. Tetap (tidak bergantung radius) supaya bentuk tidak meloncat saat
/// radius berubah; pada r = 24 penyimpangannya ~0,1 px.
const ARC_STEPS: usize = 8;

/// Busur lingkaran dari sudut `from` ke `to` (derajat, y ke bawah); titik awal tidak ditambahkan.
fn arc(points: &mut Vec<(f32, f32)>, c: (f32, f32), r: f32, from: f32, to: f32) {
    for i in 1..=ARC_STEPS {
        let a = (from + (to - from) * i as f32 / ARC_STEPS as f32).to_radians();
        points.push((c.0 + r * a.cos(), c.1 + r * a.sin()));
    }
}

/// Tinggi header tab di dalam kartu pulau (28 pt teratas area Open; lihat `draw.rs`).
pub const ISLAND_HEADER: f32 = 28.0;
/// Tinggi isi minimum panel terbuka (di bawah header): pemutar musik butuh jarak antar elemen yang lega.
/// Nilai config yang lebih kecil dinaikkan ke sini.
pub const OPEN_BODY_MIN: f32 = 122.0;

/// Lebar badan panel terbuka untuk tampilan lirik split (kiri pemutar 300 pt, kanan kolom lirik) dan
/// tinggi isinya (di bawah header). Notch menambah dua telinga di luar lebar ini.
pub const SPLIT_W: f32 = 560.0;
pub const SPLIT_H: f32 = 118.0;

/// Angka dari config yang sudah dijepit ke rentang yang aman.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Sizes {
    pub style: PillStyle,
    island: config::Island,
    notch: config::Notch,
    /// Selama sapaan awal: (lebar, tinggi di bawah bar) notch yang pas dengan tulisan.
    pub hello: Option<(f32, f32)>,
    /// Tab Calendar aktif: panel terbuka cukup tinggi untuk grid 6 pekan (tab lain memakai ukuran config).
    pub tall_open: bool,
    /// Tampilan lirik split aktif (tab Home + lirik termuat): panel terbuka melebar dan sedikit
    /// lebih tinggi. Nilai config yang lebih besar tetap dipakai.
    pub wide_open: bool,
    /// Tab Calendar diizinkan config: jendela disiapkan untuk panel setinggi itu.
    calendar: bool,
}

fn limit(v: f32, lo: f32, hi: f32) -> f32 {
    v.max(lo).min(hi) // NaN menjadi `lo`
}

fn rounded(r: Rounded) -> Rounded {
    let height = limit(r.height, 8.0, 320.0);
    Rounded {
        width: limit(r.width, 24.0, 720.0),
        height,
        radius: limit(r.radius, 0.0, height / 2.0),
    }
}

fn eared(e: Eared) -> Eared {
    Eared {
        width: limit(e.width, 24.0, 760.0),
        below: limit(e.below, 0.0, 320.0),
        ear: limit(e.ear, 0.0, 60.0),
        bottom: limit(e.bottom, 0.0, 160.0),
    }
}

impl Sizes {
    pub fn new(p: &config::Pill) -> Self {
        let (i, n) = (p.island, p.notch);
        Self {
            hello: None,
            tall_open: false,
            wide_open: false,
            calendar: p.calendar,
            style: p.style,
            island: config::Island {
                idle: rounded(i.idle),
                media: rounded(i.media),
                hud: rounded(i.hud),
                notice: rounded(i.notice),
                open: {
                    let o = rounded(i.open);
                    let height = o.height.max(OPEN_BODY_MIN + ISLAND_HEADER);
                    Rounded { height, ..o }
                },
                hover_width: limit(i.hover_width, 0.0, 40.0),
                hover_height: limit(i.hover_height, 0.0, 20.0),
            },
            notch: config::Notch {
                idle: eared(n.idle),
                media: eared(n.media),
                hud: eared(n.hud),
                notice: eared(n.notice),
                open: {
                    let o = eared(n.open);
                    Eared {
                        below: o.below.max(OPEN_BODY_MIN),
                        ..o
                    }
                },
                hover_width: limit(n.hover_width, 0.0, 40.0),
                hover_height: limit(n.hover_height, 0.0, 20.0),
            },
        }
    }

    fn notched(&self) -> bool {
        self.style == PillStyle::Notch
    }

    /// Bentuk tujuan satu keadaan (tanpa titik privasi).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn target(&self, mode: Mode, hover: bool, bar: Bar) -> Shape {
        self.target_with_privacy(mode, hover, false, bar)
    }

    /// Bentuk tujuan satu keadaan. Bila `privacy` aktif: lebar tertutup +16 pt dan gaya
    /// `Notification` tetap muncul saat diam (spesifikasi 4.1).
    pub fn target_with_privacy(&self, mode: Mode, hover: bool, privacy: bool, bar: Bar) -> Shape {
        let grow = hover && mode.closed();
        let priv_w = if privacy && mode.closed() { 16.0 } else { 0.0 };
        let mut s = if self.notched() {
            let n = &self.notch;
            let e = match mode {
                Mode::Hidden => Eared {
                    width: n.idle.width * 0.7,
                    below: 0.0,
                    ear: 4.0,
                    bottom: 6.0,
                },
                Mode::Idle => n.idle,
                Mode::Media | Mode::Timer => n.media,
                Mode::Volume | Mode::Battery | Mode::Brightness | Mode::CapsLock | Mode::Copied => {
                    n.hud
                }
                Mode::Notice => match self.hello {
                    Some((width, below)) => Eared {
                        width,
                        below,
                        ear: 10.0,
                        bottom: 16.0,
                    },
                    None => n.notice,
                },
                Mode::Open if self.tall_open => Eared {
                    below: n.open.below.max(super::calendar::BODY_H),
                    ..n.open
                },
                Mode::Open if self.wide_open => Eared {
                    width: n.open.width.max(SPLIT_W + 2.0 * n.open.ear),
                    below: n.open.below.max(SPLIT_H),
                    ..n.open
                },
                Mode::Open => n.open,
            };
            let height = if mode == Mode::Hidden {
                bar.strip() / 2.0
            } else {
                bar.strip() + e.below
            };
            let (gw, gh) = if grow {
                (n.hover_width, n.hover_height)
            } else {
                (0.0, 0.0)
            };
            Shape {
                top: 0.0,
                width: e.width + gw + priv_w,
                height: height + gh,
                ear: e.ear,
                radius: 0.0,
                bottom: e.bottom,
                alpha: 1.0,
            }
        } else {
            let i = &self.island;
            let seed = || {
                let h = i.idle.height * 0.64;
                Rounded {
                    width: i.idle.width * 0.8,
                    height: h,
                    radius: h / 2.0,
                }
            };
            // Gaya "notification" tidak terlihat saat diam kecuali ada titik privasi.
            let quiet = mode == Mode::Idle && self.style == PillStyle::Notification && !privacy;
            let r = match mode {
                Mode::Hidden => seed(),
                Mode::Idle if quiet => seed(),
                Mode::Idle => i.idle,
                Mode::Media | Mode::Timer => i.media,
                Mode::Volume | Mode::Battery | Mode::Brightness | Mode::CapsLock | Mode::Copied => {
                    i.hud
                }
                Mode::Notice => match self.hello {
                    Some((width, below)) => {
                        let height = bar.height.max(below);
                        Rounded {
                            width,
                            height,
                            radius: (height / 2.0).min(22.0),
                        }
                    }
                    None => i.notice,
                },
                Mode::Open if self.tall_open => Rounded {
                    height: i.open.height.max(super::calendar::BODY_H + ISLAND_HEADER),
                    ..i.open
                },
                Mode::Open if self.wide_open => Rounded {
                    width: i.open.width.max(SPLIT_W),
                    height: i.open.height.max(SPLIT_H + ISLAND_HEADER),
                    ..i.open
                },
                Mode::Open => i.open,
            };
            let (gw, gh) = if grow && !quiet {
                (i.hover_width, i.hover_height)
            } else {
                (0.0, 0.0)
            };
            let (w, h) = (
                r.width + gw + if quiet { 0.0 } else { priv_w },
                r.height + gh,
            );
            // Panel besar tumbuh ke bawah dari posisi pulau diam.
            let centred = if mode.big() { i.idle.height } else { h };
            Shape {
                top: bar.top + ((bar.height - centred) / 2.0).max(0.0),
                width: w,
                height: h,
                ear: 0.0,
                radius: r.radius + gh / 2.0,
                bottom: r.radius + gh / 2.0,
                alpha: if quiet { 0.0 } else { 1.0 },
            }
        };
        if mode == Mode::Hidden {
            // Aplikasi fullscreen: naik keluar layar sambil memudar.
            s.top = -(s.height + 2.0);
            s.alpha = 0.0;
        }
        s
    }

    /// Kotak isi satu keadaan, dari bentuk akhirnya (tanpa sorotan), supaya isi tidak ikut bergeser
    /// selama animasi. Notch besar: isi di bawah strip setinggi bar.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn area(&self, mode: Mode, bar: Bar, cx: f32) -> Area {
        self.area_with_privacy(mode, false, bar, cx)
    }

    pub fn area_with_privacy(&self, mode: Mode, privacy: bool, bar: Bar, cx: f32) -> Area {
        let o = self
            .target_with_privacy(mode, false, privacy, bar)
            .resolve(cx);
        let (l, r) = o.body();
        let header = if self.notched() && mode.big() {
            bar.strip()
        } else {
            o.top
        };
        Area {
            x: l,
            y: header,
            w: r - l,
            h: (o.top + o.height - header).max(0.0),
        }
    }

    /// Lebar tertutup terbesar (termasuk sorotan): ruang tengah bar yang tidak boleh terisi item lain.
    /// Gaya "notification" memesan ruang yang sama dengan pulau.
    pub fn closed_width(&self) -> f32 {
        let (i, n) = (&self.island, &self.notch);
        if self.notched() {
            n.idle.width.max(n.media.width).max(n.hud.width) + n.hover_width
        } else {
            i.idle.width.max(i.media.width).max(i.hud.width) + i.hover_width
        }
    }

    /// Ukuran jendela (tetap selama animasi): keadaan terbesar plus ruang pantulan pegas.
    pub fn window(&self, bar: Bar) -> (f32, f32) {
        let (mut w, mut b) = (0.0f32, 0.0f32);
        // Jendela selalu cukup lebar untuk tampilan lirik split (dipotong region, jadi ruang kosong
        // tidak terlihat); itu menghindari ukuran ulang jendela saat tombol lirik ditekan.
        let tallest = Sizes {
            tall_open: self.calendar,
            ..*self
        };
        let widest = Sizes {
            wide_open: true,
            ..*self
        };
        for mode in Mode::ALL {
            for hover in [false, true] {
                let s = tallest.target(mode, hover, bar);
                w = w.max(s.width);
                b = b.max(s.top + s.height);
                let s = widest.target(mode, hover, bar);
                w = w.max(s.width);
                b = b.max(s.top + s.height);
            }
        }
        ((w * 1.1 + 16.0).ceil(), (b * 1.12 + 8.0).ceil())
    }
}

/// Ukuran, radius, posisi atas, dan keburaman, masing-masing satu pegas dengan parameter yang sama.
#[derive(Clone, Copy, Default)]
pub struct Morph {
    top: Spring,
    width: Spring,
    height: Spring,
    ear: Spring,
    radius: Spring,
    bottom: Spring,
    alpha: Spring,
}

impl Morph {
    pub fn at(s: Shape) -> Self {
        Self {
            top: Spring::at(s.top),
            width: Spring::at(s.width),
            height: Spring::at(s.height),
            ear: Spring::at(s.ear),
            radius: Spring::at(s.radius),
            bottom: Spring::at(s.bottom),
            alpha: Spring::at(s.alpha),
        }
    }

    /// Ganti tujuan; posisi dan kecepatan sekarang dipertahankan (bisa disela kapan saja).
    pub fn retarget(&mut self, s: Shape) {
        self.top.target = s.top;
        self.width.target = s.width;
        self.height.target = s.height;
        self.ear.target = s.ear;
        self.radius.target = s.radius;
        self.bottom.target = s.bottom;
        self.alpha.target = s.alpha;
    }

    /// Maju `dt` milidetik; false kalau semuanya sudah diam.
    pub fn step(&mut self, dt: f32, (response, damping): (f32, f32)) -> bool {
        let mut moving = false;
        for s in [
            &mut self.top,
            &mut self.width,
            &mut self.height,
            &mut self.ear,
            &mut self.radius,
            &mut self.bottom,
            &mut self.alpha,
        ] {
            moving |= s.step(dt, response, damping);
        }
        moving
    }

    /// Bentuk sekarang. Bentuk yang menempel (tujuan top == 0, notch) tidak pernah meninggalkan tepi
    /// layar: `top` paling besar 0, jadi pantulan ke bawah tidak membuat celah (meluncur masuk dari
    /// atas tetap boleh). Bentuk melayang (top > 0) boleh memantul tetapi tidak negatif. Tujuan di
    /// atas layar (Hidden) bebas meluncur.
    pub fn now(&self) -> Shape {
        let top = if self.top.target == 0.0 {
            self.top.x.min(0.0)
        } else if self.top.target > 0.0 {
            self.top.x.max(0.0)
        } else {
            self.top.x
        };
        Shape {
            top,
            width: self.width.x.max(0.0),
            height: self.height.x.max(0.0),
            ear: self.ear.x.max(0.0),
            radius: self.radius.x.max(0.0),
            bottom: self.bottom.x.max(0.0),
            alpha: self.alpha.x.clamp(0.0, 1.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAR: Bar = Bar {
        top: 0.0,
        height: 24.0,
    };
    const CX: f32 = 200.0;
    const STYLES: [PillStyle; 3] = [PillStyle::Notch, PillStyle::Island, PillStyle::Notification];

    fn sizes(style: PillStyle) -> Sizes {
        Sizes::new(&config::Pill {
            style,
            ..Default::default()
        })
    }

    fn area(points: &[(f32, f32)]) -> f32 {
        let n = points.len();
        (0..n)
            .map(|i| {
                let (a, b) = (points[i], points[(i + 1) % n]);
                a.0 * b.1 - b.0 * a.1
            })
            .sum::<f32>()
            .abs()
            / 2.0
    }

    fn bounds(points: &[(f32, f32)]) -> (f32, f32, f32, f32) {
        points.iter().fold(
            (f32::MAX, f32::MAX, f32::MIN, f32::MIN),
            |(l, t, r, b), &(x, y)| (l.min(x), t.min(y), r.max(x), b.max(y)),
        )
    }

    #[test]
    fn spec_sizes() {
        let n = sizes(PillStyle::Notch);
        let idle = n.target(Mode::Idle, false, BAR);
        assert_eq!((idle.width, idle.height, idle.top), (184.0, 24.0, 0.0));
        assert_eq!((idle.ear, idle.bottom, idle.radius), (6.0, 9.0, 0.0));
        let open = n.target(Mode::Open, false, BAR);
        assert_eq!((open.width, open.height), (338.0, 24.0 + 122.0));
        assert_eq!((open.ear, open.bottom), (19.0, 24.0));
        let notice = n.target(Mode::Notice, false, BAR);
        assert_eq!(
            (notice.width, notice.height, notice.ear),
            (344.0, 74.0, 12.0)
        );
        let seed = n.target(Mode::Hidden, false, BAR);
        assert!((seed.width - 128.8).abs() < 0.01 && seed.ear == 4.0 && seed.alpha == 0.0);

        let i = sizes(PillStyle::Island);
        let idle = i.target(Mode::Idle, false, BAR);
        assert_eq!((idle.width, idle.height, idle.radius), (112.0, 22.0, 11.0));
        assert_eq!(idle.top, 1.0, "pulau di tengah bar setinggi 24");
        let open = i.target(Mode::Open, false, BAR);
        assert_eq!(
            (open.width, open.height, open.radius, open.top),
            (300.0, 150.0, 24.0, 1.0)
        );
        let seed = i.target(Mode::Hidden, false, BAR);
        assert!((seed.width - 89.6).abs() < 0.01 && seed.top < 0.0);
    }

    #[test]
    fn calendar_tab_makes_the_open_panel_taller() {
        use super::super::calendar::BODY_H;
        for style in [PillStyle::Notch, PillStyle::Island] {
            let mut z = sizes(style);
            let normal = z.target(Mode::Open, false, BAR);
            z.tall_open = true;
            let tall = z.target(Mode::Open, false, BAR);
            assert!(tall.height > normal.height, "{style:?}");
            assert_eq!(
                (tall.width, tall.ear, tall.bottom),
                (normal.width, normal.ear, normal.bottom)
            );
            // Tinggi isi (di bawah header) pas untuk grid.
            let body = z.area(Mode::Open, BAR, 200.0).h;
            let header = if style == PillStyle::Island {
                ISLAND_HEADER
            } else {
                0.0
            };
            assert_eq!(body - header, BODY_H, "{style:?}");
            // Keadaan lain tidak ikut berubah.
            z.tall_open = false;
            for mode in [Mode::Idle, Mode::Media, Mode::Notice] {
                let a = z.target(mode, false, BAR);
                z.tall_open = true;
                assert_eq!(a, z.target(mode, false, BAR), "{mode:?}");
                z.tall_open = false;
            }
        }
    }

    #[test]
    fn lyric_split_widens_the_open_panel_for_every_style() {
        for style in STYLES {
            let mut z = sizes(style);
            let normal = z.target(Mode::Open, false, BAR);
            z.wide_open = true;
            let wide = z.target(Mode::Open, false, BAR);
            assert!(
                wide.width >= 560.0 && wide.width > normal.width,
                "{style:?}"
            );
            assert!(wide.height >= normal.height, "{style:?}");
            assert_eq!(
                (wide.ear, wide.bottom),
                (normal.ear, normal.bottom),
                "{style:?}"
            );
            // Badan (di antara telinga) selalu SPLIT_W; pemutar kiri 300 + kolom lirik di kanan.
            let body = z.area(Mode::Open, BAR, CX);
            assert_eq!(body.w, SPLIT_W, "{style:?}");
            assert!(
                body.h
                    - if style == PillStyle::Notch {
                        0.0
                    } else {
                        ISLAND_HEADER
                    }
                    >= SPLIT_H
            );
            // Tetap terpusat pada cx.
            let r = wide.resolve(CX);
            assert!(((r.left + r.right) / 2.0 - CX).abs() < 1e-3, "{style:?}");
            // Keadaan lain tidak ikut berubah.
            for mode in [Mode::Idle, Mode::Media, Mode::Notice, Mode::Volume] {
                z.wide_open = false;
                let a = z.target(mode, false, BAR);
                z.wide_open = true;
                assert_eq!(a, z.target(mode, false, BAR), "{mode:?}");
            }
            // Jendela selalu cukup lebar dan tinggi untuk panel split, tanpa menunggu config.
            let (w, h) = z.window(BAR);
            assert!(w >= wide.width && h >= wide.top + wide.height, "{style:?}");
        }
    }

    #[test]
    fn larger_configured_open_size_wins_over_the_split_size() {
        let big = config::Pill {
            notch: config::Notch {
                open: Eared {
                    width: 700.0,
                    below: 150.0,
                    ear: 19.0,
                    bottom: 24.0,
                },
                ..Default::default()
            },
            island: config::Island {
                open: Rounded {
                    width: 640.0,
                    height: 200.0,
                    radius: 24.0,
                },
                ..Default::default()
            },
            ..Default::default()
        };
        let mut n = Sizes::new(&config::Pill {
            style: PillStyle::Notch,
            ..big
        });
        n.wide_open = true;
        let s = n.target(Mode::Open, false, BAR);
        assert_eq!((s.width, s.height), (700.0, BAR.strip() + 150.0));
        let mut i = Sizes::new(&config::Pill {
            style: PillStyle::Island,
            ..big
        });
        i.wide_open = true;
        let s = i.target(Mode::Open, false, BAR);
        assert_eq!((s.width, s.height), (640.0, 200.0));
    }

    #[test]
    fn window_fits_the_tall_panel_only_when_calendar_is_enabled() {
        let on = config::Pill::default();
        let off = config::Pill {
            calendar: false,
            ..on
        };
        let (_, with) = Sizes::new(&on).window(BAR);
        let (_, without) = Sizes::new(&off).window(BAR);
        assert!(with > without);
        let tall = Sizes {
            tall_open: true,
            ..Sizes::new(&on)
        }
        .target(Mode::Open, false, BAR);
        assert!(with >= tall.top + tall.height);
    }

    /// Tiap gaya mempertahankan bentuknya di semua keadaan: notch selalu menempel dengan telinga,
    /// pulau tidak pernah punya telinga.
    #[test]
    fn each_style_keeps_its_shape() {
        for m in Mode::ALL.into_iter().filter(|m| *m != Mode::Hidden) {
            let n = sizes(PillStyle::Notch).target(m, false, BAR);
            assert!(n.top == 0.0 && n.ear > 0.0 && n.radius == 0.0, "{m:?}");
            for style in [PillStyle::Island, PillStyle::Notification] {
                let s = sizes(style).target(m, false, BAR);
                assert!(
                    s.top > 0.0 && s.ear == 0.0 && s.radius > 0.0,
                    "{style:?} {m:?}"
                );
            }
        }
    }

    #[test]
    fn notification_style_hides_when_idle() {
        let (i, n) = (sizes(PillStyle::Island), sizes(PillStyle::Notification));
        let quiet = n.target(Mode::Idle, true, BAR);
        assert_eq!(quiet.alpha, 0.0);
        // Dengan titik privasi, gaya Notification tetap muncul saat diam dan +16 lebar.
        let with_priv = n.target_with_privacy(Mode::Idle, false, true, BAR);
        assert_eq!(with_priv.alpha, 1.0);
        assert_eq!(
            with_priv.width,
            i.target(Mode::Idle, false, BAR).width + 16.0
        );
        assert!(quiet.width < i.target(Mode::Idle, false, BAR).width);
        assert!(
            quiet.top > 0.0,
            "tersembunyi di tempat, tidak naik ke luar layar"
        );
        for m in [
            Mode::Media,
            Mode::Volume,
            Mode::Battery,
            Mode::Notice,
            Mode::Open,
        ] {
            assert_eq!(n.target(m, true, BAR), i.target(m, true, BAR), "{m:?}");
        }
        assert_eq!(n.closed_width(), i.closed_width());
    }

    #[test]
    fn hover_grows_closed_states_only() {
        for style in [PillStyle::Notch, PillStyle::Island] {
            let a = sizes(style);
            for m in [Mode::Idle, Mode::Media, Mode::Volume, Mode::Battery] {
                let (calm, hot) = (a.target(m, false, BAR), a.target(m, true, BAR));
                assert!(hot.width > calm.width && hot.height > calm.height, "{m:?}");
            }
            for m in [Mode::Open, Mode::Notice, Mode::Hidden] {
                assert_eq!(a.target(m, true, BAR), a.target(m, false, BAR));
            }
        }
        let i = sizes(PillStyle::Island);
        let (calm, hot) = (
            i.target(Mode::Idle, false, BAR),
            i.target(Mode::Idle, true, BAR),
        );
        assert_eq!(
            hot.top + hot.height / 2.0,
            calm.top + calm.height / 2.0,
            "tetap di tengah bar"
        );
    }

    #[test]
    fn clamping() {
        let s = Shape {
            top: 0.0,
            width: 40.0,
            height: 20.0,
            ear: 30.0,
            radius: 0.0,
            bottom: 50.0,
            alpha: 1.0,
        };
        let o = s.resolve(0.0);
        assert_eq!(o.ear, 10.0, "telinga <= W/4");
        assert_eq!(o.bottom, 10.0, "bawah <= min(H - telinga, badan/2)");
        let pill = Shape {
            ear: 0.0,
            radius: 100.0,
            bottom: 100.0,
            ..s
        };
        let o = pill.resolve(0.0);
        assert_eq!((o.round, o.bottom), (10.0, 10.0));

        // Config yang aneh tidak boleh menghasilkan ukuran nol, negatif, atau raksasa.
        let mut bad = config::Pill::default();
        bad.island.idle = Rounded {
            width: -5.0,
            height: f32::NAN,
            radius: 1e9,
        };
        bad.notch.open.width = 1e9;
        bad.notch.open.below = -10.0;
        bad.island.hover_width = 1e6;
        let z = Sizes::new(&bad);
        assert_eq!(z.island.idle.width, 24.0);
        assert_eq!(z.island.idle.height, 8.0);
        assert_eq!(z.island.idle.radius, 4.0);
        assert_eq!(
            (z.notch.open.width, z.notch.open.below),
            (760.0, OPEN_BODY_MIN)
        );
        let (w, h) = z.window(BAR);
        assert!(w < 900.0 && h < 450.0, "{w}x{h}");
    }

    #[test]
    fn every_state_fits_the_window_with_overshoot() {
        for style in STYLES {
            let s = sizes(style);
            let (w, h) = s.window(BAR);
            let cx = w / 2.0;
            for m in Mode::ALL {
                let o = s.target(m, true, BAR).grown(1.0).resolve(cx);
                assert!(o.left >= 0.0 && o.right <= w, "{style:?} {m:?}");
                assert!(o.top + o.height * 1.05 <= h, "{style:?} {m:?}");
            }
        }
    }

    #[test]
    fn outline_is_closed_and_inside_bounds() {
        for style in [PillStyle::Notch, PillStyle::Island] {
            let a = sizes(style);
            for m in Mode::ALL {
                let s = a.target(m, false, BAR);
                let (p, split) = s.outline(CX);
                assert!(split >= 4 && split < p.len(), "{m:?}");
                let (l, t, r, b) = bounds(&p);
                assert!((r - l - s.width.max(2.0)).abs() < 0.01, "{m:?}");
                assert!(
                    (t - s.top).abs() < 0.01 && (b - t - s.height).abs() < 0.01,
                    "{m:?}"
                );
            }
        }
        // Notch: titik teratas selebar seluruh bentuk (telinga), badannya lebih sempit.
        let (p, _) = sizes(PillStyle::Notch)
            .target(Mode::Open, false, BAR)
            .outline(CX);
        let top: Vec<_> = p.iter().filter(|q| q.1.abs() < 1e-3).collect();
        let at = |x: f32| top.iter().any(|q| (q.0 - x).abs() < 1e-3);
        assert!(at(CX - 169.0) && at(CX + 169.0));
        assert!(p.iter().any(|q| q.0 == CX - 150.0 && q.1 > 19.0));
    }

    /// Notch tertutup → terbuka → tertutup dengan pegas sungguhan: kontinu, tanpa celah di atas.
    #[test]
    fn notch_opens_and_closes_without_gap() {
        let a = sizes(PillStyle::Notch);
        let (idle, open) = (
            a.target(Mode::Idle, false, BAR),
            a.target(Mode::Open, false, BAR),
        );
        let mut m = Morph::at(idle);
        m.retarget(open);
        let mut last = area(&m.now().outline(CX).0);
        let (mut frames, mut overshoot) = (0, false);
        while m.step(16.0, (0.50, 0.64)) {
            let s = m.now();
            assert!(s.top == 0.0, "celah di atas notch");
            let now = area(&s.outline(CX).0);
            assert!((now - last).abs() < 6000.0, "lompatan");
            overshoot |= s.width > open.width + 1.0;
            last = now;
            frames += 1;
            assert!(frames < 300);
        }
        assert!(overshoot, "membuka harus memantul");
        assert_eq!(m.now(), open);

        // Disela di tengah jalan: berbalik tanpa lompatan.
        m.retarget(idle);
        for _ in 0..5 {
            m.step(16.0, (0.42, 0.86));
        }
        let mid = m.now();
        m.retarget(open);
        m.step(16.0, (0.50, 0.64));
        assert!((m.now().width - mid.width).abs() < 20.0);
        while m.step(16.0, (0.42, 0.86)) {}
        assert_eq!(m.now(), open);
    }

    /// Lintasan pegas sungguhan: setiap peralihan (kedua gaya, dt 1/180 dan 1/60 dtk). Mengembalikan
    /// (top terbesar, top terkecil) yang teramati selama bentuk menempel (target top 0).
    fn sweep(style: PillStyle, from: (Mode, bool), to: (Mode, bool), dt: f32) -> (f32, f32) {
        use crate::pill::state::motion;
        let a = sizes(style);
        let mut m = Morph::at(a.target(from.0, from.1, BAR));
        let goal = a.target(to.0, to.1, BAR);
        m.retarget(goal);
        let params = motion(from.0, to.0, false);
        let (mut hi, mut lo) = (f32::MIN, f32::MAX);
        for _ in 0..4000 {
            let s = m.now();
            hi = hi.max(s.top);
            lo = lo.min(s.top);
            let top_y = bounds(&s.outline(CX).0).1;
            if s.top == 0.0 {
                assert!(
                    top_y.abs() < 1e-3,
                    "tepi atas outline lepas dari y=0: {top_y}"
                );
            }
            if !m.step(dt * 1000.0, params) {
                break;
            }
        }
        (hi, lo)
    }

    /// Notch menempel di tepi layar: tidak boleh ada celah (top > 0) di seluruh lintasan, juga saat
    /// meluncur masuk dari keadaan Hidden atau dari seed startup.
    #[test]
    fn notch_never_leaves_the_screen_edge() {
        let modes = [
            Mode::Hidden,
            Mode::Idle,
            Mode::Notice,
            Mode::Open,
            Mode::Media,
        ];
        let mut worst = 0.0f32;
        for dt in [1.0 / 180.0, 1.0 / 60.0] {
            for &from in &modes {
                for &to in &modes {
                    for (fh, th) in [(false, false), (false, true), (true, false)] {
                        let (hi, _) = sweep(PillStyle::Notch, (from, fh), (to, th), dt);
                        if to != Mode::Hidden {
                            worst = worst.max(hi);
                        }
                    }
                }
            }
        }
        assert!(worst <= 0.0, "celah maksimum di atas notch: {worst} px");
    }

    /// Island melayang boleh memantul tetapi tidak pernah menembus tepi atas layar.
    #[test]
    fn island_bounce_stays_on_screen() {
        for dt in [1.0 / 180.0, 1.0 / 60.0] {
            let (_, lo) = sweep(
                PillStyle::Island,
                (Mode::Idle, false),
                (Mode::Open, false),
                dt,
            );
            assert!(lo >= 0.0, "island menembus layar: {lo}");
            let (_, lo) = sweep(
                PillStyle::Island,
                (Mode::Open, false),
                (Mode::Idle, false),
                dt,
            );
            assert!(lo >= 0.0, "island menembus layar: {lo}");
        }
    }

    /// Hidden lalu kembali ke mode lain: target baru tercapai penuh (tidak tersangkut di atas layar).
    #[test]
    fn leaving_hidden_reaches_visible_target() {
        for style in [PillStyle::Notch, PillStyle::Island] {
            let a = sizes(style);
            let mut m = Morph::at(a.target(Mode::Hidden, false, BAR));
            let idle = a.target(Mode::Idle, false, BAR);
            m.retarget(idle);
            while m.step(16.0, (0.36, 0.72)) {}
            assert!(m.now().alpha > 0.99 && m.now().top + m.now().height > 0.0);
        }
    }

    #[test]
    fn hidden_slides_up_and_fades() {
        for style in [PillStyle::Notch, PillStyle::Island] {
            let a = sizes(style);
            let mut m = Morph::at(a.target(Mode::Idle, false, BAR));
            m.retarget(a.target(Mode::Hidden, false, BAR));
            m.step(60.0, (0.36, 0.72));
            assert!(m.now().alpha < 1.0);
            while m.step(16.0, (0.36, 0.72)) {}
            assert!(m.now().top + m.now().height <= 0.0 && m.now().alpha == 0.0);
        }
    }

    #[test]
    fn areas() {
        let n = sizes(PillStyle::Notch);
        let open = n.area(Mode::Open, BAR, CX);
        assert_eq!(
            (open.x, open.y, open.w, open.h),
            (CX - 150.0, 24.0, 300.0, 122.0)
        );
        let idle = n.area(Mode::Idle, BAR, CX);
        assert_eq!((idle.y, idle.w, idle.h), (0.0, 172.0, 24.0));
        let i = sizes(PillStyle::Island);
        let idle = i.area(Mode::Idle, BAR, CX);
        assert_eq!((idle.y, idle.w, idle.h), (1.0, 112.0, 22.0));
        let open = i.area(Mode::Open, BAR, CX);
        assert_eq!((open.y, open.w, open.h), (1.0, 300.0, 150.0));
    }

    #[test]
    fn bar_reserves_the_closed_width() {
        assert_eq!(sizes(PillStyle::Notch).closed_width(), 226.0);
        assert_eq!(sizes(PillStyle::Island).closed_width(), 182.0);
        assert_eq!(sizes(PillStyle::Notification).closed_width(), 182.0);
    }

    #[test]
    fn grown_contains_the_shape() {
        for style in [PillStyle::Notch, PillStyle::Island] {
            let a = sizes(style);
            for m in Mode::ALL {
                let s = a.target(m, false, BAR);
                let (inner, outer) = (area(&s.outline(CX).0), area(&s.grown(1.0).outline(CX).0));
                assert!(outer > inner, "{m:?}");
            }
        }
    }
}
