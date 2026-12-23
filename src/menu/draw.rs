//! Gambar menu: bayangan (permukaan sendiri, digambar sekali per ukuran) dan kartu (lapisan warna,
//! baris, sorotan, tepi). Piksel logis; jendela = kartu + `margin` di setiap sisi.

use windows::core::{w, Interface, Result, HSTRING};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_COLOR_F, D2D1_COMPOSITE_MODE_SOURCE_OVER, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN,
    D2D1_GRADIENT_STOP, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1Shadow, ID2D1DeviceContext, ID2D1Image, ID2D1RenderTarget, ID2D1SolidColorBrush,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_CAP_STYLE_ROUND, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_INTERPOLATION_MODE_LINEAR,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_LINE_JOIN_ROUND, D2D1_PRIMITIVE_BLEND_COPY,
    D2D1_PRIMITIVE_BLEND_SOURCE_OVER, D2D1_PROPERTY_TYPE_FLOAT, D2D1_PROPERTY_TYPE_VECTOR4,
    D2D1_ROUNDED_RECT, D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION, D2D1_SHADOW_PROP_COLOR,
    D2D1_STROKE_STYLE_PROPERTIES,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS,
    DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows_numerics::{Matrix3x2, Vector2};

use super::model::{Font, Kind, Layout, Menu, Metrics};
use crate::config::Rgb;
use crate::render::{color, font_family};
use crate::theme::{GlassMaterial, MenuLook};

const ICON_CHECK: &str = "\u{E73E}";

pub struct Fonts {
    factory: IDWriteFactory,
    row: IDWriteTextFormat,
    right: IDWriteTextFormat,
    header: IDWriteTextFormat,
    icon: IDWriteTextFormat,
}

impl Fonts {
    pub fn new(family: &str, m: &Metrics) -> Result<Self> {
        // SAFETY: factory DirectWrite bersama; string hidup selama panggilan.
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let text = font_family(&factory, family, "Segoe UI");
            let icons = font_family(&factory, "Segoe Fluent Icons", "Segoe MDL2 Assets");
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
            let size = m.font.clamp(8.0, 24.0);
            let normal = DWRITE_FONT_WEIGHT_NORMAL;
            Ok(Self {
                row: format(&text, normal, size, DWRITE_TEXT_ALIGNMENT_LEADING)?,
                right: format(&text, normal, size, DWRITE_TEXT_ALIGNMENT_TRAILING)?,
                header: format(
                    &text,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    m.header_font,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?,
                icon: format(&icons, normal, size - 2.0, DWRITE_TEXT_ALIGNMENT_CENTER)?,
                factory,
            })
        }
    }

    /// Lebar teks satu baris, dibulatkan ke atas.
    pub fn measure(&self, text: &str, font: Font) -> f32 {
        let format = match font {
            Font::Row => &self.row,
            Font::Header => &self.header,
        };
        let wide: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: buffer hidup selama panggilan.
        unsafe {
            let mut metrics = DWRITE_TEXT_METRICS::default();
            self.factory
                .CreateTextLayout(&wide, format, f32::MAX, f32::MAX)
                .and_then(|l| l.GetMetrics(&mut metrics))
                .map(|_| metrics.widthIncludingTrailingWhitespace.ceil())
                .unwrap_or(0.0)
        }
    }
}

/// Satu kartu menu yang akan digambar.
pub struct Card<'a> {
    pub menu: &'a Menu,
    pub layout: &'a Layout,
    pub hover: Option<usize>,
    /// Isi yang tergulir ke atas (lihat `Layout::offsets`).
    pub offset: f32,
    /// Tinggi kartu yang terlihat.
    pub view: f32,
    pub look: &'a MenuLook,
    pub metrics: &'a Metrics,
    pub scale: f32,
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

