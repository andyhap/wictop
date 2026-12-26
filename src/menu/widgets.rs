//! Reusable status panel widgets (Battery, Sound, and later panels: Wi-Fi, Bluetooth, Control Center):
//! pure layout, hit testing, and Direct2D painting.

use std::cell::RefCell;
use std::sync::Arc;

use windows::core::{w, Interface, Result, HSTRING};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
};
use windows_numerics::{Matrix3x2, Vector2};

use super::anim::{RowAnim, RowFx};
use crate::config::Rgb;
use crate::render::{color, font_family};
use crate::theme::{GlassMaterial, PanelLook};
use crate::tokens;
use crate::ui_util::{push_opacity_in, rect, rounded_clamped as rounded};

const WHITE_RGB: Rgb = Rgb(255, 255, 255);

/// Standard widget metrics (logical pixels, Classic).
pub const TITLE_H: f32 = 20.0;
pub const SUBTITLE_H: f32 = 18.0;
pub const SEPARATOR_H: f32 = 10.0;
pub const HEADER_H: f32 = 20.0;
pub const SLIDER_H: f32 = 28.0;
pub const LABELED_SLIDER_H: f32 = 30.0;
pub const CIRCLE_ROW_H: f32 = 32.0;
pub const HOVER_INSET: f32 = 6.0;
pub const HOVER_RADIUS: f32 = tokens::HOVER_R;
pub const TOGGLE_W: f32 = 38.0;
pub const TOGGLE_H: f32 = 22.0;
pub const LABELED_TRACK_X: f32 = 128.0;
pub const CC_GAP: f32 = 10.0;
pub const CC_TILE_RADIUS: f32 = 12.0;
pub const CC_TOP_H: f32 = 140.0;
pub const CC_SLIDER_TILE_H: f32 = 64.0;
pub const CC_MEDIA_TILE_H: f32 = 64.0;
pub const CC_BOTTOM_H: f32 = 40.0;
pub const CC_CARD_PAIR_H: f32 = 64.0;
/// Clear/Frosted Control Center grid: 2 columns of 138, row 62, gap 14.
pub const CC_GRID_COL: f32 = 138.0;
pub const CC_GRID_ROW: f32 = 62.0;
pub const CC_GRID_GAP: f32 = 14.0;
/// Grid height with or without Now Playing (4 rows, or 3 rows without it).
pub fn grid_height(media: bool) -> f32 {
    let rows = if media { 4.0 } else { 3.0 };
    rows * CC_GRID_ROW + (rows - 1.0) * CC_GRID_GAP
}
pub const CC_LIST_ROW_H: f32 = 46.0;
pub const CC_EDIT_HEADER_H: f32 = 34.0;
pub const CC_EDIT_H: f32 = 22.0;
/// Widths of the "Edit Controls" and "Windows Controls" buttons and the gap between them.
const CC_EDIT_W: f32 = 110.0;
const CC_SIDE_W: f32 = 134.0;
const CC_EDIT_GAP: f32 = 8.0;

/// x ranges (left, right; relative to the panel's left edge) of the main and side buttons; the pair is
/// centered in a panel `width` wide. Without a side button the main button alone is centered.
pub(crate) fn cc_edit_buttons(width: f32, has_side: bool) -> ((f32, f32), Option<(f32, f32)>) {
    if !has_side {
        let l = (width - CC_EDIT_W) / 2.0;
        return ((l, l + CC_EDIT_W), None);
    }
    let total = CC_EDIT_W + CC_EDIT_GAP + CC_SIDE_W;
    let l = (width - total) / 2.0;
    let side_l = l + CC_EDIT_W + CC_EDIT_GAP;
    ((l, l + CC_EDIT_W), Some((side_l, side_l + CC_SIDE_W)))
}
pub const BACK_HEADER_H: f32 = 28.0;
pub const WEATHER_HEADER_H: f32 = 78.0;
pub const WEATHER_HOURLY_H: f32 = 86.0;
/// Notification card: minimum height 55, icon 34 at x 13, text at x 57,
/// top padding 11, title line 17, body line 16.
pub const NOTIF_CARD_H: f32 = 55.0;
const NOTIF_ICON: f32 = 34.0;
const NOTIF_ICON_X: f32 = 13.0;
const NOTIF_TEXT_X: f32 = NOTIF_ICON_X + NOTIF_ICON + 10.0;
const NOTIF_PAD_V: f32 = 11.0;
const NOTIF_PAD_R: f32 = 14.0;
/// Each stack layer is inset this far below the front card (pt).
const PEEK_STEP: f32 = 5.0;
/// Small Notification Center widget: 164 square, gap 16.
pub const NC_WIDGETS_H: f32 = 164.0;

/// Analog clock: black face, white numerals, white hour and minute hands, orange dot.
/// `time` = "HH:MM"; no second hand (the panel only refreshes every 2 seconds).
fn analog_clock(pen: &Pen<'_>, fonts: &PanelFonts, tile: D2D_RECT_F, time: &str) {
    let (hh, mm) = time.split_once(':').unwrap_or(("0", "0"));
    let hh: f32 = hh.trim().parse().unwrap_or(0.0);
    let mm: f32 = mm.trim().parse().unwrap_or(0.0);
    let (cx, cy) = (
        (tile.left + tile.right) / 2.0,
        (tile.top + tile.bottom) / 2.0,
    );
    let radius = (tile.right - tile.left).min(tile.bottom - tile.top) / 2.0 - 10.0;
    pen.set((Rgb(18, 18, 20), 1.0));
    pen.circle(cx, cy, radius);
    pen.set((WHITE_RGB, 0.95));
    for n in 1..=12 {
        let a = (n as f32 * 30.0).to_radians();
        let (px, py) = (cx + a.sin() * radius * 0.78, cy - a.cos() * radius * 0.78);
        pen.text(
            &n.to_string(),
            &fonts.tile_center,
            rect(px - 9.0, py - 7.0, 18.0, 16.0),
        );
    }
    let hand = |angle_deg: f32, len: f32, width: f32| {
        let a = angle_deg.to_radians();
        // SAFETY: between BeginDraw and EndDraw.
        unsafe {
            pen.dc.DrawLine(
                Vector2 { X: cx, Y: cy },
                Vector2 {
                    X: cx + a.sin() * len,
                    Y: cy - a.cos() * len,
                },
                &pen.brush,
                width,
                None,
            );
        }
    };
    hand((hh % 12.0 + mm / 60.0) * 30.0, radius * 0.50, 3.2);
    hand(mm * 6.0, radius * 0.74, 2.2);
    pen.set((Rgb(255, 149, 0), 1.0));
    pen.circle(cx, cy, 3.0);
}

/// Horizontal padding of the "Clear" capsule around its text.
const NC_CLEAR_PAD: f32 = 14.0;

thread_local! {
    /// "Clear" text width measured (DirectWrite) in the last paint; hit testing uses it.
    static CLEAR_TEXT_W: std::cell::RefCell<Option<(String, f32)>> = const { std::cell::RefCell::new(None) };
}

/// Capsule width: actual text width + padding. Before the text is first measured (nothing painted yet),
/// a per-character estimate.
fn nc_clear_width(label: &str) -> f32 {
    let text = CLEAR_TEXT_W.with(|c| match &*c.borrow() {
        Some((l, w)) if l == label => Some(*w),
        _ => None,
    });
    (text.unwrap_or(label.chars().count() as f32 * 6.4) + 2.0 * NC_CLEAR_PAD).max(56.0)
}

/// Measure single-line text width with `format` (DirectWrite, rounded up).
unsafe fn measure_text(format: &IDWriteTextFormat, s: &str) -> f32 {
    let Ok(factory) = DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED) else {
        return 0.0;
    };
    let wide: Vec<u16> = s.encode_utf16().collect();
    let mut m = windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS::default();
    factory
        .CreateTextLayout(&wide, format, 1000.0, 100.0)
        .and_then(|l| l.GetMetrics(&mut m))
        .map(|_| m.width.ceil())
        .unwrap_or(0.0)
}
const NC_WIDGET_GAP: f32 = 16.0;
/// 30 pt text column + 6 gap.
const FIELD_H: f32 = 36.0;
const HEADING_LARGE_H: f32 = 34.0;
const HEADING_H: f32 = 30.0;
const STAT_PAIR_H: f32 = 54.0;
const KEY_VALUE_H: f32 = 24.0;
const METER_H: f32 = 42.0;
const METER_BAR_H: f32 = 6.0;
const DEVICE_ROW_H: f32 = 40.0;
const BIG_CODE_H: f32 = 56.0;
const BUTTON_PAIR_H: f32 = 38.0;
/// Estimated characters per paragraph line (card about 300 pt) and the height of one line.
const PARA_CHARS: usize = 40;
const PARA_LINE_H: f32 = 15.0;

/// Line count when `text` is word-wrapped at `max` characters (at least 1).
pub fn wrap_count(text: &str, max: usize) -> usize {
    let (mut lines, mut cur) = (1usize, 0usize);
    for word in text.split_whitespace() {
        let n = word.chars().count();
        if cur == 0 {
            cur = n;
            while cur > max {
                lines += 1;
                cur -= max;
            }
        } else if cur + 1 + n <= max {
            cur += 1 + n;
        } else {
            lines += 1;
            cur = n;
            while cur > max {
                lines += 1;
                cur -= max;
            }
        }
    }
    lines
}

/// Width including trailing spaces, unrounded (caret/selection position).
unsafe fn measure_caret(format: &IDWriteTextFormat, s: &str) -> f32 {
    let Ok(factory) = DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED) else {
        return 0.0;
    };
    let wide: Vec<u16> = s.encode_utf16().collect();
    let mut m = windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS::default();
    factory
        .CreateTextLayout(&wide, format, 4000.0, 100.0)
        .and_then(|l| l.GetMetrics(&mut m))
        .map(|_| m.widthIncludingTrailingWhitespace)
        .unwrap_or(0.0)
}

/// Card x ranges of the text field interior and the eye button.
fn field_box(spec: &PanelSpec) -> (f32, f32) {
    (spec.margin, spec.width - spec.margin)
}

/// Text width (logical pixels) up to index `i` of field `id`, for placing the caret on mouse click.
pub fn field_caret_at(id: u32, masked: bool, x_in_text: f32, fonts: &PanelFonts) -> usize {
    super::textedit::with(id, |t| {
        let n = t.len();
        // SAFETY: DirectWrite is used on the UI thread.
        super::textedit::caret_at(n, x_in_text, |i| unsafe {
            measure_caret(&fonts.row, &t.display_prefix(i, masked))
        })
    })
}
/// Row height of the Clear button (capsule + 1 pt padding top and bottom).
const NC_CLEAR_H: f32 = 26.0;

#[derive(Clone, Debug, PartialEq)]
pub struct WeatherHourCell {
    pub label: String,
    pub icon: &'static str,
    pub icon_color: Option<Rgb>,
    pub rain: String,
    pub temp: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CcConnRow {
    pub circle_id: u32,
    pub detail_id: u32,
    pub icon: &'static str,
    pub title: String,
    pub subtitle: String,
    pub active: bool,
    /// Circle color when active (e.g. Focus purple); None = accent color.
    pub tint: Option<Rgb>,
}

/// Mark at the right end of a Control Center list row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListMark {
    None,
    Check,
    Plus,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CcSmallTile {
    pub id: u32,
    pub icon: &'static str,
    pub label: String,
    pub active: bool,
}

/// Album art pixels (premultiplied BGRA, square) owned by the pill, shared without copying. Two values
/// are equal if the Arc is the same (contents are not compared on every spec update).
#[derive(Clone)]
pub struct ArtPixels(pub Arc<Vec<u8>>);

impl PartialEq for ArtPixels {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl std::fmt::Debug for ArtPixels {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ArtPixels({} bytes)", self.0.len())
    }
}

impl ArtPixels {
    /// Square side if the buffer length matches (side x side x 4), otherwise None.
    pub fn side(&self) -> Option<u32> {
        let px = self.0.len() / 4;
        let side = (px as f64).sqrt().round() as usize;
        (side > 0 && side * side * 4 == self.0.len()).then_some(side as u32)
    }
}

struct ArtCache {
    pixels: Arc<Vec<u8>>,
    device: usize,
    brush: windows::Win32::Graphics::Direct2D::ID2D1BitmapBrush,
    side: u32,
}

thread_local! {
    /// Brush for the last art bitmap: created once per track on the menu host device, reused every frame.
    static ART_CACHE: RefCell<Option<ArtCache>> = const { RefCell::new(None) };
}

/// Fill `r` (corner `radius`) with the album art; false if not possible (caller draws a placeholder).
///
/// # Safety
/// Call between BeginDraw and EndDraw on `dc`.
unsafe fn fill_art(dc: &ID2D1DeviceContext, art: &ArtPixels, r: D2D_RECT_F, radius: f32) -> bool {
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_SIZE_U,
    };
    use windows::Win32::Graphics::Direct2D::{ID2D1RenderTarget, D2D1_BITMAP_PROPERTIES};
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    let Some(side) = art.side() else {
        return false;
    };
    let Ok(device) = dc.GetDevice() else {
        return false;
    };
    let device = device.as_raw() as usize;
    ART_CACHE.with(|slot| {
        let mut slot = slot.borrow_mut();
        let fresh = slot
            .as_ref()
            .is_some_and(|c| Arc::ptr_eq(&c.pixels, &art.0) && c.device == device);
        if !fresh {
            *slot = None;
            let props = D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
            };
            let brush = dc.cast::<ID2D1RenderTarget>().ok().and_then(|t| {
                let bitmap = t
                    .CreateBitmap(
                        D2D_SIZE_U {
                            width: side,
                            height: side,
                        },
                        Some(art.0.as_ptr().cast()),
                        side * 4,
                        &props,
                    )
                    .ok()?;
                t.CreateBitmapBrush(&bitmap, None, None).ok()
            });
            *slot = brush.map(|brush| ArtCache {
                pixels: art.0.clone(),
                device,
                brush,
                side,
            });
        }
        let Some(c) = slot.as_ref() else {
            return false;
        };
        let s = (r.right - r.left) / c.side as f32;
        c.brush.SetTransform(&Matrix3x2 {
            M11: s,
            M12: 0.0,
            M21: 0.0,
            M22: s,
            M31: r.left,
            M32: r.top,
        });
        c.brush.SetOpacity(1.0);
        dc.FillRoundedRectangle(&rounded(r, radius), &c.brush);
        true
    })
}

/// Now Playing contents for the Clear grid.
#[derive(Clone, Debug, PartialEq)]
pub struct CcMedia {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub prev_id: u32,
    pub play_id: u32,
    pub next_id: u32,
    pub tint: Option<Rgb>,
    pub art: Option<ArtPixels>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Widget {
    /// Panel title (13.5 pt bold). Optional right text (e.g. "85%") or a 38x22 switch.
    Title {
        label: String,
        right: String,
        toggle: Option<(u32, bool)>,
    },
    /// Control Center detail page header with a `‹` back button on the left.
    BackHeader {
        back_id: u32,
        label: String,
        toggle: Option<(u32, bool)>,
    },
    /// Secondary info line (e.g. "Power Source: Power Adapter").
    Subtitle { text: String },
    /// Thin separator line.
    Separator,
    /// 11 pt semibold section title (e.g. "Output", "Apps", "Known Networks").
    SectionHeader { label: String },
    /// Full-width slider with left/right icons (e.g. main volume at y=46).
    /// Clicking the left icon sends Click(mute_id) if mute_id != 0.
    Slider {
        id: u32,
        mute_id: u32,
        value: f32,
        muted: bool,
        left_icon: &'static str,
        right_icon: &'static str,
    },
    /// Per-row slider with a label on the left (slider starts at x=128, height 30).
    /// Clicking the label sends Click(mute_id) if mute_id != 0.
    LabeledSlider {
        id: u32,
        mute_id: u32,
        label: String,
        value: f32,
        muted: bool,
    },
    /// Choice row with a 26 pt icon circle on the left (height 32, e.g. Output devices).
    CircleRow {
        id: u32,
        label: String,
        icon: &'static str,
        active: bool,
    },
    /// Tray app row: real icon (Windows snapshot) + name; left/right clicks are passed on.
    TrayRow {
        id: u32,
        label: String,
        icon: Option<crate::system::tray::TrayIcon>,
    },
    /// Clickable action row (e.g. "Battery Settings…", "Sound Settings…").
    ActionRow { id: u32, label: String, height: f32 },
    /// Top of Classic Control Center: connectivity tile left (150x140) + Focus (65) + 2 small tiles.
    CcTopRow {
        conn: Box<[CcConnRow; 3]>,
        focus_id: u32,
        focus_label: String,
        focus_sub: String,
        focus_active: bool,
        left_small: CcSmallTile,
        right_small: CcSmallTile,
    },
    /// Control Center slider tile (Display / Sound, height 64 + 10 gap).
    CcSliderTile {
        title: String,
        status: String,
        header_id: u32,
        slider_id: u32,
        mute_id: u32,
        action_id: u32,
        action_icon: &'static str,
        value: f32,
        muted: bool,
        enabled: bool,
        left_icon: &'static str,
        right_icon: &'static str,
        // Edit mode: != 0 = "−" badge (remove) and dashed card; header = pick again.
        remove_id: u32,
    },
    /// Control Center Now Playing tile (44x44 art, title/artist, play/pause, next).
    CcMediaTile {
        title: String,
        artist: String,
        playing: bool,
        play_id: u32,
        next_id: u32,
        tint: Option<Rgb>,
        art: Option<ArtPixels>,
    },
    /// Bottom row of Control Center: 40x40 edit button + Screenshot button.
    CcBottomRow { edit_id: u32, shot_id: u32 },
    /// Clear/Frosted Control Center grid: connectivity capsules (Wi-Fi, Bluetooth, etc.) on the left, square
    /// Now Playing top right, two round buttons on row 3 right and row 4 left, Focus capsule.
    CcGrid {
        /// Three left capsules, then the fourth capsule (Focus slot).
        caps: Box<[CcConnRow; 4]>,
        /// None = no Now Playing (3-row grid).
        media: Option<CcMedia>,
        circles: Box<[CcSmallTile; 4]>,
        /// Edit mode: each slot dashed; `media_remove` != 0 = "−" badge on Now Playing.
        edit: bool,
        media_remove: u32,
    },
    /// Edit/picker page header: title left, optional text button (Reset) and main button (OK).
    CcEditHeader {
        title: String,
        ok_label: String,
        ok_id: u32,
        side_label: String,
        side_id: u32,
    },
    /// Control list row (picker and "All Controls"): icon, name, detail, mark.
    CcListRow {
        id: u32,
        icon: &'static str,
        name: String,
        desc: String,
        mark: ListMark,
    },
    /// Small centered capsule button ("Edit Controls").
    /// `side_id != 0`: a second button next to it ("Windows Controls"); the pair is centered.
    CcEditButton {
        id: u32,
        label: String,
        side_id: u32,
        side_label: String,
    },
    /// Pair of side-by-side action cards (e.g. Dark Mode & Night Light on the Display page).
    CcCardPair {
        left: CcSmallTile,
        right: CcSmallTile,
    },
    /// Weather panel header (height 78): city, condition icon, 34 pt temperature, H/L.
    WeatherHeader {
        city: String,
        temp: String,
        condition: String,
        range: String,
        icon: &'static str,
        icon_color: Option<Rgb>,
        // != 0: the city name (with a pin icon) is clickable to change location.
        loc_id: u32,
    },
    /// 5 hourly forecast columns of the Weather panel (height 86).
    WeatherHourly { hours: Vec<WeatherHourCell> },
    /// Notification Center card (height 55 + 8 gap; a stack > 1 shows layers below).
    NotifCard {
        id: u32,
        close_id: u32,
        app: String,
        title: String,
        body: String,
        // Relative time ("now", "5m ago", ...), right-aligned on the title line.
        time: String,
        icon: Option<crate::system::tray::TrayIcon>,
        stack_count: usize,
    },
    /// Small centered "Clear" glass pill (floating Notification Center); only the pill is clickable.
    NcClear { id: u32, label: String },
    /// Centered single-line note (e.g. "3 more notifications").
    Note { text: String },
    /// Wi-Fi network row (height 32): circle with 1-4 signal bars, name, lock/checkmark on the right;
    /// `busy` = "Connecting…" with a spinner; `forget_id` != 0 = "forget" button on hover.
    WifiRow {
        id: u32,
        label: String,
        bars: u8,
        locked: bool,
        connected: bool,
        busy: bool,
        forget_id: u32,
    },
    /// Bluetooth device row (height 40): icon circle, name, and status below it;
    /// `busy` = spinner + "Connecting…"; `forget_id` != 0 = "forget" button on hover.
    DeviceRow {
        id: u32,
        label: String,
        icon: &'static str,
        status: String,
        active: bool,
        busy: bool,
        forget_id: u32,
    },
    /// Large centered code (6-digit pairing PIN).
    BigCode { text: String },
    /// Single-line field (text in `textedit::with(id)`); `masked` = bullets; `eye_id` != 0 = eye button.
    TextField {
        id: u32,
        placeholder: String,
        masked: bool,
        eye_id: u32,
    },
    /// Two buttons in a row: Cancel (left) and the main button (right).
    ButtonPair {
        cancel_id: u32,
        ok_id: u32,
        ok_label: String,
        ok_enabled: bool,
    },
    /// Wrapped paragraph (error message or long note).
    Paragraph { text: String, error: bool },
    /// Large panel title (`large`) or semibold section header with a small accent dot on the left.
    Heading {
        label: String,
        accent: Option<Rgb>,
        large: bool,
    },
    /// Two large figures side by side, each (value, small label below).
    StatPair {
        left: (String, String),
        right: (String, String),
    },
    /// Label left, value right; full text contrast (not faded gray).
    KeyValue { label: String, value: String },
    /// Label + right text + progress capsule `fraction` (0..1). `warn` = color turns yellow/red at
    /// >= 75% / >= 90% (for "used"); without `warn` always the accent color.
    Meter {
        label: String,
        right: String,
        fraction: f32,
        warn: bool,
    },
    /// Calendar + Clock widget pair under Notification Center (height 116).
    NcWidgets {
        cal_weekday: String,
        cal_day: String,
        cal_month: String,
        clock_time: String,
        clock_date: String,
    },
}

impl Widget {
    pub fn height(&self) -> f32 {
        match self {
            Widget::Title {
                toggle: Some(_), ..
            } => 24.0,
            Widget::Title { .. } => TITLE_H,
            Widget::BackHeader { .. } => BACK_HEADER_H,
            Widget::Subtitle { .. } => SUBTITLE_H,
            Widget::Separator => SEPARATOR_H,
            Widget::SectionHeader { .. } => HEADER_H,
            Widget::Slider { .. } => SLIDER_H,
            Widget::LabeledSlider { .. } => LABELED_SLIDER_H,
            Widget::CircleRow { .. } | Widget::TrayRow { .. } => CIRCLE_ROW_H,
            Widget::ActionRow { height, .. } => *height,
            Widget::CcTopRow { .. } => CC_TOP_H + CC_GAP,
            Widget::CcSliderTile { .. } => CC_SLIDER_TILE_H + CC_GAP,
            Widget::CcMediaTile { .. } => CC_MEDIA_TILE_H + CC_GAP,
            Widget::CcBottomRow { .. } => CC_BOTTOM_H,
            Widget::CcCardPair { .. } => CC_CARD_PAIR_H + 8.0,
            Widget::CcGrid { media, .. } => grid_height(media.is_some()) + CC_GRID_GAP,
            Widget::CcEditHeader { .. } => CC_EDIT_HEADER_H + 6.0,
            Widget::CcListRow { .. } => CC_LIST_ROW_H + 6.0,
            Widget::CcEditButton { .. } => CC_EDIT_H + 8.0,
            Widget::WeatherHeader { .. } => WEATHER_HEADER_H,
            Widget::WeatherHourly { .. } => WEATHER_HOURLY_H,
            Widget::NotifCard { stack_count, .. } => {
                NOTIF_CARD_H + if *stack_count > 1 { 14.0 } else { 8.0 }
            }
            Widget::NcWidgets { .. } => NC_WIDGETS_H,
            Widget::Note { .. } => SUBTITLE_H,
            Widget::NcClear { .. } => NC_CLEAR_H,
            Widget::WifiRow { .. } => CIRCLE_ROW_H,
            Widget::DeviceRow { .. } => DEVICE_ROW_H,
            Widget::BigCode { .. } => BIG_CODE_H,
            Widget::TextField { .. } => FIELD_H,
            Widget::ButtonPair { .. } => BUTTON_PAIR_H,
            Widget::Paragraph { text, .. } => {
                wrap_count(text, PARA_CHARS) as f32 * PARA_LINE_H + 4.0
            }
            Widget::Heading { large: true, .. } => HEADING_LARGE_H,
            Widget::Heading { .. } => HEADING_H,
            Widget::StatPair { .. } => STAT_PAIR_H,
            Widget::KeyValue { .. } => KEY_VALUE_H,
            Widget::Meter { .. } => METER_H,
        }
    }

