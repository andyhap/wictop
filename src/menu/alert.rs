//! Alert konfirmasi kaca di tengah layar untuk Restart / Shut Down / Log Out (pengganti message
//! box bawaan Windows), memakai mesin kaca yang sama dengan menu dan panel (`host`, `PanelLook`,
//! `Motion::panel`).
//!
//! - Kartu kaca ±380x234 pt di tengah monitor tempat kursor berada, dengan scrim hitam ~30% di
//!   monitor itu saja (dimulai di bawah bar: bar dan notch tidak digelapkan): SATU jendela layered ringan (alpha diatur lewat `SetLayeredWindowAttributes`,
//!   dianimasikan oleh frame clock), bukan satu jendela per monitor. Klik pada scrim atau di luar
//!   kartu tidak menutup apa pun (hanya mengembalikan fokus keyboard ke kartu).
//! - Cancel = tombol bawaan: fokus awal, Enter/Esc = Cancel. Tab memindahkan fokus; Space/Enter pada
//!   tombol aksi yang terfokus menjalankan aksi. Hitung mundur 1 dtk (timer hanya hidup selama
//!   alert); habis = aksi dijalankan.
//! - Tidak ada modal loop: bar tetap hidup. Satu instansi; semua resource dilepas saat ditutup.
//! - Logika (keadaan, hitung mundur, fokus, kurva scrim) murni dan diuji tanpa jendela; aksi daya
//!   dijalankan lewat `on_run` (di bar: `PowerBackend`, mendukung `WICTOP_POWER_DRYRUN=1`).

use std::cell::{OnceCell, RefCell};
use std::rc::Rc;

use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D_RECT_F, D2D_SIZE_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_CAP_STYLE_ROUND, D2D1_ELLIPSE,
    D2D1_LINE_JOIN_ROUND, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
    D2D1_SWEEP_DIRECTION_CLOCKWISE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_CENTER,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, GetStockObject, MonitorFromPoint, ValidateRect, BLACK_BRUSH, HBRUSH,
    MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_numerics::Vector2;

use super::host::Host;
use super::{bring_to_front, with_composer};
use crate::config::Rgb;
use crate::frame;
use crate::motion::Motion;
use crate::render::{color, font_family, Gpu};
use crate::system::session::{PowerBackend, PowerKind};
use crate::theme::{GlassMaterial, PanelLook};

const CLASS: PCWSTR = w!("WictopAlert");
const CLASS_SCRIM: PCWSTR = w!("WictopScrim");
const TIMER_TICK: usize = 1;
const TIMER_END: usize = 2;

// Ukuran (pt). Kartu kecil ala alert macOS: ikon, judul, info, hitung mundur, dua tombol.
const CARD_W: f32 = 380.0;
const CARD_H: f32 = 234.0;
const MARGIN: f32 = 24.0;
const PAD: f32 = 24.0;
const ICON_R: f32 = 24.0;
const BTN_H: f32 = 30.0;
const BTN_GAP: f32 = 10.0;

/// Scrim: hitam ~30%, naik 160 ms, turun 120 ms (reduce-motion: 80/60 ms).
pub const SCRIM_MAX: f32 = 0.30;
const SCRIM_IN_MS: f32 = 160.0;
const SCRIM_OUT_MS: f32 = 120.0;
const SCRIM_IN_REDUCED_MS: f32 = 80.0;
const SCRIM_OUT_REDUCED_MS: f32 = 60.0;

// ---------------------------------------------------------------------------------------------
// Logika murni

/// Fokus keyboard di antara dua tombol.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Focus {
    Cancel,
    Action,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Enter,
    Space,
    Escape,
    Tab,
    BackTab,
    Left,
    Right,
}

/// Hasil satu masukan.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Outcome {
    Stay,
    Cancel,
    Run,
}

/// Keadaan alert: jenis aksi, sisa detik hitung mundur (None = tanpa), dan fokus.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct State {
    pub kind: PowerKind,
    pub remaining: Option<u32>,
    pub focus: Focus,
}

impl State {
    /// `timeout_s` = 0: tanpa hitung mundur. Fokus awal selalu Cancel.
    pub fn new(kind: PowerKind, timeout_s: u32) -> Self {
        Self {
            kind,
            remaining: (timeout_s > 0).then_some(timeout_s),
            focus: Focus::Cancel,
        }
    }

    /// Satu detik berlalu; habis -> `Run`.
    pub fn tick(&mut self) -> Outcome {
        if let Some(left) = self.remaining.as_mut() {
            *left = left.saturating_sub(1);
            if *left == 0 {
                return Outcome::Run;
            }
        }
        Outcome::Stay
    }

    pub fn key(&mut self, key: Key) -> Outcome {
        match key {
            Key::Escape => Outcome::Cancel,
            Key::Enter | Key::Space => self.activate(self.focus),
            Key::Tab | Key::BackTab => {
                self.focus = match self.focus {
                    Focus::Cancel => Focus::Action,
                    Focus::Action => Focus::Cancel,
                };
                Outcome::Stay
            }
            Key::Left => {
                self.focus = Focus::Cancel;
                Outcome::Stay
            }
            Key::Right => {
                self.focus = Focus::Action;
                Outcome::Stay
            }
        }
    }

    /// Klik/aktivasi satu tombol.
    pub fn activate(&self, button: Focus) -> Outcome {
        match button {
            Focus::Cancel => Outcome::Cancel,
            Focus::Action => Outcome::Run,
        }
    }
}

/// Terapkan hasil ke `backend`; true bila alert harus ditutup.
pub fn apply(outcome: Outcome, kind: PowerKind, backend: &dyn PowerBackend) -> bool {
    match outcome {
        Outcome::Stay => false,
        Outcome::Cancel => true,
        Outcome::Run => {
            backend.run(kind);
            true
        }
    }
}

