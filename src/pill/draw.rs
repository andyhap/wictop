//! Draws the pill. Logical pixels inside the pill window; the shape comes from `shape`, content per state.

use std::collections::VecDeque;
use std::f32::consts::FRAC_PI_2;
use std::sync::Arc;

use windows::core::{w, Interface, Result, HSTRING};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_F,
    D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1BitmapBrush, ID2D1DeviceContext, ID2D1Factory, ID2D1PathGeometry, ID2D1RenderTarget,
    ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE,
    D2D1_ARC_SIZE_SMALL, D2D1_BITMAP_PROPERTIES, D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_CUSTOM,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_LINE_JOIN_ROUND, D2D1_STROKE_STYLE_PROPERTIES,
    D2D1_SWEEP_DIRECTION_CLOCKWISE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS,
    DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows_numerics::{Matrix3x2, Vector2};

use super::calendar::{self, Calendar, Labels};
use super::clipboard::{self, History};
use super::icons::{self, Icon};
use super::lyrics::{self, LyricLine};
use super::media::{format_time, Repeat, Track, ART};
use super::notices::Notice;
use super::shape::{Area, Shape, ISLAND_HEADER};
use super::shelf::Shelf;
use super::state::{Mode, Tab};
use super::sysmon::{self, SysMon};
use super::timer::{self, Timer};
use crate::bar::battery::Status;
use crate::bar::privacy::Privacy;
use crate::config::{Rgb, Text};
use crate::render::{color, font_family};
use crate::system::tray::TrayIcon;
use crate::ui_util::{rect, rounded_clamped as round};

const ICON_VOLUME: &str = "\u{E767}";
const ICON_MUTE: &str = "\u{E74F}";
const ICON_BRIGHTNESS: &str = "\u{E706}";
const ICON_CAPS: &str = "\u{E752}";
const ICON_CHECK: &str = "\u{E73E}";
const ICON_PLAY: &str = "\u{E768}";
const ICON_PAUSE: &str = "\u{E769}";
const ICON_STOP: &str = "\u{E71A}";
const ICON_BELL: &str = "\u{EA8F}";
const ICON_MUSIC: &str = "\u{E8D6}";
const ICON_CHEVRON_LEFT: &str = "\u{E76B}";
const ICON_CHEVRON_RIGHT: &str = "\u{E76C}";
const ICON_FILE: &str = "\u{E7C3}";
const ICON_FOLDER: &str = "\u{E8B7}";
const WHITE: Rgb = Rgb(255, 255, 255);
/// Weekends in the Calendar tab: white with a pink tint.
const WEEKEND: Rgb = Rgb(0xFF, 0x8A, 0x80);
const GREEN: Rgb = Rgb(0x30, 0xD1, 0x58);
const ORANGE: Rgb = Rgb(0xFF, 0x95, 0x00);
const BLUE: Rgb = Rgb(0x0A, 0x84, 0xFF);
const RED: Rgb = Rgb(0xFF, 0x45, 0x3A);
/// Split lyrics view: width of the player panel on the left (same as the normal panel body), active line
/// font size, its single-line height, scale of other lines, line spacing, and maximum lines for the
/// active line.
const SPLIT_LEFT_W: f32 = 300.0;
const LYRIC_FONT: f32 = 15.0;
const LYRIC_LH: f32 = 20.0;
const LYRIC_SIDE_SCALE: f32 = 0.82;
const LYRIC_GAP: f32 = 7.0;
const LYRIC_MAX_LINES: u32 = 2;
/// Fade distance at the top and bottom edges of the lyrics column.
const LYRIC_EDGE_FADE: f32 = 26.0;
/// Height of the open panel's content block, centered in the area (`shape::OPEN_BODY_MIN` = 122 pt).
const OPEN_BLOCK: f32 = 112.0;

/// Clickable spots in the open panel.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    Tab(Tab),
    Gear,
    Clear,
    Lyrics,
    Shuffle,
    Previous,
    PlayPause,
    Next,
    Repeat,
    Seek,
    Slider,
    TimerPreset(u32),
    TimerSub,
    TimerToggle,
    TimerStop,
    TimerAdd,
    ClipRow(usize),
    ShelfItem(usize),
    CalPrev,
    CalNext,
    CalToday,
    /// Date grid: swallows clicks so they are not treated as empty clicks (which close the panel).
    CalGrid,
    /// Split lyrics column: swallows clicks so they are not treated as empty clicks (which close the panel).
    LyricCol,
    /// One lyric line (index): click = seek to its time.
    LyricLine(usize),
    /// Clock (closed notch or panel home): opens the Notification Center.
    Clock,
}

pub struct Fonts {
    title: IDWriteTextFormat,
    title_center: IDWriteTextFormat,
    body: IDWriteTextFormat,
    body_center: IDWriteTextFormat,
    small: IDWriteTextFormat,
    small_center: IDWriteTextFormat,
    small_right: IDWriteTextFormat,
    /// Calendar tab (slightly larger than other pill text for readability).
    cal_title: IDWriteTextFormat,
    cal_head: IDWriteTextFormat,
    cal_day: IDWriteTextFormat,
    cal_today: IDWriteTextFormat,
    right: IDWriteTextFormat,
    icon: IDWriteTextFormat,
    icon_big: IDWriteTextFormat,
    icon_xl: IDWriteTextFormat,
    large: IDWriteTextFormat,
    timer_big: IDWriteTextFormat,
    /// Split lyric lines (semibold, 15 pt): one line with ellipsis, plus a wrapping one for the active line.
    lyric_one: IDWriteTextFormat,
    lyric_wrap: IDWriteTextFormat,
    /// For measuring lyric line wrapping (`fit_lines`).
    factory: IDWriteFactory,
    color: Rgb,
}

impl Fonts {
    pub fn new(text: &Text) -> Result<Self> {
        // SAFETY: shared DirectWrite factory; the strings live for the duration of the call.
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
                title_center: format(&family, semi, 12.5, center)?,
                body: format(&family, normal, 11.5, leading)?,
                body_center: format(&family, normal, 11.5, center)?,
                small: format(&family, normal, 10.5, leading)?,
                small_center: format(&family, normal, 10.0, center)?,
                small_right: format(&family, normal, 10.5, trailing)?,
                cal_title: format(&family, semi, 14.0, leading)?,
                cal_head: format(&family, semi, 10.5, center)?,
                cal_day: format(&family, normal, 12.5, center)?,
                cal_today: format(&family, semi, 12.5, center)?,
                right: format(&family, normal, 12.0, trailing)?,
                icon: format(&icons, normal, 13.0, center)?,
                icon_big: format(&icons, normal, 17.0, center)?,
                icon_xl: format(&icons, normal, 24.0, center)?,
                large: format(&family, semi, 30.0, leading)?,
                timer_big: format(&family, semi, 20.0, leading)?,
                lyric_one: format(&family, semi, LYRIC_FONT, leading)?,
                lyric_wrap: {
                    let f = format(&family, semi, LYRIC_FONT, leading)?;
                    f.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
                    f
                },
                factory: factory.clone(),
                // Pill content is always white on black, whatever the bar text color.
                color: WHITE,
            })
        }
    }
}

impl Fonts {
    /// Number of lines `text` takes when wrapped at `width` (at least 1).
    fn lines_of(&self, text: &str, width: f32) -> u32 {
        let wide: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: the layout is built from a live format; the output struct is complete.
        unsafe {
            let Ok(layout) = self
                .factory
                .CreateTextLayout(&wide, &self.lyric_wrap, width, 4000.0)
            else {
                return 1;
            };
            let mut m = DWRITE_TEXT_METRICS::default();
            if layout.GetMetrics(&mut m).is_err() {
                return 1;
            }
            m.lineCount.max(1)
        }
    }

    /// `text` wrapped at `width`, at most `max` lines, excess cut with an ellipsis. Returns the text to
    /// draw and its line count.
    fn fit_lines(&self, text: &str, width: f32, max: u32) -> (String, u32) {
        let n = self.lines_of(text, width);
        if n <= max {
            return (text.to_string(), n);
        }
        let chars: Vec<char> = text.chars().collect();
        let build = |k: usize| {
            format!(
                "{}\u{2026}",
                chars[..k].iter().collect::<String>().trim_end()
            )
        };
        let (mut lo, mut hi) = (0, chars.len());
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if self.lines_of(&build(mid), width) <= max {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        (build(lo), max)
    }
}

/// Horizontal span of the clock in the Media notch: between the art (left) and the equalizer (right).
pub fn clock_span(x: f32, cw: f32) -> (f32, f32) {
    (x + 30.0, (x + cw - 30.0).max(x + 30.0))
}

/// Content of one state in a transition (old or new).
#[derive(Clone, Copy)]
pub struct Layer {
    pub mode: Mode,
    pub area: Area,
    pub alpha: f32,
    pub scale: f32,
}

/// Split lyrics view state: when `on`, the Home tab draws the player left and the lyrics column right.
#[derive(Clone, Copy)]
pub struct Split<'a> {
    pub on: bool,
    pub lines: &'a [LyricLine],
    /// Scroll position (line index at the column center; fractional = scrolling).
    pub scroll: f32,
}

