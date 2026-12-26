//! Jendela "About wictop": kartu kecil bergaya Settings (Direct2D, tema terang/gelap, DPI-aware).
//! Dibangun saat dibuka dan dibebaskan penuh saat ditutup: tanpa timer, thread, atau animasi.
//! Jaringan hanya saat tombol "Check for Updates" diklik (thread latar, `update.rs`); tidak
//! memblokir bar (jendela biasa di thread bar).

use std::cell::{OnceCell, RefCell};

use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{HGLOBAL, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1DeviceContext, ID2D1RenderTarget, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, ValidateRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForSystem, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VIRTUAL_KEY, VK_BACK,
    VK_CONTROL, VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config::{Config, Rgb};
use crate::render::{color, font_family, Canvas, Gpu};
use crate::secret::Secret;
use crate::settings::{pal, Pal};
use crate::system::cred;
use crate::theme;
use crate::ui_util::{rect, rounded};
use crate::update::{self, UpdateState};
use crate::update_install;

const CLASS: PCWSTR = w!("WictopAbout");
const MOUSELEAVE: u32 = 0x02A3;
/// Ukuran area klien (piksel logis).
const W: f32 = 380.0;
const H: f32 = 464.0;
const BTN_H: f32 = 32.0;
const BTN_GAP: f32 = 10.0;
const BTN_Y: f32 = 400.0;
const FOOTER_Y: f32 = 366.0;
/// Jumlah baris kartu (Build, Made by, Updates).
const ROWS: usize = 3;
/// Kolom nilai pada baris Updates mulai sedikit setelah label.
const FIELD_X: f32 = MARGIN + 14.0 + TILE + 10.0 + 80.0;
/// Kotak ikon berwarna di awal tiap baris kartu.
const TILE: f32 = 24.0;
/// Titik penutup tampil paling banyak sebanyak ini di kolom token (sisanya terpotong dari kiri).
const SHOWN_DOTS: usize = 26;
const ICON_PT: f32 = 72.0;
const CARD_Y: f32 = 236.0;
const ROW_H: f32 = 40.0;
use crate::tokens::{CARD_R, CTRL_R};
const MARGIN: f32 = 24.0;

// ---------- teks (murni) ----------

/// Semua string yang tampil, dibentuk dari data build.
#[derive(Clone, Debug, PartialEq)]
pub struct Texts {
    pub version: String,
    pub description: &'static str,
    pub build: String,
    pub author: &'static str,
    pub footer: &'static str,
}

pub fn version_text(v: &str) -> String {
    format!("Version {v}")
}

/// "abc1234 · 2026-12-23"; sebagian bila hanya satu yang ada; "Built with Rust" bila tak ada.
pub fn build_text(git: Option<&str>, date: Option<&str>) -> String {
    fn clean(s: Option<&str>) -> Option<&str> {
        s.map(str::trim).filter(|s| !s.is_empty())
    }
    match (clean(git), clean(date)) {
        (Some(g), Some(d)) => format!("{g} · {d}"),
        (Some(g), None) => g.to_string(),
        (None, Some(d)) => format!("Built {d}"),
        (None, None) => "Built with Rust".to_string(),
    }
}

impl Texts {
    pub fn new(version: &str, git: Option<&str>, date: Option<&str>) -> Self {
        Self {
            version: version_text(version),
            description: "A light menu bar and island pill for Windows 11.",
            build: build_text(git, date),
            author: update::AUTHOR,
            footer: "MIT License · Built with Rust",
        }
    }

    pub fn current() -> Self {
        Self::new(
            env!("CARGO_PKG_VERSION"),
            option_env!("WICTOP_GIT"),
            option_env!("WICTOP_BUILD_DATE"),
        )
    }
}

// ---------- tata letak (murni) ----------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Btn {
    /// Tombol utama kiri: Check for Updates / Open Release Page / Install Update (mode token: Save).
    Action,
    /// Hanya di mode biasa setelah galat yang bisa diatasi token (401, 404, batas laju).
    SetToken,
    /// Hanya di mode token bila token tersimpan.
    Remove,
    /// Close (mode token: Cancel).
    Close,
}

/// Mode dialog: biasa, atau memasukkan token (baris Updates menjadi kolom isian tersamar).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Normal { offer_token: bool },
    Token { saved: bool },
}

/// Persegi tombol (piksel logis) untuk mode ini, terpusat di lebar `W`.
pub fn buttons(mode: Mode) -> Vec<(Btn, D2D_RECT_F)> {
    let specs: Vec<(Btn, f32)> = match mode {
        Mode::Normal { offer_token: false } => vec![(Btn::Action, 156.0), (Btn::Close, 100.0)],
        Mode::Normal { offer_token: true } => vec![
            (Btn::Action, 150.0),
            (Btn::SetToken, 100.0),
            (Btn::Close, 80.0),
        ],
        Mode::Token { saved: true } => {
            vec![(Btn::Action, 96.0), (Btn::Remove, 96.0), (Btn::Close, 96.0)]
        }
        Mode::Token { saved: false } => vec![(Btn::Action, 100.0), (Btn::Close, 100.0)],
    };
    let total: f32 = specs.iter().map(|s| s.1).sum::<f32>() + BTN_GAP * (specs.len() - 1) as f32;
    let mut x = (W - total) / 2.0;
    specs
        .into_iter()
        .map(|(b, w)| {
            let r = rect(x, BTN_Y, w, BTN_H);
            x += w + BTN_GAP;
            (b, r)
        })
        .collect()
}

