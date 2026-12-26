//! Draws the bar: background, highlights, text, and icons. Logical pixel units.

use std::f32::consts::FRAC_1_SQRT_2;
use std::mem::ManuallyDrop;

use windows::core::{w, Interface, Result, HSTRING};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_FILL_MODE_WINDING, D2D1_GRADIENT_STOP,
    D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1Factory, ID2D1Geometry, ID2D1PathGeometry, ID2D1RenderTarget,
    ID2D1SolidColorBrush, ID2D1StrokeStyle, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ARC_SEGMENT,
    D2D1_ARC_SIZE_SMALL, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES,
    D2D1_CAP_STYLE_FLAT, D2D1_CAP_STYLE_ROUND, D2D1_COMBINE_MODE_EXCLUDE, D2D1_DASH_STYLE_SOLID,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_LAYER_OPTIONS1_NONE, D2D1_LAYER_PARAMETERS1, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_LINE_JOIN_ROUND, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
    D2D1_SWEEP_DIRECTION_CLOCKWISE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_METRICS, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows_numerics::{Matrix3x2, Vector2};

use super::battery::{self, Badge, Status, Tint};
use super::layout::{self, Item, Request, Slot};
use super::network::Net;
use super::privacy::Privacy;
use super::stats;
use super::volume::{self, Speaker};
use crate::config::{Config, Logo, Rgb};
use crate::render::{color, font_family};
use crate::theme::BarLook;
use crate::ui_util::{rect, rounded_clamped as rounded};

/// Icon font size and content width of the status items.
const ICON_SIZE: f32 = 15.0;
const SEARCH_SIZE: f32 = 14.0;
const WIFI_W: f32 = 16.0;
const BT_W: f32 = 14.0;
const CONTROL_W: f32 = 16.0;
const BATTERY_W: f32 = 24.5;
const STAT_W: f32 = 30.0;
const STAT_NET_W: f32 = 46.0;
const BADGE_H: f32 = 15.0;
const BADGE_PAD: f32 = 3.5;
const ICON_ETHERNET: &str = "\u{E839}";
const ICON_BLUETOOTH: &str = "\u{E702}";
const ICON_FOCUS: &str = "\u{E708}";
const FOCUS_W: f32 = 14.0;
const TRAY_W: f32 = 14.0;
const INDIGO: Rgb = Rgb(0x5E, 0x5C, 0xE6);
const RED: Rgb = Rgb(0xFF, 0x45, 0x3A);
const YELLOW: Rgb = Rgb(0xFF, 0xD6, 0x0A);

/// What the bar currently shows. Redraw only when the value changes.
#[derive(Clone, PartialEq, Default)]
pub struct View {
    pub app: String,
    /// App menu titles (File, Edit, ...).
    pub titles: Vec<String>,
    pub input: String,
    /// None = no output device.
    pub speaker: Option<Speaker>,
    pub battery: Option<Status>,
    pub net: Net,
    pub privacy: Privacy,
    pub stats: stats::Snapshot,
    pub focus_active: bool,
    /// `(icon, temperature e.g. "29°", color)` when `[items] weather = true`.
    pub weather: Option<(&'static str, String, Rgb)>,
    /// Active lyric line in the bar when `[items] lyrics = true`.
    pub lyric: String,
    /// Small number next to the AI icon (`[ai] show_in_bar`); None = not shown.
    pub ai_bar: Option<String>,
    pub clock: String,
    /// Date only (the time is in the notch).
    pub date: String,
}

pub struct Fonts {
    factory: IDWriteFactory,
    app: IDWriteTextFormat,
    title: IDWriteTextFormat,
    clock: IDWriteTextFormat,
    small: IDWriteTextFormat,
    badge: IDWriteTextFormat,
    icon: IDWriteTextFormat,
    stat_label: IDWriteTextFormat,
    stat_value: IDWriteTextFormat,
    stat_net: IDWriteTextFormat,
}

impl Fonts {
    pub fn new(config: &Config) -> Result<Self> {
        // SAFETY: shared DirectWrite factory; the strings live for the duration of the call.
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let text = font_family(&factory, &config.text.font, "Segoe UI");
            let icons = font_family(&factory, "Segoe Fluent Icons", "Segoe MDL2 Assets");
            let size = config.text.size.clamp(6.0, 40.0);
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
            let lead = DWRITE_TEXT_ALIGNMENT_LEADING;
            let center = DWRITE_TEXT_ALIGNMENT_CENTER;
            Ok(Self {
                app: format(&text, DWRITE_FONT_WEIGHT_BOLD, size, lead)?,
                title: format(&text, DWRITE_FONT_WEIGHT_MEDIUM, size, lead)?,
                clock: format(&text, DWRITE_FONT_WEIGHT_MEDIUM, size, lead)?,
                small: format(&text, DWRITE_FONT_WEIGHT_MEDIUM, size - 1.5, lead)?,
                badge: format(&text, DWRITE_FONT_WEIGHT_SEMI_BOLD, 10.0, center)?,
                icon: format(&icons, DWRITE_FONT_WEIGHT_NORMAL, ICON_SIZE, lead)?,
                stat_label: format(&text, DWRITE_FONT_WEIGHT_SEMI_BOLD, 7.5, center)?,
                stat_value: format(&text, DWRITE_FONT_WEIGHT_MEDIUM, 10.5, center)?,
                stat_net: format(&text, DWRITE_FONT_WEIGHT_NORMAL, 9.0, lead)?,
                factory,
            })
        }
    }

    /// Single-line text width, rounded up.
    fn measure(&self, text: &str, format: &IDWriteTextFormat) -> f32 {
        let wide: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: the buffer lives for the duration of the call.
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

const AI_TEXT_GAP: f32 = 4.0;

/// Number text next to the AI icon, only when the feature and its option are on.
fn ai_bar_text<'a>(config: &Config, view: &'a View) -> Option<&'a str> {
    (config.ai.enabled && config.ai.show_in_bar)
        .then_some(view.ai_bar.as_deref())
        .flatten()
}

fn percent_text(s: &Status) -> String {
    format!("{}%", s.percent)
}

