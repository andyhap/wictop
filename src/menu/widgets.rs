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
use crate::theme::{GlassMaterial, PanelLook};

const WHITE_RGB: Rgb = Rgb(255, 255, 255);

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
pub const CC_GAP: f32 = 10.0;
pub const CC_TILE_RADIUS: f32 = 12.0;
pub const CC_TOP_H: f32 = 140.0;
pub const CC_SLIDER_TILE_H: f32 = 64.0;
pub const CC_MEDIA_TILE_H: f32 = 64.0;
pub const CC_BOTTOM_H: f32 = 40.0;
pub const CC_CARD_PAIR_H: f32 = 64.0;
/// Kisi Pusat Kontrol Tahoe/Golden Gate: 2 kolom 138, baris 62, jarak 14.
pub const CC_GRID_COL: f32 = 138.0;
pub const CC_GRID_ROW: f32 = 62.0;
pub const CC_GRID_GAP: f32 = 14.0;
pub const CC_GRID_H: f32 = 4.0 * CC_GRID_ROW + 3.0 * CC_GRID_GAP;
pub const CC_EDIT_H: f32 = 22.0;
pub const BACK_HEADER_H: f32 = 28.0;
pub const WEATHER_HEADER_H: f32 = 78.0;
pub const WEATHER_HOURLY_H: f32 = 86.0;
/// Kartu notifikasi (nilai Sequoia): tinggi minimum 55, ikon 34 di x 13, teks di x 57,
/// padding atas 11, baris judul 17, baris isi 16.
pub const NOTIF_CARD_H: f32 = 55.0;
const NOTIF_ICON: f32 = 34.0;
const NOTIF_ICON_X: f32 = 13.0;
const NOTIF_TEXT_X: f32 = NOTIF_ICON_X + NOTIF_ICON + 10.0;
const NOTIF_PAD_V: f32 = 11.0;
const NOTIF_PAD_R: f32 = 14.0;
/// Widget kecil Notification Center: persegi 164, jarak 16.
pub const NC_WIDGETS_H: f32 = 164.0;
/// Baris gear di bawah widget NC melayang, dan diameter tombolnya.
const NC_FOOTER_H: f32 = 40.0;
const NC_GEAR: f32 = 28.0;

/// Jam analog: muka hitam, angka putih, jarum jam & menit putih, titik oranye.
/// `time` = "HH:MM"; jarum detik tidak digambar (panel hanya diperbarui tiap 2 detik).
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
        // SAFETY: di antara BeginDraw dan EndDraw.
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

fn nc_clear_width(label: &str) -> f32 {
    (label.chars().count() as f32 * 7.5 + 28.0).max(56.0)
}
const NC_WIDGET_GAP: f32 = 16.0;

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
}

#[derive(Clone, Debug, PartialEq)]
pub struct CcSmallTile {
    pub id: u32,
    pub icon: &'static str,
    pub label: String,
    pub active: bool,
}