#[cfg(test)]
pub fn button_rect(mode: Mode, b: Btn) -> Option<D2D_RECT_F> {
    buttons(mode)
        .into_iter()
        .find(|(k, _)| *k == b)
        .map(|x| x.1)
}

/// Tombol utama aktif? Mode biasa: tidak saat "Checking…"; mode token: hanya bila ada isian.
pub fn action_enabled(mode: Mode, update: &UpdateState, token_len: usize) -> bool {
    match mode {
        Mode::Normal { .. } => update::button_enabled(update),
        Mode::Token { .. } => token_len > 0,
    }
}

/// Label (tombol utama, tombol kanan).
pub fn labels(mode: Mode, update: &UpdateState) -> (&'static str, &'static str) {
    match mode {
        Mode::Normal { .. } => (update::button_label(update), "Close"),
        Mode::Token { .. } => ("Save", "Cancel"),
    }
}

/// Tombol yang terkena titik (tombol utama yang nonaktif tidak bisa disentuh).
pub fn hit(mode: Mode, action_on: bool, x: f32, y: f32) -> Option<Btn> {
    buttons(mode).into_iter().find_map(|(b, r)| {
        let inside = x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
        (inside && (b != Btn::Action || action_on)).then_some(b)
    })
}

// ---------- gambar ----------

struct Fonts {
    name: IDWriteTextFormat,
    para: IDWriteTextFormat,
    small: IDWriteTextFormat,
    label: IDWriteTextFormat,
    value: IDWriteTextFormat,
    button: IDWriteTextFormat,
    /// Glyph ikon di kotak berwarna pada baris kartu.
    glyph: IDWriteTextFormat,
}

impl Fonts {
    fn new(family: &str) -> windows::core::Result<Self> {
        // SAFETY: factory DirectWrite bersama; string hidup selama panggilan.
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let text = font_family(&factory, family, "Segoe UI");
            let mk = |weight: DWRITE_FONT_WEIGHT,
                      size: f32,
                      al: DWRITE_TEXT_ALIGNMENT,
                      para: DWRITE_PARAGRAPH_ALIGNMENT,
                      wrap: bool| {
                let f = factory.CreateTextFormat(
                    &text,
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!(""),
                )?;
                f.SetTextAlignment(al)?;
                f.SetParagraphAlignment(para)?;
                f.SetWordWrapping(if wrap {
                    DWRITE_WORD_WRAPPING_WRAP
                } else {
                    DWRITE_WORD_WRAPPING_NO_WRAP
                })?;
                if !wrap {
                    let ell = factory.CreateEllipsisTrimmingSign(&f)?;
                    let trim = DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        ..Default::default()
                    };
                    f.SetTrimming(&trim, &ell)?;
                }
                Ok::<_, windows::core::Error>(f)
            };
            let mid = DWRITE_PARAGRAPH_ALIGNMENT_CENTER;
            let glyph = {
                let icons = font_family(&factory, "Segoe Fluent Icons", "Segoe MDL2 Assets");
                let f = factory.CreateTextFormat(
                    &icons,
                    None,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    13.0,
                    w!(""),
                )?;
                f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                f.SetParagraphAlignment(mid)?;
                f
            };
            Ok(Self {
                glyph,
                name: mk(
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    26.0,
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                    mid,
                    false,
                )?,
                para: mk(
                    DWRITE_FONT_WEIGHT_NORMAL,
                    14.0,
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                    DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
                    true,
                )?,
                small: mk(
                    DWRITE_FONT_WEIGHT_NORMAL,
                    12.5,
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                    mid,
                    false,
                )?,
                label: mk(
                    DWRITE_FONT_WEIGHT_NORMAL,
                    14.0,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                    mid,
                    false,
                )?,
                value: mk(
                    DWRITE_FONT_WEIGHT_NORMAL,
                    14.0,
                    DWRITE_TEXT_ALIGNMENT_TRAILING,
                    mid,
                    false,
                )?,
                button: mk(
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    13.5,
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                    mid,
                    false,
                )?,
            })
        }
    }
}

struct View<'a> {
    dark: bool,
    accent: Rgb,
    hover: Option<Btn>,
    pressed: Option<Btn>,
    icon: Option<&'a ID2D1Bitmap>,
    texts: &'a Texts,
    mode: Mode,
    update: &'a UpdateState,
    /// Jumlah karakter token yang diketik (isinya tidak pernah sampai ke sini).
    token_len: usize,
}

