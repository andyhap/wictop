//! Warna bar dan menu (Sequoia): terang/gelap ikut Windows, lapisan warna dan selubung,
//! cadangan warna polos (transparansi mati, penghemat energi) dan kontras tinggi.
//! `read` membaca keadaan Windows (registry + SPI, dipanggil saat WM_SETTINGCHANGE); sisanya murni.

use windows::core::{w, PCWSTR};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

use crate::config::{self, Appearance, Backdrop, Highlight, LookStyle, Paint, Rgb};

/// Keadaan Windows yang memengaruhi warna.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Theme {
    pub dark: bool,
    /// "Efek transparansi" Windows.
    pub transparency: bool,
    pub contrast: Option<Contrast>,
    /// Warna aksen Windows.
    pub accent: Rgb,
}

/// Warna sistem saat kontras tinggi aktif.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Contrast {
    pub window: Rgb,
    pub text: Rgb,
    pub highlight: Rgb,
    pub highlight_text: Rgb,
    pub disabled: Rgb,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            dark: true,
            transparency: true,
            contrast: None,
            accent: Rgb(0, 120, 215),
        }
    }
}

const PERSONALIZE: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");

fn dword(key: PCWSTR, value: PCWSTR) -> Option<u32> {
    let mut data = 0u32;
    let mut size = 4u32;
    // SAFETY: keluaran ke variabel lokal dengan ukuran yang benar.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            value,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut data as *mut u32 as *mut _),
            Some(&mut size),
        )
    }
    .ok()
    .ok()?;
    Some(data)
}

/// Baca keadaan Windows; `setting` memaksa terang/gelap kalau tidak "auto".
pub fn read(setting: config::Theme) -> Theme {
    // Bar dan menu adalah bagian sistem, jadi mengikuti "mode Windows" (bukan mode aplikasi).
    let system_light = dword(PERSONALIZE, w!("SystemUsesLightTheme")).unwrap_or(0) != 0;
    let dark = match setting {
        config::Theme::Auto => !system_light,
        config::Theme::Dark => true,
        config::Theme::Light => false,
    };
    let transparency = dword(PERSONALIZE, w!("EnableTransparency")).unwrap_or(1) != 0;
    let accent = dword(w!(r"Software\Microsoft\Windows\DWM"), w!("AccentColor"))
        .map(|abgr| Rgb(abgr as u8, (abgr >> 8) as u8, (abgr >> 16) as u8))
        .unwrap_or(Theme::default().accent);
    Theme {
        dark,
        transparency,
        contrast: high_contrast(),
        accent,
    }
}

fn high_contrast() -> Option<Contrast> {
    use windows::Win32::Graphics::Gdi::{
        GetSysColor, COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_WINDOW,
        COLOR_WINDOWTEXT, SYS_COLOR_INDEX,
    };
    let mut hc = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    // SAFETY: struct keluaran dengan cbSize yang benar.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            Some(&mut hc as *mut _ as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok();
    if !ok || !hc.dwFlags.contains(HCF_HIGHCONTRASTON) {
        return None;
    }
    let sys = |i: SYS_COLOR_INDEX| {
        // SAFETY: tanpa prasyarat.
        let c = unsafe { GetSysColor(i) };
        Rgb(c as u8, (c >> 8) as u8, (c >> 16) as u8)
    };
    Some(Contrast {
        window: sys(COLOR_WINDOW),
        text: sys(COLOR_WINDOWTEXT),
        highlight: sys(COLOR_HIGHLIGHT),
        highlight_text: sys(COLOR_HIGHLIGHTTEXT),
        disabled: sys(COLOR_GRAYTEXT),
    })
}

/// Luminans relatif 0..1 (sRGB tanpa linearisasi, cukup untuk memilih putih/hitam).
pub fn luminance(c: Rgb) -> f32 {
    (0.2126 * c.0 as f32 + 0.7152 * c.1 as f32 + 0.0722 * c.2 as f32) / 255.0
}

/// Luminans relatif WCAG 2.x (komponen sRGB dilinearkan), 0..1.
pub fn wcag_luminance(c: Rgb) -> f32 {
    let lin = |v: u8| {
        let s = f32::from(v) / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.0) + 0.7152 * lin(c.1) + 0.0722 * lin(c.2)
}

