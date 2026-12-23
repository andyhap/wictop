//! Jendela "About wictop": kartu kecil bergaya Settings (Direct2D, tema terang/gelap, DPI-aware).
//! Dibangun saat dibuka dan dibebaskan penuh saat ditutup: tanpa timer, thread, atau animasi.
//! Tidak memakai jaringan dan tidak memblokir bar (jendela biasa di thread bar).

use std::cell::{OnceCell, RefCell};

use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1DeviceContext, ID2D1RenderTarget, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_PROPERTIES, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ROUNDED_RECT,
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
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForSystem, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VIRTUAL_KEY, VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config::{Config, Rgb};
use crate::render::{color, font_family, Canvas, Gpu};
use crate::settings::{pal, Pal};
use crate::theme;

const CLASS: PCWSTR = w!("WictopAbout");
const MOUSELEAVE: u32 = 0x02A3;
/// Ukuran area klien (piksel logis).
const W: f32 = 380.0;
const H: f32 = 424.0;
const BTN_H: f32 = 32.0;
const BTN_GAP: f32 = 10.0;
const OPEN_BTN_W: f32 = 156.0;
const CLOSE_BTN_W: f32 = 100.0;
const BTN_Y: f32 = 360.0;
const ICON_PT: f32 = 72.0;
const CARD_Y: f32 = 236.0;
const ROW_H: f32 = 40.0;
const CARD_R: f32 = 10.0;
const CTRL_R: f32 = 7.0;
const MARGIN: f32 = 24.0;

// ---------- teks (murni) ----------