pub struct Scene<'a> {
    pub shape: Shape,
    /// Window center.
    pub cx: f32,
    pub fill: Rgb,
    pub opacity: f32,
    pub rim: f32,
    pub layers: [Layer; 2],
    pub track: Option<&'a Track>,
    pub notice: &'a Notice,
    /// (level, muted)
    pub volume: (f32, bool),
    pub battery: Option<Status>,
    /// Screen brightness 0..1 for the brightness HUD.
    pub brightness: f32,
    /// Caps Lock state for the Caps Lock HUD.
    pub caps_on: bool,
    /// Camera/microphone privacy dot.
    pub privacy: Privacy,
    /// Song position (ms) for the seek bar (interpolated or dragged).
    pub position_ms: u64,
    /// The cursor is hovering or dragging the seek bar (the track thickens from 3 to 5 pt).
    pub seek_hot: bool,
    /// Equalizer bar heights 0..1.
    pub bars: [f32; 4],
    pub tint: Rgb,
    /// (time, date) for the panel without music.
    pub clock: &'a (String, String),
    /// Active tab and the list of tabs enabled in the config.
    pub tab: Tab,
    pub tabs: &'a [Tab],
    /// Tab header in the notch's top strip (None for the island, which uses the top 28 pt of the Open area).
    pub notch_header: Option<Area>,
    /// Element under the cursor in the open panel.
    pub hover_hit: Option<Hit>,
    /// Current time (GetTickCount64 ms) for the timer and clipboard flash.
    pub now_ms: u64,
    pub timer: &'a Timer,
    pub clipboard: &'a History,
    pub shelf: &'a Shelf,
    pub sysmon: &'a SysMon,
    pub calendar: &'a Calendar,
    pub cal_labels: &'a Labels,
    pub lyrics_on: bool,
    pub lyric: lyrics::Row<'a>,
    /// Split lyrics view (lyrics column right of the player).
    pub split: Split<'a>,
    /// Bar clock moved into the notch: (full for Idle, short for Media).
    pub bar_clock: Option<&'a String>,
    /// First greeting: (letters, stroke 0..1, fill 0..1); replaces the banner content when present.
    pub hello: Option<(&'a crate::hello::Script, f32, f32)>,
}

/// Album art as a brush, created once per song.
#[derive(Default)]
pub struct Cache {
    art: Option<(usize, ID2D1BitmapBrush)>,
    /// Last notification banner's app logo (key = pixel address).
    logo: Option<(usize, ID2D1BitmapBrush)>,
    /// Lyric line wrapping results: (text, pixel width, cut text, line count).
    fit: Vec<(String, u32, String, u32)>,
}

impl Cache {
    /// `Fonts::fit_lines` with a small cache (one DirectWrite measurement per line and width).
    fn fit(&mut self, fonts: &Fonts, text: &str, width: f32) -> (String, u32) {
        let w = width.round() as u32;
        if let Some(e) = self.fit.iter().find(|e| e.1 == w && e.0 == text) {
            return (e.2.clone(), e.3);
        }
        let (fitted, n) = fonts.fit_lines(text, width, LYRIC_MAX_LINES);
        if self.fit.len() >= 24 {
            self.fit.remove(0);
        }
        self.fit.push((text.to_string(), w, fitted.clone(), n));
        (fitted, n)
    }
}

