//! Gambar pill. Piksel logis di dalam jendela pill; bentuknya dari `shape`, isinya per keadaan.

use std::sync::Arc;

use windows::core::{w, Interface, Result, HSTRING};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1BitmapBrush, ID2D1DeviceContext, ID2D1Factory, ID2D1PathGeometry, ID2D1RenderTarget,
    ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_PROPERTIES,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows_numerics::{Matrix3x2, Vector2};

use super::media::{format_time, Repeat, Track, ART};
use super::notices::Notice;
use super::shape::{Area, Shape};
use super::state::Mode;
use crate::bar::battery::Status;
use crate::bar::privacy::Privacy;
use crate::config::{Rgb, Text};
use crate::render::{color, font_family};

const ICON_VOLUME: &str = "\u{E767}";
const ICON_MUTE: &str = "\u{E74F}";
const ICON_BRIGHTNESS: &str = "\u{E706}";
const ICON_CAPS: &str = "\u{E752}";
const ICON_CHECK: &str = "\u{E73E}";
const ICON_SHUFFLE: &str = "\u{E8B1}";
const ICON_REPEAT: &str = "\u{E8EE}";
const ICON_REPEAT_ONE: &str = "\u{E8ED}";
const ICON_PREVIOUS: &str = "\u{E892}";
const ICON_PLAY: &str = "\u{E768}";
const ICON_PAUSE: &str = "\u{E769}";
const ICON_NEXT: &str = "\u{E893}";
const ICON_BELL: &str = "\u{EA8F}";
const ICON_MUSIC: &str = "\u{E8D6}";
const WHITE: Rgb = Rgb(255, 255, 255);
const GREEN: Rgb = Rgb(0x30, 0xD1, 0x58);
const RED: Rgb = Rgb(0xFF, 0x45, 0x3A);
/// Tinggi blok isi panel terbuka; diletakkan di tengah area (notch: 106, pulau: 134).
const OPEN_BLOCK: f32 = 100.0;

/// Titik yang bisa diklik di panel terbuka.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    Shuffle,
    Previous,
    PlayPause,
    Next,
    Repeat,
    Output,
    Seek,
    Slider,
}

pub struct Fonts {
    title: IDWriteTextFormat,
    body: IDWriteTextFormat,
    small: IDWriteTextFormat,
    small_right: IDWriteTextFormat,
    right: IDWriteTextFormat,
    icon: IDWriteTextFormat,
    icon_big: IDWriteTextFormat,
    large: IDWriteTextFormat,
    color: Rgb,
}

impl Fonts {
    pub fn new(text: &Text) -> Result<Self> {
        // SAFETY: factory DirectWrite bersama; string hidup selama panggilan.
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let format = |family: &HSTRING,
                          weight: DWRITE_FONT_WEIGHT,
                          size: f32,
                          align: DWRITE_TEXT_ALIGNMENT| {
                let f = factory.CreateTextFormat(
                    family,
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!(""),
                )?;
                f.SetTextAlignment(align)?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                let ellipsis = factory.CreateEllipsisTrimmingSign(&f)?;
                let trimming = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    ..Default::default()
                };
                f.SetTrimming(&trimming, &ellipsis)?;
                Ok::<_, windows::core::Error>(f)
            };
            let family = font_family(&factory, &text.font, "Segoe UI");
            let icons = font_family(&factory, "Segoe Fluent Icons", "Segoe MDL2 Assets");
            let (normal, semi) = (DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD);
            let leading = DWRITE_TEXT_ALIGNMENT_LEADING;
            let trailing = DWRITE_TEXT_ALIGNMENT_TRAILING;
            let center = DWRITE_TEXT_ALIGNMENT_CENTER;
            Ok(Self {
                title: format(&family, semi, 12.5, leading)?,
                body: format(&family, normal, 11.5, leading)?,
                small: format(&family, normal, 10.5, leading)?,
                small_right: format(&family, normal, 10.5, trailing)?,
                right: format(&family, normal, 12.0, trailing)?,
                icon: format(&icons, normal, 13.0, center)?,
                icon_big: format(&icons, normal, 17.0, center)?,
                large: format(&family, semi, 30.0, leading)?,
                // Isi pill selalu putih di atas hitam, apa pun warna teks bar.
                color: WHITE,
            })
        }
    }
}

/// Isi satu keadaan dalam peralihan (lama atau baru).
#[derive(Clone, Copy)]
pub struct Layer {
    pub mode: Mode,
    pub area: Area,
    pub alpha: f32,
    pub scale: f32,
}