    pub fn hoverable(&self) -> bool {
        matches!(
            self,
            Widget::CircleRow { .. }
                | Widget::ActionRow { .. }
                | Widget::TrayRow { .. }
                | Widget::NotifCard { .. }
                | Widget::NcClear { .. }
                | Widget::WifiRow { .. }
                | Widget::DeviceRow { .. }
                | Widget::CcListRow { .. }
        )
    }
}

/// Contents of one status panel.
#[derive(Clone, Debug, PartialEq)]
pub struct PanelSpec {
    pub width: f32,
    pub radius: f32,
    pub margin: f32,
    pub top_pad: f32,
    pub bottom_pad: f32,
    pub widgets: Vec<Widget>,
    /// Default action id when Enter is pressed (e.g. Battery Settings…).
    pub enter_id: Option<u32>,
    /// Content animation hint (screen/mode and shake); default = no screen animation.
    pub anim: SpecAnim,
}

/// Animation hints from the spec owner to the panel painter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpecAnim {
    /// Screen (mode) number if the panel animates screen changes; higher = deeper.
    pub screen: Option<u8>,
    /// Shake counter: an increase shakes the text field once (wrong password).
    pub shake: u32,
    /// Esc with no focused field sends `Event::Cancel` (back one step) instead of closing.
    pub esc_cancel: bool,
}

/// Widget layout inside the card (card coordinates, logical pixels).
#[derive(Clone, Debug, PartialEq)]
pub struct PanelLayout {
    pub width: f32,
    pub height: f32,
    pub rows: Vec<(f32, f32)>,
}

/// Click/drag target inside the panel.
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

/// Track x range of a full slider on a card `width` wide.
pub fn full_slider_track(width: f32) -> (f32, f32) {
    (30.0, (width - 38.0).max(40.0))
}

/// Track x range of a labeled (per-app) slider on a card `width` wide.
pub fn labeled_slider_track(width: f32) -> (f32, f32) {
    (LABELED_TRACK_X, (width - 16.0).max(LABELED_TRACK_X + 20.0))
}

/// Track x range of the slider in a Control Center tile.
pub fn cc_slider_track(width: f32, margin: f32, has_action: bool) -> (f32, f32) {
    let left = margin + 32.0;
    let right = if has_action {
        width - margin - 42.0
    } else {
        width - margin - 30.0
    };
    (left, right.max(left + 40.0))
}

/// Clear grid cell (x, y, w, h; x relative to the card, y from the widget top).
pub struct GridCells {
    /// Three left capsules, then the fourth capsule (Focus slot).
    pub caps: [[f32; 4]; 4],
    pub media: Option<[f32; 4]>,
    pub circles: [[f32; 4]; 4],
}

/// With Now Playing: media top right (2 rows), rounds 0/1 right on row 3, rounds 2/3 left on row 4,
/// fourth capsule right on row 4. Without it: right column = fourth capsule, then two round pairs.
pub fn grid_cells(margin: f32, media: bool) -> GridCells {
    let (c, r, g) = (CC_GRID_COL, CC_GRID_ROW, CC_GRID_GAP);
    let row = |i: f32| i * (r + g);
    let right = margin + c + g;
    let left_caps = [
        [margin, row(0.0), c, r],
        [margin, row(1.0), c, r],
        [margin, row(2.0), c, r],
    ];
    if media {
        GridCells {
            caps: [
                left_caps[0],
                left_caps[1],
                left_caps[2],
                [right, row(3.0), c, r],
            ],
            media: Some([right, 0.0, c, 2.0 * r + g]),
            circles: [
                [right, row(2.0), r, r],
                [right + c - r, row(2.0), r, r],
                [margin, row(3.0), r, r],
                [margin + c - r, row(3.0), r, r],
            ],
        }
    } else {
        GridCells {
            caps: [
                left_caps[0],
                left_caps[1],
                left_caps[2],
                [right, row(0.0), c, r],
            ],
            media: None,
            circles: [
                [right, row(1.0), r, r],
                [right + c - r, row(1.0), r, r],
                [right, row(2.0), r, r],
                [right + c - r, row(2.0), r, r],
            ],
        }
    }
}

/// Play/next button positions in the Now Playing cell (center x, center y; card-relative).
/// Button centers (previous, play/pause, next) in the Clear grid Now Playing tile.
fn grid_media_buttons(media: [f32; 4]) -> [(f32, f32); 3] {
    let cy = media[1] + media[3] - 26.0;
    let cx = media[0] + media[2] / 2.0;
    [(cx - 36.0, cy), (cx, cy), (cx + 36.0, cy)]
}

fn inside(cell: [f32; 4], x: f32, y: f32) -> bool {
    x >= cell[0] && x <= cell[0] + cell[2] && y >= cell[1] && y <= cell[1] + cell[3]
}

/// Slider value 0..1 from an x position inside the card.
pub fn slider_value(x: f32, track_left: f32, track_right: f32) -> f32 {
    ((x - track_left) / (track_right - track_left).max(1.0)).clamp(0.0, 1.0)
}

/// Row index at height `y` (card coordinates, scroll offset included).
pub fn row_at(layout: &PanelLayout, y: f32, offset: f32) -> Option<usize> {
    let y = y + offset;
    layout
        .rows
        .iter()
        .position(|&(top, bottom)| y >= top && y < bottom)
}

/// Hit test at card coordinates `(x, y)` with scroll `offset`.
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
    let (row_top, _) = layout.rows[i];
    let ly = y + offset - row_top;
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
        Widget::WeatherHeader { loc_id, .. } => {
            let right = spec.width - spec.margin - 36.0;
            (*loc_id != 0 && ly <= 26.0 && x >= spec.margin && x <= right)
                .then_some((i, Hit::Click(*loc_id)))
        }
        Widget::BackHeader {
            back_id, toggle, ..
        } => {
            if let Some((tid, _)) = toggle {
                let right = spec.width - spec.margin;
                let left = right - TOGGLE_W;
                if x >= left - 4.0 && x <= right + 4.0 {
                    return Some((i, Hit::Toggle(*tid)));
                }
            }
            if *back_id != 0
                && x <= spec.width
                    - spec.margin
                    - if toggle.is_some() {
                        TOGGLE_W + 10.0
                    } else {
                        0.0
                    }
            {
                return Some((i, Hit::Click(*back_id)));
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
        Widget::NcClear { id, label } => {
            let pw = nc_clear_width(label);
            if (x - spec.width / 2.0).abs() <= pw / 2.0 && ly > 1.0 && ly < NC_CLEAR_H - 1.0 {
                Some((i, Hit::Click(*id)))
            } else {
                None
            }
        }
        Widget::WifiRow {
            id,
            forget_id,
            busy,
            ..
        } => {
            let right = spec.width - spec.margin;
            if *forget_id != 0 && !*busy && x >= right - 50.0 && x <= right - 26.0 {
                return Some((i, Hit::Click(*forget_id)));
            }
            Some((i, Hit::Click(*id)))
        }
        Widget::DeviceRow {
            id,
            forget_id,
            busy,
            ..
        } => {
            let right = spec.width - spec.margin;
            if *forget_id != 0 && !*busy && x >= right - 30.0 && x <= right {
                return Some((i, Hit::Click(*forget_id)));
            }
            Some((i, Hit::Click(*id)))
        }
        Widget::TextField { id, eye_id, .. } => {
            let (l, r) = field_box(spec);
            if x < l || x > r || ly < 2.0 || ly > FIELD_H - 4.0 {
                return None;
            }
            if *eye_id != 0 && x >= r - 28.0 {
                return Some((i, Hit::Click(*eye_id)));
            }
            Some((i, Hit::Click(*id)))
        }
        Widget::ButtonPair {
            cancel_id,
            ok_id,
            ok_enabled,
            ..
        } => {
            let (l, r) = field_box(spec);
            let mid = (l + r) / 2.0;
            if ly < 4.0 || ly > BUTTON_PAIR_H - 4.0 || x < l || x > r {
                return None;
            }
            if x < mid - 3.0 {
                Some((i, Hit::Click(*cancel_id)))
            } else if x > mid + 3.0 && *ok_enabled {
                Some((i, Hit::Click(*ok_id)))
            } else {
                None
            }
        }
        Widget::CircleRow { id, .. }
        | Widget::ActionRow { id, .. }
        | Widget::TrayRow { id, .. } => {
            if *id != 0 {
                Some((i, Hit::Click(*id)))
            } else {
                None
            }
        }
        Widget::CcTopRow {
            conn,
            focus_id,
            left_small,
            right_small,
            ..
        } => {
            if ly > CC_TOP_H {
                return None;
            }
            let m = spec.margin;
            let left_w = 150.0;
            let right_x = m + left_w + CC_GAP;
            let right_w = (spec.width - m - right_x).max(60.0);
            if x >= m && x <= m + left_w {
                let row_h = (CC_TOP_H - 16.0) / 3.0;
                let idx = ((ly - 8.0) / row_h).floor() as isize;
                if (0..3).contains(&idx) {
                    let item = &conn[idx as usize];
                    if x <= m + 42.0 && item.circle_id != 0 {
                        return Some((i, Hit::Click(item.circle_id)));
                    }
                    if item.detail_id != 0 {
                        return Some((i, Hit::Click(item.detail_id)));
                    }
                    if item.circle_id != 0 {
                        return Some((i, Hit::Click(item.circle_id)));
                    }
                }
            } else if x >= right_x && x <= right_x + right_w {
                let focus_h = 65.0;
                if ly <= focus_h {
                    if *focus_id != 0 {
                        return Some((i, Hit::Click(*focus_id)));
                    }
                } else if ly >= focus_h + CC_GAP {
                    let half = (right_w - CC_GAP) / 2.0;
                    if x <= right_x + half {
                        if left_small.id != 0 {
                            return Some((i, Hit::Click(left_small.id)));
                        }
                    } else if x >= right_x + half + CC_GAP && right_small.id != 0 {
                        return Some((i, Hit::Click(right_small.id)));
                    }
                }
            }
            None
        }
        Widget::CcGrid {
            caps,
            media,
            circles,
            edit,
            media_remove,
        } => {
            let g = grid_cells(spec.margin, media.is_some());
            let id = |v: u32| (v != 0).then_some((i, Hit::Click(v)));
            for (cell, item) in g.caps.iter().zip(caps.iter()) {
                if inside(*cell, x, ly) {
                    if x <= cell[0] + 56.0 && item.circle_id != 0 {
                        return id(item.circle_id);
                    }
                    return id(item.detail_id).or(id(item.circle_id));
                }
            }
            if let (Some(cell), Some(m)) = (g.media, media) {
                if inside(cell, x, ly) {
                    if *edit {
                        return (x <= cell[0] + 26.0 && ly <= cell[1] + 26.0)
                            .then(|| id(*media_remove))
                            .flatten();
                    }
                    let ids = [m.prev_id, m.play_id, m.next_id];
                    for ((bx, by), bid) in grid_media_buttons(cell).into_iter().zip(ids) {
                        if (x - bx).abs() <= 16.0 && (ly - by).abs() <= 16.0 {
                            return id(bid);
                        }
                    }
                    return None;
                }
            }
            for (cell, tile) in g.circles.iter().zip(circles.iter()) {
                if inside(*cell, x, ly) {
                    return id(tile.id);
                }
            }
            None
        }
        Widget::CcEditHeader {
            ok_id,
            side_id,
            side_label,
            ..
        } => {
            if ly > CC_EDIT_HEADER_H {
                return None;
            }
            let right = spec.width - spec.margin;
            let (ok, side) = edit_header_buttons(right, side_label);
            if *ok_id != 0 && x >= ok.0 && x <= ok.1 {
                return Some((i, Hit::Click(*ok_id)));
            }
            if *side_id != 0 && x >= side.0 && x <= side.1 {
                return Some((i, Hit::Click(*side_id)));
            }
            None
        }
        Widget::CcListRow { id, .. } => {
            (ly <= CC_LIST_ROW_H && x >= spec.margin && x <= spec.width - spec.margin && *id != 0)
                .then_some((i, Hit::Click(*id)))
        }
        Widget::CcEditButton { id, side_id, .. } => {
            if ly > CC_EDIT_H {
                return None;
            }
            let (main, side) = cc_edit_buttons(spec.width, *side_id != 0);
            if *id != 0 && x >= main.0 && x <= main.1 {
                return Some((i, Hit::Click(*id)));
            }
            side.filter(|s| x >= s.0 && x <= s.1)
                .map(|_| (i, Hit::Click(*side_id)))
        }
        Widget::CcSliderTile {
            header_id,
            slider_id,
            mute_id,
            action_id,
            enabled,
            remove_id,
            ..
        } => {
            if ly > CC_SLIDER_TILE_H || x < spec.margin || x > spec.width - spec.margin {
                return None;
            }
            if *remove_id != 0 {
                // Edit mode: the top-left "−" badge removes, anywhere else picks again.
                if x <= spec.margin + 26.0 && ly <= 26.0 {
                    return Some((i, Hit::Click(*remove_id)));
                }
                return (*header_id != 0).then_some((i, Hit::Click(*header_id)));
            }
            if ly < 28.0 {
                return (*header_id != 0).then_some((i, Hit::Click(*header_id)));
            }
            let has_action = *action_id != 0;
            let (left, right) = cc_slider_track(spec.width, spec.margin, has_action);
            if has_action && x >= spec.width - spec.margin - 36.0 {
                return Some((i, Hit::Click(*action_id)));
            }
            if *mute_id != 0 && x < left - 4.0 {
                return Some((i, Hit::Click(*mute_id)));
            }
            if *enabled && *slider_id != 0 && x >= left - 4.0 && x <= right + 8.0 {
                return Some((
                    i,
                    Hit::Slider {
                        id: *slider_id,
                        track_left: left,
                        track_right: right,
                    },
                ));
            }
            None
        }
        Widget::CcMediaTile {
            play_id, next_id, ..
        } => {
            if ly > CC_MEDIA_TILE_H || x < spec.margin || x > spec.width - spec.margin {
                return None;
            }
            let right_edge = spec.width - spec.margin - 10.0;
            if *next_id != 0 && x >= right_edge - 28.0 && x <= right_edge + 4.0 {
                return Some((i, Hit::Click(*next_id)));
            }
            if *play_id != 0 && x >= right_edge - 62.0 && x < right_edge - 28.0 {
                return Some((i, Hit::Click(*play_id)));
            }
            None
        }
        Widget::CcBottomRow { edit_id, shot_id } => {
            if ly > CC_BOTTOM_H {
                return None;
            }
            let m = spec.margin;
            if *edit_id != 0 && x >= m && x <= m + CC_BOTTOM_H {
                return Some((i, Hit::Click(*edit_id)));
            }
            let shot_x = m + CC_BOTTOM_H + CC_GAP;
            if *shot_id != 0 && x >= shot_x && x <= spec.width - m {
                return Some((i, Hit::Click(*shot_id)));
            }
            None
        }
        Widget::CcCardPair { left, right } => {
            if ly > CC_CARD_PAIR_H {
                return None;
            }
            let m = spec.margin;
            let total = spec.width - 2.0 * m;
            let half = (total - CC_GAP) / 2.0;
            if x >= m && x <= m + half && left.id != 0 {
                return Some((i, Hit::Click(left.id)));
            }
            if x >= m + half + CC_GAP && x <= m + total && right.id != 0 {
                return Some((i, Hit::Click(right.id)));
            }
            None
        }
        Widget::NotifCard { id, close_id, .. } => {
            if ly > NOTIF_CARD_H || x < spec.margin || x > spec.width - spec.margin {
                return None;
            }
            // Close button: circle at the card's top-left corner (shown on hover).
            let (cx, cy) = notif_close_center(spec.margin);
            if *close_id != 0 && (x - cx).hypot(ly - cy) <= 11.0 {
                return Some((i, Hit::Click(*close_id)));
            }
            if *id != 0 {
                return Some((i, Hit::Click(*id)));
            }
            None
        }
        _ => None,
    }
}