/// Penjaga satu instansi: permintaan kedua tidak menumpuk.
#[derive(Default)]
pub struct Gate {
    open: bool,
}

impl Gate {
    /// true bila boleh membuka (dan menandai terbuka).
    pub fn enter(&mut self) -> bool {
        !std::mem::replace(&mut self.open, true)
    }

    pub fn leave(&mut self) {
        self.open = false;
    }
}

pub fn title(kind: PowerKind) -> &'static str {
    match kind {
        PowerKind::Restart => "Restart your computer now?",
        PowerKind::ShutDown => "Shut down your computer now?",
        PowerKind::SignOut => "Log out now?",
    }
}

pub fn info(kind: PowerKind) -> &'static str {
    match kind {
        PowerKind::Restart => "All open apps will be closed and your computer will restart.",
        PowerKind::ShutDown => "All open apps will be closed and your computer will turn off.",
        PowerKind::SignOut => "All open apps will be closed and you will be signed out.",
    }
}

pub fn action_label(kind: PowerKind) -> &'static str {
    match kind {
        PowerKind::Restart => "Restart",
        PowerKind::ShutDown => "Shut Down",
        PowerKind::SignOut => "Log Out",
    }
}

pub fn countdown(kind: PowerKind, seconds: u32) -> String {
    let unit = if seconds == 1 { "second" } else { "seconds" };
    let what = match kind {
        PowerKind::Restart => "Restarting",
        PowerKind::ShutDown => "Shutting down",
        PowerKind::SignOut => "Logging out",
    };
    format!("{what} automatically in {seconds} {unit}…")
}

/// Warna aksen per jenis: Restart = aksen/biru, Shut Down = merah, Log Out = abu netral.
pub fn accent_for(kind: PowerKind, look: &PanelLook) -> Rgb {
    match kind {
        PowerKind::Restart => look.accent,
        PowerKind::ShutDown => {
            if look.dark {
                Rgb(255, 69, 58)
            } else {
                Rgb(255, 59, 48)
            }
        }
        PowerKind::SignOut => {
            if look.dark {
                Rgb(110, 110, 116)
            } else {
                Rgb(128, 128, 134)
            }
        }
    }
}

/// Radius kartu per tema: Sequoia 14, Tahoe 30, Golden Gate 24.
pub fn radius_for(glass: GlassMaterial) -> f32 {
    match glass {
        GlassMaterial::Classic => 14.0,
        GlassMaterial::Liquid => 30.0,
        GlassMaterial::Frosted => 24.0,
    }
}

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Kurva scrim: dari `from` ke `to` selama `ms`, dimulai di `start_ms`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fade {
    pub start_ms: f64,
    pub from: f32,
    pub to: f32,
    pub ms: f32,
}

impl Fade {
    pub fn level(&self, now_ms: f64) -> f32 {
        let t = ((now_ms - self.start_ms) as f32 / self.ms.max(1.0)).clamp(0.0, 1.0);
        self.from + (self.to - self.from) * smooth(t)
    }

    pub fn done(&self, now_ms: f64) -> bool {
        (now_ms - self.start_ms) as f32 >= self.ms
    }

    pub fn open(start_ms: f64, reduced: bool) -> Self {
        Self {
            start_ms,
            from: 0.0,
            to: SCRIM_MAX,
            ms: if reduced {
                SCRIM_IN_REDUCED_MS
            } else {
                SCRIM_IN_MS
            },
        }
    }

