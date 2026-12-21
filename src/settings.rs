//! Jendela Pengaturan bawaan wictop (Direct2D murni, tanpa WebView/Electron; spesifikasi 5.1–5.4).
//! Dibangun saat dibuka dan dihancurkan penuh saat ditutup (0% CPU & 0 RAM tambahan saat tertutup).
//! Setiap perubahan langsung disimpan ke `config.toml` (menjaga komentar pengguna) dan diterapkan
//! secara langsung ke bar & pill lewat pesan `WM_RELOAD_CONFIG`.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::fs;
use std::rc::Rc;

use windows::core::{w, BOOL, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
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
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::ValidateRect;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_numerics::Vector2;

use crate::autostart;
use crate::config::{
    Backdrop, ClockPlace, Config, FocusVisibility, LookStyle, PillStyle, Rgb, TempUnit,
    Theme as CfgTheme, TrayMode,
};
use crate::frame;
use crate::pill::spring::Spring;
use crate::render::{color, font_family, Canvas, Gpu};
use crate::system;
use crate::theme;

pub const CLASS: PCWSTR = w!("WictopSettings");
const DEFAULT_W: i32 = 715;
const DEFAULT_H: i32 = 640;
const SIDEBAR_W: f32 = 200.0;
const PAD: f32 = 20.0;
const GROUP_RADIUS: f32 = 8.0;
const GROUP_GAP: f32 = 11.0;
const ROW_H: f32 = 42.0;
/// Baris pemilih gaya: judul + tiga kartu pratinjau dengan label.
const PICKER_ROW_H: f32 = 168.0;
const PICKER_GAP: f32 = 12.0;
const PREVIEW_RADIUS: f32 = 8.0;
const LOOKS: [(LookStyle, &str); 3] = [
    (LookStyle::Sequoia, "Sequoia"),
    (LookStyle::Tahoe, "Tahoe"),
    (LookStyle::GoldenGate, "Golden Gate"),
];
const TOGGLE_W: f32 = 38.0;
const TOGGLE_H: f32 = 22.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    Bar,
    Island,
    Appearance,
    General,
}

const PAGES: [(Page, &str, &str); 4] = [
    (Page::Bar, "\u{E713}", "Menu Bar"),
    (Page::Island, "\u{E7F4}", "Dynamic Island"),
    (Page::Appearance, "\u{E790}", "Appearance"),
    (Page::General, "\u{E753}", "Weather & General"),
];

#[derive(Clone, Debug)]
enum Control {
    Toggle {
        on: bool,
        section: &'static str,
        key: &'static str,
    },
    Cycle {
        label: &'static str,
        next_toml: &'static str,
        section: &'static str,
        key: &'static str,
    },
    Autostart {
        on: bool,
    },
    OpenConfig,
    /// Tiga kartu pratinjau gaya visual; klik kartu memilih gaya itu.
    LookPicker {
        current: LookStyle,
    },
}

#[derive(Clone, Debug)]
struct SettingRow {
    title: &'static str,
    subtitle: &'static str,
    control: Control,
}

struct SettingGroup {
    header: &'static str,
    rows: Vec<SettingRow>,
}

struct HitItem {
    rect: D2D_RECT_F,
    kind: HitKind,
}

#[derive(Clone, Debug)]
enum HitKind {
    Page(Page),
    Control(Control),
}

struct Fonts {
    app: IDWriteTextFormat,
    page_title: IDWriteTextFormat,
    section: IDWriteTextFormat,
    row: IDWriteTextFormat,
    sub: IDWriteTextFormat,
    pill: IDWriteTextFormat,
    icon: IDWriteTextFormat,
}