fn draw(dc: &ID2D1DeviceContext, fonts: &Fonts, v: &View) -> windows::core::Result<()> {
    let p: Pal = pal(v.dark);
    // SAFETY: di antara BeginDraw dan EndDraw milik pemanggil.
    unsafe {
        let brush = dc.CreateSolidColorBrush(&color(p.bg, 1.0), None)?;
        // Latar buram penuh (permukaan DComp beralpha pra-kali).
        dc.FillRectangle(&rect(0.0, 0.0, W, H), &brush);
        let text = |s: &str, f: &IDWriteTextFormat, r: D2D_RECT_F, c: (Rgb, f32)| {
            let wide: Vec<u16> = s.encode_utf16().collect();
            brush.SetColor(&color(c.0, c.1));
            dc.DrawText(
                &wide,
                f,
                &r,
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        };
        // Ikon.
        let ix = (W - ICON_PT) / 2.0;
        match v.icon {
            Some(bmp) => {
                if let Ok(target) = windows::core::Interface::cast::<ID2D1RenderTarget>(dc) {
                    target.DrawBitmap(
                        bmp,
                        Some(&rect(ix, 28.0, ICON_PT, ICON_PT)),
                        1.0,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        None,
                    );
                }
            }
            None => {
                brush.SetColor(&color(v.accent, 1.0));
                dc.FillRoundedRectangle(&rounded(rect(ix, 28.0, ICON_PT, ICON_PT), 16.0), &brush);
            }
        }
        text("wictop", &fonts.name, rect(0.0, 108.0, W, 34.0), p.text);
        // Versi dalam kapsul tipis.
        let chip_w = (v.texts.version.chars().count() as f32 * 7.4 + 28.0).max(80.0);
        let chip = rect((W - chip_w) / 2.0, 147.0, chip_w, 22.0);
        brush.SetColor(&color(p.card_bg.0, p.card_bg.1 * 1.4));
        dc.FillRoundedRectangle(&rounded(chip, 11.0), &brush);
        brush.SetColor(&color(p.border.0, p.border.1));
        dc.DrawRoundedRectangle(&rounded(chip, 11.0), &brush, 1.0, None);
        text(&v.texts.version, &fonts.small, chip, p.muted);
        text(
            v.texts.description,
            &fonts.para,
            rect(MARGIN + 8.0, 174.0, W - 2.0 * (MARGIN + 8.0), 44.0),
            p.text,
        );
        // Kartu info.
        let card = rect(MARGIN, CARD_Y, W - 2.0 * MARGIN, ROWS as f32 * ROW_H);
        brush.SetColor(&color(p.card_bg.0, p.card_bg.1));
        dc.FillRoundedRectangle(&rounded(card, CARD_R), &brush);
        brush.SetColor(&color(p.border.0, p.border.1));
        dc.DrawRoundedRectangle(&rounded(card, CARD_R), &brush, 1.0, None);
        for i in 1..ROWS {
            dc.FillRectangle(
                &rect(
                    MARGIN + 14.0 + TILE + 10.0,
                    CARD_Y + i as f32 * ROW_H,
                    W - 2.0 * MARGIN - 28.0 - TILE - 10.0,
                    1.0,
                ),
                &brush,
            );
        }
        let status = v.update.text();
        let status_color = if v.update.is_error() {
            (crate::tokens::WARN, 1.0)
        } else {
            p.text
        };
        let updates_tint = if v.update.is_error() {
            crate::tokens::WARN
        } else {
            Rgb(48, 209, 88)
        };
        for (i, (label, value, glyph, tint)) in [
            (
                "Build",
                v.texts.build.as_str(),
                "\u{E946}",
                Rgb(10, 132, 255),
            ),
            ("Made by", v.texts.author, "\u{EB52}", Rgb(255, 55, 95)),
            ("Updates", status.as_str(), "\u{E895}", updates_tint),
        ]
        .into_iter()
        .enumerate()
        {
            let ry = CARD_Y + i as f32 * ROW_H;
            let r = rect(MARGIN + 14.0, ry, W - 2.0 * (MARGIN + 14.0), ROW_H);
            let tile = rect(r.left, ry + (ROW_H - TILE) / 2.0, TILE, TILE);
            brush.SetColor(&color(tint, 1.0));
            dc.FillRoundedRectangle(&rounded(tile, TILE * 0.27), &brush);
            text(glyph, &fonts.glyph, tile, (Rgb(255, 255, 255), 1.0));
            text(
                label,
                &fonts.label,
                rect(r.left + TILE + 10.0, ry, 80.0, ROW_H),
                p.text,
            );
            if i == ROWS - 1 {
                if matches!(v.mode, Mode::Token { .. }) {
                    // Kolom isian tersamar: hanya titik, tidak pernah isi token.
                    let f = rect(FIELD_X, ry + 6.0, W - MARGIN - 14.0 - FIELD_X, ROW_H - 12.0);
                    brush.SetColor(&color(p.bg, 1.0));
                    dc.FillRoundedRectangle(&rounded(f, CTRL_R), &brush);
                    brush.SetColor(&color(v.accent, 1.0));
                    dc.DrawRoundedRectangle(&rounded(f, CTRL_R), &brush, 1.0, None);
                    let inner = rect(
                        f.left + 8.0,
                        f.top,
                        f.right - f.left - 16.0,
                        f.bottom - f.top,
                    );
                    if v.token_len == 0 {
                        text("Paste token (Ctrl+V)", &fonts.label, inner, p.muted);
                    } else {
                        let dots = "•".repeat(v.token_len.min(SHOWN_DOTS));
                        text(&dots, &fonts.label, inner, p.text);
                    }
                } else {
                    text(value, &fonts.value, r, status_color);
                }
            } else {
                text(value, &fonts.value, r, p.muted);
            }
        }
        text(
            v.texts.footer,
            &fonts.small,
            rect(0.0, FOOTER_Y, W, 22.0),
            p.muted,
        );
        // Tombol: yang beraksen = Close (mode biasa) atau Save (mode token); sisanya netral.
        let (action_label, close_label) = labels(v.mode, v.update);
        let accent_btn = match v.mode {
            Mode::Normal { .. } => Btn::Close,
            Mode::Token { .. } => Btn::Action,
        };
        let action_on = action_enabled(v.mode, v.update, v.token_len);
        for (b, r) in buttons(v.mode) {
            let label = match b {
                Btn::Action => action_label,
                Btn::SetToken => "Set Token",
                Btn::Remove => "Remove",
                Btn::Close => close_label,
            };
            let enabled = b != Btn::Action || action_on;
            let (down, over) = (
                enabled && v.pressed == Some(b),
                enabled && v.hover == Some(b),
            );
            if b == accent_btn && enabled {
                let a = if down {
                    0.80
                } else if over {
                    0.94
                } else {
                    1.0
                };
                brush.SetColor(&color(v.accent, a));
                dc.FillRoundedRectangle(&rounded(r, CTRL_R), &brush);
                text(label, &fonts.button, r, (Rgb(255, 255, 255), 1.0));
            } else {
                brush.SetColor(&color(p.card_bg.0, p.card_bg.1));
                dc.FillRoundedRectangle(&rounded(r, CTRL_R), &brush);
                if over || down {
                    let h = if down {
                        p.hover_bg.1 * 1.6
                    } else {
                        p.hover_bg.1
                    };
                    brush.SetColor(&color(p.hover_bg.0, h));
                    dc.FillRoundedRectangle(&rounded(r, CTRL_R), &brush);
                }
                brush.SetColor(&color(p.border.0, p.border.1));
                dc.DrawRoundedRectangle(&rounded(r, CTRL_R), &brush, 1.0, None);
                let ink = if enabled {
                    p.text
                } else {
                    crate::tokens::disabled(p.text.0)
                };
                text(label, &fonts.button, r, ink);
            }
        }
    }
    Ok(())
}

/// Ikon aplikasi sebagai bitmap D2D piksel-murni; None bila gagal (pemanggil memakai pengganti).
fn icon_bitmap(dc: &ID2D1DeviceContext, px: u32) -> Option<ID2D1Bitmap> {
    let hicon = load_icon(px)?;
    // SAFETY: objek WIC lokal; COM aktif di thread UI. HICON dilepas setelah disalin.
    unsafe {
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let bmp = wic.CreateBitmapFromHICON(hicon).ok();
        let _ = DestroyIcon(hicon);
        let bmp = bmp?;
        let conv = wic.CreateFormatConverter().ok()?;
        conv.Initialize(
            &bmp,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
        .ok()?;
        let (mut w, mut h) = (0u32, 0u32);
        conv.GetSize(&mut w, &mut h).ok()?;
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        conv.CopyPixels(std::ptr::null(), w * 4, &mut pixels).ok()?;
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let target: ID2D1RenderTarget = windows::core::Interface::cast(dc).ok()?;
        target
            .CreateBitmap(
                D2D_SIZE_U {
                    width: w,
                    height: h,
                },
                Some(pixels.as_ptr().cast()),
                w * 4,
                &props,
            )
            .ok()
    }
}

#[cfg(not(test))]
fn load_icon(px: u32) -> Option<HICON> {
    // SAFETY: ikon sumber daya exe (id 1); LR_DEFAULTCOLOR meminta ukuran terdekat.
    unsafe {
        let module = GetModuleHandleW(None).ok()?;
        let h = LoadImageW(
            Some(module.into()),
            PCWSTR::from_raw(std::ptr::without_provenance(1)),
            IMAGE_ICON,
            px as i32,
            px as i32,
            LR_DEFAULTCOLOR,
        )
        .ok()?;
        Some(HICON(h.0))
    }
}

/// Tes: exe pengujian tidak membawa sumber daya ikon, jadi muat dari berkas sementara.
#[cfg(test)]
fn load_icon(px: u32) -> Option<HICON> {
    let path = std::env::temp_dir().join("wictop-about-test.ico");
    std::fs::write(&path, include_bytes!("../assets/wictop.ico")).ok()?;
    // SAFETY: memuat ikon dari berkas.
    unsafe {
        let h = LoadImageW(
            None,
            &windows::core::HSTRING::from(path.to_string_lossy().as_ref()),
            IMAGE_ICON,
            px as i32,
            px as i32,
            LR_LOADFROMFILE,
        )
        .ok()?;
        Some(HICON(h.0))
    }
}

// ---------- jendela ----------

struct State {
    hwnd: HWND,
    canvas: Option<Canvas>,
    gpu: Gpu,
    fonts: Fonts,
    texts: Texts,
    dark: bool,
    accent: Rgb,
    icon: Option<(ID2D1Bitmap, u32)>,
    hover: Option<Btn>,
    pressed: Option<Btn>,
    tracking: bool,
    update: UpdateState,
    /// Some = sedang memasukkan token (isian tersamar). Dinolkan saat dibuang.
    token: Option<Secret>,
    /// Ada token tersimpan di Credential Manager (hanya status, bukan isinya).
    token_saved: bool,
    /// Generasi cek yang sedang ditunggu; hasil generasi lain dibuang.
    gen: u64,
}

/// Tindak lanjut yang dijalankan SETELAH pinjaman state dilepas.
enum Outer {
    None,
    Close,
    Open(String),
    Spawn(u64),
    Install(u64, update::Asset),
}

thread_local! {
    static WINDOW: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn register() {
    thread_local! { static DONE: OnceCell<()> = const { OnceCell::new() }; }
    DONE.with(|d| {
        d.get_or_init(|| unsafe {
            let Ok(module) = GetModuleHandleW(None) else {
                return;
            };
            let icon = LoadIconW(
                Some(module.into()),
                PCWSTR::from_raw(std::ptr::without_provenance(1)),
            )
            .unwrap_or_default();
            let class = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: module.into(),
                lpszClassName: CLASS,
                hIcon: icon,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                ..Default::default()
            };
            RegisterClassW(&class);
        });
    });
}

/// Buka About (atau angkat yang sudah terbuka). `bar` menentukan monitor tempat jendela dipusatkan.
pub fn open(bar: HWND, gpu: &Gpu, config: &Config) {
    if let Some(hwnd) = WINDOW.with(|w| w.try_borrow().ok()?.as_ref().map(|s| s.hwnd)) {
        // SAFETY: jendela milik kita.
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
        return;
    }
    register();
    let Ok(fonts) = Fonts::new(&config.text.font) else {
        return;
    };
    let sys = theme::read(config.appearance.theme);
    // SAFETY: jendela overlapped tetap-ukuran, terpusat di monitor bar.
    let hwnd = unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            return;
        };
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
        let ex = WS_EX_NOREDIRECTIONBITMAP;
        let dpi = GetDpiForSystem().max(96);
        let mut r = RECT {
            left: 0,
            top: 0,
            right: (W * dpi as f32 / 96.0).round() as i32,
            bottom: (H * dpi as f32 / 96.0).round() as i32,
        };
        let _ = AdjustWindowRectExForDpi(&mut r, style, false, ex, dpi);
        let (ww, wh) = (r.right - r.left, r.bottom - r.top);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mon = MonitorFromWindow(bar, MONITOR_DEFAULTTONEAREST);
        let area = if GetMonitorInfoW(mon, &mut mi).as_bool() {
            mi.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: GetSystemMetrics(SM_CXSCREEN),
                bottom: GetSystemMetrics(SM_CYSCREEN),
            }
        };
        let x = area.left + ((area.right - area.left) - ww) / 2;
        let y = area.top + ((area.bottom - area.top) - wh) / 2;
        let Ok(hwnd) = CreateWindowExW(
            ex,
            CLASS,
            w!("About wictop"),
            style | WS_VISIBLE,
            x,
            y,
            ww,
            wh,
            None,
            None,
            Some(module.into()),
            None,
        ) else {
            return;
        };
        let dm = BOOL::from(sys.dark);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dm as *const BOOL as *const core::ffi::c_void,
            std::mem::size_of::<BOOL>() as u32,
        );
        hwnd
    };
    let mut st = State {
        hwnd,
        canvas: Canvas::new(gpu, hwnd).ok(),
        gpu: gpu.clone(),
        fonts,
        texts: Texts::current(),
        dark: sys.dark,
        accent: sys.accent,
        icon: None,
        hover: None,
        pressed: None,
        tracking: false,
        update: UpdateState::NotChecked,
        token: None,
        token_saved: false,
        gen: update::reset(),
    };
    st.paint();
    WINDOW.with(|w| {
        if let Ok(mut slot) = w.try_borrow_mut() {
            *slot = Some(st);
        }
    });
    // SAFETY: jendela milik kita.
    unsafe {
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Tutup About bila terbuka (dipanggil saat wictop keluar).
pub fn close() {
    if let Some(h) = WINDOW.with(|w| w.try_borrow().ok()?.as_ref().map(|s| s.hwnd)) {
        // SAFETY: jendela milik kita.
        unsafe {
            let _ = DestroyWindow(h);
        }
    }
}

impl State {
    fn mode(&self) -> Mode {
        if self.token.is_some() {
            Mode::Token {
                saved: self.token_saved,
            }
        } else {
            Mode::Normal {
                offer_token: self.update.offers_token(),
            }
        }
    }

    fn token_len(&self) -> usize {
        self.token.as_ref().map_or(0, Secret::len)
    }

    fn action_on(&self) -> bool {
        action_enabled(self.mode(), &self.update, self.token_len())
    }

    fn hit_at(&self, x: f32, y: f32) -> Option<Btn> {
        hit(self.mode(), self.action_on(), x, y)
    }

    fn enter_token(&mut self) {
        self.token = Some(Secret::new());
        self.token_saved = cred::exists(cred::GITHUB_TARGET);
        self.hover = None;
        self.pressed = None;
        self.paint();
    }

    fn start_check(&mut self) -> Outer {
        self.update = UpdateState::Checking;
        self.gen = update::next_generation();
        self.hover = None;
        self.paint();
        Outer::Spawn(self.gen)
    }

    /// Simpan token yang diketik lalu langsung cek; gagal simpan: tetap di mode token.
    fn save_token(&mut self) -> Outer {
        let Some(secret) = self.token.take() else {
            return Outer::None;
        };
        if secret.is_empty() {
            self.token = Some(secret);
            return Outer::None;
        }
        if cred::save(cred::GITHUB_TARGET, &secret) {
            self.token_saved = true;
            self.start_check()
        } else {
            self.token = Some(secret);
            self.update = UpdateState::Failed(update::CheckError::Storage);
            self.paint();
            Outer::None
        }
    }

    fn on_action(&mut self, b: Btn) -> Outer {
        match (self.mode(), b) {
            (Mode::Normal { .. }, Btn::Close) => Outer::Close,
            (Mode::Normal { .. }, Btn::SetToken) => {
                self.enter_token();
                Outer::None
            }
            (Mode::Normal { .. }, Btn::Action) => match self.update.click() {
                update::Click::Check => self.start_check(),
                update::Click::Install(asset) => {
                    self.update = UpdateState::Downloading;
                    self.gen = update::next_generation();
                    self.hover = None;
                    self.paint();
                    Outer::Install(self.gen, asset)
                }
                update::Click::OpenRelease(url) => Outer::Open(url),
                update::Click::Ignore => Outer::None,
            },
            (Mode::Token { .. }, Btn::Close) => {
                self.token = None;
                self.paint();
                Outer::None
            }
            (Mode::Token { .. }, Btn::Action) => self.save_token(),
            (Mode::Token { .. }, Btn::Remove) => {
                cred::delete(cred::GITHUB_TARGET);
                self.token = None;
                self.token_saved = false;
                self.update = UpdateState::NotChecked;
                self.paint();
                Outer::None
            }
            (Mode::Normal { .. }, Btn::Remove) | (Mode::Token { .. }, Btn::SetToken) => Outer::None,
        }
    }

    /// Hasil cek dari thread latar (dibuang bila bukan untuk cek yang sedang ditunggu).
    fn finish_check(&mut self) {
        let Some(outcome) = update::take_result(self.gen) else {
            return;
        };
        if self.update != UpdateState::Checking {
            return;
        }
        self.update = match outcome {
            Ok(rel) => update::decide(
                env!("CARGO_PKG_VERSION"),
                &rel,
                update_install::installable(),
            ),
            Err(e) => UpdateState::Failed(e),
        };
        self.paint();
    }

    /// Kemajuan pemasangan dari thread latar (dibuang bila bukan untuk unduhan yang ditunggu).
    fn finish_install_step(&mut self) {
        let Some(step) = update_install::take_step(self.gen) else {
            return;
        };
        if !matches!(
            self.update,
            UpdateState::Downloading | UpdateState::Installing
        ) {
            return;
        }
        self.update = match step {
            update_install::Step::Launched | update_install::Step::Done(Ok(())) => {
                UpdateState::Installing
            }
            update_install::Step::Done(Err(e)) => UpdateState::Failed(e),
        };
        self.paint();
    }

    fn scale(&self) -> f32 {
        // SAFETY: hwnd milik kita.
        let dpi = unsafe { GetDpiForWindow(self.hwnd) };
        if dpi == 0 {
            1.0
        } else {
            dpi as f32 / 96.0
        }
    }

    fn paint(&mut self) {
        let scale = self.scale();
        let (pw, ph) = ((W * scale).round() as u32, (H * scale).round() as u32);
        if self.canvas.is_none() {
            self.canvas = Canvas::new(&self.gpu, self.hwnd).ok();
        }
        let px = (ICON_PT * scale).round() as u32;
        let (dark, accent, hover, pressed) = (self.dark, self.accent, self.hover, self.pressed);
        let (fonts, texts) = (&self.fonts, &self.texts);
        let (mode, upd, token_len) = (self.mode(), &self.update, self.token_len());
        let mut icon = self.icon.take();
        let ok = self.canvas.as_mut().is_some_and(|c| {
            c.frame(pw, ph, scale, |dc| {
                if icon.as_ref().is_none_or(|(_, p)| *p != px) {
                    icon = icon_bitmap(dc, px).map(|b| (b, px));
                }
                draw(
                    dc,
                    fonts,
                    &View {
                        dark,
                        accent,
                        hover,
                        pressed,
                        icon: icon.as_ref().map(|(b, _)| b),
                        texts,
                        mode,
                        update: upd,
                        token_len,
                    },
                )
            })
            .is_ok()
        });
        self.icon = icon;
        if !ok {
            self.canvas = None;
        }
    }

    fn pos(&self, lparam: LPARAM) -> (f32, f32) {
        let s = self.scale();
        (
            (lparam.0 & 0xFFFF) as i16 as f32 / s,
            ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / s,
        )
    }

    fn mouse_move(&mut self, lparam: LPARAM) {
        let (x, y) = self.pos(lparam);
        let h = self.hit_at(x, y);
        if !self.tracking {
            self.tracking = true;
            let mut t = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            // SAFETY: struct lokal.
            unsafe {
                let _ = TrackMouseEvent(&mut t);
            }
        }
        if h != self.hover {
            self.hover = h;
            self.paint();
        }
    }
}

/// Jalankan aksi tombol. Pinjaman state dilepas dulu (Close menghancurkan jendela).
fn run(hwnd: HWND, b: Btn) {
    match with_state(|st| st.on_action(b)).unwrap_or(Outer::None) {
        Outer::None => {}
        Outer::Close => close(),
        Outer::Open(url) => {
            // Hanya HTTPS ke github.com (sudah disaring parser; dicek lagi di sini).
            if update::safe_release_url(&url) {
                crate::system::open(&url, None);
            }
        }
        Outer::Spawn(gen) => update::spawn_check(hwnd, gen),
        Outer::Install(gen, asset) => update_install::spawn_install(hwnd, gen, asset),
    }
}

/// Tempel dari clipboard ke isian token: hanya karakter token yang sah (spasi/baris baru dibuang).
fn paste_into(hwnd: HWND, token: &mut Secret) -> bool {
    let mut changed = false;
    // SAFETY: OpenClipboard dipasangkan dengan CloseClipboard; GlobalLock dengan GlobalUnlock.
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return false;
        }
        if let Ok(h) = GetClipboardData(13) {
            let hg = HGLOBAL(h.0);
            let units = (GlobalSize(hg) / 2).min(4096);
            let p = GlobalLock(hg) as *const u16;
            if !p.is_null() {
                for i in 0..units {
                    let u = *p.add(i);
                    if u == 0 {
                        break;
                    }
                    if char::from_u32(u32::from(u)).is_some_and(|c| token.push(c)) {
                        changed = true;
                    }
                }
                let _ = GlobalUnlock(hg);
            }
        }
        let _ = CloseClipboard();
    }
    changed
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    WINDOW.with(|w| w.try_borrow_mut().ok().and_then(|mut s| s.as_mut().map(f)))
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let _ = ValidateRect(Some(hwnd), None);
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            let r = &*(lparam.0 as *const RECT);
            let _ = SetWindowPos(
                hwnd,
                None,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            with_state(|st| st.paint());
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            with_state(|st| st.mouse_move(lparam));
            return LRESULT(0);
        }
        MOUSELEAVE => {
            with_state(|st| {
                st.tracking = false;
                if st.hover.take().is_some() {
                    st.paint();
                }
            });
            return LRESULT(0);
        }
        WM_SETCURSOR if (lparam.0 & 0xFFFF) as u32 == HTCLIENT => {
            let over = with_state(|st| st.hover.is_some()).unwrap_or(false);
            if over {
                SetCursor(LoadCursorW(None, IDC_HAND).ok());
                return LRESULT(1);
            }
        }
        WM_LBUTTONDOWN => {
            with_state(|st| {
                let (x, y) = st.pos(lparam);
                st.pressed = st.hit_at(x, y);
                st.paint();
                let _ = SetCapture(st.hwnd);
            });
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let clicked = with_state(|st| {
                let (x, y) = st.pos(lparam);
                let up = st.hit_at(x, y);
                let down = st.pressed.take();
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
                st.paint();
                down.filter(|d| Some(*d) == up)
            })
            .flatten();
            // Aksi dijalankan setelah pinjaman state dilepas (Close menghancurkan jendela).
            if let Some(b) = clicked {
                run(hwnd, b);
            }
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            let vk = VIRTUAL_KEY(wparam.0 as u16);
            let entering = with_state(|st| st.token.is_some()).unwrap_or(false);
            if entering {
                if vk == VK_RETURN {
                    run(hwnd, Btn::Action);
                } else if vk == VK_ESCAPE {
                    run(hwnd, Btn::Close);
                } else if vk == VK_BACK {
                    with_state(|st| {
                        if let Some(t) = st.token.as_mut() {
                            t.pop();
                        }
                        st.paint();
                    });
                } else if vk.0 == u16::from(b'V') && GetKeyState(i32::from(VK_CONTROL.0)) < 0 {
                    with_state(|st| {
                        if let Some(t) = st.token.as_mut() {
                            if paste_into(hwnd, t) {
                                st.paint();
                            }
                        }
                    });
                }
                return LRESULT(0);
            }
            if vk == VK_ESCAPE || vk == VK_RETURN {
                let _ = DestroyWindow(hwnd);
                return LRESULT(0);
            }
        }
        WM_CHAR => {
            with_state(|st| {
                if let Some(t) = st.token.as_mut() {
                    if char::from_u32(wparam.0 as u32).is_some_and(|c| t.push(c)) {
                        st.paint();
                    }
                }
            });
            return LRESULT(0);
        }
        update_install::WM_INSTALL_STEP => {
            with_state(|st| st.finish_install_step());
            return LRESULT(0);
        }
        update::WM_UPDATE_DONE => {
            with_state(|st| st.finish_check());
            return LRESULT(0);
        }
        WM_DESTROY => {
            // Seluruh state (kanvas, bitmap ikon, huruf) dibuang; cache D2D dipangkas.
            let gpu = WINDOW.with(|w| {
                w.try_borrow_mut()
                    .ok()
                    .and_then(|mut s| s.take())
                    .map(|s| s.gpu.clone())
            });
            if let Some(gpu) = gpu {
                gpu.trim();
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::CheckError;

    const NORMAL: Mode = Mode::Normal { offer_token: false };
    const OFFER: Mode = Mode::Normal { offer_token: true };

    #[test]
    fn version_and_build_text() {
        assert_eq!(version_text("0.1.0"), "Version 0.1.0");
        assert_eq!(
            build_text(Some("abc1234"), Some("2026-12-23")),
            "abc1234 · 2026-12-23"
        );
        assert_eq!(build_text(Some("abc1234"), None), "abc1234");
        assert_eq!(build_text(None, Some("2026-12-23")), "Built 2026-12-23");
        assert_eq!(build_text(None, None), "Built with Rust");
        assert_eq!(build_text(Some("  "), Some("")), "Built with Rust");
    }

    #[test]
    fn author_is_a_constant_not_from_the_machine() {
        let t = Texts::new("1.2.3", None, None);
        assert_eq!(t.author, "@andyhap");
        assert_eq!(t.version, "Version 1.2.3");
    }

    #[test]
    fn buttons_are_centered_apart_and_hit_testable() {
        for mode in [
            NORMAL,
            OFFER,
            Mode::Token { saved: false },
            Mode::Token { saved: true },
        ] {
            let bs = buttons(mode);
            assert!(
                bs.windows(2).all(|w| w[0].1.right < w[1].1.left),
                "tidak tumpang tindih"
            );
            let (first, last) = (bs[0].1, bs[bs.len() - 1].1);
            assert!(first.left >= 0.0 && last.right <= W);
            assert!((first.left - (W - last.right)).abs() < 0.01, "terpusat");
            assert!(last.bottom <= H);
            for (b, r) in &bs {
                assert_eq!(
                    hit(mode, true, (r.left + r.right) / 2.0, r.top + 2.0),
                    Some(*b)
                );
            }
            assert_eq!(hit(mode, true, 5.0, 5.0), None);
            let gap = (bs[0].1.right + bs[1].1.left) / 2.0;
            assert_eq!(
                hit(mode, true, gap, bs[0].1.top + 2.0),
                None,
                "celah bukan tombol"
            );
        }
        // Tombol utama nonaktif tidak bisa disentuh; Close tetap.
        let a = button_rect(NORMAL, Btn::Action).unwrap();
        assert_eq!(
            hit(NORMAL, false, (a.left + a.right) / 2.0, a.top + 2.0),
            None
        );
        let c = button_rect(NORMAL, Btn::Close).unwrap();
        assert_eq!(
            hit(NORMAL, false, (c.left + c.right) / 2.0, c.top + 2.0),
            Some(Btn::Close)
        );
        assert!(button_rect(NORMAL, Btn::Remove).is_none());
    }

    /// Tata letak vertikal harus muat di jendela (dicek saat kompilasi).
    const _: () = {
        assert!(FOOTER_Y > CARD_Y + ROWS as f32 * ROW_H);
        assert!(BTN_Y > FOOTER_Y + 22.0 && BTN_Y + BTN_H < H);
    };

    #[test]
    fn button_state_follows_update_and_token_mode() {
        let checking = UpdateState::Checking;
        assert!(!action_enabled(NORMAL, &checking, 0));
        assert!(action_enabled(NORMAL, &UpdateState::UpToDate, 0));
        assert!(!action_enabled(
            Mode::Token { saved: false },
            &UpdateState::NotChecked,
            0
        ));
        assert!(action_enabled(
            Mode::Token { saved: false },
            &UpdateState::NotChecked,
            3
        ));
        assert_eq!(
            labels(NORMAL, &UpdateState::NotChecked),
            ("Check for Updates", "Close")
        );
        assert_eq!(
            labels(
                NORMAL,
                &UpdateState::Available {
                    version: "1.0.0".into(),
                    url: String::new(),
                    asset: None,
                }
            ),
            ("Open Release Page", "Close")
        );
        let with_asset = UpdateState::Available {
            version: "1.0.0".into(),
            url: String::new(),
            asset: Some(update::Asset {
                id: 1,
                size: 1,
                sha256: None,
            }),
        };
        assert_eq!(labels(NORMAL, &with_asset), ("Install Update", "Close"));
        for busy in [UpdateState::Downloading, UpdateState::Installing] {
            assert!(!action_enabled(NORMAL, &busy, 0));
        }
        assert_eq!(
            labels(Mode::Token { saved: true }, &checking),
            ("Save", "Cancel")
        );
        // Galat token: tombol utama tetap cek ulang; "Set Token" hanya tombol sampingan.
        assert_eq!(
            labels(OFFER, &UpdateState::Failed(CheckError::Unauthorized)).0,
            "Check for Updates"
        );
        assert!(button_rect(OFFER, Btn::SetToken).is_some());
        assert!(button_rect(NORMAL, Btn::SetToken).is_none());
    }

    #[test]
    fn user_text_stays_plain_english_without_paths() {
        let t = Texts::new("0.1.0", Some("abc1234"), Some("2026-12-23"));
        for s in [t.description, t.footer, &t.build, t.author] {
            assert!(!s.contains('\\'), "{s}");
        }
        for st in [
            UpdateState::NotChecked,
            UpdateState::Checking,
            UpdateState::UpToDate,
            UpdateState::Downloading,
            UpdateState::Installing,
        ] {
            assert!(!st.text().contains('\\'));
        }
    }

    fn render_states() -> Vec<(&'static str, UpdateState, Mode, usize)> {
        vec![
            ("notchecked", UpdateState::NotChecked, NORMAL, 0),
            ("checking", UpdateState::Checking, NORMAL, 0),
            ("uptodate", UpdateState::UpToDate, NORMAL, 0),
            (
                "available",
                UpdateState::Available {
                    version: "0.2.0".into(),
                    url: "https://github.com/andyhap/wictop/releases/tag/v0.2.0".into(),
                    asset: None,
                },
                NORMAL,
                0,
            ),
            (
                "install",
                UpdateState::Available {
                    version: "0.2.0".into(),
                    url: "https://github.com/andyhap/wictop/releases/tag/v0.2.0".into(),
                    asset: Some(update::Asset {
                        id: 1,
                        size: 1,
                        sha256: None,
                    }),
                },
                NORMAL,
                0,
            ),
            ("downloading", UpdateState::Downloading, NORMAL, 0),
            ("installing", UpdateState::Installing, NORMAL, 0),
            (
                "error",
                UpdateState::Failed(CheckError::Unauthorized),
                OFFER,
                0,
            ),
            (
                "token-empty",
                UpdateState::NotChecked,
                Mode::Token { saved: false },
                0,
            ),
            (
                "token-typed",
                UpdateState::NotChecked,
                Mode::Token { saved: true },
                40,
            ),
        ]
    }

    /// `./build.sh test --release -- --ignored render_about --nocapture`; PNG di %TEMP%.
    #[test]
    #[ignore]
    fn render_about() {
        let texts = Texts::new("0.1.0", Some("c698760"), Some("2026-12-23"));
        let fonts = Fonts::new("Segoe UI").expect("font");
        for (state_name, upd, mode, token_len) in render_states() {
            for dark in [true, false] {
                for (name, scale, hover) in [("", 1.0_f32, None), ("-150", 1.5, Some(Btn::Close))] {
                    if !name.is_empty() && state_name != "notchecked" && state_name != "available" {
                        continue;
                    }
                    let file = format!(
                        "about-{state_name}{name}-{}.png",
                        if dark { "dark" } else { "light" }
                    );
                    crate::testutil::render_png(
                        &file,
                        (W * scale) as u32,
                        (H * scale) as u32,
                        |dc| {
                            // SAFETY: di antara BeginDraw dan EndDraw milik render_png.
                            unsafe {
                                use windows_numerics::Matrix3x2;
                                dc.SetTransform(&Matrix3x2 {
                                    M11: scale,
                                    M12: 0.0,
                                    M21: 0.0,
                                    M22: scale,
                                    M31: 0.0,
                                    M32: 0.0,
                                });
                            }
                            let icon = icon_bitmap(dc, (ICON_PT * scale).round() as u32);
                            draw(
                                dc,
                                &fonts,
                                &View {
                                    dark,
                                    accent: Rgb(0, 120, 215),
                                    hover,
                                    pressed: None,
                                    icon: icon.as_ref(),
                                    texts: &texts,
                                    mode,
                                    update: &upd,
                                    token_len,
                                },
                            )
                            .expect("draw");
                        },
                    );
                }
            }
        }
    }
}