fn rounded(r: D2D_RECT_F, radius: f32) -> D2D1_ROUNDED_RECT {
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

fn point(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

fn paint(c: (Rgb, f32)) -> D2D1_COLOR_F {
    color(c.0, c.1)
}

/// Bayangan lembut di sekeliling kartu (`card` = ukuran kartu, piksel logis), dipotong di bawah
/// kartu supaya tidak menggelapkan blur. `cut_above`: bagian di atas kartu juga dikosongkan
/// (menu yang menempel di bawah bar tidak membayangi bar).
pub fn shadow(
    dc: &ID2D1DeviceContext,
    card: (f32, f32),
    m: &Metrics,
    look: &MenuLook,
    cut_above: bool,
) -> Result<()> {
    shadow_raw(dc, card, m.margin, m.radius, look.shadow, cut_above)
}

/// Bayangan lembut dengan parameter langsung (dipakai menu dan panel status).
pub fn shadow_raw(
    dc: &ID2D1DeviceContext,
    card: (f32, f32),
    margin: f32,
    radius: f32,
    opacity: f32,
    cut_above: bool,
) -> Result<()> {
    if opacity <= 0.0 {
        return Ok(());
    }
    let (w, h) = card;
    let body = rounded(rect(margin, margin, w, h), radius);
    // SAFETY: di antara BeginDraw dan EndDraw; target dikembalikan sebelum keluar.
    unsafe {
        let world = {
            let mut t = Matrix3x2::default();
            dc.GetTransform(&mut t);
            t
        };
        let previous = dc.GetTarget()?;
        let list = dc.CreateCommandList()?;
        dc.SetTarget(&list);
        dc.SetTransform(&Matrix3x2::identity());
        let black = dc.CreateSolidColorBrush(&color(Rgb(0, 0, 0), 1.0), None)?;
        dc.FillRoundedRectangle(&body, &black);
        list.Close()?;
        dc.SetTarget(&previous);
        dc.SetTransform(&world);

        let effect = dc.CreateEffect(&CLSID_D2D1Shadow)?;
        effect.SetInput(0, &list.cast::<ID2D1Image>()?, true);
        let sigma = 9.0f32;
        effect.SetValue(
            D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION.0 as u32,
            D2D1_PROPERTY_TYPE_FLOAT,
            &sigma.to_le_bytes(),
        )?;
        let rgba: Vec<u8> = [0.0f32, 0.0, 0.0, opacity]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        effect.SetValue(
            D2D1_SHADOW_PROP_COLOR.0 as u32,
            D2D1_PROPERTY_TYPE_VECTOR4,
            &rgba,
        )?;
        dc.DrawImage(
            &effect.GetOutput()?,
            Some(&point(0.0, 5.0)),
            None,
            D2D1_INTERPOLATION_MODE_LINEAR,
            D2D1_COMPOSITE_MODE_SOURCE_OVER,
        );

        // Kosongkan di bawah kartu (dan di atasnya untuk menu/panel bar).
        let clear = dc.CreateSolidColorBrush(&color(Rgb(0, 0, 0), 0.0), None)?;
        dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
        dc.FillRoundedRectangle(&body, &clear);
        if cut_above {
            dc.FillRectangle(&rect(0.0, 0.0, w + 2.0 * margin, margin), &clear);
        }
        dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
    }
    Ok(())
}

struct Pen<'a> {
    dc: &'a ID2D1DeviceContext,
    brush: ID2D1SolidColorBrush,
}

impl Pen<'_> {
    fn set(&self, c: (Rgb, f32)) {
        // SAFETY: brush milik dc ini.
        unsafe { self.brush.SetColor(&paint(c)) }
    }

    fn text(&self, s: &str, format: &IDWriteTextFormat, r: D2D_RECT_F) {
        let wide: Vec<u16> = s.encode_utf16().collect();
        // SAFETY: di antara BeginDraw dan EndDraw.
        unsafe {
            self.dc.DrawText(
                &wide,
                format,
                &r,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            )
        }
    }
}