pub struct PanelFonts {
    title: IDWriteTextFormat,
    right: IDWriteTextFormat,
    row: IDWriteTextFormat,
    subtitle: IDWriteTextFormat,
    subtitle_center: IDWriteTextFormat,
    para: IDWriteTextFormat,
    code: IDWriteTextFormat,
    header: IDWriteTextFormat,
    tile_title: IDWriteTextFormat,
    tile_sub: IDWriteTextFormat,
    tile_center: IDWriteTextFormat,
    tile_center_bold: IDWriteTextFormat,
    /// Capsule button (OK): semibold, centered.
    button: IDWriteTextFormat,
    tile_right: IDWriteTextFormat,
    temp_big: IDWriteTextFormat,
    heading_large: IDWriteTextFormat,
    heading: IDWriteTextFormat,
    stat: IDWriteTextFormat,
    icon_xs: IDWriteTextFormat,
    icon_sm: IDWriteTextFormat,
    icon_md: IDWriteTextFormat,
    icon_lg: IDWriteTextFormat,
    icon_xl: IDWriteTextFormat,
}

impl PanelFonts {
    pub fn new(family: &str, font_size: f32) -> Result<Self> {
        // SAFETY: shared DirectWrite factory; the string lives for the duration of the call.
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
            let base = tokens::body(font_size);
            Ok(Self {
                title: format(
                    &text,
                    DWRITE_FONT_WEIGHT_BOLD,
                    tokens::title(base),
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
                    tokens::secondary(base),
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?,
                subtitle_center: format(
                    &text,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    tokens::secondary(base),
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                )?,
                para: {
                    let f = format(
                        &text,
                        DWRITE_FONT_WEIGHT_NORMAL,
                        tokens::secondary(base),
                        DWRITE_TEXT_ALIGNMENT_LEADING,
                    )?;
                    f.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
                    f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
                    f
                },
                code: format(
                    &text,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    30.0,
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                )?,
                header: format(
                    &text,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    tokens::caption(base),
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?,
                tile_title: format(
                    &text,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    tokens::secondary(base),
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?,
                tile_sub: format(
                    &text,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    tokens::caption(base),
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?,
                tile_center: format(
                    &text,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    tokens::caption(base),
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                )?,
                button: format(
                    &text,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    tokens::secondary(base),
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                )?,
                tile_center_bold: format(
                    &text,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    tokens::emphasis(base),
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                )?,
                tile_right: format(
                    &text,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    tokens::caption(base),
                    DWRITE_TEXT_ALIGNMENT_TRAILING,
                )?,
                heading_large: format(
                    &text,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    tokens::heading_large(base),
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?,
                heading: format(
                    &text,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    tokens::heading(base),
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?,
                stat: format(
                    &text,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    tokens::stat(base),
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?,
                temp_big: format(
                    &text,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    34.0,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?,
                icon_xs: format(
                    &icons,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    8.0,
                    DWRITE_TEXT_ALIGNMENT_CENTER,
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
                icon_lg: format(
                    &icons,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    16.0,
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                )?,
                icon_xl: format(
                    &icons,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    21.0,
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                )?,
            })
        }
    }
}

/// Secondary text that stays readable on blurred glass (more contrast than `look.secondary`).
fn soft_text(look: &PanelLook) -> (Rgb, f32) {
    (look.text.0, look.text.1 * 0.74)
}

/// Progress capsule fill: accent; with `warn`, yellow from 75% and red from 90%.
pub fn meter_tone(fraction: f32, warn: bool, accent: Rgb) -> Rgb {
    match fraction {
        f if warn && f >= 0.9 => tokens::DANGER,
        f if warn && f >= 0.75 => tokens::WARN,
        _ => accent,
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
        // SAFETY: the brush belongs to this dc.
        unsafe { self.brush.SetColor(&paint(c)) }
    }

    fn text(&self, s: &str, format: &IDWriteTextFormat, r: D2D_RECT_F) {
        if s.is_empty() {
            return;
        }
        let wide: Vec<u16> = s.encode_utf16().collect();
        // SAFETY: between BeginDraw and EndDraw.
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

    /// Text centered in `pill` (the capsule/button rect as is): `format` must be center-aligned; vertical
    /// centering comes from the DirectWrite paragraph, so there is no manual offset.
    fn centered(&self, s: &str, format: &IDWriteTextFormat, pill: D2D_RECT_F) {
        self.text(s, format, pill);
    }

    fn circle(&self, cx: f32, cy: f32, r: f32) {
        let e = D2D1_ELLIPSE {
            point: Vector2 { X: cx, Y: cy },
            radiusX: r,
            radiusY: r,
        };
        // SAFETY: between BeginDraw and EndDraw.
        unsafe { self.dc.FillEllipse(&e, &self.brush) }
    }

    fn ring(&self, cx: f32, cy: f32, r: f32, width: f32) {
        let e = D2D1_ELLIPSE {
            point: Vector2 { X: cx, Y: cy },
            radiusX: r,
            radiusY: r,
        };
        // SAFETY: between BeginDraw and EndDraw.
        unsafe { self.dc.DrawEllipse(&e, &self.brush, width, None) }
    }
}

/// A "Connecting…" spinner is showing and needs the frame clock.
pub fn spins(spec: &PanelSpec) -> bool {
    spec.widgets.iter().any(|w| {
        matches!(
            w,
            Widget::WifiRow { busy: true, .. } | Widget::DeviceRow { busy: true, .. }
        )
    })
}

/// Keyboard navigation direction in the picker list/grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavDir {
    Up,
    Down,
    Left,
    Right,
}

/// Keyboard-navigable items (`CcListRow` rows): (widget index, id), in order.
pub fn nav_items(spec: &PanelSpec) -> Vec<(usize, u32)> {
    spec.widgets
        .iter()
        .enumerate()
        .filter_map(|(i, w)| match w {
            Widget::CcListRow { id, .. } if *id != 0 => Some((i, *id)),
            _ => None,
        })
        .collect()
}

/// Index of the next item in a `cols`-column grid of `count` items (row by row). No wrapping: stays put
/// at the edges. With no selection (`None`): Down/Right picks the first, Up/Left the last. Sideways
/// arrows do nothing in a single-column list.
pub fn nav_step(cur: Option<usize>, count: usize, cols: usize, dir: NavDir) -> Option<usize> {
    if count == 0 {
        return None;
    }
    let cols = cols.max(1);
    let Some(i) = cur.map(|c| c.min(count - 1)) else {
        return Some(match dir {
            NavDir::Down | NavDir::Right => 0,
            NavDir::Up | NavDir::Left => count - 1,
        });
    };
    let next = match dir {
        NavDir::Left if cols > 1 && i % cols > 0 => i - 1,
        NavDir::Right if cols > 1 && i % cols + 1 < cols && i + 1 < count => i + 1,
        NavDir::Up if i >= cols => i - cols,
        NavDir::Down if i + cols < count => i + cols,
        _ => i,
    };
    Some(next)
}

/// Text field ids in the panel, in order.
pub fn fields(spec: &PanelSpec) -> Vec<u32> {
    spec.widgets
        .iter()
        .filter_map(|w| match w {
            Widget::TextField { id, .. } => Some(*id),
            _ => None,
        })
        .collect()
}

/// (masked, eye_id) of field `id`.
pub fn field_info(spec: &PanelSpec, id: u32) -> Option<bool> {
    spec.widgets.iter().find_map(|w| match w {
        Widget::TextField {
            id: fid, masked, ..
        } if *fid == id => Some(*masked),
        _ => None,
    })
}

/// Text field origin: (text left, visible width) in card coordinates for row `row`.
pub fn field_text_origin(spec: &PanelSpec) -> (f32, f32) {
    let (l, r) = field_box(spec);
    let eye = spec
        .widgets
        .iter()
        .any(|w| matches!(w, Widget::TextField { eye_id, .. } if *eye_id != 0));
    (l + 9.0, (r - l) - 18.0 - if eye { 22.0 } else { 0.0 })
}

/// Notification Center panel (cards or calendar/clock widgets): the only one whose content is animated.
pub fn animates(spec: &PanelSpec) -> bool {
    spec.widgets
        .iter()
        .any(|w| matches!(w, Widget::NotifCard { .. } | Widget::NcWidgets { .. }))
}

/// Control Center main page (grid/tiles/sliders): its tiles appear in sequence when the panel opens.
pub fn staggers_on_open(spec: &PanelSpec) -> bool {
    spec.widgets.iter().any(|w| {
        matches!(
            w,
            Widget::CcGrid { edit: false, .. }
                | Widget::CcSliderTile { .. }
                | Widget::CcMediaTile { .. }
        )
    })
}

/// Animation cells in `CcGrid`: 4 capsules (0..4), Now Playing (4), 4 round buttons (5..9).
pub const GRID_SLOTS: usize = 9;

/// Staggered entrance schedule: one `RowAnim` per widget (the grid does not move as one row) and per
/// grid cell, ordered top to bottom then left to right by on-screen cell position.
pub fn stagger_plan(spec: &PanelSpec) -> (Vec<RowAnim>, Vec<RowAnim>) {
    // Units: (widget index, top, left, cell slot); slot `usize::MAX` = the whole widget.
    let mut units: Vec<(usize, i32, i32, usize)> = Vec::new();
    for (i, wd) in spec.widgets.iter().enumerate() {
        if let Widget::CcGrid { media, .. } = wd {
            let g = grid_cells(spec.margin, media.is_some());
            let mut put = |slot: usize, c: [f32; 4]| {
                units.push((i, c[1].round() as i32, c[0].round() as i32, slot))
            };
            for (k, c) in g.caps.iter().enumerate() {
                put(k, *c);
            }
            if let Some(c) = g.media {
                put(4, c);
            }
            for (k, c) in g.circles.iter().enumerate() {
                put(5 + k, *c);
            }
        } else {
            units.push((i, 0, 0, usize::MAX));
        }
    }
    units.sort_by_key(|&(i, y, x, _)| (i, y, x));
    let n = units.len();
    let mut rows = vec![RowAnim::STILL; spec.widgets.len()];
    let mut cells = vec![RowAnim::STILL; GRID_SLOTS];
    for (k, &(i, _, _, slot)) in units.iter().enumerate() {
        let a = super::anim::unit_enter(k, n);
        if slot == usize::MAX {
            rows[i] = a;
        } else {
            cells[slot] = a;
        }
    }
    (rows, cells)
}

/// Changed spec content is animated (Notification Center or a screen-numbered panel).
pub fn animates_content(spec: &PanelSpec) -> bool {
    animates(spec) || spec.anim.screen.is_some()
}

/// An existing row that just became connected: its checkmark scales in.
pub fn pop_state(w: &Widget) -> bool {
    matches!(
        w,
        Widget::WifiRow {
            connected: true,
            ..
        }
    )
}

/// Vertical start of an entering row when it is not the 8 pt rise (the error message drops from above).
pub fn enter_dy(w: &Widget) -> Option<f32> {
    matches!(w, Widget::Paragraph { error: true, .. }).then_some(-super::anim::ERROR_DROP)
}

/// Initial scale of an entering row (large PIN code).
pub fn enter_scale(w: &Widget) -> Option<f32> {
    matches!(w, Widget::BigCode { .. }).then_some(super::anim::CODE_FROM)
}

/// Row identity key to match old and new rows on a spec change (content such as relative time and icon
/// is excluded, so the same row is still recognized).
pub fn row_key(w: &Widget) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    match w {
        Widget::NotifCard {
            app, title, body, ..
        } => ("card", app, title, body).hash(&mut h),
        Widget::ActionRow { id, label, .. } => ("action", id, label).hash(&mut h),
        Widget::Subtitle { text } | Widget::Note { text } => ("text", text).hash(&mut h),
        Widget::NcClear { id, .. } => ("clear", id).hash(&mut h),
        Widget::Heading { label, .. } => ("heading", label).hash(&mut h),
        Widget::KeyValue { label, .. } | Widget::Meter { label, .. } => ("kv", label).hash(&mut h),
        Widget::StatPair { left, right } => ("stat", &left.1, &right.1).hash(&mut h),
        Widget::CcSliderTile { title, .. } => ("slider", title).hash(&mut h),
        Widget::CcListRow { name, .. } => ("cclist", name).hash(&mut h),
        // By name only (not id/position) so a row that changes section or order slides.
        Widget::WifiRow { label, .. } | Widget::DeviceRow { label, .. } => {
            ("dev", label).hash(&mut h)
        }
        other => std::mem::discriminant(other).hash(&mut h),
    }
    h.finish()
}

/// A leaving row (no longer in the spec): drawn at its old position with `fx`.
pub struct Leaving<'a> {
    pub widget: &'a Widget,
    pub rows: (f32, f32),
    pub fx: RowFx,
}

/// Row being pressed (press feedback): `id` = id of the element hit (x button, etc.).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Press {
    pub row: usize,
    pub id: Option<u32>,
    pub amount: f32,
}

pub struct PanelCard<'a> {
    /// Per-row animation effects (parallel to `spec.widgets`); empty = still.
    pub fx: &'a [RowFx],
    /// Per-cell effects of the Control Center grid (`GRID_SLOTS`); empty = still.
    pub cells: &'a [RowFx],
    pub leaving: &'a [Leaving<'a>],
    pub press: Option<Press>,
    /// Text field with keyboard focus, and the caret blink phase (lit).
    pub focus: Option<u32>,
    pub caret_on: bool,
    /// Text field focus ring fade-in (0..1).
    pub focus_amt: f32,
    /// Primary button fading between enabled and disabled: (ok_id, enabled amount 0..1).
    pub btn: Option<(u32, f32)>,
    pub spec: &'a PanelSpec,
    pub layout: &'a PanelLayout,
    pub hover: Option<usize>,
    pub hover_id: Option<u32>,
    pub offset: f32,
    pub view: f32,
    pub margin: f32,
    pub look: &'a PanelLook,
    pub scale: f32,
}

/// Paint the panel card: color layer, widgets, Classic double edge (dark outside + light inside).
/// Clear/Frosted Control Center: a page made only of tiles is painted as separate glass modules with
/// no container. Detail pages still use an ordinary card.
pub fn floats(spec: &PanelSpec, look: &PanelLook) -> bool {
    look.floating
        && !spec.widgets.is_empty()
        && spec.widgets.iter().all(|w| {
            matches!(
                w,
                Widget::CcTopRow { .. }
                    | Widget::CcGrid { .. }
                    | Widget::CcEditButton { .. }
                    | Widget::CcEditHeader { .. }
                    | Widget::CcListRow { .. }
                    | Widget::CcSliderTile { .. }
                    | Widget::CcMediaTile { .. }
                    | Widget::CcBottomRow { .. }
                    | Widget::Title { .. }
                    | Widget::Separator
                    | Widget::Subtitle { .. }
                    | Widget::ActionRow { .. }
                    | Widget::NotifCard { .. }
                    | Widget::NcWidgets { .. }
                    | Widget::Note { .. }
                    | Widget::NcClear { .. }
            )
        })
        // Notification Center needs glass modules (cards/widgets), else the panel has no backdrop.
        && (spec.widgets.iter().any(|w| !matches!(
                w,
                Widget::Title { .. }
                    | Widget::Separator
                    | Widget::Subtitle { .. }
                    | Widget::ActionRow { .. }
            )))
}

/// Glass modules painted since the last `draw_panel` (x, y, w, h, radius; logical pixels including
/// margin). `None` = not module mode.
#[derive(Default)]
struct TileGlass {
    /// (x, y, w, h, radius, opacity).
    pieces: Vec<[f32; 6]>,
    /// Effect of the row being painted (dx, dy, opacity): its glass piece moves and fades with it.
    fx: (f32, f32, f32),
    /// System dark/light (module text is always white, but the tint follows the theme).
    dark: bool,
    frosted: bool,
    scale: f32,
    /// Notification Center: clearer glass tint and text that follows the theme (not white).
    notif: bool,
}

thread_local! {
    static TILE_GLASS: std::cell::RefCell<Option<TileGlass>> = const { std::cell::RefCell::new(None) };
}

thread_local! {
    /// Connected checkmark scale on the row being painted (1 = normal).
    static ROW_POP: std::cell::Cell<f32> = const { std::cell::Cell::new(1.0) };
}

thread_local! {
    /// How far the painted card's x button is pressed (0..1).
    static CLOSE_PRESS: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) };
}

/// Uniform opacity layer for a fading row (paired with `PopLayer`).
/// Opacity layer only if the row is actually transparent.
fn opacity_layer_needed(alpha: f32) -> bool {
    alpha < 0.999
}

unsafe fn push_opacity(dc: &ID2D1DeviceContext, alpha: f32) {
    push_opacity_in(
        dc,
        alpha,
        D2D_RECT_F {
            left: -1.0e6,
            top: -1.0e6,
            right: 1.0e6,
            bottom: 1.0e6,
        },
    );
}

thread_local! {
    /// How far the painted row is pressed (0..1); darkens glass tiles.
    static ROW_PRESS: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) };
}