/// Isi Now Playing untuk kisi Tahoe.
#[derive(Clone, Debug, PartialEq)]
pub struct CcMedia {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub prev_id: u32,
    pub play_id: u32,
    pub next_id: u32,
    pub tint: Option<Rgb>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Widget {
    /// Judul panel (tebal 13.5 pt). Opsional: teks kanan (mis. "85%") atau sakelar 38x22.
    Title {
        label: String,
        right: String,
        toggle: Option<(u32, bool)>,
    },
    /// Header halaman detail Pusat Kontrol dengan tombol kembali `‹` di kiri.
    BackHeader {
        back_id: u32,
        label: String,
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
    /// Baris aplikasi tray: ikon asli (snapshot Windows) + nama; klik kiri/kanan diteruskan.
    TrayRow {
        id: u32,
        label: String,
        icon: Option<crate::system::tray::TrayIcon>,
    },
    /// Baris aksi yang bisa diklik (mis. "Battery Settings…", "Sound Settings…").
    ActionRow { id: u32, label: String, height: f32 },
    /// Baris atas Pusat Kontrol Sequoia: ubin konektivitas kiri (150x140) + Focus (65) + 2 ubin kecil.
    CcTopRow {
        conn: Box<[CcConnRow; 3]>,
        focus_id: u32,
        focus_label: String,
        focus_sub: String,
        focus_active: bool,
        left_small: CcSmallTile,
        right_small: CcSmallTile,
    },
    /// Ubin slider Pusat Kontrol (Display / Sound, tinggi 64 + gap 10).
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
    },
    /// Ubin Now Playing Pusat Kontrol (art 44x44, judul/artis, play/pause, next).
    CcMediaTile {
        title: String,
        artist: String,
        playing: bool,
        play_id: u32,
        next_id: u32,
        tint: Option<Rgb>,
    },
    /// Baris bawah Pusat Kontrol: tombol edit 40x40 + tombol Screenshot.
    CcBottomRow { edit_id: u32, shot_id: u32 },
    /// Kisi Pusat Kontrol Tahoe/Golden Gate: kapsul Wi-Fi / Bluetooth / AirDrop di kiri, Now Playing
    /// persegi di kanan atas, dua tombol bulat di baris 3 kanan dan baris 4 kiri, kapsul Focus.
    CcGrid {
        conn: Box<[CcConnRow; 3]>,
        media: CcMedia,
        /// [baris 3 kanan ×2, baris 4 kiri ×2].
        circles: Box<[CcSmallTile; 4]>,
        focus_id: u32,
        focus_active: bool,
    },
    /// Tombol kapsul kecil di tengah ("Edit Controls").
    CcEditButton { id: u32, label: String },
    /// Sepasang kartu aksi berdampingan (mis. Dark Mode & Night Shift di halaman Display).
    CcCardPair {
        left: CcSmallTile,
        right: CcSmallTile,
    },
    /// Header panel Cuaca (spesifikasi 3.12, tinggi 78): kota, ikon kondisi, suhu besar 34 pt, H/L.
    WeatherHeader {
        city: String,
        temp: String,
        condition: String,
        range: String,
        icon: &'static str,
        icon_color: Option<Rgb>,
    },
    /// 5 kolom prakiraan per jam panel Cuaca (spesifikasi 3.12, tinggi 86).
    WeatherHourly { hours: Vec<WeatherHourCell> },
    /// Kartu notifikasi di Notification Center (tinggi 55 + gap 8; tumpukan > 1 menampilkan bayangan bawah).
    NotifCard {
        id: u32,
        close_id: u32,
        app: String,
        title: String,
        body: String,
        /// Waktu relatif ("now", "5m ago", ...), rata kanan di baris judul.
        time: String,
        icon: Option<crate::system::tray::TrayIcon>,
        stack_count: usize,
    },
    /// Pill kaca "Clear" kecil di tengah (Pusat Notifikasi melayang); hanya pill yang bisa diklik.
    NcClear { id: u32, label: String },
    /// Tombol gear (Settings) di bawah widget Pusat Notifikasi Tahoe/Golden Gate.
    NcFooter { gear_id: u32 },
    /// Sepasang widget Calendar + Clock di bawah Notification Center (tinggi 116).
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
            Widget::CcGrid { .. } => CC_GRID_H + CC_GRID_GAP,
            Widget::CcEditButton { .. } => CC_EDIT_H + 8.0,
            Widget::WeatherHeader { .. } => WEATHER_HEADER_H,
            Widget::WeatherHourly { .. } => WEATHER_HOURLY_H,
            Widget::NotifCard { stack_count, .. } => {
                NOTIF_CARD_H + if *stack_count > 1 { 14.0 } else { 8.0 }
            }
            Widget::NcWidgets { .. } => NC_WIDGETS_H,
            Widget::NcFooter { .. } => NC_FOOTER_H,
            Widget::NcClear { .. } => 26.0,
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
        )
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

/// Rentang X track slider di dalam ubin Pusat Kontrol.
pub fn cc_slider_track(width: f32, margin: f32, has_action: bool) -> (f32, f32) {
    let left = margin + 32.0;
    let right = if has_action {
        width - margin - 42.0
    } else {
        width - margin - 30.0
    };
    (left, right.max(left + 40.0))
}

/// Sel kisi Tahoe (x, y, w, h; relatif ke kartu, y dari atas widget).
pub struct GridCells {
    pub caps: [[f32; 4]; 3],
    pub media: [f32; 4],
    pub circles: [[f32; 4]; 4],
    pub focus: [f32; 4],
}

pub fn grid_cells(margin: f32) -> GridCells {
    let (c, r, g) = (CC_GRID_COL, CC_GRID_ROW, CC_GRID_GAP);
    let row = |i: f32| i * (r + g);
    let right = margin + c + g;
    GridCells {
        caps: [
            [margin, row(0.0), c, r],
            [margin, row(1.0), c, r],
            [margin, row(2.0), c, r],
        ],
        media: [right, 0.0, c, 2.0 * r + g],
        circles: [
            [right, row(2.0), r, r],
            [right + c - r, row(2.0), r, r],
            [margin, row(3.0), r, r],
            [margin + c - r, row(3.0), r, r],
        ],
        focus: [right, row(3.0), c, r],
    }
}

/// Posisi tombol putar/berikutnya di sel Now Playing (pusat x, pusat y; relatif kartu).
/// Pusat tombol (sebelumnya, putar/jeda, berikutnya) di ubin Now Playing kisi Tahoe.
fn grid_media_buttons(media: [f32; 4]) -> [(f32, f32); 3] {
    let cy = media[1] + media[3] - 26.0;
    let cx = media[0] + media[2] / 2.0;
    [(cx - 36.0, cy), (cx, cy), (cx + 36.0, cy)]
}

fn inside(cell: [f32; 4], x: f32, y: f32) -> bool {
    x >= cell[0] && x <= cell[0] + cell[2] && y >= cell[1] && y <= cell[1] + cell[3]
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
            if (x - spec.width / 2.0).abs() <= pw / 2.0 {
                Some((i, Hit::Click(*id)))
            } else {
                None
            }
        }
        Widget::NcFooter { gear_id } => {
            let cx = spec.width / 2.0;
            if (x - cx).abs() <= NC_GEAR / 2.0 + 4.0 {
                Some((i, Hit::Click(*gear_id)))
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
            conn,
            media,
            circles,
            focus_id,
            ..
        } => {
            let g = grid_cells(spec.margin);
            let id = |v: u32| (v != 0).then_some((i, Hit::Click(v)));
            for (cell, item) in g.caps.iter().zip(conn.iter()) {
                if inside(*cell, x, ly) {
                    if x <= cell[0] + 56.0 && item.circle_id != 0 {
                        return id(item.circle_id);
                    }
                    return id(item.detail_id).or(id(item.circle_id));
                }
            }
            if inside(g.media, x, ly) {
                let ids = [media.prev_id, media.play_id, media.next_id];
                for ((bx, by), bid) in grid_media_buttons(g.media).into_iter().zip(ids) {
                    if (x - bx).abs() <= 16.0 && (ly - by).abs() <= 16.0 {
                        return id(bid);
                    }
                }
                return None;
            }
            for (cell, tile) in g.circles.iter().zip(circles.iter()) {
                if inside(*cell, x, ly) {
                    return id(tile.id);
                }
            }
            if inside(g.focus, x, ly) {
                return id(*focus_id);
            }
            None
        }
        Widget::CcEditButton { id, .. } => {
            let cx = spec.width / 2.0;
            ((x - cx).abs() <= 55.0 && ly <= CC_EDIT_H && *id != 0).then_some((i, Hit::Click(*id)))
        }
        Widget::CcSliderTile {
            header_id,
            slider_id,
            mute_id,
            action_id,
            enabled,
            ..
        } => {
            if ly > CC_SLIDER_TILE_H || x < spec.margin || x > spec.width - spec.margin {
                return None;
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
            // Tombol tutup macOS: lingkaran di sudut kiri atas kartu (tampil saat disorot).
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
    header: IDWriteTextFormat,
    tile_title: IDWriteTextFormat,
    tile_sub: IDWriteTextFormat,
    tile_center: IDWriteTextFormat,
    tile_center_bold: IDWriteTextFormat,
    tile_right: IDWriteTextFormat,
    temp_big: IDWriteTextFormat,
    icon_xs: IDWriteTextFormat,
    icon_sm: IDWriteTextFormat,
    icon_md: IDWriteTextFormat,
    icon_lg: IDWriteTextFormat,
    icon_xl: IDWriteTextFormat,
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
                tile_title: format(
                    &text,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    (base - 1.0).max(10.0),
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?,
                tile_sub: format(
                    &text,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    (base - 2.5).max(9.0),
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?,
                tile_center: format(
                    &text,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    (base - 2.5).max(9.0),
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                )?,
                tile_center_bold: format(
                    &text,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    (base + 3.0).clamp(14.0, 22.0),
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                )?,
                tile_right: format(
                    &text,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    (base - 2.5).max(9.0),
                    DWRITE_TEXT_ALIGNMENT_TRAILING,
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

    fn ring(&self, cx: f32, cy: f32, r: f32, width: f32) {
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
    pub hover_id: Option<u32>,
    pub offset: f32,
    pub view: f32,
    pub margin: f32,
    pub look: &'a PanelLook,
    pub scale: f32,
}

/// Gambar kartu panel: lapisan warna, widget, tepi ganda Sequoia (luar gelap + dalam terang).
/// Pusat Kontrol Tahoe/Golden Gate: halaman yang hanya berisi ubin digambar sebagai modul kaca
/// terpisah tanpa wadah (seperti macOS 26/27). Halaman detail tetap memakai kartu biasa.
pub fn floats(spec: &PanelSpec, look: &PanelLook) -> bool {
    look.floating
        && !spec.widgets.is_empty()
        && spec.widgets.iter().all(|w| {
            matches!(
                w,
                Widget::CcTopRow { .. }
                    | Widget::CcGrid { .. }
                    | Widget::CcEditButton { .. }
                    | Widget::CcSliderTile { .. }
                    | Widget::CcMediaTile { .. }
                    | Widget::CcBottomRow { .. }
                    | Widget::Title { .. }
                    | Widget::Separator
                    | Widget::Subtitle { .. }
                    | Widget::ActionRow { .. }
                    | Widget::NotifCard { .. }
                    | Widget::NcWidgets { .. }
                    | Widget::NcFooter { .. }
                    | Widget::NcClear { .. }
            )
        })
        // Pusat Notifikasi: wajib punya modul kaca (kartu/widget), kalau tidak panel kosong tanpa latar.
        && (spec.widgets.iter().any(|w| !matches!(
                w,
                Widget::Title { .. }
                    | Widget::Separator
                    | Widget::Subtitle { .. }
                    | Widget::ActionRow { .. }
            )))
}

/// Modul kaca yang digambar sejak `draw_panel` terakhir (x, y, w, h, radius; piksel logis
/// termasuk margin). `None` = bukan mode modul.
#[derive(Default)]
struct TileGlass {
    pieces: Vec<[f32; 5]>,
    /// Gelap/terang sistem (teks modul selalu putih, tapi tint mengikuti tema).
    dark: bool,
    golden: bool,
    scale: f32,
    /// Pusat Notifikasi: tint kaca yang lebih bening dan teks mengikuti tema (bukan putih).
    notif: bool,
}

thread_local! {
    static TILE_GLASS: std::cell::RefCell<Option<TileGlass>> = const { std::cell::RefCell::new(None) };
}

thread_local! {
    /// Panel yang sedang digambar adalah Pusat Notifikasi (untuk tint kartu non-kaca Sequoia).
    static NOTIF_PANEL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Ambil potongan kaca dari gambar terakhir (kosong bila panel tidak dalam mode modul).
pub fn take_pieces() -> Vec<[f32; 5]> {
    TILE_GLASS.with(|t| t.borrow_mut().take().map(|g| g.pieces).unwrap_or_default())
}

/// Radius modul kaca: Tahoe kapsul sampai 24; Golden Gate 18 untuk ubin lebar,
/// 28 untuk ubin tinggi, selain itu kapsul sampai 27.
fn tile_radius(w: f32, h: f32, golden: bool) -> f32 {
    if !golden {
        (h / 2.0).min(24.0)
    } else if w > 200.0 {
        18.0
    } else if h > 100.0 {
        28.0
    } else {
        (h / 2.0).min(27.0)
    }
}

/// Warna untuk halaman modul: teks & simbol putih di atas kaca (Tahoe).
fn floating_look(look: &PanelLook, notif: bool) -> PanelLook {
    if notif {
        return *look;
    }
    let white = Rgb(255, 255, 255);
    PanelLook {
        dark: true,
        text: (white, 0.96),
        secondary: (white, 0.72),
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
            dark: c.look.dark,
            golden: c.look.glass == GlassMaterial::Frosted,
            scale: c.scale,
            notif,
        })
    });
    let look = if floating { &float_look } else { c.look };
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
                    // Pill kaca kecil di tengah ("Clear").
                    let pw = nc_clear_width(label);
                    let r = rect(x0 + (w - pw) / 2.0, y + 1.0, pw, h - 2.0);
                    draw_tile_r(dc, &pen, r, look, c.hover == Some(i), Some((h - 2.0) / 2.0));
                    pen.set(look.text);
                    pen.text(
                        label,
                        &fonts.tile_center,
                        rect(r.left, r.top + 5.0, pw, h - 7.0),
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
                            &rounded(rect(left - 6.0, y + 1.0, 24.0, h - 2.0), 6.0),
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

                    // Ubin konektivitas kiri (150 x 140, radius 12).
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
                        let tx = x0 + m + 46.0;
                        let tw = left_w - 54.0;
                        pen.set(look.text);
                        pen.text(&item.title, &fonts.tile_title, rect(tx, ry + 4.0, tw, 16.0));
                        pen.set(look.secondary);
                        pen.text(
                            &item.subtitle,
                            &fonts.tile_sub,
                            rect(tx, ry + 20.0, tw, 15.0),
                        );
                    }

                    // Kolom kanan atas: ubin Focus (tinggi 65).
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
                    let liquid = look.glass != GlassMaterial::Classic;
                    pen.set(match (*focus_active, liquid) {
                        (false, _) => inactive_circle,
                        (true, false) => (purple, 1.0),
                        (true, true) => (WHITE_RGB, 0.97),
                    });
                    pen.circle(fcx, fcy, 15.0);
                    pen.set(match (*focus_active, liquid) {
                        (true, true) => (purple, 1.0),
                        (a, _) => circle_glyph(a, look),
                    });
                    pen.text(
                        "\u{E708}",
                        &fonts.icon_md,
                        rect(fcx - 11.0, fcy - 11.0, 22.0, 22.0),
                    );
                    let ftx = right_x + 46.0;
                    let ftw = right_w - 52.0;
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

                    // Kolom kanan bawah: dua ubin kecil (65 x 65).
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
                    ..
                } => {
                    let m = spec.margin;
                    let tw = w - 2.0 * m;
                    draw_tile(dc, &pen, rect(x0 + m, y, tw, CC_SLIDER_TILE_H), look, false);
                    let hdr_hover = *header_id != 0 && c.hover_id == Some(*header_id);
                    if hdr_hover {
                        pen.set(look.hover);
                        dc.FillRoundedRectangle(
                            &rounded(rect(x0 + m + 4.0, y + 4.0, tw - 8.0, 22.0), 6.0),
                            &pen.brush,
                        );
                    }
                    pen.set(look.text);
                    pen.text(
                        title,
                        &fonts.tile_title,
                        rect(x0 + m + 12.0, y + 6.0, tw - 60.0, 18.0),
                    );
                    if !status.is_empty() {
                        pen.set(look.secondary);
                        pen.text(
                            status,
                            &fonts.right,
                            rect(x0 + m + 80.0, y + 6.0, tw - 104.0, 18.0),
                        );
                    }
                    if *header_id != 0 {
                        pen.set(look.secondary);
                        pen.text(
                            "\u{E76C}",
                            &fonts.icon_sm,
                            rect(x0 + m + tw - 24.0, y + 6.0, 16.0, 18.0),
                        );
                    }

                    let has_action = *action_id != 0;
                    let (tl, tr) = cc_slider_track(w, m, has_action);
                    let mid_y = y + 44.0;
                    let shown = if *muted || !*enabled { 0.0 } else { *value };
                    if look.glass == GlassMaterial::Classic {
                        // Sequoia: kapsul tebal 22 pt mulai dari kolom ikon, simbol di dalamnya.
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
                        pen.set(if *enabled { look.text } else { look.secondary });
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
                    dc.FillRoundedRectangle(&art, &pen.brush);
                    // Garis tipis: sampul terang tetap terlihat di ubin terang (Sequoia light).
                    pen.set(if look.dark {
                        (WHITE_RGB, 0.12)
                    } else {
                        (Rgb(0, 0, 0), 0.14)
                    });
                    dc.DrawRoundedRectangle(&art, &pen.brush, 0.75, None);
                    pen.set(if tint.is_some() {
                        (Rgb(255, 255, 255), 0.95)
                    } else {
                        look.secondary
                    });
                    pen.text("\u{EC4F}", &fonts.icon_lg, rect(art_x, art_y, 44.0, 44.0));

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
                    conn,
                    media,
                    circles,
                    focus_id,
                    focus_active,
                } => {
                    let g = grid_cells(spec.margin);
                    let at = |cell: [f32; 4]| rect(x0 + cell[0], y + cell[1], cell[2], cell[3]);
                    let pill = |cell: [f32; 4]| {
                        if look.glass == GlassMaterial::Frosted {
                            None
                        } else {
                            Some(cell[3] / 2.0)
                        }
                    };
                    // Kapsul konektivitas: lingkaran 42 di kiri, judul tebal + status.
                    for (cell, item) in g.caps.iter().zip(conn.iter()) {
                        let hovered = c.hover_id.is_some_and(|h| h == item.detail_id);
                        draw_tile_r(dc, &pen, at(*cell), look, hovered, pill(*cell));
                        let cx = x0 + cell[0] + 10.0 + 21.0;
                        let cy = y + cell[1] + cell[3] / 2.0;
                        pen.set(circle_fill(item.active, look, inactive_circle));
                        pen.circle(cx, cy, 21.0);
                        pen.set(circle_glyph(item.active, look));
                        pen.text(
                            item.icon,
                            &fonts.icon_md,
                            rect(cx - 21.0, cy - 21.0, 42.0, 42.0),
                        );
                        let tx = x0 + cell[0] + 60.0;
                        let tw = cell[2] - 66.0;
                        pen.set(look.text);
                        pen.text(
                            &item.title,
                            &fonts.tile_title,
                            rect(tx, cy - 17.0, tw, 18.0),
                        );
                        pen.set(look.secondary);
                        pen.text(
                            &item.subtitle,
                            &fonts.tile_sub,
                            rect(tx, cy + 1.0, tw, 16.0),
                        );
                    }
                    // Now Playing persegi: sampul kiri atas, judul, kontrol di bawah.
                    draw_tile_r(dc, &pen, at(g.media), look, false, None);
                    let mx = x0 + g.media[0] + 16.0;
                    let my = y + g.media[1] + 14.0;
                    pen.set(media.tint.map_or(inactive_circle, |t| (t, 0.85)));
                    dc.FillRoundedRectangle(&rounded(rect(mx, my, 46.0, 46.0), 10.0), &pen.brush);
                    let text_w = g.media[2] - 32.0;
                    if media.title.is_empty() {
                        pen.set(look.text);
                        pen.text(
                            "Not Playing",
                            &fonts.tile_title,
                            rect(mx, my + 54.0, text_w, 18.0),
                        );
                    } else {
                        pen.set(look.text);
                        pen.text(
                            &media.title,
                            &fonts.tile_title,
                            rect(mx, my + 50.0, text_w, 18.0),
                        );
                        pen.set(look.secondary);
                        pen.text(
                            &media.artist,
                            &fonts.tile_sub,
                            rect(mx, my + 67.0, text_w, 16.0),
                        );
                    }
                    let [(rx, ry), (px, py), (nx, ny)] = grid_media_buttons(g.media);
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
                    // Tombol bulat 62.
                    for (cell, tile) in g.circles.iter().zip(circles.iter()) {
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
                    }
                    // Kapsul Focus: bulan + label.
                    let hovered = *focus_id != 0 && c.hover_id == Some(*focus_id);
                    draw_tile_r(dc, &pen, at(g.focus), look, hovered, pill(g.focus));
                    let fy = y + g.focus[1];
                    pen.set(if *focus_active {
                        (Rgb(125, 92, 245), 1.0)
                    } else {
                        look.text
                    });
                    pen.text(
                        "\u{E708}",
                        &fonts.icon_lg,
                        rect(x0 + g.focus[0] + 12.0, fy, 40.0, g.focus[3]),
                    );
                    pen.set(look.text);
                    pen.text(
                        "Focus",
                        &fonts.tile_title,
                        rect(x0 + g.focus[0] + 58.0, fy, g.focus[2] - 64.0, g.focus[3]),
                    );
                }
                Widget::CcEditButton { id, label } => {
                    let cx = x0 + w / 2.0;
                    let hovered = *id != 0 && c.hover_id == Some(*id);
                    let r = rect(cx - 55.0, y, 110.0, CC_EDIT_H);
                    draw_tile_r(dc, &pen, r, look, hovered, Some(CC_EDIT_H / 2.0));
                    pen.set(look.text);
                    pen.text(label, &fonts.tile_center, r);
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
                } => {
                    let left = x0 + spec.margin;
                    let tw = w - 2.0 * spec.margin;
                    pen.set(look.text);
                    pen.text(city, &fonts.title, rect(left, y + 2.0, tw - 32.0, 22.0));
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
                        let peek = rect(x0 + m + 10.0, y + NOTIF_CARD_H - 6.0, tw - 20.0, 13.0);
                        draw_tile_r(dc, &pen, peek, look, false, Some(radius * 0.6));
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
                    // Ikon aplikasi 34 pt (logo dari Windows; tanpa logo: huruf pertama nama aplikasi).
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
                    // Waktu rata kanan di baris judul; jumlah tumpukan ikut di sana.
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
                        pen.circle(cx, cy, 9.0);
                        pen.set(if look.dark {
                            (Rgb(255, 255, 255), 0.18)
                        } else {
                            (Rgb(0, 0, 0), 0.14)
                        });
                        pen.ring(cx, cy, 9.0, 0.75);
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
                Widget::NcFooter { gear_id } => {
                    let r = rect(
                        x0 + (w - NC_GEAR) / 2.0,
                        y + (h - NC_GEAR) / 2.0,
                        NC_GEAR,
                        NC_GEAR,
                    );
                    draw_tile_r(
                        dc,
                        &pen,
                        r,
                        look,
                        c.hover_id == Some(*gear_id),
                        Some(NC_GEAR / 2.0),
                    );
                    pen.set(look.text);
                    pen.text(
                        "\u{E713}",
                        &fonts.icon_sm,
                        rect(r.left, r.top + 5.0, NC_GEAR, NC_GEAR - 6.0),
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
                    pen.set((Rgb(255, 69, 58), 1.0));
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
        }

        dc.PopAxisAlignedClip();

        if floating {
            return Ok(());
        }
        if look.glass != GlassMaterial::Classic {
            // Tahoe / Golden Gate: tepi kaca "regular" (garis gelap tipis + kilau spekular).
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

/// Lingkaran tombol: Sequoia aktif = biru aksen + simbol putih; Tahoe/Golden Gate aktif = putih 97%
/// + simbol biru; tidak aktif = lingkaran redup + simbol warna teks.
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

/// Slider per tema: Sequoia = kapsul tebal (tinggi = diameter kenop) dengan isi putih
/// dan kenop putih di ujung isi; Tahoe/Golden Gate = garis tipis 4 pt, isi putih, tanpa kenop.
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
        // Tahoe (Liquid): kenop kapsul putih 20x16 berbayang yang selalu tampak, sehingga nilai
        // tetap terbaca walau trilho terang dan isi putih nyaris sewarna (mode terang).
        // Golden Gate (Frosted): kenop hanya tampil saat disorot; sorotan belum ada.
        let knob = look.glass == GlassMaterial::Liquid;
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
    // Isi sampai kenop: kenop menutup ujung isi (pada 0 kenop duduk di ujung kiri).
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
    pen.set((Rgb(255, 255, 255), 1.0));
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

/// `draw_tile` dengan radius tetap (lingkaran, kapsul penuh); None = radius modul tema.
unsafe fn draw_tile_r(
    dc: &ID2D1DeviceContext,
    pen: &Pen<'_>,
    r: D2D_RECT_F,
    look: &PanelLook,
    hovered: bool,
    radius: Option<f32>,
) {
    let glass = TILE_GLASS.with(|t| {
        t.borrow_mut().as_mut().map(|g| {
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            let radius = radius.unwrap_or_else(|| tile_radius(w, h, g.golden));
            g.pieces.push([r.left, r.top, w, h, radius]);
            (radius, g.dark, g.scale, g.notif)
        })
    });
    if let Some((radius, dark, scale, notif)) = glass {
        // Modul kaca "clear": sedikit tint abu-abu (31-33%) agar teks putih terbaca, kilau tipis,
        // lalu benang tepi putih; kilau sudut hanya menyala saat disorot.
        let rr = rounded(r, radius);
        // Kartu Pusat Notifikasi: gelap (0.10,0.10,0.11) 40%, terang (0.98,0.98,0.99) 56%.
        pen.set(match (notif, dark) {
            (true, true) => (Rgb(26, 26, 28), 0.48),
            (true, false) => (Rgb(250, 250, 252), 0.64),
            (false, true) => (Rgb(74, 74, 77), 0.31),
            (false, false) => (Rgb(69, 69, 71), 0.33),
        });
        dc.FillRoundedRectangle(&rr, &pen.brush);
        pen.set((Rgb(255, 255, 255), if dark { 0.03 } else { 0.06 }));
        dc.FillRoundedRectangle(&rr, &pen.brush);
        if hovered {
            pen.set(look.hover);
            dc.FillRoundedRectangle(&rr, &pen.brush);
        }
        let _ = super::draw::draw_glass_rim(
            dc,
            r,
            radius,
            scale,
            dark,
            1.0,
            true,
            if hovered { 1.0 } else { 0.0 },
        );
        return;
    }
    let fill = if hovered {
        look.hover
    } else if look.dark && NOTIF_PANEL.with(|n| n.get()) {
        // Kartu Pusat Notifikasi Sequoia gelap: (0.13, 0.13, 0.14) 68%.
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
    pen.set(fill);
    dc.FillRoundedRectangle(&rr, &pen.brush);
    pen.set(border);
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
    // Label dua kata ("Stage Manager", "Screen Mirroring") dipecah dua baris seperti macOS,
    // bukan dipotong "Stage Ma…". Tiap baris di rect sendiri: DirectWrite membuang baris yang
    // tidak muat penuh di satu rect.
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

/// Pecah label ubin kecil pada spasi pertama bila lebih dari satu kata.
fn two_line_label(label: &str) -> std::borrow::Cow<'_, str> {
    match label.split_once(' ') {
        Some((a, b)) if label.chars().count() > 9 => format!("{a}\n{b}").into(),
        _ => label.into(),
    }
}

/// Radius kartu notifikasi per tema: Sequoia 17, Tahoe 22, Golden Gate 18.
fn notif_radius(look: &PanelLook) -> f32 {
    match look.glass {
        GlassMaterial::Classic => 17.0,
        GlassMaterial::Liquid => 22.0,
        GlassMaterial::Frosted => 18.0,
    }
}

/// Pusat tombol tutup kartu notifikasi relatif terhadap baris (x dari tepi kiri panel).
fn notif_close_center(margin: f32) -> (f32, f32) {
    (margin + 4.0, 4.0)
}

/// Gambar ikon PBGRA ke `dst` (bitmap dibuat per gambar; panel hanya digambar ulang saat berubah).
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
    let bitmap = dc.CreateBitmap(
        size,
        Some(icon.pixels.as_ptr().cast()),
        icon.size * 4,
        &props,
    )?;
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
    fn small_tile_labels_wrap_on_two_lines() {
        assert_eq!(super::two_line_label("Stage Manager"), "Stage\nManager");
        assert_eq!(
            super::two_line_label("Screen Mirroring"),
            "Screen\nMirroring"
        );
        assert_eq!(super::two_line_label("AirDrop"), "AirDrop");
    }

    #[test]
    fn cc_grid_fits_and_does_not_overlap() {
        let g = grid_cells(10.0);
        let mut all: Vec<[f32; 4]> = g.caps.to_vec();
        all.push(g.media);
        all.extend(g.circles);
        all.push(g.focus);
        for c in &all {
            assert!(c[0] >= 10.0 && c[0] + c[2] <= 300.0 + 1e-3, "{c:?}");
            assert!(c[1] >= 0.0 && c[1] + c[3] <= CC_GRID_H + 1e-3, "{c:?}");
        }
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                let apart = a[0] + a[2] <= b[0]
                    || b[0] + b[2] <= a[0]
                    || a[1] + a[3] <= b[1]
                    || b[1] + b[3] <= a[1];
                assert!(apart, "{a:?} {b:?}");
            }
        }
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
                        },
                        CcConnRow {
                            circle_id: 3,
                            detail_id: 4,
                            icon: "",
                            title: "Bluetooth".into(),
                            subtitle: "On".into(),
                            active: true,
                        },
                        CcConnRow {
                            circle_id: 5,
                            detail_id: 6,
                            icon: "",
                            title: "AirDrop".into(),
                            subtitle: "Nearby".into(),
                            active: false,
                        },
                    ]),
                    focus_id: 7,
                    focus_label: "Focus".into(),
                    focus_sub: String::new(),
                    focus_active: false,
                    left_small: CcSmallTile {
                        id: 8,
                        icon: "",
                        label: "Stage".into(),
                        active: false,
                    },
                    right_small: CcSmallTile {
                        id: 9,
                        icon: "",
                        label: "Mirror".into(),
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
                },
                Widget::CcMediaTile {
                    title: "Song".into(),
                    artist: "Artist".into(),
                    playing: true,
                    play_id: 16,
                    next_id: 17,
                    tint: None,
                },
                Widget::CcBottomRow {
                    edit_id: 18,
                    shot_id: 19,
                },
            ],
            enter_id: None,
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
}
