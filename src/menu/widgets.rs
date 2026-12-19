//! Widget panel status yang bisa dipakai ulang (Baterai, Suara, dan panel berikutnya: Wi-Fi,
//! Bluetooth, Pusat Kontrol): tata letak murni, hit test, dan gambar Direct2D.

use windows::core::{w, Result, HSTRING};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows_numerics::Vector2;

use crate::config::Rgb;
use crate::render::{color, font_family};
use crate::theme::PanelLook;

/// Ukuran standar widget (piksel logis, Sequoia).
pub const TITLE_H: f32 = 20.0;
pub const SUBTITLE_H: f32 = 18.0;
pub const SEPARATOR_H: f32 = 10.0;
pub const HEADER_H: f32 = 20.0;
pub const SLIDER_H: f32 = 28.0;
pub const LABELED_SLIDER_H: f32 = 30.0;
pub const CIRCLE_ROW_H: f32 = 32.0;
pub const HOVER_INSET: f32 = 6.0;
pub const HOVER_RADIUS: f32 = 6.0;
pub const TOGGLE_W: f32 = 38.0;
pub const TOGGLE_H: f32 = 22.0;
pub const LABELED_TRACK_X: f32 = 128.0;

#[derive(Clone, Debug, PartialEq)]
pub enum Widget {
    /// Judul panel (tebal 13.5 pt). Opsional: teks kanan (mis. "85%") atau sakelar 38x22.
    Title {
        label: String,
        right: String,
        toggle: Option<(u32, bool)>,
    },
    /// Baris keterangan sekunder (mis. "Power Source: Power Adapter").
    Subtitle { text: String },
    /// Garis pemisah tipis.
    Separator,
    /// Judul bagian 11 pt semibold (mis. "Output", "Apps", "Known Networks").
    SectionHeader { label: String },
    /// Slider lebar penuh dengan ikon kiri/kanan (mis. volume utama di y=46).
    /// Klik ikon kiri mengirim Click(mute_id) bila mute_id != 0.
    Slider {
        id: u32,
        mute_id: u32,
        value: f32,
        muted: bool,
        left_icon: &'static str,
        right_icon: &'static str,
    },
    /// Slider per baris dengan label di kiri (slider mulai x=128, tinggi 30).
    /// Klik label mengirim Click(mute_id) bila mute_id != 0.
    LabeledSlider {
        id: u32,
        mute_id: u32,
        label: String,
        value: f32,
        muted: bool,
    },
    /// Baris pilihan dengan lingkaran ikon 26 pt di kiri (tinggi 32, mis. perangkat Output).
    CircleRow {
        id: u32,
        label: String,
        icon: &'static str,
        active: bool,
    },
    /// Baris aksi yang bisa diklik (mis. "Battery Settings…", "Sound Settings…").
    ActionRow { id: u32, label: String, height: f32 },
}

impl Widget {
    pub fn height(&self) -> f32 {
        match self {
            Widget::Title {
                toggle: Some(_), ..
            } => 24.0,
            Widget::Title { .. } => TITLE_H,
            Widget::Subtitle { .. } => SUBTITLE_H,
            Widget::Separator => SEPARATOR_H,
            Widget::SectionHeader { .. } => HEADER_H,
            Widget::Slider { .. } => SLIDER_H,
            Widget::LabeledSlider { .. } => LABELED_SLIDER_H,
            Widget::CircleRow { .. } => CIRCLE_ROW_H,
            Widget::ActionRow { height, .. } => *height,
        }
    }

    pub fn hoverable(&self) -> bool {
        matches!(self, Widget::CircleRow { .. } | Widget::ActionRow { .. })
    }
}

/// Definisi isi satu panel status.
#[derive(Clone, Debug, PartialEq)]
pub struct PanelSpec {
    pub width: f32,
    pub radius: f32,
    pub margin: f32,
    pub top_pad: f32,
    pub bottom_pad: f32,
    pub widgets: Vec<Widget>,
    /// ID aksi bawaan saat Enter ditekan (mis. Battery Settings…).
    pub enter_id: Option<u32>,
}