/// Rasio kontras WCAG antara dua warna (1..21).
pub fn contrast_ratio(a: Rgb, b: Rgb) -> f32 {
    let (la, lb) = (wcag_luminance(a), wcag_luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Kontras putih minimum di atas aksen agar putih tetap dipakai (ambang elemen UI WCAG 3:1 dinaikkan
/// sedikit); di bawahnya teks/ikon hitam. Condong ke putih karena itu tampilan Windows pada
/// aksen biru biasa (kontras putih pada (0,120,215) = 4.5).
const MIN_WHITE_CONTRAST: f32 = 3.5;

/// Warna teks/ikon di atas latar `bg`: putih, kecuali bila kontras putih < `MIN_WHITE_CONTRAST`.
pub fn text_on(bg: Rgb) -> Rgb {
    if contrast_ratio(WHITE, bg) >= MIN_WHITE_CONTRAST {
        WHITE
    } else {
        BLACK
    }
}

/// Campur `top` (opasitas `alpha`) di atas `base`; dipakai memperkirakan latar sorotan menu.
fn blend(top: Rgb, base: Rgb, alpha: f32) -> Rgb {
    let a = alpha.clamp(0.0, 1.0);
    let mix = |t: u8, b: u8| (f32::from(t) * a + f32::from(b) * (1.0 - a)).round() as u8;
    Rgb(mix(top.0, base.0), mix(top.1, base.1), mix(top.2, base.2))
}

/// Slider "Glass transparency": di bawah 0.5 alpha dikali 0.25 + 1.5 t, di atasnya bergerak ke 1
/// sebesar (t - 0.5) x 1.4 dari sisanya. "Reduce transparency" = minimal 0.97.
pub fn glass_alpha(alpha: f32, transparency: f32, reduce: bool) -> f32 {
    let t = transparency.clamp(0.0, 1.0);
    let a = if t < 0.5 {
        alpha * (0.25 + 1.5 * t)
    } else {
        alpha + (1.0 - alpha) * ((t - 0.5) * 1.4)
    }
    .clamp(0.0, 1.0);
    if reduce {
        a.max(0.97)
    } else {
        a
    }
}

/// Bahan latar bar.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Material {
    /// Accent policy acrylic dengan lapisan warna (alpha 0..1).
    Acrylic(Rgb, f32),
    Mica,
    /// Tanpa blur dan tanpa warna: wallpaper terlihat.
    Clear,
    /// Warna polos (digambar sebagai `fill`).
    Solid,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct BarLook {
    pub material: Material,
    /// Untuk DWM (mode gelap) dan pilihan warna lain.
    pub dark: bool,
    /// Digambar di atas bahan: selubung, atau warna polos.
    pub fill: (Rgb, f32),
    pub text: (Rgb, f32),
    pub border: (Rgb, f32),
    /// Opasitas sorotan item terbuka (warna = warna teks).
    pub highlight: f32,
    /// Tahoe/Golden Gate: item terbuka disorot kapsul kaca putih (bukan kotak warna teks).
    pub capsule: bool,
}

const WHITE: Rgb = Rgb(255, 255, 255);
const BLACK: Rgb = Rgb(0, 0, 0);
/// Biru aksen bawaan panel (0.04, 0.52, 1.0).
pub const BLUE_ACCENT: Rgb = Rgb(10, 133, 255);

/// Resep material kaca untuk permukaan popup (menu dropdown, panel, Control Center).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum GlassMaterial {
    /// Sequoia: HostBackdropBrush DWM polos + tepi ganda tipis.
    #[default]
    Classic,
    /// Tahoe (Liquid Glass): blur + saturasi tinggi, tint bening, rim spekular diagonal + sheen.
    Liquid,
    /// Golden Gate (macOS 27): blur lebih dalam + saturasi lembut, tint kaca buram, rim spekular halus.
    Frosted,
}

impl GlassMaterial {
    pub fn from_look(look: LookStyle, reduce: bool) -> Self {
        if reduce {
            return GlassMaterial::Classic;
        }
        match look {
            LookStyle::Sequoia => GlassMaterial::Classic,
            LookStyle::Tahoe => GlassMaterial::Liquid,
            LookStyle::GoldenGate => GlassMaterial::Frosted,
        }
    }
}

/// Warna bar. `wallpaper` = luminans wallpaper di bawah bar (hanya untuk latar "none").
pub fn bar_look(
    theme: &Theme,
    look: &Appearance,
    text: &config::Text,
    saver: bool,
    wallpaper: Option<f32>,
) -> BarLook {
    let text_for = |dark: bool| match text.color {
        Paint::Fixed(c) => (c, text.opacity.unwrap_or(0.92)),
        Paint::Auto if dark => (WHITE, text.opacity.unwrap_or(0.92)),
        Paint::Auto => (BLACK, text.opacity.unwrap_or(0.85)),
    };
    let liquid = look.look != LookStyle::Sequoia;
    // Tahoe/Golden Gate dengan latar (acrylic/mica dipaksa): hanya benang putih tipis di bawah.
    let border = |text: Rgb, dark: bool| match look.border_color {
        _ if look.border_opacity <= 0.0 && liquid => (WHITE, if dark { 0.08 } else { 0.18 }),
        Paint::Fixed(c) => (c, look.border_opacity),
        Paint::Auto => (text, look.border_opacity),
    };
    let highlight = |dark: bool| match look.highlight_opacity {
        a if a > 0.0 => a,
        _ if dark => 0.20,
        _ => 0.10,
    };
    let fixed = match look.color {
        Paint::Fixed(c) => Some((c, look.opacity.unwrap_or(0.38))),
        Paint::Auto => None,
    };

    if let Some(hc) = theme.contrast {
        let dark = luminance(hc.window) < 0.5;
        return BarLook {
            material: Material::Solid,
            dark,
            fill: (hc.window, 1.0),
            text: (hc.text, 1.0),
            border: (hc.text, 1.0),
            highlight: 0.25,
            capsule: false,
        };
    }
    if look.effective_backdrop() == Backdrop::None {
        // Tanpa latar: teks putih kalau wallpaper di bawah bar cukup gelap (< 0.72), atau
        // tetap putih/hitam sesuai pilihan pengguna.
        let dark = match look.clear_text {
            config::ClearText::White => true,
            config::ClearText::Black => false,
            config::ClearText::Auto => wallpaper.map_or(theme.dark, |l| l < 0.72),
        };
        // Liquid Glass tanpa latar: putih 96% / hitam 90% (lebih tegas).
        let text = match text.color {
            Paint::Auto if liquid && text.opacity.is_none() => {
                if dark {
                    (WHITE, 0.96)
                } else {
                    (BLACK, 0.90)
                }
            }
            _ => text_for(dark),
        };
        return BarLook {
            material: Material::Clear,
            dark,
            fill: (BLACK, 0.0),
            text,
            // Tanpa latar: tidak ada garis bawah (kecuali diminta lewat border_opacity).
            border: if liquid && look.border_opacity <= 0.0 {
                (WHITE, 0.0)
            } else {
                border(text.0, dark)
            },
            highlight: highlight(dark),
            capsule: liquid,
        };
    }
    let dark = match fixed {
        Some((c, _)) => luminance(c) < 0.5,
        None => theme.dark,
    };
    let text = text_for(dark);
    if !theme.transparency || saver {
        let solid = match fixed {
            Some((c, _)) => c,
            None if dark => Rgb(0x26, 0x24, 0x23),
            None => Rgb(0xEB, 0xEB, 0xED),
        };
        return BarLook {
            material: Material::Solid,
            dark,
            fill: (solid, 1.0),
            text,
            border: border(text.0, dark),
            highlight: highlight(dark),
            capsule: liquid,
        };
    }
    let alpha = |a: f32| glass_alpha(a, look.transparency, look.reduce_transparency);
    let (material, fill) = match look.effective_backdrop() {
        Backdrop::Mica => {
            let veil = if dark {
                (Rgb(15, 15, 18), 0.18)
            } else {
                (WHITE, 0.26)
            };
            (Material::Mica, fixed.map_or(veil, |(c, a)| (c, alpha(a))))
        }
        _ => {
            // Acrylic: #141414 25% / #F4F4F4 33% langsung sebagai warna acrylic, tanpa
            // selubung (diukur: bar ≈ 0.7 × latar). Tema liquid dengan latar dipaksa: separuhnya.
            let (tint, a) = fixed.unwrap_or(if dark {
                (Rgb(0x14, 0x14, 0x14), 0x40 as f32 / 255.0)
            } else {
                (Rgb(0xF4, 0xF4, 0xF4), 0x55 as f32 / 255.0)
            });
            let a = if liquid && fixed.is_none() {
                a * 0.5
            } else {
                a
            };
            (Material::Acrylic(tint, alpha(a)), (BLACK, 0.0))
        }
    };
    BarLook {
        material,
        dark,
        fill,
        text,
        border: border(text.0, dark),
        highlight: highlight(dark),
        capsule: liquid,
    }
}

/// Tint dasar menu dropdown per material (sebelum "Glass transparency"). Sequoia 80% polos;
/// Tahoe kaca jernih (tint tipis, latar tembus); Golden Gate kaca susu (pekat dan lebih terang).
pub fn menu_tint(glass_on: bool, dark: bool, mat: GlassMaterial) -> (Rgb, f32) {
    match (glass_on, dark, mat) {
        (true, true, GlassMaterial::Liquid) => (Rgb(40, 40, 44), 0.52),
        (true, false, GlassMaterial::Liquid) => (Rgb(250, 250, 252), 0.48),
        (true, true, GlassMaterial::Frosted) => (Rgb(68, 66, 66), 0.92),
        (true, false, GlassMaterial::Frosted) => (Rgb(250, 247, 242), 0.92),
        (true, true, GlassMaterial::Classic) => (Rgb(43, 43, 46), 0.80),
        (true, false, GlassMaterial::Classic) => (Rgb(246, 246, 246), 0.80),
        (false, true, _) => (Rgb(36, 36, 38), 1.0),
        (false, false, _) => (Rgb(235, 235, 237), 1.0),
    }
}

/// Tint dasar panel status/kontrol per material (sebelum "Glass transparency").
pub fn panel_tint(glass_on: bool, dark: bool, mat: GlassMaterial) -> (Rgb, f32) {
    match (glass_on, dark, mat) {
        (true, true, GlassMaterial::Liquid) => (Rgb(33, 33, 36), 0.42),
        (true, false, GlassMaterial::Liquid) => (Rgb(255, 255, 255), 0.46),
        (true, true, GlassMaterial::Frosted) => (Rgb(66, 64, 64), 0.88),
        (true, false, GlassMaterial::Frosted) => (Rgb(250, 248, 244), 0.90),
        (true, true, GlassMaterial::Classic) => (Rgb(43, 43, 46), 0.80),
        (true, false, GlassMaterial::Classic) => (Rgb(246, 246, 246), 0.80),
        (false, true, _) => (Rgb(36, 36, 38), 1.0),
        (false, false, _) => (Rgb(235, 235, 237), 1.0),
    }
}

/// Warna menu dropdown.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct MenuLook {
    pub dark: bool,
    /// Blur DWM di belakang lapisan warna.
    pub blur: bool,
    pub glass: GlassMaterial,
    pub tint: (Rgb, f32),
    pub text: (Rgb, f32),
    pub disabled: (Rgb, f32),
    pub secondary: (Rgb, f32),
    pub separator: (Rgb, f32),
    pub border: (Rgb, f32),
    pub highlight: (Rgb, f32),
    pub highlight_text: Rgb,
    /// Opasitas bayangan (0 = tanpa bayangan).
    pub shadow: f32,
}

pub fn menu_look(theme: &Theme, look: &Appearance, menu: &config::Menu, saver: bool) -> MenuLook {
    let shadow = if menu.shadow { 0.30 } else { 0.0 };
    if let Some(hc) = theme.contrast {
        return MenuLook {
            dark: luminance(hc.window) < 0.5,
            blur: false,
            glass: GlassMaterial::Classic,
            tint: (hc.window, 1.0),
            text: (hc.text, 1.0),
            disabled: (hc.disabled, 1.0),
            secondary: (hc.text, 1.0),
            separator: (hc.text, 1.0),
            border: (hc.text, 1.0),
            highlight: (hc.highlight, 1.0),
            highlight_text: hc.highlight_text,
            shadow,
        };
    }
    let dark = theme.dark;
    let ink = if dark { WHITE } else { BLACK };
    let glass_on = theme.transparency && !saver;
    let mat = if glass_on {
        GlassMaterial::from_look(look.look, look.reduce_transparency)
    } else {
        GlassMaterial::Classic
    };
    let tint = (
        menu_tint(glass_on, dark, mat).0,
        glass_alpha(
            menu_tint(glass_on, dark, mat).1,
            look.transparency,
            look.reduce_transparency,
        ),
    );
    let blue = if dark {
        (Rgb(0, 122, 255), 0.72)
    } else {
        (Rgb(82, 148, 245), 1.0)
    };
    let highlight = match menu.highlight {
        Highlight::Blue => blue,
        Highlight::Accent => (theme.accent, blue.1),
        Highlight::Fixed(c) => (c, blue.1),
    };
    let separator = (ink, if dark { 0.12 } else { 0.10 });
    MenuLook {
        dark,
        blur: glass_on && menu.blur && tint.1 < 1.0,
        glass: mat,
        tint,
        text: (ink, if dark { 0.92 } else { 0.88 }),
        disabled: crate::tokens::disabled(ink),
        // Kaca Tahoe lebih bening (P2): teks sekunder terang sedikit dipertebal agar terbaca.
        secondary: (
            ink,
            if !dark && mat == GlassMaterial::Liquid {
                0.55
            } else {
                0.40
            },
        ),
        separator,
        border: separator,
        highlight,
        // Biru/kustom: putih seperti semula. Aksen Windows: putih/hitam menurut latar efektif
        // (aksen dicampur ke warna kaca menu).
        highlight_text: match menu.highlight {
            Highlight::Accent => text_on(blend(highlight.0, tint.0, highlight.1)),
            _ => WHITE,
        },
        shadow,
    }
}

/// Warna panel status (Baterai, Suara, dan panel berikutnya: Wi-Fi, Bluetooth, Pusat Kontrol).
/// Angka Sequoia dari spesifikasi 2.2 dan 3.6.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PanelLook {
    pub dark: bool,
    pub blur: bool,
    pub glass: GlassMaterial,
    pub tint: (Rgb, f32),
    pub text: (Rgb, f32),
    pub secondary: (Rgb, f32),
    /// Teks/ikon nonaktif (`tokens::DISABLED_ALPHA`; kontras tinggi: warna GrayText).
    pub disabled: (Rgb, f32),
    pub separator: (Rgb, f32),
    pub hover: (Rgb, f32),
    /// Biru aksen (0.04, 0.52, 1.0), atau aksen pengguna / kontras tinggi.
    pub accent: Rgb,
    pub accent_text: Rgb,
    /// Tepi luar (gelap) dan tepi dalam (terang tipis) ala Sequoia.
    pub border_outer: (Rgb, f32),
    pub border_inner: (Rgb, f32),
    pub shadow: f32,
    /// Pusat Kontrol Tahoe/Golden Gate: modul kaca terpisah tanpa wadah (diatur oleh bar).
    pub floating: bool,
}