impl Fonts {
    fn new(family: &str) -> windows::core::Result<Self> {
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let text = font_family(&factory, family, "Segoe UI");
            let icons = font_family(&factory, "Segoe Fluent Icons", "Segoe MDL2 Assets");
            let mk = |fam: &HSTRING, w: DWRITE_FONT_WEIGHT, sz: f32, al: DWRITE_TEXT_ALIGNMENT| {
                let f = factory.CreateTextFormat(
                    fam,
                    None,
                    w,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    sz,
                    w!(""),
                )?;
                f.SetTextAlignment(al)?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                let ell = factory.CreateEllipsisTrimmingSign(&f)?;
                let trim = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    ..Default::default()
                };
                f.SetTrimming(&trim, &ell)?;
                Ok::<_, windows::core::Error>(f)
            };
            Ok(Self {
                app: mk(
                    &text,
                    DWRITE_FONT_WEIGHT_BOLD,
                    16.0,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?,
                page_title: mk(
                    &text,
                    DWRITE_FONT_WEIGHT_BOLD,
                    19.0,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?,
                section: mk(
                    &text,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    11.5,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?,
                row: mk(
                    &text,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    13.0,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?,
                sub: mk(
                    &text,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    11.0,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?,
                pill: mk(
                    &text,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    12.0,
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                )?,
                icon: mk(
                    &icons,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    14.0,
                    DWRITE_TEXT_ALIGNMENT_CENTER,
                )?,
            })
        }
    }
}

struct State {
    hwnd: HWND,
    owner: HWND,
    reload_msg: u32,
    gpu: Gpu,
    canvas: Option<Canvas>,
    fonts: Fonts,
    page: Page,
    scroll: f32,
    scroll_target: f32,
    content_h: f32,
    hits: Vec<HitItem>,
    hover_idx: Option<usize>,
    dark: bool,
    accent: Rgb,
    config: Config,
    /// Baris halaman aktif; dibangun ulang hanya saat halaman, config, atau autostart berubah
    /// (bukan tiap frame animasi: halaman General membaca registry autostart).
    groups: Vec<SettingGroup>,
    /// Animasi halus: posisi pil sidebar, fade+slide halaman, posisi tiap sakelar, pulse tombol cycle.
    sidebar_y: Spring,
    page_anim: f32,
    toggles: HashMap<String, f32>,
    pulses: HashMap<String, f32>,
    animating: bool,
    last_tick: f64,
}

thread_local! {
    static WINDOW: RefCell<Option<Rc<RefCell<State>>>> = const { RefCell::new(None) };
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

/// Buka jendela Settings (atau fokuskan yang sudah terbuka).
pub fn open(owner: HWND, reload_msg: u32, gpu: &Gpu, config: &Config) {
    if let Some(hwnd) = WINDOW.with(|w| w.borrow().as_ref().map(|s| s.borrow().hwnd)) {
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
    let sys_theme = theme::read(config.appearance.theme);
    let dark = sys_theme.dark;

    // SAFETY: buat jendela overlapped standar terpusat di layar utama.
    let hwnd = unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            return;
        };
        let sw = GetSystemMetrics(SM_CXSCREEN);
        let sh = GetSystemMetrics(SM_CYSCREEN);
        let x = ((sw - DEFAULT_W) / 2).max(20);
        let y = ((sh - DEFAULT_H) / 2).max(36);
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP,
            CLASS,
            w!("wictop Settings"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            x,
            y,
            DEFAULT_W,
            DEFAULT_H,
            None,
            None,
            Some(module.into()),
            None,
        ) else {
            return;
        };
        let dm = BOOL::from(dark);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dm as *const BOOL as *const core::ffi::c_void,
            std::mem::size_of::<BOOL>() as u32,
        );
        hwnd
    };

    let fresh = Config::load().unwrap_or_default();
    let canvas = Canvas::new(gpu, hwnd).ok();
    let state = Rc::new(RefCell::new(State {
        hwnd,
        owner,
        reload_msg,
        gpu: gpu.clone(),
        canvas,
        fonts,
        page: Page::Bar,
        scroll: 0.0,
        scroll_target: 0.0,
        content_h: 0.0,
        hits: Vec::new(),
        hover_idx: None,
        dark,
        accent: sys_theme.accent,
        config: fresh,
        groups: Vec::new(),
        sidebar_y: Spring::at(70.0),
        page_anim: 1.0,
        toggles: HashMap::new(),
        pulses: HashMap::new(),
        animating: false,
        last_tick: 0.0,
    }));
    WINDOW.with(|w| *w.borrow_mut() = Some(state.clone()));
    state.borrow_mut().refresh_groups();
    state.borrow_mut().paint();
}

/// Tutup jendela Settings bila sedang terbuka (dipanggil saat wictop keluar).
pub fn close() {
    let hwnd = WINDOW.with(|w| w.borrow().as_ref().map(|s| s.borrow().hwnd));
    if let Some(h) = hwnd {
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

    fn client_size(&self) -> (f32, f32, u32, u32) {
        let mut r = RECT::default();
        // SAFETY: hwnd milik kita.
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut r);
        }
        let pw = (r.right - r.left).max(1) as u32;
        let ph = (r.bottom - r.top).max(1) as u32;
        let s = self.scale();
        (pw as f32 / s, ph as f32 / s, pw, ph)
    }

    fn refresh_groups(&mut self) {
        self.groups = self.build_groups();
    }

    fn build_groups(&self) -> Vec<SettingGroup> {
        let c = &self.config;
        match self.page {
            Page::Bar => vec![
                SettingGroup {
                    header: "MENU BAR ITEMS",
                    rows: vec![
                        toggle_row(
                            "Wi-Fi",
                            "Show Wi-Fi icon and panel",
                            c.items.wifi,
                            "items",
                            "wifi",
                        ),
                        toggle_row(
                            "Bluetooth",
                            "Show Bluetooth icon and panel",
                            c.items.bluetooth,
                            "items",
                            "bluetooth",
                        ),
                        SettingRow {
                            title: "Focus",
                            subtitle: "Show moon icon in menu bar",
                            control: match c.items.focus {
                                FocusVisibility::Always => Control::Cycle {
                                    label: "Always",
                                    next_toml: "\"when_active\"",
                                    section: "items",
                                    key: "focus",
                                },
                                FocusVisibility::WhenActive => Control::Cycle {
                                    label: "When Active",
                                    next_toml: "\"off\"",
                                    section: "items",
                                    key: "focus",
                                },
                                FocusVisibility::Off => Control::Cycle {
                                    label: "Off",
                                    next_toml: "\"always\"",
                                    section: "items",
                                    key: "focus",
                                },
                            },
                        },
                        toggle_row(
                            "Volume",
                            "Show sound icon and panel",
                            c.items.volume,
                            "items",
                            "volume",
                        ),
                        toggle_row(
                            "Battery",
                            "Show battery icon",
                            c.items.battery,
                            "items",
                            "battery",
                        ),
                        toggle_row(
                            "Battery Percentage",
                            "Show percentage beside icon",
                            c.items.battery_percent,
                            "items",
                            "battery_percent",
                        ),
                        toggle_row(
                            "Privacy Indicator",
                            "Green/orange dot for camera and mic",
                            c.items.privacy,
                            "items",
                            "privacy",
                        ),
                        toggle_row(
                            "App Menus",
                            "Show File, Edit, View, Window, Help",
                            c.items.app_menus,
                            "items",
                            "app_menus",
                        ),
                        toggle_row(
                            "Weather",
                            "Open-Meteo forecast (uses internet)",
                            c.items.weather,
                            "items",
                            "weather",
                        ),
                        toggle_row(
                            "Lyrics in Menu Bar",
                            "Show synced lyric line while playing",
                            c.items.lyrics,
                            "items",
                            "lyrics",
                        ),
                        SettingRow {
                            title: "Tray Icons",
                            subtitle: "Background apps (read-only)",
                            control: match c.items.tray_icons {
                                TrayMode::Hidden => Control::Cycle {
                                    label: "Hidden",
                                    next_toml: "\"grouped\"",
                                    section: "items",
                                    key: "tray_icons",
                                },
                                TrayMode::Grouped => Control::Cycle {
                                    label: "Grouped (»)",
                                    next_toml: "\"hidden\"",
                                    section: "items",
                                    key: "tray_icons",
                                },
                            },
                        },
                    ],
                },
                SettingGroup {
                    header: "BEHAVIOUR",
                    rows: vec![
                        toggle_row(
                            "Auto-hide Menu Bar",
                            "Reveal when pointer touches top edge",
                            c.bar.auto_hide,
                            "bar",
                            "auto_hide",
                        ),
                        toggle_row(
                            "Hide on Maximized Window",
                            "Return top strip when a window is maximized",
                            c.bar.hide_on_maximized,
                            "bar",
                            "hide_on_maximized",
                        ),
                        toggle_row(
                            "Show on All Displays",
                            "Reserve a bar on secondary monitors",
                            c.bar.all_monitors,
                            "bar",
                            "all_monitors",
                        ),
                    ],
                },
                SettingGroup {
                    header: "SYSTEM STATS",
                    rows: vec![
                        toggle_row(
                            "CPU Usage",
                            "Show CPU % cell in bar",
                            c.items.stats_cpu,
                            "items",
                            "stats_cpu",
                        ),
                        toggle_row(
                            "Memory Usage",
                            "Show RAM % cell in bar",
                            c.items.stats_mem,
                            "items",
                            "stats_mem",
                        ),
                        toggle_row(
                            "Disk Activity",
                            "Show SSD % cell in bar",
                            c.items.stats_disk,
                            "items",
                            "stats_disk",
                        ),
                        toggle_row(
                            "Network Speed",
                            "Show download/upload rate in bar",
                            c.items.stats_net,
                            "items",
                            "stats_net",
                        ),
                    ],
                },
            ],
            Page::Island => vec![
                SettingGroup {
                    header: "STYLE",
                    rows: vec![
                        toggle_row(
                            "Dynamic Island",
                            "Enable notch / island pill",
                            c.pill.enabled,
                            "pill",
                            "enabled",
                        ),
                        SettingRow {
                            title: "Pill Style",
                            subtitle: "Notch, floating Island, or Notification-only",
                            control: match c.pill.style {
                                PillStyle::Notch => Control::Cycle {
                                    label: "Notch",
                                    next_toml: "\"island\"",
                                    section: "pill",
                                    key: "style",
                                },
                                PillStyle::Island => Control::Cycle {
                                    label: "Island",
                                    next_toml: "\"notification\"",
                                    section: "pill",
                                    key: "style",
                                },
                                PillStyle::Notification => Control::Cycle {
                                    label: "Notification",
                                    next_toml: "\"notch\"",
                                    section: "pill",
                                    key: "style",
                                },
                            },
                        },
                        SettingRow {
                            title: "Clock Position",
                            subtitle: "Show the clock in the notch (Notch style only) or the bar",
                            control: match c.pill.clock {
                                ClockPlace::Notch => Control::Cycle {
                                    label: "Notch",
                                    next_toml: "\"bar\"",
                                    section: "pill",
                                    key: "clock",
                                },
                                ClockPlace::Bar => Control::Cycle {
                                    label: "Bar",
                                    next_toml: "\"notch\"",
                                    section: "pill",
                                    key: "clock",
                                },
                            },
                        },
                        toggle_row(
                            "Open on Hover",
                            "Expand panel after hovering 200 ms",
                            c.pill.open_on_hover,
                            "pill",
                            "open_on_hover",
                        ),
                    ],
                },
                SettingGroup {
                    header: "HUDS & ACTIVITY",
                    rows: vec![
                        toggle_row(
                            "Now Playing",
                            "Show media player and equalizer",
                            c.pill.media,
                            "pill",
                            "media",
                        ),
                        toggle_row(
                            "Volume HUD",
                            "Show volume changes in island",
                            c.pill.volume,
                            "pill",
                            "volume",
                        ),
                        toggle_row(
                            "Notifications",
                            "Show incoming Windows toasts",
                            c.pill.notifications,
                            "pill",
                            "notifications",
                        ),
                        toggle_row(
                            "Battery Alerts",
                            "Charger plug/unplug and low battery",
                            c.pill.battery,
                            "pill",
                            "battery",
                        ),
                        toggle_row(
                            "Brightness HUD",
                            "Show display brightness changes",
                            c.pill.brightness,
                            "pill",
                            "brightness",
                        ),
                        toggle_row(
                            "Caps Lock HUD",
                            "Show Caps Lock indicator",
                            c.pill.caps_lock,
                            "pill",
                            "caps_lock",
                        ),
                        toggle_row(
                            "Copied HUD",
                            "Show brief Copied badge",
                            c.pill.copied,
                            "pill",
                            "copied",
                        ),
                        toggle_row(
                            "Hide Windows Volume/Brightness OSD",
                            "Suppress built-in Windows volume & brightness popups",
                            c.pill.hide_windows_osd,
                            "pill",
                            "hide_windows_osd",
                        ),
                        toggle_row(
                            "Hide Windows Notification Banners",
                            "Handle toast popups directly in wictop instead",
                            c.pill.hide_windows_toasts,
                            "pill",
                            "hide_windows_toasts",
                        ),
                    ],
                },
                SettingGroup {
                    header: "ISLAND TABS",
                    rows: vec![
                        toggle_row(
                            "Timer Tab",
                            "Countdown presets and live ring",
                            c.pill.timer,
                            "pill",
                            "timer",
                        ),
                        toggle_row(
                            "Clipboard Tab",
                            "In-memory history (off = never reads clipboard)",
                            c.pill.clipboard,
                            "pill",
                            "clipboard",
                        ),
                        toggle_row(
                            "Shelf Tab",
                            "Drag-and-drop file reference shelf",
                            c.pill.shelf,
                            "pill",
                            "shelf",
                        ),
                        toggle_row(
                            "System Tab",
                            "CPU, RAM and network sparklines",
                            c.pill.system,
                            "pill",
                            "system",
                        ),
                        toggle_row(
                            "Lyrics in Player",
                            "Show synced lyrics inside island player",
                            c.pill.lyrics,
                            "pill",
                            "lyrics",
                        ),
                    ],
                },
            ],
            Page::Appearance => vec![SettingGroup {
                header: "STYLE & GLASS",
                rows: vec![
                    SettingRow {
                        title: "Visual Style",
                        subtitle: "Sequoia, Tahoe (clear Liquid Glass) or Golden Gate (frosted)",
                        control: Control::LookPicker {
                            current: c.appearance.look,
                        },
                    },
                    SettingRow {
                        title: "Theme",
                        subtitle: "Follow Windows or lock light/dark",
                        control: match c.appearance.theme {
                            CfgTheme::Auto => Control::Cycle {
                                label: "Auto",
                                next_toml: "\"dark\"",
                                section: "appearance",
                                key: "theme",
                            },
                            CfgTheme::Dark => Control::Cycle {
                                label: "Dark",
                                next_toml: "\"light\"",
                                section: "appearance",
                                key: "theme",
                            },
                            CfgTheme::Light => Control::Cycle {
                                label: "Light",
                                next_toml: "\"auto\"",
                                section: "appearance",
                                key: "theme",
                            },
                        },
                    },
                    SettingRow {
                        title: "Bar Backdrop",
                        subtitle: "Windows DWM material behind the bar",
                        control: match c.appearance.backdrop {
                            Backdrop::Auto => Control::Cycle {
                                label: "Auto",
                                next_toml: "\"acrylic\"",
                                section: "appearance",
                                key: "backdrop",
                            },
                            Backdrop::Acrylic => Control::Cycle {
                                label: "Acrylic",
                                next_toml: "\"mica\"",
                                section: "appearance",
                                key: "backdrop",
                            },
                            Backdrop::Mica => Control::Cycle {
                                label: "Mica",
                                next_toml: "\"none\"",
                                section: "appearance",
                                key: "backdrop",
                            },
                            Backdrop::None => Control::Cycle {
                                label: "None",
                                next_toml: "\"auto\"",
                                section: "appearance",
                                key: "backdrop",
                            },
                        },
                    },
                    toggle_row(
                        "Reduce Transparency",
                        "Opaque bar and menu surfaces",
                        c.appearance.reduce_transparency,
                        "appearance",
                        "reduce_transparency",
                    ),
                    toggle_row(
                        "Menu Blur",
                        "Composition backdrop blur on dropdowns & panels",
                        c.menu.blur,
                        "menu",
                        "blur",
                    ),
                    toggle_row(
                        "Menu Shadow",
                        "Soft drop shadow around popups",
                        c.menu.shadow,
                        "menu",
                        "shadow",
                    ),
                ],
            }],
            Page::General => vec![
                SettingGroup {
                    header: "WEATHER & LYRICS",
                    rows: vec![
                        SettingRow {
                            title: "Temperature Unit",
                            subtitle: "Celsius or Fahrenheit for weather bar & panel",
                            control: match c.weather.unit {
                                TempUnit::C => Control::Cycle {
                                    label: "Celsius (°C)",
                                    next_toml: "\"f\"",
                                    section: "weather",
                                    key: "unit",
                                },
                                TempUnit::F => Control::Cycle {
                                    label: "Fahrenheit (°F)",
                                    next_toml: "\"c\"",
                                    section: "weather",
                                    key: "unit",
                                },
                            },
                        },
                        toggle_row(
                            "Colored Weather Icons",
                            "Tint sun/rain/storm glyphs in Weather",
                            c.weather.colored_icons,
                            "weather",
                            "colored_icons",
                        ),
                        toggle_row(
                            "Online Lyrics (LRCLIB)",
                            "Query lrclib.net when no local .lrc exists",
                            c.lyrics.online,
                            "lyrics",
                            "online",
                        ),
                    ],
                },
                SettingGroup {
                    header: "APP",
                    rows: vec![
                        SettingRow {
                            title: "Start with Windows",
                            subtitle: "Register wictop in HKCU\\...\\Run",
                            control: Control::Autostart {
                                on: autostart::enabled(),
                            },
                        },
                        SettingRow {
                            title: "Edit config.toml",
                            subtitle: "Open raw configuration file in default editor",
                            control: Control::OpenConfig,
                        },
                    ],
                },
            ],
        }
    }

    /// "Tampilkan animasi di Windows" dimatikan: semua nilai langsung ke tujuan, tanpa detak frame.
    fn snap_anim(&mut self) {
        let target_y = 70.0
            + PAGES
                .iter()
                .position(|(p, _, _)| *p == self.page)
                .unwrap_or(0) as f32
                * 38.0;
        self.sidebar_y = Spring::at(target_y);
        self.page_anim = 1.0;
        self.scroll = self.scroll_target;
        for g in &self.groups {
            for row in &g.rows {
                if let Some((key, on)) = toggle_key_state(&row.control) {
                    self.toggles.insert(key, if on { 1.0 } else { 0.0 });
                }
            }
        }
        self.pulses.clear();
        self.paint();
    }

    fn start_anim(&mut self) {
        if crate::pill::reduced_motion() {
            self.snap_anim();
            return;
        }
        if !self.animating {
            self.animating = true;
            // Detak per vblank layar (mengikuti refresh rate), berhenti begitu animasi selesai.
            self.last_tick = frame::now_ms();
            frame::start(self.hwnd, "settings");
        }
    }

    fn tick_anim(&mut self) {
        // Maksimum ~60 fps: di layar 144/165 Hz jendela ini tidak perlu dilukis tiap vblank
        // (penuh CPU di WARP); waktu yang terlewat ikut terhitung di langkah berikutnya.
        if frame::now_ms() - self.last_tick < 15.0 {
            return;
        }
        let dt_ms = frame::step(&mut self.last_tick);
        let dt = dt_ms / 1000.0;
        let mut busy = false;

        // 1. Pegas pil sidebar.
        let target_y = 70.0
            + PAGES
                .iter()
                .position(|(p, _, _)| *p == self.page)
                .unwrap_or(0) as f32
                * 38.0;
        self.sidebar_y.target = target_y;
        if self.sidebar_y.step(dt_ms, 0.22, 0.85) {
            busy = true;
        }

        // 2. Transisi konten halaman (0 -> 1 dalam ~200 ms).
        if self.page_anim < 1.0 {
            self.page_anim = (self.page_anim + dt / 0.20).min(1.0);
            if self.page_anim < 1.0 {
                busy = true;
            }
        }

        // 3. Gulir halus.
        let scroll_diff = self.scroll_target - self.scroll;
        if scroll_diff.abs() > 0.3 {
            let k = 1.0 - (-dt * 18.0).exp();
            self.scroll += scroll_diff * k;
            busy = true;
        } else {
            self.scroll = self.scroll_target;
        }

        // 4. Animasi posisi sakelar (0 <-> 1 dalam ~165 ms).
        for g in &self.groups {
            for row in &g.rows {
                if let Some((key, on)) = toggle_key_state(&row.control) {
                    let target = if on { 1.0 } else { 0.0 };
                    let cur = self.toggles.entry(key).or_insert(target);
                    let diff = target - *cur;
                    if diff.abs() > 0.004 {
                        let k = 1.0 - (-dt * 20.0).exp();
                        *cur = (*cur + diff * k).clamp(0.0, 1.0);
                        if (target - *cur).abs() <= 0.004 {
                            *cur = target;
                        } else {
                            busy = true;
                        }
                    } else {
                        *cur = target;
                    }
                }
            }
        }

        // 5. Pulse tombol cycle / Open File (1 -> 0 dalam ~180 ms).
        self.pulses.retain(|_, v| {
            *v = (*v - dt / 0.18).max(0.0);
            if *v > 0.005 {
                busy = true;
                true
            } else {
                false
            }
        });

        trace::tick();
        if !busy {
            self.animating = false;
            frame::stop(self.hwnd);
            trace::flush();
        }
        self.paint();
    }

    fn apply_control(&mut self, ctrl: Control) {
        match ctrl {
            Control::Toggle { on, section, key } => {
                let id = format!("{section}.{key}");
                self.toggles.entry(id).or_insert(if on { 1.0 } else { 0.0 });
                let next = if on { "false" } else { "true" };
                self.write_and_reload(section, key, next);
                self.start_anim();
            }
            Control::Cycle {
                next_toml,
                section,
                key,
                ..
            } => {
                self.pulses.insert(format!("{section}.{key}"), 1.0);
                self.write_and_reload(section, key, next_toml);
                self.start_anim();
            }
            Control::Autostart { on } => {
                self.toggles
                    .entry("autostart".into())
                    .or_insert(if on { 1.0 } else { 0.0 });
                let _ = autostart::set(!on);
                self.refresh_groups();
                self.start_anim();
                self.paint();
            }
            Control::LookPicker { current } => {
                if current != self.config.appearance.look {
                    self.pulses.insert("appearance.look".into(), 1.0);
                    self.write_and_reload("appearance", "look", look_toml(current));
                    self.start_anim();
                }
            }
            Control::OpenConfig => {
                self.pulses.insert("open_config".into(), 1.0);
                self.start_anim();
                let path = Config::path();
                if let Some(s) = path.to_str() {
                    system::open(s, None);
                }
            }
        }
    }

    fn write_and_reload(&mut self, section: &str, key: &str, value: &str) {
        let path = Config::path();
        let existing = fs::read_to_string(&path).unwrap_or_default();
        let updated = update_toml_key(&existing, section, key, value);
        if fs::write(&path, updated).is_ok() {
            if let Ok(fresh) = Config::load() {
                let sys_theme = theme::read(fresh.appearance.theme);
                self.dark = sys_theme.dark;
                self.config = fresh;
                self.refresh_groups();
                // SAFETY: jendela milik kita.
                unsafe {
                    let dm = BOOL::from(self.dark);
                    let _ = DwmSetWindowAttribute(
                        self.hwnd,
                        DWMWA_USE_IMMERSIVE_DARK_MODE,
                        &dm as *const BOOL as *const core::ffi::c_void,
                        std::mem::size_of::<BOOL>() as u32,
                    );
                    let _ = PostMessageW(Some(self.owner), self.reload_msg, WPARAM(0), LPARAM(0));
                }
            }
        }
        self.paint();
    }

    fn paint(&mut self) {
        let t0 = std::time::Instant::now();
        self.paint_inner();
        trace::paint(t0.elapsed());
    }

    fn paint_inner(&mut self) {
        let (w, h, pw, ph) = self.client_size();
        let scale = self.scale();
        if self.canvas.is_none() {
            self.canvas = Canvas::new(&self.gpu, self.hwnd).ok();
        }
        for g in &self.groups {
            for row in &g.rows {
                if let Some((key, on)) = toggle_key_state(&row.control) {
                    self.toggles
                        .entry(key)
                        .or_insert(if on { 1.0 } else { 0.0 });
                }
            }
        }
        let mut hits = Vec::new();
        let mut total_h = 0.0f32;
        let dark = self.dark;
        let accent = self.accent;
        let active_page = self.page;
        let scroll = self.scroll;
        let hover_idx = self.hover_idx;
        let sidebar_y = self.sidebar_y.x;
        let page_anim = self.page_anim;
        let toggles = &self.toggles;
        let pulses = &self.pulses;
        let fonts = &self.fonts;

        let ok = if let Some(canvas) = self.canvas.as_mut() {
            canvas
                .frame(pw, ph, scale, |dc| {
                    draw_ui(
                        dc,
                        fonts,
                        w,
                        h,
                        dark,
                        accent,
                        active_page,
                        scroll,
                        hover_idx,
                        sidebar_y,
                        page_anim,
                        toggles,
                        pulses,
                        &self.groups,
                        &mut hits,
                        &mut total_h,
                    )
                })
                .is_ok()
        } else {
            false
        };
        if !ok {
            self.canvas = None;
        }
        self.hits = hits;
        self.content_h = total_h;
        let max_scroll = (self.content_h - h + 24.0).max(0.0);
        if self.scroll > max_scroll {
            self.scroll = max_scroll;
        }
        if self.scroll_target > max_scroll {
            self.scroll_target = max_scroll;
        }
    }

    fn hit_at(&self, x: f32, y: f32) -> Option<usize> {
        self.hits.iter().position(|it| {
            x >= it.rect.left && x <= it.rect.right && y >= it.rect.top && y <= it.rect.bottom
        })
    }

    fn click(&mut self, lparam: LPARAM) {
        let s = self.scale();
        let x = (lparam.0 & 0xFFFF) as i16 as f32 / s;
        let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / s;
        let Some(idx) = self.hit_at(x, y) else {
            return;
        };
        match self.hits[idx].kind.clone() {
            HitKind::Page(p) => {
                if self.page != p {
                    self.page = p;
                    self.refresh_groups();
                    self.scroll = 0.0;
                    self.scroll_target = 0.0;
                    self.page_anim = 0.0;
                    self.hover_idx = None;
                    self.start_anim();
                    self.paint();
                }
            }
            HitKind::Control(ctrl) => self.apply_control(ctrl),
        }
    }

    fn mouse_move(&mut self, lparam: LPARAM) {
        let s = self.scale();
        let x = (lparam.0 & 0xFFFF) as i16 as f32 / s;
        let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / s;
        let next = self.hit_at(x, y);
        if next != self.hover_idx {
            self.hover_idx = next;
            self.paint();
        }
    }

    fn wheel(&mut self, wparam: WPARAM) {
        let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32;
        let (_, h, _, _) = self.client_size();
        let max_scroll = (self.content_h - h + 24.0).max(0.0);
        let next = (self.scroll_target - (delta / 120.0) * 60.0).clamp(0.0, max_scroll);
        if (next - self.scroll_target).abs() > 0.5 {
            self.scroll_target = next;
            self.start_anim();
        }
    }
}

fn toggle_key_state(ctrl: &Control) -> Option<(String, bool)> {
    match ctrl {
        Control::Toggle { on, section, key } => Some((format!("{section}.{key}"), *on)),
        Control::Autostart { on } => Some(("autostart".into(), *on)),
        _ => None,
    }
}

/// Ukur biaya paint Settings (`WICTOP_SETTINGS_TRACE=1` → `%TEMP%\\wictop-settings-trace.log`):
/// jumlah tick animasi, jumlah paint, rata-rata dan maksimum durasi paint per sesi animasi.
mod trace {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::OnceLock;
    use std::time::Duration;