pub struct Scene<'a> {
    pub shape: Shape,
    /// Tengah jendela.
    pub cx: f32,
    pub fill: Rgb,
    pub opacity: f32,
    pub rim: f32,
    pub layers: [Layer; 2],
    pub track: Option<&'a Track>,
    pub notice: &'a Notice,
    /// (tingkat, bisu)
    pub volume: (f32, bool),
    pub battery: Option<Status>,
    /// Kecerahan layar 0..1 untuk HUD kecerahan.
    pub brightness: f32,
    /// Status Caps Lock untuk HUD Caps Lock.
    pub caps_on: bool,
    /// Titik privasi kamera/mikrofon.
    pub privacy: Privacy,
    /// Posisi lagu (ms) untuk seek bar (hasil interpolasi atau seretan).
    pub position_ms: u64,
    /// Kursor sedang menyorot atau menyeret seek bar (track menebal 3 -> 5 pt).
    pub seek_hot: bool,
    /// Tinggi batang equalizer 0..1.
    pub bars: [f32; 4],
    pub tint: Rgb,
    /// (jam, tanggal) untuk panel tanpa musik.
    pub clock: &'a (String, String),
}

/// Sampul album sebagai brush, dibuat sekali per lagu.
#[derive(Default)]
pub struct Cache {
    art: Option<(usize, ID2D1BitmapBrush)>,
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

fn round(r: D2D_RECT_F, radius: f32) -> D2D1_ROUNDED_RECT {
    let radius = radius
        .min((r.bottom - r.top) / 2.0)
        .min((r.right - r.left) / 2.0)
        .max(0.0);
    D2D1_ROUNDED_RECT {
        rect: r,
        radiusX: radius,
        radiusY: radius,
    }
}

/// Garis patah (atau poligon tertutup) dari titik-titik `shape::outline`.
fn polyline(
    factory: &ID2D1Factory,
    points: &[(f32, f32)],
    closed: bool,
) -> Result<ID2D1PathGeometry> {
    let v: Vec<Vector2> = points
        .iter()
        .map(|&(x, y)| Vector2 { X: x, Y: y })
        .collect();
    // SAFETY: sink ditutup sebelum geometri dipakai.
    unsafe {
        let geometry = factory.CreatePathGeometry()?;
        let sink = geometry.Open()?;
        if let Some((first, rest)) = v.split_first() {
            let (begin, end) = if closed {
                (D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED)
            } else {
                (D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN)
            };
            sink.BeginFigure(*first, begin);
            sink.AddLines(rest);
            sink.EndFigure(end);
        }
        sink.Close()?;
        Ok(geometry)
    }
}

struct Painter<'a> {
    dc: &'a ID2D1DeviceContext,
    brush: &'a ID2D1SolidColorBrush,
    fonts: &'a Fonts,
    fade: f32,
}