/// Semua string yang tampil, dibentuk dari data build.
#[derive(Clone, Debug, PartialEq)]
pub struct Texts {
    pub version: String,
    pub description: &'static str,
    pub build: String,
    pub config_file: String,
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

/// Nama berkas saja (tanpa folder) dari path config.
pub fn config_file_name(path: &std::path::Path) -> String {
    path.file_name().map_or_else(
        || "config.toml".to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

impl Texts {
    pub fn new(
        version: &str,
        git: Option<&str>,
        date: Option<&str>,
        config: &std::path::Path,
    ) -> Self {
        Self {
            version: version_text(version),
            description: "A light menu bar and Dynamic Island pill for Windows 11. Personal use.",
            build: build_text(git, date),
            config_file: config_file_name(config),
            footer: "Made for personal use · Built with Rust",
        }
    }

    pub fn current() -> Self {
        Self::new(
            env!("CARGO_PKG_VERSION"),
            option_env!("WICTOP_GIT"),
            option_env!("WICTOP_BUILD_DATE"),
            &Config::path(),
        )
    }
}

// ---------- tata letak (murni) ----------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Btn {
    OpenFolder,
    Close,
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

/// Persegi tombol (piksel logis), terpusat di lebar `W`.
pub fn button_rect(b: Btn) -> D2D_RECT_F {
    let total = OPEN_BTN_W + BTN_GAP + CLOSE_BTN_W;
    let x0 = (W - total) / 2.0;
    match b {
        Btn::OpenFolder => rect(x0, BTN_Y, OPEN_BTN_W, BTN_H),
        Btn::Close => rect(x0 + OPEN_BTN_W + BTN_GAP, BTN_Y, CLOSE_BTN_W, BTN_H),
    }
}

pub fn hit(x: f32, y: f32) -> Option<Btn> {
    [Btn::OpenFolder, Btn::Close].into_iter().find(|b| {
        let r = button_rect(*b);
        x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
    })
}

// ---------- gambar ----------

struct Fonts {
    name: IDWriteTextFormat,
    center: IDWriteTextFormat,
    para: IDWriteTextFormat,
    small: IDWriteTextFormat,
    label: IDWriteTextFormat,
    value: IDWriteTextFormat,
    button: IDWriteTextFormat,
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
            Ok(Self {
                name: mk(
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    26.0,
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                    mid,
                    false,
                )?,
                center: mk(
                    DWRITE_FONT_WEIGHT_NORMAL,
                    14.0,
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
        text(
            &v.texts.version,
            &fonts.center,
            rect(0.0, 142.0, W, 22.0),
            p.muted,
        );
        text(
            v.texts.description,
            &fonts.para,
            rect(MARGIN + 8.0, 174.0, W - 2.0 * (MARGIN + 8.0), 44.0),
            p.text,
        );
        // Kartu info.
        let card = rect(MARGIN, CARD_Y, W - 2.0 * MARGIN, 2.0 * ROW_H);
        brush.SetColor(&color(p.card_bg.0, p.card_bg.1));
        dc.FillRoundedRectangle(&rounded(card, CARD_R), &brush);
        brush.SetColor(&color(p.border.0, p.border.1));
        dc.DrawRoundedRectangle(&rounded(card, CARD_R), &brush, 1.0, None);
        let line_y = CARD_Y + ROW_H;
        dc.FillRectangle(
            &rect(MARGIN + 14.0, line_y, W - 2.0 * (MARGIN + 14.0), 1.0),
            &brush,
        );
        for (i, (label, value)) in [
            ("Build", &v.texts.build),
            ("Configuration", &v.texts.config_file),
        ]
        .into_iter()
        .enumerate()
        {
            let ry = CARD_Y + i as f32 * ROW_H;
            let r = rect(MARGIN + 14.0, ry, W - 2.0 * (MARGIN + 14.0), ROW_H);
            text(label, &fonts.label, r, p.muted);
            text(value, &fonts.value, r, p.text);
        }
        text(
            v.texts.footer,
            &fonts.small,
            rect(0.0, 326.0, W, 22.0),
            p.muted,
        );
        // Tombol: "Open Config Folder" netral, "Close" aksen.
        for (b, label) in [
            (Btn::OpenFolder, "Open Config Folder"),
            (Btn::Close, "Close"),
        ] {
            let r = button_rect(b);
            let (down, over) = (v.pressed == Some(b), v.hover == Some(b));
            if b == Btn::Close {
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
                text(label, &fonts.button, r, p.text);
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
        let h = hit(x, y);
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

fn act(b: Btn) {
    match b {
        Btn::Close => close(),
        Btn::OpenFolder => {
            // Explorer membuka folder dengan config.toml terpilih.
            let path = Config::path();
            if let Some(s) = path.to_str() {
                crate::system::open("explorer.exe", Some(&format!("/select,\"{s}\"")));
            }
        }
    }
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
                st.pressed = hit(x, y);
                st.paint();
                let _ = SetCapture(st.hwnd);
            });
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let clicked = with_state(|st| {
                let (x, y) = st.pos(lparam);
                let up = hit(x, y);
                let down = st.pressed.take();
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
                st.paint();
                down.filter(|d| Some(*d) == up)
            })
            .flatten();
            // Aksi dijalankan setelah pinjaman state dilepas (Close menghancurkan jendela).
            if let Some(b) = clicked {
                act(b);
            }
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            let vk = VIRTUAL_KEY(wparam.0 as u16);
            if vk == VK_ESCAPE || vk == VK_RETURN {
                let _ = DestroyWindow(hwnd);
                return LRESULT(0);
            }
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
    fn config_name_has_no_folder() {
        let p = std::path::Path::new(r"C:\Users\someone\AppData\Roaming\wictop\config.toml");
        assert_eq!(config_file_name(p), "config.toml");
        assert_eq!(config_file_name(std::path::Path::new("")), "config.toml");
        let t = Texts::new("1.2.3", None, None, p);
        assert!(!t.config_file.contains('\\') && !t.config_file.contains('/'));
        assert_eq!(t.version, "Version 1.2.3");
    }

    #[test]
    fn buttons_are_centered_apart_and_hit_testable() {
        let (a, b) = (button_rect(Btn::OpenFolder), button_rect(Btn::Close));
        assert!(a.right < b.left && b.right <= W && a.left >= 0.0);
        assert!((a.left - (W - b.right)).abs() < 0.01, "terpusat");
        assert!(b.bottom <= H);
        assert_eq!(
            hit((a.left + a.right) / 2.0, a.top + 2.0),
            Some(Btn::OpenFolder)
        );
        assert_eq!(hit((b.left + b.right) / 2.0, b.top + 2.0), Some(Btn::Close));
        assert_eq!(hit(5.0, 5.0), None);
        // Celah di antara tombol bukan tombol.
        assert_eq!(hit((a.right + b.left) / 2.0, a.top + 2.0), None);
    }

    #[test]
    fn user_text_stays_plain_english_without_paths() {
        let t = Texts::new(
            "0.1.0",
            Some("abc1234"),
            Some("2026-12-23"),
            std::path::Path::new("config.toml"),
        );
        for s in [t.description, t.footer, &t.build, &t.config_file] {
            assert!(!s.contains('\\'), "{s}");
        }
    }

    /// `./build.sh test --release -- --ignored render_about --nocapture`; PNG di %TEMP%.
    #[test]
    #[ignore]
    fn render_about() {
        let texts = Texts::new(
            "0.1.0",
            Some("c698760"),
            Some("2026-12-23"),
            std::path::Path::new("config.toml"),
        );
        let fonts = Fonts::new("Segoe UI").expect("font");
        for dark in [true, false] {
            for (name, scale, hover) in [("", 1.0_f32, None), ("-150", 1.5, Some(Btn::Close))] {
                let file = format!("about{name}-{}.png", if dark { "dark" } else { "light" });
                crate::testutil::render_png(&file, (W * scale) as u32, (H * scale) as u32, |dc| {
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
                        },
                    )
                    .expect("draw");
                });
            }
        }
    }
}
