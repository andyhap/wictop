//! Widget panel status yang bisa dipakai ulang (Baterai, Suara, dan panel berikutnya: Wi-Fi,
//! Bluetooth, Pusat Kontrol): tata letak murni, hit test, dan gambar Direct2D.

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
use crate::ui_util::{rect, rounded_clamped as rounded};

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
/// Kisi Pusat Kontrol Tahoe/Golden Gate: 2 kolom 138, baris 62, jarak 14.
pub const CC_GRID_COL: f32 = 138.0;
pub const CC_GRID_ROW: f32 = 62.0;
pub const CC_GRID_GAP: f32 = 14.0;
/// Tinggi kisi menurut ada/tidaknya Now Playing (4 baris, atau 3 baris tanpa Now Playing).
pub fn grid_height(media: bool) -> f32 {
    let rows = if media { 4.0 } else { 3.0 };
    rows * CC_GRID_ROW + (rows - 1.0) * CC_GRID_GAP
}
pub const CC_LIST_ROW_H: f32 = 46.0;
pub const CC_EDIT_HEADER_H: f32 = 34.0;
pub const CC_EDIT_H: f32 = 22.0;
/// Lebar tombol "Edit Controls", "Windows Controls", dan jarak di antaranya.
const CC_EDIT_W: f32 = 110.0;
const CC_SIDE_W: f32 = 134.0;
const CC_EDIT_GAP: f32 = 8.0;

/// Rentang x (kiri, kanan; relatif ke tepi kiri panel) tombol utama dan tombol sampingan; grup
/// keduanya terpusat di panel berlebar `width`. Tanpa tombol samping, tombol utama saja di tengah.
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
/// Kartu notifikasi (nilai Sequoia): tinggi minimum 55, ikon 34 di x 13, teks di x 57,
/// padding atas 11, baris judul 17, baris isi 16.
pub const NOTIF_CARD_H: f32 = 55.0;
const NOTIF_ICON: f32 = 34.0;
const NOTIF_ICON_X: f32 = 13.0;
const NOTIF_TEXT_X: f32 = NOTIF_ICON_X + NOTIF_ICON + 10.0;
const NOTIF_PAD_V: f32 = 11.0;
const NOTIF_PAD_R: f32 = 14.0;
/// Tiap lapis tumpukan menjorok sejauh ini di bawah kartu depan (pt).
const PEEK_STEP: f32 = 5.0;
/// Widget kecil Notification Center: persegi 164, jarak 16.
pub const NC_WIDGETS_H: f32 = 164.0;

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

/// Padding kiri/kanan kapsul "Clear" di sekitar teks.
const NC_CLEAR_PAD: f32 = 14.0;

thread_local! {
    /// Lebar teks "Clear" terukur (DirectWrite) dari gambar terakhir; hit test memakainya.
    static CLEAR_TEXT_W: std::cell::RefCell<Option<(String, f32)>> = const { std::cell::RefCell::new(None) };
}

/// Lebar kapsul: lebar teks sebenarnya + padding. Sebelum teks pernah diukur (belum ada gambar),
/// perkiraan per huruf.
fn nc_clear_width(label: &str) -> f32 {
    let text = CLEAR_TEXT_W.with(|c| match &*c.borrow() {
        Some((l, w)) if l == label => Some(*w),
        _ => None,
    });
    (text.unwrap_or(label.chars().count() as f32 * 6.4) + 2.0 * NC_CLEAR_PAD).max(56.0)
}

/// Ukur lebar satu baris teks dengan `format` (DirectWrite, pembulatan ke atas).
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
/// Kolom teks 30 pt + jarak 6.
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
/// Perkiraan karakter per baris paragraf (kartu ±300 pt) dan tinggi satu baris.
const PARA_CHARS: usize = 40;
const PARA_LINE_H: f32 = 15.0;

/// Jumlah baris bila `text` dibungkus per kata dengan lebar `max` karakter (minimal 1).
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

/// Lebar dengan spasi akhir, tanpa pembulatan (posisi caret/seleksi).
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

/// Rentang X (kartu) bagian dalam kolom teks dan tombol mata.
fn field_box(spec: &PanelSpec) -> (f32, f32) {
    (spec.margin, spec.width - spec.margin)
}