/// Lays out the bar's active items across `width`, with the `center` pill room in the middle.
pub fn arrange(
    fonts: &Fonts,
    config: &Config,
    view: &View,
    order: &[Item],
    width: f32,
    center: f32,
    clock_in_notch: bool,
) -> Vec<Slot> {
    let on = &config.items;
    let mut right = Vec::new();
    // Lyric line left of the right-hand items (max 260 pt).
    if on.lyrics && !view.lyric.is_empty() {
        let lw = fonts.measure(&view.lyric, &fonts.small).min(260.0);
        right.push((Item::Lyrics, lw));
    }
    // System stat cells left of the movable status items.
    if on.stats_cpu {
        right.push((Item::StatCpu, STAT_W));
    }
    if on.stats_mem {
        right.push((Item::StatMem, STAT_W));
    }
    if on.stats_disk {
        right.push((Item::StatDisk, STAT_W));
    }
    if on.stats_net {
        right.push((Item::StatNet, STAT_NET_W));
    }
    if on.tray_icons == crate::config::TrayMode::Grouped {
        right.push((Item::TrayOverflow, TRAY_W));
    }
    for &item in order {
        match item {
            Item::Focus => {
                let show = match on.focus {
                    crate::config::FocusVisibility::Always => true,
                    crate::config::FocusVisibility::WhenActive => view.focus_active,
                    crate::config::FocusVisibility::Off => false,
                };
                if show {
                    right.push((Item::Focus, FOCUS_W));
                }
            }
            Item::Input if on.input && !view.input.is_empty() => {
                let text = fonts.measure(&view.input, &fonts.badge);
                right.push((Item::Input, (text + 2.0 * BADGE_PAD).max(BADGE_H)));
            }
            Item::Bluetooth if on.bluetooth => {
                right.push((Item::Bluetooth, BT_W));
            }
            Item::Volume if on.volume && view.speaker.is_some() => {
                right.push((Item::Volume, ICON_SIZE));
            }
            Item::Battery => {
                if let Some(b) = view.battery.as_ref().filter(|_| on.battery) {
                    let text = if on.battery_percent {
                        fonts.measure(&percent_text(b), &fonts.small) + 4.0
                    } else {
                        0.0
                    };
                    right.push((Item::Battery, BATTERY_W + text));
                }
            }
            Item::Wifi if on.wifi => right.push((Item::Wifi, WIFI_W)),
            Item::Search if on.search => {
                let text = ai_bar_text(config, view)
                    .map_or(0.0, |t| fonts.measure(t, &fonts.small) + AI_TEXT_GAP);
                right.push((Item::Search, SEARCH_SIZE + text));
            }
            _ => {}
        }
    }
    if on.control_center {
        right.push((Item::Control, CONTROL_W));
    }
    if on.privacy && view.privacy != Privacy::None {
        right.push((Item::Privacy, 6.0));
    }
    if on.weather {
        let temp_txt = view
            .weather
            .as_ref()
            .map(|(_, t, _)| t.as_str())
            .unwrap_or("—");
        let w = 17.0 + 3.0 + fonts.measure(temp_txt, &fonts.small);
        right.push((Item::Weather, w));
    }
    if on.clock {
        let text = if clock_in_notch {
            &view.date
        } else {
            &view.clock
        };
        right.push((Item::Clock, fonts.measure(text, &fonts.clock)));
    }
    let app = (on.app_name && !view.app.is_empty()).then(|| fonts.measure(&view.app, &fonts.app));
    let titles: Vec<f32> = if on.app_menus {
        view.titles
            .iter()
            .map(|t| fonts.measure(t, &fonts.title))
            .collect()
    } else {
        Vec::new()
    };
    layout::arrange(&Request {
        width,
        center,
        inset_left: config.bar.inset_left.clamp(0.0, 200.0),
        inset_right: config.bar.inset_right.clamp(0.0, 200.0),
        brand: on.brand,
        app,
        titles: &titles,
        right: &right,
    })
}

pub struct Frame<'a> {
    pub config: &'a Config,
    pub look: &'a BarLook,
    pub view: &'a View,
    pub slots: &'a [Slot],
    pub open: Option<Item>,
    /// Item being Ctrl+dragged; (item, outside the bar = will be removed).
    pub dragging: Option<(Item, bool)>,
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    /// The time is in the notch: the bar's Clock item shows only the date.
    pub clock_in_notch: bool,
}

pub fn paint(dc: &ID2D1DeviceContext, fonts: &Fonts, f: &Frame) -> Result<()> {
    let look = f.look;
    // SAFETY: called between BeginDraw and EndDraw.
    unsafe {
        // Veil over acrylic/Mica, or a plain color; acrylic itself is tinted by the accent policy.
        dc.Clear(Some(&color(look.fill.0, look.fill.1)));
        let brush = dc.CreateSolidColorBrush(&color(look.border.0, look.border.1), None)?;
        if look.border.1 > 0.0 {
            dc.FillRectangle(&rect(0.0, f.height - 1.0, f.width, 1.0), &brush);
        }
        let p = Painter {
            dc,
            factory: dc.GetFactory()?,
            brush,
            fonts,
            ink: look.text.0,
            alpha: look.text.1.clamp(0.0, 1.0),
            knockout: if look.fill.1 >= 0.5 {
                look.fill.0
            } else if look.dark {
                Rgb(0x14, 0x14, 0x14)
            } else {
                Rgb(0xF4, 0xF4, 0xF4)
            },
            height: f.height,
            scale: f.scale,
            clock_in_notch: f.clock_in_notch,
        };
        if let Some(slot) = f.slots.iter().find(|s| Some(s.item) == f.open) {
            let (left, right) = layout::highlight(slot);
            if look.capsule {
                // Clear/Frosted: the open item gets a white glass capsule + edge light thread.
                let h = (f.height - 4.0).max(2.0);
                let r = h / 2.0;
                let cap = rect(left + 1.0, 2.0, (right - left - 2.0).max(h), h);
                p.paint(Rgb(255, 255, 255), if look.dark { 0.24 } else { 0.55 });
                p.dc.FillRoundedRectangle(&rounded(cap, r), &p.brush);
                p.paint(Rgb(255, 255, 255), if look.dark { 0.18 } else { 0.45 });
                let edge = rect(
                    cap.left + 0.5,
                    cap.top + 0.5,
                    cap.right - cap.left - 1.0,
                    h - 1.0,
                );
                p.dc.DrawRoundedRectangle(&rounded(edge, r - 0.5), &p.brush, 0.8, None);
            } else {
                p.paint(look.text.0, look.highlight);
                let radius = f.config.bar.highlight_radius.max(0.0);
                p.dc.FillRoundedRectangle(
                    &rounded(rect(left, 0.0, right - left, f.height), radius),
                    &p.brush,
                );
            }
        }
        for slot in f.slots {
            if let Some((drag, removing)) = f.dragging {
                if slot.item == drag {
                    let (dl, dr) = layout::highlight(slot);
                    let col = if removing { RED } else { look.text.0 };
                    p.paint(col, if removing { 0.30 } else { look.highlight });
                    p.fill(
                        rect(dl, 0.0, dr - dl, f.height),
                        f.config.bar.highlight_radius.max(0.0),
                    );
                }
            }
            p.item(slot, f)?;
        }
    }
    Ok(())
}