/// Opasitas teks sekunder panel (perkiraan kontras >= 4.5:1 di atas kaca gelap/terang pekat).
pub fn secondary_alpha(dark: bool, mat: GlassMaterial) -> f32 {
    match (dark, mat) {
        (true, _) => 0.62,
        (false, GlassMaterial::Liquid) => 0.62,
        (false, _) => 0.60,
    }
}

pub fn panel_look(theme: &Theme, look: &Appearance, menu: &config::Menu, saver: bool) -> PanelLook {
    let shadow = if menu.shadow { 0.30 } else { 0.0 };
    if let Some(hc) = theme.contrast {
        return PanelLook {
            dark: luminance(hc.window) < 0.5,
            blur: false,
            glass: GlassMaterial::Classic,
            tint: (hc.window, 1.0),
            text: (hc.text, 1.0),
            secondary: (hc.disabled, 1.0),
            disabled: (hc.disabled, 1.0),
            separator: (hc.text, 1.0),
            hover: (hc.highlight, 0.30),
            accent: hc.highlight,
            accent_text: hc.highlight_text,
            border_outer: (hc.text, 1.0),
            border_inner: (hc.text, 0.0),
            shadow,
            floating: false,
        };
    }
    let dark = theme.dark;
    let ink = if dark { WHITE } else { BLACK };
    let glass_on = theme.transparency && !saver;
    let mat = if glass_on {
        GlassMaterial::from_look(look.look, look.reduce_transparency)
    } else {
        GlassMaterial::Classic
    };
    let tint = panel_tint(glass_on, dark, mat);
    let tint = (
        tint.0,
        glass_alpha(tint.1, look.transparency, look.reduce_transparency),
    );
    let accent = match menu.highlight {
        Highlight::Blue => BLUE_ACCENT,
        Highlight::Accent => theme.accent,
        Highlight::Fixed(c) => c,
    };
    PanelLook {
        dark,
        blur: glass_on && menu.blur && tint.1 < 1.0,
        glass: mat,
        tint,
        text: (ink, if dark { 0.92 } else { 0.86 }),
        secondary: (ink, secondary_alpha(dark, mat)),
        disabled: crate::tokens::disabled(ink),
        separator: (ink, if dark { 0.12 } else { 0.10 }),
        hover: (ink, if dark { 0.10 } else { 0.07 }),
        accent,
        accent_text: match menu.highlight {
            Highlight::Accent => text_on(accent),
            _ => WHITE,
        },
        border_outer: (BLACK, if dark { 0.45 } else { 0.12 }),
        border_inner: (
            WHITE,
            match (dark, mat) {
                (true, GlassMaterial::Classic) => 0.14,
                (false, GlassMaterial::Classic) => 0.50,
                (true, GlassMaterial::Frosted) => 0.16,
                (false, GlassMaterial::Frosted) => 0.55,
                (true, _) => 0.24,
                (false, _) => 0.72,
            },
        ),
        shadow,
        floating: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn slider() {
        assert!(close(glass_alpha(0.8, 0.5, false), 0.8));
        assert!(close(glass_alpha(0.8, 0.0, false), 0.2));
        assert!(close(glass_alpha(0.8, 0.25, false), 0.8 * 0.625));
        assert!(close(glass_alpha(0.8, 1.0, false), 0.8 + 0.2 * 0.7));
        assert!(close(glass_alpha(0.25, 0.5, true), 0.97));
        assert!(close(glass_alpha(0.99, 0.5, true), 0.99));
    }

    fn appearance() -> Appearance {
        Appearance::default()
    }

    #[test]
    fn bar_dark_and_light() {
        let text = config::Text::default();
        let dark = Theme::default();
        let b = bar_look(&dark, &appearance(), &text, false, None);
        assert_eq!(
            b.material,
            Material::Acrylic(Rgb(0x14, 0x14, 0x14), 64.0 / 255.0)
        );
        assert_eq!(b.fill.1, 0.0);
        assert_eq!(b.text, (WHITE, 0.92));
        assert_eq!((b.highlight, b.border.1), (0.20, 0.0));

        let light = Theme {
            dark: false,
            ..dark
        };
        let b = bar_look(&light, &appearance(), &text, false, None);
        assert_eq!(
            b.material,
            Material::Acrylic(Rgb(0xF4, 0xF4, 0xF4), 85.0 / 255.0)
        );
        assert_eq!(b.fill.1, 0.0);
        assert_eq!(b.text, (BLACK, 0.85));
        assert_eq!(b.highlight, 0.10);
    }

    #[test]
    fn bar_glass_follows_transparency() {
        let text = config::Text::default();
        let at = |t: f32| {
            let a = Appearance {
                transparency: t,
                ..appearance()
            };
            match bar_look(&Theme::default(), &a, &text, false, None).material {
                Material::Acrylic(_, a) => a,
                m => panic!("{m:?}"),
            }
        };
        assert!(at(0.0) < at(0.5) && at(0.5) < at(1.0));
        assert!(close(at(0.5), 64.0 / 255.0));
        // Tahoe dengan latar dipaksa: acrylic separuh lebih bening.
        let tahoe = Appearance {
            look: LookStyle::Tahoe,
            backdrop: Backdrop::Acrylic,
            ..appearance()
        };
        let b = bar_look(&Theme::default(), &tahoe, &text, false, None);
        assert_eq!(
            b.material,
            Material::Acrylic(Rgb(0x14, 0x14, 0x14), 32.0 / 255.0)
        );
    }

    #[test]
    fn bar_fallbacks() {
        let text = config::Text::default();
        let opaque = Theme {
            transparency: false,
            ..Theme::default()
        };
        let b = bar_look(&opaque, &appearance(), &text, false, None);
        assert_eq!(
            (b.material, b.fill),
            (Material::Solid, (Rgb(0x26, 0x24, 0x23), 1.0))
        );
        let b = bar_look(&Theme::default(), &appearance(), &text, true, None);
        assert_eq!(b.material, Material::Solid);

        let contrast = Theme {
            contrast: Some(Contrast {
                window: WHITE,
                text: BLACK,
                highlight: Rgb(0, 0, 255),
                highlight_text: WHITE,
                disabled: Rgb(128, 128, 128),
            }),
            ..Theme::default()
        };
        let b = bar_look(&contrast, &appearance(), &text, false, None);
        assert_eq!(
            (b.fill, b.text, b.dark),
            ((WHITE, 1.0), (BLACK, 1.0), false)
        );

        // Tanpa latar: teks ikut wallpaper.
        let clear = Appearance {
            backdrop: Backdrop::None,
            ..appearance()
        };
        let b = bar_look(&Theme::default(), &clear, &text, false, Some(0.9));
        assert_eq!((b.material, b.text.0), (Material::Clear, BLACK));
        let b = bar_look(&Theme::default(), &clear, &text, false, Some(0.5));
        assert_eq!(b.text.0, WHITE);

        // Pilihan tetap mengabaikan latar; latar lain tidak terpengaruh pilihan ini.
        for (choice, want) in [
            (config::ClearText::White, WHITE),
            (config::ClearText::Black, BLACK),
        ] {
            let fixed = Appearance {
                clear_text: choice,
                ..clear.clone()
            };
            for lum in [Some(0.0), Some(1.0), None] {
                let b = bar_look(&Theme::default(), &fixed, &text, false, lum);
                assert_eq!(
                    (b.text.0, b.dark),
                    (want, want == WHITE),
                    "{choice:?} {lum:?}"
                );
            }
            let acrylic = Appearance {
                backdrop: Backdrop::Acrylic,
                clear_text: choice,
                ..appearance()
            };
            let plain = Appearance {
                backdrop: Backdrop::Acrylic,
                ..appearance()
            };
            assert_eq!(
                bar_look(&Theme::default(), &acrylic, &text, false, None),
                bar_look(&Theme::default(), &plain, &text, false, None)
            );
        }
    }

    #[test]
    fn bar_fixed_colors() {
        let old = Appearance {
            color: Paint::Fixed(Rgb(0x14, 0x14, 0x14)),
            opacity: Some(0.38),
            ..appearance()
        };
        let text = config::Text {
            color: Paint::Fixed(Rgb(0xF5, 0xF5, 0xF7)),
            ..config::Text::default()
        };
        let light = Theme {
            dark: false,
            ..Theme::default()
        };
        // Warna tetap menang atas tema; tanpa selubung, seperti versi lama.
        let b = bar_look(&light, &old, &text, false, None);
        assert_eq!(b.material, Material::Acrylic(Rgb(0x14, 0x14, 0x14), 0.38));
        assert_eq!(b.fill.1, 0.0);
        assert_eq!(b.text, (Rgb(0xF5, 0xF5, 0xF7), 0.92));
        assert!(b.dark);
    }

    #[test]
    fn menus() {
        let m = config::Menu::default();
        let dark = menu_look(&Theme::default(), &appearance(), &m, false);
        assert_eq!(dark.tint, (Rgb(43, 43, 46), 0.80));
        assert_eq!(dark.highlight, (Rgb(0, 122, 255), 0.72));
        assert_eq!(
            (dark.text.1, dark.separator.1, dark.shadow),
            (0.92, 0.12, 0.30)
        );
        assert!(dark.blur);
        let light_theme = Theme {
            dark: false,
            ..Theme::default()
        };
        let light = menu_look(&light_theme, &appearance(), &m, false);
        assert_eq!(light.tint, (Rgb(246, 246, 246), 0.80));
        assert_eq!(light.highlight, (Rgb(82, 148, 245), 1.0));
        assert_eq!((light.text, light.separator.1), ((BLACK, 0.88), 0.10));
        let solid = menu_look(&Theme::default(), &appearance(), &m, true);
        assert_eq!((solid.tint, solid.blur), ((Rgb(36, 36, 38), 1.0), false));
        let accent = config::Menu {
            highlight: Highlight::Accent,
            ..m
        };
        let a = menu_look(&Theme::default(), &appearance(), &accent, false);
        assert_eq!(a.highlight.0, Theme::default().accent);
    }

    #[test]
    fn panels() {
        let m = config::Menu::default();
        let dark = panel_look(&Theme::default(), &appearance(), &m, false);
        assert_eq!(dark.tint, (Rgb(43, 43, 46), 0.80));
        assert_eq!(dark.text, (WHITE, 0.92));
        assert_eq!(dark.secondary, (WHITE, 0.62));
        assert_eq!(dark.hover, (WHITE, 0.10));
        assert_eq!(dark.accent, Rgb(10, 133, 255));
        assert_eq!(dark.border_outer, (BLACK, 0.45));
        assert_eq!(dark.border_inner, (WHITE, 0.14));
        assert!(dark.blur);

        let light_theme = Theme {
            dark: false,
            ..Theme::default()
        };
        let light = panel_look(&light_theme, &appearance(), &m, false);
        assert_eq!(light.tint, (Rgb(246, 246, 246), 0.80));
        assert_eq!(light.text, (BLACK, 0.86));
        assert_eq!(light.secondary, (BLACK, 0.60));
        assert_eq!(light.hover, (BLACK, 0.07));
        assert_eq!(light.border_outer, (BLACK, 0.12));
        assert_eq!(light.border_inner, (WHITE, 0.50));
    }

    #[test]
    fn text_on_accent_follows_contrast() {
        // (aksen, teks yang diharapkan): gelap -> putih, terang -> hitam, tengah condong ke putih.
        let table = [
            (Rgb(0, 0, 0), WHITE),
            (Rgb(10, 133, 255), WHITE),  // biru bawaan
            (Rgb(0, 120, 215), WHITE),   // aksen Windows klasik (putih 4.5:1)
            (Rgb(128, 128, 128), WHITE), // abu tengah (putih 3.95:1)
            (Rgb(0, 153, 188), BLACK),   // teal terang (putih < 3.5:1)
            (Rgb(150, 150, 150), BLACK), // abu lebih terang
            (Rgb(255, 185, 0), BLACK),   // emas
            (Rgb(255, 255, 255), BLACK),
        ];
        for (bg, want) in table {
            assert_eq!(text_on(bg), want, "{bg:?}");
        }
        assert!(close(contrast_ratio(WHITE, BLACK), 21.0));
        assert!(close(contrast_ratio(BLACK, BLACK), 1.0));
        assert_eq!(blend(Rgb(200, 100, 0), Rgb(0, 0, 0), 0.5), Rgb(100, 50, 0));
        assert_eq!(blend(Rgb(9, 9, 9), Rgb(0, 0, 0), 1.0), Rgb(9, 9, 9));
    }

    #[test]
    fn accent_text_depends_only_on_the_accent_mode() {
        let light_accent = Theme {
            accent: Rgb(255, 185, 0),
            ..Theme::default()
        };
        let pick = |h: Highlight| config::Menu {
            highlight: h,
            ..config::Menu::default()
        };
        // Windows Accent terang: teks hitam di panel dan di sorotan menu (terang: aksen utuh).
        let panel = panel_look(
            &light_accent,
            &appearance(),
            &pick(Highlight::Accent),
            false,
        );
        assert_eq!((panel.accent, panel.accent_text), (Rgb(255, 185, 0), BLACK));
        let light_menu = Theme {
            dark: false,
            ..light_accent
        };
        let menu = menu_look(&light_menu, &appearance(), &pick(Highlight::Accent), false);
        assert_eq!(menu.highlight_text, BLACK);
        // Aksen gelap: tetap putih.
        let dark_accent = Theme {
            accent: Rgb(0, 90, 158),
            ..Theme::default()
        };
        let p2 = panel_look(&dark_accent, &appearance(), &pick(Highlight::Accent), false);
        assert_eq!(p2.accent_text, WHITE);
        // Biru bawaan dan warna kustom: selalu putih, walau warnanya terang.
        for h in [Highlight::Blue, Highlight::Fixed(Rgb(255, 255, 0))] {
            let p = panel_look(&light_accent, &appearance(), &pick(h), false);
            let m = menu_look(&light_menu, &appearance(), &pick(h), false);
            assert_eq!((p.accent_text, m.highlight_text), (WHITE, WHITE));
        }
        assert_eq!(
            panel_look(
                &Theme::default(),
                &appearance(),
                &pick(Highlight::Blue),
                false
            )
            .accent,
            BLUE_ACCENT
        );
    }

    #[test]
    fn three_looks_have_distinct_tints() {
        use GlassMaterial::*;
        let lum = |c: Rgb| c.0 as u32 + c.1 as u32 + c.2 as u32;
        for dark in [true, false] {
            for tint in [menu_tint, panel_tint] {
                let (c, t, g) = (
                    tint(true, dark, Classic),
                    tint(true, dark, Liquid),
                    tint(true, dark, Frosted),
                );
                assert!(c != t && t != g && c != g);
                // Tahoe paling bening, Sequoia di tengah, Golden Gate paling pekat.
                assert!(
                    t.1 < c.1 - 0.15,
                    "Tahoe lebih bening dari Sequoia: {t:?} {c:?}"
                );
                assert!(
                    g.1 > c.1 + 0.05,
                    "Golden Gate lebih pekat dari Sequoia: {g:?} {c:?}"
                );
                assert!(g.1 > t.1 + 0.30);
            }
        }
        // Mode gelap: Golden Gate lebih terang (susu) daripada Tahoe.
        assert!(lum(menu_tint(true, true, Frosted).0) > lum(menu_tint(true, true, Liquid).0) + 60);
        assert!(
            lum(panel_tint(true, true, Frosted).0) > lum(panel_tint(true, true, Liquid).0) + 60
        );
    }

    #[test]
    fn looks_map_to_distinct_materials_and_radii() {
        use crate::menu::alert::radius_for;
        use GlassMaterial::*;
        assert_eq!(GlassMaterial::from_look(LookStyle::Sequoia, false), Classic);
        assert_eq!(GlassMaterial::from_look(LookStyle::Tahoe, false), Liquid);
        assert_eq!(
            GlassMaterial::from_look(LookStyle::GoldenGate, false),
            Frosted
        );
        // Kurangi transparansi mengembalikan semua ke kaca klasik.
        assert_eq!(GlassMaterial::from_look(LookStyle::Tahoe, true), Classic);
        assert!(radius_for(Liquid) > radius_for(Frosted));
        assert!(radius_for(Frosted) > radius_for(Classic));
    }

    #[test]
    fn secondary_text_stays_readable_on_glass() {
        for dark in [true, false] {
            for mat in [
                GlassMaterial::Classic,
                GlassMaterial::Liquid,
                GlassMaterial::Frosted,
            ] {
                assert!(secondary_alpha(dark, mat) >= 0.60, "{dark} {mat:?}");
            }
        }
        // Teks utama tetap lebih kuat daripada sekunder.
        let l = panel_look(
            &Theme::default(),
            &appearance(),
            &config::Menu::default(),
            false,
        );
        assert!(l.text.1 > l.secondary.1);
    }
}