/// Lebar teks (piksel logis) sampai indeks `i` pada kolom `id` — untuk klik mouse memilih caret.
pub fn field_caret_at(id: u32, masked: bool, x_in_text: f32, fonts: &PanelFonts) -> usize {
    super::textedit::with(id, |t| {
        let n = t.len();
        // SAFETY: DirectWrite dipakai di thread UI.
        super::textedit::caret_at(n, x_in_text, |i| unsafe {
            measure_caret(&fonts.row, &t.display_prefix(i, masked))
        })
    })
}
/// Tinggi baris (dan kapsul + 1 pt jarak atas/bawah) tombol Clear.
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
    /// Warna lingkaran saat aktif (mis. ungu Focus); None = warna aksen.
    pub tint: Option<Rgb>,
}

/// Tanda di ujung kanan baris daftar Pusat Kontrol.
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

/// Piksel sampul album (BGRA premultiplied, persegi) milik pill, dibagi tanpa salinan. Dua nilai
/// dianggap sama bila Arc-nya sama (tanpa membandingkan isi tiap pembaruan spec).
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
    /// Sisi persegi bila panjang buffer cocok (sisi x sisi x 4), selain itu None.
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
    /// Brush bitmap sampul terakhir: dibuat sekali per lagu pada perangkat host menu, dipakai ulang tiap frame.
    static ART_CACHE: RefCell<Option<ArtCache>> = const { RefCell::new(None) };
}

/// Isi `r` (sudut membulat `radius`) dengan sampul; false bila tak bisa (pemanggil menggambar placeholder).
///
/// # Safety
/// Dipanggil di antara BeginDraw dan EndDraw pada `dc`.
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
    pub art: Option<ArtPixels>,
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
        /// Mode sunting: != 0 = badge "−" (hapus) dan kartu bergaris putus; header = pilih ulang.
        remove_id: u32,
    },
    /// Ubin Now Playing Pusat Kontrol (art 44x44, judul/artis, play/pause, next).
    CcMediaTile {
        title: String,
        artist: String,
        playing: bool,
        play_id: u32,
        next_id: u32,
        tint: Option<Rgb>,
        art: Option<ArtPixels>,
    },
    /// Baris bawah Pusat Kontrol: tombol edit 40x40 + tombol Screenshot.
    CcBottomRow { edit_id: u32, shot_id: u32 },
    /// Kisi Pusat Kontrol Tahoe/Golden Gate: kapsul Wi-Fi / Bluetooth / AirDrop di kiri, Now Playing
    /// persegi di kanan atas, dua tombol bulat di baris 3 kanan dan baris 4 kiri, kapsul Focus.
    CcGrid {
        /// Tiga kapsul kiri lalu kapsul keempat (slot Focus).
        caps: Box<[CcConnRow; 4]>,
        /// None = tanpa Now Playing (kisi 3 baris).
        media: Option<CcMedia>,
        circles: Box<[CcSmallTile; 4]>,
        /// Mode sunting: tiap slot bergaris putus; `media_remove` != 0 = badge "−" di Now Playing.
        edit: bool,
        media_remove: u32,
    },
    /// Kepala halaman sunting/pilih: judul kiri, tombol teks opsional (Reset) dan tombol utama (OK).
    CcEditHeader {
        title: String,
        ok_label: String,
        ok_id: u32,
        side_label: String,
        side_id: u32,
    },
    /// Baris daftar kontrol (daftar pilih dan "All Controls"): ikon, nama, keterangan, tanda.
    CcListRow {
        id: u32,
        icon: &'static str,
        name: String,
        desc: String,
        mark: ListMark,
    },
    /// Tombol kapsul kecil di tengah ("Edit Controls").
    /// `side_id != 0`: tombol kedua di sebelahnya ("Windows Controls"); grup keduanya terpusat.
    CcEditButton {
        id: u32,
        label: String,
        side_id: u32,
        side_label: String,
    },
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
        /// != 0: nama kota (dengan ikon pin) bisa diklik untuk mengganti lokasi.
        loc_id: u32,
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
    /// Catatan satu baris rata tengah (mis. "3 more notifications").
    Note { text: String },
    /// Baris jaringan Wi-Fi (tinggi 32): lingkaran dengan bar sinyal 1-4, nama, gembok/ceklis di
    /// kanan; `busy` = "Connecting…" dengan spinner; `forget_id` != 0 = tombol "lupakan" saat di-hover.
    WifiRow {
        id: u32,
        label: String,
        bars: u8,
        locked: bool,
        connected: bool,
        busy: bool,
        forget_id: u32,
    },
    /// Baris perangkat Bluetooth (tinggi 40): lingkaran ikon, nama, dan status di bawahnya;
    /// `busy` = spinner + "Connecting…"; `forget_id` != 0 = tombol "lupakan" saat di-hover.
    DeviceRow {
        id: u32,
        label: String,
        icon: &'static str,
        status: String,
        active: bool,
        busy: bool,
        forget_id: u32,
    },
    /// Kode besar rata tengah (PIN 6 digit pairing).
    BigCode { text: String },
    /// Kolom teks satu baris (isi di `textedit::with(id)`); `masked` = bullet; `eye_id` != 0 = tombol mata.
    TextField {
        id: u32,
        placeholder: String,
        masked: bool,
        eye_id: u32,
    },
    /// Dua tombol sejajar: Cancel (kiri) dan tombol utama (kanan).
    ButtonPair {
        cancel_id: u32,
        ok_id: u32,
        ok_label: String,
        ok_enabled: bool,
    },
    /// Paragraf yang dibungkus (pesan galat atau keterangan panjang).
    Paragraph { text: String, error: bool },
    /// Judul besar panel (`large`) atau kepala bagian semibold dengan titik aksen kecil di kiri.
    Heading {
        label: String,
        accent: Option<Rgb>,
        large: bool,
    },
    /// Dua angka besar berdampingan, masing-masing (nilai, label kecil di bawahnya).
    StatPair {
        left: (String, String),
        right: (String, String),
    },
    /// Label di kiri, nilai di kanan; kontras teks penuh (bukan abu-abu pudar).
    KeyValue { label: String, value: String },
    /// Label + teks kanan + kapsul progres `fraction` (0..1). `warn` = warna naik kuning/merah
    /// pada >= 75% / >= 90% (untuk "terpakai"); tanpa `warn` selalu warna aksen.
    Meter {
        label: String,
        right: String,
        fraction: f32,
        warn: bool,
    },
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
    /// Petunjuk animasi isi (layar/mode dan getar); bawaan = tanpa animasi layar.
    pub anim: SpecAnim,
}