fn point(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

/// The four squares of the Windows logo (left, top, side) in pt, with every edge exactly on the physical
/// pixel grid so it stays sharp at 100/125/150% and so on. Squares ~6 pt, gap >= 1 physical pixel.
fn windows_logo_rects(cx: f32, cy: f32, scale: f32) -> [(f32, f32, f32); 4] {
    let side = (6.0 * scale).round().max(2.0);
    let gap = scale.round().max(1.0);
    let total = 2.0 * side + gap;
    let left = (cx * scale - total / 2.0).round();
    let top = (cy * scale - total / 2.0).round();
    let at = |col: f32, row: f32| {
        (
            (left + col * (side + gap)) / scale,
            (top + row * (side + gap)) / scale,
            side / scale,
        )
    };
    [at(0.0, 0.0), at(1.0, 0.0), at(0.0, 1.0), at(1.0, 1.0)]
}

/// Side of the custom logo box (pt); slightly larger than the Windows logo so the image is legible.
const CUSTOM_LOGO_PT: f32 = 15.0;

pub fn draw_logo(dc: &ID2D1DeviceContext, cx: f32, cy: f32, size: f32) -> Result<()> {
    let half = size / 2.0;
    let body = rect(cx - half, cy - half, size, size);
    let r = size * 0.25;
    let pw = size * 0.62;
    let ph = size * 0.22;
    let pill = rect(cx - pw / 2.0, cy - ph / 2.0, pw, ph);
    // SAFETY: between BeginDraw and EndDraw.
    unsafe {
        let brush = dc.CreateSolidColorBrush(&color(Rgb(34, 37, 46), 1.0), None)?;
        dc.FillRoundedRectangle(&rounded(body, r), &brush);
        // Thin squircle outline.
        brush.SetColor(&color(Rgb(255, 255, 255), 0.16));
        dc.DrawRoundedRectangle(&rounded(body, r), &brush, (size * 0.05).max(0.6), None);

        // Soft glow behind the pill.
        let glow = rect(
            cx - pw / 2.0 - size * 0.05,
            cy - ph / 2.0 - size * 0.05,
            pw + size * 0.10,
            ph + size * 0.10,
        );
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: color(Rgb(36, 225, 238), 1.0),
            },
            D2D1_GRADIENT_STOP {
                position: 0.5,
                color: color(Rgb(94, 114, 255), 1.0),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: color(Rgb(156, 78, 255), 1.0),
            },
        ];
        let glow_stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: color(Rgb(36, 225, 238), 0.35),
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: color(Rgb(156, 78, 255), 0.35),
            },
        ];
        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: point(pill.left, cy),
            endPoint: point(pill.right, cy),
        };
        let glow_col = ID2D1RenderTarget::CreateGradientStopCollection(
            dc,
            &glow_stops,
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        )?;
        let glow_brush = dc.CreateLinearGradientBrush(&props, None, &glow_col)?;
        dc.FillRoundedRectangle(&rounded(glow, ph * 0.72), &glow_brush);

        let col = ID2D1RenderTarget::CreateGradientStopCollection(
            dc,
            &stops,
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        )?;
        let grad = dc.CreateLinearGradientBrush(&props, None, &col)?;
        dc.FillRoundedRectangle(&rounded(pill, ph / 2.0), &grad);

        // White dot in the middle of the pill.
        let dot_r = (ph * 0.22).max(1.0);
        brush.SetColor(&color(Rgb(255, 255, 255), 0.96));
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: point(cx, cy),
                radiusX: dot_r,
                radiusY: dot_r,
            },
            &brush,
        );
    }
    Ok(())
}

struct Painter<'a> {
    dc: &'a ID2D1DeviceContext,
    factory: ID2D1Factory,
    brush: ID2D1SolidColorBrush,
    fonts: &'a Fonts,
    ink: Rgb,
    alpha: f32,
    /// Badge letter color (as if punched through to the bar background).
    knockout: Rgb,
    height: f32,
    scale: f32,
    clock_in_notch: bool,
}