/// Kartu: lapisan warna, baris, panah gulir, tepi 1 px.
pub fn card(dc: &ID2D1DeviceContext, fonts: &Fonts, c: &Card) -> Result<()> {
    let m = c.metrics;
    let look = c.look;
    let (x0, y0) = (m.margin, m.margin);
    let w = c.layout.width;
    let snap = |v: f32| (v * c.scale).round() / c.scale;
    // SAFETY: di antara BeginDraw dan EndDraw; setiap Push dipasangkan dengan Pop.
    unsafe {
        let pen = Pen {
            dc,
            brush: dc.CreateSolidColorBrush(&paint(look.tint), None)?,
        };
        let body = rounded(rect(x0, y0, w, c.view), m.radius);
        dc.FillRoundedRectangle(&body, &pen.brush);

        let scrolls = c.layout.scrolls(c.view);
        let zone = if scrolls { m.scroll_zone } else { 0.0 };
        dc.PushAxisAlignedClip(
            &rect(x0, y0 + zone, w, c.view - 2.0 * zone),
            D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
        );
        let factory = dc.GetFactory()?;
        let caps = factory.CreateStrokeStyle(
            &D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 10.0,
                ..Default::default()
            },
            None,
        )?;
        let chevron = |cx: f32, cy: f32, dir: Dir| -> Result<()> {
            let (hw, hh) = (m.chevron_width / 2.0, m.chevron_height / 2.0);
            let pts = match dir {
                Dir::Right => [
                    point(cx - hw, cy - hh),
                    point(cx + hw, cy),
                    point(cx - hw, cy + hh),
                ],
                Dir::Up => [
                    point(cx - hh, cy + hw),
                    point(cx, cy - hw),
                    point(cx + hh, cy + hw),
                ],
                Dir::Down => [
                    point(cx - hh, cy - hw),
                    point(cx, cy + hw),
                    point(cx + hh, cy - hw),
                ],
            };
            let path = factory.CreatePathGeometry()?;
            let sink = path.Open()?;
            sink.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddLines(&pts[1..]);
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.Close()?;
            dc.DrawGeometry(&path, &pen.brush, 1.5, &caps);
            Ok(())
        };

        for (i, row) in c.menu.rows.iter().enumerate() {
            let (top, bottom) = c.layout.rows[i];
            let y = y0 + top - c.offset;
            let h = bottom - top;
            if y + h < y0 + zone || y > y0 + c.view - zone {
                continue;
            }
            match row.kind {
                Kind::Separator => {
                    pen.set(look.separator);
                    let line = snap(y + h / 2.0);
                    dc.FillRectangle(
                        &rect(
                            x0 + m.separator_inset,
                            line,
                            w - 2.0 * m.separator_inset,
                            1.0 / c.scale,
                        ),
                        &pen.brush,
                    );
                }
                Kind::Header => {
                    pen.set((look.text.0, 0.45));
                    let left = x0 + c.layout.text_x;
                    pen.text(&row.label, &fonts.header, rect(left, y, w - left + x0, h));
                }
                Kind::Item => {
                    let lit = c.hover == Some(i) && row.selectable();
                    if lit {
                        pen.set(look.highlight);
                        dc.FillRoundedRectangle(
                            &rounded(
                                rect(x0 + m.highlight_inset, y, w - 2.0 * m.highlight_inset, h),
                                m.highlight_radius,
                            ),
                            &pen.brush,
                        );
                    }
                    let ink = if lit {
                        (look.highlight_text, 1.0)
                    } else if row.enabled {
                        look.text
                    } else {
                        look.disabled
                    };
                    let soft = if lit {
                        (look.highlight_text, 0.75)
                    } else if row.enabled {
                        look.secondary
                    } else {
                        look.disabled
                    };
                    // Teks duduk 0.5 px di atas tengah.
                    let ty = y - 0.5;
                    pen.set(ink);
                    if row.checked {
                        pen.text(ICON_CHECK, &fonts.icon, rect(x0 + 6.0, ty, 16.0, h));
                    }
                    let left = x0 + c.layout.text_x;
                    let mut right = x0 + w - m.right_pad / 2.0;
                    if !row.shortcut.is_empty() {
                        let key_right = x0 + w - m.shortcut_right;
                        let key_w = fonts.measure(&row.shortcut, Font::Row);
                        pen.set(soft);
                        pen.text(
                            &row.shortcut,
                            &fonts.right,
                            rect(key_right - key_w - 2.0, ty, key_w + 2.0, h),
                        );
                        right = key_right - key_w - m.shortcut_gap / 2.0;
                    } else if row.submenu.is_some() {
                        let cx = x0 + w - m.chevron_right - m.chevron_width / 2.0;
                        chevron(cx, y + h / 2.0, Dir::Right)?;
                        right = cx - m.chevron_width - m.shortcut_gap / 2.0;
                    }
                    pen.set(ink);
                    pen.text(&row.label, &fonts.row, rect(left, ty, right - left, h));
                }
            }
        }
        dc.PopAxisAlignedClip();

        if scrolls {
            let (min, max) = c.layout.offsets(c.view, m.scroll_zone, m.pad);
            pen.set(look.text);
            let cx = x0 + w / 2.0;
            if c.offset > min + 0.5 {
                chevron(cx, y0 + zone / 2.0 + 1.0, Dir::Up)?;
            }
            if c.offset < max - 0.5 {
                chevron(cx, y0 + c.view - zone / 2.0 - 1.0, Dir::Down)?;
            }
        }

        if look.glass == GlassMaterial::Classic {
            pen.set(look.border);
            let inner = 0.5 / c.scale;
            dc.DrawRoundedRectangle(
                &rounded(
                    rect(
                        x0 + inner,
                        y0 + inner,
                        w - 2.0 * inner,
                        c.view - 2.0 * inner,
                    ),
                    m.radius - inner,
                ),
                &pen.brush,
                1.0 / c.scale,
                None,
            );
        } else {
            draw_glass_rim(
                dc,
                rect(x0, y0, w, c.view),
                m.radius,
                c.scale,
                look.dark,
                1.0,
                false,
                1.0,
            )?;
            if look.liquid {
                let strength = if look.glass == GlassMaterial::Liquid {
                    super::liquid::Strength::TAHOE
                } else {
                    super::liquid::Strength::GOLDEN_GATE
                };
                super::liquid::draw(
                    dc,
                    rect(x0, y0, w, c.view),
                    m.radius,
                    c.scale,
                    look.dark,
                    strength,
                )?;
            }
        }
    }
    Ok(())
}