/// Petunjuk animasi dari pemilik spec ke penggambar panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpecAnim {
    /// Nomor layar (mode) bila panel ikut animasi pergantian layar; lebih besar = lebih dalam.
    pub screen: Option<u8>,
    /// Penghitung getar: naik = kolom teks bergetar sekali (password salah).
    pub shake: u32,
    /// Esc tanpa kolom berfokus mengirim `Event::Cancel` (mundur satu langkah) alih-alih menutup.
    pub esc_cancel: bool,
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
    /// Tiga kapsul kiri lalu kapsul keempat (slot Focus).
    pub caps: [[f32; 4]; 4],
    pub media: Option<[f32; 4]>,
    pub circles: [[f32; 4]; 4],
}

/// Dengan Now Playing: media kanan atas (2 baris), bulat 0/1 kanan baris 3, bulat 2/3 kiri baris 4,
/// kapsul keempat kanan baris 4. Tanpa Now Playing: kolom kanan = kapsul keempat, lalu dua pasang bulat.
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
                // Mode sunting: badge "−" di kiri atas menghapus, bagian lain memilih ulang.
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
    subtitle_center: IDWriteTextFormat,
    para: IDWriteTextFormat,
    code: IDWriteTextFormat,
    header: IDWriteTextFormat,
    tile_title: IDWriteTextFormat,
    tile_sub: IDWriteTextFormat,
    tile_center: IDWriteTextFormat,
    tile_center_bold: IDWriteTextFormat,
    /// Tombol kapsul (OK): semibold rata tengah.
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

/// Teks sekunder yang tetap terbaca di atas kaca blur (lebih kontras daripada `look.secondary`).
fn soft_text(look: &PanelLook) -> (Rgb, f32) {
    (look.text.0, look.text.1 * 0.74)
}