/// Hasil tata letak widget di dalam kartu (koordinat kartu, piksel logis).
#[derive(Clone, Debug, PartialEq)]
pub struct PanelLayout {
    pub width: f32,
    pub height: f32,
    pub rows: Vec<(f32, f32)>,
}

/// Sasaran klik/seret di dalam panel.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Click(u32),
    Toggle(u32),
    Slider {
        id: u32,
        track_left: f32,
        track_right: f32,
    },
}

pub fn layout(spec: &PanelSpec) -> PanelLayout {
    let mut rows = Vec::with_capacity(spec.widgets.len());
    let mut y = spec.top_pad;
    for w in &spec.widgets {
        let h = w.height();
        rows.push((y, y + h));
        y += h;
    }
    PanelLayout {
        width: spec.width,
        height: y + spec.bottom_pad,
        rows,
    }
}

/// Rentang X track slider penuh di kartu selebar `width`.
pub fn full_slider_track(width: f32) -> (f32, f32) {
    (30.0, (width - 38.0).max(40.0))
}

/// Rentang X track slider berlabel (per-app) di kartu selebar `width`.
pub fn labeled_slider_track(width: f32) -> (f32, f32) {
    (LABELED_TRACK_X, (width - 16.0).max(LABELED_TRACK_X + 20.0))
}

/// Nilai slider 0..1 dari posisi X di dalam kartu.
pub fn slider_value(x: f32, track_left: f32, track_right: f32) -> f32 {
    ((x - track_left) / (track_right - track_left).max(1.0)).clamp(0.0, 1.0)
}

/// Indeks baris di ketinggian `y` (koordinat kartu, sudah termasuk offset gulir).
pub fn row_at(layout: &PanelLayout, y: f32, offset: f32) -> Option<usize> {
    let y = y + offset;
    layout
        .rows
        .iter()
        .position(|&(top, bottom)| y >= top && y < bottom)
}

/// Hit test pada koordinat kartu `(x, y)` dengan gulir `offset`.
pub fn hit(
    spec: &PanelSpec,
    layout: &PanelLayout,
    x: f32,
    y: f32,
    offset: f32,
) -> Option<(usize, Hit)> {
    if x < 0.0 || x > layout.width {
        return None;
    }
    let i = row_at(layout, y, offset)?;
    match &spec.widgets[i] {
        Widget::Title {
            toggle: Some((id, _)),
            ..
        } => {
            let right = spec.width - spec.margin;
            let left = right - TOGGLE_W;
            if x >= left - 4.0 && x <= right + 4.0 {
                return Some((i, Hit::Toggle(*id)));
            }
            None
        }
        Widget::Slider { id, mute_id, .. } => {
            let (left, right) = full_slider_track(spec.width);
            if *mute_id != 0 && x < left - 4.0 {
                return Some((i, Hit::Click(*mute_id)));
            }
            if x >= left - 4.0 && x <= right + 10.0 {
                return Some((
                    i,
                    Hit::Slider {
                        id: *id,
                        track_left: left,
                        track_right: right,
                    },
                ));
            }
            None
        }
        Widget::LabeledSlider { id, mute_id, .. } => {
            let (left, right) = labeled_slider_track(spec.width);
            if *mute_id != 0 && x < left - 6.0 {
                return Some((i, Hit::Click(*mute_id)));
            }
            if x >= left - 6.0 && x <= right + 8.0 {
                return Some((
                    i,
                    Hit::Slider {
                        id: *id,
                        track_left: left,
                        track_right: right,
                    },
                ));
            }
            None
        }
        Widget::CircleRow { id, .. } | Widget::ActionRow { id, .. } => {
            if *id != 0 {
                Some((i, Hit::Click(*id)))
            } else {
                None
            }
        }
        _ => None,
    }
}