/// Tepi kaca Liquid Glass (Tahoe & Golden Gate):
/// - kaca "regular" (menu): garis gelap sangat tipis di luar memisahkan kaca dari latar;
/// - kaca "clear" (modul Pusat Kontrol): tanpa garis gelap, benang putih lebih terang;
/// - kilau spekular: cahaya dari kiri-atas (lebih kuat) dan pantulan kanan-bawah (lebih lemah),
///   memudar ke tengah sisi; `spec` = 0 mematikan kilau sudut (hanya benang tipis keliling);
/// - `k` = kekuatan keseluruhan.
#[allow(clippy::too_many_arguments)]
pub fn draw_glass_rim(
    dc: &ID2D1DeviceContext,
    r: D2D_RECT_F,
    radius: f32,
    scale: f32,
    dark: bool,
    k: f32,
    clear: bool,
    spec: f32,
) -> Result<()> {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if w < 4.0 || h < 4.0 {
        return Ok(());
    }
    let px = 1.0 / scale.max(1.0);
    let inset = |ins: f32| {
        rounded(
            D2D_RECT_F {
                left: r.left + ins,
                top: r.top + ins,
                right: r.right - ins,
                bottom: r.bottom - ins,
            },
            (radius - ins).max(0.0),
        )
    };
    let white = Rgb(255, 255, 255);
    // SAFETY: di antara BeginDraw dan EndDraw.
    unsafe {
        if !clear {
            let line = dc.CreateSolidColorBrush(
                &color(Rgb(0, 0, 0), (if dark { 0.30 } else { 0.10 }) * k),
                None,
            )?;
            dc.DrawRoundedRectangle(&inset(0.5 * px), &line, px, None);
        }
        if spec > 0.001 {
            let span = w.min(h) * 0.5 + w.max(h) * 0.18;
            let d = span * std::f32::consts::FRAC_1_SQRT_2;
            let gain = (if dark { 0.75 } else { 0.95 }) * k * spec;
            let stops = [
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: color(white, 1.0),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.45,
                    color: color(white, 0.28),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: color(white, 0.0),
                },
            ];
            let col = ID2D1RenderTarget::CreateGradientStopCollection(
                dc,
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )?;
            let corner = |x0: f32, y0: f32, dx: f32, dy: f32| {
                dc.CreateLinearGradientBrush(
                    &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                        startPoint: point(x0, y0),
                        endPoint: point(x0 + dx, y0 + dy),
                    },
                    None,
                    &col,
                )
            };
            let lit = corner(r.left, r.top, d, d)?;
            let back = corner(r.right, r.bottom, -d, -d)?;
            // Dua cincin 1 px dari luar ke dalam: benang tajam, lalu sisa kilau yang sangat lemah.
            for (i, a) in [(0.0f32, 0.85f32), (1.0, 0.10)] {
                let rr = inset((1.0 + i) * px);
                lit.SetOpacity((a * 0.42 * gain).min(1.0));
                dc.DrawRoundedRectangle(&rr, &lit, px, None);
                back.SetOpacity((a * 0.20 * gain).min(1.0));
                dc.DrawRoundedRectangle(&rr, &back, px, None);
            }
        }
        let ambient = match (clear, dark) {
            (true, true) => 0.24,
            (true, false) => 0.42,
            (false, true) => 0.16,
            (false, false) => 0.22,
        };
        let amb = dc.CreateSolidColorBrush(&color(white, ambient * k), None)?;
        dc.DrawRoundedRectangle(&inset(px), &amb, px, None);
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Dir {
    Right,
    Up,
    Down,
}