    static TICKS: AtomicU64 = AtomicU64::new(0);
    static PAINTS: AtomicU64 = AtomicU64::new(0);
    static TOTAL_US: AtomicU64 = AtomicU64::new(0);
    static MAX_US: AtomicU64 = AtomicU64::new(0);

    fn on() -> bool {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| std::env::var_os("WICTOP_SETTINGS_TRACE").is_some())
    }

    pub fn tick() {
        if on() {
            TICKS.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn paint(d: Duration) {
        if on() {
            let us = d.as_micros() as u64;
            PAINTS.fetch_add(1, Ordering::Relaxed);
            TOTAL_US.fetch_add(us, Ordering::Relaxed);
            MAX_US.fetch_max(us, Ordering::Relaxed);
        }
    }

    pub fn flush() {
        use std::io::Write;
        if !on() {
            return;
        }
        let ticks = TICKS.swap(0, Ordering::Relaxed);
        let paints = PAINTS.swap(0, Ordering::Relaxed);
        let total = TOTAL_US.swap(0, Ordering::Relaxed);
        let max = MAX_US.swap(0, Ordering::Relaxed);
        let path = std::env::temp_dir().join("wictop-settings-trace.log");
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(
                f,
                "ticks={ticks} paints={paints} avg={}us max={max}us total={}ms",
                total / paints.max(1),
                total / 1000
            );
        }
    }
}

fn row_height(ctrl: &Control) -> f32 {
    match ctrl {
        Control::LookPicker { .. } => PICKER_ROW_H,
        _ => ROW_H,
    }
}

fn look_toml(look: LookStyle) -> &'static str {
    match look {
        LookStyle::Sequoia => "\"sequoia\"",
        LookStyle::Tahoe => "\"tahoe\"",
        LookStyle::GoldenGate => "\"golden_gate\"",
    }
}