impl Painter<'_> {
    fn paint(&self, c: Rgb, alpha: f32) {
        // SAFETY: the brush belongs to this dc.
        unsafe { self.brush.SetColor(&color(c, alpha)) }
    }

    /// Foreground color with an opacity relative to the text opacity.
    fn fg(&self, relative: f32) {
        self.paint(self.ink, self.alpha * relative);
    }

    /// Rounds to physical pixels so 1 px lines stay sharp.
    fn snap(&self, v: f32) -> f32 {
        (v * self.scale).round() / self.scale
    }

    /// Single-line text; Classic text sits 1 pt above the bar's center.
    fn text(&self, s: &str, format: &IDWriteTextFormat, left: f32, right: f32) {
        self.draw_text(s, format, left, right, -1.0);
    }

    /// Icon glyph exactly centered.
    /// App grid icon (2x2 rounded squares) for the background apps dropdown; drawn directly
    /// so it does not depend on the icon font and matches the size of the other status icons (±12 pt).
    fn app_grid(&self, cx: f32, cy: f32) {
        let (side, gap) = (5.0, 2.0);
        let origin = (cx - side - gap / 2.0, cy - side - gap / 2.0);
        for row in 0..2 {
            for col in 0..2 {
                let x = origin.0 + col as f32 * (side + gap);
                let y = origin.1 + row as f32 * (side + gap);
                // SAFETY: between BeginDraw and EndDraw; the brush belongs to this dc.
                unsafe {
                    self.dc.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: x,
                                top: y,
                                right: x + side,
                                bottom: y + side,
                            },
                            radiusX: 1.4,
                            radiusY: 1.4,
                        },
                        &self.brush,
                    );
                }
            }
        }
    }

    fn glyph(&self, s: &str, format: &IDWriteTextFormat, left: f32, right: f32) {
        self.draw_text(s, format, left, right, 0.0);
    }

    fn draw_text(&self, s: &str, format: &IDWriteTextFormat, left: f32, right: f32, lift: f32) {
        let wide: Vec<u16> = s.encode_utf16().collect();
        let area = D2D_RECT_F {
            left,
            top: lift,
            right,
            bottom: self.height + lift,
        };
        // Icons are emboldened (font icon strokes are thin); plain text is not.
        if format.as_raw() == self.fonts.icon.as_raw() {
            // SAFETY: between BeginDraw and EndDraw.
            unsafe {
                crate::ui_util::draw_text_bold(self.dc, &wide, format, area, &self.brush, 0.2)
            };
            return;
        }
        // SAFETY: between BeginDraw and EndDraw.
        unsafe {
            self.dc.DrawText(
                &wide,
                format,
                &area,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            )
        }
    }

    fn fill(&self, r: D2D_RECT_F, radius: f32) {
        // SAFETY: same as above.
        unsafe {
            self.dc
                .FillRoundedRectangle(&rounded(r, radius), &self.brush)
        }
    }

    fn item(&self, slot: &Slot, f: &Frame) -> Result<()> {
        let (left, right) = slot.inner();
        let middle = f.height / 2.0;
        let view = f.view;
        match slot.item {
            Item::Brand => {
                let cx = (slot.left + slot.right) / 2.0;
                if !self.custom_logo(cx, middle) {
                    match f.config.bar.logo {
                        Logo::Wictop => self.brand(cx, middle)?,
                        Logo::Windows => self.windows_logo(cx, middle),
                    }
                }
            }
            Item::App => {
                self.fg(1.0);
                self.text(&view.app, &self.fonts.app, left, right);
            }
            Item::Title(i) => {
                if let Some(title) = view.titles.get(i as usize) {
                    self.fg(1.0);
                    self.text(title, &self.fonts.title, left, right + 1.0);
                }
            }
            Item::Lyrics => {
                self.fg(0.92);
                self.text(&view.lyric, &self.fonts.small, left, right + 1.0);
            }
            Item::StatCpu => self.stat_cell("CPU", view.stats.cpu, left, right),
            Item::StatMem => self.stat_cell("MEM", view.stats.mem, left, right),
            Item::StatDisk => self.stat_cell("SSD", view.stats.disk, left, right),
            Item::StatNet => self.stat_net(&view.stats.net_down, &view.stats.net_up, left, right),
            Item::TrayOverflow => {
                self.fg(1.0);
                self.app_grid((left + right) / 2.0, middle);
            }
            Item::Focus => {
                if view.focus_active {
                    self.paint(INDIGO, 1.0);
                } else {
                    self.fg(1.0);
                }
                self.glyph(ICON_FOCUS, &self.fonts.icon, left, right + 2.0);
            }
            Item::Input => self.badge(&view.input, left, right, middle),
            Item::Bluetooth => {
                self.fg(1.0);
                self.glyph(ICON_BLUETOOTH, &self.fonts.icon, left, right + 2.0);
            }
            Item::Volume => {
                self.fg(1.0);
                let glyph = volume::glyph(view.speaker.unwrap_or_default());
                self.glyph(glyph, &self.fonts.icon, left, right + 2.0);
            }
            Item::Battery => {
                if let Some(status) = &view.battery {
                    if f.config.items.battery_percent {
                        self.fg(1.0);
                        self.text(&percent_text(status), &self.fonts.small, left, right);
                    }
                    self.battery(right - BATTERY_W, middle, status)?;
                }
            }
            Item::Wifi => match view.net {
                Net::Wired => {
                    self.fg(1.0);
                    self.glyph(ICON_ETHERNET, &self.fonts.icon, left, right + 2.0);
                }
                Net::Wifi(arcs) => self.fan((left + right) / 2.0, middle, arcs, false)?,
                Net::Offline => self.fan((left + right) / 2.0, middle, 0, true)?,
            },
            // Former "Search" slot: AI robot icon; a click opens the "AI Usage" panel.
            Item::Search => match ai_bar_text(f.config, view) {
                Some(text) => {
                    self.ai_robot(left + SEARCH_SIZE / 2.0, middle)?;
                    self.fg(1.0);
                    self.text(
                        text,
                        &self.fonts.small,
                        left + SEARCH_SIZE + AI_TEXT_GAP,
                        right,
                    );
                }
                None => self.ai_robot((left + right) / 2.0, middle)?,
            },
            Item::Control => self.control((left + right) / 2.0, middle)?,
            Item::Privacy => {
                if let Some(c) = view.privacy.color() {
                    self.paint(c, 1.0);
                    let dot = D2D1_ELLIPSE {
                        point: point((left + right) / 2.0, middle),
                        radiusX: 3.0,
                        radiusY: 3.0,
                    };
                    // SAFETY: between BeginDraw and EndDraw.
                    unsafe {
                        self.dc.FillEllipse(&dot, &self.brush);
                    }
                }
            }
            Item::Weather => {
                let (icon, txt, col) = match &view.weather {
                    Some((ic, t, c)) => (*ic, t.as_str(), Some(*c)),
                    None => ("\u{E753}", "—", None),
                };
                if f.config.weather.colored_icons {
                    if let Some(c) = col {
                        self.paint(c, 1.0);
                    } else {
                        self.fg(1.0);
                    }
                } else {
                    self.fg(1.0);
                }
                self.glyph(icon, &self.fonts.icon, left, left + 17.0);
                self.fg(1.0);
                self.text(txt, &self.fonts.small, left + 19.0, right + 1.0);
            }
            Item::Clock => {
                self.fg(1.0);
                let text = if self.clock_in_notch {
                    &view.date
                } else {
                    &view.clock
                };
                self.text(text, &self.fonts.clock, left, right + 1.0);
            }
        }
        Ok(())
    }

    fn round_caps(&self) -> Result<ID2D1StrokeStyle> {
        let props = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            dashCap: D2D1_CAP_STYLE_FLAT,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            miterLimit: 10.0,
            dashStyle: D2D1_DASH_STYLE_SOLID,
            dashOffset: 0.0,
        };
        // SAFETY: complete struct.
        unsafe { self.factory.CreateStrokeStyle(&props, None) }
    }

    /// wictop logo: dark squircle with a cyan-to-purple glowing pill and a white dot in the middle.
    fn brand(&self, cx: f32, cy: f32) -> Result<()> {
        let (cx, cy) = (self.snap(cx), self.snap(cy));
        draw_logo(self.dc, cx, cy, 15.0)
    }

    /// Custom logo from an image file (original colors, aspect fit in the default logo box). False if
    /// there is no image or the bitmap failed to create; the caller then uses the built-in logo.
    fn custom_logo(&self, cx: f32, cy: f32) -> bool {
        let Some(img) = super::logo::current() else {
            return false;
        };
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let size = D2D_SIZE_U {
            width: img.w,
            height: img.h,
        };
        let (l, t, r, b) = super::logo::fit_rect(cx, cy, CUSTOM_LOGO_PT, img.w, img.h);
        let dest = rect(l, t, r - l, b - t);
        // SAFETY: between BeginDraw and EndDraw; the buffer is w×h×4.
        unsafe {
            let Ok(target) = self.dc.cast::<ID2D1RenderTarget>() else {
                return false;
            };
            let Ok(bitmap) =
                target.CreateBitmap(size, Some(img.pixels.as_ptr().cast()), img.w * 4, &props)
            else {
                return false;
            };
            target.DrawBitmap(
                &bitmap,
                Some(&dest),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
        true
    }

    /// Windows 11 logo: four sharp squares in the bar text color (white on a dark bar, black on a light one).
    fn windows_logo(&self, cx: f32, cy: f32) {
        self.fg(1.0);
        for (x, y, side) in windows_logo_rects(cx, cy, self.scale) {
            self.fill(rect(x, y, side, side), 0.0);
        }
    }

    /// Two-line stat cell: 7.5 semibold label above a 10.5 value.
    fn stat_cell(&self, label: &str, value: Option<u8>, left: f32, right: f32) {
        let mid = self.height / 2.0;
        self.fg(0.60);
        let top = rect(left, (mid - 10.5).max(0.0), right - left, 10.0);
        let wide_l: Vec<u16> = label.encode_utf16().collect();
        // SAFETY: between BeginDraw and EndDraw.
        unsafe {
            self.dc.DrawText(
                &wide_l,
                &self.fonts.stat_label,
                &top,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
        self.fg(1.0);
        let val = value.map_or_else(|| "—".into(), |v| format!("{v}%"));
        let bot = rect(left, mid - 1.5, right - left, 12.0);
        let wide_v: Vec<u16> = val.encode_utf16().collect();
        // SAFETY: between BeginDraw and EndDraw.
        unsafe {
            self.dc.DrawText(
                &wide_v,
                &self.fonts.stat_value,
                &bot,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    /// Two-line 9 pt network cell ("↓ x" / "↑ y").
    fn stat_net(&self, down: &str, up: &str, left: f32, right: f32) {
        let mid = self.height / 2.0;
        let d = format!("↓ {down}");
        let u = format!("↑ {up}");
        let wide_d: Vec<u16> = d.encode_utf16().collect();
        let wide_u: Vec<u16> = u.encode_utf16().collect();
        let r_top = rect(left, (mid - 10.5).max(0.0), right - left, 11.0);
        let r_bot = rect(left, mid - 0.5, right - left, 11.0);
        self.fg(0.95);
        // SAFETY: between BeginDraw and EndDraw.
        unsafe {
            self.dc.DrawText(
                &wide_d,
                &self.fonts.stat_net,
                &r_top,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
        self.fg(0.70);
        // SAFETY: between BeginDraw and EndDraw.
        unsafe {
            self.dc.DrawText(
                &wide_u,
                &self.fonts.stat_net,
                &r_bot,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    /// Box in the text color with a "punched out" letter (in the bar background color).
    fn badge(&self, label: &str, left: f32, right: f32, cy: f32) {
        let top = self.snap(cy - BADGE_H / 2.0);
        self.fg(1.0);
        self.fill(rect(left, top, right - left, BADGE_H), 3.5);
        self.paint(self.knockout, 1.0);
        let wide: Vec<u16> = label.encode_utf16().collect();
        // SAFETY: between BeginDraw and EndDraw.
        unsafe {
            self.dc.DrawText(
                &wide,
                &self.fonts.badge,
                &rect(left, top, right - left, BADGE_H),
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    /// Two stacked toggles with their knobs at opposite ends.
    fn control(&self, cx: f32, cy: f32) -> Result<()> {
        let (cx, cy) = (self.snap(cx), self.snap(cy));
        self.fg(1.0);
        for (dy, knob) in [(-4.0, -1.0), (4.0, 1.0)] {
            let y = cy + dy;
            // SAFETY: between BeginDraw and EndDraw.
            unsafe {
                self.dc.DrawRoundedRectangle(
                    &rounded(rect(cx - 7.35, y - 2.7, 14.7, 5.4), 2.7),
                    &self.brush,
                    crate::tokens::ICON_STROKE,
                    None,
                );
                self.dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: point(cx + knob * 4.6, y),
                        radiusX: 1.9,
                        radiusY: 1.9,
                    },
                    &self.brush,
                );
            }
        }
        Ok(())
    }

    /// Simple AI robot icon: outlined rounded-square head, two eyes, small antenna. Line width
    /// `ICON_STROKE` like the other bar icons; color follows the bar text (light/dark).
    fn ai_robot(&self, cx: f32, cy: f32) -> Result<()> {
        let (cx, cy) = (self.snap(cx), self.snap(cy + 0.5));
        let caps = self.round_caps()?;
        self.fg(1.0);
        // SAFETY: between BeginDraw and EndDraw.
        unsafe {
            self.dc.DrawRoundedRectangle(
                &rounded(rect(cx - 6.0, cy - 3.2, 12.0, 9.4), 2.6),
                &self.brush,
                crate::tokens::ICON_STROKE,
                None,
            );
            self.dc.DrawLine(
                point(cx, cy - 3.2),
                point(cx, cy - 5.6),
                &self.brush,
                crate::tokens::ICON_STROKE,
                &caps,
            );
            for (x, y, r) in [
                (cx, cy - 6.0, 1.2),
                (cx - 2.4, cy + 1.4, 1.15),
                (cx + 2.4, cy + 1.4, 1.15),
            ] {
                self.dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: point(x, y),
                        radiusX: r,
                        radiusY: r,
                    },
                    &self.brush,
                );
            }
        }
        Ok(())
    }

    /// Wi-Fi fan: dot + three arcs; arcs above `lit` are dimmed. Disconnected: dimmed and struck through.
    fn fan(&self, cx: f32, cy: f32, lit: u8, offline: bool) -> Result<()> {
        let (cx, base) = (self.snap(cx), self.snap(cy) + 5.5);
        let caps = self.round_caps()?;
        let dim = 0.3;
        // SAFETY: the path is created and closed before drawing.
        unsafe {
            self.fg(if offline { dim } else { 1.0 });
            self.dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: point(cx, base - 1.0),
                    radiusX: 1.6,
                    radiusY: 1.6,
                },
                &self.brush,
            );
            for (i, radius) in [4.0f32, 7.2, 10.4].into_iter().enumerate() {
                let (dx, dy) = (radius * FRAC_1_SQRT_2, radius * FRAC_1_SQRT_2);
                let path = self.factory.CreatePathGeometry()?;
                let sink = path.Open()?;
                sink.BeginFigure(point(cx - dx, base - dy), D2D1_FIGURE_BEGIN_HOLLOW);
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: point(cx + dx, base - dy),
                    size: D2D_SIZE_F {
                        width: radius,
                        height: radius,
                    },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    arcSize: D2D1_ARC_SIZE_SMALL,
                });
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                sink.Close()?;
                self.fg(if !offline && (i as u8) < lit {
                    1.0
                } else {
                    dim
                });
                self.dc
                    .DrawGeometry(&path, &self.brush, crate::tokens::ICON_STROKE, &caps);
            }
            if offline {
                self.fg(1.0);
                self.dc.DrawLine(
                    point(cx - 6.0, base - 10.5),
                    point(cx + 6.0, base + 0.5),
                    &self.brush,
                    crate::tokens::ICON_STROKE,
                    &caps,
                );
            }
        }
        Ok(())
    }

    /// 21×11 battery with a terminal nub; the bolt or plug mark is cut out of the body with a gap.
    fn battery(&self, x: f32, cy: f32, status: &Status) -> Result<()> {
        let (level, tint, badge) = battery::look(status);
        let (x, top) = (self.snap(x), self.snap(cy - 5.5));
        let (cx, cy) = (x + 10.5, top + 5.5);
        let shape = match badge {
            Badge::None => None,
            Badge::Bolt => Some(self.polygons(
                &[&[
                    (1.3, -6.4),
                    (-3.7, 0.9),
                    (-0.4, 0.9),
                    (-1.3, 6.4),
                    (3.7, -0.9),
                    (0.4, -0.9),
                ]],
                cx,
                cy,
            )?),
            Badge::Plug => Some(self.polygons(
                &[
                    &[(-2.3, -5.2), (-1.0, -5.2), (-1.0, -2.0), (-2.3, -2.0)],
                    &[(1.0, -5.2), (2.3, -5.2), (2.3, -2.0), (1.0, -2.0)],
                    &[
                        (-3.3, -2.4),
                        (3.3, -2.4),
                        (3.3, 1.2),
                        (0.8, 3.0),
                        (-0.8, 3.0),
                        (-3.3, 1.2),
                    ],
                    &[(-0.8, 2.6), (0.8, 2.6), (0.8, 5.4), (-0.8, 5.4)],
                ],
                cx,
                cy,
            )?),
        };
        // SAFETY: PushLayer is paired with PopLayer; the mask is released after use.
        unsafe {
            if let Some(shape) = &shape {
                let mask =
                    self.halo_mask(shape, rect(x - 4.0, top - 8.0, BATTERY_W + 8.0, 27.0))?;
                let params = D2D1_LAYER_PARAMETERS1 {
                    contentBounds: rect(-1e6, -1e6, 2e6, 2e6),
                    geometricMask: ManuallyDrop::new(Some(mask)),
                    maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    maskTransform: Matrix3x2::identity(),
                    opacity: 1.0,
                    opacityBrush: ManuallyDrop::new(None),
                    layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                };
                self.dc.PushLayer(&params, None);
                drop(ManuallyDrop::into_inner(params.geometricMask));
            }
            self.fg(0.16);
            self.fill(rect(x, top, 21.0, 11.0), 3.2);
            self.fg(0.42);
            self.dc.DrawRoundedRectangle(
                &rounded(rect(x + 0.5, top + 0.5, 20.0, 10.0), 2.7),
                &self.brush,
                1.0,
                None,
            );
            self.fill(rect(x + 22.0, cy - 2.0, 2.5, 4.0), 1.0);
            match tint {
                Tint::Normal => self.fg(1.0),
                Tint::Low => self.paint(RED, 1.0),
                Tint::Saver => self.paint(YELLOW, 1.0),
            }
            let fill = 18.0 * level;
            if fill > 0.0 {
                self.fill(rect(x + 1.5, top + 1.5, fill.max(1.5), 8.0), 2.0);
            }
            if let Some(shape) = &shape {
                self.dc.PopLayer();
                self.fg(1.0);
                self.dc.FillGeometry(shape, &self.brush, None);
            }
        }
        Ok(())
    }

    /// Shape from a closed polygon, relative to (cx, cy).
    fn polygons(&self, figures: &[&[(f32, f32)]], cx: f32, cy: f32) -> Result<ID2D1PathGeometry> {
        // SAFETY: the sink is closed before the path is used.
        unsafe {
            let path = self.factory.CreatePathGeometry()?;
            let sink = path.Open()?;
            sink.SetFillMode(D2D1_FILL_MODE_WINDING);
            for figure in figures {
                let (first, rest) = figure.split_first().expect("empty polygon");
                sink.BeginFigure(point(cx + first.0, cy + first.1), D2D1_FIGURE_BEGIN_FILLED);
                let rest: Vec<Vector2> = rest.iter().map(|p| point(cx + p.0, cy + p.1)).collect();
                sink.AddLines(&rest);
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            }
            sink.Close()?;
            Ok(path)
        }
    }

    /// `area` minus a ±1.3 px rim around `shape`: the gap around the mark.
    fn halo_mask(&self, shape: &ID2D1PathGeometry, area: D2D_RECT_F) -> Result<ID2D1Geometry> {
        // SAFETY: every sink is closed before its path is used.
        unsafe {
            let outline = self.factory.CreatePathGeometry()?;
            let sink = outline.Open()?;
            shape.Widen(2.6, None, None, 0.05, &sink)?;
            sink.Close()?;
            let mask = self.factory.CreatePathGeometry()?;
            let sink = mask.Open()?;
            self.factory
                .CreateRectangleGeometry(&area)?
                .CombineWithGeometry(&outline, D2D1_COMBINE_MODE_EXCLUDE, None, 0.05, &sink)?;
            sink.Close()?;
            mask.cast()
        }
    }
}

#[cfg(test)]
mod logo_tests {
    use super::*;

    #[test]
    fn windows_logo_edges_are_on_the_pixel_grid_and_symmetric() {
        for scale in [1.0f32, 1.25, 1.5, 2.0] {
            let r = windows_logo_rects(12.0, 12.0, scale);
            for (x, y, side) in r {
                for v in [x, y, x + side, y + side] {
                    let px = v * scale;
                    assert!(
                        (px - px.round()).abs() < 1e-3,
                        "edge {v} is not on a pixel at {scale}"
                    );
                }
            }
            let gap = (r[1].0 - (r[0].0 + r[0].2)) * scale;
            assert!(gap >= 1.0 - 1e-3, "gap of {gap} pixels at {scale}");
            assert!((r[0].2 - r[1].2).abs() < 1e-6 && (r[0].2 - r[3].2).abs() < 1e-6);
        }
    }
}

#[cfg(test)]
mod startup_tests {
    use super::*;
    use crate::theme::Material;

    /// Left side of the bar after boot: no active window (formerly empty) vs with the desktop fallback.
    fn view(with_fallback: bool) -> View {
        let mut apps = super::super::app::Apps::default();
        if with_fallback {
            apps.ensure_name(windows::Win32::Foundation::HWND::default());
        }
        let titles = if apps.name.is_empty() {
            Vec::new()
        } else {
            super::super::appmenu::detect(
                windows::Win32::Foundation::HWND::default(),
                &apps.exe(),
                apps.shell,
            )
            .titles
        };
        View {
            app: apps.name,
            titles,
            ..Default::default()
        }
    }

    fn slots(v: &View) -> Vec<Slot> {
        let config = Config::default();
        let fonts = Fonts::new(&config).expect("font");
        arrange(
            &fonts,
            &config,
            v,
            &layout::DEFAULT_ORDER,
            1200.0,
            0.0,
            false,
        )
    }

    #[test]
    fn fallback_fills_left_side_after_boot() {
        let empty = slots(&view(false));
        assert!(!empty.iter().any(|s| s.item == Item::App));
        let filled = view(true);
        assert_eq!(filled.app, "Explorer");
        assert!(!filled.titles.is_empty());
        let s = slots(&filled);
        assert!(s.iter().any(|s| s.item == Item::App));
        assert!(s.iter().any(|s| matches!(s.item, Item::Title(_))));
    }

    /// Two bar states to PNG: `./build.sh test --release -- --ignored render_bar --nocapture`
    #[test]
    #[ignore]
    fn render_bar_startup_states() {
        let config = Config::default();
        let fonts = Fonts::new(&config).expect("font");
        let look = BarLook {
            material: Material::Solid,
            dark: true,
            fill: (Rgb(30, 30, 34), 1.0),
            text: (Rgb(240, 240, 240), 1.0),
            border: (Rgb(70, 70, 70), 1.0),
            highlight: 0.2,
            capsule: false,
        };
        let (w, h) = (900u32, 28u32);
        let views = [view(false), view(true)];
        crate::testutil::render_png("wictop-bar-startup.png", w, h * 2, |dc| {
            for (i, v) in views.iter().enumerate() {
                let slots = slots_for(&fonts, &config, v, w as f32);
                let frame = Frame {
                    config: &config,
                    look: &look,
                    view: v,
                    slots: &slots,
                    open: None,
                    dragging: None,
                    width: w as f32,
                    height: h as f32,
                    scale: 1.0,
                    clock_in_notch: false,
                };
                // SAFETY: the transform is shifted for row i and then restored.
                unsafe {
                    let mut base = Matrix3x2::default();
                    dc.GetTransform(&mut base);
                    dc.SetTransform(&Matrix3x2::translation(0.0, (i as u32 * h) as f32));
                    let _ = paint(dc, &fonts, &frame);
                    dc.SetTransform(&base);
                }
            }
        });
    }

    /// Reveal frames 0..420 ms (left column Classic/acrylic, right Clear without background). The background
    /// is full from the first frame; real blur/acrylic does not exist offscreen (simulated as a color layer).
    /// `./build.sh test --release -- --ignored render_reveal --nocapture`
    #[test]
    #[ignore]
    fn render_reveal_frames() {
        use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
        use windows::Win32::Graphics::Direct2D::{
            D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_LAYER_OPTIONS1_NONE, D2D1_LAYER_PARAMETERS1,
        };
        let config = Config::default();
        let fonts = Fonts::new(&config).expect("font");
        let v = view(true);
        let (w, h) = (520u32, 28u32);
        let slots = slots_for(&fonts, &config, &v, w as f32);
        let looks = [
            BarLook {
                material: Material::Acrylic(Rgb(0x14, 0x14, 0x14), 0.38),
                dark: true,
                fill: (Rgb(0, 0, 0), 0.0),
                text: (Rgb(245, 245, 245), 1.0),
                border: (Rgb(0, 0, 0), 0.0),
                highlight: 0.2,
                capsule: false,
            },
            BarLook {
                material: Material::Clear,
                dark: true,
                fill: (Rgb(0, 0, 0), 0.0),
                text: (Rgb(245, 245, 245), 1.0),
                border: (Rgb(0, 0, 0), 0.0),
                highlight: 0.2,
                capsule: true,
            },
        ];
        crate::testutil::render_png("wictop-reveal-frames.png", w * 2, h * 8, |dc| unsafe {
            let sky = dc
                .CreateSolidColorBrush(&color(Rgb(120, 175, 225), 1.0), None)
                .unwrap();
            for (col, look) in looks.iter().enumerate() {
                for k in 0..8 {
                    let ms = k as f32 * 450.0 / 7.0;
                    let items = crate::hello::reveal(ms, false);
                    let slide = -crate::hello::REVEAL_SLIDE * (1.0 - items);
                    let (x, y) = (col as f32 * w as f32, k as f32 * h as f32);
                    let cell = D2D_RECT_F {
                        left: x,
                        top: y,
                        right: x + w as f32,
                        bottom: y + h as f32,
                    };
                    dc.PushAxisAlignedClip(&cell, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                    dc.FillRectangle(&cell, &sky);
                    if let Material::Acrylic(t, a) = look.material {
                        let tint = dc.CreateSolidColorBrush(&color(t, a), None).unwrap();
                        dc.FillRectangle(&cell, &tint);
                    }
                    let params = D2D1_LAYER_PARAMETERS1 {
                        contentBounds: D2D_RECT_F {
                            left: -1e6,
                            top: -1e6,
                            right: 1e6,
                            bottom: 1e6,
                        },
                        geometricMask: std::mem::ManuallyDrop::new(None),
                        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        maskTransform: Matrix3x2::identity(),
                        opacity: items,
                        opacityBrush: std::mem::ManuallyDrop::new(None),
                        layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                    };
                    dc.PushLayer(&params, None);
                    let mut base = Matrix3x2::default();
                    dc.GetTransform(&mut base);
                    dc.SetTransform(&Matrix3x2::translation(x, y + slide));
                    let frame = Frame {
                        config: &config,
                        look,
                        view: &v,
                        slots: &slots,
                        open: None,
                        dragging: None,
                        width: w as f32,
                        height: h as f32,
                        scale: 1.0,
                        clock_in_notch: false,
                    };
                    let _ = paint(dc, &fonts, &frame);
                    dc.SetTransform(&base);
                    dc.PopLayer();
                    dc.PopAxisAlignedClip();
                }
            }
        });
    }

    /// Bar left side (Windows logo) light/dark x Classic/Clear:
    /// `./build.sh test --release -- --ignored render_logo --nocapture`
    #[test]
    #[ignore]
    fn render_logo_left() {
        let mut config = Config::default();
        config.bar.logo = Logo::Windows;
        let fonts = Fonts::new(&config).expect("font");
        let v = view(true);
        let cases = [
            (true, false, "Classic dark"),
            (false, false, "Classic light"),
            (true, true, "Clear dark"),
            (false, true, "Clear light"),
        ];
        let (w, h) = (300u32, 28u32);
        crate::testutil::render_png("wictop-logo-left.png", w, h * 4, |dc| unsafe {
            for (i, (dark, clear, _)) in cases.iter().enumerate() {
                let (bg, ink) = if *dark {
                    (Rgb(34, 36, 44), Rgb(245, 245, 245))
                } else {
                    (Rgb(226, 228, 232), Rgb(20, 20, 20))
                };
                let look = BarLook {
                    material: crate::theme::Material::Solid,
                    dark: *dark,
                    fill: (bg, if *clear { 0.55 } else { 1.0 }),
                    text: (ink, 1.0),
                    border: (Rgb(0, 0, 0), 0.0),
                    highlight: 0.2,
                    capsule: *clear,
                };
                let slots = slots_for(&fonts, &config, &v, w as f32);
                let frame = Frame {
                    config: &config,
                    look: &look,
                    view: &v,
                    slots: &slots,
                    open: None,
                    dragging: None,
                    width: w as f32,
                    height: h as f32,
                    scale: 1.0,
                    clock_in_notch: false,
                };
                let mut base = Matrix3x2::default();
                dc.GetTransform(&mut base);
                let top = (i as u32 * h) as f32;
                dc.PushAxisAlignedClip(
                    &rect(0.0, top, w as f32, h as f32),
                    windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
                dc.SetTransform(&Matrix3x2::translation(0.0, top));
                let _ = paint(dc, &fonts, &frame);
                dc.SetTransform(&base);
                dc.PopAxisAlignedClip();
            }
        });
    }

    /// Main bar with all icons at DPI 100/125/150 (dark then light), to PNG, for checking
    /// icon line weight: `./build.sh test --release -- --ignored render_bar_icon_dpi`
    #[test]
    #[ignore]
    fn render_bar_icon_dpi() {
        let config = Config::default();
        let fonts = Fonts::new(&config).expect("font");
        let v = view(true);
        let scales = [1.0f32, 1.25, 1.5];
        let (w, h, row_h) = (900.0f32, 28.0f32, 42u32);
        crate::testutil::render_png(
            "wictop-bar-icon-dpi.png",
            (w * 1.5) as u32,
            row_h * 6,
            |dc| unsafe {
                for (i, (dark, scale)) in [true, false]
                    .iter()
                    .flat_map(|d| scales.iter().map(move |s| (*d, *s)))
                    .enumerate()
                {
                    let (bg, ink) = if dark {
                        (Rgb(34, 36, 44), Rgb(245, 245, 245))
                    } else {
                        (Rgb(226, 228, 232), Rgb(20, 20, 20))
                    };
                    let look = BarLook {
                        material: crate::theme::Material::Solid,
                        dark,
                        fill: (bg, 1.0),
                        text: (ink, 1.0),
                        border: (Rgb(0, 0, 0), 0.0),
                        highlight: 0.2,
                        capsule: false,
                    };
                    let slots = slots_for(&fonts, &config, &v, w);
                    let frame = Frame {
                        config: &config,
                        look: &look,
                        view: &v,
                        slots: &slots,
                        open: None,
                        dragging: None,
                        width: w,
                        height: h,
                        scale,
                        clock_in_notch: false,
                    };
                    let mut base = Matrix3x2::default();
                    dc.GetTransform(&mut base);
                    let top = (i as u32 * row_h) as f32;
                    dc.PushAxisAlignedClip(
                        &rect(0.0, top, w * 1.5, row_h as f32),
                        windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    );
                    dc.SetTransform(&Matrix3x2 {
                        M11: scale,
                        M22: scale,
                        M31: 0.0,
                        M32: top,
                        ..Default::default()
                    });
                    let _ = paint(dc, &fonts, &frame);
                    dc.SetTransform(&base);
                    dc.PopAxisAlignedClip();
                }
            },
        );
    }

    /// AI robot icon in the bar (light/dark, without and with the Clear capsule), to PNG.
    /// `./build.sh test --release -- --ignored render_ai_icon --nocapture`
    #[test]
    #[ignore]
    fn render_ai_icon() {
        let config = Config::default();
        let fonts = Fonts::new(&config).expect("font");
        let v = view(true);
        let cases = [(true, false), (false, false), (true, true), (false, true)];
        let (w, h) = (900u32, 28u32);
        crate::testutil::render_png("wictop-ai-icon.png", w, h * 4, |dc| unsafe {
            for (i, (dark, clear)) in cases.iter().enumerate() {
                let (bg, ink) = if *dark {
                    (Rgb(34, 36, 44), Rgb(245, 245, 245))
                } else {
                    (Rgb(226, 228, 232), Rgb(20, 20, 20))
                };
                let look = BarLook {
                    material: crate::theme::Material::Solid,
                    dark: *dark,
                    fill: (bg, if *clear { 0.55 } else { 1.0 }),
                    text: (ink, 1.0),
                    border: (Rgb(0, 0, 0), 0.0),
                    highlight: 0.2,
                    capsule: *clear,
                };
                let slots = slots_for(&fonts, &config, &v, w as f32);
                assert!(
                    slots.iter().any(|s| s.item == Item::Search),
                    "AI icon slot exists"
                );
                let frame = Frame {
                    config: &config,
                    look: &look,
                    view: &v,
                    slots: &slots,
                    open: None,
                    dragging: None,
                    width: w as f32,
                    height: h as f32,
                    scale: 1.0,
                    clock_in_notch: false,
                };
                let mut base = Matrix3x2::default();
                dc.GetTransform(&mut base);
                let top = (i as u32 * h) as f32;
                dc.PushAxisAlignedClip(
                    &rect(0.0, top, w as f32, h as f32),
                    windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
                dc.SetTransform(&Matrix3x2::translation(0.0, top));
                let _ = paint(dc, &fonts, &frame);
                dc.SetTransform(&base);
                dc.PopAxisAlignedClip();
            }
        });
    }

    fn slots_for(fonts: &Fonts, config: &Config, v: &View, width: f32) -> Vec<Slot> {
        arrange(fonts, config, v, &layout::DEFAULT_ORDER, width, 0.0, false)
    }
}