/// Warna isi kapsul progres: aksen; dengan `warn` kuning mulai 75% dan merah mulai 90%.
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

    /// Teks di tengah `pill` (rect kapsul/tombol apa adanya): `format` harus rata tengah; rata tengah
    /// vertikal datang dari paragraf DirectWrite, jadi tanpa offset manual.
    fn centered(&self, s: &str, format: &IDWriteTextFormat, pill: D2D_RECT_F) {
        self.text(s, format, pill);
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

/// Ada spinner "Connecting…" yang perlu frame clock.
pub fn spins(spec: &PanelSpec) -> bool {
    spec.widgets.iter().any(|w| {
        matches!(
            w,
            Widget::WifiRow { busy: true, .. } | Widget::DeviceRow { busy: true, .. }
        )
    })
}

/// Arah navigasi keyboard di daftar/grid pemilih.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavDir {
    Up,
    Down,
    Left,
    Right,
}

/// Item yang bisa dinavigasi dengan keyboard (baris `CcListRow`): (indeks widget, id), berurutan.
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

/// Indeks item berikutnya di grid `cols` kolom berisi `count` item (urutan baris demi baris).
/// Tidak membungkus: di tepi tetap di tempat. Tanpa seleksi (`None`): Bawah/Kanan memilih yang
/// pertama, Atas/Kiri yang terakhir. Panah ke samping tidak berlaku di daftar satu kolom.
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

/// Id kolom teks di panel, berurutan.
pub fn fields(spec: &PanelSpec) -> Vec<u32> {
    spec.widgets
        .iter()
        .filter_map(|w| match w {
            Widget::TextField { id, .. } => Some(*id),
            _ => None,
        })
        .collect()
}

/// (masked, eye_id) kolom `id`.
pub fn field_info(spec: &PanelSpec, id: u32) -> Option<bool> {
    spec.widgets.iter().find_map(|w| match w {
        Widget::TextField {
            id: fid, masked, ..
        } if *fid == id => Some(*masked),
        _ => None,
    })
}

/// Pangkal kolom teks: (kiri teks, lebar terlihat) dalam koordinat kartu untuk baris `row`.
pub fn field_text_origin(spec: &PanelSpec) -> (f32, f32) {
    let (l, r) = field_box(spec);
    let eye = spec
        .widgets
        .iter()
        .any(|w| matches!(w, Widget::TextField { eye_id, .. } if *eye_id != 0));
    (l + 9.0, (r - l) - 18.0 - if eye { 22.0 } else { 0.0 })
}

/// Panel Pusat Notifikasi (kartu atau widget kalender/jam): satu-satunya yang isinya dianimasikan.
pub fn animates(spec: &PanelSpec) -> bool {
    spec.widgets
        .iter()
        .any(|w| matches!(w, Widget::NotifCard { .. } | Widget::NcWidgets { .. }))
}

/// Halaman utama Pusat Kontrol (kisi/ubin/slider): ubinnya muncul berurutan saat panel dibuka.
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

/// Jumlah sel animasi di `CcGrid`: 4 kapsul (0..4), Now Playing (4), 4 tombol bulat (5..9).
pub const GRID_SLOTS: usize = 9;

/// Jadwal masuk berurutan: satu `RowAnim` per widget (kisi tidak digerakkan sebagai satu baris) dan
/// per sel kisi, diurut dari atas ke bawah lalu kiri ke kanan menurut letak sel di layar.
pub fn stagger_plan(spec: &PanelSpec) -> (Vec<RowAnim>, Vec<RowAnim>) {
    // Unit: (indeks widget, atas, kiri, slot sel); slot `usize::MAX` = seluruh widget.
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

/// Isi spec yang berubah dianimasikan (Pusat Notifikasi atau panel dengan layar bernomor).
pub fn animates_content(spec: &PanelSpec) -> bool {
    animates(spec) || spec.anim.screen.is_some()
}

/// Baris yang sudah ada tetapi baru menjadi tersambung: ceklisnya muncul dengan skala.
pub fn pop_state(w: &Widget) -> bool {
    matches!(
        w,
        Widget::WifiRow {
            connected: true,
            ..
        }
    )
}

/// Awal vertikal baris yang masuk bila bukan naik 8 pt (pesan galat turun dari atas).
pub fn enter_dy(w: &Widget) -> Option<f32> {
    matches!(w, Widget::Paragraph { error: true, .. }).then_some(-super::anim::ERROR_DROP)
}

/// Skala awal baris yang masuk (kode PIN besar).
pub fn enter_scale(w: &Widget) -> Option<f32> {
    matches!(w, Widget::BigCode { .. }).then_some(super::anim::CODE_FROM)
}

/// Kunci identitas baris untuk mencocokkan baris lama dan baru saat spec berubah (isi seperti waktu
/// relatif dan ikon tidak ikut, jadi baris yang sama tetap dikenali).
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
        // Menurut nama saja (bukan id/posisi) agar baris yang pindah bagian atau urutan bergeser.
        Widget::WifiRow { label, .. } | Widget::DeviceRow { label, .. } => {
            ("dev", label).hash(&mut h)
        }
        other => std::mem::discriminant(other).hash(&mut h),
    }
    h.finish()
}