fn toggle_row(
    title: &'static str,
    subtitle: &'static str,
    on: bool,
    section: &'static str,
    key: &'static str,
) -> SettingRow {
    SettingRow {
        title,
        subtitle,
        control: Control::Toggle { on, section, key },
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_ui(
    dc: &ID2D1DeviceContext,
    fonts: &Fonts,
    w: f32,
    h: f32,
    dark: bool,
    accent: Rgb,
    active_page: Page,
    scroll: f32,
    hover_idx: Option<usize>,
    sidebar_y: f32,
    page_anim: f32,
    toggles: &HashMap<String, f32>,
    pulses: &HashMap<String, f32>,
    groups: &[SettingGroup],
    hits: &mut Vec<HitItem>,
    total_h: &mut f32,
) -> windows::core::Result<()> {
    let bg = if dark {
        Rgb(28, 28, 30)
    } else {
        Rgb(245, 245, 247)
    };
    let sidebar_bg = if dark {
        Rgb(36, 36, 38)
    } else {
        Rgb(236, 236, 240)
    };
    let card_bg = if dark {
        (Rgb(255, 255, 255), 0.06)
    } else {
        (Rgb(255, 255, 255), 0.92)
    };
    let border = if dark {
        (Rgb(255, 255, 255), 0.10)
    } else {
        (Rgb(0, 0, 0), 0.09)
    };
    let text = if dark {
        (Rgb(255, 255, 255), 0.92)
    } else {
        (Rgb(0, 0, 0), 0.88)
    };
    let muted = if dark {
        (Rgb(255, 255, 255), 0.50)
    } else {
        (Rgb(0, 0, 0), 0.48)
    };
    let hover_bg = if dark {
        (Rgb(255, 255, 255), 0.08)
    } else {
        (Rgb(0, 0, 0), 0.06)
    };

    unsafe {
        let brush = dc.CreateSolidColorBrush(&color(bg, 1.0), None)?;
        dc.Clear(Some(&color(bg, 1.0)));

        // Sidebar kiri.
        brush.SetColor(&color(sidebar_bg, 1.0));
        dc.FillRectangle(&rect(0.0, 0.0, SIDEBAR_W, h), &brush);
        brush.SetColor(&color(border.0, border.1));
        dc.FillRectangle(&rect(SIDEBAR_W - 1.0, 0.0, 1.0, h), &brush);

        let _ = crate::bar::paint::draw_logo(dc, 30.0, 34.0, 26.0);
        draw_text(
            dc,
            &brush,
            "wictop",
            &fonts.app,
            rect(50.0, 16.0, SIDEBAR_W - 62.0, 22.0),
            text,
        );
        draw_text(
            dc,
            &brush,
            "Settings",
            &fonts.sub,
            rect(50.0, 36.0, SIDEBAR_W - 62.0, 16.0),
            muted,
        );

        // Pil indikator halaman aktif yang meluncur mulus dengan pegas.
        brush.SetColor(&color(accent, 0.95));
        dc.FillRoundedRectangle(
            &rounded(rect(10.0, sidebar_y, SIDEBAR_W - 20.0, 34.0), 7.0),
            &brush,
        );

        let mut sy = 70.0;
        for (page, icon, label) in PAGES {
            let r = rect(10.0, sy, SIDEBAR_W - 20.0, 34.0);
            let idx = hits.len();
            hits.push(HitItem {
                rect: r,
                kind: HitKind::Page(page),
            });
            let selected = page == active_page;
            if !selected && hover_idx == Some(idx) {
                brush.SetColor(&color(hover_bg.0, hover_bg.1));
                dc.FillRoundedRectangle(&rounded(r, 7.0), &brush);
            }
            let fg = if selected {
                (Rgb(255, 255, 255), 1.0)
            } else {
                text
            };
            draw_text(
                dc,
                &brush,
                icon,
                &fonts.icon,
                rect(r.left + 8.0, r.top, 22.0, 34.0),
                fg,
            );
            draw_text(
                dc,
                &brush,
                label,
                &fonts.row,
                rect(r.left + 34.0, r.top, r.right - r.left - 42.0, 34.0),
                fg,
            );
            sy += 38.0;
        }

        // Area konten kanan (dapat digulir, fade+slide halus saat pindah halaman).
        let page_ease = 1.0 - (1.0 - page_anim.clamp(0.0, 1.0)).powi(3);
        let page_slide = (1.0 - page_ease) * 12.0;
        let text_a = (text.0, text.1 * page_ease);
        let muted_a = (muted.0, muted.1 * page_ease);
        let cx = SIDEBAR_W + PAD;
        let cw = (w - SIDEBAR_W - 2.0 * PAD).max(180.0);
        dc.PushAxisAlignedClip(
            &rect(SIDEBAR_W, 0.0, w - SIDEBAR_W, h),
            D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
        );

        let page_name = PAGES
            .iter()
            .find(|(p, _, _)| *p == active_page)
            .map(|(_, _, l)| *l)
            .unwrap_or("Settings");
        let mut y = 18.0 - scroll + page_slide;
        draw_text(
            dc,
            &brush,
            page_name,
            &fonts.page_title,
            rect(cx, y, cw, 28.0),
            text_a,
        );
        y += 40.0;

        for group in groups {
            draw_text(
                dc,
                &brush,
                group.header,
                &fonts.section,
                rect(cx + 4.0, y, cw, 18.0),
                muted_a,
            );
            y += 22.0;

            let gh: f32 = group.rows.iter().map(|r| row_height(&r.control)).sum();
            let gr = rect(cx, y, cw, gh);
            brush.SetColor(&color(card_bg.0, card_bg.1 * page_ease));
            dc.FillRoundedRectangle(&rounded(gr, GROUP_RADIUS), &brush);
            brush.SetColor(&color(border.0, border.1 * page_ease));
            dc.DrawRoundedRectangle(&rounded(gr, GROUP_RADIUS), &brush, 1.0, None);

            let mut ry = y;
            for (ri, row) in group.rows.iter().enumerate() {
                if ri > 0 {
                    ry += row_height(&group.rows[ri - 1].control);
                    brush.SetColor(&color(border.0, border.1 * page_ease));
                    dc.FillRectangle(&rect(cx + 14.0, ry, cw - 28.0, 1.0), &brush);
                }
                if let Control::LookPicker { current } = row.control {
                    draw_text(
                        dc,
                        &brush,
                        row.title,
                        &fonts.row,
                        rect(cx + 14.0, ry + 4.0, cw - 28.0, 18.0),
                        text_a,
                    );
                    draw_text(
                        dc,
                        &brush,
                        row.subtitle,
                        &fonts.sub,
                        rect(cx + 14.0, ry + 22.0, cw - 28.0, 15.0),
                        muted_a,
                    );
                    let card_w = (cw - 28.0 - 2.0 * PICKER_GAP) / 3.0;
                    let card_h = (card_w * 0.62).min(PICKER_ROW_H - 78.0);
                    let pulse = pulses.get("appearance.look").copied().unwrap_or(0.0);
                    for (k, (look, name)) in LOOKS.iter().enumerate() {
                        let r = rect(
                            cx + 14.0 + k as f32 * (card_w + PICKER_GAP),
                            ry + 46.0,
                            card_w,
                            card_h,
                        );
                        let idx = hits.len();
                        hits.push(HitItem {
                            rect: rect(r.left - 4.0, r.top - 4.0, card_w + 8.0, card_h + 30.0),
                            kind: HitKind::Control(Control::LookPicker { current: *look }),
                        });
                        let selected = *look == current;
                        let hovered = hover_idx == Some(idx);
                        // Kartu terpilih sedikit "membal" saat baru dipilih.
                        let grow = if selected { pulse * 2.0 } else { 0.0 };
                        let pr = rect(
                            r.left - grow,
                            r.top - grow,
                            card_w + 2.0 * grow,
                            card_h + 2.0 * grow,
                        );
                        draw_look_preview(dc, &brush, pr, *look, dark, accent, page_ease);
                        if selected || hovered {
                            let (c, a, wdt) = if selected {
                                (accent, 1.0, 2.5)
                            } else {
                                (border.0, 0.35, 1.5)
                            };
                            brush.SetColor(&color(c, a * page_ease));
                            dc.DrawRoundedRectangle(
                                &rounded(
                                    rect(
                                        pr.left - 3.0,
                                        pr.top - 3.0,
                                        card_w + 2.0 * grow + 6.0,
                                        card_h + 2.0 * grow + 6.0,
                                    ),
                                    PREVIEW_RADIUS + 3.0,
                                ),
                                &brush,
                                wdt,
                                None,
                            );
                        }
                        draw_text(
                            dc,
                            &brush,
                            name,
                            &fonts.pill,
                            rect(r.left, r.top + card_h + 6.0, card_w, 18.0),
                            if selected {
                                (accent, page_ease)
                            } else {
                                text_a
                            },
                        );
                    }
                    continue;
                }
                let ctrl_w = match &row.control {
                    Control::Toggle { .. } | Control::Autostart { .. } => TOGGLE_W,
                    Control::Cycle { .. } | Control::OpenConfig | Control::LookPicker { .. } => {
                        112.0
                    }
                };
                let ctrl_r = rect(
                    cx + cw - 14.0 - ctrl_w,
                    ry + (ROW_H - 26.0) / 2.0,
                    ctrl_w,
                    26.0,
                );
                let hit_r = rect(cx, ry, cw, ROW_H);
                let idx = hits.len();
                hits.push(HitItem {
                    rect: hit_r,
                    kind: HitKind::Control(row.control.clone()),
                });
                if hover_idx == Some(idx) {
                    brush.SetColor(&color(hover_bg.0, hover_bg.1 * page_ease));
                    dc.FillRoundedRectangle(
                        &rounded(rect(cx + 2.0, ry + 2.0, cw - 4.0, ROW_H - 4.0), 6.0),
                        &brush,
                    );
                }

                let text_w = (cw - ctrl_w - 38.0).max(80.0);
                draw_text(
                    dc,
                    &brush,
                    row.title,
                    &fonts.row,
                    rect(cx + 14.0, ry + 4.0, text_w, 18.0),
                    text_a,
                );
                draw_text(
                    dc,
                    &brush,
                    row.subtitle,
                    &fonts.sub,
                    rect(cx + 14.0, ry + 22.0, text_w, 15.0),
                    muted_a,
                );

                match &row.control {
                    Control::Toggle { on, section, key } => {
                        let tx = cx + cw - 14.0 - TOGGLE_W;
                        let ty = ry + (ROW_H - TOGGLE_H) / 2.0;
                        let pos = toggles
                            .get(&format!("{section}.{key}"))
                            .copied()
                            .unwrap_or(if *on { 1.0 } else { 0.0 });
                        draw_toggle(dc, &brush, tx, ty, pos, dark, accent, page_ease);
                    }
                    Control::Autostart { on } => {
                        let tx = cx + cw - 14.0 - TOGGLE_W;
                        let ty = ry + (ROW_H - TOGGLE_H) / 2.0;
                        let pos = toggles.get("autostart").copied().unwrap_or(if *on {
                            1.0
                        } else {
                            0.0
                        });
                        draw_toggle(dc, &brush, tx, ty, pos, dark, accent, page_ease);
                    }
                    Control::Cycle {
                        label,
                        section,
                        key,
                        ..
                    } => {
                        let pulse = pulses
                            .get(&format!("{section}.{key}"))
                            .copied()
                            .unwrap_or(0.0);
                        let shrink = pulse * 1.5;
                        let pr = rect(
                            ctrl_r.left + shrink,
                            ctrl_r.top + shrink * 0.6,
                            (ctrl_r.right - ctrl_r.left - 2.0 * shrink).max(20.0),
                            (ctrl_r.bottom - ctrl_r.top - 1.2 * shrink).max(16.0),
                        );
                        let base_rgb = if dark {
                            Rgb(255, 255, 255)
                        } else {
                            Rgb(0, 0, 0)
                        };
                        let base_a = if dark { 0.12 } else { 0.08 };
                        brush.SetColor(&color(base_rgb, base_a * page_ease));
                        dc.FillRoundedRectangle(&rounded(pr, 6.0), &brush);
                        if pulse > 0.01 {
                            brush.SetColor(&color(accent, 0.45 * pulse * page_ease));
                            dc.FillRoundedRectangle(&rounded(pr, 6.0), &brush);
                        }
                        draw_text(dc, &brush, label, &fonts.pill, pr, text_a);
                    }
                    Control::LookPicker { .. } => {}
                    Control::OpenConfig => {
                        let pulse = pulses.get("open_config").copied().unwrap_or(0.0);
                        let shrink = pulse * 1.5;
                        let pr = rect(
                            ctrl_r.left + shrink,
                            ctrl_r.top + shrink * 0.6,
                            (ctrl_r.right - ctrl_r.left - 2.0 * shrink).max(20.0),
                            (ctrl_r.bottom - ctrl_r.top - 1.2 * shrink).max(16.0),
                        );
                        brush.SetColor(&color(accent, (0.90 + 0.10 * pulse) * page_ease));
                        dc.FillRoundedRectangle(&rounded(pr, 6.0), &brush);
                        draw_text(
                            dc,
                            &brush,
                            "Open File…",
                            &fonts.pill,
                            pr,
                            (Rgb(255, 255, 255), page_ease),
                        );
                    }
                }
            }
            y += gh + GROUP_GAP + 6.0;
        }
        *total_h = y - page_slide + scroll + 16.0;
        dc.PopAxisAlignedClip();
    }
    Ok(())
}

/// Pratinjau mini satu gaya visual: desktop, bar, notch, dan panel Pusat Kontrol dengan material
/// khas gaya itu (Sequoia: bar dan panel buram; Tahoe: bar tanpa latar dan ubin kaca bening yang
/// melayang; Golden Gate: kaca frosted terang). Bentuk sederhana saja, tanpa gradien atau bitmap,
/// supaya murah digambar tiap frame.
#[allow(clippy::too_many_arguments)]
unsafe fn draw_look_preview(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    r: D2D_RECT_F,
    look: LookStyle,
    dark: bool,
    accent: Rgb,
    ease: f32,
) {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let fill = |c: Rgb, a: f32, rr: D2D_RECT_F, rad: f32| {
        brush.SetColor(&color(c, a * ease));
        dc.FillRoundedRectangle(&rounded(rr, rad), brush);
    };
    let blob = |c: Rgb, a: f32, fx: f32, fy: f32, rx: f32, ry: f32| {
        brush.SetColor(&color(c, a * ease));
        dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: Vector2 {
                    X: r.left + fx * w,
                    Y: r.top + fy * h,
                },
                radiusX: rx * w,
                radiusY: ry * h,
            },
            brush,
        );
    };

    // Desktop: warna dasar + dua bercak lembut (tetap di dalam kartu).
    let white = Rgb(255, 255, 255);
    let black = Rgb(0, 0, 0);
    if dark {
        fill(Rgb(28, 34, 58), 1.0, r, PREVIEW_RADIUS);
        blob(Rgb(98, 70, 160), 0.55, 0.30, 0.62, 0.26, 0.30);
        blob(Rgb(30, 120, 140), 0.45, 0.74, 0.70, 0.22, 0.24);
    } else {
        fill(Rgb(168, 196, 232), 1.0, r, PREVIEW_RADIUS);
        blob(Rgb(236, 180, 200), 0.60, 0.30, 0.62, 0.26, 0.30);
        blob(Rgb(150, 220, 210), 0.55, 0.74, 0.70, 0.22, 0.24);
    }

    // Bar menu.
    let bar_h = (h * 0.11).max(7.0);
    let bar = rect(r.left, r.top, w, bar_h);
    let fg = if dark { white } else { black };
    match look {
        LookStyle::Sequoia => {
            dc.PushAxisAlignedClip(&bar, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            if dark {
                fill(black, 0.30, r, PREVIEW_RADIUS);
            } else {
                fill(white, 0.32, r, PREVIEW_RADIUS);
            }
            dc.PopAxisAlignedClip();
        }
        LookStyle::GoldenGate => {
            dc.PushAxisAlignedClip(&bar, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            if dark {
                fill(Rgb(64, 64, 70), 0.88, r, PREVIEW_RADIUS);
            } else {
                fill(white, 0.88, r, PREVIEW_RADIUS);
            }
            dc.PopAxisAlignedClip();
        }
        // Tahoe: bar tanpa latar, hanya isi.
        LookStyle::Tahoe => {}
    }
    let cy = r.top + bar_h / 2.0;
    let dot = bar_h * 0.36;
    for (i, len) in [1.0f32, 2.2, 1.8, 1.6].iter().enumerate() {
        let x = r.left + 6.0 + i as f32 * (dot * 3.2);
        let lw = if i == 0 { dot } else { dot * len };
        fill(fg, 0.75, rect(x, cy - dot / 2.0, lw, dot), dot / 2.0);
    }
    for i in 0..3 {
        let x = r.right - 6.0 - (i as f32 + 1.0) * dot * 2.0;
        fill(fg, 0.70, rect(x, cy - dot / 2.0, dot, dot), dot / 2.0);
    }
    // Notch (Dynamic Island) di tengah atas.
    let nw = w * 0.24;
    fill(
        black,
        1.0,
        rect(r.left + (w - nw) / 2.0, r.top + 1.5, nw, bar_h - 1.0),
        (bar_h - 1.0) / 2.0,
    );

    // Panel Pusat Kontrol di kanan atas.
    let pw = w * 0.44;
    let ph = h * 0.58;
    let px = r.right - pw - 5.0;
    let py = r.top + bar_h + 4.0;
    let gap = 3.0;
    let tw = (pw - 3.0 * gap) / 2.0;
    let th = (ph - 3.0 * gap) / 3.0;
    let tile = |k: usize| {
        let (col, row) = (k % 2, k / 2);
        rect(
            px + gap + col as f32 * (tw + gap),
            py + gap + row as f32 * (th + gap),
            tw,
            th,
        )
    };
    let rim = |rr: D2D_RECT_F, rad: f32, a: f32| {
        brush.SetColor(&color(white, a * ease));
        dc.DrawRoundedRectangle(&rounded(rr, rad), brush, 0.8, None);
    };
    let panel = rect(px, py, pw, ph);
    match look {
        LookStyle::Sequoia => {
            let (c, a) = if dark {
                (Rgb(40, 40, 44), 0.92)
            } else {
                (Rgb(244, 244, 246), 0.92)
            };
            fill(c, a, panel, 6.0);
            for k in 0..6 {
                let (tc, ta) = if dark { (white, 0.10) } else { (black, 0.06) };
                fill(tc, ta, tile(k), 3.5);
            }
        }
        LookStyle::Tahoe => {
            // Ubin kaca bening melayang tanpa wadah, dengan tepi terang.
            for k in 0..6 {
                let t = tile(k);
                fill(white, if dark { 0.10 } else { 0.28 }, t, 5.0);
                rim(t, 5.0, if dark { 0.40 } else { 0.75 });
            }
        }
        LookStyle::GoldenGate => {
            let (c, a) = if dark {
                (Rgb(70, 70, 76), 0.72)
            } else {
                (white, 0.68)
            };
            fill(c, a, panel, 7.0);
            for k in 0..6 {
                let (tc, ta) = if dark { (white, 0.12) } else { (white, 0.75) };
                fill(tc, ta, tile(k), 4.0);
            }
        }
    }
    // Satu sakelar aktif berwarna aksen di ubin pertama.
    let t0 = tile(0);
    let d = th * 0.55;
    brush.SetColor(&color(accent, ease));
    dc.FillEllipse(
        &D2D1_ELLIPSE {
            point: Vector2 {
                X: t0.left + 3.0 + d / 2.0,
                Y: (t0.top + t0.bottom) / 2.0,
            },
            radiusX: d / 2.0,
            radiusY: d / 2.0,
        },
        brush,
    );

    // Garis tepi kartu.
    brush.SetColor(&color(if dark { white } else { black }, 0.12 * ease));
    dc.DrawRoundedRectangle(&rounded(r, PREVIEW_RADIUS), brush, 1.0, None);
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

unsafe fn draw_text(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    s: &str,
    fmt: &IDWriteTextFormat,
    r: D2D_RECT_F,
    c: (Rgb, f32),
) {
    let wide: Vec<u16> = s.encode_utf16().collect();
    brush.SetColor(&color(c.0, c.1));
    dc.DrawText(
        &wide,
        fmt,
        &r,
        brush,
        D2D1_DRAW_TEXT_OPTIONS_CLIP,
        DWRITE_MEASURING_MODE_NATURAL,
    );
}

#[allow(clippy::too_many_arguments)]
unsafe fn draw_toggle(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    x: f32,
    y: f32,
    t: f32,
    dark: bool,
    accent: Rgb,
    alpha: f32,
) {
    let t = t.clamp(0.0, 1.0);
    let r = TOGGLE_H / 2.0;
    let off_col = if dark {
        color(Rgb(255, 255, 255), 0.20 * alpha)
    } else {
        color(Rgb(0, 0, 0), 0.18 * alpha)
    };
    let on_col = color(accent, alpha);
    let bg = D2D1_COLOR_F {
        r: off_col.r + (on_col.r - off_col.r) * t,
        g: off_col.g + (on_col.g - off_col.g) * t,
        b: off_col.b + (on_col.b - off_col.b) * t,
        a: off_col.a + (on_col.a - off_col.a) * t,
    };
    brush.SetColor(&bg);
    dc.FillRoundedRectangle(&rounded(rect(x, y, TOGGLE_W, TOGGLE_H), r), brush);

    // Kenop putih meluncur mulus + sedikit memanjang saat bergerak (seperti sakelar macOS).
    let travel = TOGGLE_W - TOGGLE_H;
    let kx = x + r + travel * t;
    let stretch = (4.0 * t * (1.0 - t)) * 3.0;
    let kr = r - 2.0;
    let knob = rect(
        kx - kr - stretch * 0.5,
        y + 2.0,
        2.0 * kr + stretch,
        2.0 * kr,
    );
    brush.SetColor(&color(Rgb(255, 255, 255), alpha));
    dc.FillRoundedRectangle(&rounded(knob, kr), brush);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let _ = ValidateRect(Some(hwnd), None);
            return LRESULT(0);
        }
        WM_SIZE | WM_DPICHANGED => {
            WINDOW.with(|w| {
                if let Some(s) = w.borrow().as_ref() {
                    if let Ok(mut st) = s.try_borrow_mut() {
                        st.paint();
                    }
                }
            });
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            WINDOW.with(|w| {
                if let Some(s) = w.borrow().as_ref() {
                    if let Ok(mut st) = s.try_borrow_mut() {
                        st.mouse_move(lparam);
                    }
                }
            });
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            WINDOW.with(|w| {
                if let Some(s) = w.borrow().as_ref() {
                    if let Ok(mut st) = s.try_borrow_mut() {
                        st.click(lparam);
                    }
                }
            });
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            WINDOW.with(|w| {
                if let Some(s) = w.borrow().as_ref() {
                    if let Ok(mut st) = s.try_borrow_mut() {
                        st.wheel(wparam);
                    }
                }
            });
            return LRESULT(0);
        }
        m if m == frame::message() => {
            frame::ack(hwnd);
            WINDOW.with(|w| {
                if let Some(s) = w.borrow().as_ref() {
                    if let Ok(mut st) = s.try_borrow_mut() {
                        if st.animating {
                            st.tick_anim();
                        }
                    }
                }
            });
            return LRESULT(0);
        }
        WM_KEYDOWN if VIRTUAL_KEY(wparam.0 as u16) == VK_ESCAPE => {
            let _ = DestroyWindow(hwnd);
            return LRESULT(0);
        }
        WM_DESTROY => {
            frame::stop(hwnd);
            let gpu = WINDOW.with(|w| w.borrow_mut().take().map(|s| s.borrow().gpu.clone()));
            // Kembalikan memori jendela: cache D2D dibuang, working set diperas.
            if let Some(gpu) = gpu {
                gpu.trim();
            }
            // SAFETY: -1/-1 hanya meminta sistem memangkas working set proses ini.
            unsafe {
                let _ = windows::Win32::System::Threading::SetProcessWorkingSetSize(
                    windows::Win32::System::Threading::GetCurrentProcess(),
                    usize::MAX,
                    usize::MAX,
                );
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

/// Perbarui satu kunci di dalam `[section]` file `config.toml` sambil mempertahankan komentar
/// dan format baris lain. Jika kunci/bagian belum ada, ditambahkan secara rapi.
pub fn update_toml_key(content: &str, section: &str, key: &str, new_val: &str) -> String {
    let target_header = format!("[{section}]");
    let mut lines: Vec<String> = content.lines().map(str::to_string).collect();
    let mut in_section = false;
    let mut section_end = None;

    for (i, line) in lines.iter().enumerate() {
        let code = line.split('#').next().unwrap_or("").trim();
        if code.starts_with('[') && code.ends_with(']') {
            if in_section {
                section_end = Some(i);
                break;
            }
            if code == target_header {
                in_section = true;
            }
            continue;
        }
        if in_section {
            if let Some((lhs, rhs)) = line.split_once('=') {
                if lhs.trim() == key {
                    let comment = rhs
                        .find('#')
                        .map(|p| format!("  {}", &rhs[p..]))
                        .unwrap_or_default();
                    lines[i] = format!("{key} = {new_val}{comment}");
                    return join_lines(&lines);
                }
            }
        }
    }

    let new_line = format!("{key} = {new_val}");
    if in_section {
        let pos = section_end.unwrap_or(lines.len());
        lines.insert(pos, new_line);
    } else {
        if !lines.is_empty() && !lines.last().unwrap().is_empty() {
            lines.push(String::new());
        }
        lines.push(target_header);
        lines.push(new_line);
    }
    join_lines(&lines)
}

fn join_lines(lines: &[String]) -> String {
    let mut out = lines.join("\n");
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gambar ke bitmap WIC lalu simpan PNG di %TEMP% (untuk diperiksa mata).
    fn render_png(name: &str, w: u32, h: u32, draw: impl FnOnce(&ID2D1DeviceContext)) {
        use windows::core::Interface;
        use windows::Win32::Graphics::Direct2D::Common::{
            D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
        };
        use windows::Win32::Graphics::Direct2D::{
            D2D1CreateFactory, ID2D1Factory1, D2D1_FACTORY_TYPE_SINGLE_THREADED,
            D2D1_RENDER_TARGET_PROPERTIES,
        };
        use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
        use windows::Win32::Graphics::Imaging::{
            CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppPBGRA,
            IWICImagingFactory, WICBitmapCacheOnLoad, WICBitmapEncoderNoCache,
        };
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
        };
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let wic: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
            let bmp = wic
                .CreateBitmap(w, h, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)
                .unwrap();
            let factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).unwrap();
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                ..Default::default()
            };
            let rt = factory.CreateWicBitmapRenderTarget(&bmp, &props).unwrap();
            let dc: ID2D1DeviceContext = rt.cast().unwrap();
            dc.BeginDraw();
            draw(&dc);
            dc.EndDraw(None, None).unwrap();
            let path = std::env::temp_dir().join(name);
            let stream = wic.CreateStream().unwrap();
            stream
                .InitializeFromFilename(
                    &windows::core::HSTRING::from(path.to_string_lossy().as_ref()),
                    0x4000_0000, // GENERIC_WRITE
                )
                .unwrap();
            let enc = wic
                .CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())
                .unwrap();
            enc.Initialize(&stream, WICBitmapEncoderNoCache).unwrap();
            let mut frame = None;
            enc.CreateNewFrame(&mut frame, std::ptr::null_mut())
                .unwrap();
            let frame = frame.unwrap();
            frame.Initialize(None).unwrap();
            frame.WriteSource(&bmp, std::ptr::null()).unwrap();
            frame.Commit().unwrap();
            enc.Commit().unwrap();
            println!("{}", path.display());
        }
    }

    /// `./build.sh test --release -- --ignored render_ --nocapture`
    #[test]
    #[ignore]
    fn render_look_previews() {
        render_png("wictop-look-previews.png", 500, 260, |dc| unsafe {
            let brush = dc
                .CreateSolidColorBrush(&color(Rgb(0, 0, 0), 1.0), None)
                .unwrap();
            for (row, dark) in [false, true].into_iter().enumerate() {
                let bg = if dark {
                    Rgb(28, 28, 30)
                } else {
                    Rgb(245, 245, 247)
                };
                brush.SetColor(&color(bg, 1.0));
                dc.FillRectangle(&rect(0.0, row as f32 * 130.0, 500.0, 130.0), &brush);
                for (k, (look, _)) in LOOKS.iter().enumerate() {
                    let r = rect(
                        16.0 + k as f32 * 160.0,
                        16.0 + row as f32 * 130.0,
                        141.0,
                        87.0,
                    );
                    draw_look_preview(dc, &brush, r, *look, dark, Rgb(10, 132, 255), 1.0);
                }
            }
        });
    }

    #[test]
    #[ignore]
    fn render_appearance_page() {
        let fonts = Fonts::new("Segoe UI").unwrap();
        let groups = vec![SettingGroup {
            header: "STYLE & GLASS",
            rows: vec![
                SettingRow {
                    title: "Visual Style",
                    subtitle: "Sequoia, Tahoe (clear Liquid Glass) or Golden Gate (frosted)",
                    control: Control::LookPicker {
                        current: LookStyle::Tahoe,
                    },
                },
                SettingRow {
                    title: "Theme",
                    subtitle: "Follow Windows or lock light/dark",
                    control: Control::Cycle {
                        label: "Auto",
                        next_toml: "\"dark\"",
                        section: "appearance",
                        key: "theme",
                    },
                },
                toggle_row(
                    "Menu Blur",
                    "Composition backdrop blur",
                    true,
                    "menu",
                    "blur",
                ),
            ],
        }];
        for dark in [false, true] {
            let name = format!(
                "wictop-settings-{}.png",
                if dark { "dark" } else { "light" }
            );
            render_png(&name, 715, 420, |dc| {
                let mut hits = Vec::new();
                let mut total_h = 0.0;
                draw_ui(
                    dc,
                    &fonts,
                    715.0,
                    420.0,
                    dark,
                    Rgb(10, 132, 255),
                    Page::Appearance,
                    0.0,
                    // Sorot kartu Golden Gate (indeks: 4 halaman, lalu kartu 0..3).
                    Some(6),
                    70.0 + 2.0 * 38.0,
                    1.0,
                    &HashMap::new(),
                    &HashMap::new(),
                    &groups,
                    &mut hits,
                    &mut total_h,
                )
                .unwrap();
            });
        }
    }

    #[test]
    fn updates_existing_and_missing_toml_keys_preserving_comments() {
        let src = "[items] # inline comment\nbluetooth = false # keep this\nwifi = true\n\n[appearance]\ntheme = \"auto\"\n";
        let a = update_toml_key(src, "items", "bluetooth", "true");
        assert!(a.contains("bluetooth = true  # keep this"));
        assert!(a.contains("wifi = true"));
        assert_eq!(a.matches("[items]").count(), 1);
        let b = update_toml_key(&a, "items", "weather", "true");
        assert!(b.contains("weather = true"));
        let c = update_toml_key(&b, "weather", "unit", "\"f\"");
        assert!(c.contains("[weather]\nunit = \"f\""));

        // Pastikan config.toml bawaan tetap valid setelah diperbarui di bagian berkomentar.
        let real = include_str!("../config.toml");
        let u1 = update_toml_key(real, "items", "bluetooth", "true");
        let parsed: Config = toml::from_str(&u1).expect("updated items still valid TOML");
        assert!(parsed.items.bluetooth);
        let u2 = update_toml_key(&u1, "appearance", "look", "\"tahoe\"");
        let parsed2: Config = toml::from_str(&u2).expect("updated look still valid TOML");
        assert_eq!(parsed2.appearance.look, LookStyle::Tahoe);
    }
}