pub struct PanelFonts {
    title: IDWriteTextFormat,
    right: IDWriteTextFormat,
    row: IDWriteTextFormat,
    subtitle: IDWriteTextFormat,
    header: IDWriteTextFormat,
    icon_sm: IDWriteTextFormat,
    icon_md: IDWriteTextFormat,
}

impl PanelFonts {
    pub fn new(family: &str, font_size: f32) -> Result<Self> {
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
            let base = font_size.clamp(9.0, 20.0);
            Ok(Self {
                title: format(
                    &text,
                    DWRITE_FONT_WEIGHT_BOLD,
                    (base + 0.5).clamp(11.0, 20.0),
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?,
                right: format(
                    &text,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    base,
                    DWRITE_TEXT_ALIGNMENT_TRAILING,
                )?,
                row: format(
                    &text,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    base,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?,
                subtitle: format(
                    &text,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    (base - 1.0).max(9.0),
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?,
                header: format(
                    &text,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    (base - 2.0).max(9.0),
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?,
                icon_sm: format(
                    &icons,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    12.0,
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                )?,
                icon_md: format(
                    &icons,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    13.5,
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                )?,
            })
        }
    }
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

fn paint(c: (Rgb, f32)) -> D2D1_COLOR_F {
    color(c.0, c.1)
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
        if s.is_empty() {
            return;
        }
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

    fn circle(&self, cx: f32, cy: f32, r: f32) {
        let e = D2D1_ELLIPSE {
            point: Vector2 { X: cx, Y: cy },
            radiusX: r,
            radiusY: r,
        };
        // SAFETY: di antara BeginDraw dan EndDraw.
        unsafe { self.dc.FillEllipse(&e, &self.brush) }
    }

    fn circle_stroke(&self, cx: f32, cy: f32, r: f32, width: f32) {
        let e = D2D1_ELLIPSE {
            point: Vector2 { X: cx, Y: cy },
            radiusX: r,
            radiusY: r,
        };
        // SAFETY: di antara BeginDraw dan EndDraw.
        unsafe { self.dc.DrawEllipse(&e, &self.brush, width, None) }
    }
}

pub struct PanelCard<'a> {
    pub spec: &'a PanelSpec,
    pub layout: &'a PanelLayout,
    pub hover: Option<usize>,
    pub offset: f32,
    pub view: f32,
    pub margin: f32,
    pub look: &'a PanelLook,
    pub scale: f32,
}

/// Gambar kartu panel: lapisan warna, widget, tepi ganda Sequoia (luar gelap + dalam terang).
pub fn draw_panel(dc: &ID2D1DeviceContext, fonts: &PanelFonts, c: &PanelCard) -> Result<()> {
    let look = c.look;
    let spec = c.spec;
    let (x0, y0) = (c.margin, c.margin);
    let w = c.layout.width;
    let snap = |v: f32| (v * c.scale).round() / c.scale;
    // SAFETY: di antara BeginDraw dan EndDraw; PushAxisAlignedClip dipasangkan dengan Pop.
    unsafe {
        let pen = Pen {
            dc,
            brush: dc.CreateSolidColorBrush(&paint(look.tint), None)?,
        };
        let body = rounded(rect(x0, y0, w, c.view), spec.radius);
        dc.FillRoundedRectangle(&body, &pen.brush);

        dc.PushAxisAlignedClip(&rect(x0, y0, w, c.view), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

        let track_bg = if look.dark {
            (Rgb(255, 255, 255), 0.16)
        } else {
            (Rgb(0, 0, 0), 0.12)
        };
        let inactive_circle = if look.dark {
            (Rgb(255, 255, 255), 0.11)
        } else {
            (Rgb(0, 0, 0), 0.08)
        };

        for (i, widget) in spec.widgets.iter().enumerate() {
            let (top, bottom) = c.layout.rows[i];
            let y = y0 + top - c.offset;
            let h = bottom - top;
            if y + h < y0 || y > y0 + c.view {
                continue;
            }
            match widget {
                Widget::Title {
                    label,
                    right,
                    toggle,
                } => {
                    let left = x0 + spec.margin;
                    let right_edge = x0 + w - spec.margin;
                    let label_right = if toggle.is_some() {
                        right_edge - TOGGLE_W - 8.0
                    } else if !right.is_empty() {
                        right_edge - 52.0
                    } else {
                        right_edge
                    };
                    pen.set(look.text);
                    pen.text(label, &fonts.title, rect(left, y, label_right - left, h));
                    if let Some((_, on)) = toggle {
                        draw_toggle(
                            dc,
                            &pen,
                            right_edge - TOGGLE_W,
                            y + (h - TOGGLE_H) / 2.0,
                            *on,
                            look,
                        );
                    } else if !right.is_empty() {
                        pen.set(look.secondary);
                        pen.text(right, &fonts.right, rect(right_edge - 64.0, y, 64.0, h));
                    }
                }
                Widget::Subtitle { text } => {
                    pen.set(look.secondary);
                    pen.text(
                        text,
                        &fonts.subtitle,
                        rect(x0 + spec.margin, y, w - 2.0 * spec.margin, h),
                    );
                }
                Widget::Separator => {
                    pen.set(look.separator);
                    let line = snap(y + h / 2.0);
                    dc.FillRectangle(
                        &rect(x0 + spec.margin, line, w - 2.0 * spec.margin, 1.0 / c.scale),
                        &pen.brush,
                    );
                }
                Widget::SectionHeader { label } => {
                    pen.set(look.secondary);
                    pen.text(
                        label,
                        &fonts.header,
                        rect(x0 + spec.margin, y, w - 2.0 * spec.margin, h),
                    );
                }
                Widget::Slider {
                    value,
                    muted,
                    left_icon,
                    right_icon,
                    ..
                } => {
                    let (tl, tr) = full_slider_track(w);
                    let mid = y + h / 2.0;
                    // Ikon speaker kiri (klik = bisu) & kanan.
                    pen.set(if *muted { look.text } else { look.secondary });
                    pen.text(left_icon, &fonts.icon_sm, rect(x0 + 4.0, y, tl - 8.0, h));
                    pen.set(look.secondary);
                    pen.text(
                        right_icon,
                        &fonts.icon_sm,
                        rect(x0 + tr + 6.0, y, w - tr - 10.0, h),
                    );
                    draw_slider_track(
                        dc,
                        &pen,
                        x0 + tl,
                        x0 + tr,
                        mid,
                        6.0,
                        9.0,
                        if *muted { 0.0 } else { *value },
                        track_bg,
                        look,
                    );
                }
                Widget::LabeledSlider {
                    label,
                    value,
                    muted,
                    ..
                } => {
                    let (tl, tr) = labeled_slider_track(w);
                    let mid = y + h / 2.0;
                    pen.set(if *muted { look.secondary } else { look.text });
                    pen.text(
                        label,
                        &fonts.row,
                        rect(x0 + spec.margin, y, tl - spec.margin - 8.0, h),
                    );
                    draw_slider_track(
                        dc,
                        &pen,
                        x0 + tl,
                        x0 + tr,
                        mid,
                        5.0,
                        7.0,
                        if *muted { 0.0 } else { *value },
                        track_bg,
                        look,
                    );
                }
                Widget::CircleRow {
                    label,
                    icon,
                    active,
                    ..
                } => {
                    if c.hover == Some(i) {
                        pen.set(look.hover);
                        dc.FillRoundedRectangle(
                            &rounded(
                                rect(x0 + HOVER_INSET, y, w - 2.0 * HOVER_INSET, h),
                                HOVER_RADIUS,
                            ),
                            &pen.brush,
                        );
                    }
                    let r = 13.0; // diameter 26 pt
                    let cx = x0 + spec.margin + r;
                    let cy = y + h / 2.0;
                    pen.set(if *active {
                        (look.accent, 1.0)
                    } else {
                        inactive_circle
                    });
                    pen.circle(cx, cy, r);
                    pen.set(if *active {
                        (look.accent_text, 1.0)
                    } else {
                        look.text
                    });
                    pen.text(icon, &fonts.icon_md, rect(cx - r, cy - r, r * 2.0, r * 2.0));

                    let tx = cx + r + 10.0;
                    pen.set(look.text);
                    pen.text(
                        label,
                        &fonts.row,
                        rect(tx, y - 0.5, x0 + w - spec.margin - tx, h),
                    );
                }
                Widget::ActionRow { label, .. } => {
                    if c.hover == Some(i) {
                        pen.set(look.hover);
                        dc.FillRoundedRectangle(
                            &rounded(
                                rect(x0 + HOVER_INSET, y, w - 2.0 * HOVER_INSET, h),
                                HOVER_RADIUS,
                            ),
                            &pen.brush,
                        );
                    }
                    pen.set(look.text);
                    pen.text(
                        label,
                        &fonts.row,
                        rect(x0 + spec.margin, y - 0.5, w - 2.0 * spec.margin, h),
                    );
                }
            }
        }

        dc.PopAxisAlignedClip();

        // Tepi ganda Sequoia: luar gelap + dalam terang tipis (1 px fisik).
        let px = 1.0 / c.scale;
        if look.border_inner.1 > 0.0 {
            pen.set(look.border_inner);
            let inset = 1.5 * px;
            dc.DrawRoundedRectangle(
                &rounded(
                    rect(
                        x0 + inset,
                        y0 + inset,
                        w - 2.0 * inset,
                        c.view - 2.0 * inset,
                    ),
                    (spec.radius - inset).max(0.0),
                ),
                &pen.brush,
                px,
                None,
            );
        }
        pen.set(look.border_outer);
        let inset = 0.5 * px;
        dc.DrawRoundedRectangle(
            &rounded(
                rect(
                    x0 + inset,
                    y0 + inset,
                    w - 2.0 * inset,
                    c.view - 2.0 * inset,
                ),
                (spec.radius - inset).max(0.0),
            ),
            &pen.brush,
            px,
            None,
        );
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_slider_track(
    dc: &ID2D1DeviceContext,
    pen: &Pen<'_>,
    left: f32,
    right: f32,
    mid_y: f32,
    thickness: f32,
    knob_r: f32,
    value: f32,
    track_bg: (Rgb, f32),
    look: &PanelLook,
) {
    let v = value.clamp(0.0, 1.0);
    let track_w = (right - left).max(1.0);
    let r = thickness / 2.0;
    let top = mid_y - r;
    pen.set(track_bg);
    dc.FillRoundedRectangle(&rounded(rect(left, top, track_w, thickness), r), &pen.brush);

    let fill_w = (track_w * v).max(if v > 0.001 { thickness } else { 0.0 });
    if fill_w > 0.0 {
        pen.set((look.accent, 1.0));
        dc.FillRoundedRectangle(&rounded(rect(left, top, fill_w, thickness), r), &pen.brush);
    }

    let kx = left + track_w * v;
    // Bayangan tipis di bawah kenop.
    pen.set((Rgb(0, 0, 0), if look.dark { 0.30 } else { 0.18 }));
    pen.circle(kx, mid_y + 1.0, knob_r + 0.5);
    // Kenop putih bulat.
    pen.set((Rgb(255, 255, 255), 1.0));
    pen.circle(kx, mid_y, knob_r);
    pen.set((Rgb(0, 0, 0), if look.dark { 0.18 } else { 0.22 }));
    pen.circle_stroke(kx, mid_y, knob_r, 0.75);
}

unsafe fn draw_toggle(
    dc: &ID2D1DeviceContext,
    pen: &Pen<'_>,
    x: f32,
    y: f32,
    on: bool,
    look: &PanelLook,
) {
    let r = TOGGLE_H / 2.0;
    let bg = if on {
        (look.accent, 1.0)
    } else if look.dark {
        (Rgb(255, 255, 255), 0.18)
    } else {
        (Rgb(0, 0, 0), 0.16)
    };
    pen.set(bg);
    dc.FillRoundedRectangle(&rounded(rect(x, y, TOGGLE_W, TOGGLE_H), r), &pen.brush);
    let knob_r = r - 2.0;
    let kx = if on { x + TOGGLE_W - r } else { x + r };
    let ky = y + r;
    pen.set((Rgb(255, 255, 255), 1.0));
    pen.circle(kx, ky, knob_r);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn battery_sample() -> PanelSpec {
        PanelSpec {
            width: 320.0,
            radius: 12.0,
            margin: 14.0,
            top_pad: 10.0,
            bottom_pad: 6.0,
            widgets: vec![
                Widget::Title {
                    label: "Battery".into(),
                    right: "85%".into(),
                    toggle: None,
                },
                Widget::Subtitle {
                    text: "Power Source: Power Adapter".into(),
                },
                Widget::Separator,
                Widget::ActionRow {
                    id: 1,
                    label: "Battery Settings…".into(),
                    height: 26.0,
                },
            ],
            enter_id: Some(1),
        }
    }

    #[test]
    fn battery_panel_matches_spec_90pt() {
        let spec = battery_sample();
        let l = layout(&spec);
        assert_eq!(l.width, 320.0);
        assert_eq!(l.height, 90.0);
        assert_eq!(l.rows[0], (10.0, 30.0));
        assert_eq!(l.rows[3], (58.0, 84.0));
        assert_eq!(hit(&spec, &l, 100.0, 70.0, 0.0), Some((3, Hit::Click(1))));
        assert_eq!(hit(&spec, &l, 100.0, 20.0, 0.0), None);
    }

    #[test]
    fn slider_and_toggle_hit_testing() {
        let spec = PanelSpec {
            width: 320.0,
            radius: 10.0,
            margin: 14.0,
            top_pad: 10.0,
            bottom_pad: 6.0,
            widgets: vec![
                Widget::Title {
                    label: "Sound".into(),
                    right: String::new(),
                    toggle: Some((99, true)),
                },
                Widget::Slider {
                    id: 10,
                    mute_id: 11,
                    value: 0.5,
                    muted: false,
                    left_icon: "",
                    right_icon: "",
                },
                Widget::LabeledSlider {
                    id: 20,
                    mute_id: 21,
                    label: "Spotify".into(),
                    value: 0.75,
                    muted: false,
                },
            ],
            enter_id: None,
        };
        let l = layout(&spec);
        // Sakelar di kanan judul.
        assert_eq!(hit(&spec, &l, 290.0, 20.0, 0.0), Some((0, Hit::Toggle(99))));
        assert_eq!(hit(&spec, &l, 50.0, 20.0, 0.0), None);
        // Slider utama: klik kiri = mute, klik track = slider.
        assert_eq!(hit(&spec, &l, 14.0, 46.0, 0.0), Some((1, Hit::Click(11))));
        assert_eq!(
            hit(&spec, &l, 156.0, 46.0, 0.0),
            Some((
                1,
                Hit::Slider {
                    id: 10,
                    track_left: 30.0,
                    track_right: 282.0
                }
            ))
        );
        assert!((slider_value(156.0, 30.0, 282.0) - 0.5).abs() < 1e-4);
        assert_eq!(slider_value(0.0, 30.0, 282.0), 0.0);
        assert_eq!(slider_value(500.0, 30.0, 282.0), 1.0);
        // Slider per aplikasi: klik label = mute, klik track = slider.
        assert_eq!(hit(&spec, &l, 40.0, 75.0, 0.0), Some((2, Hit::Click(21))));
        assert_eq!(
            hit(&spec, &l, 200.0, 75.0, 0.0),
            Some((
                2,
                Hit::Slider {
                    id: 20,
                    track_left: 128.0,
                    track_right: 304.0
                }
            ))
        );
    }
}