impl Painter<'_> {
    fn ink(&self, c: Rgb, alpha: f32) {
        // SAFETY: brush milik dc ini.
        unsafe { self.brush.SetColor(&color(c, alpha * self.fade)) }
    }

    fn text(&self, s: &str, format: &IDWriteTextFormat, r: D2D_RECT_F, alpha: f32) {
        self.text_color(s, format, r, self.fonts.color, alpha);
    }

    fn text_color(&self, s: &str, format: &IDWriteTextFormat, r: D2D_RECT_F, c: Rgb, alpha: f32) {
        self.ink(c, alpha);
        let wide: Vec<u16> = s.encode_utf16().collect();
        // SAFETY: di antara BeginDraw dan EndDraw.
        unsafe {
            self.dc.DrawText(
                &wide,
                format,
                &r,
                self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            )
        }
    }

    fn dot(&self, cx: f32, cy: f32, r: f32, c: Rgb, alpha: f32) {
        self.fill(rect(cx - r, cy - r, r * 2.0, r * 2.0), r, c, alpha);
    }

    fn fill(&self, r: D2D_RECT_F, radius: f32, c: Rgb, alpha: f32) {
        self.ink(c, alpha);
        // SAFETY: seperti di atas.
        unsafe { self.dc.FillRoundedRectangle(&round(r, radius), self.brush) }
    }

    /// Sampul album bersudut bulat, atau kotak bernot kalau tidak ada.
    fn art(&self, cache: &mut Cache, track: Option<&Track>, r: D2D_RECT_F, radius: f32) {
        if let Some(pixels) = track.and_then(|t| t.art.as_ref()) {
            let key = Arc::as_ptr(pixels) as usize;
            if cache.art.as_ref().map(|c| c.0) != Some(key) {
                cache.art = art_brush(self.dc, pixels).ok().map(|b| (key, b));
            }
            if let Some((_, brush)) = &cache.art {
                let s = (r.right - r.left) / ART as f32;
                // SAFETY: brush dibuat dari perangkat yang sama dengan dc.
                unsafe {
                    brush.SetTransform(&Matrix3x2 {
                        M11: s,
                        M12: 0.0,
                        M21: 0.0,
                        M22: s,
                        M31: r.left,
                        M32: r.top,
                    });
                    brush.SetOpacity(self.fade);
                    self.dc.FillRoundedRectangle(&round(r, radius), brush);
                }
                return;
            }
        }
        self.fill(r, radius, self.fonts.color, 0.14);
        self.text(ICON_MUSIC, &self.fonts.icon, r, 0.8);
    }

    fn slider(&self, r: D2D_RECT_F, level: f32) {
        self.slider_tinted(r, level, self.fonts.color);
    }

    fn slider_tinted(&self, r: D2D_RECT_F, level: f32, fill: Rgb) {
        let radius = ((r.bottom - r.top) / 2.0).max(1.0);
        self.fill(r, radius, self.fonts.color, 0.22);
        let filled = (r.right - r.left) * level.clamp(0.0, 1.0);
        if filled > 0.0 {
            let done = D2D_RECT_F {
                right: r.left + filled,
                ..r
            };
            self.fill(done, radius, fill, 1.0);
        }
    }

    fn equalizer(&self, x: f32, middle: f32, height: f32, bars: [f32; 4], tint: Rgb) {
        for (i, level) in bars.into_iter().enumerate() {
            let h = (height * level).max(2.5);
            let r = rect(x + i as f32 * 4.0, middle - h / 2.0, 2.5, h);
            self.fill(r, 1.25, tint, 1.0);
        }
    }

    /// Ikon baterai 22×11 dengan isi sesuai persen.
    fn battery(&self, x: f32, y: f32, s: Status) {
        let tint = if s.charging {
            GREEN
        } else if s.percent <= 20 && !s.plugged {
            RED
        } else {
            self.fonts.color
        };
        self.ink(self.fonts.color, 0.45);
        // SAFETY: di antara BeginDraw dan EndDraw.
        unsafe {
            self.dc.DrawRoundedRectangle(
                &round(rect(x + 0.5, y + 0.5, 20.0, 10.0), 3.0),
                self.brush,
                1.0,
                None,
            );
        }
        self.fill(
            rect(x + 21.5, y + 3.5, 1.5, 4.0),
            0.75,
            self.fonts.color,
            0.45,
        );
        let level = s.percent.min(100) as f32 / 100.0;
        self.fill(
            rect(x + 2.0, y + 2.0, (17.0 * level).max(1.5), 7.0),
            1.5,
            tint,
            1.0,
        );
    }
}

fn art_brush(dc: &ID2D1DeviceContext, pixels: &[u8]) -> Result<ID2D1BitmapBrush> {
    let properties = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    let size = D2D_SIZE_U {
        width: ART,
        height: ART,
    };
    // SAFETY: buffer seukuran ART×ART×4.
    unsafe {
        let target = dc.cast::<ID2D1RenderTarget>()?;
        let bitmap =
            target.CreateBitmap(size, Some(pixels.as_ptr().cast()), ART * 4, &properties)?;
        target.CreateBitmapBrush(&bitmap, None, None)
    }
}