/// Polyline (or closed polygon) from the `shape::outline` points.
fn polyline(
    factory: &ID2D1Factory,
    points: &[(f32, f32)],
    closed: bool,
) -> Result<ID2D1PathGeometry> {
    let v: Vec<Vector2> = points
        .iter()
        .map(|&(x, y)| Vector2 { X: x, Y: y })
        .collect();
    // SAFETY: the sink is closed before the geometry is used.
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
        // SAFETY: the brush belongs to this dc.
        unsafe { self.brush.SetColor(&color(c, alpha * self.fade)) }
    }

    fn text(&self, s: &str, format: &IDWriteTextFormat, r: D2D_RECT_F, alpha: f32) {
        self.text_color(s, format, r, self.fonts.color, alpha);
    }

    /// Header vector icon (tab, gear) centered in `r`, side 16 pt.
    fn shape(&self, icon: Icon, r: D2D_RECT_F, alpha: f32) {
        self.shape_color(icon, r, 16.0, self.fonts.color, alpha);
    }

    /// Vector icon of side `size` centered in `r`, colored `c`.
    fn shape_color(&self, icon: Icon, r: D2D_RECT_F, size: f32, c: Rgb, alpha: f32) {
        self.ink(c, alpha);
        let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
        if let Ok(pen) = icons::Pen::new(self.dc, self.brush) {
            let _ = pen.draw(icon, cx, cy, size);
        }
    }

    fn text_color(&self, s: &str, format: &IDWriteTextFormat, r: D2D_RECT_F, c: Rgb, alpha: f32) {
        self.ink(c, alpha);
        let wide: Vec<u16> = s.encode_utf16().collect();
        // Icons are emboldened (Atoll style: thicker, clean strokes); plain text is not.
        let f = self.fonts;
        let bold = [(&f.icon, 0.20), (&f.icon_big, 0.28), (&f.icon_xl, 0.38)]
            .into_iter()
            .find(|(i, _)| i.as_raw() == format.as_raw());
        if let Some((_, d)) = bold {
            // SAFETY: between BeginDraw and EndDraw.
            unsafe { crate::ui_util::draw_text_bold(self.dc, &wide, format, r, self.brush, d) };
            return;
        }
        // SAFETY: between BeginDraw and EndDraw.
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

    /// Orange progress ring (background track + clockwise arc from 12 o'clock).
    fn ring(&self, cx: f32, cy: f32, r: f32, stroke: f32, progress: f32, c: Rgb) {
        let ellipse = D2D1_ELLIPSE {
            point: Vector2 { X: cx, Y: cy },
            radiusX: r,
            radiusY: r,
        };
        self.ink(WHITE, 0.14);
        // SAFETY: between BeginDraw and EndDraw.
        unsafe {
            self.dc.DrawEllipse(&ellipse, self.brush, stroke, None);
            let frac = progress.clamp(0.0, 1.0);
            if frac <= 0.002 {
                return;
            }
            if frac >= 0.998 {
                self.ink(c, 1.0);
                self.dc.DrawEllipse(&ellipse, self.brush, stroke, None);
                return;
            }
            let Ok(factory) = self.dc.GetFactory() else {
                return;
            };
            let Ok(path) = factory.CreatePathGeometry() else {
                return;
            };
            let Ok(sink) = path.Open() else { return };
            let start_angle = -FRAC_PI_2;
            let end_angle = start_angle + std::f32::consts::TAU * frac;
            let start = Vector2 {
                X: cx + r * start_angle.cos(),
                Y: cy + r * start_angle.sin(),
            };
            let end = Vector2 {
                X: cx + r * end_angle.cos(),
                Y: cy + r * end_angle.sin(),
            };
            sink.BeginFigure(start, D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: end,
                size: D2D_SIZE_F {
                    width: r,
                    height: r,
                },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: if frac > 0.5 {
                    D2D1_ARC_SIZE_LARGE
                } else {
                    D2D1_ARC_SIZE_SMALL
                },
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            let _ = sink.Close();
            let style = factory
                .CreateStrokeStyle(
                    &D2D1_STROKE_STYLE_PROPERTIES {
                        startCap: D2D1_CAP_STYLE_ROUND,
                        endCap: D2D1_CAP_STYLE_ROUND,
                        lineJoin: D2D1_LINE_JOIN_ROUND,
                        miterLimit: 10.0,
                        ..Default::default()
                    },
                    None,
                )
                .ok();
            self.ink(c, 1.0);
            self.dc
                .DrawGeometry(&path, self.brush, stroke, style.as_ref());
        }
    }

    /// Rounded box with a dashed outline (dash 4/3, radius 14 for the empty Shelf).
    fn dashed_rect(&self, r: D2D_RECT_F, radius: f32) {
        // SAFETY: between BeginDraw and EndDraw.
        unsafe {
            let Ok(factory) = self.dc.GetFactory() else {
                return;
            };
            let dashes = [4.0f32, 3.0];
            let style = factory
                .CreateStrokeStyle(
                    &D2D1_STROKE_STYLE_PROPERTIES {
                        startCap: D2D1_CAP_STYLE_ROUND,
                        endCap: D2D1_CAP_STYLE_ROUND,
                        dashStyle: D2D1_DASH_STYLE_CUSTOM,
                        ..Default::default()
                    },
                    Some(&dashes),
                )
                .ok();
            self.ink(WHITE, 0.25);
            self.dc
                .DrawRoundedRectangle(&round(r, radius), self.brush, 1.25, style.as_ref());
        }
    }

    /// Filled sparkline inside box `r` (max 40 samples, `max_val` = top of scale).
    fn sparkline(&self, r: D2D_RECT_F, samples: &VecDeque<f32>, max_val: f32, c: Rgb) {
        if samples.len() < 2 {
            return;
        }
        let max_v = max_val.max(1.0);
        let w = (r.right - r.left).max(1.0);
        let h = (r.bottom - r.top).max(1.0);
        let n = samples.len();
        let step = w / (n - 1) as f32;
        let pts: Vec<Vector2> = samples
            .iter()
            .enumerate()
            .map(|(i, &v)| {
                let frac = (v / max_v).clamp(0.0, 1.0);
                Vector2 {
                    X: r.left + i as f32 * step,
                    Y: r.bottom - frac * h,
                }
            })
            .collect();
        // SAFETY: between BeginDraw and EndDraw.
        unsafe {
            let Ok(factory) = self.dc.GetFactory() else {
                return;
            };
            // Filled area under the curve.
            if let (Ok(fill), Some(first), Some(last)) =
                (factory.CreatePathGeometry(), pts.first(), pts.last())
            {
                if let Ok(sink) = fill.Open() {
                    sink.BeginFigure(
                        Vector2 {
                            X: first.X,
                            Y: r.bottom,
                        },
                        D2D1_FIGURE_BEGIN_FILLED,
                    );
                    sink.AddLines(&pts);
                    sink.AddLine(Vector2 {
                        X: last.X,
                        Y: r.bottom,
                    });
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    let _ = sink.Close();
                    self.ink(c, 0.28);
                    self.dc.FillGeometry(&fill, self.brush, None);
                }
            }
            // Line along the top of the curve.
            if let (Ok(line), Some((first, rest))) =
                (factory.CreatePathGeometry(), pts.split_first())
            {
                if let Ok(sink) = line.Open() {
                    sink.BeginFigure(*first, D2D1_FIGURE_BEGIN_HOLLOW);
                    sink.AddLines(rest);
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    let _ = sink.Close();
                    self.ink(c, 0.95);
                    self.dc.DrawGeometry(&line, self.brush, 1.5, None);
                }
            }
        }
    }

    fn fill(&self, r: D2D_RECT_F, radius: f32, c: Rgb, alpha: f32) {
        self.ink(c, alpha);
        // SAFETY: as above.
        unsafe { self.dc.FillRoundedRectangle(&round(r, radius), self.brush) }
    }

    /// Rounded album art, or a box with a music note when there is none.
    /// App logo (square PBGRA) in `r` with rounded corners; false on failure.
    fn logo(&self, cache: &mut Cache, icon: &TrayIcon, r: D2D_RECT_F, radius: f32) -> bool {
        let key = Arc::as_ptr(&icon.pixels) as *const u8 as usize;
        if cache.logo.as_ref().map(|c| c.0) != Some(key) {
            cache.logo = bitmap_brush(self.dc, &icon.pixels, icon.size)
                .ok()
                .map(|b| (key, b));
        }
        let Some((_, brush)) = &cache.logo else {
            return false;
        };
        let s = (r.right - r.left) / icon.size as f32;
        // SAFETY: the brush is created from the same device as dc.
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
        true
    }

    fn art(&self, cache: &mut Cache, track: Option<&Track>, r: D2D_RECT_F, radius: f32) {
        if let Some(pixels) = track.and_then(|t| t.art.as_ref()) {
            let key = Arc::as_ptr(pixels) as usize;
            if cache.art.as_ref().map(|c| c.0) != Some(key) {
                cache.art = art_brush(self.dc, pixels).ok().map(|b| (key, b));
            }
            if let Some((_, brush)) = &cache.art {
                let s = (r.right - r.left) / ART as f32;
                // SAFETY: the brush is created from the same device as dc.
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

    /// 22×11 battery icon filled to the percentage.
    fn battery(&self, x: f32, y: f32, s: Status) {
        let tint = if s.charging {
            GREEN
        } else if s.percent <= 20 && !s.plugged {
            RED
        } else {
            self.fonts.color
        };
        self.ink(self.fonts.color, 0.45);
        // SAFETY: between BeginDraw and EndDraw.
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
    bitmap_brush(dc, pixels, ART)
}

fn bitmap_brush(dc: &ID2D1DeviceContext, pixels: &[u8], side: u32) -> Result<ID2D1BitmapBrush> {
    let properties = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    let size = D2D_SIZE_U {
        width: side,
        height: side,
    };
    // SAFETY: the buffer is side×side×4.
    unsafe {
        let target = dc.cast::<ID2D1RenderTarget>()?;
        let bitmap =
            target.CreateBitmap(size, Some(pixels.as_ptr().cast()), side * 4, &properties)?;
        target.CreateBitmapBrush(&bitmap, None, None)
    }
}

/// Fills the shape and its rim; returns the brush used for the fill.
fn body(
    dc: &ID2D1DeviceContext,
    s: Shape,
    cx: f32,
    fill: Rgb,
    opacity: f32,
    rim_opacity: f32,
) -> Result<ID2D1SolidColorBrush> {
    // SAFETY: between BeginDraw and EndDraw.
    unsafe {
        let factory = dc.GetFactory()?;
        let (outline, _) = s.outline(cx);
        let brush = dc.CreateSolidColorBrush(&color(fill, opacity * s.alpha), None)?;
        dc.FillGeometry(&polyline(&factory, &outline, true)?, &brush, None);

        // Rim on the sides and bottom; on the top corners and top edge only for the island,
        // so a notch attached to the screen has no top line.
        if rim_opacity > 0.0 {
            let (rim, split) = s.grown(-0.5).outline(cx);
            brush.SetColor(&color(WHITE, rim_opacity * s.alpha));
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
                brush.SetColor(&color(WHITE, rim_opacity * s.alpha * cap));
                dc.DrawGeometry(&polyline(&factory, &top, false)?, &brush, 1.0, None);
            }
        }

        Ok(brush)
    }
}

/// Fast path while Media is idle: only the shape (inside the dirty area) and the equalizer bars.
/// `x`/`middle` = equalizer position exactly as in `content` (Mode::Media).
#[allow(clippy::too_many_arguments)]
pub fn paint_equalizer(
    dc: &ID2D1DeviceContext,
    fonts: &Fonts,
    scene: &Scene,
    x: f32,
    middle: f32,
) -> Result<()> {
    let s = scene.shape;
    if s.alpha <= 0.004 || s.width < 1.0 || s.height < 1.0 {
        return Ok(());
    }
    let brush = body(dc, s, scene.cx, scene.fill, scene.opacity, scene.rim)?;
    let p = Painter {
        dc,
        brush: &brush,
        fonts,
        fade: s.alpha,
    };
    p.equalizer(x, middle, 12.0, scene.bars, scene.tint);
    Ok(())
}

/// Draws the shape and its content; returns the clickable areas of the open panel.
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
    // SAFETY: between BeginDraw and EndDraw; Push/PopAxisAlignedClip are paired.
    unsafe {
        let brush = body(dc, s, scene.cx, scene.fill, scene.opacity, scene.rim)?;
        // Content must not spill outside the body while it is resizing.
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
    // 16 pt of room on the right while the privacy dot is on in closed states.
    let priv_pad = if s.privacy != Privacy::None && mode.closed() {
        16.0
    } else {
        0.0
    };
    let cw = (a.w - priv_pad).max(0.0);
    match mode {
        Mode::Hidden => {}
        Mode::Idle => {
            if let Some(full) = s.bar_clock {
                p.text(
                    full,
                    &fonts.title_center,
                    rect(a.x + 6.0, a.y, (cw - 12.0).max(0.0), a.h),
                    0.95,
                );
            }
        }
        Mode::Timer => {
            let prog = s.timer.progress(s.now_ms);
            p.ring(a.x + 15.0, middle, 6.0, 2.0, prog, ORANGE);
            let rem = timer::format_remaining(s.timer.remaining_ms(s.now_ms));
            p.text_color(
                &rem,
                &fonts.right,
                rect(a.x + 28.0, a.y, (cw - 38.0).max(0.0), a.h),
                ORANGE,
                0.95,
            );
        }
        Mode::Media => {
            p.art(
                cache,
                s.track,
                rect(a.x + 8.0, middle - 8.0, 16.0, 16.0),
                4.0,
            );
            p.equalizer(a.x + cw - 22.5, middle, 12.0, s.bars, s.tint);
            // The clock stays visible during playback: between the art and the equalizer.
            if let Some(short) = s.bar_clock {
                let (l, r) = clock_span(a.x, cw);
                p.text(short, &fonts.title_center, rect(l, a.y, r - l, a.h), 0.95);
            }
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
        Mode::Notice if s.hello.is_some() => {
            if let Some((script, write, alpha)) = s.hello {
                // `a` is only the part below the bar strip; center the writing in the whole visible notch
                // (screen edge to bottom edge), not just its lower part.
                let (top, height) = match s.notch_header {
                    Some(h) => (h.y, h.h + a.h),
                    None => (a.y, a.h),
                };
                let _ = script.draw(
                    p.dc,
                    rect(a.x, top, a.w, height),
                    write,
                    crate::hello::INK_HEIGHT,
                    WHITE,
                    alpha * p.fade,
                );
            }
        }
        Mode::Notice => {
            // Notch: the bar-height strip above the content must not stay empty (user request): it becomes
            // the banner header: app name on the left, "now" on the right.
            if let Some(h) = s.notch_header {
                let head = rect(a.x + 16.0, h.y, (a.w - 32.0).max(0.0), h.h);
                let app = if s.notice.app.is_empty() {
                    "Notification"
                } else {
                    s.notice.app.as_str()
                };
                p.text(
                    app,
                    &fonts.small,
                    rect(head.left, head.top, (a.w - 80.0).max(0.0), h.h),
                    0.6,
                );
                p.text("now", &fonts.small_right, head, 0.5);
            }
            let y = a.y + ((a.h - 54.0) / 2.0).max(0.0);
            let icon = rect(a.x + 12.0, y + 11.0, 32.0, 32.0);
            // Sending app's logo when Windows provides one; otherwise a bell.
            let drawn = s
                .notice
                .icon
                .as_ref()
                .is_some_and(|ic| p.logo(cache, ic, icon, 7.5));
            if !drawn {
                p.fill(icon, 16.0, fonts.color, 0.14);
                p.text(ICON_BELL, &fonts.icon, icon, 1.0);
            }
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
            // Tab header: the notch puts it in the top bar strip; the island in the top 28 pt of the card.
            let (header, body) = match s.notch_header {
                Some(h) => (h, a),
                None => (
                    Area {
                        x: a.x,
                        y: a.y,
                        w: a.w,
                        h: ISLAND_HEADER,
                    },
                    Area {
                        x: a.x,
                        y: a.y + ISLAND_HEADER,
                        w: a.w,
                        h: (a.h - ISLAND_HEADER).max(0.0),
                    },
                ),
            };
            draw_header(p, s, header, &mut hits);
            match s.tab {
                Tab::Home => draw_home(p, cache, s, body, speaker, shown, &mut hits),
                Tab::Timer => draw_timer_tab(p, s, body, &mut hits),
                Tab::Clipboard => draw_clipboard_tab(p, s, body, &mut hits),
                Tab::Shelf => draw_shelf_tab(p, s, body, &mut hits),
                Tab::System => draw_system_tab(p, s, body),
                Tab::Calendar => draw_calendar_tab(p, s, body, &mut hits),
            }
        }
    }
    // Privacy dot at the right edge of the pill while the camera or microphone is in use.
    if let Some(col) = s.privacy.color() {
        if mode.closed() {
            p.dot(a.x + a.w - 11.0, middle, 3.0, col, 1.0);
        }
    }
    hits
}

fn tab_icon(tab: Tab) -> Icon {
    match tab {
        Tab::Home => Icon::Home,
        Tab::Timer => Icon::Timer,
        Tab::Clipboard => Icon::Clipboard,
        Tab::Shelf => Icon::Shelf,
        Tab::System => Icon::System,
        Tab::Calendar => Icon::Calendar,
    }
}

fn draw_header(p: &Painter, s: &Scene, h: Area, hits: &mut Vec<(Hit, D2D_RECT_F)>) {
    let cy = h.y + h.h / 2.0;
    let chip_y = cy - 10.0;
    for (idx, &tab) in s.tabs.iter().enumerate() {
        let tx = h.x + 12.0 + idx as f32 * 31.0;
        let r = rect(tx, chip_y, 28.0, 20.0);
        let selected = tab == s.tab;
        let hovered = s.hover_hit == Some(Hit::Tab(tab));
        if selected {
            p.fill(r, 10.0, WHITE, 0.15);
        } else if hovered {
            p.fill(r, 10.0, WHITE, 0.09);
        }
        let alpha = if selected { 1.0 } else { 0.65 };
        p.shape(tab_icon(tab), r, alpha);
        hits.push((Hit::Tab(tab), r));
    }

    // Gear button on the right (opens config.toml).
    let gear_r = rect(h.x + h.w - 12.0 - 28.0, chip_y, 28.0, 20.0);
    if s.hover_hit == Some(Hit::Gear) {
        p.fill(gear_r, 10.0, WHITE, 0.12);
    }
    p.shape(Icon::Gear, gear_r, 0.78);
    hits.push((Hit::Gear, gear_r));

    // "Clear" button next to the Gear on a non-empty Clipboard or Shelf tab.
    let show_clear = (s.tab == Tab::Clipboard && !s.clipboard.entries.is_empty())
        || (s.tab == Tab::Shelf && !s.shelf.items.is_empty());
    if show_clear {
        let clear_r = rect(gear_r.left - 44.0, chip_y, 40.0, 18.0);
        let alpha = if s.hover_hit == Some(Hit::Clear) {
            0.16
        } else {
            0.09
        };
        p.fill(clear_r, 9.0, WHITE, alpha);
        p.text("Clear", &p.fonts.small_center, clear_r, 0.85);
        hits.push((Hit::Clear, clear_r));
    }
}

fn draw_home(
    p: &Painter,
    cache: &mut Cache,
    s: &Scene,
    a: Area,
    speaker: &str,
    shown: f32,
    hits: &mut Vec<(Hit, D2D_RECT_F)>,
) {
    let fonts = p.fonts;
    // Split lyrics: the player takes the left 300 pt (same layout as the normal panel), lyrics on the right.
    let full = a;
    let split = s.split.on && s.track.is_some() && a.w >= SPLIT_LEFT_W + 120.0;
    let a = if split {
        Area {
            w: SPLIT_LEFT_W,
            ..a
        }
    } else {
        a
    };
    let (x, w) = (a.x, a.w);
    let y = a.y + ((a.h - OPEN_BLOCK) / 2.0).max(0.0);
    match s.track {
        Some(track) => {
            p.art(cache, Some(track), rect(x + 14.0, y + 4.0, 40.0, 40.0), 9.0);
            let text_w = w - 64.0 - 38.0;
            p.text(
                &track.title,
                &fonts.title,
                rect(x + 64.0, y + 6.0, text_w, 18.0),
                1.0,
            );
            if s.lyrics_on && !split {
                let (line, tint, alpha) = match s.lyric {
                    lyrics::Row::Line(l) => (l, s.tint, 0.95),
                    lyrics::Row::Artist => (track.artist.as_str(), WHITE, 0.65),
                    lyrics::Row::Notice(n) => (n, WHITE, 0.65),
                };
                p.text_color(
                    line,
                    &fonts.body,
                    rect(x + 64.0, y + 24.0, text_w, 16.0),
                    tint,
                    alpha,
                );
            } else {
                p.text(
                    &track.artist,
                    &fonts.body,
                    rect(x + 64.0, y + 24.0, text_w, 16.0),
                    0.65,
                );
            }
            if track.playing {
                p.equalizer(x + w - 29.5, y + 24.0, 14.0, s.bars, s.tint);
            }

            let seek_cy = y + 60.0;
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
                8.0
            } else {
                6.0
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

            let ty = y + 92.0;
            let play = if track.playing {
                Icon::Pause
            } else {
                Icon::Play
            };
            let rep_icon = if track.repeat == Repeat::Track {
                Icon::RepeatOne
            } else {
                Icon::Repeat
            };
            let show_sr = track.can_shuffle || track.can_repeat;
            let cx = x + w / 2.0;
            let draw_btn = |hits: &mut Vec<(Hit, D2D_RECT_F)>,
                            hit: Hit,
                            icon: Icon,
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
                p.shape_color(icon, r, if big { 30.0 } else { 20.0 }, col, alpha);
                if active && enabled {
                    p.dot(cx + dx, ty + 11.5, 1.5, s.tint, 1.0);
                }
                if enabled {
                    hits.push((hit, r));
                }
            };
            if show_sr {
                draw_btn(
                    hits,
                    Hit::Lyrics,
                    Icon::Lyrics,
                    -126.0,
                    false,
                    true,
                    s.lyrics_on,
                );
                draw_btn(
                    hits,
                    Hit::Shuffle,
                    Icon::Shuffle,
                    -84.0,
                    false,
                    track.can_shuffle,
                    track.shuffle,
                );
                draw_btn(
                    hits,
                    Hit::Previous,
                    Icon::Previous,
                    -42.0,
                    false,
                    true,
                    false,
                );
                draw_btn(hits, Hit::PlayPause, play, 0.0, true, true, false);
                draw_btn(hits, Hit::Next, Icon::Next, 42.0, false, true, false);
                draw_btn(
                    hits,
                    Hit::Repeat,
                    rep_icon,
                    84.0,
                    false,
                    track.can_repeat,
                    track.repeat != Repeat::None,
                );
            } else {
                draw_btn(
                    hits,
                    Hit::Lyrics,
                    Icon::Lyrics,
                    -100.0,
                    false,
                    true,
                    s.lyrics_on,
                );
                draw_btn(
                    hits,
                    Hit::Previous,
                    Icon::Previous,
                    -50.0,
                    false,
                    true,
                    false,
                );
                draw_btn(hits, Hit::PlayPause, play, 0.0, true, true, false);
                draw_btn(hits, Hit::Next, Icon::Next, 50.0, false, true, false);
            }
            if split {
                draw_lyric_column(p, cache, s, full, hits);
            }
        }
        None => {
            let (time, date) = s.clock;
            hits.push((Hit::Clock, rect(x + 16.0, y, w * 0.6, 58.0)));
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

/// Lyrics column right of the player: active line white, bold and large (max 2 lines); other lines smaller
/// and dimmer with distance; top and bottom edges fade. A fractional scroll position (`s.split.scroll`)
/// scrolls the list smoothly: emphasis, scale, height and position are all continuous.
fn draw_lyric_column(
    p: &Painter,
    cache: &mut Cache,
    s: &Scene,
    full: Area,
    hits: &mut Vec<(Hit, D2D_RECT_F)>,
) {
    let fonts = p.fonts;
    let pane_x = full.x + SPLIT_LEFT_W;
    // Thin divider between the player and the lyrics.
    p.fill(
        rect(pane_x, full.y + 14.0, 1.0, (full.h - 28.0).max(0.0)),
        0.5,
        WHITE,
        0.12,
    );
    let col = Area {
        x: pane_x + 16.0,
        y: full.y + 6.0,
        w: (full.w - SPLIT_LEFT_W - 30.0).max(40.0),
        h: (full.h - 12.0).max(40.0),
    };
    let (lines, scroll) = (s.split.lines, s.split.scroll);
    let range = lyrics::visible_range(lines.len(), scroll);
    if range.is_empty() {
        hits.push((
            Hit::LyricCol,
            rect(pane_x, full.y, full.w - SPLIT_LEFT_W, full.h),
        ));
        return;
    }

    // Per line: emphasis e (1 = centered), scale, line count when active, height and position.
    struct Row {
        idx: usize,
        e: f32,
        scale: f32,
        text: String,
        lines: u32,
        h: f32,
    }
    let mut rows: Vec<Row> = Vec::with_capacity(range.len());
    for idx in range.clone() {
        let e = lyrics::emphasis(idx as f32 - scroll);
        let raw = lyrics::display(&lines[idx].text);
        let (text, n) = if e > 0.0 {
            cache.fit(fonts, raw, col.w)
        } else {
            (raw.to_string(), 1)
        };
        let scale = LYRIC_SIDE_SCALE + (1.0 - LYRIC_SIDE_SCALE) * e;
        let h = scale * LYRIC_LH * (1.0 + (n - 1) as f32 * e);
        rows.push(Row {
            idx,
            e,
            scale,
            text,
            lines: n,
            h,
        });
    }
    // Center of each line on the stack axis, then shifted so the scroll point sits at the column center.
    let mut centres = Vec::with_capacity(rows.len());
    let mut top = 0.0;
    for r in &rows {
        centres.push(top + r.h / 2.0);
        top += r.h + LYRIC_GAP;
    }
    let pos = scroll - range.start as f32;
    let focus = if pos < 0.0 {
        centres[0] + pos * (rows[0].h + LYRIC_GAP)
    } else {
        let k = (pos.floor() as usize).min(rows.len() - 1);
        match centres.get(k + 1) {
            Some(next) => centres[k] + (pos - k as f32) * (next - centres[k]),
            None => centres[k],
        }
    };
    let mid = col.y + col.h / 2.0;
    let (col_top, col_bottom) = (col.y, col.y + col.h);

    // SAFETY: between BeginDraw and EndDraw; transform and clip are restored before leaving.
    unsafe {
        let mut base = Matrix3x2::default();
        p.dc.GetTransform(&mut base);
        p.dc.PushAxisAlignedClip(
            &rect(pane_x + 2.0, full.y, full.w - SPLIT_LEFT_W - 2.0, full.h),
            D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
        );
        for (r, c) in rows.iter().zip(&centres) {
            let y = mid + (c - focus);
            let dist = r.idx as f32 - scroll;
            let alpha = lyrics::line_alpha(dist)
                * lyrics::edge_fade(y, col_top, col_bottom, LYRIC_EDGE_FADE);
            if alpha <= 0.01 {
                continue;
            }
            // Lines close enough to the center use the two-line wrap; the rest are one line with ellipsis.
            let wrapped = r.e >= 0.5 && r.lines > 1;
            let rows_drawn = if wrapped { r.lines } else { 1 };
            let boxh = LYRIC_LH * rows_drawn as f32;
            // Single line: the box is widened by 1/scale so that, once scaled, it uses the full column width.
            let boxw = if wrapped { col.w } else { col.w / r.scale };
            let text_r = rect(col.x, y - boxh / 2.0, boxw, boxh);
            let format = if wrapped {
                &fonts.lyric_wrap
            } else {
                &fonts.lyric_one
            };
            p.dc.SetTransform(
                &(Matrix3x2::scale_around(r.scale, r.scale, Vector2 { X: col.x, Y: y }) * base),
            );
            p.text_color(&r.text, format, text_r, WHITE, alpha);
            p.dc.SetTransform(&base);
            let hit_h = r.h.max(LYRIC_LH * LYRIC_SIDE_SCALE);
            let (hy0, hy1) = (
                (y - hit_h / 2.0).max(col_top),
                (y + hit_h / 2.0).min(col_bottom),
            );
            if hy1 - hy0 > 4.0 && alpha > 0.1 {
                hits.push((
                    Hit::LyricLine(r.idx),
                    rect(col.x - 6.0, hy0, col.w + 6.0, hy1 - hy0),
                ));
            }
        }
        p.dc.PopAxisAlignedClip();
        p.dc.SetTransform(&base);
    }
    // The rest of the column swallows clicks (pushed after the lines, since lookup takes the first match).
    hits.push((
        Hit::LyricCol,
        rect(pane_x, full.y, full.w - SPLIT_LEFT_W, full.h),
    ));
}

fn draw_timer_tab(p: &Painter, s: &Scene, a: Area, hits: &mut Vec<(Hit, D2D_RECT_F)>) {
    let fonts = p.fonts;
    if !s.timer.is_active() {
        let pad = 14.0;
        let gap = 8.0;
        let cell_w = (a.w - 2.0 * pad - 2.0 * gap) / 3.0;
        let cell_h = 32.0;
        let top = a.y + ((a.h - (2.0 * cell_h + gap)) / 2.0).max(4.0);
        for (idx, &mins) in timer::PRESETS.iter().enumerate() {
            let col = (idx % 3) as f32;
            let row = (idx / 3) as f32;
            let r = rect(
                a.x + pad + col * (cell_w + gap),
                top + row * (cell_h + gap),
                cell_w,
                cell_h,
            );
            let hit = Hit::TimerPreset(mins);
            let alpha = if s.hover_hit == Some(hit) { 0.15 } else { 0.09 };
            p.fill(r, 10.0, WHITE, alpha);
            let label = format!("{mins} min");
            p.text(&label, &fonts.body_center, r, 0.92);
            hits.push((hit, r));
        }
        return;
    }

    let running = s.timer.is_running();
    let rem_ms = s.timer.remaining_ms(s.now_ms);
    let prog = s.timer.progress(s.now_ms);
    let ring_cx = a.x + 48.0;
    let ring_cy = a.y + a.h / 2.0;
    p.ring(ring_cx, ring_cy, 28.0, 5.0, prog, ORANGE);

    let rx = a.x + 92.0;
    let rw = (a.w - 104.0).max(40.0);
    let rem_str = timer::format_remaining(rem_ms);
    p.text(
        &rem_str,
        &fonts.timer_big,
        rect(rx, a.y + 10.0, rw, 26.0),
        if running { 1.0 } else { 0.55 },
    );
    let sub = if running {
        timer::ends_at_label(rem_ms)
    } else {
        "Paused".into()
    };
    p.text(&sub, &fonts.small, rect(rx, a.y + 36.0, rw, 16.0), 0.60);

    let by = a.y + 62.0;
    let bh = 26.0;
    let gap = 6.0;
    let can_sub = s.timer.can_sub_minute(s.now_ms);
    let sub_r = rect(rx, by, 46.0, bh);
    let tog_r = rect(sub_r.right + gap, by, 38.0, bh);
    let stp_r = rect(tog_r.right + gap, by, 38.0, bh);
    let add_r = rect(stp_r.right + gap, by, 46.0, bh);

    let chip = |hit: Hit, enabled: bool| -> f32 {
        if !enabled {
            0.05
        } else if s.hover_hit == Some(hit) {
            0.16
        } else {
            0.09
        }
    };
    p.fill(sub_r, 8.0, WHITE, chip(Hit::TimerSub, can_sub));
    p.text(
        "-1m",
        &fonts.small_center,
        sub_r,
        if can_sub { 0.90 } else { 0.30 },
    );
    if can_sub {
        hits.push((Hit::TimerSub, sub_r));
    }

    p.fill(
        tog_r,
        8.0,
        ORANGE,
        if s.hover_hit == Some(Hit::TimerToggle) {
            0.35
        } else {
            0.24
        },
    );
    p.text_color(
        if running { ICON_PAUSE } else { ICON_PLAY },
        &fonts.icon,
        tog_r,
        ORANGE,
        1.0,
    );
    hits.push((Hit::TimerToggle, tog_r));

    p.fill(
        stp_r,
        8.0,
        RED,
        if s.hover_hit == Some(Hit::TimerStop) {
            0.30
        } else {
            0.20
        },
    );
    p.text_color(ICON_STOP, &fonts.icon, stp_r, RED, 1.0);
    hits.push((Hit::TimerStop, stp_r));

    p.fill(add_r, 8.0, WHITE, chip(Hit::TimerAdd, true));
    p.text("+1m", &fonts.small_center, add_r, 0.90);
    hits.push((Hit::TimerAdd, add_r));
}

fn draw_clipboard_tab(p: &Painter, s: &Scene, a: Area, hits: &mut Vec<(Hit, D2D_RECT_F)>) {
    let fonts = p.fonts;
    if s.clipboard.entries.is_empty() {
        p.text(
            "What you copy shows up here",
            &fonts.body_center,
            rect(a.x + 16.0, a.y, a.w - 32.0, a.h),
            0.45,
        );
        return;
    }
    let row_h = 23.0;
    let pad_x = 12.0;
    let top = a.y + 6.0;
    let total = s.clipboard.entries.len();
    let has_scroll = total > clipboard::VISIBLE_ROWS;
    let row_w = a.w - 2.0 * pad_x - if has_scroll { 8.0 } else { 0.0 };

    for vis in 0..clipboard::VISIBLE_ROWS {
        let idx = s.clipboard.scroll + vis;
        let Some(entry) = s.clipboard.entries.get(idx) else {
            break;
        };
        let r = rect(a.x + pad_x, top + vis as f32 * row_h, row_w, row_h - 1.0);
        let hit = Hit::ClipRow(idx);
        let flashing = s.clipboard.is_flashing(idx, s.now_ms);
        if flashing {
            p.fill(r, 6.0, GREEN, 0.18);
            p.text_color(
                ICON_CHECK,
                &fonts.icon,
                rect(r.left + 6.0, r.top, 16.0, r.bottom - r.top),
                GREEN,
                1.0,
            );
            p.text_color(
                "Copied",
                &fonts.body,
                rect(r.left + 26.0, r.top, row_w - 32.0, r.bottom - r.top),
                GREEN,
                0.95,
            );
        } else {
            if s.hover_hit == Some(hit) {
                p.fill(r, 6.0, WHITE, 0.12);
            }
            p.text(
                &entry.preview,
                &fonts.body,
                rect(r.left + 8.0, r.top, row_w - 14.0, r.bottom - r.top),
                0.88,
            );
        }
        hits.push((hit, r));
    }

    if has_scroll {
        let track_h = clipboard::VISIBLE_ROWS as f32 * row_h;
        let thumb_h = (track_h * (clipboard::VISIBLE_ROWS as f32 / total as f32)).max(14.0);
        let max_scroll = (total - clipboard::VISIBLE_ROWS) as f32;
        let frac = s.clipboard.scroll as f32 / max_scroll.max(1.0);
        let ty = top + frac * (track_h - thumb_h);
        p.fill(rect(a.x + a.w - 8.0, ty, 3.0, thumb_h), 1.5, WHITE, 0.28);
    }
}

fn draw_shelf_tab(p: &Painter, s: &Scene, a: Area, hits: &mut Vec<(Hit, D2D_RECT_F)>) {
    let fonts = p.fonts;
    if s.shelf.items.is_empty() {
        let box_r = rect(a.x + 14.0, a.y + 10.0, a.w - 28.0, a.h - 20.0);
        p.dashed_rect(box_r, 14.0);
        p.text("Drag files here", &fonts.body_center, box_r, 0.48);
        return;
    }
    let item_w = 56.0;
    let gap = 4.0;
    let max_fit = ((a.w - 20.0) / (item_w + gap)).floor().max(1.0) as usize;
    let shown = s.shelf.items.len().min(max_fit);
    let total_w = shown as f32 * item_w + (shown.saturating_sub(1) as f32) * gap;
    let start_x = a.x + ((a.w - total_w) / 2.0).max(10.0);
    let top = a.y + 10.0;
    let item_h = a.h - 20.0;
    for (idx, item) in s.shelf.items.iter().take(shown).enumerate() {
        let rx = start_x + idx as f32 * (item_w + gap);
        let r = rect(rx, top, item_w, item_h);
        let hit = Hit::ShelfItem(idx);
        let alpha = if s.hover_hit == Some(hit) { 0.14 } else { 0.06 };
        p.fill(r, 10.0, WHITE, alpha);
        let icon = if item.is_dir { ICON_FOLDER } else { ICON_FILE };
        p.text(
            icon,
            &fonts.icon_xl,
            rect(rx, top + 8.0, item_w, 36.0),
            0.90,
        );
        p.text(
            &item.name,
            &fonts.small_center,
            rect(rx + 3.0, top + 48.0, item_w - 6.0, 26.0),
            0.85,
        );
        hits.push((hit, r));
    }
}

/// Calendar tab: month title + buttons, weekday names, 6x7 grid. Content height = `calendar::BODY_H`.
fn draw_calendar_tab(p: &Painter, s: &Scene, a: Area, hits: &mut Vec<(Hit, D2D_RECT_F)>) {
    const ROW: f32 = 23.0;
    let fonts = p.fonts;
    let cal = s.calendar;
    let x = a.x + 12.0;
    let w = (a.w - 24.0).max(70.0);
    let col_w = w / 7.0;
    // If the area is taller than needed (config), center the content.
    let top = a.y + 6.0 + ((a.h - calendar::BODY_H) / 2.0).max(0.0);

    // Title row: month + year on the left, "Today" (only when viewing another month) and < > on the right.
    let next_r = rect(x + w - 24.0, top, 24.0, ROW);
    let prev_r = rect(next_r.left - 26.0, top, 24.0, ROW);
    let mut title_w = w - 54.0;
    if !cal.is_current() {
        let today_r = rect(prev_r.left - 52.0, top + 1.0, 46.0, ROW - 2.0);
        let hot = s.hover_hit == Some(Hit::CalToday);
        p.fill(today_r, 9.0, BLUE, if hot { 0.55 } else { 0.38 });
        p.text("Today", &fonts.small_center, today_r, 0.95);
        hits.push((Hit::CalToday, today_r));
        title_w = today_r.left - x - 6.0;
    }
    p.text(
        &s.cal_labels.title,
        &fonts.cal_title,
        rect(x + 2.0, top, title_w.max(0.0), ROW),
        0.95,
    );
    for (hit, r, glyph, delta) in [
        (Hit::CalPrev, prev_r, ICON_CHEVRON_LEFT, -1),
        (Hit::CalNext, next_r, ICON_CHEVRON_RIGHT, 1),
    ] {
        if cal.can_step(delta) {
            if s.hover_hit == Some(hit) {
                p.fill(r, 8.0, WHITE, 0.12);
            }
            p.text(glyph, &fonts.icon, r, 0.85);
            hits.push((hit, r));
        } else {
            p.text(glyph, &fonts.icon, r, 0.22);
        }
    }

    // Weekday names: the first column is the Windows week start.
    let head_y = top + ROW + 6.0;
    for (i, name) in s.cal_labels.weekdays.iter().enumerate() {
        let weekday = (cal.week_start + i as u32) % 7;
        let (c, alpha) = if calendar::is_weekend(weekday) {
            (WEEKEND, 0.62)
        } else {
            (WHITE, 0.45)
        };
        p.text_color(
            name,
            &fonts.cal_head,
            rect(x + i as f32 * col_w, head_y, col_w, 16.0),
            c,
            alpha,
        );
    }

    // Grid. Other months' dates dimmed, weekends slightly warm, today = accent pill.
    let grid_y = head_y + 18.0;
    for (i, cell) in cal.grid().iter().enumerate() {
        let r = rect(
            x + (i % 7) as f32 * col_w,
            grid_y + (i / 7) as f32 * ROW,
            col_w,
            ROW,
        );
        let label = cell.date.day.to_string();
        if cal.is_today(cell) {
            let d = ROW - 2.0;
            let c = rect(r.left + (col_w - d) / 2.0, r.top + 1.0, d, d);
            p.fill(c, d / 2.0, BLUE, 1.0);
            p.text(&label, &fonts.cal_today, r, 1.0);
            continue;
        }
        let (c, alpha) = match (calendar::is_weekend(cell.weekday), cell.other) {
            (false, false) => (WHITE, 0.92),
            (false, true) => (WHITE, 0.26),
            (true, false) => (WEEKEND, 0.88),
            (true, true) => (WEEKEND, 0.28),
        };
        p.text_color(&label, &fonts.cal_day, r, c, alpha);
    }
    hits.push((
        Hit::CalGrid,
        rect(x, grid_y, w, ROW * (calendar::CELLS / 7) as f32),
    ));
}

fn draw_system_tab(p: &Painter, s: &Scene, a: Area) {
    let fonts = p.fonts;
    let pad = 12.0;
    let gap = 8.0;
    let card_w = (a.w - 2.0 * pad - 2.0 * gap) / 3.0;
    let card_h = (a.h - 18.0).max(40.0);
    let top = a.y + 8.0;

    let r0 = rect(a.x + pad, top, card_w, card_h);
    p.fill(r0, 12.0, WHITE, 0.07);
    p.text(
        "CPU",
        &fonts.small,
        rect(r0.left + 8.0, top + 6.0, card_w - 16.0, 14.0),
        0.55,
    );
    let cpu_str = format!("{}%", s.sysmon.cpu_pct);
    p.text(
        &cpu_str,
        &fonts.title,
        rect(r0.left + 8.0, top + 20.0, card_w - 16.0, 18.0),
        0.95,
    );
    p.sparkline(
        rect(r0.left + 6.0, top + 44.0, card_w - 12.0, card_h - 50.0),
        &s.sysmon.cpu,
        100.0,
        BLUE,
    );

    let r1 = rect(r0.right + gap, top, card_w, card_h);
    p.fill(r1, 12.0, WHITE, 0.07);
    p.text(
        "Memory",
        &fonts.small,
        rect(r1.left + 8.0, top + 6.0, card_w - 16.0, 14.0),
        0.55,
    );
    let mem_str = format!("{}%", s.sysmon.mem_pct);
    p.text(
        &mem_str,
        &fonts.title,
        rect(r1.left + 8.0, top + 20.0, card_w - 16.0, 18.0),
        0.95,
    );
    p.sparkline(
        rect(r1.left + 6.0, top + 44.0, card_w - 12.0, card_h - 50.0),
        &s.sysmon.mem,
        100.0,
        GREEN,
    );

    let r2 = rect(r1.right + gap, top, card_w, card_h);
    p.fill(r2, 12.0, WHITE, 0.07);
    p.text(
        "Network",
        &fonts.small,
        rect(r2.left + 8.0, top + 6.0, card_w - 16.0, 14.0),
        0.55,
    );
    let down = format!("↓ {}", sysmon::format_rate(s.sysmon.net_down));
    let up = format!("↑ {}", sysmon::format_rate(s.sysmon.net_up));
    p.text(
        &down,
        &fonts.small,
        rect(r2.left + 8.0, top + 20.0, card_w - 16.0, 14.0),
        0.92,
    );
    p.text(
        &up,
        &fonts.small,
        rect(r2.left + 8.0, top + 33.0, card_w - 16.0, 14.0),
        0.65,
    );
    let peak = s.sysmon.net.iter().copied().fold(1024.0f32, f32::max);
    p.sparkline(
        rect(r2.left + 6.0, top + 50.0, card_w - 12.0, card_h - 56.0),
        &s.sysmon.net,
        peak,
        ORANGE,
    );
}

fn battery_label(b: Status) -> &'static str {
    if b.charging {
        "Charging"
    } else if b.plugged {
        "Plugged in"
    } else if b.percent <= 20 {
        "Low battery"
    } else {
        "On battery"
    }
}

#[cfg(test)]
mod eq_tests {
    use super::*;
    use crate::pill::shelf::Shelf;
    use crate::pill::sysmon::SysMon;
    use crate::pill::timer::Timer;
    use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED;

    /// Idle Media scene in a 230x24 notch (logical pixels), bars = `bars`.
    fn with_scene<R>(bars: [f32; 4], f: impl FnOnce(&Scene, &Fonts) -> R) -> R {
        let fonts = Fonts::new(&Text::default()).unwrap();
        let notice = Notice::default();
        let clock = (String::new(), String::new());
        let (timer, history, shelf, sysmon) = (
            Timer::default(),
            History::default(),
            Shelf::default(),
            SysMon::default(),
        );
        let calendar = Calendar::new(
            calendar::Date {
                year: 2026,
                month: 12,
                day: 24,
            },
            1,
        );
        let labels = Labels::default();
        let area = Area {
            x: 10.0,
            y: 0.0,
            w: 210.0,
            h: 24.0,
        };
        let scene = Scene {
            shape: Shape {
                top: 0.0,
                width: 230.0,
                height: 24.0,
                ear: 6.0,
                radius: 0.0,
                bottom: 10.0,
                alpha: 1.0,
            },
            cx: 120.0,
            fill: Rgb(0, 0, 0),
            opacity: 1.0,
            rim: 0.0,
            layers: [
                Layer {
                    mode: Mode::Media,
                    area,
                    alpha: 0.0,
                    scale: 1.0,
                },
                Layer {
                    mode: Mode::Media,
                    area,
                    alpha: 1.0,
                    scale: 1.0,
                },
            ],
            track: None,
            notice: &notice,
            volume: (0.0, false),
            battery: None,
            brightness: 0.0,
            caps_on: false,
            privacy: Privacy::None,
            position_ms: 0,
            seek_hot: false,
            bars,
            tint: Rgb(255, 120, 60),
            clock: &clock,
            tab: Tab::Home,
            tabs: &[],
            notch_header: None,
            hover_hit: None,
            now_ms: 0,
            timer: &timer,
            clipboard: &history,
            shelf: &shelf,
            sysmon: &sysmon,
            calendar: &calendar,
            cal_labels: &labels,
            lyrics_on: false,
            lyric: lyrics::Row::Artist,
            split: Split {
                on: false,
                lines: &[],
                scroll: 0.0,
            },
            bar_clock: None,
            hello: None,
        };
        f(&scene, &fonts)
    }

    fn dirty(scene: &Scene) -> D2D_RECT_F {
        let a = scene.layers[1].area;
        let x = a.x + a.w - 22.5;
        let m = a.y + a.h / 2.0;
        rect(x - 1.0, m - 8.0, 17.5, 16.0)
    }

    fn partial(dc: &ID2D1DeviceContext, scene: &Scene, fonts: &Fonts) {
        let a = scene.layers[1].area;
        let (x, m) = (a.x + a.w - 22.5, a.y + a.h / 2.0);
        // SAFETY: between BeginDraw and EndDraw; Push/Pop are paired.
        unsafe {
            dc.PushAxisAlignedClip(&dirty(scene), D2D1_ANTIALIAS_MODE_ALIASED);
            dc.Clear(None);
            paint_equalizer(dc, fonts, scene, x, m).unwrap();
            dc.PopAxisAlignedClip();
        }
    }

    /// A full draw (bars A) followed by updating only the equalizer area (bars B) must match a direct full
    /// draw with bars B. The PNG outputs are compared byte for byte.
    #[test]
    #[ignore]
    fn partial_equalizer_matches_full_paint() {
        let (a, b) = ([0.2, 0.9, 0.5, 0.3], [0.8, 0.3, 0.95, 0.6]);
        let mut cache = Cache::default();
        crate::testutil::render_png("wictop-eq-partial.png", 240, 30, |dc| {
            with_scene(a, |s, f| {
                crate::render::prepare(dc, 1.0, Default::default());
                paint(dc, f, s, &mut cache).unwrap();
            });
            with_scene(b, |s, f| partial(dc, s, f));
        });
        crate::testutil::render_png("wictop-eq-full.png", 240, 30, |dc| {
            with_scene(b, |s, f| {
                crate::render::prepare(dc, 1.0, Default::default());
                paint(dc, f, s, &mut cache).unwrap();
            });
        });
        let tmp = std::env::temp_dir();
        let p = std::fs::read(tmp.join("wictop-eq-partial.png")).unwrap();
        let f = std::fs::read(tmp.join("wictop-eq-full.png")).unwrap();
        assert!(p == f, "partial equalizer differs from the full draw");
    }

    /// Calendar tab in notch and island (this month, another month with the Today button, Sunday week start,
    /// leap February). PNGs in %TEMP%: wictop-cal-*.png, inspected by eye.
    #[test]
    #[ignore]
    fn render_calendar_tab() {
        use crate::config::{Pill, PillStyle};
        use crate::pill::calendar::{Date, Month};
        use crate::pill::shape::{Bar, Sizes};
        use crate::pill::state::Tab;

        let fonts = Fonts::new(&Text::default()).unwrap();
        let notice = Notice::default();
        let clock = (String::new(), String::new());
        let (timer, history, shelf, sysmon) = (
            Timer::default(),
            History::default(),
            Shelf::default(),
            SysMon::default(),
        );
        let bar = Bar {
            top: 0.0,
            height: 24.0,
        };
        let tabs = [
            Tab::Home,
            Tab::Timer,
            Tab::Clipboard,
            Tab::Shelf,
            Tab::System,
            Tab::Calendar,
        ];
        let today = Date {
            year: 2026,
            month: 12,
            day: 24,
        };
        let cases = [
            ("notch-now", PillStyle::Notch, 1, None, None),
            (
                "notch-other",
                PillStyle::Notch,
                0,
                Some(Month {
                    year: 2026,
                    month: 9,
                }),
                Some(Hit::CalToday),
            ),
            ("island-now", PillStyle::Island, 6, None, Some(Hit::CalNext)),
            (
                "island-leap",
                PillStyle::Island,
                1,
                Some(Month {
                    year: 2024,
                    month: 2,
                }),
                None,
            ),
        ];
        for (name, style, week_start, view, hover) in cases {
            let mut sizes = Sizes::new(&Pill {
                style,
                ..Default::default()
            });
            sizes.tall_open = true;
            let mut calendar = Calendar::new(today, week_start);
            if let Some(v) = view {
                calendar.view = v;
            }
            let labels = Labels::load(calendar.view, calendar.week_start);
            let (w, h) = (400.0_f32, 250.0_f32);
            let cx = w / 2.0;
            let area = sizes.area_with_privacy(Mode::Open, false, bar, cx);
            let shape = sizes.target(Mode::Open, false, bar);
            let notch_header = (style == PillStyle::Notch).then(|| {
                let (l, r) = shape.resolve(cx).body();
                Area {
                    x: l,
                    y: 0.0,
                    w: r - l,
                    h: bar.strip(),
                }
            });
            let scene = Scene {
                shape,
                cx,
                fill: Rgb(0, 0, 0),
                opacity: 1.0,
                rim: 0.13,
                layers: [
                    Layer {
                        mode: Mode::Open,
                        area,
                        alpha: 0.0,
                        scale: 1.0,
                    },
                    Layer {
                        mode: Mode::Open,
                        area,
                        alpha: 1.0,
                        scale: 1.0,
                    },
                ],
                track: None,
                notice: &notice,
                volume: (0.0, false),
                battery: None,
                brightness: 0.0,
                caps_on: false,
                privacy: Privacy::None,
                position_ms: 0,
                seek_hot: false,
                bars: [0.0; 4],
                tint: Rgb(255, 255, 255),
                clock: &clock,
                tab: Tab::Calendar,
                tabs: &tabs,
                notch_header,
                hover_hit: hover,
                now_ms: 0,
                timer: &timer,
                clipboard: &history,
                shelf: &shelf,
                sysmon: &sysmon,
                calendar: &calendar,
                cal_labels: &labels,
                lyrics_on: false,
                lyric: lyrics::Row::Artist,
                split: Split {
                    on: false,
                    lines: &[],
                    scroll: 0.0,
                },
                bar_clock: None,
                hello: None,
            };
            let mut cache = Cache::default();
            let file = format!("wictop-cal-{name}.png");
            crate::testutil::render_png(&file, w as u32, h as u32, |dc| {
                // Gray background so the black pill edge is visible.
                // SAFETY: between BeginDraw and EndDraw.
                unsafe {
                    dc.Clear(Some(
                        &windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F {
                            r: 0.55,
                            g: 0.58,
                            b: 0.62,
                            a: 1.0,
                        },
                    ));
                }
                crate::render::prepare(dc, 1.0, Default::default());
                let hits = paint(dc, &fonts, &scene, &mut cache).unwrap();
                // Tabs and buttons do not collide: no two clickable areas overlap
                // (except the grid covering its cells, which have no clickable area of their own).
                for (i, (ha, ra)) in hits.iter().enumerate() {
                    for (hb, rb) in &hits[i + 1..] {
                        let overlap = ra.left < rb.right
                            && rb.left < ra.right
                            && ra.top < rb.bottom
                            && rb.top < ra.bottom;
                        assert!(!overlap, "{name}: {ha:?} overlaps {hb:?}");
                    }
                }
            });
        }
    }

    /// Split lyrics view in notch and island (mid-list, between two lines while scrolling, intro, long active
    /// line and instrumental break). PNGs in %TEMP%: wictop-lyr-*.png, inspected by eye.
    #[test]
    #[ignore]
    fn render_lyric_split() {
        use crate::config::{Pill, PillStyle};
        use crate::pill::media::{Repeat, Track};
        use crate::pill::shape::{Bar, Sizes};

        let fonts = Fonts::new(&Text::default()).unwrap();
        let notice = Notice::default();
        let clock = (String::new(), String::new());
        let (timer, history, shelf, sysmon) = (
            Timer::default(),
            History::default(),
            Shelf::default(),
            SysMon::default(),
        );
        let bar = Bar {
            top: 0.0,
            height: 24.0,
        };
        let tabs = [
            Tab::Home,
            Tab::Timer,
            Tab::Clipboard,
            Tab::Shelf,
            Tab::System,
            Tab::Calendar,
        ];
        let today = calendar::Date {
            year: 2026,
            month: 12,
            day: 24,
        };
        let calendar = Calendar::new(today, 1);
        let labels = Labels::load(calendar.view, calendar.week_start);
        let texts = [
            "Walking down the empty road tonight",
            "Streetlights paint the rain in gold",
            "",
            "I can hear your voice in every window pane, every quiet street, every slow goodbye that never learned my name",
            "Hold the line, hold the line",
            "Pretend we never said a word",
            "And the night slowly drifts away",
            "We are dancing in the rain",
            "Oh oh oh, whoa",
            "Until the morning finds us here",
        ];
        let lines: Vec<LyricLine> = texts
            .iter()
            .enumerate()
            .map(|(i, t)| LyricLine {
                time_ms: 1000 * (i as u64 + 1),
                text: t.to_string(),
            })
            .collect();
        let track = Track {
            title: "Midnight Streets".into(),
            artist: "The Sample Band".into(),
            playing: true,
            art: None,
            duration_ms: 215_000,
            position_ms: 70_000,
            updated_ms: 0,
            can_seek: true,
            can_shuffle: true,
            shuffle: false,
            can_repeat: true,
            repeat: Repeat::None,
        };
        let cases = [
            ("notch-mid", PillStyle::Notch, 1.0),
            ("notch-long", PillStyle::Notch, 3.0),
            ("notch-scrolling", PillStyle::Notch, 4.4),
            ("island-gap", PillStyle::Island, 2.0),
            ("island-intro", PillStyle::Island, -1.0),
            ("island-end", PillStyle::Island, 9.0),
            ("island-scrolling", PillStyle::Island, 5.5),
        ];
        for (name, style, scroll) in cases {
            let mut sizes = Sizes::new(&Pill {
                style,
                ..Default::default()
            });
            sizes.wide_open = true;
            let (w, h) = (700.0_f32, 170.0_f32);
            let cx = w / 2.0;
            let area = sizes.area_with_privacy(Mode::Open, false, bar, cx);
            let shape = sizes.target(Mode::Open, false, bar);
            let notch_header = (style == PillStyle::Notch).then(|| {
                let (l, r) = shape.resolve(cx).body();
                Area {
                    x: l,
                    y: 0.0,
                    w: r - l,
                    h: bar.strip(),
                }
            });
            let scene = Scene {
                shape,
                cx,
                fill: Rgb(0, 0, 0),
                opacity: 1.0,
                rim: 0.13,
                layers: [
                    Layer {
                        mode: Mode::Open,
                        area,
                        alpha: 0.0,
                        scale: 1.0,
                    },
                    Layer {
                        mode: Mode::Open,
                        area,
                        alpha: 1.0,
                        scale: 1.0,
                    },
                ],
                track: Some(&track),
                notice: &notice,
                volume: (0.0, false),
                battery: None,
                brightness: 0.0,
                caps_on: false,
                privacy: Privacy::None,
                position_ms: 70_000,
                seek_hot: false,
                bars: [0.5, 0.8, 0.4, 0.7],
                tint: Rgb(255, 120, 60),
                clock: &clock,
                tab: Tab::Home,
                tabs: &tabs,
                notch_header,
                hover_hit: None,
                now_ms: 0,
                timer: &timer,
                clipboard: &history,
                shelf: &shelf,
                sysmon: &sysmon,
                calendar: &calendar,
                cal_labels: &labels,
                lyrics_on: true,
                lyric: lyrics::Row::Artist,
                split: Split {
                    on: true,
                    lines: &lines,
                    scroll,
                },
                bar_clock: None,
                hello: None,
            };
            let mut cache = Cache::default();
            let file = format!("wictop-lyr-{name}.png");
            crate::testutil::render_png(&file, w as u32, h as u32, |dc| {
                // SAFETY: between BeginDraw and EndDraw.
                unsafe {
                    dc.Clear(Some(
                        &windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F {
                            r: 0.55,
                            g: 0.58,
                            b: 0.62,
                            a: 1.0,
                        },
                    ));
                }
                crate::render::prepare(dc, 1.0, Default::default());
                let hits = paint(dc, &fonts, &scene, &mut cache).unwrap();
                let left_edge = area.x + SPLIT_LEFT_W;
                for (hit, r) in &hits {
                    match hit {
                        // The lyrics column and its lines are only right of the divider.
                        Hit::LyricCol | Hit::LyricLine(_) => {
                            assert!(
                                r.left >= left_edge - 8.0,
                                "{name}: {hit:?} reaches into the player"
                            );
                            assert!(
                                r.right <= area.x + area.w + 0.5,
                                "{name}: {hit:?} outside the panel"
                            );
                            assert!(
                                r.top >= area.y - 0.5 && r.bottom <= area.y + area.h + 0.5,
                                "{name}: {hit:?} outside the panel height"
                            );
                        }
                        // Everything else (tabs, buttons, seek) stays left, except the Gear on the right.
                        Hit::Gear => {}
                        Hit::Tab(_) => {}
                        _ => assert!(r.right <= left_edge, "{name}: {hit:?} crosses the divider"),
                    }
                }
                // Transport buttons do not overlap.
                let buttons: Vec<_> = hits
                    .iter()
                    .filter(|(h, _)| {
                        matches!(
                            h,
                            Hit::Lyrics
                                | Hit::Shuffle
                                | Hit::Previous
                                | Hit::PlayPause
                                | Hit::Next
                                | Hit::Repeat
                        )
                    })
                    .collect();
                assert_eq!(buttons.len(), 6, "{name}");
                for (i, (ha, ra)) in buttons.iter().enumerate() {
                    for (hb, rb) in &buttons[i + 1..] {
                        let overlap = ra.left < rb.right
                            && rb.left < ra.right
                            && ra.top < rb.bottom
                            && rb.top < ra.bottom;
                        assert!(!overlap, "{name}: {ha:?} overlaps {hb:?}");
                    }
                }
                // The lyrics column swallows clicks everywhere empty.
                assert!(hits.iter().any(|(h, _)| *h == Hit::LyricCol), "{name}");
            });
        }
    }

    /// Command recording cost (CPU, WARP) of a full draw vs the equalizer fast path.
    #[test]
    #[ignore]
    fn equalizer_paint_cost() {
        let mut cache = Cache::default();
        crate::testutil::render_png("wictop-eq-cost.png", 240, 30, |dc| {
            with_scene([0.3; 4], |s, f| {
                crate::render::prepare(dc, 1.0, Default::default());
                let t = std::time::Instant::now();
                for _ in 0..300 {
                    paint(dc, f, s, &mut cache).unwrap();
                }
                let full = t.elapsed().as_secs_f64() * 1000.0 / 300.0;
                let t = std::time::Instant::now();
                for _ in 0..300 {
                    partial(dc, s, f);
                }
                let part = t.elapsed().as_secs_f64() * 1000.0 / 300.0;
                println!(
                    "full paint {full:.3} ms, equalizer path {part:.3} ms (command recording)"
                );
            });
        });
    }
}