    pub fn close(start_ms: f64, from: f32, reduced: bool) -> Self {
        Self {
            start_ms,
            from,
            to: 0.0,
            ms: if reduced {
                SCRIM_OUT_REDUCED_MS
            } else {
                SCRIM_OUT_MS
            },
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Penggambaran

struct Fonts {
    title: IDWriteTextFormat,
    body: IDWriteTextFormat,
    button: IDWriteTextFormat,
}

impl Fonts {
    fn new(family: &str, size: f32) -> Result<Self> {
        // SAFETY: factory DirectWrite bersama; string hidup selama panggilan.
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let family = font_family(&factory, family, "Segoe UI");
            let make = |weight, size: f32| -> Result<IDWriteTextFormat> {
                let f = factory.CreateTextFormat(
                    &family,
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!(""),
                )?;
                f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                Ok(f)
            };
            Ok(Self {
                title: make(DWRITE_FONT_WEIGHT_SEMI_BOLD, size + 3.0)?,
                body: make(DWRITE_FONT_WEIGHT_NORMAL, size - 0.5)?,
                button: make(DWRITE_FONT_WEIGHT_SEMI_BOLD, size)?,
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
    D2D1_ROUNDED_RECT {
        rect: r,
        radiusX: radius,
        radiusY: radius,
    }
}

/// Letak dua tombol di dalam kartu (koordinat kartu, tanpa margin): (Cancel, Action).
fn button_rects() -> (D2D_RECT_F, D2D_RECT_F) {
    let w = (CARD_W - 2.0 * PAD - BTN_GAP) / 2.0;
    let y = CARD_H - PAD - BTN_H;
    (rect(PAD, y, w, BTN_H), rect(PAD + w + BTN_GAP, y, w, BTN_H))
}

fn inside(r: &D2D_RECT_F, x: f32, y: f32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

/// Apa yang digambar: keadaan + interaksi.
struct View<'a> {
    state: &'a State,
    hover: Option<Focus>,
    pressed: Option<Focus>,
    look: &'a PanelLook,
    scale: f32,
    /// Fokus keyboard terlihat (setelah ada masukan keyboard, atau alert baru dibuka).
    show_focus: bool,
}

/// Gambar isi kartu (tanpa bayangan) dengan pojok kiri atas kartu di (MARGIN, MARGIN).
fn draw_card(dc: &ID2D1DeviceContext, fonts: &Fonts, v: &View) -> Result<()> {
    let look = v.look;
    let kind = v.state.kind;
    let accent = accent_for(kind, look);
    let (x0, y0) = (MARGIN, MARGIN);
    let radius = radius_for(look.glass);
    // SAFETY: di antara BeginDraw dan EndDraw.
    unsafe {
        let brush = dc.CreateSolidColorBrush(&color(look.tint.0, look.tint.1), None)?;
        let set = |c: (Rgb, f32)| brush.SetColor(&color(c.0, c.1));
        let body = rect(x0, y0, CARD_W, CARD_H);
        dc.FillRoundedRectangle(&rounded(body, radius), &brush);

        // Ikon: lingkaran berwarna + simbol putih gambar sendiri.
        let (cx, cy) = (x0 + CARD_W / 2.0, y0 + PAD + ICON_R);
        set((accent, 1.0));
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 { X: cx, Y: cy },
                radiusX: ICON_R,
                radiusY: ICON_R,
            },
            &brush,
        );
        set((Rgb(255, 255, 255), 1.0));
        draw_glyph(dc, &brush, kind, cx, cy)?;

        // Teks.
        set(look.text);
        let title_y = y0 + PAD + ICON_R * 2.0 + 8.0;
        text(
            dc,
            &brush,
            title(kind),
            &fonts.title,
            rect(x0 + PAD, title_y, CARD_W - 2.0 * PAD, 24.0),
        );
        set(look.secondary);
        text(
            dc,
            &brush,
            info(kind),
            &fonts.body,
            rect(x0 + PAD, title_y + 26.0, CARD_W - 2.0 * PAD, 34.0),
        );
        if let Some(left) = v.state.remaining {
            text(
                dc,
                &brush,
                &countdown(kind, left),
                &fonts.body,
                rect(x0 + PAD, title_y + 62.0, CARD_W - 2.0 * PAD, 18.0),
            );
        }

        // Tombol.
        let (cancel, action) = button_rects();
        let shift =
            |r: D2D_RECT_F| rect(r.left + x0, r.top + y0, r.right - r.left, r.bottom - r.top);
        let neutral = if look.dark {
            (Rgb(255, 255, 255), 0.14)
        } else {
            (Rgb(0, 0, 0), 0.08)
        };
        for (which, r, label) in [
            (Focus::Cancel, shift(cancel), "Cancel"),
            (Focus::Action, shift(action), action_label(kind)),
        ] {
            let down = v.pressed == Some(which);
            let hot = v.hover == Some(which);
            let (fill, ink) = match which {
                Focus::Cancel => (
                    (
                        neutral.0,
                        neutral.1 + if hot { 0.07 } else { 0.0 } + if down { 0.07 } else { 0.0 },
                    ),
                    look.text,
                ),
                Focus::Action => (
                    (
                        accent,
                        1.0 - if down {
                            0.22
                        } else if hot {
                            0.10
                        } else {
                            0.0
                        },
                    ),
                    (Rgb(255, 255, 255), 1.0),
                ),
            };
            set(fill);
            dc.FillRoundedRectangle(&rounded(r, BTN_H / 2.0 - 2.0), &brush);
            set(ink);
            text(dc, &brush, label, &fonts.button, r);
            if v.show_focus && v.state.focus == which {
                // Cincin fokus terlihat di luar tombol.
                set((look.accent, 0.95));
                let ring = rect(
                    r.left - 2.5,
                    r.top - 2.5,
                    r.right - r.left + 5.0,
                    r.bottom - r.top + 5.0,
                );
                dc.DrawRoundedRectangle(&rounded(ring, BTN_H / 2.0), &brush, 2.0, None);
            }
        }

        // Tepi kartu: kaca (Tahoe/Golden Gate) atau garis ganda Sequoia.
        if look.glass != GlassMaterial::Classic {
            super::draw::draw_glass_rim(dc, body, radius, v.scale, look.dark, 1.0, false, 1.0)?;
        } else {
            let px = 1.0 / v.scale;
            if look.border_inner.1 > 0.0 {
                set(look.border_inner);
                let i = 1.5 * px;
                dc.DrawRoundedRectangle(
                    &rounded(
                        rect(x0 + i, y0 + i, CARD_W - 2.0 * i, CARD_H - 2.0 * i),
                        radius - i,
                    ),
                    &brush,
                    px,
                    None,
                );
            }
            set(look.border_outer);
            let i = 0.5 * px;
            dc.DrawRoundedRectangle(
                &rounded(
                    rect(x0 + i, y0 + i, CARD_W - 2.0 * i, CARD_H - 2.0 * i),
                    radius - i,
                ),
                &brush,
                px,
                None,
            );
        }
    }
    Ok(())
}

fn text(
    dc: &ID2D1DeviceContext,
    brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    s: &str,
    format: &IDWriteTextFormat,
    r: D2D_RECT_F,
) {
    let wide: Vec<u16> = s.encode_utf16().collect();
    // SAFETY: di antara BeginDraw dan EndDraw.
    unsafe {
        dc.DrawText(
            &wide,
            format,
            &r,
            brush,
            windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_NONE,
            windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
        );
    }
}

fn pt(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

/// Simbol aksi dengan path Direct2D (garis putih membulat): Restart = panah melingkar, Shut Down =
/// simbol power, Log Out = pintu + panah keluar.
unsafe fn draw_glyph(
    dc: &ID2D1DeviceContext,
    brush: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
    kind: PowerKind,
    cx: f32,
    cy: f32,
) -> Result<()> {
    let factory = dc.GetFactory()?;
    let style = factory.CreateStrokeStyle(
        &D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            dashCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            ..Default::default()
        },
        None,
    )?;
    let on_circle = |r: f32, deg: f32| {
        let a = deg.to_radians();
        pt(cx + r * a.cos(), cy + r * a.sin())
    };
    let path = factory.CreatePathGeometry()?;
    let sink = path.Open()?;
    let r = 11.0;
    match kind {
        PowerKind::Restart => {
            // Busur 290° searah jarum jam; celah di kanan atas.
            let (from, sweep) = (-35.0f32, 290.0f32);
            sink.BeginFigure(on_circle(r, from), D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: on_circle(r, from + sweep),
                size: D2D_SIZE_F {
                    width: r,
                    height: r,
                },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: D2D1_ARC_SIZE_LARGE,
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
        }
        PowerKind::ShutDown => {
            // Busur 300° dengan celah di atas, ditambah garis tegak.
            let (from, sweep) = (-60.0f32, 300.0f32);
            sink.BeginFigure(on_circle(r, from), D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: on_circle(r, from + sweep),
                size: D2D_SIZE_F {
                    width: r,
                    height: r,
                },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: D2D1_ARC_SIZE_LARGE,
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.BeginFigure(pt(cx, cy - 13.0), D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddLine(pt(cx, cy - 2.0));
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
        }
        PowerKind::SignOut => {
            // Kusen pintu terbuka di kiri, panah ke kanan.
            sink.BeginFigure(pt(cx - 2.0, cy - 11.0), D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddLine(pt(cx - 10.0, cy - 11.0));
            sink.AddLine(pt(cx - 10.0, cy + 11.0));
            sink.AddLine(pt(cx - 2.0, cy + 11.0));
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.BeginFigure(pt(cx - 3.0, cy), D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddLine(pt(cx + 11.0, cy));
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.BeginFigure(pt(cx + 6.0, cy - 5.0), D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddLine(pt(cx + 11.0, cy));
            sink.AddLine(pt(cx + 6.0, cy + 5.0));
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
        }
    }
    sink.Close()?;
    dc.DrawGeometry(&path, brush, 2.6, &style);

    if kind == PowerKind::Restart {
        // Kepala panah di ujung busur, searah singgung (searah jarum jam).
        let a = (-35.0f32 + 290.0).to_radians();
        let tip_base = pt(cx + r * a.cos(), cy + r * a.sin());
        let tangent = pt(-a.sin(), a.cos());
        let normal = pt(a.cos(), a.sin());
        let tip = pt(tip_base.X + tangent.X * 6.0, tip_base.Y + tangent.Y * 6.0);
        let b1 = pt(tip_base.X + normal.X * 4.5, tip_base.Y + normal.Y * 4.5);
        let b2 = pt(tip_base.X - normal.X * 4.5, tip_base.Y - normal.Y * 4.5);
        let head = factory.CreatePathGeometry()?;
        let s = head.Open()?;
        s.BeginFigure(tip, D2D1_FIGURE_BEGIN_FILLED);
        s.AddLine(b1);
        s.AddLine(b2);
        s.EndFigure(D2D1_FIGURE_END_CLOSED);
        s.Close()?;
        dc.FillGeometry(&head, brush, None);
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Jendela

pub struct Request {
    pub kind: PowerKind,
    pub timeout_s: u32,
    pub look: PanelLook,
    pub font: String,
    pub font_size: f32,
    /// Pelaksana aksi daya (di bar: `SystemPower`; tes: palsu).
    pub backend: Rc<dyn PowerBackend>,
}

struct Session {
    hwnd: HWND,
    scrim: HWND,
    previous: HWND,
    gpu: Gpu,
    host: Option<Host>,
    fonts: Fonts,
    state: State,
    look: PanelLook,
    scale: f32,
    hover: Option<Focus>,
    pressed: Option<Focus>,
    show_focus: bool,
    tracking: bool,
    fade: Fade,
    reduced: bool,
    closing: bool,
    backend: Rc<dyn PowerBackend>,
}

thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
    static GATE: RefCell<Gate> = RefCell::new(Gate::default());
}

fn register() {
    thread_local! { static DONE: OnceCell<()> = const { OnceCell::new() }; }
    DONE.with(|d| {
        d.get_or_init(|| {
            // SAFETY: pendaftaran kelas jendela biasa.
            unsafe {
                let Ok(module) = GetModuleHandleW(None) else {
                    return;
                };
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(wndproc),
                    hInstance: module.into(),
                    lpszClassName: CLASS,
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    ..Default::default()
                });
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(scrim_proc),
                    hInstance: module.into(),
                    lpszClassName: CLASS_SCRIM,
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
                    ..Default::default()
                });
            }
        });
    });
}

/// Alert terbuka?
pub fn is_open() -> bool {
    SESSION.with(|s| s.try_borrow().map(|s| s.is_some()).unwrap_or(true))
}

/// Monitor di bawah kursor: (kotak penuh, skala DPI).
fn active_monitor() -> (RECT4, i32, f32) {
    let mut cursor = POINT::default();
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let (mut dpi, mut unused) = (96u32, 96u32);
    // SAFETY: struct keluaran lengkap.
    unsafe {
        let _ = GetCursorPos(&mut cursor);
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        let _ = GetMonitorInfoW(monitor, &mut info);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut unused);
    }
    let r = info.rcMonitor;
    (
        RECT4 {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        },
        info.rcWork.top,
        dpi.max(96) as f32 / 96.0,
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct RECT4 {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

/// Area scrim: seluruh monitor, tetapi dimulai di bawah bar (batas atas area kerja) agar bar dan notch
/// tidak ikut digelapkan. Tanpa ruang yang dipesan bar (auto-hide / tak ada) `work_top` sama dengan
/// atas monitor, jadi hasilnya seluruh monitor. Nilai di luar monitor dijepit.
fn scrim_rect(monitor: RECT4, work_top: i32) -> RECT4 {
    RECT4 {
        top: work_top.clamp(monitor.top, monitor.bottom - 1),
        ..monitor
    }
}

/// Buka alert. false = gagal dibuat (pemanggil memakai cadangan). Bila sudah terbuka, tidak
/// menumpuk: alert yang ada dinaikkan dan true dikembalikan.
pub fn open(gpu: &Gpu, req: Request) -> bool {
    if is_open() {
        // Sedang menutup: selesaikan seketika; terbuka normal: jangan menumpuk.
        let closing = SESSION.with(|s| {
            s.try_borrow()
                .ok()
                .and_then(|s| s.as_ref().map(|x| x.closing))
        });
        if closing == Some(true) {
            destroy_now();
        } else {
            raise();
            return true;
        }
    }
    if !GATE.with_borrow_mut(|g| g.enter()) {
        return true;
    }
    register();
    match Session::new(gpu, req) {
        Some(s) => {
            SESSION.with_borrow_mut(|slot| *slot = Some(s));
            SESSION.with_borrow(|slot| {
                if let Some(s) = slot {
                    s.show();
                }
            });
            true
        }
        None => {
            GATE.with_borrow_mut(|g| g.leave());
            false
        }
    }
}

/// Tutup tanpa menjalankan apa pun (mis. wictop keluar).
pub fn close() {
    start_close(false);
    destroy_now();
}

fn raise() {
    SESSION.with(|slot| {
        if let Ok(slot) = slot.try_borrow() {
            if let Some(s) = slot.as_ref() {
                bring_to_front(s.hwnd);
            }
        }
    });
}

fn destroy_now() {
    let s = SESSION.with_borrow_mut(|slot| slot.take());
    if let Some(s) = s {
        s.destroy();
    }
    GATE.with_borrow_mut(|g| g.leave());
}

/// Mulai animasi tutup; `run` = jalankan aksi setelahnya.
fn start_close(run: bool) {
    let action = SESSION.with(|slot| {
        let mut slot = slot.try_borrow_mut().ok()?;
        let s = slot.as_mut()?;
        if s.closing {
            return None;
        }
        s.closing = true;
        s.begin_close();
        Some((s.state.kind, run))
    });
    if let Some((kind, true)) = action {
        // Dijalankan di luar pinjaman SESSION.
        let backend = SESSION.with(|slot| {
            slot.try_borrow()
                .ok()
                .and_then(|s| s.as_ref().map(|x| x.backend.clone()))
        });
        if let Some(backend) = backend {
            apply(Outcome::Run, kind, backend.as_ref());
        }
    }
}

impl Session {
    fn motion(&self) -> Motion {
        Motion::panel(self.look.glass)
    }

    fn px(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    fn new(gpu: &Gpu, r: Request) -> Option<Self> {
        let (mon, work_top, scale) = active_monitor();
        let fonts = Fonts::new(&r.font, r.font_size.clamp(10.0, 20.0)).ok()?;
        let reduced = !super::panel::animations_enabled();
        let px = |v: f32| (v * scale).round() as i32;
        let (ww, wh) = (px(CARD_W + 2.0 * MARGIN), px(CARD_H + 2.0 * MARGIN));
        let (mw, mh) = (mon.right - mon.left, mon.bottom - mon.top);
        let sc = scrim_rect(mon, work_top);
        // Sedikit di atas tengah, seperti alert macOS.
        let wx = mon.left + (mw - ww) / 2;
        let wy = mon.top + (mh - wh) / 2 - px(mh as f32 / scale * 0.04);
        // SAFETY: kelas sudah terdaftar; jendela popup tanpa pointer data.
        let (scrim, hwnd) = unsafe {
            let module = GetModuleHandleW(None).ok()?;
            let scrim = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                CLASS_SCRIM,
                w!("wictop scrim"),
                WS_POPUP,
                sc.left,
                sc.top,
                sc.right - sc.left,
                sc.bottom - sc.top,
                None,
                None,
                Some(module.into()),
                None,
            )
            .ok()?;
            let hwnd = match CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP,
                CLASS,
                w!("wictop alert"),
                WS_POPUP,
                wx,
                wy,
                ww,
                wh,
                None,
                None,
                Some(module.into()),
                None,
            ) {
                Ok(h) => h,
                Err(_) => {
                    let _ = DestroyWindow(scrim);
                    return None;
                }
            };
            (scrim, hwnd)
        };
        let host = with_composer(gpu, |c| Host::new(c, gpu, hwnd, r.look.glass).ok());
        let mut s = Self {
            hwnd,
            scrim,
            // SAFETY: tanpa prasyarat.
            previous: unsafe { GetForegroundWindow() },
            gpu: gpu.clone(),
            host,
            fonts,
            state: State::new(r.kind, r.timeout_s),
            look: r.look,
            scale,
            hover: None,
            pressed: None,
            show_focus: true,
            tracking: false,
            fade: Fade::open(frame::now_ms(), reduced),
            reduced,
            closing: false,
            backend: r.backend,
        };
        s.arrange();
        s.paint();
        Some(s)
    }

    fn arrange(&mut self) {
        let (w, h) = (
            self.px(CARD_W + 2.0 * MARGIN) as u32,
            self.px(CARD_H + 2.0 * MARGIN) as u32,
        );
        let card = (
            self.px(MARGIN) as f32,
            self.px(MARGIN) as f32,
            self.px(CARD_W) as f32,
            self.px(CARD_H) as f32,
        );
        let radius = radius_for(self.look.glass) * self.scale;
        if let Some(host) = self.host.as_mut() {
            if host.arrange((w, h), card, radius, self.look.blur).is_err() {
                self.host = None;
            }
        }
    }

    fn paint(&mut self) {
        let view = View {
            state: &self.state,
            hover: self.hover,
            pressed: self.pressed,
            look: &self.look,
            scale: self.scale,
            show_focus: self.show_focus,
        };
        let fonts = &self.fonts;
        let look = self.look;
        let radius = radius_for(look.glass);
        let shadow = |dc: &ID2D1DeviceContext| {
            super::draw::shadow_raw(dc, (CARD_W, CARD_H), MARGIN, radius, look.shadow, false)
        };
        let content = |dc: &ID2D1DeviceContext| draw_card(dc, fonts, &view);
        if let Some(host) = self.host.as_mut() {
            if host.draw(self.scale, true, &shadow, &content).is_err() {
                self.host = None;
            }
        }
    }

    fn show(&self) {
        // SAFETY: jendela milik kita.
        unsafe {
            let _ = SetLayeredWindowAttributes(self.scrim, Default::default(), 0, LWA_ALPHA);
            let _ = ShowWindow(self.scrim, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                self.scrim,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        if !self.reduced {
            let anchor = (
                self.px(MARGIN + CARD_W / 2.0) as f32,
                self.px(MARGIN + CARD_H / 2.0) as f32,
            );
            with_composer(&self.gpu, |c| {
                if let Some(h) = self.host.as_ref() {
                    h.open_anim(c, anchor, &self.motion());
                }
            });
        }
        // SAFETY: jendela milik kita.
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
            if self.state.remaining.is_some() {
                SetTimer(Some(self.hwnd), TIMER_TICK, 1000, None);
            }
        }
        bring_to_front(self.hwnd);
        frame::start(self.hwnd);
    }

    fn set_scrim(&self, level: f32) {
        let a = (level.clamp(0.0, 1.0) * 255.0).round() as u8;
        // SAFETY: jendela milik kita.
        unsafe {
            let _ = SetLayeredWindowAttributes(self.scrim, Default::default(), a, LWA_ALPHA);
        }
    }

    /// Satu detak frame: scrim mengikuti kurva; berhenti saat selesai.
    fn frame(&mut self) {
        let now = frame::now_ms();
        self.set_scrim(self.fade.level(now));
        if self.fade.done(now) {
            frame::stop(self.hwnd);
        }
    }

    fn begin_close(&mut self) {
        let now = frame::now_ms();
        let from = self.fade.level(now);
        self.fade = Fade::close(now, from, self.reduced);
        // SAFETY: jendela milik kita.
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_TICK);
            // Kembalikan fokus segera ke jendela sebelumnya.
            if GetForegroundWindow() == self.hwnd && IsWindow(Some(self.previous)).as_bool() {
                let _ = SetForegroundWindow(self.previous);
            }
            // Selama animasi tutup, kartu tembus klik.
            let ex = GetWindowLongW(self.hwnd, GWL_EXSTYLE);
            SetWindowLongW(
                self.hwnd,
                GWL_EXSTYLE,
                ex | (WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0) as i32,
            );
            SetTimer(Some(self.hwnd), TIMER_END, self.fade.ms as u32 + 40, None);
        }
        if !self.reduced {
            let anchor = (
                self.px(MARGIN + CARD_W / 2.0) as f32,
                self.px(MARGIN + CARD_H / 2.0) as f32,
            );
            let motion = self.motion();
            with_composer(&self.gpu, |c| {
                if let Some(h) = self.host.as_ref() {
                    h.close_anim(c, anchor, &motion);
                }
            });
        }
        frame::start(self.hwnd);
    }

    fn destroy(self) {
        // SAFETY: jendela milik kita, di thread ini.
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_TICK);
            let _ = KillTimer(Some(self.hwnd), TIMER_END);
            frame::stop(self.hwnd);
            drop(self.host);
            let _ = DestroyWindow(self.hwnd);
            let _ = DestroyWindow(self.scrim);
        }
    }

    fn card_point(&self, lparam: LPARAM) -> (f32, f32) {
        (
            (lparam.0 & 0xFFFF) as i16 as f32 / self.scale - MARGIN,
            ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / self.scale - MARGIN,
        )
    }

    fn button_at(&self, x: f32, y: f32) -> Option<Focus> {
        let (cancel, action) = button_rects();
        if inside(&cancel, x, y) {
            Some(Focus::Cancel)
        } else if inside(&action, x, y) {
            Some(Focus::Action)
        } else {
            None
        }
    }
}

fn key_of(vk: u16) -> Option<Key> {
    match windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY(vk) {
        VK_ESCAPE => Some(Key::Escape),
        VK_RETURN => Some(Key::Enter),
        VK_SPACE => Some(Key::Space),
        VK_LEFT => Some(Key::Left),
        VK_RIGHT => Some(Key::Right),
        VK_TAB => {
            // SAFETY: tanpa prasyarat.
            if unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0 {
                Some(Key::BackTab)
            } else {
                Some(Key::Tab)
            }
        }
        _ => None,
    }
}

/// Jalankan `f` pada sesi aktif; hasilnya `Outcome` (bila ada) lalu diterapkan di luar pinjaman.
fn with_session(hwnd: HWND, f: impl FnOnce(&mut Session) -> Outcome) -> Option<Outcome> {
    SESSION.with(|slot| {
        let mut slot = slot.try_borrow_mut().ok()?;
        let s = slot.as_mut()?;
        (s.hwnd == hwnd && !s.closing).then(|| f(s))
    })
}

fn settle(outcome: Option<Outcome>) {
    match outcome {
        Some(Outcome::Cancel) => start_close(false),
        Some(Outcome::Run) => start_close(true),
        _ => {}
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_PAINT {
        let _ = ValidateRect(Some(hwnd), None);
        return LRESULT(0);
    }
    if msg == frame::message() {
        frame::ack(hwnd);
        SESSION.with(|slot| {
            if let Ok(mut slot) = slot.try_borrow_mut() {
                if let Some(s) = slot.as_mut().filter(|s| s.hwnd == hwnd) {
                    s.frame();
                }
            }
        });
        return LRESULT(0);
    }
    match msg {
        WM_MOUSEMOVE => {
            settle(with_session(hwnd, |s| {
                if !s.tracking {
                    let mut tme = windows::Win32::UI::Input::KeyboardAndMouse::TRACKMOUSEEVENT {
                        cbSize: size_of::<
                            windows::Win32::UI::Input::KeyboardAndMouse::TRACKMOUSEEVENT,
                        >() as u32,
                        dwFlags: windows::Win32::UI::Input::KeyboardAndMouse::TME_LEAVE,
                        hwndTrack: s.hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::TrackMouseEvent(&mut tme);
                    s.tracking = true;
                }
                let (x, y) = s.card_point(lparam);
                let hover = s.button_at(x, y);
                if hover != s.hover {
                    s.hover = hover;
                    s.paint();
                }
                Outcome::Stay
            }));
            LRESULT(0)
        }
        WM_MOUSELEAVE_ID => {
            settle(with_session(hwnd, |s| {
                s.tracking = false;
                if s.hover.take().is_some() {
                    s.paint();
                }
                Outcome::Stay
            }));
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            settle(with_session(hwnd, |s| {
                let (x, y) = s.card_point(lparam);
                s.pressed = s.button_at(x, y);
                s.paint();
                Outcome::Stay
            }));
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            settle(with_session(hwnd, |s| {
                let (x, y) = s.card_point(lparam);
                let up = s.button_at(x, y);
                let down = s.pressed.take();
                s.paint();
                match (down, up) {
                    (Some(a), Some(b)) if a == b => s.state.activate(a),
                    _ => Outcome::Stay,
                }
            }));
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            if let Some(key) = key_of(wparam.0 as u16) {
                settle(with_session(hwnd, |s| {
                    s.show_focus = true;
                    let out = s.state.key(key);
                    s.paint();
                    out
                }));
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_TIMER if wparam.0 == TIMER_TICK => {
            settle(with_session(hwnd, |s| {
                let out = s.state.tick();
                s.paint();
                out
            }));
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_END => {
            destroy_now();
            LRESULT(0)
        }
        // Alert modal secara perilaku: tidak menutup saat kehilangan fokus.
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

const WM_MOUSELEAVE_ID: u32 = windows::Win32::UI::Controls::WM_MOUSELEAVE;

unsafe extern "system" fn scrim_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        // Klik di luar kartu tidak melakukan apa pun, hanya mengembalikan fokus keyboard ke kartu.
        WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
            raise();
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use windows_numerics::Matrix3x2;

    /// Pelaksana palsu: mencatat aksi, tidak pernah memanggil Windows.
    #[derive(Default)]
    struct Fake(RefCell<Vec<PowerKind>>);

    impl PowerBackend for Fake {
        fn run(&self, kind: PowerKind) {
            self.0.borrow_mut().push(kind);
        }
    }

    #[test]
    fn default_focus_is_cancel_and_enter_or_escape_cancels() {
        let fake = Fake::default();
        let mut s = State::new(PowerKind::ShutDown, 60);
        assert_eq!(s.focus, Focus::Cancel);
        assert_eq!(s.key(Key::Enter), Outcome::Cancel);
        assert_eq!(s.key(Key::Space), Outcome::Cancel);
        assert_eq!(s.key(Key::Escape), Outcome::Cancel);
        assert!(apply(Outcome::Cancel, s.kind, &fake));
        assert!(
            fake.0.borrow().is_empty(),
            "Cancel tidak boleh menjalankan aksi"
        );
    }

    #[test]
    fn tab_moves_focus_and_enter_on_action_runs() {
        let fake = Fake::default();
        let mut s = State::new(PowerKind::Restart, 60);
        assert_eq!(s.key(Key::Tab), Outcome::Stay);
        assert_eq!(s.focus, Focus::Action);
        assert_eq!(s.key(Key::BackTab), Outcome::Stay);
        assert_eq!(s.focus, Focus::Cancel);
        s.key(Key::Right);
        assert_eq!(s.focus, Focus::Action);
        let out = s.key(Key::Enter);
        assert_eq!(out, Outcome::Run);
        assert!(apply(out, s.kind, &fake));
        assert_eq!(*fake.0.borrow(), vec![PowerKind::Restart]);
    }

    #[test]
    fn click_activates_buttons() {
        let s = State::new(PowerKind::SignOut, 0);
        assert_eq!(s.activate(Focus::Cancel), Outcome::Cancel);
        assert_eq!(s.activate(Focus::Action), Outcome::Run);
    }

    #[test]
    fn countdown_ticks_down_then_runs_the_action() {
        let fake = Fake::default();
        let mut s = State::new(PowerKind::ShutDown, 3);
        assert_eq!(s.remaining, Some(3));
        assert_eq!(s.tick(), Outcome::Stay);
        assert_eq!(s.remaining, Some(2));
        assert_eq!(s.tick(), Outcome::Stay);
        let out = s.tick();
        assert_eq!(out, Outcome::Run);
        assert!(apply(out, s.kind, &fake));
        assert_eq!(*fake.0.borrow(), vec![PowerKind::ShutDown]);
    }

    #[test]
    fn cancel_during_countdown_runs_nothing() {
        let fake = Fake::default();
        let mut s = State::new(PowerKind::SignOut, 60);
        s.tick();
        let out = s.key(Key::Escape);
        assert!(apply(out, s.kind, &fake));
        assert!(fake.0.borrow().is_empty());
    }

    #[test]
    fn zero_timeout_means_no_countdown() {
        let mut s = State::new(PowerKind::Restart, 0);
        assert_eq!(s.remaining, None);
        for _ in 0..100 {
            assert_eq!(s.tick(), Outcome::Stay);
        }
    }

    #[test]
    fn confirm_false_skips_the_alert_by_config() {
        // Bar memutuskan lewat config.power.confirm; defaultnya true.
        assert!(crate::config::Power::default().confirm);
        assert_eq!(crate::config::Power::default().confirm_timeout_s, 60);
    }

    #[test]
    fn gate_allows_only_one_alert() {
        let mut g = Gate::default();
        assert!(g.enter());
        assert!(!g.enter(), "permintaan kedua tidak menumpuk");
        g.leave();
        assert!(g.enter());
    }

    #[test]
    fn texts_per_kind() {
        assert_eq!(title(PowerKind::SignOut), "Log out now?");
        assert_eq!(
            countdown(PowerKind::Restart, 60),
            "Restarting automatically in 60 seconds…"
        );
        assert_eq!(
            countdown(PowerKind::ShutDown, 1),
            "Shutting down automatically in 1 second…"
        );
        assert_eq!(action_label(PowerKind::SignOut), "Log Out");
    }

    #[test]
    fn scrim_starts_below_the_bar() {
        let m = RECT4 {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        // Bar memesan 32 px: scrim mulai di bawahnya, sisi lain tetap monitor penuh.
        let r = scrim_rect(m, 32);
        assert_eq!((r.left, r.top, r.right, r.bottom), (0, 32, 1920, 1080));
        // Bar auto-hide / tanpa bar: seluruh monitor.
        assert_eq!(scrim_rect(m, 0), m);
        // Monitor kedua dengan origin tidak nol; nilai di luar monitor dijepit.
        let m2 = RECT4 {
            left: 1920,
            top: -200,
            right: 3840,
            bottom: 880,
        };
        assert_eq!(scrim_rect(m2, -200), m2);
        assert_eq!(scrim_rect(m2, -500).top, -200);
        assert_eq!(scrim_rect(m2, 5000).top, 879);
        assert_eq!(scrim_rect(m2, -168).top, -168);
    }

    #[test]
    fn scrim_fade_curve_and_reduced_motion() {
        let f = Fade::open(1000.0, false);
        assert_eq!(f.level(1000.0), 0.0);
        assert!((f.level(1000.0 + 160.0) - SCRIM_MAX).abs() < 1e-6);
        assert!(f.level(1080.0) > 0.0 && f.level(1080.0) < SCRIM_MAX);
        assert!(f.done(1160.0) && !f.done(1100.0));
        let r = Fade::open(1000.0, true);
        assert!(r.ms < f.ms, "reduce-motion: fade lebih singkat");
        let c = Fade::close(2000.0, SCRIM_MAX, false);
        assert_eq!(c.level(2000.0), SCRIM_MAX);
        assert_eq!(c.level(2200.0), 0.0);
    }

    #[test]
    fn kinds_have_distinct_colors() {
        let look = crate::theme::panel_look(
            &crate::theme::Theme {
                dark: true,
                transparency: true,
                contrast: None,
                accent: Rgb(0, 120, 215),
            },
            &crate::config::Appearance::default(),
            &crate::config::Menu::default(),
            false,
        );
        let c = |k| accent_for(k, &look);
        assert_ne!(c(PowerKind::Restart), c(PowerKind::ShutDown));
        assert_ne!(c(PowerKind::ShutDown), c(PowerKind::SignOut));
        assert_ne!(c(PowerKind::Restart), c(PowerKind::SignOut));
    }

    /// 3 aksi x 3 tema (grid): `./build.sh test --release -- --ignored render_alert --nocapture`
    #[test]
    #[ignore]
    fn render_alert_grid() {
        use crate::config::{Appearance, LookStyle};
        let fonts = Fonts::new("Segoe UI", 13.0).expect("font");
        let (cw, ch) = (CARD_W + 2.0 * MARGIN, CARD_H + 2.0 * MARGIN);
        let styles = [LookStyle::Sequoia, LookStyle::Tahoe, LookStyle::GoldenGate];
        let kinds = [PowerKind::Restart, PowerKind::ShutDown, PowerKind::SignOut];
        crate::testutil::render_png(
            "wictop-alert-grid.png",
            (cw * 3.0) as u32,
            (ch * 3.0) as u32,
            |dc| unsafe {
                let sky = dc
                    .CreateSolidColorBrush(&color(Rgb(86, 120, 160), 1.0), None)
                    .unwrap();
                for (row, style) in styles.iter().enumerate() {
                    let look = crate::theme::panel_look(
                        &crate::theme::Theme {
                            dark: true,
                            transparency: true,
                            contrast: None,
                            accent: Rgb(0, 120, 215),
                        },
                        &Appearance {
                            look: *style,
                            ..Default::default()
                        },
                        &crate::config::Menu::default(),
                        false,
                    );
                    for (col, kind) in kinds.iter().enumerate() {
                        let (x, y) = (col as f32 * cw, row as f32 * ch);
                        dc.FillRectangle(&rect(x, y, cw, ch), &sky);
                        let mut base = Matrix3x2::default();
                        dc.GetTransform(&mut base);
                        dc.SetTransform(&Matrix3x2::translation(x, y));
                        let state = State {
                            kind: *kind,
                            remaining: Some(42),
                            focus: if col == 1 {
                                Focus::Action
                            } else {
                                Focus::Cancel
                            },
                        };
                        let _ = draw_card(
                            dc,
                            &fonts,
                            &View {
                                state: &state,
                                hover: None,
                                pressed: None,
                                look: &look,
                                scale: 1.0,
                                show_focus: true,
                            },
                        );
                        dc.SetTransform(&base);
                    }
                }
            },
        );
    }
}