thread_local! {
    /// The panel being painted is Notification Center (tint of Classic non-glass cards).
    static NOTIF_PANEL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Take the glass pieces from the last paint (empty if the panel is not in module mode).
pub fn take_pieces() -> Vec<[f32; 6]> {
    TILE_GLASS.with(|t| t.borrow_mut().take().map(|g| g.pieces).unwrap_or_default())
}

/// Glass module radius: Clear capsules up to 24; Frosted smaller (14 for wide tiles,
/// 20 for tall tiles, otherwise capsules up to 16).
fn tile_radius(w: f32, h: f32, frosted: bool) -> f32 {
    if !frosted {
        (h / 2.0).min(24.0)
    } else if w > 200.0 {
        14.0
    } else if h > 100.0 {
        20.0
    } else {
        (h / 2.0).min(16.0)
    }
}

/// Colors for module pages: white text and symbols on glass.
fn floating_look(look: &PanelLook, notif: bool) -> PanelLook {
    if notif {
        return *look;
    }
    let white = Rgb(255, 255, 255);
    PanelLook {
        dark: true,
        text: (white, 0.96),
        secondary: (white, 0.72),
        disabled: tokens::disabled(white),
        separator: (white, 0.18),
        hover: (white, 0.10),
        ..*look
    }
}

pub fn draw_panel(dc: &ID2D1DeviceContext, fonts: &PanelFonts, c: &PanelCard) -> Result<()> {
    let floating = floats(c.spec, c.look);
    let notif = c
        .spec
        .widgets
        .iter()
        .any(|w| matches!(w, Widget::NotifCard { .. } | Widget::NcWidgets { .. }));
    NOTIF_PANEL.with(|n| n.set(notif));
    let float_look = floating_look(c.look, notif);
    TILE_GLASS.with(|t| {
        *t.borrow_mut() = floating.then(|| TileGlass {
            pieces: Vec::new(),
            fx: (0.0, 0.0, 1.0),
            dark: c.look.dark,
            frosted: c.look.glass == GlassMaterial::Frosted,
            scale: c.scale,
            notif,
        })
    });
    let look = if floating { &float_look } else { c.look };
    let spec = c.spec;
    let (x0, y0) = (c.margin, c.margin);
    let w = c.layout.width;
    let snap = |v: f32| (v * c.scale).round() / c.scale;
    // SAFETY: between BeginDraw and EndDraw; PushAxisAlignedClip is paired with Pop.
    unsafe {
        let pen = Pen {
            dc,
            brush: dc.CreateSolidColorBrush(&paint(look.tint), None)?,
        };
        let body = rounded(rect(x0, y0, w, c.view), spec.radius);
        if !floating {
            dc.FillRoundedRectangle(&body, &pen.brush);
        }

        dc.PushAxisAlignedClip(&rect(x0, y0, w, c.view), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

        let track_bg = if look.dark {
            (Rgb(255, 255, 255), 0.14)
        } else {
            (Rgb(0, 0, 0), 0.09)
        };
        let inactive_circle = if look.dark {
            (Rgb(255, 255, 255), 0.11)
        } else {
            (Rgb(0, 0, 0), 0.08)
        };

        // Spec rows plus leaving rows (index usize::MAX: never hovered or pressed).
        let items = spec
            .widgets
            .iter()
            .enumerate()
            .map(|(i, wd)| {
                let fx = c.fx.get(i).copied().unwrap_or(RowFx::NONE);
                (i, wd, c.layout.rows[i], fx)
            })
            .chain(
                c.leaving
                    .iter()
                    .map(|l| (usize::MAX, l.widget, l.rows, l.fx)),
            );
        for (i, widget, (top, bottom), fx) in items {
            let y = y0 + top - c.offset;
            let h = bottom - top;
            if y + h < y0 || y > y0 + c.view {
                continue;
            }
            let pressed = c.press.filter(|p| p.row == i);
            let close_press = matches!(
                (widget, pressed),
                (Widget::NotifCard { close_id, .. }, Some(p)) if p.id == Some(*close_id) && *close_id != 0
            );
            ROW_PRESS.with(|p| {
                p.set(match pressed {
                    Some(p) if !close_press => p.amount,
                    _ => 0.0,
                })
            });
            CLOSE_PRESS.with(|p| {
                p.set(if close_press {
                    pressed.map_or(0.0, |p| p.amount)
                } else {
                    0.0
                })
            });
            let moved = !fx.is_none();
            let layered = moved && opacity_layer_needed(fx.alpha);
            if moved {
                TILE_GLASS.with(|t| {
                    if let Some(g) = t.borrow_mut().as_mut() {
                        g.fx = (fx.dx, fx.dy, fx.alpha);
                    }
                });
                let mut base = Matrix3x2::default();
                dc.GetTransform(&mut base);
                // Device/Wi-Fi rows: scale the checkmark only (ROW_POP); other rows: scale the row.
                let pop_row = matches!(widget, Widget::WifiRow { .. } | Widget::DeviceRow { .. });
                ROW_POP.with(|p| p.set(if pop_row { fx.scale } else { 1.0 }));
                let sc = if pop_row { 1.0 } else { fx.scale };
                let (cx, cy) = (x0 + w / 2.0, y + h / 2.0);
                let local = Matrix3x2 {
                    M11: sc,
                    M12: 0.0,
                    M21: 0.0,
                    M22: sc,
                    M31: cx * (1.0 - sc) + fx.dx,
                    M32: cy * (1.0 - sc) + fx.dy,
                };
                dc.SetTransform(&(local * base));
                // Full alpha needs no offscreen layer (same result).
                if layered {
                    push_opacity(dc, fx.alpha);
                }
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
                Widget::Heading {
                    label,
                    accent,
                    large,
                } => {
                    let left = x0 + spec.margin;
                    let mut tx = left;
                    if let Some(a) = accent {
                        pen.set((*a, 1.0));
                        pen.circle(left + 4.5, y + h / 2.0, 4.5);
                        tx += 17.0;
                    }
                    pen.set(look.text);
                    let font = if *large {
                        &fonts.heading_large
                    } else {
                        &fonts.heading
                    };
                    pen.text(label, font, rect(tx, y, x0 + w - spec.margin - tx, h));
                }
                Widget::StatPair { left, right } => {
                    let m = spec.margin;
                    let half = (w - 2.0 * m) / 2.0;
                    for (i, (value, label)) in [left, right].into_iter().enumerate() {
                        let cx = x0 + m + i as f32 * half;
                        pen.set(look.text);
                        pen.text(value, &fonts.stat, rect(cx, y + 2.0, half - 6.0, 30.0));
                        pen.set(soft_text(look));
                        pen.text(label, &fonts.subtitle, rect(cx, y + 32.0, half - 6.0, 16.0));
                    }
                }
                Widget::KeyValue { label, value } => {
                    let r = rect(x0 + spec.margin, y, w - 2.0 * spec.margin, h);
                    pen.set(soft_text(look));
                    pen.text(label, &fonts.row, r);
                    pen.set(look.text);
                    pen.text(value, &fonts.right, r);
                }
                Widget::Meter {
                    label,
                    right,
                    fraction,
                    warn,
                } => {
                    let l = x0 + spec.margin;
                    let tw = w - 2.0 * spec.margin;
                    pen.set(soft_text(look));
                    pen.text(label, &fonts.subtitle, rect(l, y + 4.0, tw, 18.0));
                    pen.set(look.text);
                    pen.text(right, &fonts.right, rect(l, y + 4.0, tw, 18.0));
                    let by = y + 28.0;
                    pen.set((look.text.0, 0.18));
                    dc.FillRoundedRectangle(
                        &rounded(rect(l, by, tw, METER_BAR_H), METER_BAR_H / 2.0),
                        &pen.brush,
                    );
                    let f = fraction.clamp(0.0, 1.0);
                    if f > 0.0 {
                        pen.set((meter_tone(f, *warn, look.accent), 1.0));
                        let fw = (tw * f).max(METER_BAR_H);
                        dc.FillRoundedRectangle(
                            &rounded(rect(l, by, fw, METER_BAR_H), METER_BAR_H / 2.0),
                            &pen.brush,
                        );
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
                Widget::Separator if floating => {}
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
                    // Left (click = mute) and right speaker icons.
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
                    let r = 13.0; // Diameter 26 pt.
                    let cx = x0 + spec.margin + r;
                    let cy = y + h / 2.0;
                    pen.set(circle_fill(*active, look, inactive_circle));
                    pen.circle(cx, cy, r);
                    pen.set(circle_glyph(*active, look));
                    pen.text(icon, &fonts.icon_md, rect(cx - r, cy - r, r * 2.0, r * 2.0));

                    let tx = cx + r + 10.0;
                    pen.set(look.text);
                    pen.text(
                        label,
                        &fonts.row,
                        rect(tx, y - 0.5, x0 + w - spec.margin - tx, h),
                    );
                }
                Widget::TrayRow { label, icon, .. } => {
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
                    let size = 18.0;
                    let ix = x0 + spec.margin;
                    let iy = y + (h - size) / 2.0;
                    let drawn = icon
                        .as_ref()
                        .is_some_and(|ic| draw_icon(dc, ic, rect(ix, iy, size, size)).is_ok());
                    if !drawn {
                        pen.set(look.secondary);
                        pen.text(
                            "\u{E737}",
                            &fonts.icon_md,
                            rect(ix - 2.0, iy - 2.0, 22.0, 22.0),
                        );
                    }
                    let tx = ix + size + 10.0;
                    pen.set(look.text);
                    pen.text(
                        label,
                        &fonts.row,
                        rect(tx, y - 0.5, x0 + w - spec.margin - tx, h),
                    );
                }
                Widget::NcClear { label, .. } => {
                    // Small centered glass capsule; text fills it (centered both ways).
                    let tw = measure_text(&fonts.tile_center, label);
                    CLEAR_TEXT_W.with(|cw| *cw.borrow_mut() = Some((label.clone(), tw)));
                    let pw = nc_clear_width(label);
                    let r = rect(x0 + (w - pw) / 2.0, y + 1.0, pw, h - 2.0);
                    draw_tile_r(dc, &pen, r, look, c.hover == Some(i), Some((h - 2.0) / 2.0));
                    pen.set(look.text);
                    pen.centered(label, &fonts.tile_center, r);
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
                    let pr = ROW_PRESS.with(|p| p.get());
                    if pr > 0.0 {
                        pen.set((look.text.0, 0.10 * pr));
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
                        rect(x0 + spec.margin, y, w - 2.0 * spec.margin, h),
                    );
                }
                Widget::BackHeader {
                    back_id,
                    label,
                    toggle,
                } => {
                    let left = x0 + spec.margin;
                    let right_edge = x0 + w - spec.margin;
                    if *back_id != 0 && c.hover_id == Some(*back_id) {
                        pen.set(look.hover);
                        dc.FillRoundedRectangle(
                            &rounded(rect(left - 6.0, y + 1.0, 24.0, h - 2.0), HOVER_RADIUS),
                            &pen.brush,
                        );
                    }
                    pen.set(look.text);
                    pen.text("\u{E76B}", &fonts.icon_sm, rect(left - 4.0, y, 18.0, h));
                    let label_right = if toggle.is_some() {
                        right_edge - TOGGLE_W - 8.0
                    } else {
                        right_edge
                    };
                    pen.text(
                        label,
                        &fonts.title,
                        rect(
                            left + 16.0,
                            y - 0.5,
                            (label_right - left - 16.0).max(20.0),
                            h,
                        ),
                    );
                    if let Some((_, on)) = toggle {
                        draw_toggle(
                            dc,
                            &pen,
                            right_edge - TOGGLE_W,
                            y + (h - TOGGLE_H) / 2.0,
                            *on,
                            look,
                        );
                    }
                }
                Widget::CcTopRow {
                    conn,
                    focus_id,
                    focus_label,
                    focus_sub,
                    focus_active,
                    left_small,
                    right_small,
                } => {
                    let m = spec.margin;
                    let left_w = 150.0;
                    let right_x = x0 + m + left_w + CC_GAP;
                    let right_w = (w - 2.0 * m - left_w - CC_GAP).max(60.0);

                    // Left connectivity tile (150 x 140, radius 12).
                    draw_tile(dc, &pen, rect(x0 + m, y, left_w, CC_TOP_H), look, false);
                    let row_h = (CC_TOP_H - 16.0) / 3.0;
                    for (idx, item) in conn.iter().enumerate() {
                        let ry = y + 8.0 + idx as f32 * row_h;
                        let hovered = (item.detail_id != 0 && c.hover_id == Some(item.detail_id))
                            || (item.circle_id != 0 && c.hover_id == Some(item.circle_id));
                        if hovered {
                            pen.set(look.hover);
                            dc.FillRoundedRectangle(
                                &rounded(
                                    rect(x0 + m + 4.0, ry + 1.0, left_w - 8.0, row_h - 2.0),
                                    8.0,
                                ),
                                &pen.brush,
                            );
                        }
                        let cx = x0 + m + 25.0;
                        let cy = ry + row_h / 2.0;
                        pen.set(circle_fill(item.active, look, inactive_circle));
                        pen.circle(cx, cy, 15.0);
                        pen.set(circle_glyph(item.active, look));
                        pen.text(
                            item.icon,
                            &fonts.icon_md,
                            rect(cx - 11.0, cy - 11.0, 22.0, 22.0),
                        );
                        let tx = x0 + m + 43.0;
                        let tw = left_w - 46.0;
                        pen.set(look.text);
                        pen.text(&item.title, &fonts.tile_title, rect(tx, ry + 4.0, tw, 16.0));
                        pen.set(look.secondary);
                        pen.text(
                            &item.subtitle,
                            &fonts.tile_sub,
                            rect(tx, ry + 20.0, tw, 15.0),
                        );
                    }

                    // Top right column: Focus tile (65 tall).
                    let focus_h = 65.0;
                    let focus_hover = *focus_id != 0 && c.hover_id == Some(*focus_id);
                    draw_tile(
                        dc,
                        &pen,
                        rect(right_x, y, right_w, focus_h),
                        look,
                        focus_hover,
                    );
                    let fcx = right_x + 25.0;
                    let fcy = y + focus_h / 2.0;
                    let purple = Rgb(125, 92, 245);
                    let glass = look.glass != GlassMaterial::Classic;
                    pen.set(match (*focus_active, glass) {
                        (false, _) => inactive_circle,
                        (true, false) => (purple, 1.0),
                        (true, true) => (WHITE_RGB, 0.97),
                    });
                    pen.circle(fcx, fcy, 15.0);
                    pen.set(match (*focus_active, glass) {
                        (true, true) => (purple, 1.0),
                        (a, _) => circle_glyph(a, look),
                    });
                    pen.text(
                        "\u{E708}",
                        &fonts.icon_md,
                        rect(fcx - 11.0, fcy - 11.0, 22.0, 22.0),
                    );
                    let ftx = right_x + 43.0;
                    let ftw = right_w - 46.0;
                    if focus_sub.is_empty() {
                        pen.set(look.text);
                        pen.text(focus_label, &fonts.tile_title, rect(ftx, y, ftw, focus_h));
                    } else {
                        pen.set(look.text);
                        pen.text(
                            focus_label,
                            &fonts.tile_title,
                            rect(ftx, y + 14.0, ftw, 18.0),
                        );
                        pen.set(look.secondary);
                        pen.text(focus_sub, &fonts.tile_sub, rect(ftx, y + 32.0, ftw, 16.0));
                    }

                    // Bottom right column: two small tiles (65 x 65).
                    let sy = y + focus_h + CC_GAP;
                    let half = (right_w - CC_GAP) / 2.0;
                    draw_small_tile(
                        dc,
                        &pen,
                        fonts,
                        rect(right_x, sy, half, 65.0),
                        left_small,
                        inactive_circle,
                        c.hover_id,
                        look,
                    );
                    draw_small_tile(
                        dc,
                        &pen,
                        fonts,
                        rect(right_x + half + CC_GAP, sy, half, 65.0),
                        right_small,
                        inactive_circle,
                        c.hover_id,
                        look,
                    );
                }
                Widget::CcSliderTile {
                    title,
                    status,
                    header_id,
                    action_id,
                    action_icon,
                    value,
                    muted,
                    enabled,
                    left_icon,
                    right_icon,
                    remove_id,
                    ..
                } => {
                    let m = spec.margin;
                    let tw = w - 2.0 * m;
                    let tile = rect(x0 + m, y, tw, CC_SLIDER_TILE_H);
                    draw_tile(dc, &pen, tile, look, false);
                    let editing = *remove_id != 0;
                    let hdr_hover = *header_id != 0 && c.hover_id == Some(*header_id);
                    if hdr_hover && !editing {
                        // Header highlight: a pill fully inside the tile's rounded corner
                        // (the tile radius sets the inset), with no box poking through the corner.
                        let (inset, pr) = header_hover_shape(
                            tile_radius_for(look, tw, CC_SLIDER_TILE_H),
                            HEADER_HOVER_H,
                        );
                        pen.set(look.hover);
                        dc.FillRoundedRectangle(
                            &rounded(
                                rect(x0 + m + inset, y + inset, tw - 2.0 * inset, HEADER_HOVER_H),
                                pr,
                            ),
                            &pen.brush,
                        );
                        // The chevron has its own round highlight.
                        pen.set(look.hover);
                        pen.circle(x0 + m + tw - 18.0, y + 4.0 + HEADER_HOVER_H / 2.0, 9.0);
                    }
                    pen.set(look.text);
                    pen.text(
                        title,
                        &fonts.tile_title,
                        rect(
                            x0 + m + if editing { 24.0 } else { 12.0 },
                            y + 4.0,
                            84.0,
                            HEADER_HOVER_H,
                        ),
                    );
                    if !status.is_empty() {
                        pen.set(look.secondary);
                        pen.text(
                            status,
                            &fonts.right,
                            rect(
                                x0 + m + 98.0,
                                y + 4.0,
                                (tw - 98.0 - 30.0).max(10.0),
                                HEADER_HOVER_H,
                            ),
                        );
                    }
                    if editing {
                        edit_marks(
                            dc,
                            &pen,
                            fonts,
                            look,
                            tile,
                            tile_radius_for(look, tw, CC_SLIDER_TILE_H),
                            true,
                            true,
                            c.hover_id == Some(*remove_id),
                        );
                    } else if *header_id != 0 {
                        pen.set(look.secondary);
                        pen.text(
                            "\u{E76C}",
                            &fonts.icon_sm,
                            rect(x0 + m + tw - 26.0, y + 4.0, 16.0, HEADER_HOVER_H),
                        );
                    }

                    let has_action = *action_id != 0;
                    let (tl, tr) = cc_slider_track(w, m, has_action);
                    let mid_y = y + 44.0;
                    let shown = if *muted || !*enabled { 0.0 } else { *value };
                    if look.glass == GlassMaterial::Classic {
                        // Classic: 22 pt thick capsule from the icon column, with the symbol inside.
                        draw_slider_track(
                            dc,
                            &pen,
                            x0 + m + 7.0,
                            x0 + tr,
                            mid_y,
                            22.0,
                            11.0,
                            shown,
                            track_bg,
                            look,
                        );
                        pen.set((Rgb(0, 0, 0), if *muted || !*enabled { 0.30 } else { 0.55 }));
                        pen.text(
                            left_icon,
                            &fonts.icon_sm,
                            rect(x0 + m + 8.0, mid_y - 10.0, 20.0, 20.0),
                        );
                    } else {
                        pen.set(if *muted || !*enabled {
                            look.secondary
                        } else {
                            look.text
                        });
                        pen.text(
                            left_icon,
                            &fonts.icon_sm,
                            rect(x0 + m + 8.0, mid_y - 10.0, 20.0, 20.0),
                        );
                        draw_slider_track(
                            dc,
                            &pen,
                            x0 + tl,
                            x0 + tr,
                            mid_y,
                            4.0,
                            0.0,
                            shown,
                            track_bg,
                            look,
                        );
                    }
                    if has_action {
                        let ax = x0 + w - m - 22.0;
                        let a_hover = c.hover_id == Some(*action_id);
                        pen.set(if a_hover { look.hover } else { inactive_circle });
                        pen.circle(ax, mid_y, 12.0);
                        pen.set(look.text);
                        pen.text(
                            action_icon,
                            &fonts.icon_sm,
                            rect(ax - 9.0, mid_y - 9.0, 18.0, 18.0),
                        );
                    } else if !right_icon.is_empty() {
                        pen.set(if *enabled { look.text } else { look.disabled });
                        pen.text(
                            right_icon,
                            &fonts.icon_sm,
                            rect(x0 + tr + 6.0, mid_y - 10.0, 20.0, 20.0),
                        );
                    }
                }
                Widget::CcMediaTile {
                    title,
                    artist,
                    playing,
                    play_id,
                    next_id,
                    tint,
                    art: cover,
                } => {
                    let m = spec.margin;
                    let tw = w - 2.0 * m;
                    draw_tile(dc, &pen, rect(x0 + m, y, tw, CC_MEDIA_TILE_H), look, false);
                    let art_x = x0 + m + 10.0;
                    let art_y = y + 10.0;
                    let art_bg = if let Some(rgb) = tint {
                        (*rgb, 0.85)
                    } else {
                        inactive_circle
                    };
                    pen.set(art_bg);
                    let art = rounded(rect(art_x, art_y, 44.0, 44.0), 8.0);
                    let has_cover = cover
                        .as_ref()
                        .is_some_and(|a| fill_art(dc, a, rect(art_x, art_y, 44.0, 44.0), 8.0));
                    if !has_cover {
                        dc.FillRoundedRectangle(&art, &pen.brush);
                    }
                    // Thin line: light art stays visible on a light tile (Classic light).
                    pen.set(if look.dark {
                        (WHITE_RGB, 0.12)
                    } else {
                        (Rgb(0, 0, 0), 0.14)
                    });
                    dc.DrawRoundedRectangle(&art, &pen.brush, 0.75, None);
                    if !has_cover {
                        pen.set(if tint.is_some() {
                            (Rgb(255, 255, 255), 0.95)
                        } else {
                            look.secondary
                        });
                        pen.text("\u{EC4F}", &fonts.icon_lg, rect(art_x, art_y, 44.0, 44.0));
                    }

                    let tx = art_x + 54.0;
                    let right_controls = 72.0;
                    let text_w = (x0 + m + tw - right_controls - tx).max(40.0);
                    if title.is_empty() {
                        pen.set(look.secondary);
                        pen.text(
                            "Not Playing",
                            &fonts.tile_title,
                            rect(tx, y, text_w, CC_MEDIA_TILE_H),
                        );
                    } else {
                        pen.set(look.text);
                        pen.text(title, &fonts.tile_title, rect(tx, y + 14.0, text_w, 18.0));
                        pen.set(look.secondary);
                        pen.text(artist, &fonts.tile_sub, rect(tx, y + 32.0, text_w, 16.0));
                    }

                    let btn_y = y + CC_MEDIA_TILE_H / 2.0;
                    let next_cx = x0 + m + tw - 22.0;
                    let play_cx = next_cx - 32.0;
                    if *play_id != 0 {
                        if c.hover_id == Some(*play_id) {
                            pen.set(look.hover);
                            pen.circle(play_cx, btn_y, 14.0);
                        }
                        pen.set(if title.is_empty() {
                            look.secondary
                        } else {
                            look.text
                        });
                        let glyph = if *playing { "\u{E769}" } else { "\u{E768}" };
                        pen.text(
                            glyph,
                            &fonts.icon_md,
                            rect(play_cx - 11.0, btn_y - 11.0, 22.0, 22.0),
                        );
                    }
                    if *next_id != 0 {
                        if c.hover_id == Some(*next_id) {
                            pen.set(look.hover);
                            pen.circle(next_cx, btn_y, 14.0);
                        }
                        pen.set(if title.is_empty() {
                            look.secondary
                        } else {
                            look.text
                        });
                        pen.text(
                            "\u{E893}",
                            &fonts.icon_md,
                            rect(next_cx - 11.0, btn_y - 11.0, 22.0, 22.0),
                        );
                    }
                }
                Widget::CcGrid {
                    caps,
                    media,
                    circles,
                    edit,
                    media_remove,
                } => {
                    let g = grid_cells(spec.margin, media.is_some());
                    let at = |cell: [f32; 4]| rect(x0 + cell[0], y + cell[1], cell[2], cell[3]);
                    let pill = |cell: [f32; 4]| {
                        if look.glass == GlassMaterial::Frosted {
                            None
                        } else {
                            Some(cell[3] / 2.0)
                        }
                    };
                    let cap_radius = |cell: [f32; 4]| {
                        pill(cell).unwrap_or_else(|| tile_radius(cell[2], cell[3], true))
                    };
                    // Capsule: 42 circle on the left, title and detail through one text helper.
                    for (k, (cell, item)) in g.caps.iter().zip(caps.iter()).enumerate() {
                        let cf = cell_begin(dc, cell_fx(c, k), x0, y, cell);
                        let hovered = c.hover_id.is_some_and(|h| h == item.detail_id && h != 0);
                        draw_tile_r(dc, &pen, at(*cell), look, hovered, pill(*cell));
                        let cx = x0 + cell[0] + 10.0 + 21.0;
                        let cy = y + cell[1] + cell[3] / 2.0;
                        match item.tint.filter(|_| item.active) {
                            Some(t) => {
                                pen.set((t, 1.0));
                                pen.circle(cx, cy, 21.0);
                                pen.set((WHITE_RGB, 1.0));
                            }
                            None => {
                                pen.set(circle_fill(item.active, look, inactive_circle));
                                pen.circle(cx, cy, 21.0);
                                pen.set(circle_glyph(item.active, look));
                            }
                        }
                        pen.text(
                            item.icon,
                            &fonts.icon_md,
                            rect(cx - 21.0, cy - 21.0, 42.0, 42.0),
                        );
                        tile_text(
                            &pen,
                            fonts,
                            look,
                            x0 + cell[0] + 56.0,
                            cell[2] - 60.0,
                            cy,
                            &item.title,
                            &item.subtitle,
                        );
                        if *edit {
                            edit_marks(
                                dc,
                                &pen,
                                fonts,
                                look,
                                at(*cell),
                                cap_radius(*cell),
                                true,
                                false,
                                false,
                            );
                        }
                        cell_end(dc, cf);
                    }
                    // Square Now Playing: art top left, title, controls below.
                    if let (Some(cell), Some(media)) = (g.media, media) {
                        let cf = cell_begin(dc, cell_fx(c, 4), x0, y, &cell);
                        draw_tile_r(dc, &pen, at(cell), look, false, None);
                        let mx = x0 + cell[0] + 16.0;
                        let my = y + cell[1] + 14.0;
                        pen.set(media.tint.map_or(inactive_circle, |t| (t, 0.85)));
                        let covered = media
                            .art
                            .as_ref()
                            .is_some_and(|a| fill_art(dc, a, rect(mx, my, 46.0, 46.0), 10.0));
                        if !covered {
                            dc.FillRoundedRectangle(
                                &rounded(rect(mx, my, 46.0, 46.0), 10.0),
                                &pen.brush,
                            );
                        }
                        let text_w = cell[2] - 32.0;
                        // Title and artist: two fixed lines under the art (one line without media).
                        if media.title.is_empty() {
                            tile_text(&pen, fonts, look, mx, text_w, my + 64.0, "Not Playing", "");
                        } else {
                            tile_text(
                                &pen,
                                fonts,
                                look,
                                mx,
                                text_w,
                                my + 67.0,
                                &media.title,
                                &media.artist,
                            );
                        }
                        let [(rx, ry), (px, py), (nx, ny)] = grid_media_buttons(cell);
                        let dim = if media.title.is_empty() {
                            look.secondary
                        } else {
                            look.text
                        };
                        for (bx, by, bid, glyph) in [
                            (rx, ry, media.prev_id, "\u{E892}"),
                            (
                                px,
                                py,
                                media.play_id,
                                if media.playing {
                                    "\u{E769}"
                                } else {
                                    "\u{E768}"
                                },
                            ),
                            (nx, ny, media.next_id, "\u{E893}"),
                        ] {
                            if bid == 0 {
                                continue;
                            }
                            if c.hover_id == Some(bid) {
                                pen.set(look.hover);
                                pen.circle(x0 + bx, y + by, 15.0);
                            }
                            pen.set(dim);
                            pen.text(
                                glyph,
                                &fonts.icon_md,
                                rect(x0 + bx - 11.0, y + by - 11.0, 22.0, 22.0),
                            );
                        }
                        if *edit {
                            edit_marks(
                                dc,
                                &pen,
                                fonts,
                                look,
                                at(cell),
                                tile_radius(cell[2], cell[3], look.glass == GlassMaterial::Frosted),
                                false,
                                *media_remove != 0,
                                *media_remove != 0 && c.hover_id == Some(*media_remove),
                            );
                        }
                        cell_end(dc, cf);
                    }
                    // Round button 62.
                    for (k, (cell, tile)) in g.circles.iter().zip(circles.iter()).enumerate() {
                        let cf = cell_begin(dc, cell_fx(c, 5 + k), x0, y, cell);
                        let hovered = tile.id != 0 && c.hover_id == Some(tile.id);
                        let r = cell[3] / 2.0;
                        let (cx, cy) = (x0 + cell[0] + r, y + cell[1] + r);
                        if tile.active && look.glass != GlassMaterial::Classic {
                            pen.set((WHITE_RGB, 0.97));
                            pen.circle(cx, cy, r);
                        } else {
                            draw_tile_r(dc, &pen, at(*cell), look, hovered, Some(r));
                        }
                        pen.set(circle_glyph(tile.active, look));
                        pen.text(
                            tile.icon,
                            &fonts.icon_lg,
                            rect(cx - r, cy - r, 2.0 * r, 2.0 * r),
                        );
                        if *edit {
                            edit_marks(dc, &pen, fonts, look, at(*cell), r, true, false, false);
                        }
                        cell_end(dc, cf);
                    }
                }
                Widget::CcEditHeader {
                    title,
                    ok_label,
                    ok_id,
                    side_label,
                    side_id,
                } => {
                    let right = x0 + w - spec.margin;
                    let ((ok_l, ok_r), (sd_l, sd_r)) =
                        edit_header_buttons(w - spec.margin, side_label);
                    let bh = 24.0;
                    let by = y + (CC_EDIT_HEADER_H - bh) / 2.0;
                    pen.set(look.text);
                    pen.text(
                        title,
                        &fonts.title,
                        rect(
                            x0 + spec.margin + 2.0,
                            y,
                            (ok_l - spec.margin - 12.0).max(40.0),
                            CC_EDIT_HEADER_H,
                        ),
                    );
                    if *side_id != 0 && !side_label.is_empty() {
                        let r = rect(x0 + sd_l, by, sd_r - sd_l, bh);
                        if c.hover_id == Some(*side_id) {
                            pen.set(look.hover);
                            dc.FillRoundedRectangle(&rounded(r, bh / 2.0), &pen.brush);
                        }
                        pen.set(look.secondary);
                        pen.centered(side_label, &fonts.tile_center, r);
                    }
                    let r = rect(x0 + ok_l, by, right - (x0 + ok_l), bh);
                    pen.set((look.accent, 1.0));
                    dc.FillRoundedRectangle(&rounded(r, bh / 2.0), &pen.brush);
                    if c.hover_id == Some(*ok_id) {
                        pen.set((Rgb(255, 255, 255), 0.14));
                        dc.FillRoundedRectangle(&rounded(r, bh / 2.0), &pen.brush);
                    }
                    pen.set((look.accent_text, 1.0));
                    pen.centered(ok_label, &fonts.button, r);
                    let _ = ok_r;
                }
                Widget::CcListRow {
                    id,
                    icon,
                    name,
                    desc,
                    mark,
                } => {
                    let m = spec.margin;
                    let tw = w - 2.0 * m;
                    let tile = rect(x0 + m, y, tw, CC_LIST_ROW_H);
                    draw_tile(dc, &pen, tile, look, *id != 0 && c.hover_id == Some(*id));
                    let (cx, cy) = (x0 + m + 12.0 + 15.0, y + CC_LIST_ROW_H / 2.0);
                    let on = *mark == ListMark::Check;
                    pen.set(circle_fill(on, look, inactive_circle));
                    pen.circle(cx, cy, 15.0);
                    pen.set(circle_glyph(on, look));
                    pen.text(icon, &fonts.icon_sm, rect(cx - 15.0, cy - 15.0, 30.0, 30.0));
                    let tx = cx + 15.0 + 10.0;
                    let right = x0 + m + tw - 12.0;
                    let text_right = if *mark == ListMark::None {
                        right
                    } else {
                        right - 22.0
                    };
                    tile_text(
                        &pen,
                        fonts,
                        look,
                        tx,
                        (text_right - tx).max(20.0),
                        cy,
                        name,
                        desc,
                    );
                    match mark {
                        ListMark::Check => {
                            pen.set((look.accent, 1.0));
                            pen.text(
                                "\u{E73E}",
                                &fonts.icon_sm,
                                rect(right - 18.0, cy - 10.0, 18.0, 20.0),
                            );
                        }
                        ListMark::Plus => {
                            pen.set(look.secondary);
                            pen.text(
                                "\u{E710}",
                                &fonts.icon_sm,
                                rect(right - 18.0, cy - 10.0, 18.0, 20.0),
                            );
                        }
                        ListMark::None => {}
                    }
                }
                Widget::CcEditButton {
                    id,
                    label,
                    side_id,
                    side_label,
                } => {
                    let (main, side) = cc_edit_buttons(w, *side_id != 0);
                    let hovered = *id != 0 && c.hover_id == Some(*id);
                    let r = rect(x0 + main.0, y, main.1 - main.0, CC_EDIT_H);
                    draw_tile_r(dc, &pen, r, look, hovered, Some(CC_EDIT_H / 2.0));
                    pen.set(look.text);
                    pen.text(label, &fonts.tile_center, r);
                    if let Some(s) = side {
                        let hovered = c.hover_id == Some(*side_id);
                        let r = rect(x0 + s.0, y, s.1 - s.0, CC_EDIT_H);
                        draw_tile_r(dc, &pen, r, look, hovered, Some(CC_EDIT_H / 2.0));
                        pen.set(look.text);
                        pen.text(side_label, &fonts.tile_center, r);
                    }
                }
                Widget::CcBottomRow { edit_id, shot_id } => {
                    let m = spec.margin;
                    let edit_hover = *edit_id != 0 && c.hover_id == Some(*edit_id);
                    draw_tile(
                        dc,
                        &pen,
                        rect(x0 + m, y, CC_BOTTOM_H, CC_BOTTOM_H),
                        look,
                        edit_hover,
                    );
                    pen.set(look.text);
                    pen.text(
                        "\u{E713}",
                        &fonts.icon_md,
                        rect(x0 + m, y, CC_BOTTOM_H, CC_BOTTOM_H),
                    );

                    let shot_x = x0 + m + CC_BOTTOM_H + CC_GAP;
                    let shot_w = (w - 2.0 * m - CC_BOTTOM_H - CC_GAP).max(60.0);
                    let shot_hover = *shot_id != 0 && c.hover_id == Some(*shot_id);
                    draw_tile(
                        dc,
                        &pen,
                        rect(shot_x, y, shot_w, CC_BOTTOM_H),
                        look,
                        shot_hover,
                    );
                    pen.set(look.text);
                    pen.text(
                        "\u{E722}",
                        &fonts.icon_md,
                        rect(shot_x + 12.0, y, 22.0, CC_BOTTOM_H),
                    );
                    pen.text(
                        "Screenshot",
                        &fonts.tile_title,
                        rect(shot_x + 38.0, y, shot_w - 48.0, CC_BOTTOM_H),
                    );
                }
                Widget::CcCardPair { left, right } => {
                    let m = spec.margin;
                    let total = w - 2.0 * m;
                    let half = (total - CC_GAP) / 2.0;
                    draw_small_tile(
                        dc,
                        &pen,
                        fonts,
                        rect(x0 + m, y, half, CC_CARD_PAIR_H),
                        left,
                        inactive_circle,
                        c.hover_id,
                        look,
                    );
                    draw_small_tile(
                        dc,
                        &pen,
                        fonts,
                        rect(x0 + m + half + CC_GAP, y, half, CC_CARD_PAIR_H),
                        right,
                        inactive_circle,
                        c.hover_id,
                        look,
                    );
                }
                Widget::WeatherHeader {
                    city,
                    temp,
                    condition,
                    range,
                    icon,
                    icon_color,
                    loc_id,
                } => {
                    let left = x0 + spec.margin;
                    let tw = w - 2.0 * spec.margin;
                    let hovered = *loc_id != 0 && c.hover_id == Some(*loc_id);
                    if hovered {
                        pen.set(look.hover);
                        dc.FillRoundedRectangle(
                            &rounded(rect(left - 6.0, y, tw - 28.0, 26.0), tokens::CTRL_R),
                            &pen.brush,
                        );
                    }
                    let pin = if *loc_id != 0 { 20.0 } else { 0.0 };
                    if *loc_id != 0 {
                        pen.set(look.secondary);
                        pen.text("\u{E707}", &fonts.icon_md, rect(left, y + 2.0, 18.0, 22.0));
                    }
                    pen.set(look.text);
                    pen.text(
                        city,
                        &fonts.title,
                        rect(left + pin, y + 2.0, tw - 32.0 - pin, 22.0),
                    );
                    pen.set(icon_color.map(|rgb| (rgb, 1.0)).unwrap_or(look.text));
                    pen.text(icon, &fonts.icon_xl, rect(left + tw - 28.0, y, 28.0, 26.0));

                    pen.set(look.text);
                    pen.text(temp, &fonts.temp_big, rect(left, y + 28.0, 120.0, 44.0));
                    pen.set(look.text);
                    pen.text(
                        condition,
                        &fonts.right,
                        rect(left + 110.0, y + 32.0, tw - 110.0, 18.0),
                    );
                    pen.set(look.secondary);
                    pen.text(
                        range,
                        &fonts.right,
                        rect(left + 110.0, y + 52.0, tw - 110.0, 18.0),
                    );
                }
                Widget::WeatherHourly { hours } => {
                    if !hours.is_empty() {
                        let left = x0 + spec.margin;
                        let tw = w - 2.0 * spec.margin;
                        let col_w = tw / hours.len() as f32;
                        for (idx, cell) in hours.iter().enumerate() {
                            let cx = left + idx as f32 * col_w;
                            pen.set(look.secondary);
                            pen.text(
                                &cell.label,
                                &fonts.tile_center,
                                rect(cx, y + 4.0, col_w, 16.0),
                            );
                            pen.set(cell.icon_color.map(|rgb| (rgb, 1.0)).unwrap_or(look.text));
                            pen.text(cell.icon, &fonts.icon_xl, rect(cx, y + 22.0, col_w, 26.0));
                            pen.set((Rgb(90, 175, 255), 0.95));
                            pen.text(
                                &cell.rain,
                                &fonts.tile_center,
                                rect(cx, y + 48.0, col_w, 14.0),
                            );
                            pen.set(look.text);
                            pen.text(
                                &cell.temp,
                                &fonts.tile_center,
                                rect(cx, y + 64.0, col_w, 18.0),
                            );
                        }
                    }
                }
                Widget::NotifCard {
                    id,
                    close_id,
                    app,
                    title,
                    body,
                    time,
                    icon,
                    stack_count,
                } => {
                    let m = spec.margin;
                    let tw = w - 2.0 * m;
                    let radius = notif_radius(look);
                    if *stack_count > 1 {
                        // Stack: two narrow layers behind the front card, painted only where they
                        // stick out below it (clip), so their edges and shine do not show through
                        // the translucent front card.
                        let below = y + NOTIF_CARD_H;
                        dc.PushAxisAlignedClip(
                            &rect(x0 + m - 1.0, below, tw + 2.0, PEEK_STEP * 2.0 + 1.0),
                            D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        );
                        for (layer, k) in [(2.0_f32, 0.55_f32), (1.0, 0.8)] {
                            let inset = 10.0 * layer;
                            let full = rect(
                                x0 + m + inset,
                                below - 2.0 * radius,
                                tw - 2.0 * inset,
                                2.0 * radius + PEEK_STEP * layer,
                            );
                            let visible =
                                rect(full.left, below, tw - 2.0 * inset, PEEK_STEP * layer);
                            draw_tile_impl(
                                dc,
                                &pen,
                                full,
                                look,
                                false,
                                Some(radius * 0.7),
                                Some(visible),
                                k,
                            );
                        }
                        dc.PopAxisAlignedClip();
                    }
                    let card_hover = c.hover == Some(i);
                    let hovered = *id != 0 && c.hover_id == Some(*id);
                    draw_tile_r(
                        dc,
                        &pen,
                        rect(x0 + m, y, tw, NOTIF_CARD_H),
                        look,
                        hovered,
                        Some(radius),
                    );
                    // 34 pt app icon (logo from Windows; without one, the app name's first letter).
                    let ix = x0 + m + NOTIF_ICON_X;
                    let iy = y + (NOTIF_CARD_H - NOTIF_ICON) / 2.0;
                    let icon_r = rect(ix, iy, NOTIF_ICON, NOTIF_ICON);
                    let drawn = icon
                        .as_ref()
                        .is_some_and(|ic| draw_icon(dc, ic, icon_r).is_ok());
                    if !drawn {
                        pen.set((look.accent, 0.9));
                        dc.FillRoundedRectangle(&rounded(icon_r, 8.0), &pen.brush);
                        pen.set((WHITE_RGB, 1.0));
                        let letter: String = app.chars().take(1).collect::<String>().to_uppercase();
                        pen.text(&letter, &fonts.tile_center_bold, icon_r);
                    }

                    let tx = x0 + m + NOTIF_TEXT_X;
                    let right = x0 + m + tw - NOTIF_PAD_R;
                    let top = y + NOTIF_PAD_V;
                    // Time right-aligned on the title line; the stack count goes there too.
                    let when = if *stack_count > 1 {
                        format!("{time}  +{}", stack_count - 1)
                    } else {
                        time.clone()
                    };
                    let time_w = 70.0;
                    pen.set(look.secondary);
                    pen.text(
                        &when,
                        &fonts.tile_right,
                        rect(right - time_w, top, time_w, 17.0),
                    );
                    pen.set(look.text);
                    let title_w = (right - time_w - 6.0 - tx).max(40.0);
                    pen.text(title, &fonts.tile_title, rect(tx, top, title_w, 17.0));
                    let line = if body.is_empty() { app } else { body };
                    pen.text(
                        line,
                        &fonts.tile_sub,
                        rect(tx, top + 17.0, (right - tx).max(40.0), 16.0),
                    );

                    if *close_id != 0 && (card_hover || c.hover_id == Some(*close_id)) {
                        let (cx, cy) = notif_close_center(m);
                        let (cx, cy) = (x0 + cx, y + cy);
                        pen.set(if look.dark {
                            (Rgb(0x3D, 0x3D, 0x40), 0.98)
                        } else {
                            (Rgb(0xFA, 0xFA, 0xFA), 0.98)
                        });
                        let cr = 9.0 * (1.0 - 0.2 * CLOSE_PRESS.with(|p| p.get()));
                        pen.circle(cx, cy, cr);
                        pen.set(if look.dark {
                            (Rgb(255, 255, 255), 0.18)
                        } else {
                            (Rgb(0, 0, 0), 0.14)
                        });
                        pen.ring(cx, cy, cr, 0.75);
                        pen.set(if look.dark {
                            (WHITE_RGB, 0.85)
                        } else {
                            (Rgb(0, 0, 0), 0.62)
                        });
                        pen.text(
                            "\u{E711}",
                            &fonts.icon_xs,
                            rect(cx - 6.0, cy - 6.0, 12.0, 12.0),
                        );
                    }
                }
                Widget::Note { text } => {
                    pen.set(look.secondary);
                    pen.centered(
                        text,
                        &fonts.subtitle_center,
                        rect(x0 + spec.margin, y, w - 2.0 * spec.margin, h),
                    );
                }
                Widget::WifiRow {
                    label,
                    bars,
                    locked,
                    connected,
                    busy,
                    forget_id,
                    ..
                } => {
                    let hot = c.hover == Some(i);
                    if hot {
                        pen.set(look.hover);
                        dc.FillRoundedRectangle(
                            &rounded(
                                rect(x0 + HOVER_INSET, y, w - 2.0 * HOVER_INSET, h),
                                HOVER_RADIUS,
                            ),
                            &pen.brush,
                        );
                    }
                    let r = 13.0;
                    let cx = x0 + spec.margin + r;
                    let cy = y + h / 2.0;
                    pen.set(circle_fill(*connected, look, inactive_circle));
                    pen.circle(cx, cy, r);
                    // Four signal bars; those above the signal strength are dimmed.
                    let (gc, ga) = circle_glyph(*connected, look);
                    for k in 0..4u8 {
                        let bh = 3.0 + 2.6 * k as f32;
                        let bx = cx - 6.0 + k as f32 * 3.6;
                        pen.set((gc, if k < *bars { ga } else { ga * 0.28 }));
                        dc.FillRoundedRectangle(
                            &rounded(rect(bx, cy + 5.0 - bh, 2.4, bh), 1.0),
                            &pen.brush,
                        );
                    }
                    let right = x0 + w - spec.margin;
                    let tx = cx + r + 10.0;
                    let mut text_right;
                    if *busy {
                        // Rotating 8-dot spinner (frame clock) + "Connecting…".
                        let step = ((crate::frame::now_ms() / 85.0) as i64).rem_euclid(8) as f32;
                        let (sx, sy) = (right - 8.0, cy);
                        for k in 0..8 {
                            let a = k as f32 / 8.0 * std::f32::consts::TAU;
                            let age = (k as f32 - step).rem_euclid(8.0) / 8.0;
                            pen.set((look.text.0, 0.15 + 0.75 * (1.0 - age)));
                            pen.circle(sx + a.cos() * 6.0, sy + a.sin() * 6.0, 1.3);
                        }
                        pen.set(look.secondary);
                        pen.text(
                            "Connecting…",
                            &fonts.tile_right,
                            rect(right - 100.0, y, 82.0, h),
                        );
                        text_right = right - 104.0;
                    } else {
                        if *connected {
                            pen.set((look.accent, 1.0));
                            let pop = ROW_POP.with(|p| p.get());
                            let popped = pop != 1.0;
                            let mut cur = Matrix3x2::default();
                            dc.GetTransform(&mut cur);
                            if popped {
                                let (px, py) = (right - 9.0, cy);
                                let m = Matrix3x2 {
                                    M11: pop,
                                    M12: 0.0,
                                    M21: 0.0,
                                    M22: pop,
                                    M31: px * (1.0 - pop),
                                    M32: py * (1.0 - pop),
                                };
                                dc.SetTransform(&(m * cur));
                            }
                            pen.text("\u{E73E}", &fonts.icon_sm, rect(right - 18.0, y, 18.0, h));
                            if popped {
                                dc.SetTransform(&cur);
                            }
                        } else if *locked {
                            pen.set(look.secondary);
                            pen.text("\u{E72E}", &fonts.icon_xs, rect(right - 16.0, y, 16.0, h));
                        }
                        text_right = right - 22.0;
                        if *forget_id != 0 && hot {
                            let hv = c.hover_id == Some(*forget_id);
                            if hv {
                                pen.set(look.hover);
                                pen.circle(right - 38.0, cy, 11.0);
                            }
                            pen.set(if hv { look.text } else { look.secondary });
                            pen.text("\u{E74D}", &fonts.icon_sm, rect(right - 49.0, y, 22.0, h));
                            text_right = right - 54.0;
                        }
                    }
                    pen.set(look.text);
                    pen.text(
                        label,
                        &fonts.row,
                        rect(tx, y - 0.5, (text_right - tx).max(10.0), h),
                    );
                }
                Widget::DeviceRow {
                    label,
                    icon,
                    status,
                    active,
                    busy,
                    forget_id,
                    ..
                } => {
                    let hot = c.hover == Some(i);
                    if hot {
                        pen.set(look.hover);
                        dc.FillRoundedRectangle(
                            &rounded(
                                rect(x0 + HOVER_INSET, y, w - 2.0 * HOVER_INSET, h),
                                HOVER_RADIUS,
                            ),
                            &pen.brush,
                        );
                    }
                    let r = 13.0;
                    let cx = x0 + spec.margin + r;
                    let cy = y + h / 2.0;
                    pen.set(circle_fill(*active, look, inactive_circle));
                    pen.circle(cx, cy, r);
                    pen.set(circle_glyph(*active, look));
                    pen.text(icon, &fonts.icon_md, rect(cx - r, cy - r, r * 2.0, r * 2.0));
                    let right = x0 + w - spec.margin;
                    let tx = cx + r + 10.0;
                    let mut text_right = right;
                    let sub = if *busy {
                        "Connecting…"
                    } else {
                        status.as_str()
                    };
                    if *busy {
                        let step = ((crate::frame::now_ms() / 85.0) as i64).rem_euclid(8) as f32;
                        for k in 0..8 {
                            let a = k as f32 / 8.0 * std::f32::consts::TAU;
                            let age = (k as f32 - step).rem_euclid(8.0) / 8.0;
                            pen.set((look.text.0, 0.15 + 0.75 * (1.0 - age)));
                            pen.circle(right - 8.0 + a.cos() * 6.0, cy + a.sin() * 6.0, 1.3);
                        }
                        text_right = right - 22.0;
                    } else if *forget_id != 0 && hot {
                        let hv = c.hover_id == Some(*forget_id);
                        if hv {
                            pen.set(look.hover);
                            pen.circle(right - 11.0, cy, 11.0);
                        }
                        pen.set(if hv { look.text } else { look.secondary });
                        pen.text("\u{E74D}", &fonts.icon_sm, rect(right - 22.0, y, 22.0, h));
                        text_right = right - 28.0;
                    }
                    pen.set(look.text);
                    if sub.is_empty() {
                        pen.text(
                            label,
                            &fonts.row,
                            rect(tx, y, (text_right - tx).max(10.0), h),
                        );
                    } else {
                        pen.text(
                            label,
                            &fonts.row,
                            rect(tx, y + 2.0, (text_right - tx).max(10.0), h / 2.0),
                        );
                        pen.set(look.secondary);
                        pen.text(
                            sub,
                            &fonts.tile_sub,
                            rect(
                                tx,
                                y + h / 2.0 - 1.0,
                                (text_right - tx).max(10.0),
                                h / 2.0 - 2.0,
                            ),
                        );
                    }
                }
                Widget::BigCode { text } => {
                    pen.set(look.text);
                    pen.centered(
                        text,
                        &fonts.code,
                        rect(x0 + spec.margin, y, w - 2.0 * spec.margin, h),
                    );
                }
                Widget::TextField {
                    id,
                    placeholder,
                    masked,
                    eye_id,
                } => {
                    let (fl, fr) = field_box(spec);
                    let box_r = rect(x0 + fl, y + 2.0, fr - fl, FIELD_H - 8.0);
                    let focused = c.focus == Some(*id);
                    pen.set(if look.dark {
                        (Rgb(255, 255, 255), 0.09)
                    } else {
                        (Rgb(0, 0, 0), 0.06)
                    });
                    dc.FillRoundedRectangle(&rounded(box_r, tokens::CTRL_R), &pen.brush);
                    pen.set(look.separator);
                    dc.DrawRoundedRectangle(
                        &rounded(
                            rect(
                                box_r.left + 0.5,
                                box_r.top + 0.5,
                                fr - fl - 1.0,
                                FIELD_H - 9.0,
                            ),
                            7.0,
                        ),
                        &pen.brush,
                        1.0,
                        None,
                    );
                    if focused {
                        pen.set((look.accent, 0.9 * c.focus_amt.clamp(0.0, 1.0)));
                        dc.DrawRoundedRectangle(
                            &rounded(
                                rect(
                                    box_r.left + 0.5,
                                    box_r.top + 0.5,
                                    fr - fl - 1.0,
                                    FIELD_H - 9.0,
                                ),
                                7.0,
                            ),
                            &pen.brush,
                            1.5,
                            None,
                        );
                    }
                    let (ox, vis_w) = field_text_origin(spec);
                    let tl = x0 + ox;
                    let ty = y + 2.0;
                    let th = FIELD_H - 8.0;
                    if *eye_id != 0 {
                        let hv = c.hover_id == Some(*eye_id);
                        pen.set(if hv { look.text } else { look.secondary });
                        pen.text(
                            if *masked { "\u{E7B3}" } else { "\u{ED1A}" },
                            &fonts.icon_sm,
                            rect(x0 + fr - 26.0, ty, 20.0, th),
                        );
                    }
                    super::textedit::with(*id, |t| {
                        dc.PushAxisAlignedClip(
                            &rect(tl, ty, vis_w, th),
                            D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        );
                        let caret_w =
                            measure_caret(&fonts.row, &t.display_prefix(t.caret(), *masked));
                        // Scroll when the caret passes the right side.
                        let scroll = (caret_w - (vis_w - 4.0)).max(0.0);
                        if t.is_empty() {
                            pen.set(look.secondary);
                            pen.text(placeholder, &fonts.row, rect(tl, ty, vis_w, th));
                        } else {
                            if t.has_selection() {
                                let (a, b) = t.selection();
                                let xa = measure_caret(&fonts.row, &t.display_prefix(a, *masked));
                                let xb = measure_caret(&fonts.row, &t.display_prefix(b, *masked));
                                pen.set((look.accent, 0.35));
                                dc.FillRectangle(
                                    &rect(tl + xa - scroll, ty + 5.0, xb - xa, th - 10.0),
                                    &pen.brush,
                                );
                            }
                            pen.set(look.text);
                            pen.text(
                                &t.display(*masked),
                                &fonts.row,
                                rect(tl - scroll, ty, vis_w + scroll + 400.0, th),
                            );
                        }
                        if focused && c.caret_on {
                            pen.set(look.text);
                            dc.FillRectangle(
                                &rect(tl + caret_w - scroll, ty + 6.0, 1.0, th - 12.0),
                                &pen.brush,
                            );
                        }
                        dc.PopAxisAlignedClip();
                    });
                }
                Widget::ButtonPair {
                    cancel_id,
                    ok_id,
                    ok_label,
                    ok_enabled,
                } => {
                    let (l, r) = field_box(spec);
                    let mid = (l + r) / 2.0;
                    let by = y + 6.0;
                    let bh = BUTTON_PAIR_H - 12.0;
                    let cancel = rect(x0 + l, by, mid - 4.0 - l, bh);
                    let ok = rect(x0 + mid + 4.0, by, r - mid - 4.0, bh);
                    pen.set(inactive_circle);
                    dc.FillRoundedRectangle(&rounded(cancel, tokens::CTRL_R), &pen.brush);
                    if c.hover_id == Some(*cancel_id) {
                        pen.set(look.hover);
                        dc.FillRoundedRectangle(&rounded(cancel, tokens::CTRL_R), &pen.brush);
                    }
                    pen.set(look.text);
                    pen.centered("Cancel", &fonts.subtitle_center, cancel);
                    // Enable/disable fades (c.btn) instead of jumping.
                    let on = match c.btn {
                        Some((bid, amt)) if bid == *ok_id => amt.clamp(0.0, 1.0),
                        _ => {
                            if *ok_enabled {
                                1.0
                            } else {
                                0.0
                            }
                        }
                    };
                    pen.set(inactive_circle);
                    dc.FillRoundedRectangle(&rounded(ok, tokens::CTRL_R), &pen.brush);
                    if on > 0.0 {
                        pen.set((look.accent, on));
                        dc.FillRoundedRectangle(&rounded(ok, tokens::CTRL_R), &pen.brush);
                        if *ok_enabled && c.hover_id == Some(*ok_id) {
                            pen.set((Rgb(255, 255, 255), 0.14 * on));
                            dc.FillRoundedRectangle(&rounded(ok, tokens::CTRL_R), &pen.brush);
                        }
                    }
                    if on < 1.0 {
                        pen.set((look.disabled.0, look.disabled.1 * (1.0 - on)));
                        pen.centered(ok_label, &fonts.subtitle_center, ok);
                    }
                    pen.set((look.accent_text, on));
                    pen.centered(ok_label, &fonts.subtitle_center, ok);
                }
                Widget::Paragraph { text, error } => {
                    pen.set(if *error {
                        (tokens::DANGER, 1.0)
                    } else {
                        look.secondary
                    });
                    pen.text(
                        text,
                        &fonts.para,
                        rect(x0 + spec.margin, y + 1.0, w - 2.0 * spec.margin, h),
                    );
                }
                Widget::NcWidgets {
                    cal_weekday,
                    cal_day,
                    cal_month,
                    clock_time,
                    clock_date,
                } => {
                    let m = spec.margin;
                    let total = w - 2.0 * m;
                    let gap = NC_WIDGET_GAP;
                    let half = (total - gap) / 2.0;
                    let cal_r = rect(x0 + m, y, half, NC_WIDGETS_H);
                    draw_tile(dc, &pen, cal_r, look, false);
                    pen.set((tokens::DANGER, 1.0));
                    pen.text(
                        cal_weekday,
                        &fonts.header,
                        rect(cal_r.left + 12.0, cal_r.top + 10.0, half - 24.0, 16.0),
                    );
                    pen.set(look.text);
                    pen.text(
                        cal_day,
                        &fonts.temp_big,
                        rect(cal_r.left + 12.0, cal_r.top + 30.0, half - 24.0, 44.0),
                    );
                    pen.set(look.secondary);
                    pen.text(
                        cal_month,
                        &fonts.tile_sub,
                        rect(cal_r.left + 12.0, cal_r.bottom - 30.0, half - 24.0, 18.0),
                    );

                    let clk_r = rect(x0 + m + half + gap, y, half, NC_WIDGETS_H);
                    draw_tile(dc, &pen, clk_r, look, false);
                    if floating {
                        analog_clock(&pen, fonts, clk_r, clock_time);
                    } else {
                        pen.set(look.secondary);
                        pen.text(
                            "CLOCK",
                            &fonts.header,
                            rect(clk_r.left + 12.0, clk_r.top + 10.0, half - 24.0, 16.0),
                        );
                        pen.set(look.text);
                        pen.text(
                            clock_time,
                            &fonts.temp_big,
                            rect(clk_r.left + 12.0, clk_r.top + 30.0, half - 24.0, 44.0),
                        );
                        pen.set(look.secondary);
                        pen.text(
                            clock_date,
                            &fonts.tile_sub,
                            rect(clk_r.left + 12.0, clk_r.bottom - 30.0, half - 24.0, 18.0),
                        );
                    }
                }
            }
            if moved {
                if layered {
                    dc.PopLayer();
                }
                let mut cur = Matrix3x2::default();
                dc.GetTransform(&mut cur);
                dc.SetTransform(&(Matrix3x2::translation(-fx.dx, -fx.dy) * cur));
                TILE_GLASS.with(|t| {
                    if let Some(g) = t.borrow_mut().as_mut() {
                        g.fx = (0.0, 0.0, 1.0);
                    }
                });
            }
        }
        ROW_PRESS.with(|p| p.set(0.0));
        CLOSE_PRESS.with(|p| p.set(0.0));

        dc.PopAxisAlignedClip();

        if floating {
            return Ok(());
        }
        if look.glass != GlassMaterial::Classic {
            // Clear / Frosted: "regular" glass edge (thin dark line + specular shine).
            return super::draw::draw_glass_rim(
                dc,
                rect(x0, y0, w, c.view),
                spec.radius,
                c.scale,
                look.dark,
                1.0,
                false,
                1.0,
            );
        }
        // Classic double edge: dark outside + thin light inside (1 physical px).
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

/// Button circle: Classic active = accent blue + white symbol; Clear/Frosted active = 97% white
/// + blue symbol; inactive = dim circle + text-colored symbol.
fn circle_fill(active: bool, look: &PanelLook, inactive: (Rgb, f32)) -> (Rgb, f32) {
    match (active, look.glass) {
        (false, _) => inactive,
        (true, GlassMaterial::Classic) => (look.accent, 1.0),
        (true, _) => (WHITE_RGB, 0.97),
    }
}

fn circle_glyph(active: bool, look: &PanelLook) -> (Rgb, f32) {
    match (active, look.glass) {
        (false, _) => look.text,
        (true, GlassMaterial::Classic) => (look.accent_text, 1.0),
        (true, _) => (look.accent, 1.0),
    }
}

/// Slider per look: Classic = thick capsule (height = knob diameter) with white fill and a white knob at
/// the end of the fill; Clear/Frosted = thin 4 pt line, white fill, no knob.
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
    if look.glass != GlassMaterial::Classic {
        let r = 2.0;
        let top = mid_y - r;
        pen.set(if look.dark || look.floating {
            (Rgb(0x23, 0x23, 0x23), 1.0)
        } else {
            (Rgb(0xE8, 0xE8, 0xE8), 1.0)
        });
        dc.FillRoundedRectangle(&rounded(rect(left, top, track_w, 2.0 * r), r), &pen.brush);
        // Clear: an always-visible 20x16 white capsule knob with a shadow, so the value stays
        // readable even when the light track and white fill are nearly the same color (light mode).
        // Frosted shows no knob (there is no hover knob yet).
        let knob = look.glass == GlassMaterial::Clear;
        let (kw, kh) = (20.0_f32, 16.0_f32);
        let kx = if knob {
            left + kw / 2.0 + v * (track_w - kw).max(0.0)
        } else {
            left + (track_w * v).max(2.0 * r)
        };
        pen.set((WHITE_RGB, 1.0));
        dc.FillRoundedRectangle(
            &rounded(rect(left, top, (kx - left).max(2.0 * r), 2.0 * r), r),
            &pen.brush,
        );
        if knob {
            let kr = kh / 2.0;
            for i in (1..=3).rev() {
                let g = i as f32 * 1.1;
                pen.set((Rgb(0, 0, 0), 0.12 / (i + 1) as f32));
                dc.FillRoundedRectangle(
                    &rounded(
                        rect(
                            kx - kw / 2.0 - g,
                            mid_y - kr - g + 1.5,
                            kw + 2.0 * g,
                            kh + 2.0 * g,
                        ),
                        kr + g,
                    ),
                    &pen.brush,
                );
            }
            pen.set((WHITE_RGB, 1.0));
            dc.FillRoundedRectangle(
                &rounded(rect(kx - kw / 2.0, mid_y - kr, kw, kh), kr),
                &pen.brush,
            );
        }
        return;
    }
    let _ = thickness;
    let h = 2.0 * knob_r;
    let r = knob_r;
    let top = mid_y - r;
    pen.set(track_bg);
    dc.FillRoundedRectangle(&rounded(rect(left, top, track_w, h), r), &pen.brush);
    // Fill up to the knob: the knob covers the fill end (at 0 the knob sits at the left end).
    let x = left + h + v * (track_w - h).max(0.0);
    pen.set((WHITE_RGB, if look.dark { 0.95 } else { 1.0 }));
    dc.FillRoundedRectangle(&rounded(rect(left, top, x - left, h), r), &pen.brush);
    pen.set((Rgb(0, 0, 0), 0.18));
    pen.circle(x - r, mid_y + 0.5, r + 0.6);
    pen.set((WHITE_RGB, 1.0));
    pen.circle(x - r, mid_y, r);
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
    // A knob on a light accent (Windows accent) uses the accent text color; otherwise white.
    pen.set((
        if on {
            look.accent_text
        } else {
            Rgb(255, 255, 255)
        },
        1.0,
    ));
    pen.circle(kx, ky, knob_r);
}

unsafe fn draw_tile(
    dc: &ID2D1DeviceContext,
    pen: &Pen<'_>,
    r: D2D_RECT_F,
    look: &PanelLook,
    hovered: bool,
) {
    draw_tile_r(dc, pen, r, look, hovered, None)
}

/// `draw_tile` with a fixed radius (circle, full capsule); None = the theme's module radius.
unsafe fn draw_tile_r(
    dc: &ID2D1DeviceContext,
    pen: &Pen<'_>,
    r: D2D_RECT_F,
    look: &PanelLook,
    hovered: bool,
    radius: Option<f32>,
) {
    draw_tile_impl(dc, pen, r, look, hovered, radius, None, 1.0)
}

/// Tile/card fill. `piece` = the actually visible part of the tile (the glass piece is only that big);
/// `k` scales fill and edge opacity (stack layers further back are fainter).
/// Entrance effect of grid cell `slot` (still when not animating).
fn cell_fx(c: &PanelCard, slot: usize) -> RowFx {
    c.cells.get(slot).copied().unwrap_or(RowFx::NONE)
}

/// Draw state of a moving cell (see `cell_begin`/`cell_end`).
struct CellFx {
    moved: bool,
    layered: bool,
    base: Matrix3x2,
}

/// Start drawing one grid cell with effect `fx` (offset, scale, opacity; the glass tile follows).
/// Without an effect nothing changes. Always paired with `cell_end`.
unsafe fn cell_begin(
    dc: &ID2D1DeviceContext,
    fx: RowFx,
    x0: f32,
    y: f32,
    cell: &[f32; 4],
) -> CellFx {
    let mut base = Matrix3x2::default();
    dc.GetTransform(&mut base);
    let moved = !fx.is_none();
    let layered = moved && opacity_layer_needed(fx.alpha);
    if moved {
        TILE_GLASS.with(|t| {
            if let Some(g) = t.borrow_mut().as_mut() {
                g.fx = (fx.dx, fx.dy, fx.alpha);
            }
        });
        let sc = fx.scale;
        let (cx, cy) = (x0 + cell[0] + cell[2] / 2.0, y + cell[1] + cell[3] / 2.0);
        let local = Matrix3x2 {
            M11: sc,
            M12: 0.0,
            M21: 0.0,
            M22: sc,
            M31: cx * (1.0 - sc) + fx.dx,
            M32: cy * (1.0 - sc) + fx.dy,
        };
        dc.SetTransform(&(local * base));
        if layered {
            // Cell bounds + 10 pt for edge/shine: the layer is tile-sized, not the whole card.
            let pad = 10.0;
            push_opacity_in(
                dc,
                fx.alpha,
                rect(
                    x0 + cell[0] - pad,
                    y + cell[1] - pad,
                    cell[2] + 2.0 * pad,
                    cell[3] + 2.0 * pad,
                ),
            );
        }
    }
    CellFx {
        moved,
        layered,
        base,
    }
}

unsafe fn cell_end(dc: &ID2D1DeviceContext, s: CellFx) {
    if s.moved {
        if s.layered {
            dc.PopLayer();
        }
        dc.SetTransform(&s.base);
        TILE_GLASS.with(|t| {
            if let Some(g) = t.borrow_mut().as_mut() {
                g.fx = (0.0, 0.0, 1.0);
            }
        });
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_tile_impl(
    dc: &ID2D1DeviceContext,
    pen: &Pen<'_>,
    r: D2D_RECT_F,
    look: &PanelLook,
    hovered: bool,
    radius: Option<f32>,
    piece: Option<D2D_RECT_F>,
    k: f32,
) {
    let glass = TILE_GLASS.with(|t| {
        t.borrow_mut().as_mut().map(|g| {
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            let radius = radius.unwrap_or_else(|| tile_radius(w, h, g.frosted));
            let p = piece.unwrap_or(r);
            let (dx, dy, a) = g.fx;
            g.pieces.push([
                p.left + dx,
                p.top + dy,
                p.right - p.left,
                p.bottom - p.top,
                if piece.is_some() {
                    ((p.bottom - p.top) / 2.0).min(radius)
                } else {
                    radius
                },
                a * k,
            ]);
            (radius, g.dark, g.scale, g.notif, g.frosted)
        })
    });
    if let Some((radius, dark, scale, notif, frosted)) = glass {
        // Clear: clear glass, thin tint so the backdrop shows through. Frosted: milky glass, denser and
        // lighter tint plus a thin white veil. Notification Center cards are clearer than Control Center
        // tiles in both looks.
        let rr = rounded(r, radius);
        let base = match (notif, frosted, dark) {
            (true, false, true) => (Rgb(26, 26, 28), 0.38),
            (true, false, false) => (Rgb(250, 250, 252), 0.50),
            (true, true, true) => (Rgb(62, 60, 60), 0.74),
            (true, true, false) => (Rgb(252, 250, 246), 0.84),
            (false, false, true) => (Rgb(74, 74, 77), 0.24),
            (false, false, false) => (Rgb(69, 69, 71), 0.26),
            (false, true, true) => (Rgb(92, 90, 90), 0.56),
            (false, true, false) => (Rgb(120, 118, 116), 0.52),
        };
        pen.set((base.0, base.1 * k));
        dc.FillRoundedRectangle(&rr, &pen.brush);
        let veil = match (frosted, dark) {
            (true, true) => 0.07,
            (true, false) => 0.10,
            (false, true) => 0.03,
            (false, false) => 0.06,
        };
        pen.set((Rgb(255, 255, 255), veil * k));
        dc.FillRoundedRectangle(&rr, &pen.brush);
        if hovered {
            pen.set(look.hover);
            dc.FillRoundedRectangle(&rr, &pen.brush);
        }
        let press = ROW_PRESS.with(|p| p.get());
        if press > 0.0 {
            pen.set((Rgb(0, 0, 0), 0.14 * press));
            dc.FillRoundedRectangle(&rr, &pen.brush);
        }
        let rim = if frosted {
            super::glass::Strength::FROSTED.rim
        } else {
            super::glass::Strength::CLEAR.rim
        };
        let _ = super::draw::draw_glass_rim(
            dc,
            r,
            radius,
            scale,
            dark,
            rim * k,
            true,
            if hovered { rim } else { 0.0 },
        );
        return;
    }
    let fill = if hovered {
        look.hover
    } else if look.dark && NOTIF_PANEL.with(|n| n.get()) {
        // Classic dark Notification Center card: (0.13, 0.13, 0.14) 68%.
        (Rgb(33, 33, 36), 0.68)
    } else if look.dark {
        (Rgb(255, 255, 255), 0.08)
    } else {
        (Rgb(255, 255, 255), 0.56)
    };
    let border = if look.dark {
        (Rgb(255, 255, 255), 0.12)
    } else {
        (Rgb(0, 0, 0), 0.08)
    };
    let rr = rounded(r, radius.unwrap_or(CC_TILE_RADIUS));
    pen.set((fill.0, fill.1 * k));
    dc.FillRoundedRectangle(&rr, &pen.brush);
    let press = ROW_PRESS.with(|p| p.get());
    if press > 0.0 {
        pen.set((Rgb(0, 0, 0), 0.12 * press));
        dc.FillRoundedRectangle(&rr, &pen.brush);
    }
    pen.set((border.0, border.1 * k));
    dc.DrawRoundedRectangle(&rr, &pen.brush, 0.75, None);
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_small_tile(
    dc: &ID2D1DeviceContext,
    pen: &Pen<'_>,
    fonts: &PanelFonts,
    r: D2D_RECT_F,
    tile: &CcSmallTile,
    inactive_circle: (Rgb, f32),
    hover_id: Option<u32>,
    look: &PanelLook,
) {
    let hovered = tile.id != 0 && hover_id == Some(tile.id);
    draw_tile(dc, pen, r, look, hovered);
    let cx = (r.left + r.right) / 2.0;
    let cy = r.top + 21.0;
    pen.set(circle_fill(tile.active, look, inactive_circle));
    pen.circle(cx, cy, 13.0);
    pen.set(circle_glyph(tile.active, look));
    pen.text(
        tile.icon,
        &fonts.icon_sm,
        rect(cx - 10.0, cy - 10.0, 20.0, 20.0),
    );
    pen.set(look.text);
    // Two-word labels (e.g. "Dark Mode") split onto two lines instead of truncating to "Dark Mo…". Each line
    // has its own rect: DirectWrite drops a line that does not fully fit in one rect.
    let label = two_line_label(&tile.label);
    let w = (r.right - r.left - 6.0).max(16.0);
    let lines: Vec<&str> = label.lines().collect();
    let line_h = 14.0;
    let top = if lines.len() > 1 {
        r.top + 36.0
    } else {
        r.top + 40.0
    };
    for (k, line) in lines.iter().enumerate() {
        pen.text(
            line,
            &fonts.tile_center,
            rect(r.left + 3.0, top + k as f32 * line_h, w, line_h + 2.0),
        );
    }
}

/// Height of the slider header highlight (pill).
const HEADER_HOVER_H: f32 = 22.0;

/// Tile corner radius per glass look (same as `tile_radius` used by `draw_tile`).
fn tile_radius_for(look: &PanelLook, w: f32, h: f32) -> f32 {
    match look.glass {
        GlassMaterial::Classic => CC_TILE_RADIUS,
        GlassMaterial::Clear => tile_radius(w, h, false),
        GlassMaterial::Frosted => tile_radius(w, h, true),
    }
}

/// (inset, radius) of a highlight pill `h` tall at the top corner of a tile with radius `tile_r`:
/// smallest inset (at least 4) that keeps the whole pill inside the tile's corner curve.
pub fn header_hover_shape(tile_r: f32, h: f32) -> (f32, f32) {
    let p = h / 2.0;
    let need = ((tile_r - p).max(0.0)) * (1.0 - std::f32::consts::FRAC_1_SQRT_2);
    (need.max(4.0), p)
}

/// x ranges of the edit header buttons: (main, side) on the card; `right` = content area right edge.
pub fn edit_header_buttons(right: f32, side_label: &str) -> ((f32, f32), (f32, f32)) {
    let ok = (right - 60.0, right);
    let side_w = if side_label.is_empty() { 0.0 } else { 64.0 };
    (ok, (ok.0 - 6.0 - side_w, ok.0 - 6.0))
}

/// Title/detail text rects of a tile centered vertically on `cy`: two left-aligned lines (title above
/// `cy`, detail below, symmetric), or one line exactly on `cy`.
/// Each rect has a fixed height so the tile does not jump when the text changes.
pub fn tile_text_rects(x: f32, w: f32, cy: f32, two_lines: bool) -> ([f32; 4], Option<[f32; 4]>) {
    if two_lines {
        ([x, cy - 18.0, w, 18.0], Some([x, cy, w, 18.0]))
    } else {
        ([x, cy - 10.0, w, 20.0], None)
    }
}

/// Centered tile text: one helper for all tiles (bold title + dim detail, ellipsis).
#[allow(clippy::too_many_arguments)]
unsafe fn tile_text(
    pen: &Pen<'_>,
    fonts: &PanelFonts,
    look: &PanelLook,
    x: f32,
    w: f32,
    cy: f32,
    title: &str,
    sub: &str,
) {
    let (t, s) = tile_text_rects(x, w, cy, !sub.is_empty());
    let to = |r: [f32; 4]| rect(r[0], r[1], r[2], r[3]);
    pen.set(look.text);
    pen.text(title, &fonts.tile_title, to(t));
    if let Some(s) = s {
        pen.set(look.secondary);
        pen.text(sub, &fonts.tile_sub, to(s));
    }
}

/// Faint dashed line at the slot edge + small swap icon (replaceable slot) and a "−" badge.
#[allow(clippy::too_many_arguments)]
unsafe fn edit_marks(
    dc: &ID2D1DeviceContext,
    pen: &Pen<'_>,
    fonts: &PanelFonts,
    look: &PanelLook,
    r: D2D_RECT_F,
    radius: f32,
    swap: bool,
    badge: bool,
    badge_hover: bool,
) {
    use windows::Win32::Graphics::Direct2D::{D2D1_DASH_STYLE_DASH, D2D1_STROKE_STYLE_PROPERTIES};
    let factory = dc.GetFactory().ok();
    let style = factory.and_then(|f| {
        f.CreateStrokeStyle(
            &D2D1_STROKE_STYLE_PROPERTIES {
                dashStyle: D2D1_DASH_STYLE_DASH,
                ..Default::default()
            },
            None,
        )
        .ok()
    });
    pen.set((look.secondary.0, 0.55));
    dc.DrawRoundedRectangle(
        &rounded(
            rect(
                r.left + 0.5,
                r.top + 0.5,
                r.right - r.left - 1.0,
                r.bottom - r.top - 1.0,
            ),
            radius,
        ),
        &pen.brush,
        1.0,
        style.as_ref(),
    );
    if swap {
        pen.set(look.secondary);
        pen.text(
            "\u{E8AB}",
            &fonts.icon_xs,
            rect(r.right - 20.0, r.top + 4.0, 14.0, 14.0),
        );
    }
    if badge {
        let (bx, by) = (r.left + 8.0, r.top + 8.0);
        pen.set((Rgb(110, 110, 116), if badge_hover { 1.0 } else { 0.9 }));
        pen.circle(bx, by, 9.0);
        pen.set((WHITE_RGB, 1.0));
        pen.text(
            "\u{E738}",
            &fonts.icon_xs,
            rect(bx - 8.0, by - 8.0, 16.0, 16.0),
        );
    }
}

/// Split a small tile label at the first space when it has more than one word.
fn two_line_label(label: &str) -> std::borrow::Cow<'_, str> {
    match label.split_once(' ') {
        Some((a, b)) if label.chars().count() > 9 => format!("{a}\n{b}").into(),
        _ => label.into(),
    }
}

/// Notification card radius per look: Classic 17, Clear 22, Frosted 16.
fn notif_radius(look: &PanelLook) -> f32 {
    match look.glass {
        GlassMaterial::Classic => 17.0,
        GlassMaterial::Clear => 22.0,
        GlassMaterial::Frosted => 16.0,
    }
}

/// Center of the notification card close button relative to the row (x from the panel's left edge).
fn notif_close_center(margin: f32) -> (f32, f32) {
    (margin + 4.0, 4.0)
}

/// Paint a PBGRA icon into `dst` (bitmap created per paint; the panel only repaints on change).
/// Small bounded FIFO cache; the oldest entry is dropped when full.
struct Fifo<K, V> {
    items: Vec<(K, V)>,
    max: usize,
}

impl<K: PartialEq, V> Fifo<K, V> {
    const fn new(max: usize) -> Self {
        Self {
            items: Vec::new(),
            max,
        }
    }

    fn get(&self, key: &K) -> Option<&V> {
        self.items.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    fn insert(&mut self, key: K, value: V) {
        if self.items.len() >= self.max {
            self.items.remove(0);
        }
        self.items.push((key, value));
    }

    fn clear(&mut self) {
        self.items.clear();
    }
}

/// Icon bitmap key: pixel owner (the Arc is held so its address is not reused), size, and D2D device
/// (bitmaps are bound to a device).
type IconKey = (usize, u32, usize);

type IconEntry = (Arc<[u8]>, windows::Win32::Graphics::Direct2D::ID2D1Bitmap1);

thread_local! {
    /// Notification icon bitmaps per device; created once, not per frame per card.
    static ICON_CACHE: RefCell<Fifo<IconKey, IconEntry>> = const { RefCell::new(Fifo::new(24)) };
}

/// Release the icon bitmaps (called when the panel closes to give the memory back).
pub fn release_caches() {
    ICON_CACHE.with(|c| c.borrow_mut().clear());
}

unsafe fn draw_icon(
    dc: &ID2D1DeviceContext,
    icon: &crate::system::tray::TrayIcon,
    dst: D2D_RECT_F,
) -> Result<()> {
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_SIZE_U,
    };
    use windows::Win32::Graphics::Direct2D::{
        D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1,
        D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    let device = dc.GetDevice()?.as_raw() as usize;
    let key: IconKey = (
        Arc::as_ptr(&icon.pixels) as *const u8 as usize,
        icon.size,
        device,
    );
    let cached = ICON_CACHE.with(|c| c.borrow().get(&key).map(|(_, b)| b.clone()));
    let bitmap = match cached {
        Some(b) => b,
        None => {
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
                colorContext: std::mem::ManuallyDrop::new(None),
            };
            let size = D2D_SIZE_U {
                width: icon.size,
                height: icon.size,
            };
            let b = dc.CreateBitmap(
                size,
                Some(icon.pixels.as_ptr().cast()),
                icon.size * 4,
                &props,
            )?;
            ICON_CACHE.with(|c| c.borrow_mut().insert(key, (icon.pixels.clone(), b.clone())));
            b
        }
    };
    dc.DrawBitmap(
        &bitmap,
        Some(&dst),
        1.0,
        D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
        None,
        None,
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn cc_edit_buttons_layout_is_centered_and_inside_the_panel() {
        for width in [300.0f32, 320.0, 340.0] {
            let (main, side) = cc_edit_buttons(width, true);
            let side = side.expect("tombol samping");
            assert!(main.0 >= 0.0 && side.1 <= width, "dalam panel {width}");
            assert!(main.1 + CC_EDIT_GAP <= side.0 + 1e-3, "tak tumpang tindih");
            assert!(((main.0) - (width - side.1)).abs() < 1e-3, "grup terpusat");
            assert!(main.0 >= 12.0, "margin kiri wajar");
        }
        // No side button: the main button alone, centered.
        let (main, none) = cc_edit_buttons(320.0, false);
        assert!(none.is_none());
        assert!(((main.0 + main.1) / 2.0 - 160.0).abs() < 1e-3);
    }

    #[test]
    fn nav_step_list_is_clamped_and_does_not_wrap() {
        use NavDir::*;
        assert_eq!(nav_step(None, 0, 1, Down), None);
        assert_eq!(nav_step(None, 4, 1, Down), Some(0));
        assert_eq!(nav_step(None, 4, 1, Up), Some(3));
        assert_eq!(nav_step(Some(0), 4, 1, Down), Some(1));
        assert_eq!(
            nav_step(Some(3), 4, 1, Down),
            Some(3),
            "tidak membungkus di bawah"
        );
        assert_eq!(
            nav_step(Some(0), 4, 1, Up),
            Some(0),
            "tidak membungkus di atas"
        );
        assert_eq!(
            nav_step(Some(2), 4, 1, Left),
            Some(2),
            "satu kolom: samping diam"
        );
        assert_eq!(nav_step(Some(2), 4, 1, Right), Some(2));
        assert_eq!(nav_step(Some(9), 4, 1, Up), Some(2), "indeks basi dijepit");
    }

    #[test]
    fn nav_step_grid_edges() {
        use NavDir::*;
        // 3 columns, 7 items: the last row has one item.
        assert_eq!(nav_step(Some(0), 7, 3, Right), Some(1));
        assert_eq!(nav_step(Some(2), 7, 3, Right), Some(2), "tepi kanan");
        assert_eq!(nav_step(Some(3), 7, 3, Left), Some(3), "tepi kiri");
        assert_eq!(nav_step(Some(1), 7, 3, Down), Some(4));
        assert_eq!(
            nav_step(Some(4), 7, 3, Down),
            Some(4),
            "tidak ada item di bawah"
        );
        assert_eq!(nav_step(Some(6), 7, 3, Right), Some(6), "akhir daftar");
        assert_eq!(nav_step(Some(4), 7, 3, Up), Some(1));
        assert_eq!(nav_step(Some(1), 7, 3, Up), Some(1));
    }

    #[test]
    fn nav_items_lists_only_rows_with_ids() {
        let row = |id| Widget::CcListRow {
            id,
            icon: "",
            name: String::new(),
            desc: String::new(),
            mark: ListMark::None,
        };
        let spec = PanelSpec {
            width: 300.0,
            radius: 12.0,
            margin: 10.0,
            top_pad: 0.0,
            bottom_pad: 0.0,
            widgets: vec![Widget::Separator, row(1300), row(0), row(1301)],
            enter_id: None,
            anim: SpecAnim::default(),
        };
        assert_eq!(nav_items(&spec), vec![(1, 1300), (3, 1301)]);
    }

    #[test]
    fn small_tile_labels_wrap_on_two_lines() {
        assert_eq!(super::two_line_label("Dark Mode"), "Dark Mode");
        assert_eq!(super::two_line_label("Night Light"), "Night\nLight");
        assert_eq!(super::two_line_label("Multitasking"), "Multitasking");
        assert_eq!(super::two_line_label("Dark"), "Dark");
    }

    #[test]
    fn cc_grid_fits_and_does_not_overlap() {
        for media in [true, false] {
            let g = grid_cells(10.0, media);
            let mut all: Vec<[f32; 4]> = g.caps.to_vec();
            all.extend(g.media);
            all.extend(g.circles);
            assert_eq!(all.len(), if media { 9 } else { 8 });
            for c in &all {
                assert!(c[0] >= 10.0 && c[0] + c[2] <= 300.0 + 1e-3, "{c:?}");
                assert!(
                    c[1] >= 0.0 && c[1] + c[3] <= grid_height(media) + 1e-3,
                    "{media} {c:?}"
                );
            }
            for (i, a) in all.iter().enumerate() {
                for b in &all[i + 1..] {
                    let apart = a[0] + a[2] <= b[0]
                        || b[0] + b[2] <= a[0]
                        || a[1] + a[3] <= b[1]
                        || b[1] + b[3] <= a[1];
                    assert!(apart, "{media} {a:?} {b:?}");
                }
            }
        }
        assert!(grid_height(false) < grid_height(true));
    }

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
            anim: Default::default(),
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
            anim: Default::default(),
        };
        let l = layout(&spec);
        // Switch right of the title.
        assert_eq!(hit(&spec, &l, 290.0, 20.0, 0.0), Some((0, Hit::Toggle(99))));
        assert_eq!(hit(&spec, &l, 50.0, 20.0, 0.0), None);
        // Main slider: left click = mute, track click = slider.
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
        // Per-app slider: label click = mute, track click = slider.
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

    #[test]
    fn control_center_tiles_layout_and_hit_testing() {
        let spec = PanelSpec {
            width: 320.0,
            radius: 18.0,
            margin: 10.0,
            top_pad: 10.0,
            bottom_pad: 10.0,
            widgets: vec![
                Widget::CcTopRow {
                    conn: Box::new([
                        CcConnRow {
                            circle_id: 1,
                            detail_id: 2,
                            icon: "",
                            title: "Wi-Fi".into(),
                            subtitle: "Ethernet".into(),
                            active: true,
                            tint: None,
                        },
                        CcConnRow {
                            circle_id: 3,
                            detail_id: 4,
                            icon: "",
                            title: "Bluetooth".into(),
                            subtitle: "On".into(),
                            active: true,
                            tint: None,
                        },
                        CcConnRow {
                            circle_id: 5,
                            detail_id: 6,
                            icon: "",
                            title: "Nearby".into(),
                            subtitle: "Nearby".into(),
                            active: false,
                            tint: None,
                        },
                    ]),
                    focus_id: 7,
                    focus_label: "Focus".into(),
                    focus_sub: String::new(),
                    focus_active: false,
                    left_small: CcSmallTile {
                        id: 8,
                        icon: "",
                        label: "Tasks".into(),
                        active: false,
                    },
                    right_small: CcSmallTile {
                        id: 9,
                        icon: "",
                        label: "Project".into(),
                        active: false,
                    },
                },
                Widget::CcSliderTile {
                    title: "Display".into(),
                    status: "80%".into(),
                    header_id: 10,
                    slider_id: 11,
                    mute_id: 0,
                    action_id: 0,
                    action_icon: "",
                    value: 0.8,
                    muted: false,
                    enabled: true,
                    left_icon: "",
                    right_icon: "",
                    remove_id: 0,
                },
                Widget::CcSliderTile {
                    title: "Sound".into(),
                    status: String::new(),
                    header_id: 12,
                    slider_id: 13,
                    mute_id: 14,
                    action_id: 15,
                    action_icon: "",
                    value: 0.5,
                    muted: false,
                    enabled: true,
                    left_icon: "",
                    right_icon: "",
                    remove_id: 0,
                },
                Widget::CcMediaTile {
                    title: "Song".into(),
                    artist: "Artist".into(),
                    playing: true,
                    play_id: 16,
                    next_id: 17,
                    tint: None,
                    art: None,
                },
                Widget::CcBottomRow {
                    edit_id: 18,
                    shot_id: 19,
                },
            ],
            enter_id: None,
            anim: Default::default(),
        };
        let l = layout(&spec);
        assert_eq!(l.width, 320.0);
        // 10 + 150 + 74 + 74 + 74 + 40 + 10 = 432
        assert_eq!(l.height, 432.0);
        // Wi-Fi circle vs Wi-Fi label
        assert_eq!(hit(&spec, &l, 30.0, 35.0, 0.0), Some((0, Hit::Click(1))));
        assert_eq!(hit(&spec, &l, 100.0, 35.0, 0.0), Some((0, Hit::Click(2))));
        // Focus tile
        assert_eq!(hit(&spec, &l, 220.0, 40.0, 0.0), Some((0, Hit::Click(7))));
        // Two small tiles
        assert_eq!(hit(&spec, &l, 200.0, 110.0, 0.0), Some((0, Hit::Click(8))));
        assert_eq!(hit(&spec, &l, 280.0, 110.0, 0.0), Some((0, Hit::Click(9))));
        // Display header & slider
        assert_eq!(hit(&spec, &l, 60.0, 170.0, 0.0), Some((1, Hit::Click(10))));
        assert!(matches!(
            hit(&spec, &l, 160.0, 204.0, 0.0),
            Some((1, Hit::Slider { id: 11, .. }))
        ));
        // Sound output button
        assert_eq!(hit(&spec, &l, 290.0, 278.0, 0.0), Some((2, Hit::Click(15))));
        // Media play & next
        assert_eq!(hit(&spec, &l, 255.0, 340.0, 0.0), Some((3, Hit::Click(16))));
        assert_eq!(hit(&spec, &l, 290.0, 340.0, 0.0), Some((3, Hit::Click(17))));
        // Bottom row edit & screenshot
        assert_eq!(hit(&spec, &l, 30.0, 400.0, 0.0), Some((4, Hit::Click(18))));
        assert_eq!(hit(&spec, &l, 180.0, 400.0, 0.0), Some((4, Hit::Click(19))));
    }
    fn wifi_spec_for_tests() -> PanelSpec {
        PanelSpec {
            width: 298.0,
            radius: 12.0,
            margin: 14.0,
            top_pad: 10.0,
            bottom_pad: 6.0,
            widgets: vec![
                Widget::WifiRow {
                    id: 100,
                    label: "Home".into(),
                    bars: 4,
                    locked: true,
                    connected: false,
                    busy: false,
                    forget_id: 400,
                },
                Widget::TextField {
                    id: 8,
                    placeholder: "Password".into(),
                    masked: true,
                    eye_id: 9,
                },
                Widget::ButtonPair {
                    cancel_id: 10,
                    ok_id: 11,
                    ok_label: "Connect".into(),
                    ok_enabled: true,
                },
                Widget::Paragraph {
                    text: "one two three".into(),
                    error: true,
                },
            ],
            enter_id: None,
            anim: Default::default(),
        }
    }

    #[test]
    fn wrap_counts_words() {
        assert_eq!(wrap_count("", 10), 1);
        assert_eq!(wrap_count("short", 10), 1);
        assert_eq!(wrap_count("aaaa bbbb cccc", 9), 2);
        assert_eq!(wrap_count("aaaa bbbb cccc", 14), 1);
        assert_eq!(wrap_count("abcdefghijkl", 5), 3);
        let long =
            "Location permission is off — Windows blocks apps from listing nearby Wi-Fi networks.";
        assert_eq!(wrap_count(long, PARA_CHARS), 3);
    }

    #[test]
    fn wifi_widget_heights_and_hits() {
        let spec = wifi_spec_for_tests();
        let l = layout(&spec);
        assert_eq!(spec.widgets[0].height(), CIRCLE_ROW_H);
        assert_eq!(l.rows[1].0, 10.0 + CIRCLE_ROW_H);
        let right = spec.width - spec.margin;
        // Forget button left of the lock slot; the rest is the row.
        assert_eq!(
            hit(&spec, &l, right - 40.0, 20.0, 0.0),
            Some((0, Hit::Click(400)))
        );
        assert_eq!(hit(&spec, &l, 100.0, 20.0, 0.0), Some((0, Hit::Click(100))));
        // Text field: body = field id, eye = eye id.
        let y = l.rows[1].0 + 15.0;
        assert_eq!(hit(&spec, &l, 100.0, y, 0.0), Some((1, Hit::Click(8))));
        assert_eq!(
            hit(&spec, &l, right - 8.0, y, 0.0),
            Some((1, Hit::Click(9)))
        );
        // Buttons: Cancel left, Connect right (enabled).
        let y = l.rows[2].0 + 18.0;
        assert_eq!(hit(&spec, &l, 40.0, y, 0.0), Some((2, Hit::Click(10))));
        assert_eq!(hit(&spec, &l, 250.0, y, 0.0), Some((2, Hit::Click(11))));
        assert_eq!(hit(&spec, &l, 40.0, l.rows[2].0 + 1.0, 0.0), None);
        // A paragraph is not clickable.
        assert_eq!(hit(&spec, &l, 40.0, l.rows[3].0 + 5.0, 0.0), None);
    }

    #[test]
    fn device_row_and_big_code_heights_and_hits() {
        let spec = PanelSpec {
            width: 298.0,
            radius: 12.0,
            margin: 14.0,
            top_pad: 10.0,
            bottom_pad: 6.0,
            widgets: vec![
                Widget::DeviceRow {
                    id: 100,
                    label: "Buds".into(),
                    icon: "\u{E7F6}",
                    status: "Connected".into(),
                    active: true,
                    busy: false,
                    forget_id: 400,
                },
                Widget::DeviceRow {
                    id: 101,
                    label: "Pad".into(),
                    icon: "\u{E702}",
                    status: String::new(),
                    active: false,
                    busy: false,
                    forget_id: 0,
                },
                Widget::BigCode {
                    text: "123 456".into(),
                },
            ],
            enter_id: None,
            anim: Default::default(),
        };
        let l = layout(&spec);
        assert_eq!(spec.widgets[0].height(), DEVICE_ROW_H);
        assert_eq!(spec.widgets[2].height(), BIG_CODE_H);
        let right = spec.width - spec.margin;
        let y0 = l.rows[0].0 + 10.0;
        let y1 = l.rows[1].0 + 10.0;
        assert_eq!(hit(&spec, &l, 100.0, y0, 0.0), Some((0, Hit::Click(100))));
        assert_eq!(
            hit(&spec, &l, right - 8.0, y0, 0.0),
            Some((0, Hit::Click(400)))
        );
        // Without a forget button the whole row clicks the row (the right edge too).
        assert_eq!(
            hit(&spec, &l, right - 8.0, y1, 0.0),
            Some((1, Hit::Click(101)))
        );
        assert_eq!(hit(&spec, &l, 100.0, l.rows[2].0 + 10.0, 0.0), None);
        assert!(!spins(&spec));
    }

    #[test]
    fn fifo_cache_is_bounded_and_drops_oldest() {
        let mut c: Fifo<u32, u32> = Fifo::new(3);
        for i in 0..5 {
            c.insert(i, i * 10);
        }
        assert!(c.get(&0).is_none() && c.get(&1).is_none());
        assert_eq!(c.get(&4), Some(&40));
        c.clear();
        assert!(c.get(&4).is_none());
    }

    #[test]
    fn opacity_layer_only_for_visible_fade() {
        assert!(!opacity_layer_needed(1.0));
        assert!(opacity_layer_needed(0.5));
        assert!(opacity_layer_needed(0.0));
    }

    #[test]
    fn disabled_button_has_no_hit_and_helpers_work() {
        let mut spec = wifi_spec_for_tests();
        if let Widget::ButtonPair { ok_enabled, .. } = &mut spec.widgets[2] {
            *ok_enabled = false;
        }
        let l = layout(&spec);
        let y = l.rows[2].0 + 18.0;
        assert_eq!(hit(&spec, &l, 250.0, y, 0.0), None);
        assert_eq!(fields(&spec), [8]);
        assert_eq!(field_info(&spec, 8), Some(true));
        assert_eq!(field_info(&spec, 99), None);
        assert!(!spins(&spec));
        if let Widget::WifiRow { busy, .. } = &mut spec.widgets[0] {
            *busy = true;
        }
        assert!(spins(&spec));
        // A busy row offers no forget button.
        let l = layout(&spec);
        let right = spec.width - spec.margin;
        assert_eq!(
            hit(&spec, &l, right - 40.0, 20.0, 0.0),
            Some((0, Hit::Click(100)))
        );
    }

    // Clear Control Center: highlight geometry, tile text, edit mode hits.

    /// Point (x, y) is inside the rounded rect (0,0,w,h) with radius r.
    fn in_rounded(x: f32, y: f32, w: f32, h: f32, r: f32) -> bool {
        if x < 0.0 || y < 0.0 || x > w || y > h {
            return false;
        }
        let cx = x.clamp(r, w - r);
        let cy = y.clamp(r, h - r);
        (x - cx).hypot(y - cy) <= r + 1e-3
    }

    #[test]
    fn header_hover_pill_never_leaves_the_rounded_tile() {
        let w = 286.0;
        let h = CC_SLIDER_TILE_H;
        for r in [24.0, 14.0, 12.0, 6.0] {
            let (inset, pr) = header_hover_shape(r, HEADER_HOVER_H);
            let (px, py, pw) = (inset, inset, w - 2.0 * inset);
            // Samples of the rounded pill edge; all must be inside the tile corner.
            for k in 0..=360 {
                let a = (k as f32).to_radians();
                let (cx, cy) = (
                    if a.cos() >= 0.0 {
                        px + pw - pr
                    } else {
                        px + pr
                    },
                    py + pr,
                );
                let (x, y) = (cx + pr * a.cos(), cy + pr * a.sin());
                assert!(in_rounded(x, y, w, h, r), "r={r} a={k} ({x},{y})");
            }
            // The chevron circle at the top right is inside too.
            for k in 0..360 {
                let a = (k as f32).to_radians();
                let (x, y) = (
                    w - 18.0 + 9.0 * a.cos(),
                    4.0 + HEADER_HOVER_H / 2.0 + 9.0 * a.sin(),
                );
                assert!(in_rounded(x, y, w, h, r), "chevron r={r} a={k}");
            }
        }
    }

    #[test]
    fn tile_text_is_vertically_centred_with_constant_row_height() {
        for cy in [31.0_f32, 40.0, 100.0] {
            let (t2, s2) = tile_text_rects(10.0, 80.0, cy, true);
            let s2 = s2.expect("subtitle rect");
            // Two lines symmetric about cy, touching without overlap.
            assert_eq!(t2[1] + t2[3], s2[1]);
            assert_eq!(((t2[1] + s2[1] + s2[3]) / 2.0), cy);
            let (t1, none) = tile_text_rects(10.0, 80.0, cy, false);
            assert!(none.is_none());
            assert_eq!(t1[1] + t1[3] / 2.0, cy);
            assert_eq!((t1[0], t1[2], t2[0], t2[2]), (10.0, 80.0, 10.0, 80.0));
        }
    }

    fn edit_spec(widgets: Vec<Widget>) -> PanelSpec {
        PanelSpec {
            width: 310.0,
            radius: 18.0,
            margin: 10.0,
            top_pad: 10.0,
            bottom_pad: 10.0,
            widgets,
            enter_id: None,
            anim: Default::default(),
        }
    }

    fn conn(id: u32) -> CcConnRow {
        CcConnRow {
            circle_id: id,
            detail_id: id,
            icon: "",
            title: "T".into(),
            subtitle: String::new(),
            active: false,
            tint: None,
        }
    }

    fn tile(id: u32) -> CcSmallTile {
        CcSmallTile {
            id,
            icon: "",
            label: "X".into(),
            active: false,
        }
    }

    #[test]
    fn edit_header_list_row_and_edit_grid_hit_testing() {
        let spec = edit_spec(vec![
            Widget::CcEditHeader {
                title: "Edit Controls".into(),
                ok_label: "OK".into(),
                ok_id: 1,
                side_label: "Reset".into(),
                side_id: 2,
            },
            Widget::CcGrid {
                caps: Box::new([conn(10), conn(11), conn(12), conn(13)]),
                media: None,
                circles: Box::new([tile(20), tile(21), tile(22), tile(23)]),
                edit: true,
                media_remove: 0,
            },
            Widget::CcListRow {
                id: 30,
                icon: "",
                name: "Display".into(),
                desc: "Brightness".into(),
                mark: ListMark::Plus,
            },
        ]);
        let l = layout(&spec);
        let (right, mid) = (
            spec.width - spec.margin - 5.0,
            spec.width - spec.margin - 80.0,
        );
        let y0 = l.rows[0].0 + 10.0;
        assert_eq!(hit(&spec, &l, right, y0, 0.0), Some((0, Hit::Click(1))));
        assert_eq!(hit(&spec, &l, mid, y0, 0.0), Some((0, Hit::Click(2))));
        assert_eq!(hit(&spec, &l, 20.0, y0, 0.0), None);
        let g = grid_cells(spec.margin, false);
        let cy = |c: [f32; 4]| l.rows[1].0 + c[1] + c[3] / 2.0;
        for (i, id) in [10u32, 11, 12, 13].into_iter().enumerate() {
            let c = g.caps[i];
            assert_eq!(
                hit(&spec, &l, c[0] + c[2] - 8.0, cy(c), 0.0),
                Some((1, Hit::Click(id)))
            );
        }
        for (i, id) in [20u32, 21, 22, 23].into_iter().enumerate() {
            let c = g.circles[i];
            assert_eq!(
                hit(&spec, &l, c[0] + c[2] / 2.0, cy(c), 0.0),
                Some((1, Hit::Click(id)))
            );
        }
        let ly = l.rows[2].0 + 20.0;
        assert_eq!(hit(&spec, &l, 150.0, ly, 0.0), Some((2, Hit::Click(30))));
        assert_eq!(hit(&spec, &l, 2.0, ly, 0.0), None);
    }

    #[test]
    fn slider_tile_in_edit_mode_has_badge_and_repick_but_no_slider() {
        let spec = edit_spec(vec![Widget::CcSliderTile {
            title: "Display".into(),
            status: "70%".into(),
            header_id: 5,
            slider_id: 0,
            mute_id: 0,
            action_id: 0,
            action_icon: "",
            value: 0.7,
            muted: false,
            enabled: false,
            left_icon: "",
            right_icon: "",
            remove_id: 6,
        }]);
        let l = layout(&spec);
        let top = l.rows[0].0;
        assert_eq!(
            hit(&spec, &l, 18.0, top + 10.0, 0.0),
            Some((0, Hit::Click(6)))
        );
        assert_eq!(
            hit(&spec, &l, 150.0, top + 10.0, 0.0),
            Some((0, Hit::Click(5)))
        );
        // The slider area also picks again (does not move the value).
        assert_eq!(
            hit(&spec, &l, 150.0, top + 50.0, 0.0),
            Some((0, Hit::Click(5)))
        );
    }

    #[test]
    fn grid_height_follows_now_playing() {
        assert_eq!(grid_height(true), 4.0 * CC_GRID_ROW + 3.0 * CC_GRID_GAP);
        assert_eq!(grid_height(false), 3.0 * CC_GRID_ROW + 2.0 * CC_GRID_GAP);
        let mk = |media| {
            edit_spec(vec![Widget::CcGrid {
                caps: Box::new([conn(1), conn(2), conn(3), conn(4)]),
                media,
                circles: Box::new([tile(5), tile(6), tile(7), tile(8)]),
                edit: false,
                media_remove: 0,
            }])
        };
        let with = CcMedia {
            title: String::new(),
            artist: String::new(),
            playing: false,
            prev_id: 0,
            play_id: 0,
            next_id: 0,
            tint: None,
            art: None,
        };
        assert!(layout(&mk(None)).height < layout(&mk(Some(with))).height);
    }

    #[test]
    fn control_center_tiles_enter_top_to_bottom_left_to_right() {
        let media = CcMedia {
            title: String::new(),
            artist: String::new(),
            playing: false,
            prev_id: 0,
            play_id: 0,
            next_id: 0,
            tint: None,
            art: None,
        };
        let spec = edit_spec(vec![Widget::CcGrid {
            caps: Box::new([conn(1), conn(2), conn(3), conn(4)]),
            media: Some(media),
            circles: Box::new([tile(5), tile(6), tile(7), tile(8)]),
            edit: false,
            media_remove: 0,
        }]);
        assert!(staggers_on_open(&spec));
        let (rows, cells) = stagger_plan(&spec);
        // The grid is not one moving row; each cell has its own schedule.
        assert_eq!(rows[0], RowAnim::STILL);
        assert_eq!(cells.len(), GRID_SLOTS);
        let d = |slot: usize| cells[slot].delay;
        // Row 0: Wi-Fi then Now Playing; row 1: Bluetooth; row 2: Hotspot then the right round button;
        // row 3: left round button, then the fourth capsule.
        assert!(d(0) < d(4) && d(4) < d(1) && d(1) < d(2));
        assert!(d(2) < d(5) && d(5) < d(6) && d(6) < d(7));
        assert!(d(7) < d(8) && d(8) < d(3));
        // Edit mode gets no staggered open animation.
        let edit = edit_spec(vec![Widget::CcGrid {
            caps: Box::new([conn(1), conn(2), conn(3), conn(4)]),
            media: None,
            circles: Box::new([tile(5), tile(6), tile(7), tile(8)]),
            edit: true,
            media_remove: 0,
        }]);
        assert!(!staggers_on_open(&edit));
    }

    #[test]
    fn ai_widgets_have_fixed_heights_and_meter_tone_thresholds() {
        let h = |w: Widget| w.height();
        assert_eq!(
            h(Widget::Heading {
                label: "x".into(),
                accent: None,
                large: true
            }),
            HEADING_LARGE_H
        );
        assert_eq!(
            h(Widget::StatPair {
                left: ("1".into(), "a".into()),
                right: ("2".into(), "b".into())
            }),
            STAT_PAIR_H
        );
        assert_eq!(
            h(Widget::KeyValue {
                label: "a".into(),
                value: "b".into()
            }),
            KEY_VALUE_H
        );
        assert_eq!(
            h(Widget::Meter {
                label: "a".into(),
                right: "b".into(),
                fraction: 0.5,
                warn: true
            }),
            METER_H
        );
        let acc = Rgb(1, 2, 3);
        assert_eq!(meter_tone(0.5, true, acc), acc);
        assert_eq!(meter_tone(0.75, true, acc), tokens::WARN);
        assert_eq!(meter_tone(0.9, true, acc), tokens::DANGER);
        assert_eq!(meter_tone(0.95, false, acc), acc);
    }

    #[test]
    fn secondary_font_floor_is_enforced_at_any_menu_size() {
        // Every secondary font is built through tokens::secondary/caption (MIN_SECONDARY_PT floor).
        for font in [0.0_f32, 9.0, 11.0, 13.0, 16.0, 30.0] {
            let base = tokens::body(font);
            assert!(tokens::secondary(base) >= tokens::MIN_SECONDARY_PT);
            assert!(tokens::caption(base) >= tokens::MIN_SECONDARY_PT);
        }
        // No manual secondary font construction in widgets.rs (it must go through tokens).
        let src = include_str!("widgets.rs");
        let manual = src
            .lines()
            .filter(|l| l.contains("(base -") && l.contains(".max(") && !l.contains(".filter("))
            .count();
        assert_eq!(manual, 0);
    }
}