/// Baris yang sedang keluar (sudah tak ada di spec): digambar di posisi lamanya dengan `fx`.
pub struct Leaving<'a> {
    pub widget: &'a Widget,
    pub rows: (f32, f32),
    pub fx: RowFx,
}

/// Baris yang sedang ditekan (umpan balik tekan): `id` = id elemen yang kena (tombol x, dll).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Press {
    pub row: usize,
    pub id: Option<u32>,
    pub amount: f32,
}

pub struct PanelCard<'a> {
    /// Efek animasi per baris (sejajar `spec.widgets`); kosong = diam.
    pub fx: &'a [RowFx],
    /// Efek animasi per sel kisi Pusat Kontrol (`GRID_SLOTS`); kosong = diam.
    pub cells: &'a [RowFx],
    pub leaving: &'a [Leaving<'a>],
    pub press: Option<Press>,
    /// Kolom teks yang memegang fokus keyboard dan fase kedip caret (menyala).
    pub focus: Option<u32>,
    pub caret_on: bool,
    /// Cincin fokus kolom teks memudar masuk (0..1).
    pub focus_amt: f32,
    /// Tombol utama yang sedang memudar aktif/nonaktif: (ok_id, jumlah aktif 0..1).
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
    /// (x, y, w, h, radius, opasitas).
    pieces: Vec<[f32; 6]>,
    /// Efek baris yang sedang digambar (dx, dy, opasitas): piece kaca ikut bergeser dan memudar.
    fx: (f32, f32, f32),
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
    /// Skala ceklis tersambung pada baris yang sedang digambar (1 = normal).
    static ROW_POP: std::cell::Cell<f32> = const { std::cell::Cell::new(1.0) };
}

thread_local! {
    /// Seberapa dalam tombol x kartu yang sedang digambar ditekan (0..1).
    static CLOSE_PRESS: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) };
}

/// Lapisan opasitas seragam untuk baris yang memudar (dipasangkan dengan `PopLayer`).
/// Lapisan opasitas hanya bila baris benar-benar transparan.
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

/// Lapisan opasitas yang dibatasi ke `bounds` (ruang gambar saat ini): D2D hanya mengalokasikan dan
/// menggabungkan area itu, bukan seluruh kartu (jauh lebih murah untuk satu ubin kecil).
unsafe fn push_opacity_in(dc: &ID2D1DeviceContext, alpha: f32, bounds: D2D_RECT_F) {
    dc.PushLayer(
        &windows::Win32::Graphics::Direct2D::D2D1_LAYER_PARAMETERS1 {
            contentBounds: bounds,
            geometricMask: std::mem::ManuallyDrop::new(None),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: Matrix3x2::identity(),
            opacity: alpha.clamp(0.0, 1.0),
            opacityBrush: std::mem::ManuallyDrop::new(None),
            layerOptions: windows::Win32::Graphics::Direct2D::D2D1_LAYER_OPTIONS1_NONE,
        },
        None,
    );
}

thread_local! {
    /// Seberapa dalam baris yang sedang digambar ditekan (0..1); menggelapkan ubin kaca.
    static ROW_PRESS: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) };
}