/// Menggambar bentuk dan isinya; mengembalikan area yang bisa diklik di panel terbuka.
pub fn paint(
    dc: &ID2D1DeviceContext,
    fonts: &Fonts,
    scene: &Scene,
    cache: &mut Cache,
) -> Result<Vec<(Hit, D2D_RECT_F)>> {
    let mut hits = Vec::new();
    let s = scene.shape;
    if s.alpha <= 0.004 || s.width < 1.0 || s.height < 1.0 {
        return Ok(hits);
    }
    // SAFETY: di antara BeginDraw dan EndDraw; Push/PopAxisAlignedClip berpasangan.
    unsafe {
        let factory = dc.GetFactory()?;
        let (outline, _) = s.outline(scene.cx);
        let brush = dc.CreateSolidColorBrush(&color(scene.fill, scene.opacity * s.alpha), None)?;
        dc.FillGeometry(&polyline(&factory, &outline, true)?, &brush, None);

        // Garis tepi di sisi dan bawah; di sudut atas dan tepi atas hanya pada pulau,
        // jadi notch yang menempel layar tidak punya garis atas.
        if scene.rim > 0.0 {
            let (rim, split) = s.grown(-0.5).outline(scene.cx);
            brush.SetColor(&color(WHITE, scene.rim * s.alpha));
            dc.DrawGeometry(
                &polyline(&factory, &rim[..split], false)?,
                &brush,
                1.0,
                None,
            );
            let cap = if s.ear > 0.0 {
                0.0
            } else {
                (s.radius / 3.0).clamp(0.0, 1.0)
            };
            if cap > 0.0 {
                let mut top = rim[split - 1..].to_vec();
                top.push(rim[0]);
                brush.SetColor(&color(WHITE, scene.rim * s.alpha * cap));
                dc.DrawGeometry(&polyline(&factory, &top, false)?, &brush, 1.0, None);
            }
        }

        // Isi tidak boleh keluar dari badan yang sedang berubah ukuran.
        let o = s.resolve(scene.cx);
        let (l, r) = o.body();
        dc.PushAxisAlignedClip(
            &rect(l, o.top, r - l, o.height),
            D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
        );
        let mut base = Matrix3x2::default();
        dc.GetTransform(&mut base);
        for layer in &scene.layers {
            let fade = layer.alpha * s.alpha;
            if fade <= 0.004 {
                continue;
            }
            let a = layer.area;
            let centre = Vector2 {
                X: a.x + a.w / 2.0,
                Y: a.y + a.h / 2.0,
            };
            dc.SetTransform(&(Matrix3x2::scale_around(layer.scale, layer.scale, centre) * base));
            let p = Painter {
                dc,
                brush: &brush,
                fonts,
                fade,
            };
            let found = content(&p, cache, scene, layer.mode, a);
            if layer.mode == Mode::Open {
                hits = found;
            }
        }
        dc.SetTransform(&base);
        dc.PopAxisAlignedClip();
    }
    Ok(hits)
}