thread_local! {
    /// Panel yang sedang digambar adalah Pusat Notifikasi (untuk tint kartu non-kaca Sequoia).
    static NOTIF_PANEL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Ambil potongan kaca dari gambar terakhir (kosong bila panel tidak dalam mode modul).
pub fn take_pieces() -> Vec<[f32; 6]> {
    TILE_GLASS.with(|t| t.borrow_mut().take().map(|g| g.pieces).unwrap_or_default())
}

/// Radius modul kaca: Tahoe kapsul sampai 24; Golden Gate lebih kecil (14 untuk ubin lebar,
/// 20 untuk ubin tinggi, selain itu kapsul sampai 16).
fn tile_radius(w: f32, h: f32, golden: bool) -> f32 {
    if !golden {
        (h / 2.0).min(24.0)
    } else if w > 200.0 {
        14.0
    } else if h > 100.0 {
        20.0
    } else {
        (h / 2.0).min(16.0)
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

        // Baris spec + baris yang sedang keluar (indeks usize::MAX: tak pernah di-hover/ditekan).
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
                // Baris perangkat/Wi-Fi: skala hanya untuk ceklis (ROW_POP); baris lain: skala baris.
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
                // alpha penuh tidak butuh lapisan offscreen (hasil gambar sama).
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
                    // Kapsul kaca kecil di tengah; teks mengisi seluruh kapsul (rata tengah dua arah).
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
                        // Sorotan header: pil yang seluruhnya berada di dalam sudut membulat tile
                        // (radius tile menentukan inset), tanpa kotak yang menembus sudut.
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
                        // Chevron punya sorotan bulat sendiri.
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
                    // Garis tipis: sampul terang tetap terlihat di ubin terang (Sequoia light).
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
                    // Kapsul: lingkaran 42 di kiri, judul + keterangan lewat satu helper teks.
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
                    // Now Playing persegi: sampul kiri atas, judul, kontrol di bawah.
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
                        // Judul dan artis: dua baris tetap di bawah sampul (tanpa media: satu baris).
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
                    // Tombol bulat 62.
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
                        // Tumpukan: dua lapis sempit di belakang kartu depan, digambar hanya pada
                        // bagian yang menjorok di bawahnya (clip), supaya tepi dan kilau lapisan
                        // tidak tembus di dalam kartu depan yang tembus pandang.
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
                    // Empat bar sinyal; yang melebihi kekuatan sinyal diredupkan.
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
                        // Spinner 8 titik yang berputar (frame clock) + "Connecting…".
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
                        // Gulir bila caret melewati sisi kanan.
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
                    // Aktif/nonaktif memudar (c.btn) alih-alih melompat.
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
    // Kenop di atas aksen terang (aksen Windows) memakai warna teks aksen; selain itu putih seperti semula.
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

/// `draw_tile` dengan radius tetap (lingkaran, kapsul penuh); None = radius modul tema.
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

/// Isi ubin/kartu. `piece` = bagian ubin yang benar-benar tampak (piece kaca hanya sebesar itu);
/// `k` mengalikan opasitas isi dan tepi (lapisan tumpukan makin ke belakang makin pudar).
/// Efek masuk sel kisi ke-`slot` (diam bila tidak ada animasi).
fn cell_fx(c: &PanelCard, slot: usize) -> RowFx {
    c.cells.get(slot).copied().unwrap_or(RowFx::NONE)
}

/// Keadaan gambar sebuah sel yang sedang bergerak (lihat `cell_begin`/`cell_end`).
struct CellFx {
    moved: bool,
    layered: bool,
    base: Matrix3x2,
}

/// Mulai menggambar satu sel kisi dengan efek `fx` (geser, skala, opasitas; kaca ubin ikut). Tanpa
/// efek tidak mengubah apa pun. Selalu dipasangkan dengan `cell_end`.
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
            // Batas sel + 10 pt untuk tepi/kilau: lapisan sekecil ubin, bukan seluruh kartu.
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
            let radius = radius.unwrap_or_else(|| tile_radius(w, h, g.golden));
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
            (radius, g.dark, g.scale, g.notif, g.golden)
        })
    });
    if let Some((radius, dark, scale, notif, golden)) = glass {
        // Tahoe: kaca jernih, tint tipis agar latar terlihat tembus. Golden Gate: kaca susu, tint
        // pekat dan lebih terang, ditambah kerudung putih tipis. Kartu Pusat Notifikasi lebih bening
        // daripada ubin Pusat Kontrol di kedua gaya.
        let rr = rounded(r, radius);
        let base = match (notif, golden, dark) {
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
        let veil = match (golden, dark) {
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
        let rim = if golden {
            super::liquid::Strength::GOLDEN_GATE.rim
        } else {
            super::liquid::Strength::TAHOE.rim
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

/// Tinggi sorotan header slider (pil).
const HEADER_HOVER_H: f32 = 22.0;

/// Radius sudut tile menurut gaya kaca (sama dengan `tile_radius` yang dipakai `draw_tile`).
fn tile_radius_for(look: &PanelLook, w: f32, h: f32) -> f32 {
    match look.glass {
        GlassMaterial::Classic => CC_TILE_RADIUS,
        GlassMaterial::Liquid => tile_radius(w, h, false),
        GlassMaterial::Frosted => tile_radius(w, h, true),
    }
}

/// (inset, radius) sorotan pil setinggi `h` di sudut atas tile berradius `tile_r`: inset terkecil
/// (minimal 4) agar seluruh pil berada di dalam lengkung sudut tile.
pub fn header_hover_shape(tile_r: f32, h: f32) -> (f32, f32) {
    let p = h / 2.0;
    let need = ((tile_r - p).max(0.0)) * (1.0 - std::f32::consts::FRAC_1_SQRT_2);
    (need.max(4.0), p)
}

/// Rentang X tombol kepala sunting: (utama, samping) di dalam kartu; `right` = tepi kanan area isi.
pub fn edit_header_buttons(right: f32, side_label: &str) -> ((f32, f32), (f32, f32)) {
    let ok = (right - 60.0, right);
    let side_w = if side_label.is_empty() { 0.0 } else { 64.0 };
    (ok, (ok.0 - 6.0 - side_w, ok.0 - 6.0))
}

/// Persegi panjang teks judul/keterangan tile yang terpusat vertikal pada `cy`: dua baris rata
/// kiri (judul di atas `cy`, keterangan di bawahnya, simetris), atau satu baris tepat di `cy`.
/// Tinggi tiap rect tetap sehingga tile tidak melompat saat teks berubah.
pub fn tile_text_rects(x: f32, w: f32, cy: f32, two_lines: bool) -> ([f32; 4], Option<[f32; 4]>) {
    if two_lines {
        ([x, cy - 18.0, w, 18.0], Some([x, cy, w, 18.0]))
    } else {
        ([x, cy - 10.0, w, 20.0], None)
    }
}

/// Teks tile terpusat: satu helper untuk semua tile (judul tebal + keterangan redup, elipsis).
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

/// Garis putus halus di tepi slot + ikon tukar kecil (slot yang bisa diganti) dan badge "−".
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

/// Pecah label ubin kecil pada spasi pertama bila lebih dari satu kata.
fn two_line_label(label: &str) -> std::borrow::Cow<'_, str> {
    match label.split_once(' ') {
        Some((a, b)) if label.chars().count() > 9 => format!("{a}\n{b}").into(),
        _ => label.into(),
    }
}

/// Radius kartu notifikasi per tema: Sequoia 17, Tahoe 22, Golden Gate 16.
fn notif_radius(look: &PanelLook) -> f32 {
    match look.glass {
        GlassMaterial::Classic => 17.0,
        GlassMaterial::Liquid => 22.0,
        GlassMaterial::Frosted => 16.0,
    }
}

/// Pusat tombol tutup kartu notifikasi relatif terhadap baris (x dari tepi kiri panel).
fn notif_close_center(margin: f32) -> (f32, f32) {
    (margin + 4.0, 4.0)
}

/// Gambar ikon PBGRA ke `dst` (bitmap dibuat per gambar; panel hanya digambar ulang saat berubah).
/// Cache kecil berurutan (FIFO) dengan batas jumlah; yang tertua dibuang saat penuh.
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

/// Kunci bitmap ikon: pemilik piksel (Arc dipegang agar alamatnya tidak dipakai ulang), ukuran, dan
/// perangkat D2D (bitmap terikat pada perangkat).
type IconKey = (usize, u32, usize);

type IconEntry = (Arc<[u8]>, windows::Win32::Graphics::Direct2D::ID2D1Bitmap1);

thread_local! {
    /// Bitmap ikon notifikasi per perangkat; dibuat sekali, bukan tiap frame tiap kartu.
    static ICON_CACHE: RefCell<Fifo<IconKey, IconEntry>> = const { RefCell::new(Fifo::new(24)) };
}

/// Lepas bitmap ikon (dipanggil saat panel ditutup supaya memori kembali).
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
        // Tanpa tombol samping: tombol utama saja di tengah.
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
        // 3 kolom, 7 item: baris terakhir hanya satu item.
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
        assert_eq!(super::two_line_label("Stage Manager"), "Stage\nManager");
        assert_eq!(
            super::two_line_label("Screen Mirroring"),
            "Screen\nMirroring"
        );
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
                            title: "AirDrop".into(),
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
        // Tombol lupakan di kiri slot gembok; sisanya baris.
        assert_eq!(
            hit(&spec, &l, right - 40.0, 20.0, 0.0),
            Some((0, Hit::Click(400)))
        );
        assert_eq!(hit(&spec, &l, 100.0, 20.0, 0.0), Some((0, Hit::Click(100))));
        // Kolom teks: badan = id kolom, mata = eye id.
        let y = l.rows[1].0 + 15.0;
        assert_eq!(hit(&spec, &l, 100.0, y, 0.0), Some((1, Hit::Click(8))));
        assert_eq!(
            hit(&spec, &l, right - 8.0, y, 0.0),
            Some((1, Hit::Click(9)))
        );
        // Tombol: kiri Cancel, kanan Connect (aktif).
        let y = l.rows[2].0 + 18.0;
        assert_eq!(hit(&spec, &l, 40.0, y, 0.0), Some((2, Hit::Click(10))));
        assert_eq!(hit(&spec, &l, 250.0, y, 0.0), Some((2, Hit::Click(11))));
        assert_eq!(hit(&spec, &l, 40.0, l.rows[2].0 + 1.0, 0.0), None);
        // Paragraf tidak bisa diklik.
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
        // Tanpa tombol lupakan: seluruh baris = klik baris (juga di tepi kanan).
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
        // Baris sibuk tidak menawarkan tombol lupakan.
        let l = layout(&spec);
        let right = spec.width - spec.margin;
        assert_eq!(
            hit(&spec, &l, right - 40.0, 20.0, 0.0),
            Some((0, Hit::Click(100)))
        );
    }

    // ---- Pusat Kontrol Tahoe: geometri sorotan, teks tile, hit mode sunting ----

    /// Titik (x, y) berada di dalam persegi membulat (0,0,w,h) berradius r.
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
            // Sampel tepi pil membulat; semuanya harus di dalam sudut tile.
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
            // Lingkaran chevron di kanan atas juga di dalam.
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
            // Dua baris simetris terhadap cy, berhimpit tanpa tumpang tindih.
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
        // Area slider juga memilih ulang (tidak menggeser nilai).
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
        // Kisi bukan satu baris yang bergerak; tiap sel punya jadwalnya sendiri.
        assert_eq!(rows[0], RowAnim::STILL);
        assert_eq!(cells.len(), GRID_SLOTS);
        let d = |slot: usize| cells[slot].delay;
        // Baris 0: Wi-Fi lalu Now Playing; baris 1: Bluetooth; baris 2: Hotspot lalu bulat kanan;
        // baris 3: bulat kiri, lalu kapsul keempat.
        assert!(d(0) < d(4) && d(4) < d(1) && d(1) < d(2));
        assert!(d(2) < d(5) && d(5) < d(6) && d(6) < d(7));
        assert!(d(7) < d(8) && d(8) < d(3));
        // Edit mode tidak diberi animasi buka berurutan.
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
        // Semua font sekunder dibentuk lewat tokens::secondary/caption (lantai MIN_SECONDARY_PT).
        for font in [0.0_f32, 9.0, 11.0, 13.0, 16.0, 30.0] {
            let base = tokens::body(font);
            assert!(tokens::secondary(base) >= tokens::MIN_SECONDARY_PT);
            assert!(tokens::caption(base) >= tokens::MIN_SECONDARY_PT);
        }
        // Tidak ada pembentukan font sekunder manual di widgets.rs (harus lewat token).
        let src = include_str!("widgets.rs");
        let manual = src
            .lines()
            .filter(|l| l.contains("(base -") && l.contains(".max(") && !l.contains(".filter("))
            .count();
        assert_eq!(manual, 0);
    }
}