fn content(
    p: &Painter,
    cache: &mut Cache,
    s: &Scene,
    mode: Mode,
    a: Area,
) -> Vec<(Hit, D2D_RECT_F)> {
    let mut hits = Vec::new();
    let fonts = p.fonts;
    let middle = a.y + a.h / 2.0;
    let (level, muted) = s.volume;
    let speaker = if muted { ICON_MUTE } else { ICON_VOLUME };
    let shown = if muted { 0.0 } else { level };
    // Ruang kanan 16 pt saat titik privasi menyala pada keadaan tertutup.
    let priv_pad = if s.privacy != Privacy::None && mode.closed() {
        16.0
    } else {
        0.0
    };
    let cw = (a.w - priv_pad).max(0.0);
    match mode {
        Mode::Hidden => {}
        Mode::Idle => {}
        Mode::Media => {
            p.art(
                cache,
                s.track,
                rect(a.x + 8.0, middle - 8.0, 16.0, 16.0),
                4.0,
            );
            p.equalizer(a.x + cw - 22.5, middle, 12.0, s.bars, s.tint);
        }
        Mode::Volume => {
            p.text(speaker, &fonts.icon, rect(a.x + 10.0, a.y, 18.0, a.h), 1.0);
            p.slider(rect(a.x + 36.0, middle - 3.0, cw - 50.0, 6.0), shown);
        }
        Mode::Battery => {
            if let Some(b) = s.battery {
                p.battery(a.x + 12.0, middle - 5.5, b);
                p.text(
                    battery_label(b),
                    &fonts.body,
                    rect(a.x + 42.0, a.y, (cw - 96.0).max(0.0), a.h),
                    0.85,
                );
                let percent = format!("{}%", b.percent);
                p.text(
                    &percent,
                    &fonts.right,
                    rect(a.x + cw - 62.0, a.y, 50.0, a.h),
                    1.0,
                );
            }
        }
        Mode::Brightness => {
            p.text(
                ICON_BRIGHTNESS,
                &fonts.icon,
                rect(a.x + 10.0, a.y, 18.0, a.h),
                1.0,
            );
            p.slider(
                rect(a.x + 36.0, middle - 3.0, (cw - 50.0).max(0.0), 6.0),
                s.brightness,
            );
        }
        Mode::CapsLock => {
            p.text(
                ICON_CAPS,
                &fonts.icon,
                rect(a.x + 12.0, a.y, 18.0, a.h),
                0.9,
            );
            p.text(
                "Caps Lock",
                &fonts.body,
                rect(a.x + 36.0, a.y, (cw - 82.0).max(0.0), a.h),
                0.9,
            );
            let (tag, col, alpha) = if s.caps_on {
                ("ON", GREEN, 1.0)
            } else {
                ("OFF", WHITE, 0.55)
            };
            p.text_color(
                tag,
                &fonts.right,
                rect(a.x + cw - 46.0, a.y, 34.0, a.h),
                col,
                alpha,
            );
        }
        Mode::Copied => {
            let cx = a.x + cw / 2.0;
            p.text_color(
                ICON_CHECK,
                &fonts.icon,
                rect(cx - 40.0, a.y, 18.0, a.h),
                GREEN,
                1.0,
            );
            p.text(
                "Copied",
                &fonts.title,
                rect(cx - 18.0, a.y, 64.0, a.h),
                0.95,
            );
        }
        Mode::Notice => {
            let y = a.y + ((a.h - 54.0) / 2.0).max(0.0);
            let icon = rect(a.x + 12.0, y + 11.0, 32.0, 32.0);
            p.fill(icon, 16.0, fonts.color, 0.14);
            p.text(ICON_BELL, &fonts.icon, icon, 1.0);
            let w = a.w - 66.0;
            p.text(
                &s.notice.title,
                &fonts.title,
                rect(a.x + 54.0, y + 9.0, w, 18.0),
                1.0,
            );
            p.text(
                &s.notice.body,
                &fonts.body,
                rect(a.x + 54.0, y + 27.0, w, 18.0),
                0.65,
            );
        }
        Mode::Open => {
            let (x, w) = (a.x, a.w);
            let y = a.y + ((a.h - OPEN_BLOCK) / 2.0).max(0.0);
            match s.track {
                Some(track) => {
                    // Baris atas: sampul 40x40, judul, artis, equalizer.
                    p.art(cache, Some(track), rect(x + 14.0, y + 4.0, 40.0, 40.0), 9.0);
                    let text_w = w - 64.0 - 38.0;
                    p.text(
                        &track.title,
                        &fonts.title,
                        rect(x + 64.0, y + 6.0, text_w, 18.0),
                        1.0,
                    );
                    p.text(
                        &track.artist,
                        &fonts.body,
                        rect(x + 64.0, y + 24.0, text_w, 16.0),
                        0.65,
                    );
                    if track.playing {
                        p.equalizer(x + w - 29.5, y + 24.0, 14.0, s.bars, s.tint);
                    }

                    // Baris seek di y+54 (spesifikasi 4.5): elapsed kiri, -remaining kanan (warna sampul),
                    // track 3 pt (5 pt saat disorot/diseret), area klik 14 pt.
                    let seek_cy = y + 54.0;
                    let dur = track.duration_ms;
                    let pos = s.position_ms.min(dur);
                    let elapsed = format_time(pos);
                    let remaining = format!("-{}", format_time(dur.saturating_sub(pos)));
                    p.text(
                        &elapsed,
                        &fonts.small,
                        rect(x + 14.0, seek_cy - 7.0, 36.0, 14.0),
                        0.60,
                    );
                    p.text_color(
                        &remaining,
                        &fonts.small_right,
                        rect(x + w - 52.0, seek_cy - 7.0, 38.0, 14.0),
                        s.tint,
                        0.85,
                    );
                    let thick = if s.seek_hot && track.can_seek {
                        5.0
                    } else {
                        3.0
                    };
                    let track_r = rect(x + 52.0, seek_cy - thick / 2.0, w - 104.0, thick);
                    let ratio = if dur > 0 {
                        pos as f32 / dur as f32
                    } else {
                        0.0
                    };
                    p.slider_tinted(track_r, ratio, s.tint);
                    if track.can_seek {
                        hits.push((Hit::Seek, rect(x + 52.0, seek_cy - 7.0, w - 104.0, 14.0)));
                    }

                    // Baris transport di y+82 (spesifikasi 4.5).
                    let ty = y + 82.0;
                    let play = if track.playing { ICON_PAUSE } else { ICON_PLAY };
                    let rep_icon = if track.repeat == Repeat::Track {
                        ICON_REPEAT_ONE
                    } else {
                        ICON_REPEAT
                    };
                    let show_sr = track.can_shuffle || track.can_repeat;
                    let cx = x + w / 2.0;
                    let draw_btn = |hits: &mut Vec<(Hit, D2D_RECT_F)>,
                                    hit: Hit,
                                    icon: &str,
                                    dx: f32,
                                    big: bool,
                                    enabled: bool,
                                    active: bool| {
                        let sz = if big { 32.0 } else { 28.0 };
                        let r = rect(cx + dx - sz / 2.0, ty - sz / 2.0, sz, sz);
                        let (col, alpha) = if !enabled {
                            (WHITE, 0.25)
                        } else if active {
                            (s.tint, 1.0)
                        } else if big {
                            (WHITE, 1.0)
                        } else {
                            (WHITE, 0.85)
                        };
                        let fmt = if big { &fonts.icon_big } else { &fonts.icon };
                        p.text_color(icon, fmt, r, col, alpha);
                        if active && enabled {
                            p.dot(cx + dx, ty + 11.5, 1.5, s.tint, 1.0);
                        }
                        if enabled {
                            hits.push((hit, r));
                        }
                    };
                    if show_sr {
                        draw_btn(
                            &mut hits,
                            Hit::Shuffle,
                            ICON_SHUFFLE,
                            -84.0,
                            false,
                            track.can_shuffle,
                            track.shuffle,
                        );
                        draw_btn(
                            &mut hits,
                            Hit::Previous,
                            ICON_PREVIOUS,
                            -42.0,
                            false,
                            true,
                            false,
                        );
                        draw_btn(&mut hits, Hit::PlayPause, play, 0.0, true, true, false);
                        draw_btn(&mut hits, Hit::Next, ICON_NEXT, 42.0, false, true, false);
                        draw_btn(
                            &mut hits,
                            Hit::Repeat,
                            rep_icon,
                            84.0,
                            false,
                            track.can_repeat,
                            track.repeat != Repeat::None,
                        );
                        draw_btn(
                            &mut hits,
                            Hit::Output,
                            ICON_VOLUME,
                            122.0,
                            false,
                            true,
                            false,
                        );
                    } else {
                        draw_btn(
                            &mut hits,
                            Hit::Previous,
                            ICON_PREVIOUS,
                            -50.0,
                            false,
                            true,
                            false,
                        );
                        draw_btn(&mut hits, Hit::PlayPause, play, 0.0, true, true, false);
                        draw_btn(&mut hits, Hit::Next, ICON_NEXT, 50.0, false, true, false);
                        draw_btn(
                            &mut hits,
                            Hit::Output,
                            ICON_VOLUME,
                            100.0,
                            false,
                            true,
                            false,
                        );
                    }
                }
                None => {
                    // Tanpa musik: jam, tanggal, baterai, slider volume.
                    let (time, date) = s.clock;
                    p.text(time, &fonts.large, rect(x + 16.0, y, w * 0.6, 42.0), 1.0);
                    p.text(
                        date,
                        &fonts.body,
                        rect(x + 17.0, y + 40.0, w * 0.6, 18.0),
                        0.65,
                    );
                    if let Some(b) = s.battery {
                        let right = x + w - 16.0;
                        p.battery(right - 23.0, y + 15.5, b);
                        let percent = format!("{}%", b.percent);
                        p.text(
                            &percent,
                            &fonts.right,
                            rect(right - 90.0, y + 9.0, 60.0, 24.0),
                            1.0,
                        );
                        p.text(
                            battery_label(b),
                            &fonts.right,
                            rect(right - 150.0, y + 31.0, 150.0, 18.0),
                            0.65,
                        );
                    }
                    p.text(
                        speaker,
                        &fonts.icon,
                        rect(x + 16.0, y + 80.0, 18.0, 18.0),
                        0.8,
                    );
                    let bar = rect(x + 44.0, y + 86.0, w - 60.0, 6.0);
                    p.slider(bar, shown);
                    hits.push((Hit::Slider, bar));
                }
            }
        }
    }
    // Titik privasi di tepi kanan pill saat kamera/mikrofon dipakai.
    if let Some(col) = s.privacy.color() {
        if mode.closed() {
            p.dot(a.x + a.w - 11.0, middle, 3.0, col, 1.0);
        }
    }
    hits
}

fn battery_label(b: Status) -> &'static str {
    if b.charging {
        "Mengisi daya"
    } else if b.plugged {
        "Tersambung"
    } else if b.percent <= 20 {
        "Baterai lemah"
    } else {
        "Memakai baterai"
    }
}
