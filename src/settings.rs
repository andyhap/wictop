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
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_RECT_F, D2D_SIZE_U};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_METRICS,
    DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::ValidateRect;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    VIRTUAL_KEY, VK_A, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME,
    VK_NEXT, VK_PRIOR, VK_RETURN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP, VK_V,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_numerics::{Matrix3x2, Vector2};

use crate::autostart;
use crate::config::{
    Backdrop, ClockPlace, Config, FocusVisibility, Highlight, InputLabel, LookStyle, PillStyle,
    Rgb, TempUnit, Theme as CfgTheme, TrayMode,
};
use crate::frame;
use crate::pill::spring::Spring;
use crate::render::{color, font_family, Canvas, Gpu};
use crate::settings_opts::{
    self as opts, AccentChoice, ClockFmt, DateFmt, FieldEdit, FieldKind, HexStatus, Opt,
};
use crate::system;
use crate::theme;
use crate::ui_util::{rect, rounded};

pub const CLASS: PCWSTR = w!("WictopSettings");
const DEFAULT_W: i32 = 715;
const DEFAULT_H: i32 = 640;
const SIDEBAR_W: f32 = 200.0;
/// Di bawah lebar ini sidebar menyusut jadi kolom ikon saja.
const COMPACT_BELOW: f32 = 600.0;
const COMPACT_W: f32 = 64.0;
/// Ukuran minimum jendela (piksel logis).
const MIN_W: i32 = 520;
const MIN_H: i32 = 380;
const CONTENT_MAX_W: f32 = 700.0;
/// Grid spasi: 4 / 8 / 12 / 16 / 24.
const S1: f32 = 4.0;
const S2: f32 = 8.0;
const S4: f32 = 16.0;
const S6: f32 = 24.0;
use crate::tokens::{CARD_R, CTRL_R};
const CTRL_H: f32 = 28.0;
const CYCLE_W: f32 = 116.0;
const OPEN_W: f32 = 76.0;
const ROW_H: f32 = 48.0;
const NAV_TOP: f32 = 72.0;
const NAV_STEP: f32 = 40.0;
const NAV_H: f32 = 36.0;
/// Tinggi baris judul grup (huruf tebal 13,5 pt).
const SECTION_H: f32 = 22.0;
/// Kotak ikon berwarna di sidebar dan judul halaman.
const TILE: f32 = 26.0;
/// Laju pelunakan gulir (1/detik); konstanta waktu 50 ms (95% dalam ~150 ms).
const SCROLL_RATE: f32 = 20.0;
/// WM_MOUSELEAVE (ada di modul Controls; nilainya tetap).
const MOUSELEAVE: u32 = 0x02A3;
/// Baris pemilih gaya: judul + tiga kartu pratinjau dengan label.
const PICKER_ROW_H: f32 = 196.0;
/// Tinggi nama + keterangan di bawah kartu pratinjau.
const PICKER_LABEL_H: f32 = 52.0;
const PICKER_GAP: f32 = 12.0;
const PREVIEW_RADIUS: f32 = 8.0;
const LOOKS: [(LookStyle, &str, &str); 3] = [
    (LookStyle::Sequoia, "Sequoia", "Classic frosted look"),
    (LookStyle::Tahoe, "Tahoe", "Clear liquid glass"),
    (LookStyle::GoldenGate, "Golden Gate", "Soft milky glass"),
];
/// Kolom kode warna: lebar kolom, diameter kotak pratinjau warna, dan lebar ruang kotak itu (+ jarak).
const HEX_W: f32 = 92.0;
const HEX_SWATCH_D: f32 = 18.0;
const HEX_SWATCH_W: f32 = HEX_SWATCH_D + S2;
/// Kolom angka (radius sudut) + satuan "px" di kanannya.
const NUM_W: f32 = 56.0;
const NUM_UNIT_W: f32 = 26.0;
const TOGGLE_W: f32 = 40.0;
const TOGGLE_H: f32 = 24.0;

fn nav_y(i: usize) -> f32 {
    NAV_TOP + i as f32 * NAV_STEP
}

fn sidebar_w(w: f32) -> f32 {
    if w < COMPACT_BELOW {
        COMPACT_W
    } else {
        SIDEBAR_W
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    Bar,
    Island,
    Appearance,
    Layout,
    General,
}

const PAGES: [(Page, &str, &str); 5] = [
    (Page::Bar, "\u{E713}", "Menu Bar"),
    (Page::Island, "\u{E7F4}", "Dynamic Island"),
    (Page::Appearance, "\u{E790}", "Appearance"),
    (Page::Layout, "\u{E8A1}", "Layout & Clock"),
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
    /// Pilihan bernilai dinamis (tabel opsi, format jam, bar mengambang): klik menulis `writes`
    /// (satu atau beberapa kunci sekaligus) lalu memuat ulang. `id` menjadi kunci animasi denyut.
    Choice {
        label: String,
        id: &'static str,
        writes: Vec<(&'static str, &'static str, String)>,
        /// Nonaktif: digambar redup (`tokens::DISABLED_ALPHA`), tanpa hit/hover/tekan.
        enabled: bool,
    },
    /// Sakelar auto-start. `high` = baris "High Priority Startup" (Task Scheduler); selain itu baris
    /// "Open at Login" (mode apa pun).
    Autostart {
        on: bool,
        high: bool,
    },
    /// Pilih gambar logo kustom lewat dialog berkas. Tombol selalu "Choose…"; `name` = nama berkas
    /// terpasang (kosong = tidak ada) yang tampil di subjudul baris.
    PickLogo {
        name: String,
    },
    OpenConfig,
    /// Tiga kartu pratinjau gaya visual; klik kartu memilih gaya itu.
    LookPicker {
        current: LookStyle,
    },
    /// Warna aksen: tombol siklus Blue -> Windows Accent -> Custom (menulis `[menu] highlight`).
    AccentMode {
        current: AccentChoice,
    },
    /// Kolom kode warna `#RRGGBB` (hanya saat Custom). `text` = isi (config, atau ketikan bila `editing`),
    /// `selected` = isi terpilih semua (ketikan pertama menggantinya), `error` = indikator galat,
    /// `swatch` = warna yang ditampilkan di kotak pratinjau.
    HexField {
        text: String,
        editing: bool,
        selected: bool,
        error: bool,
        swatch: Rgb,
    },
    /// Kolom angka radius sudut layar (px). Bidang sama dengan `HexField`, tanpa kotak warna.
    RadiusField {
        text: String,
        editing: bool,
        selected: bool,
        error: bool,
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

#[derive(Clone)]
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
    /// Pabrik DirectWrite untuk mengukur teks (pemotongan nama berkas).
    factory: IDWriteFactory,
    app: IDWriteTextFormat,
    page_title: IDWriteTextFormat,
    section: IDWriteTextFormat,
    row: IDWriteTextFormat,
    sub: IDWriteTextFormat,
    sub_center: IDWriteTextFormat,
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
                factory: factory.clone(),
                app: mk(
                    &text,
                    DWRITE_FONT_WEIGHT_BOLD,
                    15.0,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?,
                page_title: mk(
                    &text,
                    DWRITE_FONT_WEIGHT_BOLD,
                    22.0,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?,
                section: mk(
                    &text,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    13.5,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?,
                row: mk(
                    &text,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    13.5,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?,
                sub: mk(
                    &text,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    11.5,
                    DWRITE_TEXT_ALIGNMENT_LEADING,
                )?,
                sub_center: mk(
                    &text,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    11.5,
                    DWRITE_TEXT_ALIGNMENT_CENTER,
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

/// Penanda tampilan sidebar: bila sama dengan frame sebelumnya, sidebar tidak perlu digambar ulang.
#[derive(Clone, Copy, PartialEq)]
struct ChromeSig {
    pw: u32,
    ph: u32,
    scale_bits: u32,
    dark: bool,
    accent: (u8, u8, u8),
    page: Page,
    sidebar_y: u32,
    nav_hover: [u32; PAGES.len()],
    nav_pressed: Option<usize>,
    nav_focus: Option<usize>,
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
    /// Nyala hover tiap item (0..1) untuk transisi halus; entri dibuang saat padam.
    hover_amt: HashMap<usize, f32>,
    pressed: Option<usize>,
    /// Fokus keyboard (Tab); cincin hanya terlihat setelah pengguna memakai keyboard.
    focus: Option<usize>,
    kbd: bool,
    tracking: bool,
    /// Posisi mouse terakhir (dp) untuk memperbarui hover saat isi bergerak di bawah kursor.
    mouse: Option<(f32, f32)>,
    /// Offset genggaman (dp) saat menyeret thumb scrollbar.
    drag: Option<f32>,
    cache: Option<ContentCache>,
    /// Naik tiap `groups` dibangun ulang; membatalkan cache isi.
    gen: u64,
    last_chrome: Option<ChromeSig>,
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
    /// Ketikan kolom kode warna aksen; `None` bila tidak sedang mengedit.
    edit: Option<FieldEdit>,
}

thread_local! {
    static WINDOW: RefCell<Option<Rc<RefCell<State>>>> = const { RefCell::new(None) };
    /// HWND jendela yang terbuka (0 = tidak ada); bisa dibaca walau `WINDOW`/state sedang dipinjam.
    static OPEN_HWND: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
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

/// HWND jendela yang terbuka. Tidak meminjam state: pesan yang datang sinkron saat state sedang
/// dipinjam (mis. klik ganda tombol taskbar) tidak boleh panic (panic = abort) maupun membuat
/// jendela kedua.
fn current_hwnd() -> Option<HWND> {
    let raw = OPEN_HWND.with(|c| c.get());
    (raw != 0).then_some(HWND(raw as *mut _))
}

/// Buka jendela Settings (atau fokuskan yang sudah terbuka).
pub fn open(owner: HWND, reload_msg: u32, gpu: &Gpu, config: &Config) {
    if let Some(hwnd) = current_hwnd() {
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
        let dpi = GetDpiForSystem().max(96) as i32;
        let (ww, wh) = (
            (DEFAULT_W * dpi / 96).min(sw - 40),
            (DEFAULT_H * dpi / 96).min(sh - 80),
        );
        let x = ((sw - ww) / 2).max(20);
        let y = ((sh - wh) / 2).max(36);
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP,
            CLASS,
            w!("wictop Settings"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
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
    OPEN_HWND.with(|c| c.set(hwnd.0 as isize));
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
        hover_amt: HashMap::new(),
        pressed: None,
        focus: None,
        kbd: false,
        tracking: false,
        mouse: None,
        drag: None,
        cache: None,
        gen: 0,
        last_chrome: None,
        dark,
        accent: sys_theme.accent,
        config: fresh,
        groups: Vec::new(),
        sidebar_y: Spring::at(nav_y(0)),
        page_anim: 1.0,
        toggles: HashMap::new(),
        pulses: HashMap::new(),
        animating: false,
        last_tick: 0.0,
        edit: None,
    }));
    WINDOW.with(|w| {
        if let Ok(mut slot) = w.try_borrow_mut() {
            *slot = Some(state.clone());
        }
    });
    state.borrow_mut().refresh_groups();
    state.borrow_mut().paint();
}

/// Muat ulang config dari disk ke jendela Settings yang terbuka (perubahan dari luar jendela, mis.
/// tombol lirik di notch, atau Reload Config). Tanpa jendela terbuka: tidak melakukan apa pun.
pub fn sync_config() {
    if current_hwnd().is_none() {
        return;
    }
    let Ok(fresh) = Config::load() else {
        return;
    };
    with_state(|st| {
        st.config = fresh;
        st.refresh_groups();
        st.start_anim();
        st.paint();
    });
}

/// Tutup jendela Settings bila sedang terbuka (dipanggil saat wictop keluar).
pub fn close() {
    if let Some(h) = current_hwnd() {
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
        self.gen += 1;
    }

    fn build_groups(&self) -> Vec<SettingGroup> {
        // Task Scheduler/registry hanya dibaca untuk halaman yang menampilkan sakelar startup.
        let startup = if self.page == Page::General {
            autostart::mode()
        } else {
            autostart::Mode::Off
        };
        let mut groups = groups_for(&self.config, self.page, startup);
        if let Some(ed) = &self.edit {
            apply_edit(&mut groups, ed);
        }
        groups
    }

    /// Mulai mengedit kolom (isi awal = nilai sekarang, terpilih semua).
    fn begin_edit(&mut self, kind: FieldKind, current: &str) {
        if self.edit.as_ref().is_none_or(|ed| ed.kind != kind) {
            self.edit = Some(FieldEdit::new(kind, current));
            self.refresh_groups();
        }
    }

    /// Akhiri pengeditan; ketikan yang belum sah dibuang (config tidak pernah berisi kode tak sah).
    fn end_edit(&mut self) {
        if self.edit.take().is_some() {
            self.refresh_groups();
        }
    }

    /// Isi kolom berubah: nilai sah langsung disimpan lewat jalur simpan + reload biasa, selain itu
    /// hanya indikator yang diperbarui (tanpa menulis apa pun).
    fn edit_changed(&mut self) {
        let Some(ed) = self.edit.as_ref() else {
            return;
        };
        match ed.kind {
            FieldKind::Hex => {
                if let Some(c) = opts::parse_hex(&ed.buf) {
                    if self.config.menu.highlight != Highlight::Fixed(c) {
                        let value = format!("\"{}\"", opts::hex_string(c));
                        self.write_and_reload("menu", "highlight", &value);
                        return;
                    }
                }
            }
            FieldKind::Radius => {
                if let Some(r) = opts::parse_radius(&ed.buf) {
                    if self.config.corners.radius != r {
                        self.write_and_reload("corners", "radius", &r.to_string());
                        return;
                    }
                }
            }
        }
        self.refresh_groups();
        self.paint();
    }

    /// Karakter diketik (WM_CHAR).
    fn edit_char(&mut self, ch: char) {
        if self.edit.as_mut().is_some_and(|ed| ed.type_char(ch)) {
            self.edit_changed();
        }
    }

    /// Tombol saat mengedit; true = sudah ditangani. Tab mengakhiri edit lalu diteruskan.
    fn edit_key(&mut self, vk: VIRTUAL_KEY, ctrl: bool) -> bool {
        if self.edit.is_none() {
            return false;
        }
        match vk {
            VK_ESCAPE => {
                self.end_edit();
                self.paint();
            }
            VK_RETURN => {
                // Kode sah sudah tersimpan saat lengkap: edit selesai. Selain itu tetap mengedit.
                if self.edit.as_mut().is_some_and(FieldEdit::enter) {
                    self.end_edit();
                } else {
                    self.refresh_groups();
                }
                self.paint();
            }
            VK_BACK | VK_DELETE => {
                if let Some(ed) = self.edit.as_mut() {
                    if vk == VK_DELETE {
                        ed.clear();
                    } else {
                        ed.backspace();
                    }
                }
                self.edit_changed();
            }
            VK_A if ctrl => {
                if let Some(ed) = self.edit.as_mut() {
                    ed.selected = true;
                }
                self.refresh_groups();
                self.paint();
            }
            VK_V if ctrl => {
                if let Some(text) = crate::menu::panel::read_clipboard_text() {
                    if let Some(ed) = self.edit.as_mut() {
                        ed.paste(&text);
                    }
                    self.edit_changed();
                }
            }
            VK_TAB => {
                self.end_edit();
                return false;
            }
            // Spasi tidak mengaktifkan ulang baris; tombol lain (gulir) tetap berjalan.
            VK_SPACE => {}
            _ => return false,
        }
        true
    }

    /// "Tampilkan animasi di Windows" dimatikan: semua nilai langsung ke tujuan, tanpa detak frame.
    fn snap_anim(&mut self) {
        let target_y = nav_y(
            PAGES
                .iter()
                .position(|(p, _, _)| *p == self.page)
                .unwrap_or(0),
        );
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
        self.hover_amt.clear();
        if let Some(i) = self.hover_idx {
            self.hover_amt.insert(i, 1.0);
        }
        self.paint();
    }

    fn start_anim(&mut self) {
        if crate::motion::reduced() {
            self.snap_anim();
            return;
        }
        if !self.animating {
            self.animating = true;
            // Detak per vblank layar (mengikuti refresh rate), berhenti begitu animasi selesai.
            self.last_tick = frame::now_ms();
            // Settings tetap di laju vblank: animasinya berbasis dt dan menggulir bitmap cache yang murah.
            frame::start_uncapped(self.hwnd);
        }
    }

    fn tick_anim(&mut self) {
        // Satu langkah per vblank (tanpa batas 60 fps): semua animasi berbasis dt waktu nyata,
        // jadi sama halusnya di 60/144/180 Hz. Gulir hanya menyalin bitmap cache (murah).
        let dt_ms = frame::step(&mut self.last_tick);
        let dt = dt_ms / 1000.0;
        let mut busy = false;

        // 1. Pegas pil sidebar.
        let target_y = nav_y(
            PAGES
                .iter()
                .position(|(p, _, _)| *p == self.page)
                .unwrap_or(0),
        );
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
        // Posisi tampil mengejar target dengan pelunakan eksponensial berbasis waktu
        // (konstanta waktu 50 ms); berhenti total begitu selisih di bawah 1/4 piksel fisik.
        let scrolling = self.scroll_target != self.scroll;
        let (next, moving) = ease_scroll(self.scroll, self.scroll_target, dt, self.scale());
        self.scroll = next;
        busy |= moving;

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

        // 4b. Transisi hover (nyala/padam ~120 ms).
        if let Some(i) = self.hover_idx {
            self.hover_amt.entry(i).or_insert(0.0);
        }
        let hover_idx = self.hover_idx;
        let k = 1.0 - (-dt * 18.0).exp();
        self.hover_amt.retain(|i, a| {
            let target = if hover_idx == Some(*i) { 1.0 } else { 0.0 };
            *a += (target - *a) * k;
            if (target - *a).abs() < 0.02 {
                *a = target;
            }
            if *a != target {
                busy = true;
            }
            *a > 0.0
        });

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

        self.paint();
        // Isi bergerak di bawah kursor diam: perbarui hover dari kotak hit frame ini.
        if scrolling {
            if let Some((x, y)) = self.mouse {
                let next = self.hit_at(x, y);
                if next != self.hover_idx {
                    self.hover_idx = next;
                    self.kbd = false;
                    busy = true;
                }
            }
        }
        if !busy {
            self.animating = false;
            frame::stop(self.hwnd);
        }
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
            Control::Choice { id, writes, .. } => {
                self.pulses.insert(id.to_string(), 1.0);
                let refs: Vec<(&str, &str, &str)> = writes
                    .iter()
                    .map(|(s, k, v)| (*s, *k, v.as_str()))
                    .collect();
                self.write_many_and_reload(&refs);
                self.start_anim();
            }
            Control::Autostart { on, high } => {
                let result = if high {
                    autostart::set_mode(if on {
                        autostart::Mode::Normal
                    } else {
                        autostart::Mode::High
                    })
                } else {
                    autostart::set(!on)
                };
                if let Err(e) = result {
                    // Di thread lain: kotak pesan modal di thread UI akan memompa pesan Settings.
                    let msg = format!("Couldn't change startup: {}", e.message());
                    std::thread::spawn(move || crate::system::error_box(&msg));
                }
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
            Control::PickLogo { .. } => {
                self.pulses.insert("bar.logo_path".into(), 1.0);
                self.start_anim();
                crate::system::imagepick::pick_image(
                    self.hwnd,
                    crate::system::Notify::new(self.hwnd, WM_LOGO_PICKED),
                );
            }
            Control::AccentMode { current } => {
                self.pulses.insert("menu.highlight".into(), 1.0);
                // Custom dimulai dari warna yang sedang tampil, jadi pindah ke Custom tidak mengubah tampilan.
                let windows = theme::read(self.config.appearance.theme).accent;
                let seed = opts::custom_seed(self.config.menu.highlight, windows);
                let value = opts::accent_toml(current.next(), seed);
                self.write_and_reload("menu", "highlight", &value);
                self.start_anim();
            }
            Control::HexField { text, .. } => {
                self.begin_edit(FieldKind::Hex, &text);
            }
            Control::RadiusField { text, .. } => {
                self.begin_edit(FieldKind::Radius, &text);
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
        self.write_many_and_reload(&[(section, key, value)]);
    }

    /// Tulis beberapa kunci dalam satu simpan atomik, lalu muat ulang sekali.
    fn write_many_and_reload(&mut self, items: &[(&str, &str, &str)]) {
        let path = Config::path();
        let existing = fs::read_to_string(&path).unwrap_or_default();
        let updated = items.iter().fold(existing, |text, (section, key, value)| {
            update_toml_key(&text, section, key, value)
        });
        if crate::persist::save_config(&updated).is_ok() {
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
        // SAFETY: hwnd milik kita.
        let minimized = unsafe { IsIconic(self.hwnd).as_bool() };
        let (w, h, pw, ph) = self.client_size();
        if !paintable(pw, ph, minimized) {
            return;
        }
        let scale = self.scale();
        if self.canvas.is_none() {
            self.canvas = Canvas::new(&self.gpu, self.hwnd).ok();
            self.last_chrome = None;
        }
        let mut settled = self.page_anim >= 1.0 && self.pulses.is_empty();
        for g in &self.groups {
            for row in &g.rows {
                if let Some((key, on)) = toggle_key_state(&row.control) {
                    let target = if on { 1.0 } else { 0.0 };
                    let cur = *self.toggles.entry(key).or_insert(target);
                    settled &= cur == target;
                }
            }
        }
        self.content_h = content_height(&self.groups);
        let max_scroll = (self.content_h - h).max(0.0);
        self.scroll = self.scroll.min(max_scroll);
        self.scroll_target = self.scroll_target.min(max_scroll);

        let sb = sidebar_w(w);
        let l_px = ((sb * scale).round() as i32).clamp(0, pw as i32 - 1);
        // Gulir dibulatkan ke piksel fisik: isi dan sorotan selalu sejajar.
        let scroll_eff = (self.scroll * scale).round() / scale;
        let nav = nav_hit_items(sb);
        let view = View {
            w,
            h,
            dark: self.dark,
            accent: self.accent,
            page: self.page,
            look: self.config.appearance.look,
            scroll: scroll_eff,
            sidebar_y: self.sidebar_y.x,
            page_anim: self.page_anim,
            hover: &self.hover_amt,
            pressed: self.pressed,
            focus: if self.kbd { self.focus } else { None },
            save_failed: crate::persist::save_failed(),
            dragging_bar: self.drag.is_some(),
        };
        let n = PAGES.len();
        let sig = ChromeSig {
            pw,
            ph,
            scale_bits: scale.to_bits(),
            dark: self.dark,
            accent: (self.accent.0, self.accent.1, self.accent.2),
            page: self.page,
            sidebar_y: self.sidebar_y.x.to_bits(),
            nav_hover: std::array::from_fn(|i| {
                self.hover_amt.get(&i).copied().unwrap_or(0.0).to_bits()
            }),
            nav_pressed: self.pressed.filter(|i| *i < n),
            nav_focus: view.focus.filter(|i| *i < n),
        };
        let partial_ok = self.last_chrome == Some(sig);
        let mut cache = self.cache.take();
        let mut content_hits = Vec::new();
        let mut scene = Scene {
            fonts: &self.fonts,
            view: &view,
            toggles: &self.toggles,
            pulses: &self.pulses,
            groups: &self.groups,
            nav: &nav,
            cache: &mut cache,
            settled,
            gen: self.gen,
            scale,
            l_px,
            pane_w_px: pw - l_px as u32,
            hits_out: &mut content_hits,
        };
        let mut ok = false;
        if let Some(canvas) = self.canvas.as_mut() {
            if partial_ok {
                ok = matches!(
                    canvas.frame_rect(pw, ph, scale, (l_px, 0, pw as i32, ph as i32), |dc| {
                        scene.paint(dc, false)
                    }),
                    Ok(true)
                );
            }
            if !ok {
                ok = canvas
                    .frame(pw, ph, scale, |dc| scene.paint(dc, true))
                    .is_ok();
            }
        }
        if ok {
            self.last_chrome = Some(sig);
            self.cache = cache;
        } else {
            self.canvas = None;
            self.last_chrome = None;
            self.cache = None;
        }
        let mut hits = nav;
        hits.extend(content_hits);
        self.hits = hits;
    }

    fn hit_at(&self, x: f32, y: f32) -> Option<usize> {
        self.hits.iter().position(|it| {
            x >= it.rect.left && x <= it.rect.right && y >= it.rect.top && y <= it.rect.bottom
        })
    }

    fn point(&self, lparam: LPARAM) -> (f32, f32) {
        let s = self.scale();
        (
            (lparam.0 & 0xFFFF) as i16 as f32 / s,
            ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / s,
        )
    }

    fn press(&mut self, lparam: LPARAM) {
        let (x, y) = self.point(lparam);
        let (w, h, _, _) = self.client_size();
        if let Some((ty, thumb)) = thumb_geom(h, self.content_h, self.scroll) {
            if x >= w - 14.0 && x >= sidebar_w(w) {
                // Thumb: genggam di titik klik; trek: tengahkan thumb di titik klik.
                let grab = if y >= ty && y <= ty + thumb {
                    y - ty
                } else {
                    thumb / 2.0
                };
                self.drag = Some(grab);
                // SAFETY: jendela milik kita; dilepas di click()/WM_CAPTURECHANGED.
                unsafe {
                    let _ = SetCapture(self.hwnd);
                }
                self.drag_to(y - grab);
                return;
            }
        }
        self.pressed = self.hit_at(x, y);
        self.paint();
    }

    /// Seret thumb: isi langsung mengikuti (tanpa pelunakan).
    fn drag_to(&mut self, thumb_top: f32) {
        let (_, h, _, _) = self.client_size();
        let to = scroll_for_thumb(h, self.content_h, thumb_top);
        self.scroll_target = to;
        self.scroll = to;
        self.paint();
    }

    fn end_drag(&mut self) {
        if self.drag.take().is_some() {
            // SAFETY: melepas capture milik kita.
            unsafe {
                let _ = ReleaseCapture();
            }
            self.paint();
        }
    }

    fn click(&mut self, lparam: LPARAM) {
        if self.drag.is_some() {
            self.end_drag();
            return;
        }
        self.pressed = None;
        let (x, y) = self.point(lparam);
        match self.hit_at(x, y) {
            Some(idx) => self.activate(idx),
            None => {
                self.end_edit();
                self.paint();
            }
        }
    }

    fn activate(&mut self, idx: usize) {
        let Some(kind) = self.hits.get(idx).map(|h| h.kind.clone()) else {
            return;
        };
        if !matches!(
            kind,
            HitKind::Control(Control::HexField { .. } | Control::RadiusField { .. })
        ) {
            self.end_edit();
        }
        match kind {
            HitKind::Page(p) => {
                if self.page != p {
                    self.page = p;
                    self.refresh_groups();
                    self.scroll = 0.0;
                    self.scroll_target = 0.0;
                    self.page_anim = 0.0;
                    self.hover_idx = None;
                    self.hover_amt.clear();
                    self.focus = None;
                    self.start_anim();
                    self.paint();
                }
            }
            HitKind::Control(ctrl) => {
                self.apply_control(ctrl);
                self.paint();
            }
        }
    }

    fn mouse_move(&mut self, lparam: LPARAM) {
        let (x, y) = self.point(lparam);
        if let Some(grab) = self.drag {
            self.drag_to(y - grab);
            return;
        }
        self.mouse = Some((x, y));
        if !self.tracking {
            self.tracking = true;
            let mut t = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            // SAFETY: struct lokal valid, hwnd milik kita.
            unsafe {
                let _ = TrackMouseEvent(&mut t);
            }
        }
        let next = self.hit_at(x, y);
        if next != self.hover_idx {
            self.hover_idx = next;
            self.kbd = false;
            self.start_anim();
        }
    }

    fn mouse_leave(&mut self) {
        self.tracking = false;
        self.mouse = None;
        self.pressed = None;
        if self.hover_idx.take().is_some() {
            self.start_anim();
        }
    }

    fn hovering(&self) -> bool {
        self.hover_idx.is_some()
    }

    fn max_scroll(&self) -> f32 {
        let (_, h, _, _) = self.client_size();
        (self.content_h - h).max(0.0)
    }

    fn scroll_by(&mut self, dy: f32) {
        let next = (self.scroll_target + dy).clamp(0.0, self.max_scroll());
        if (next - self.scroll_target).abs() > 0.5 {
            self.scroll_target = next;
            self.start_anim();
        }
    }

    fn wheel(&mut self, wparam: WPARAM) {
        let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as f32;
        self.scroll_by(-(delta / 120.0) * 60.0);
    }

    /// Keyboard: Tab/Shift+Tab pindah fokus, Spasi/Enter mengaktifkan, panah/PgUp/PgDn/Home/End menggulir.
    fn key(&mut self, vk: VIRTUAL_KEY, shift: bool) -> bool {
        let (_, h, _, _) = self.client_size();
        match vk {
            VK_TAB => {
                let n = self.hits.len();
                if n == 0 {
                    return true;
                }
                self.focus = Some(match (self.focus, shift) {
                    (None, false) => 0,
                    (None, true) => n - 1,
                    (Some(i), false) => (i + 1) % n,
                    (Some(i), true) => (i + n - 1) % n,
                });
                self.kbd = true;
                self.reveal_focus(h);
                self.start_anim();
                self.paint();
            }
            VK_SPACE | VK_RETURN => {
                if let (true, Some(i)) = (self.kbd, self.focus) {
                    self.activate(i);
                }
            }
            VK_DOWN => self.scroll_by(48.0),
            VK_UP => self.scroll_by(-48.0),
            VK_NEXT => self.scroll_by(h * 0.85),
            VK_PRIOR => self.scroll_by(-h * 0.85),
            VK_HOME => self.scroll_by(-self.scroll_target),
            VK_END => self.scroll_by(self.max_scroll()),
            _ => return false,
        }
        true
    }

    /// Gulir seperlunya supaya item berfokus tidak tersembunyi di luar jendela.
    fn reveal_focus(&mut self, h: f32) {
        let Some(it) = self.focus.and_then(|i| self.hits.get(i)) else {
            return;
        };
        if matches!(it.kind, HitKind::Page(_)) {
            return;
        }
        let (top, bottom) = (it.rect.top, it.rect.bottom);
        if top < S2 {
            self.scroll_by(top - S4);
        } else if bottom > h - S2 {
            self.scroll_by(bottom - h + S4);
        }
    }
}

fn toggle_key_state(ctrl: &Control) -> Option<(String, bool)> {
    match ctrl {
        Control::Toggle { on, section, key } => Some((format!("{section}.{key}"), *on)),
        Control::Autostart { on, high } => Some((autostart_key(*high).into(), *on)),
        _ => None,
    }
}

fn autostart_key(high: bool) -> &'static str {
    if high {
        "autostart.high"
    } else {
        "autostart"
    }
}

fn groups_for(c: &Config, page: Page, startup: autostart::Mode) -> Vec<SettingGroup> {
    match page {
        Page::Bar => vec![
            SettingGroup {
                header: "Menu Bar Items",
                rows: vec![
                    toggle_row(
                        "Logo",
                        "Show the logo at the left of the menu bar",
                        c.items.brand,
                        "items",
                        "brand",
                    ),
                    SettingRow {
                        title: "Custom Logo",
                        subtitle: "Use your own image instead of the Windows logo",
                        control: Control::PickLogo {
                            name: crate::system::imagepick::file_name(&c.bar.logo_path),
                        },
                    },
                    reset_logo_row(!c.bar.logo_path.trim().is_empty()),
                    toggle_row(
                        "App Name",
                        "Show the name of the active app",
                        c.items.app_name,
                        "items",
                        "app_name",
                    ),
                    toggle_row(
                        "Clock",
                        "Show the date and time",
                        c.items.clock,
                        "items",
                        "clock",
                    ),
                    toggle_row(
                        "Control Center",
                        "Show the quick controls icon",
                        c.items.control_center,
                        "items",
                        "control_center",
                    ),
                    toggle_row(
                        "AI Assistant",
                        "Show the AI icon",
                        c.items.search,
                        "items",
                        "search",
                    ),
                    toggle_row(
                        "Input Source",
                        "Show the keyboard language badge",
                        c.items.input,
                        "items",
                        "input",
                    ),
                    opt_row(
                        "Input Badge",
                        "Country code or language code",
                        "items",
                        "input_label",
                        opts::INPUT_LABEL,
                        opts::index_of_str(
                            opts::INPUT_LABEL,
                            match c.items.input_label {
                                InputLabel::Country => "\"country\"",
                                InputLabel::Language => "\"language\"",
                            },
                        ),
                    ),
                    toggle_row(
                        "Wi-Fi",
                        "Show the Wi-Fi icon and menu",
                        c.items.wifi,
                        "items",
                        "wifi",
                    ),
                    toggle_row(
                        "Bluetooth",
                        "Show the Bluetooth icon and menu",
                        c.items.bluetooth,
                        "items",
                        "bluetooth",
                    ),
                    SettingRow {
                        title: "Focus",
                        subtitle: "Show the moon icon in the menu bar",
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
                        "Show the sound icon and menu",
                        c.items.volume,
                        "items",
                        "volume",
                    ),
                    toggle_row(
                        "Battery",
                        "Show the battery icon",
                        c.items.battery,
                        "items",
                        "battery",
                    ),
                    toggle_row(
                        "Battery Percentage",
                        "Show the percentage next to the icon",
                        c.items.battery_percent,
                        "items",
                        "battery_percent",
                    ),
                    toggle_row(
                        "Privacy Indicator",
                        "A dot when the camera or microphone is in use",
                        c.items.privacy,
                        "items",
                        "privacy",
                    ),
                    toggle_row(
                        "App Menus",
                        "Show File, Edit, View, Window and Help",
                        c.items.app_menus,
                        "items",
                        "app_menus",
                    ),
                    toggle_row(
                        "Weather",
                        "Show the forecast (needs internet)",
                        c.items.weather,
                        "items",
                        "weather",
                    ),
                    SettingRow {
                        title: "Tray Icons",
                        subtitle: "Show icons of background apps",
                        control: match c.items.tray_icons {
                            TrayMode::Hidden => Control::Cycle {
                                label: "Hidden",
                                next_toml: "\"grouped\"",
                                section: "items",
                                key: "tray_icons",
                            },
                            TrayMode::Grouped => Control::Cycle {
                                label: "Grouped",
                                next_toml: "\"hidden\"",
                                section: "items",
                                key: "tray_icons",
                            },
                        },
                    },
                ],
            },
            SettingGroup {
                header: "AI Usage",
                rows: vec![
                    toggle_row(
                        "Enable",
                        "Reads local logs only. Nothing is sent anywhere.",
                        c.ai.enabled,
                        "ai",
                        "enabled",
                    ),
                    toggle_row(
                        "Show in Menu Bar",
                        "A small token count next to the AI icon",
                        c.ai.show_in_bar,
                        "ai",
                        "show_in_bar",
                    ),
                ],
            },
            SettingGroup {
                header: "Behavior",
                rows: vec![
                    toggle_row(
                        "Auto-hide Menu Bar",
                        "Show it when the pointer reaches the top edge",
                        c.bar.auto_hide,
                        "bar",
                        "auto_hide",
                    ),
                    toggle_row(
                        "Hide on Maximized Window",
                        "Give the space back when a window is maximized",
                        c.bar.hide_on_maximized,
                        "bar",
                        "hide_on_maximized",
                    ),
                    toggle_row(
                        "Keep Windows Below Menu Bar",
                        "Move a window down if its top is hidden behind the bar",
                        c.bar.keep_windows_below,
                        "bar",
                        "keep_windows_below",
                    ),
                    toggle_row(
                        "Show on All Displays",
                        "Show a menu bar on your other screens",
                        c.bar.all_monitors,
                        "bar",
                        "all_monitors",
                    ),
                ],
            },
            SettingGroup {
                header: "System Stats",
                rows: vec![
                    toggle_row(
                        "CPU Usage",
                        "Show it in the menu bar",
                        c.items.stats_cpu,
                        "items",
                        "stats_cpu",
                    ),
                    toggle_row(
                        "Memory Usage",
                        "Show it in the menu bar",
                        c.items.stats_mem,
                        "items",
                        "stats_mem",
                    ),
                    toggle_row(
                        "Disk Activity",
                        "Show it in the menu bar",
                        c.items.stats_disk,
                        "items",
                        "stats_disk",
                    ),
                    toggle_row(
                        "Network Speed",
                        "Show download and upload speed",
                        c.items.stats_net,
                        "items",
                        "stats_net",
                    ),
                ],
            },
        ],
        Page::Island => vec![
            SettingGroup {
                header: "Style",
                rows: vec![
                    toggle_row(
                        "Dynamic Island",
                        "Show the island at the top of the screen",
                        c.pill.enabled,
                        "pill",
                        "enabled",
                    ),
                    SettingRow {
                        title: "Island Style",
                        subtitle: "Notch, floating island or notifications only",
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
                        subtitle: "Show the clock in the notch or in the menu bar",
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
                        "Expand when you point at it",
                        c.pill.open_on_hover,
                        "pill",
                        "open_on_hover",
                    ),
                ],
            },
            SettingGroup {
                header: "Alerts",
                rows: vec![
                    toggle_row(
                        "Now Playing",
                        "Show the music player and equalizer",
                        c.pill.media,
                        "pill",
                        "media",
                    ),
                    toggle_row(
                        "Volume",
                        "Show volume changes in the island",
                        c.pill.volume,
                        "pill",
                        "volume",
                    ),
                    toggle_row(
                        "Notifications",
                        "Show incoming notifications in the island",
                        c.pill.notifications,
                        "pill",
                        "notifications",
                    ),
                    toggle_row(
                        "Battery Alerts",
                        "Charger plugged in or out, and low battery",
                        c.pill.battery,
                        "pill",
                        "battery",
                    ),
                    toggle_row(
                        "Brightness",
                        "Show brightness changes in the island",
                        c.pill.brightness,
                        "pill",
                        "brightness",
                    ),
                    toggle_row(
                        "Caps Lock",
                        "Show when Caps Lock is on",
                        c.pill.caps_lock,
                        "pill",
                        "caps_lock",
                    ),
                    toggle_row(
                        "Copied",
                        "Show a brief badge after you copy",
                        c.pill.copied,
                        "pill",
                        "copied",
                    ),
                    toggle_row(
                        "Hide Windows Volume & Brightness Popups",
                        "Use the island instead of the Windows popups",
                        c.pill.hide_windows_osd,
                        "pill",
                        "hide_windows_osd",
                    ),
                    toggle_row(
                        "Hide Windows Notification Banners",
                        "Show notifications in the island instead",
                        c.pill.hide_windows_toasts,
                        "pill",
                        "hide_windows_toasts",
                    ),
                ],
            },
            SettingGroup {
                header: "Lyrics",
                rows: vec![
                    toggle_row(
                        "Lyrics in Menu Bar",
                        "Show the current lyric while music plays",
                        c.items.lyrics,
                        "items",
                        "lyrics",
                    ),
                    toggle_row(
                        "Lyrics in Music Player",
                        "Show lyrics inside the island's music player",
                        c.pill.lyrics,
                        "pill",
                        "lyrics",
                    ),
                    toggle_row(
                        "Find Lyrics Online",
                        "Sends the song title and artist to LRCLIB, only while this is on",
                        c.lyrics.online,
                        "lyrics",
                        "online",
                    ),
                ],
            },
            SettingGroup {
                header: "Island Tabs",
                rows: vec![
                    toggle_row(
                        "Timer Tab",
                        "Countdown timers with a live ring",
                        c.pill.timer,
                        "pill",
                        "timer",
                    ),
                    toggle_row(
                        "Clipboard Tab",
                        "Keep a short history of what you copy",
                        c.pill.clipboard,
                        "pill",
                        "clipboard",
                    ),
                    toggle_row(
                        "Shelf Tab",
                        "Drop files here to keep them handy",
                        c.pill.shelf,
                        "pill",
                        "shelf",
                    ),
                    toggle_row(
                        "System Tab",
                        "Live CPU, memory and network graphs",
                        c.pill.system,
                        "pill",
                        "system",
                    ),
                    toggle_row(
                        "Calendar Tab",
                        "A full month calendar with today highlighted",
                        c.pill.calendar,
                        "pill",
                        "calendar",
                    ),
                ],
            },
        ],
        Page::Appearance => vec![
            SettingGroup {
                header: "Style & Glass",
                rows: vec![
                    SettingRow {
                        title: "Visual Style",
                        subtitle: "Choose how the menu bar and panels look",
                        control: Control::LookPicker {
                            current: c.appearance.look,
                        },
                    },
                    SettingRow {
                        title: "Theme",
                        subtitle: "Match Windows, or choose light or dark",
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
                        subtitle: "The material behind the menu bar",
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
                    clear_text_row(c),
                    opt_row(
                        "Glass Transparency",
                        "How see-through the bar and menus are",
                        "appearance",
                        "transparency",
                        opts::TRANSPARENCY,
                        opts::index_of_num(
                            opts::TRANSPARENCY,
                            f64::from(c.appearance.transparency),
                        ),
                    ),
                    toggle_row(
                        "Reduce Transparency",
                        "Use solid colors instead of glass",
                        c.appearance.reduce_transparency,
                        "appearance",
                        "reduce_transparency",
                    ),
                    toggle_row(
                        "Menu Blur",
                        "Blur the background behind menus and panels",
                        c.menu.blur,
                        "menu",
                        "blur",
                    ),
                    toggle_row(
                        "Menu Shadow",
                        "Soft shadow around menus and panels",
                        c.menu.shadow,
                        "menu",
                        "shadow",
                    ),
                ],
            },
            SettingGroup {
                header: "Accent",
                rows: accent_rows(c.menu.highlight),
            },
            SettingGroup {
                header: "Screen Corners",
                rows: vec![
                    toggle_row(
                        "Rounded Screen Corners",
                        "Round all four corners of every display",
                        c.corners.enabled,
                        "corners",
                        "enabled",
                    ),
                    SettingRow {
                        title: "Corner Radius",
                        subtitle: "Type a size from 2 to 48 px",
                        control: Control::RadiusField {
                            text: c.corners.radius_logical().to_string(),
                            editing: false,
                            selected: false,
                            error: false,
                        },
                    },
                    opt_row(
                        "In Fullscreen",
                        if c.corners.fullscreen == crate::config::CornerFullscreen::Keep {
                            "Games on that display may lose VRR and gain a frame of lag"
                        } else {
                            "Hidden only on the display showing a fullscreen app or game"
                        },
                        "corners",
                        "fullscreen",
                        opts::CORNER_FULLSCREEN,
                        opts::index_of_str(
                            opts::CORNER_FULLSCREEN,
                            match c.corners.fullscreen {
                                crate::config::CornerFullscreen::Hide => "\"hide\"",
                                crate::config::CornerFullscreen::Keep => "\"keep\"",
                            },
                        ),
                    ),
                ],
            },
        ],
        Page::Layout => {
            let fmt = ClockFmt::parse(&c.clock.format);
            let notch_clock = c.pill.enabled && c.pill.clock == ClockPlace::Notch;
            let clock_row = |title: &'static str,
                             subtitle: &'static str,
                             id: &'static str,
                             label: &str,
                             next: ClockFmt| SettingRow {
                title,
                subtitle,
                control: Control::Choice {
                    label: label.to_string(),
                    id,
                    writes: vec![("clock", "format", next.toml())],
                    enabled: true,
                },
            };
            let base = fmt.unwrap_or_default();
            let hour = |h12: bool| if h12 { "12-hour" } else { "24-hour" };
            let secs = |on: bool| if on { "On" } else { "Off" };
            let next_date = |d: DateFmt| match (d, notch_clock) {
                (DateFmt::Short, _) => DateFmt::Long,
                // Dengan jam di notch, bar selalu menampilkan tanggal; "Off" hanya untuk jam di bar.
                (DateFmt::Long, true) => DateFmt::Short,
                (DateFmt::Long, false) => DateFmt::Off,
                (DateFmt::Off, _) => DateFmt::Short,
            };
            vec![
                SettingGroup {
                    header: "Menu Bar",
                    rows: vec![opt_row(
                        "Menu Bar Height",
                        "Compact is 24, Tall is 30",
                        "bar",
                        "height",
                        opts::BAR_HEIGHT,
                        opts::index_of_num(opts::BAR_HEIGHT, f64::from(c.bar.height)),
                    )],
                },
                SettingGroup {
                    header: "Clock",
                    rows: vec![
                        clock_row(
                            "Time Format",
                            "24-hour or 12-hour clock",
                            "clock.time",
                            fmt.map_or("Custom", |f| hour(f.hour12)),
                            ClockFmt {
                                hour12: !base.hour12,
                                ..base
                            },
                        ),
                        clock_row(
                            "Seconds",
                            "Show seconds in the time",
                            "clock.seconds",
                            fmt.map_or("Custom", |f| secs(f.seconds)),
                            ClockFmt {
                                seconds: !base.seconds,
                                ..base
                            },
                        ),
                        clock_row(
                            "Date",
                            "Show the day and date next to the time",
                            "clock.date",
                            fmt.map_or("Custom", |f| f.date.label()),
                            ClockFmt {
                                date: if fmt.is_some() {
                                    next_date(base.date)
                                } else {
                                    DateFmt::Short
                                },
                                ..base
                            },
                        ),
                    ],
                },
                SettingGroup {
                    header: "Text",
                    rows: vec![opt_row(
                        "Text Size",
                        "Size of the menu bar text",
                        "text",
                        "size",
                        opts::TEXT_SIZE,
                        opts::index_of_num(opts::TEXT_SIZE, f64::from(c.text.size)),
                    )],
                },
            ]
        }
        Page::General => vec![
            SettingGroup {
                header: "Weather",
                rows: vec![
                    SettingRow {
                        title: "Temperature Unit",
                        subtitle: "Celsius or Fahrenheit",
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
                        "Use colors for sun, rain and storm icons",
                        c.weather.colored_icons,
                        "weather",
                        "colored_icons",
                    ),
                ],
            },
            SettingGroup {
                header: "General",
                rows: vec![
                    SettingRow {
                        title: "Open at Login",
                        subtitle: "Start wictop when you sign in",
                        control: Control::Autostart {
                            on: startup != autostart::Mode::Off,
                            high: false,
                        },
                    },
                    SettingRow {
                        title: "High Priority Startup",
                        subtitle: "Start right at sign-in, ahead of other startup apps",
                        control: Control::Autostart {
                            on: startup == autostart::Mode::High,
                            high: true,
                        },
                    },
                    toggle_row(
                        "Greeting on Startup",
                        "Show a short hello while wictop starts",
                        c.startup.hello,
                        "startup",
                        "hello",
                    ),
                    opt_row(
                        "Greeting Length",
                        "How long the startup hello stays",
                        "startup",
                        "hello_duration_ms",
                        opts::GREETING_MS,
                        opts::index_of_num(
                            opts::GREETING_MS,
                            f64::from(c.startup.hello_duration_ms),
                        ),
                    ),
                    toggle_row(
                        "Confirm Power Actions",
                        "Ask first before restart, shut down or sign out",
                        c.power.confirm,
                        "power",
                        "confirm",
                    ),
                    opt_row(
                        "Confirmation Countdown",
                        "Run the action automatically when time runs out",
                        "power",
                        "confirm_timeout_s",
                        opts::POWER_TIMEOUT,
                        opts::index_of_num(
                            opts::POWER_TIMEOUT,
                            f64::from(c.power.confirm_timeout_s),
                        ),
                    ),
                    SettingRow {
                        title: "Advanced",
                        subtitle: "Edit your settings in a text editor",
                        control: Control::OpenConfig,
                    },
                ],
            },
        ],
    }
}

/// Subjudul baris yang lebih panjang dari ruangnya: potong di tengah dengan "…" dan pertahankan
/// ekstensi (mis. "avatars-XF0Q…iFZ.png"). `max` = jumlah karakter (bukan byte) maksimum hasil.
fn middle_ellipsis(name: &str, max: usize) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= max {
        return name.to_string();
    }
    match max {
        0 => return String::new(),
        1 => return "…".to_string(),
        _ => {}
    }
    // Ekstensi: titik terakhir (bukan di awal) dengan paling banyak 5 karakter sesudahnya.
    let ext_at = chars
        .iter()
        .rposition(|&c| c == '.')
        .filter(|&i| i > 0 && chars.len() - i <= 6);
    if let Some(i) = ext_at {
        let ext = &chars[i..];
        // Sisa untuk bagian depan + belakang batang (minimal 2 karakter agar masih bermakna).
        if let Some(keep) = max.checked_sub(1 + ext.len()).filter(|&k| k >= 2) {
            let stem = &chars[..i];
            let (head, tail) = (keep.div_ceil(2), keep / 2);
            let mut out: String = stem[..head].iter().collect();
            out.push('…');
            out.extend(&stem[stem.len() - tail..]);
            out.extend(ext);
            return out;
        }
    }
    let keep = max - 1;
    let (head, tail) = (keep.div_ceil(2), keep / 2);
    let mut out: String = chars[..head].iter().collect();
    out.push('…');
    out.extend(&chars[chars.len() - tail..]);
    out
}

/// Potong `name` di tengah sampai `fits` (pengukur lebar nyata) menerimanya; hasil terpanjang yang muat.
fn fit_middle(name: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(name) {
        return name.to_string();
    }
    let (mut lo, mut hi) = (0usize, name.chars().count());
    // lo selalu muat (0 karakter = kosong), hi tidak.
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        if fits(&middle_ellipsis(name, mid)) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    middle_ellipsis(name, lo)
}

/// Lebar teks (px logis) menurut DirectWrite untuk format `fmt`.
fn text_width(factory: &IDWriteFactory, fmt: &IDWriteTextFormat, s: &str) -> f32 {
    let wide: Vec<u16> = s.encode_utf16().collect();
    // SAFETY: objek DirectWrite lokal.
    unsafe {
        factory
            .CreateTextLayout(&wide, fmt, 10_000.0, 100.0)
            .and_then(|l| {
                let mut m = DWRITE_TEXT_METRICS::default();
                l.GetMetrics(&mut m)?;
                Ok(m.widthIncludingTrailingWhitespace)
            })
            .unwrap_or(f32::MAX)
    }
}

/// Subjudul yang ditampilkan: nama berkas logo kustom (dipotong di tengah agar muat) bila terpasang,
/// selain itu subjudul biasa.
fn row_subtitle(row: &SettingRow, fonts: &Fonts, width: f32) -> String {
    match &row.control {
        Control::PickLogo { name } if !name.is_empty() => {
            fit_middle(name, |s| text_width(&fonts.factory, &fonts.sub, s) <= width)
        }
        _ => row.subtitle.to_string(),
    }
}

/// "Bar Text": warna teks bar tanpa latar. Nonaktif (redup) bila bar memakai latar.
fn clear_text_row(c: &Config) -> SettingRow {
    let clear = c.appearance.effective_backdrop() == crate::config::Backdrop::None;
    let current = opts::index_of_str(
        opts::CLEAR_TEXT,
        match c.appearance.clear_text {
            crate::config::ClearText::Auto => "\"auto\"",
            crate::config::ClearText::White => "\"white\"",
            crate::config::ClearText::Black => "\"black\"",
        },
    );
    let mut row = opt_row(
        "Bar Text",
        if clear {
            "Follow the background, or always white or black"
        } else {
            "Only for a menu bar without backdrop"
        },
        "appearance",
        "clear_text",
        opts::CLEAR_TEXT,
        current,
    );
    if let Control::Choice { enabled, .. } = &mut row.control {
        *enabled = clear;
    }
    row
}

/// Baris yang mengosongkan logo kustom (kembali ke logo Windows). Nonaktif bila tidak ada logo kustom.
fn reset_logo_row(has_custom: bool) -> SettingRow {
    SettingRow {
        title: "Reset Logo",
        subtitle: "Go back to the Windows logo",
        control: Control::Choice {
            label: "Reset".to_string(),
            id: "bar.logo_path",
            writes: vec![("bar", "logo_path", "\"\"".to_string())],
            enabled: has_custom,
        },
    }
}

/// (teks tombol, kunci denyut) untuk kontrol bertipe siklus.
fn cycle_view(ctrl: &Control) -> (String, String) {
    match ctrl {
        Control::Cycle {
            label,
            section,
            key,
            ..
        } => (label.to_string(), format!("{section}.{key}")),
        Control::Choice { label, id, .. } => (label.clone(), (*id).to_string()),
        Control::PickLogo { .. } => ("Choose…".to_string(), "bar.logo_path".to_string()),
        Control::AccentMode { current } => {
            (current.label().to_string(), "menu.highlight".to_string())
        }
        _ => (String::new(), String::new()),
    }
}

/// Baris siklus dari tabel opsi: tombol memperlihatkan opsi sekarang ("Custom" bila nilai di config
/// tidak ada di tabel) dan klik menulis opsi berikutnya (dari awal tabel bila Custom).
fn opt_row(
    title: &'static str,
    subtitle: &'static str,
    section: &'static str,
    key: &'static str,
    table: &[Opt],
    current: Option<usize>,
) -> SettingRow {
    let next = current.map_or(0, |i| (i + 1) % table.len());
    SettingRow {
        title,
        subtitle,
        control: Control::Choice {
            label: current.map_or("Custom", |i| table[i].label).to_string(),
            id: key_id(section, key),
            writes: vec![(section, key, table[next].toml.to_string())],
            enabled: true,
        },
    }
}

/// Terapkan ketikan yang sedang berjalan ke baris kolom yang sejenis (isi, pilihan, galat, pratinjau).
fn apply_edit(groups: &mut [SettingGroup], ed: &FieldEdit) {
    for row in groups.iter_mut().flat_map(|g| g.rows.iter_mut()) {
        match (&mut row.control, ed.kind) {
            (
                Control::HexField {
                    text,
                    editing,
                    selected,
                    error,
                    swatch,
                },
                FieldKind::Hex,
            ) => {
                *text = ed.buf.clone();
                *editing = true;
                *selected = ed.selected;
                *error = ed.error();
                if let HexStatus::Valid(c) = opts::hex_status(&ed.buf) {
                    *swatch = c;
                }
            }
            (
                Control::RadiusField {
                    text,
                    editing,
                    selected,
                    error,
                },
                FieldKind::Radius,
            ) => {
                *text = ed.buf.clone();
                *editing = true;
                *selected = ed.selected;
                *error = ed.error();
            }
            _ => {}
        }
    }
}

/// Baris "Accent Color" (+ "Custom Color" bila Custom). Nilai config tak dikenali tidak sampai di sini
/// (config yang gagal dibaca tidak pernah menjadi `Config`).
fn accent_rows(h: Highlight) -> Vec<SettingRow> {
    let mut rows = vec![SettingRow {
        title: "Accent Color",
        subtitle: "Toggles, sliders and menu highlights",
        control: Control::AccentMode {
            current: AccentChoice::of(h),
        },
    }];
    if let Highlight::Fixed(c) = h {
        rows.push(SettingRow {
            title: "Custom Color",
            subtitle: "Type a hex code like #FF7A00",
            control: Control::HexField {
                text: opts::hex_string(c),
                editing: false,
                selected: false,
                error: false,
                swatch: c,
            },
        });
    }
    rows
}

/// Kunci denyut statis per (bagian, kunci) yang dipakai baris siklus.
fn key_id(section: &'static str, key: &'static str) -> &'static str {
    match (section, key) {
        ("bar", "logo") => "bar.logo",
        ("bar", "height") => "bar.height",
        ("appearance", "clear_text") => "appearance.clear_text",
        ("items", "input_label") => "items.input_label",
        ("text", "size") => "text.size",
        ("appearance", "transparency") => "appearance.transparency",
        ("power", "confirm_timeout_s") => "power.confirm_timeout_s",
        ("startup", "hello_duration_ms") => "startup.hello_duration_ms",
        _ => "choice",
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

/// Keadaan tampilan satu frame (nilai turunan dari `State`; juga dipakai tes render offscreen).
struct View<'a> {
    w: f32,
    h: f32,
    dark: bool,
    accent: Rgb,
    page: Page,
    look: LookStyle,
    scroll: f32,
    sidebar_y: f32,
    page_anim: f32,
    /// Seberapa "menyala" sorotan hover tiap item (0..1), untuk transisi halus.
    hover: &'a HashMap<usize, f32>,
    pressed: Option<usize>,
    /// Item berfokus keyboard; cincin fokus hanya digambar bila `Some`.
    focus: Option<usize>,
    save_failed: bool,
    dragging_bar: bool,
}

/// Warna ikon tiap halaman (gaya pengaturan macOS: kotak berwarna, glyph putih).
fn page_tint(page: Page) -> Rgb {
    match page {
        Page::Bar => Rgb(10, 132, 255),
        Page::Island => Rgb(191, 90, 242),
        Page::Appearance => Rgb(255, 55, 95),
        Page::Layout => Rgb(255, 159, 10),
        Page::General => Rgb(48, 209, 88),
    }
}

/// Kotak ikon berwarna dengan glyph putih di tengahnya.
unsafe fn draw_tile(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    r: D2D_RECT_F,
    tint: Rgb,
    glyph: &str,
    fmt: &IDWriteTextFormat,
    alpha: f32,
) {
    brush.SetColor(&color(tint, alpha));
    dc.FillRoundedRectangle(&rounded(r, (r.right - r.left) * 0.27), brush);
    draw_text(dc, brush, glyph, fmt, r, (Rgb(255, 255, 255), alpha));
}

pub(crate) struct Pal {
    pub(crate) bg: Rgb,
    pub(crate) sidebar_bg: Rgb,
    pub(crate) card_bg: (Rgb, f32),
    pub(crate) border: (Rgb, f32),
    pub(crate) text: (Rgb, f32),
    pub(crate) muted: (Rgb, f32),
    pub(crate) hover_bg: (Rgb, f32),
}

pub(crate) fn pal(dark: bool) -> Pal {
    let (white, black) = (Rgb(255, 255, 255), Rgb(0, 0, 0));
    if dark {
        Pal {
            bg: Rgb(28, 28, 30),
            sidebar_bg: Rgb(36, 36, 38),
            card_bg: (white, 0.06),
            border: (white, 0.10),
            text: (white, 0.92),
            muted: (white, 0.58),
            hover_bg: (white, 0.08),
        }
    } else {
        Pal {
            bg: Rgb(245, 245, 247),
            sidebar_bg: Rgb(236, 236, 240),
            card_bg: (white, 0.92),
            border: (black, 0.09),
            text: (black, 0.88),
            muted: (black, 0.56),
            hover_bg: (black, 0.06),
        }
    }
}

/// Geometri panel konten (satu sumber untuk menggambar dan hit-test).
#[derive(Clone, Copy)]
struct Pane {
    avail: f32,
    compact: bool,
    dark: bool,
    accent: Rgb,
    page: Page,
    page_anim: f32,
}

impl Pane {
    /// (x kiri kartu relatif panel, lebar kartu, padding).
    fn layout(&self) -> (f32, f32, f32) {
        let pad = if self.compact { S4 } else { S6 };
        let cw = (self.avail - 2.0 * pad).clamp(180.0, CONTENT_MAX_W);
        (((self.avail - cw) / 2.0).max(pad), cw, pad)
    }
}

/// Tinggi total isi halaman (dp), termasuk jarak bawah.
fn content_height(groups: &[SettingGroup]) -> f32 {
    let mut y = S6 + 32.0 + S4;
    for g in groups {
        let gh: f32 = g.rows.iter().map(|r| row_height(&r.control)).sum();
        y += SECTION_H + S2 + gh + S6;
    }
    y
}

/// Ukuran klien minimum (piksel fisik) agar menggambar masuk akal; di bawahnya (jendela
/// diminimalkan = klien 0x0) frame dilewati dan digambar ulang saat dipulihkan.
const MIN_PAINT_PX: u32 = 64;

/// Layak digambar? Tidak saat diminimalkan atau klien terlalu kecil.
fn paintable(pw: u32, ph: u32, minimized: bool) -> bool {
    !minimized && pw >= MIN_PAINT_PX && ph >= MIN_PAINT_PX
}

/// Tinggi minimum thumb scrollbar (dp).
const THUMB_MIN: f32 = 28.0;

/// Geometri thumb scrollbar (y, tinggi) bila konten lebih tinggi dari jendela.
fn thumb_geom(h: f32, total: f32, scroll: f32) -> Option<(f32, f32)> {
    if total <= h + 1.0 {
        return None;
    }
    let track = h - 2.0 * S2;
    // Jendela kecil/diminimalkan: tidak ada tempat untuk thumb (clamp akan panic bila min > max).
    if track < THUMB_MIN {
        return None;
    }
    let thumb = (track * h / total).clamp(THUMB_MIN, track);
    let y = S2 + (track - thumb) * (scroll / (total - h)).clamp(0.0, 1.0);
    Some((y, thumb))
}

/// Posisi gulir untuk thumb yang bagian atasnya berada di `thumb_top`.
fn scroll_for_thumb(h: f32, total: f32, thumb_top: f32) -> f32 {
    let Some((_, thumb)) = thumb_geom(h, total, 0.0) else {
        return 0.0;
    };
    let track = h - 2.0 * S2;
    (((thumb_top - S2) / (track - thumb).max(1.0)).clamp(0.0, 1.0)) * (total - h)
}

/// Satu langkah pelunakan gulir berbasis waktu: komposisi langkah-langkah kecil sama persis dengan
/// satu langkah besar (hasil identik di 60/144/180 Hz). Mengembalikan (posisi baru, masih bergerak);
/// berhenti tepat di target bila selisih < 1/4 piksel fisik (`scale` = piksel fisik per dp).
fn ease_scroll(cur: f32, target: f32, dt: f32, scale: f32) -> (f32, bool) {
    let diff = target - cur;
    if diff.abs() * scale > 0.25 {
        (cur + diff * (1.0 - (-dt * SCROLL_RATE).exp()), true)
    } else {
        (target, false)
    }
}

/// Kotak hit item sidebar (tetap; tidak bergantung pada gulir).
fn nav_hit_items(sb: f32) -> Vec<HitItem> {
    PAGES
        .iter()
        .enumerate()
        .map(|(i, (page, _, _))| HitItem {
            rect: rect(10.0, nav_y(i), sb - 20.0, NAV_H),
            kind: HitKind::Page(*page),
        })
        .collect()
}

unsafe fn focus_ring(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    r: D2D_RECT_F,
    radius: f32,
    accent: Rgb,
) {
    brush.SetColor(&color(accent, 0.95));
    dc.DrawRoundedRectangle(
        &rounded(
            rect(
                r.left + 1.0,
                r.top + 1.0,
                r.right - r.left - 2.0,
                r.bottom - r.top - 2.0,
            ),
            radius,
        ),
        brush,
        2.0,
        None,
    );
}

/// Sidebar: latar, logo, pil aktif, item (dengan hover/tekan/fokus). `nav` = kotak hit item.
fn draw_chrome(
    dc: &ID2D1DeviceContext,
    fonts: &Fonts,
    v: &View,
    nav: &[HitItem],
) -> windows::core::Result<()> {
    let p = pal(v.dark);
    let sb = sidebar_w(v.w);
    let compact = sb < SIDEBAR_W;
    let glow = |i: usize| {
        v.hover.get(&i).copied().unwrap_or(0.0) + if v.pressed == Some(i) { 0.9 } else { 0.0 }
    };
    unsafe {
        let brush = dc.CreateSolidColorBrush(&color(p.sidebar_bg, 1.0), None)?;
        // +1 dp: tidak ada celah buram-sebagian di batas sidebar/panel pada DPI pecahan.
        dc.FillRectangle(&rect(0.0, 0.0, sb + 1.0, v.h), &brush);
        brush.SetColor(&color(p.border.0, p.border.1));
        dc.FillRectangle(&rect(sb - 1.0, 0.0, 1.0, v.h), &brush);

        if compact {
            let _ = crate::bar::paint::draw_logo(dc, sb / 2.0, 36.0, 28.0);
        } else {
            let _ = crate::bar::paint::draw_logo(dc, 32.0, 36.0, 28.0);
            draw_text(
                dc,
                &brush,
                "wictop",
                &fonts.app,
                rect(54.0, 16.0, sb - 66.0, 22.0),
                p.text,
            );
            draw_text(
                dc,
                &brush,
                "Settings",
                &fonts.sub,
                rect(54.0, 37.0, sb - 66.0, 16.0),
                p.muted,
            );
        }

        // Pil indikator halaman aktif yang meluncur mulus dengan pegas.
        brush.SetColor(&color(p.hover_bg.0, p.hover_bg.1 * 1.9));
        dc.FillRoundedRectangle(
            &rounded(rect(10.0, v.sidebar_y, sb - 20.0, NAV_H), CTRL_R + 1.0),
            &brush,
        );

        for (i, ((page, icon, label), it)) in PAGES.iter().zip(nav).enumerate() {
            let r = it.rect;
            let selected = *page == v.page;
            if !selected && glow(i) > 0.0 {
                brush.SetColor(&color(p.hover_bg.0, p.hover_bg.1 * glow(i)));
                dc.FillRoundedRectangle(&rounded(r, CTRL_R + 1.0), &brush);
            }
            let fg = p.text;
            let tint = page_tint(*page);
            if compact {
                let t = rect(
                    r.left + ((r.right - r.left) - TILE) / 2.0,
                    r.top + (NAV_H - TILE) / 2.0,
                    TILE,
                    TILE,
                );
                draw_tile(dc, &brush, t, tint, icon, &fonts.icon, 1.0);
            } else {
                let t = rect(r.left + 8.0, r.top + (NAV_H - TILE) / 2.0, TILE, TILE);
                draw_tile(dc, &brush, t, tint, icon, &fonts.icon, 1.0);
                draw_text(
                    dc,
                    &brush,
                    label,
                    &fonts.row,
                    rect(r.left + 44.0, r.top, r.right - r.left - 52.0, NAV_H),
                    fg,
                );
            }
            if v.focus == Some(i) {
                focus_ring(
                    dc,
                    &brush,
                    rect(
                        r.left - 2.0,
                        r.top - 2.0,
                        r.right - r.left + 4.0,
                        NAV_H + 4.0,
                    ),
                    CTRL_R + 3.0,
                    v.accent,
                );
            }
        }
    }
    Ok(())
}

/// Isi halaman (judul, kartu grup, baris, kontrol) TANPA sorotan hover/fokus. `x0` = tepi kiri panel
/// di `dc`, `origin_y` = y awal judul, `clip` = area yang boleh digambar. Kotak hit (koordinat `dc`)
/// ditambahkan ke `hits`. Tidak bergantung pada posisi gulir: gulir hanya menggeser `origin_y`.
#[allow(clippy::too_many_arguments)]
fn draw_content(
    dc: &ID2D1DeviceContext,
    fonts: &Fonts,
    pane: &Pane,
    toggles: &HashMap<String, f32>,
    pulses: &HashMap<String, f32>,
    groups: &[SettingGroup],
    x0: f32,
    origin_y: f32,
    clip: D2D_RECT_F,
    hits: &mut Vec<HitItem>,
) -> windows::core::Result<()> {
    let (dark, accent) = (pane.dark, pane.accent);
    let p = pal(dark);
    let page_ease = 1.0 - (1.0 - pane.page_anim.clamp(0.0, 1.0)).powi(3);
    let page_slide = (1.0 - page_ease) * 12.0;
    let text_a = (p.text.0, p.text.1 * page_ease);
    let muted_a = (p.muted.0, p.muted.1 * page_ease);
    let (cx_rel, cw, _) = pane.layout();
    let cx = x0 + cx_rel;
    let inner = S4;
    unsafe {
        let brush = dc.CreateSolidColorBrush(&color(p.bg, 1.0), None)?;
        dc.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

        let page_name = PAGES
            .iter()
            .find(|(pg, _, _)| *pg == pane.page)
            .map(|(_, _, l)| *l)
            .unwrap_or("Settings");
        let mut y = origin_y + page_slide;
        let (page_icon, tint) = PAGES
            .iter()
            .find(|(pg, _, _)| *pg == pane.page)
            .map(|(pg, i, _)| (*i, page_tint(*pg)))
            .unwrap_or(("", accent));
        draw_tile(
            dc,
            &brush,
            rect(cx + S1, y + 2.0, 28.0, 28.0),
            tint,
            page_icon,
            &fonts.icon,
            page_ease,
        );
        draw_text(
            dc,
            &brush,
            page_name,
            &fonts.page_title,
            rect(cx + S1 + 38.0, y, cw - 38.0, 32.0),
            text_a,
        );
        y += 32.0 + S4;

        for group in groups {
            draw_text(
                dc,
                &brush,
                group.header,
                &fonts.section,
                rect(cx + S1, y, cw, SECTION_H),
                text_a,
            );
            y += SECTION_H + S2;

            let gh: f32 = group.rows.iter().map(|r| row_height(&r.control)).sum();
            let gr = rect(cx, y, cw, gh);
            brush.SetColor(&color(p.card_bg.0, p.card_bg.1 * page_ease));
            dc.FillRoundedRectangle(&rounded(gr, CARD_R), &brush);
            brush.SetColor(&color(p.border.0, p.border.1 * page_ease));
            dc.DrawRoundedRectangle(&rounded(gr, CARD_R), &brush, 1.0, None);

            let mut ry = y;
            for (ri, row) in group.rows.iter().enumerate() {
                if ri > 0 {
                    ry += row_height(&group.rows[ri - 1].control);
                    brush.SetColor(&color(p.border.0, p.border.1 * 0.7 * page_ease));
                    dc.FillRectangle(&rect(cx + inner, ry, cw - 2.0 * inner, 1.0), &brush);
                }
                if let Control::LookPicker { current } = row.control {
                    draw_text(
                        dc,
                        &brush,
                        row.title,
                        &fonts.row,
                        rect(cx + inner, ry + 8.0, cw - 2.0 * inner, 18.0),
                        text_a,
                    );
                    draw_text(
                        dc,
                        &brush,
                        row.subtitle,
                        &fonts.sub,
                        rect(cx + inner, ry + 26.0, cw - 2.0 * inner, 16.0),
                        muted_a,
                    );
                    let card_w = (cw - 2.0 * inner - 2.0 * PICKER_GAP) / 3.0;
                    let card_h = (card_w * 0.62).min(PICKER_ROW_H - 106.0);
                    let pulse = pulses.get("appearance.look").copied().unwrap_or(0.0);
                    for (k, (look, name, caption)) in LOOKS.iter().enumerate() {
                        let r = rect(
                            cx + inner + k as f32 * (card_w + PICKER_GAP),
                            ry + 54.0,
                            card_w,
                            card_h,
                        );
                        hits.push(HitItem {
                            rect: rect(
                                r.left - 4.0,
                                r.top - 4.0,
                                card_w + 8.0,
                                card_h + PICKER_LABEL_H,
                            ),
                            kind: HitKind::Control(Control::LookPicker { current: *look }),
                        });
                        let selected = *look == current;
                        // Kartu terpilih sedikit "membal" saat baru dipilih.
                        let grow = if selected { pulse * 2.0 } else { 0.0 };
                        let pr = rect(
                            r.left - grow,
                            r.top - grow,
                            card_w + 2.0 * grow,
                            card_h + 2.0 * grow,
                        );
                        draw_look_preview(dc, &brush, pr, *look, dark, accent, page_ease);
                        if selected {
                            brush.SetColor(&color(accent, page_ease));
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
                                2.5,
                                None,
                            );
                        }
                        draw_text(
                            dc,
                            &brush,
                            name,
                            &fonts.pill,
                            rect(r.left, r.top + card_h + 8.0, card_w, 18.0),
                            if selected {
                                (accent, page_ease)
                            } else {
                                text_a
                            },
                        );
                        draw_text(
                            dc,
                            &brush,
                            caption,
                            &fonts.sub_center,
                            rect(r.left, r.top + card_h + 27.0, card_w, 16.0),
                            muted_a,
                        );
                    }
                    continue;
                }
                let ctrl_w = match &row.control {
                    Control::Toggle { .. } | Control::Autostart { .. } => TOGGLE_W,
                    Control::Cycle { .. }
                    | Control::Choice { .. }
                    | Control::PickLogo { .. }
                    | Control::AccentMode { .. }
                    | Control::LookPicker { .. } => CYCLE_W,
                    Control::HexField { .. } => HEX_SWATCH_W + HEX_W,
                    Control::RadiusField { .. } => NUM_W + NUM_UNIT_W,
                    Control::OpenConfig => OPEN_W,
                };
                let ctrl_r = rect(
                    cx + cw - inner - ctrl_w,
                    ry + (ROW_H - CTRL_H) / 2.0,
                    ctrl_w,
                    CTRL_H,
                );
                let row_enabled = !matches!(row.control, Control::Choice { enabled: false, .. });
                if row_enabled {
                    hits.push(HitItem {
                        rect: rect(cx, ry, cw, ROW_H),
                        kind: HitKind::Control(row.control.clone()),
                    });
                }
                let dim = if row_enabled {
                    1.0
                } else {
                    crate::tokens::DISABLED_ALPHA
                };

                let text_w = (cw - ctrl_w - 3.0 * inner).max(80.0);
                draw_text(
                    dc,
                    &brush,
                    row.title,
                    &fonts.row,
                    rect(cx + inner, ry + 7.0, text_w, 18.0),
                    text_a,
                );
                draw_text(
                    dc,
                    &brush,
                    &row_subtitle(row, fonts, text_w),
                    &fonts.sub,
                    rect(cx + inner, ry + 25.0, text_w, 16.0),
                    muted_a,
                );

                match &row.control {
                    Control::Toggle { on, section, key } => {
                        let tx = cx + cw - inner - TOGGLE_W;
                        let ty = ry + (ROW_H - TOGGLE_H) / 2.0;
                        let pos = toggles
                            .get(&format!("{section}.{key}"))
                            .copied()
                            .unwrap_or(if *on { 1.0 } else { 0.0 });
                        draw_toggle(dc, &brush, tx, ty, pos, dark, accent, page_ease);
                    }
                    Control::Autostart { on, high } => {
                        let tx = cx + cw - inner - TOGGLE_W;
                        let ty = ry + (ROW_H - TOGGLE_H) / 2.0;
                        let pos = toggles
                            .get(autostart_key(*high))
                            .copied()
                            .unwrap_or(if *on { 1.0 } else { 0.0 });
                        draw_toggle(dc, &brush, tx, ty, pos, dark, accent, page_ease);
                    }
                    Control::Cycle { .. }
                    | Control::Choice { .. }
                    | Control::PickLogo { .. }
                    | Control::AccentMode { .. } => {
                        let (label, pulse_key) = cycle_view(&row.control);
                        let pulse = pulses.get(&pulse_key).copied().unwrap_or(0.0);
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
                        brush.SetColor(&color(base_rgb, base_a * page_ease * dim));
                        dc.FillRoundedRectangle(&rounded(pr, CTRL_R), &brush);
                        if pulse > 0.01 {
                            brush.SetColor(&color(accent, 0.45 * pulse * page_ease));
                            dc.FillRoundedRectangle(&rounded(pr, CTRL_R), &brush);
                        }
                        draw_text(
                            dc,
                            &brush,
                            &label,
                            &fonts.pill,
                            pr,
                            (text_a.0, text_a.1 * dim),
                        );
                    }
                    Control::LookPicker { .. } => {}
                    Control::HexField {
                        text,
                        editing,
                        selected,
                        error,
                        swatch,
                    } => {
                        let field = rect(ctrl_r.right - HEX_W, ctrl_r.top, HEX_W, CTRL_H);
                        let sw_r = HEX_SWATCH_D / 2.0;
                        let sw_c = Vector2 {
                            X: ctrl_r.left + sw_r,
                            Y: ctrl_r.top + CTRL_H / 2.0,
                        };
                        let ellipse = D2D1_ELLIPSE {
                            point: sw_c,
                            radiusX: sw_r,
                            radiusY: sw_r,
                        };
                        brush.SetColor(&color(*swatch, page_ease));
                        dc.FillEllipse(&ellipse, &brush);
                        brush.SetColor(&color(p.border.0, (p.border.1 * 2.0).min(1.0) * page_ease));
                        dc.DrawEllipse(&ellipse, &brush, 1.0, None);

                        draw_field(
                            dc,
                            &brush,
                            fonts,
                            field,
                            FieldLook {
                                text,
                                editing: *editing,
                                selected: *selected,
                                error: *error,
                            },
                            dark,
                            accent,
                            text_a,
                            page_ease,
                        );
                    }
                    Control::RadiusField {
                        text,
                        editing,
                        selected,
                        error,
                    } => {
                        let field = rect(ctrl_r.left, ctrl_r.top, NUM_W, CTRL_H);
                        draw_field(
                            dc,
                            &brush,
                            fonts,
                            field,
                            FieldLook {
                                text,
                                editing: *editing,
                                selected: *selected,
                                error: *error,
                            },
                            dark,
                            accent,
                            text_a,
                            page_ease,
                        );
                        let unit = rect(ctrl_r.left + NUM_W, ctrl_r.top, NUM_UNIT_W, CTRL_H);
                        draw_text(dc, &brush, "px", &fonts.pill, unit, muted_a);
                    }
                    Control::OpenConfig => {
                        let pulse = pulses.get("open_config").copied().unwrap_or(0.0);
                        let shrink = pulse * 1.5;
                        let pr = rect(
                            ctrl_r.left + shrink,
                            ctrl_r.top + shrink * 0.6,
                            (ctrl_r.right - ctrl_r.left - 2.0 * shrink).max(20.0),
                            (ctrl_r.bottom - ctrl_r.top - 1.2 * shrink).max(16.0),
                        );
                        let a = (0.90 + 0.10 * pulse).clamp(0.0, 1.0);
                        brush.SetColor(&color(accent, a * page_ease));
                        dc.FillRoundedRectangle(&rounded(pr, CTRL_R), &brush);
                        draw_text(
                            dc,
                            &brush,
                            "Open",
                            &fonts.pill,
                            pr,
                            (Rgb(255, 255, 255), page_ease),
                        );
                    }
                }
            }
            y += gh + S6;
        }
        dc.PopAxisAlignedClip();
    }
    Ok(())
}

/// Lapisan di atas isi: sorotan hover/tekan, cincin fokus, scrollbar, dan indikator gagal-simpan.
/// `hits` = SEMUA kotak hit (koordinat jendela); item sidebar digambar oleh `draw_chrome`.
fn draw_overlays(
    dc: &ID2D1DeviceContext,
    fonts: &Fonts,
    v: &View,
    pane: &Pane,
    x0: f32,
    hits: &[HitItem],
    total_h: f32,
) -> windows::core::Result<()> {
    let p = pal(v.dark);
    let glow = |i: usize| {
        v.hover.get(&i).copied().unwrap_or(0.0) + if v.pressed == Some(i) { 0.9 } else { 0.0 }
    };
    unsafe {
        let brush = dc.CreateSolidColorBrush(&color(p.bg, 1.0), None)?;
        dc.PushAxisAlignedClip(
            &rect(x0, 0.0, pane.avail, v.h),
            D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
        );
        for (idx, it) in hits.iter().enumerate().skip(PAGES.len()) {
            let r = it.rect;
            if r.bottom < 0.0 || r.top > v.h {
                continue;
            }
            let g = glow(idx);
            let focused = v.focus == Some(idx);
            if g <= 0.0 && !focused {
                continue;
            }
            if let HitKind::Control(Control::LookPicker { current: look }) = &it.kind {
                // Hit = kartu + 4 px (kiri/kanan/atas) + label di bawah; kembalikan rect kartu.
                let card = rect(
                    r.left + 4.0,
                    r.top + 4.0,
                    r.right - r.left - 8.0,
                    r.bottom - r.top - PICKER_LABEL_H,
                );
                let ring = rect(
                    card.left - 3.0,
                    card.top - 3.0,
                    card.right - card.left + 6.0,
                    card.bottom - card.top + 6.0,
                );
                if g > 0.0 && *look != v.look {
                    brush.SetColor(&color(p.border.0, 0.35 * g.min(1.0)));
                    dc.DrawRoundedRectangle(
                        &rounded(ring, PREVIEW_RADIUS + 3.0),
                        &brush,
                        1.5,
                        None,
                    );
                }
                if focused {
                    focus_ring(
                        dc,
                        &brush,
                        rect(
                            ring.left - 3.0,
                            ring.top - 3.0,
                            ring.right - ring.left + 6.0,
                            ring.bottom - ring.top + 6.0,
                        ),
                        PREVIEW_RADIUS + 6.0,
                        v.accent,
                    );
                }
                continue;
            }
            if g > 0.0 {
                brush.SetColor(&color(p.hover_bg.0, p.hover_bg.1 * g));
                dc.FillRoundedRectangle(
                    &rounded(
                        rect(
                            r.left + 3.0,
                            r.top + 3.0,
                            r.right - r.left - 6.0,
                            ROW_H - 6.0,
                        ),
                        CTRL_R,
                    ),
                    &brush,
                );
            }
            if focused {
                focus_ring(
                    dc,
                    &brush,
                    rect(
                        r.left + 2.0,
                        r.top + 2.0,
                        r.right - r.left - 4.0,
                        ROW_H - 4.0,
                    ),
                    CTRL_R + 1.0,
                    v.accent,
                );
            }
        }

        // Scrollbar tipis, hanya bila konten lebih tinggi dari jendela.
        if let Some((ty, thumb)) = thumb_geom(v.h, total_h, v.scroll) {
            let a = if v.dragging_bar { 0.45 } else { 0.22 };
            brush.SetColor(&color(
                if v.dark {
                    Rgb(255, 255, 255)
                } else {
                    Rgb(0, 0, 0)
                },
                a,
            ));
            dc.FillRoundedRectangle(&rounded(rect(v.w - 7.0, ty, 3.0, thumb), 1.5), &brush);
        }

        // Indikator halus (tanpa dialog) bila penyimpanan terakhir gagal.
        if v.save_failed {
            let (cx_rel, _, _) = pane.layout();
            let plate = rect(x0 + cx_rel, v.h - 40.0, 176.0, 26.0);
            brush.SetColor(&color(p.sidebar_bg, 0.96));
            dc.FillRoundedRectangle(&rounded(plate, 13.0), &brush);
            brush.SetColor(&color(p.border.0, p.border.1));
            dc.DrawRoundedRectangle(&rounded(plate, 13.0), &brush, 1.0, None);
            brush.SetColor(&color(crate::tokens::WARN, 0.95));
            dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 {
                        X: plate.left + 14.0,
                        Y: plate.top + 13.0,
                    },
                    radiusX: 3.0,
                    radiusY: 3.0,
                },
                &brush,
            );
            draw_text(
                dc,
                &brush,
                "Couldn't save settings",
                &fonts.sub,
                rect(plate.left + 26.0, plate.top, 146.0, 26.0),
                p.muted,
            );
        }
        dc.PopAxisAlignedClip();
    }
    Ok(())
}

/// Bitmap isi halaman yang sudah digambar (pada gulir 0). Menggulir = menggeser jendela salin
/// bitmap ini; tidak ada yang digambar ulang selama isi tidak berubah.
struct ContentCache {
    bmp: ID2D1Bitmap,
    key: CacheKey,
    /// Kotak hit isi, koordinat panel (x relatif panel, y relatif awal isi).
    hits: Vec<HitItem>,
}

#[derive(Clone, Copy, PartialEq)]
struct CacheKey {
    bw: u32,
    bh: u32,
    scale_bits: u32,
    dark: bool,
    accent: (u8, u8, u8),
    page: Page,
    gen: u64,
}

/// Satu frame: sidebar (bila `full`), isi dari cache (atau digambar langsung bila cache tidak
/// tersedia), lalu lapisan sorotan.
struct Scene<'a> {
    fonts: &'a Fonts,
    view: &'a View<'a>,
    toggles: &'a HashMap<String, f32>,
    pulses: &'a HashMap<String, f32>,
    groups: &'a [SettingGroup],
    nav: &'a [HitItem],
    cache: &'a mut Option<ContentCache>,
    /// Tidak ada animasi yang mengubah isi (halaman, sakelar, pulse) -> cache boleh dipakai.
    settled: bool,
    gen: u64,
    scale: f32,
    /// Tepi kiri panel dalam piksel fisik dan lebar panel (piksel fisik).
    l_px: i32,
    pane_w_px: u32,
    /// Keluaran: kotak hit isi dalam koordinat jendela.
    hits_out: &'a mut Vec<HitItem>,
}

/// Batas tinggi bitmap cache (piksel); di atasnya isi digambar langsung.
const CACHE_MAX_PX: u32 = 8192;

impl Scene<'_> {
    fn paint(&mut self, dc: &ID2D1DeviceContext, full: bool) -> windows::core::Result<()> {
        use windows::core::Interface;
        let v = self.view;
        self.hits_out.clear();
        let scale = self.scale;
        let x0 = self.l_px as f32 / scale;
        let avail = self.pane_w_px as f32 / scale;
        let pane = Pane {
            avail,
            compact: sidebar_w(v.w) < SIDEBAR_W,
            dark: v.dark,
            accent: v.accent,
            page: v.page,
            page_anim: v.page_anim,
        };
        let total = content_height(self.groups);
        if full {
            draw_chrome(dc, self.fonts, v, self.nav)?;
        }
        // Latar halaman BURAM di setiap frame (jangan andalkan isi permukaan sebelumnya): permukaan
        // DComp beralpha pra-kali, jadi piksel yang tidak digambar buram membuat wallpaper tembus.
        // Kartu semi-transparan dan bitmap cache (transparan di luar isi) ditumpuk di atasnya.
        // SAFETY: di antara BeginDraw dan EndDraw milik pemanggil.
        unsafe {
            let brush = dc.CreateSolidColorBrush(&color(pal(v.dark).bg, 1.0), None)?;
            dc.FillRectangle(&rect(x0, 0.0, avail, v.h), &brush);
        }
        let bh = (total * scale).ceil() as u32;
        let key = CacheKey {
            bw: self.pane_w_px,
            bh,
            scale_bits: scale.to_bits(),
            dark: v.dark,
            accent: (v.accent.0, v.accent.1, v.accent.2),
            page: v.page,
            gen: self.gen,
        };
        let mut blitted = false;
        if bh <= CACHE_MAX_PX {
            let stale = !self.settled || self.cache.as_ref().is_none_or(|c| c.key != key);
            if stale {
                *self.cache = None;
                // SAFETY: render target kompatibel dibuat dan dipakai di thread ini.
                let built = unsafe {
                    dc.CreateCompatibleRenderTarget(
                        None,
                        Some(&D2D_SIZE_U {
                            width: self.pane_w_px,
                            height: bh,
                        }),
                        None,
                        D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
                    )
                };
                if let Ok(brt) = built {
                    let bdc: ID2D1DeviceContext = brt.cast()?;
                    let mut hits = Vec::new();
                    // SAFETY: BeginDraw dipasangkan dengan EndDraw (hasil gambar dicek sesudahnya).
                    let drawn = unsafe {
                        brt.BeginDraw();
                        bdc.SetDpi(96.0, 96.0);
                        bdc.SetTransform(&Matrix3x2 {
                            M11: scale,
                            M12: 0.0,
                            M21: 0.0,
                            M22: scale,
                            M31: 0.0,
                            M32: 0.0,
                        });
                        bdc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                        bdc.Clear(None);
                        let r = draw_content(
                            &bdc,
                            self.fonts,
                            &pane,
                            self.toggles,
                            self.pulses,
                            self.groups,
                            0.0,
                            S6,
                            rect(0.0, 0.0, avail, total),
                            &mut hits,
                        );
                        let e = brt.EndDraw(None, None);
                        r.and(e)
                    };
                    if drawn.is_ok() {
                        if let Ok(bmp) = unsafe { brt.GetBitmap() } {
                            if self.settled {
                                *self.cache = Some(ContentCache { bmp, key, hits });
                            } else {
                                // Animasi berjalan: pakai sekali lalu buang.
                                self.blit(dc, &bmp, x0, avail, total, &hits);
                                blitted = true;
                            }
                        }
                    }
                }
            }
            if !blitted {
                if let Some(c) = self.cache.as_ref() {
                    let (bmp, hits) = (c.bmp.clone(), c.hits.clone());
                    self.blit(dc, &bmp, x0, avail, total, &hits);
                    blitted = true;
                }
            }
        }
        if !blitted {
            // Cadangan: gambar langsung (isi terlalu tinggi, atau pembuatan cache gagal).
            let mut hits = Vec::new();
            draw_content(
                dc,
                self.fonts,
                &pane,
                self.toggles,
                self.pulses,
                self.groups,
                x0,
                S6 - v.scroll,
                rect(x0, 0.0, avail, v.h),
                &mut hits,
            )?;
            self.hits_out.extend(hits);
        }
        let mut all = self.nav.to_vec();
        all.extend(self.hits_out.iter().cloned());
        draw_overlays(dc, self.fonts, v, &pane, x0, &all, total)
    }

    /// Salin jendela bitmap isi (digeser sebesar gulir, dibulatkan ke piksel fisik) ke panel.
    fn blit(
        &mut self,
        dc: &ID2D1DeviceContext,
        bmp: &ID2D1Bitmap,
        x0: f32,
        avail: f32,
        total: f32,
        content_hits: &[HitItem],
    ) {
        let v = self.view;
        let scale = self.scale;
        let bh = (total * scale).ceil();
        let top = (v.scroll * scale).round().clamp(0.0, (bh - 1.0).max(0.0));
        let rows = (v.h * scale).min(bh - top);
        let dest = rect(x0, 0.0, avail, rows / scale);
        let src = rect(0.0, top, self.pane_w_px as f32, rows);
        // SAFETY: di antara BeginDraw dan EndDraw milik pemanggil.
        unsafe {
            dc.DrawBitmap(
                bmp,
                Some(&dest),
                1.0,
                D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                Some(&src),
                None,
            );
        }
        let dy = -top / scale;
        self.hits_out.extend(content_hits.iter().map(|h| HitItem {
            rect: rect(
                h.rect.left + x0,
                h.rect.top + dy,
                h.rect.right - h.rect.left,
                h.rect.bottom - h.rect.top,
            ),
            kind: h.kind.clone(),
        }));
    }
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
    // Gambar asli (tertanam di exe); bila gagal dimuat, jatuh ke gambar buatan kode di bawah.
    if crate::look_art::draw(dc, look, r, PREVIEW_RADIUS, ease) {
        return;
    }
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
                fill(Rgb(92, 90, 92), 0.90, r, PREVIEW_RADIUS);
            } else {
                fill(Rgb(250, 248, 244), 0.92, r, PREVIEW_RADIUS);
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
            // Ubin kaca jernih melayang tanpa wadah: hampir tembus, tepi terang, kilau atas.
            for k in 0..6 {
                let t = tile(k);
                fill(white, if dark { 0.07 } else { 0.18 }, t, 6.5);
                fill(
                    white,
                    if dark { 0.10 } else { 0.22 },
                    rect(t.left + 1.5, t.top + 1.0, t.right - t.left - 3.0, 2.0),
                    1.0,
                );
                rim(t, 6.5, if dark { 0.55 } else { 0.90 });
            }
        }
        LookStyle::GoldenGate => {
            // Kaca susu: wadah pekat dan terang, ubin putih lembut, tepi halus.
            let (c, a) = if dark {
                (Rgb(92, 90, 92), 0.90)
            } else {
                (Rgb(250, 248, 244), 0.92)
            };
            fill(c, a, panel, 6.0);
            for k in 0..6 {
                let (tc, ta) = if dark { (white, 0.16) } else { (white, 0.85) };
                fill(tc, ta, tile(k), 3.5);
            }
            rim(panel, 6.0, if dark { 0.22 } else { 0.60 });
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

/// Isi dan keadaan kolom ketik yang digambar.
struct FieldLook<'a> {
    text: &'a str,
    editing: bool,
    selected: bool,
    error: bool,
}

/// Bidang kolom ketik (kode warna, radius): latar, garis fokus/galat, sorotan pilihan, kursor statis.
#[allow(clippy::too_many_arguments)]
unsafe fn draw_field(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    fonts: &Fonts,
    field: D2D_RECT_F,
    f: FieldLook,
    dark: bool,
    accent: Rgb,
    text_a: (Rgb, f32),
    page_ease: f32,
) {
    let w = field.right - field.left;
    let base_rgb = if dark {
        Rgb(255, 255, 255)
    } else {
        Rgb(0, 0, 0)
    };
    let base_a = if dark { 0.12 } else { 0.08 };
    brush.SetColor(&color(base_rgb, base_a * page_ease));
    dc.FillRoundedRectangle(&rounded(field, CTRL_R), brush);
    if f.error {
        brush.SetColor(&color(crate::tokens::DANGER, page_ease));
        dc.DrawRoundedRectangle(&rounded(field, CTRL_R), brush, 1.5, None);
    } else if f.editing {
        brush.SetColor(&color(accent, page_ease));
        dc.DrawRoundedRectangle(&rounded(field, CTRL_R), brush, 1.5, None);
    }
    let tw = text_width(&fonts.factory, &fonts.pill, f.text).min(w - 12.0);
    let tx = field.left + (w - tw) / 2.0;
    if f.editing && f.selected {
        brush.SetColor(&color(accent, 0.30 * page_ease));
        dc.FillRoundedRectangle(
            &rounded(
                rect(tx - 3.0, field.top + 5.0, tw + 6.0, CTRL_H - 10.0),
                3.0,
            ),
            brush,
        );
    }
    let ink = if f.error {
        (crate::tokens::DANGER, page_ease)
    } else {
        text_a
    };
    draw_text(dc, brush, f.text, &fonts.pill, field, ink);
    if f.editing && !f.selected {
        // Kursor statis di ujung isi (tanpa timer kedip).
        brush.SetColor(&color(ink.0, ink.1));
        dc.FillRectangle(
            &rect(tx + tw + 1.0, field.top + 7.0, 1.0, CTRL_H - 14.0),
            brush,
        );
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

/// Jalankan `f` pada state Settings bila tidak sedang dipinjam (reentrancy aman).
fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    WINDOW.with(|w| {
        let rc = w.try_borrow().ok()?.as_ref().cloned()?;
        let mut st = rc.try_borrow_mut().ok()?;
        Some(f(&mut st))
    })
}

/// Pesan dari thread dialog: pengguna memilih gambar logo.
const WM_LOGO_PICKED: u32 = WM_APP + 1;

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let _ = ValidateRect(Some(hwnd), None);
            return LRESULT(0);
        }
        WM_SIZE => {
            with_state(|st| st.paint());
            return LRESULT(0);
        }
        WM_LOGO_PICKED => {
            if let Some(p) = crate::system::imagepick::take() {
                let value = crate::system::imagepick::toml_string(&p);
                with_state(|st| st.write_and_reload("bar", "logo_path", &value));
            }
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            // Pakai rect yang disarankan Windows supaya ukuran logis jendela tetap sama.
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
        WM_GETMINMAXINFO => {
            let dpi = GetDpiForWindow(hwnd).max(96) as i32;
            let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
            mmi.ptMinTrackSize.x = MIN_W * dpi / 96;
            mmi.ptMinTrackSize.y = MIN_H * dpi / 96;
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            with_state(|st| st.mouse_move(lparam));
            return LRESULT(0);
        }
        MOUSELEAVE => {
            with_state(|st| st.mouse_leave());
            return LRESULT(0);
        }
        WM_SETCURSOR if (lparam.0 & 0xFFFF) as u32 == HTCLIENT => {
            if with_state(|st| st.hovering()).unwrap_or(false) {
                SetCursor(LoadCursorW(None, IDC_HAND).ok());
                return LRESULT(1);
            }
        }
        WM_LBUTTONDOWN => {
            with_state(|st| st.press(lparam));
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            with_state(|st| st.click(lparam));
            return LRESULT(0);
        }
        WM_CAPTURECHANGED => {
            with_state(|st| st.drag = None);
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            with_state(|st| st.wheel(wparam));
            return LRESULT(0);
        }
        m if m == frame::message() => {
            frame::ack(hwnd);
            WINDOW.with(|w| {
                if let Some(s) = w.try_borrow().ok().and_then(|g| g.as_ref().cloned()) {
                    if let Ok(mut st) = s.try_borrow_mut() {
                        if st.animating {
                            st.tick_anim();
                        }
                    }
                }
            });
            return LRESULT(0);
        }
        WM_CHAR => {
            if let Some(ch) = char::from_u32(wparam.0 as u32) {
                with_state(|st| st.edit_char(ch));
            }
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            let vk = VIRTUAL_KEY(wparam.0 as u16);
            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
            // Saat mengedit kode warna, Esc membatalkan edit (bukan menutup jendela).
            if with_state(|st| st.edit_key(vk, ctrl)).unwrap_or(false) {
                return LRESULT(0);
            }
            if vk == VK_ESCAPE {
                let _ = DestroyWindow(hwnd);
                return LRESULT(0);
            }
            let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
            if with_state(|st| st.key(vk, shift)).unwrap_or(false) {
                return LRESULT(0);
            }
        }
        WM_DESTROY => {
            frame::stop(hwnd);
            OPEN_HWND.with(|c| c.set(0));
            let gpu = WINDOW.with(|w| {
                let rc = w.try_borrow_mut().ok()?.take()?;
                let gpu = rc.try_borrow().ok().map(|s| s.gpu.clone());
                gpu
            });
            // Cache D2D dibuang; working set tidak dipaksa turun (hanya memicu page fault ulang).
            if let Some(gpu) = gpu {
                gpu.trim();
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

/// Perbarui satu kunci di dalam `[section]` file `config.toml` sambil mempertahankan komentar
/// dan format baris lain. Jika kunci/bagian belum ada, ditambahkan secara rapi.
/// Posisi `#` pertama yang BUKAN di dalam teks bertanda kutip ("..." dengan escape `\`, atau '...'):
/// itulah awal komentar TOML. Nilai seperti `"#FF7A00"` memuat `#` tetapi bukan komentar.
pub fn comment_start(line: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (i, c) in line.char_indices() {
        match quote {
            Some(q) => {
                if escaped {
                    escaped = false;
                } else if c == '\\' && q == '"' {
                    escaped = true;
                } else if c == q {
                    quote = None;
                }
            }
            None => match c {
                '"' | '\'' => quote = Some(c),
                '#' => return Some(i),
                _ => {}
            },
        }
    }
    None
}

pub fn update_toml_key(content: &str, section: &str, key: &str, new_val: &str) -> String {
    let target_header = format!("[{section}]");
    let mut lines: Vec<String> = content.lines().map(str::to_string).collect();
    let mut in_section = false;
    let mut section_end = None;

    for (i, line) in lines.iter().enumerate() {
        let code = line[..comment_start(line).unwrap_or(line.len())].trim();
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
                    let comment = comment_start(rhs)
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

    use crate::testutil::render_png;

    /// Gambar langsung (tanpa cache): latar + sidebar + isi + lapisan, seperti frame penuh.
    #[allow(clippy::too_many_arguments)]
    fn draw_ui(
        dc: &ID2D1DeviceContext,
        fonts: &Fonts,
        v: &View,
        toggles: &HashMap<String, f32>,
        pulses: &HashMap<String, f32>,
        groups: &[SettingGroup],
        hits: &mut Vec<HitItem>,
        total_h: &mut f32,
    ) -> windows::core::Result<()> {
        let sb = sidebar_w(v.w);
        unsafe {
            dc.Clear(Some(&color(pal(v.dark).bg, 1.0)));
        }
        *hits = nav_hit_items(sb);
        draw_chrome(dc, fonts, v, hits)?;
        let pane = Pane {
            avail: v.w - sb,
            compact: sb < SIDEBAR_W,
            dark: v.dark,
            accent: v.accent,
            page: v.page,
            page_anim: v.page_anim,
        };
        draw_content(
            dc,
            fonts,
            &pane,
            toggles,
            pulses,
            groups,
            sb,
            S6 - v.scroll,
            rect(sb, 0.0, v.w - sb, v.h),
            hits,
        )?;
        *total_h = content_height(groups);
        draw_overlays(dc, fonts, v, &pane, sb, hits, *total_h)
    }

    /// Frame lewat jalur cache (Scene) pada target WIC; `scroll` dp.
    #[allow(clippy::too_many_arguments)]
    fn scene_frame(
        dc: &ID2D1DeviceContext,
        fonts: &Fonts,
        groups: &[SettingGroup],
        cache: &mut Option<ContentCache>,
        w: f32,
        h: f32,
        scroll: f32,
        full: bool,
    ) {
        let hover = HashMap::new();
        let toggles = HashMap::new();
        let pulses = HashMap::new();
        let view = View {
            w,
            h,
            dark: false,
            accent: Rgb(10, 132, 255),
            page: Page::Bar,
            look: LookStyle::Tahoe,
            scroll,
            sidebar_y: nav_y(0),
            page_anim: 1.0,
            hover: &hover,
            pressed: None,
            focus: None,
            save_failed: false,
            dragging_bar: false,
        };
        let sb = sidebar_w(w);
        let nav = nav_hit_items(sb);
        let mut hits = Vec::new();
        let mut scene = Scene {
            fonts,
            view: &view,
            toggles: &toggles,
            pulses: &pulses,
            groups,
            nav: &nav,
            cache,
            settled: true,
            gen: 1,
            scale: 1.0,
            l_px: sb as i32,
            pane_w_px: (w - sb) as u32,
            hits_out: &mut hits,
        };
        if full {
            // Como Canvas::frame: permukaan dimulai TRANSPARAN; latar buram harus digambar Scene.
            crate::render::prepare(dc, 1.0, Default::default());
        }
        scene.paint(dc, full).unwrap();
    }

    /// Satu frame lewat Scene pada Target yang bertahan. `partial` meniru Canvas::frame_rect
    /// (hanya panel kanan dikosongkan transparan lalu digambar); selain itu meniru Canvas::frame.
    #[allow(clippy::too_many_arguments)]
    fn scene_pass(
        t: &crate::testutil::Target,
        fonts: &Fonts,
        groups: &[SettingGroup],
        cache: &mut Option<ContentCache>,
        page: Page,
        dark: bool,
        scroll: f32,
        settled: bool,
        partial: bool,
    ) {
        let (w, h) = (t.w as f32, t.h as f32);
        let hover = HashMap::new();
        let toggles = HashMap::new();
        let pulses = HashMap::new();
        let view = View {
            w,
            h,
            dark,
            accent: Rgb(10, 132, 255),
            page,
            look: LookStyle::Tahoe,
            scroll,
            sidebar_y: nav_y(0),
            page_anim: 1.0,
            hover: &hover,
            pressed: None,
            focus: None,
            save_failed: false,
            dragging_bar: false,
        };
        let sb = sidebar_w(w);
        let nav = nav_hit_items(sb);
        let mut hits = Vec::new();
        let mut scene = Scene {
            fonts,
            view: &view,
            toggles: &toggles,
            pulses: &pulses,
            groups,
            nav: &nav,
            cache,
            settled,
            gen: 1,
            scale: 1.0,
            l_px: sb as i32,
            pane_w_px: (w - sb) as u32,
            hits_out: &mut hits,
        };
        t.frame(|dc| {
            if partial {
                let upd = windows::Win32::Foundation::RECT {
                    left: sb as i32,
                    top: 0,
                    right: t.w as i32,
                    bottom: t.h as i32,
                };
                // Meniru BeginDraw(update)+Clear(None): hanya panel kanan menjadi transparan.
                unsafe {
                    use windows::Win32::Graphics::Direct2D::D2D1_PRIMITIVE_BLEND_COPY;
                    let clear = dc
                        .CreateSolidColorBrush(&color(Rgb(0, 0, 0), 0.0), None)
                        .unwrap();
                    dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
                    dc.FillRectangle(
                        &rect(
                            upd.left as f32,
                            0.0,
                            (upd.right - upd.left) as f32,
                            t.h as f32,
                        ),
                        &clear,
                    );
                    dc.SetPrimitiveBlend(
                        windows::Win32::Graphics::Direct2D::D2D1_PRIMITIVE_BLEND_SOURCE_OVER,
                    );
                    dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                }
                scene.paint(dc, false).unwrap();
            } else {
                crate::render::prepare(dc, 1.0, Default::default());
                scene.paint(dc, true).unwrap();
            }
        });
    }

    /// Seluruh piksel permukaan harus buram (alpha 255) di SEMUA jalur: permukaan DComp memakai alpha
    /// pra-kali, jadi piksel yang tidak digambar buram membuat wallpaper tembus.
    #[test]
    fn every_pixel_is_opaque_on_all_paths() {
        let fonts = Fonts::new("Segoe UI").unwrap();
        let cfg = Config::default();
        let mut failures = Vec::new();
        for width in [715u32, 540] {
            for dark in [false, true] {
                for page in [Page::Bar, Page::Appearance] {
                    let groups = groups_for(&cfg, page, autostart::Mode::Off);
                    let t = crate::testutil::Target::new(width, 640);
                    let mut cache = None;
                    let mut check = |label: &str, t: &crate::testutil::Target| {
                        let (n, first) = t.transparent();
                        if n > 0 {
                            failures.push(format!(
                                "{width}px dark={dark} {page:?} {label}: {n} piksel alpha<255, pertama {first:?}"
                            ));
                        }
                    };
                    // 1) frame penuh pertama (cache dibangun)
                    scene_pass(
                        &t, &fonts, &groups, &mut cache, page, dark, 0.0, true, false,
                    );
                    check("penuh", &t);
                    // 2) gulir lewat update parsial dari cache
                    for sc in [37.0, 211.0, 400.0] {
                        scene_pass(&t, &fonts, &groups, &mut cache, page, dark, sc, true, true);
                        check(&format!("parsial scroll={sc}"), &t);
                    }
                    // 3) animasi isi (tidak settled): cache dibuang, gambar sekali pakai
                    scene_pass(
                        &t, &fonts, &groups, &mut cache, page, dark, 120.0, false, true,
                    );
                    check("animasi parsial", &t);
                    scene_pass(
                        &t, &fonts, &groups, &mut cache, page, dark, 0.0, false, false,
                    );
                    check("animasi penuh", &t);
                    // 4) scroll melewati ujung bawah (bitmap lebih pendek dari jendela)
                    scene_pass(
                        &t, &fonts, &groups, &mut cache, page, dark, 99999.0, true, true,
                    );
                    check("lewat ujung", &t);
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// Jalur cache harus menghasilkan tata letak yang sama dengan gambar langsung.
    #[test]
    #[ignore]
    fn render_scroll_cached() {
        let fonts = Fonts::new("Segoe UI").unwrap();
        let groups = groups_for(&Config::default(), Page::Bar, autostart::Mode::Off);
        let mut cache = None;
        render_png("wictop-settings-cached-300.png", 715, 640, |dc| {
            scene_frame(dc, &fonts, &groups, &mut cache, 715.0, 640.0, 300.0, true);
        });
        assert!(cache.is_some(), "cache dibangun");
        let mut direct = Vec::new();
        let mut total = 0.0;
        render_png("wictop-settings-direct-300.png", 715, 640, |dc| {
            let hover = HashMap::new();
            let view = View {
                w: 715.0,
                h: 640.0,
                dark: false,
                accent: Rgb(10, 132, 255),
                page: Page::Bar,
                look: LookStyle::Tahoe,
                scroll: 300.0,
                sidebar_y: nav_y(0),
                page_anim: 1.0,
                hover: &hover,
                pressed: None,
                focus: None,
                save_failed: false,
                dragging_bar: false,
            };
            draw_ui(
                dc,
                &fonts,
                &view,
                &HashMap::new(),
                &HashMap::new(),
                &groups,
                &mut direct,
                &mut total,
            )
            .unwrap();
        });
    }

    /// ms/frame jalur cache saat menggulir (hanya blit + lapisan; sidebar tidak digambar ulang).
    #[test]
    #[ignore]
    fn bench_settings_scroll_cached() {
        let fonts = Fonts::new("Segoe UI").unwrap();
        let groups = groups_for(&Config::default(), Page::Bar, autostart::Mode::Off);
        for (w, h) in [(715.0f32, 640.0f32), (540.0, 640.0)] {
            let mut cache = None;
            let ms = crate::testutil::time_frames(w as u32, h as u32, 300, |i, dc| {
                scene_frame(
                    dc,
                    &fonts,
                    &groups,
                    &mut cache,
                    w,
                    h,
                    (i % 400) as f32,
                    false,
                );
            });
            println!("BENCH cached {w}x{h}: {ms:.2} ms/frame");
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
                for (k, (look, _, _)) in LOOKS.iter().enumerate() {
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

    /// Render semua halaman (terang/gelap) ke %TEMP%; `WICTOP_PREVIEW_TAG` memberi awalan nama.
    /// `./build.sh test --release -- --ignored render_settings --nocapture`
    #[test]
    #[ignore]
    fn render_settings_pages() {
        let tag = std::env::var("WICTOP_PREVIEW_TAG").unwrap_or_else(|_| "x".into());
        let width: f32 = std::env::var("WICTOP_PREVIEW_W")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(715.0);
        let fonts = Fonts::new("Segoe UI").unwrap();
        let mut cfg = Config::default();
        // Pratinjau baris Custom Logo dengan nama berkas tertentu (hanya teks; berkas tak dibuka).
        if let Ok(p) = std::env::var("WICTOP_PREVIEW_LOGO") {
            cfg.bar.logo_path = p;
        }
        for (pi, (page, _, name)) in PAGES.iter().enumerate() {
            let groups = groups_for(&cfg, *page, autostart::Mode::Off);
            let h = match page {
                Page::Bar => 1760.0,
                Page::Island => 1250.0,
                Page::Layout => 900.0,
                _ => 640.0,
            };
            for dark in [false, true] {
                let file = format!(
                    "wictop-settings-{tag}-{pi}-{}-{}.png",
                    name.split_whitespace().next().unwrap().to_lowercase(),
                    if dark { "dark" } else { "light" }
                );
                render_png(&file, width as u32, h as u32, |dc| {
                    let mut hits = Vec::new();
                    let mut total_h = 0.0;
                    let hover = HashMap::new();
                    let view = View {
                        w: width,
                        h,
                        dark,
                        accent: Rgb(10, 132, 255),
                        page: *page,
                        look: LookStyle::Tahoe,
                        dragging_bar: false,
                        scroll: 0.0,
                        sidebar_y: nav_y(pi),
                        page_anim: 1.0,
                        hover: &hover,
                        pressed: None,
                        focus: None,
                        save_failed: pi == 0,
                    };
                    draw_ui(
                        dc,
                        &fonts,
                        &view,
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
    }

    /// Ukur ms/frame draw_ui saat menggulir (offset berubah tiap frame).
    /// `./build.sh test --release -- --ignored bench_settings --nocapture`
    #[test]
    #[ignore]
    fn bench_settings_scroll() {
        let fonts = Fonts::new("Segoe UI").unwrap();
        let cfg = Config::default();
        for (width, height) in [(715.0f32, 640.0f32), (540.0, 640.0)] {
            for (pi, page) in [(0usize, Page::Bar), (1, Page::Island)] {
                let groups = groups_for(&cfg, page, autostart::Mode::Off);
                let hover = HashMap::new();
                let ms = crate::testutil::time_frames(width as u32, height as u32, 200, |i, dc| {
                    let mut hits = Vec::new();
                    let mut total_h = 0.0;
                    let view = View {
                        w: width,
                        h: height,
                        dark: i % 2 == 0,
                        accent: Rgb(10, 132, 255),
                        page,
                        look: LookStyle::Tahoe,
                        dragging_bar: false,
                        scroll: (i % 300) as f32,
                        sidebar_y: nav_y(pi),
                        page_anim: 1.0,
                        hover: &hover,
                        pressed: None,
                        focus: None,
                        save_failed: false,
                    };
                    draw_ui(
                        dc,
                        &fonts,
                        &view,
                        &HashMap::new(),
                        &HashMap::new(),
                        &groups,
                        &mut hits,
                        &mut total_h,
                    )
                    .unwrap();
                });
                println!("BENCH {width}x{height} {page:?}: {ms:.2} ms/frame");
            }
        }
    }

    #[test]
    fn scroll_easing_is_frame_rate_independent_and_settles() {
        // 100 ms dari 0 menuju 600 dp: 60 Hz, 144 Hz, dan 180 Hz harus berakhir sama.
        let run = |hz: f32| {
            let mut pos = 0.0;
            for _ in 0..(hz / 10.0).round() as u32 {
                pos = ease_scroll(pos, 600.0, 1.0 / hz, 1.0).0;
            }
            pos
        };
        let (a, b, c) = (run(60.0), run(120.0), run(180.0));
        assert!((a - b).abs() < 3.0 && (b - c).abs() < 3.0, "{a} {b} {c}");
        // Selalu berhenti total di target (tanpa merayap tak hingga).
        let mut pos = 0.0;
        let mut steps = 0;
        loop {
            let (n, moving) = ease_scroll(pos, 500.0, 1.0 / 180.0, 1.5);
            pos = n;
            steps += 1;
            if !moving {
                break;
            }
            assert!(steps < 400, "tidak berhenti");
        }
        assert_eq!(pos, 500.0);
        assert!(
            steps as f32 / 180.0 < 0.5,
            "terlalu lambat: {steps} langkah"
        );
    }

    #[test]
    fn reset_logo_is_disabled_without_custom_logo() {
        assert!(matches!(
            reset_logo_row(false).control,
            Control::Choice { enabled: false, .. }
        ));
        assert!(matches!(
            reset_logo_row(true).control,
            Control::Choice { enabled: true, .. }
        ));
    }

    #[test]
    fn paintable_skips_minimized_and_tiny() {
        assert!(paintable(800, 600, false));
        assert!(!paintable(800, 600, true));
        assert!(!paintable(1, 1, false));
        assert!(!paintable(0, 0, true));
        assert!(!paintable(800, 63, false));
    }

    #[test]
    fn thumb_geom_never_panics_on_tiny_heights() {
        // Jendela diminimalkan: h ~ 1 dp, konten jauh lebih tinggi (dulu clamp min > max).
        for h in [0.0_f32, 0.5, 1.0, 10.0, 16.0, 40.0, 43.9, 44.0, 60.0] {
            let _ = thumb_geom(h, 1500.0, 0.0);
            let _ = scroll_for_thumb(h, 1500.0, 100.0);
        }
        assert!(thumb_geom(1.0, 1500.0, 0.0).is_none());
    }

    #[test]
    fn scrollbar_thumb_maps_both_ways() {
        let (h, total) = (640.0, 1500.0);
        assert!(thumb_geom(h, 500.0, 0.0).is_none());
        let (top0, thumb) = thumb_geom(h, total, 0.0).unwrap();
        assert_eq!(top0, S2);
        let (top1, _) = thumb_geom(h, total, total - h).unwrap();
        assert!((top1 + thumb - (h - S2)).abs() < 0.01);
        for s in [0.0, 100.0, 431.0, total - h] {
            let (t, _) = thumb_geom(h, total, s).unwrap();
            assert!((scroll_for_thumb(h, total, t) - s).abs() < 0.01);
        }
        // Di luar jangkauan dijepit ke [0, max].
        assert_eq!(scroll_for_thumb(h, total, -50.0), 0.0);
        assert!((scroll_for_thumb(h, total, 9999.0) - (total - h)).abs() < 0.01);
    }

    #[test]
    fn content_height_covers_all_rows() {
        let cfg = Config::default();
        for (page, _, _) in PAGES {
            let g = groups_for(&cfg, page, autostart::Mode::Off);
            let rows: f32 = g
                .iter()
                .flat_map(|x| x.rows.iter())
                .map(|r| row_height(&r.control))
                .sum();
            assert!(content_height(&g) > rows + 80.0);
        }
    }

    #[test]
    fn ui_text_has_no_technical_terms() {
        let cfg = Config::parse("[menu]\nhighlight = \"#FF7A00\"").unwrap();
        let banned = [
            "hkcu",
            "registry",
            ".toml",
            ".lrc",
            "dwm",
            "osd",
            "hud",
            "toast",
            "\\",
            "composition",
            "open-meteo",
            "config",
        ];
        for (_, name, caption) in LOOKS {
            for t in [name, caption] {
                let low = t.to_lowercase();
                for b in banned {
                    assert!(!low.contains(b), "{t:?} contains {b:?}");
                }
            }
        }
        for (page, _, label) in PAGES {
            for on in [
                autostart::Mode::Off,
                autostart::Mode::Normal,
                autostart::Mode::High,
            ] {
                for g in groups_for(&cfg, page, on) {
                    let mut all = vec![g.header, label];
                    for r in &g.rows {
                        all.push(r.title);
                        all.push(r.subtitle);
                        match &r.control {
                            Control::Cycle { label, .. } => all.push(label),
                            Control::Choice { label, .. } => all.push(label.as_str()),
                            Control::AccentMode { current } => all.push(current.label()),
                            _ => {}
                        }
                    }
                    for t in all {
                        let low = t.to_lowercase();
                        for b in banned {
                            assert!(!low.contains(b), "{t:?} contains {b:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn sidebar_collapses_on_narrow_windows() {
        assert_eq!(sidebar_w(715.0), SIDEBAR_W);
        assert_eq!(sidebar_w(COMPACT_BELOW), SIDEBAR_W);
        assert_eq!(sidebar_w(COMPACT_BELOW - 1.0), COMPACT_W);
        // Ukuran minimum tetap menyisakan ruang konten yang layak.
        assert!(MIN_W as f32 - COMPACT_W - 2.0 * S4 >= 360.0);
        assert!(nav_y(PAGES.len() - 1) + NAV_H < MIN_H as f32);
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

    /// Setiap tulisan baris Choice (untuk config bawaan dan config "Custom") harus diterima Config::parse.
    #[test]
    fn every_choice_write_parses_and_custom_values_are_not_overwritten() {
        let make_custom = || {
            let mut custom = Config::default();
            custom.clock.format = "%d/%m/%Y %H:%M".into();
            custom.text.size = 14.0;
            custom.appearance.transparency = 0.6;
            custom.bar.height = 27;
            custom.bar.margin_top = 3;
            custom.power.confirm_timeout_s = 45;
            custom
        };
        let custom = make_custom();
        for cfg in [Config::default(), make_custom()] {
            for page in [Page::Bar, Page::Appearance, Page::Layout, Page::General] {
                for g in groups_for(&cfg, page, autostart::Mode::Off) {
                    for r in g.rows {
                        if let Control::Choice { writes, .. } = r.control {
                            assert!(!writes.is_empty());
                            let mut text = String::new();
                            for (sec, key, val) in &writes {
                                text = update_toml_key(&text, sec, key, val);
                            }
                            Config::parse(&text)
                                .unwrap_or_else(|e| panic!("{}: {text}: {e}", r.title));
                        }
                    }
                }
            }
        }
        // Nilai kustom tampil "Custom" dan belum ditimpa (baris hanya menawarkan preset pertama).
        let labels: Vec<(String, String)> = groups_for(&custom, Page::Layout, autostart::Mode::Off)
            .into_iter()
            .chain(groups_for(&custom, Page::Appearance, autostart::Mode::Off))
            .chain(groups_for(&custom, Page::General, autostart::Mode::Off))
            .flat_map(|g| g.rows)
            .filter_map(|r| match r.control {
                Control::Choice { label, .. } => Some((r.title.to_string(), label)),
                _ => None,
            })
            .collect();
        for title in [
            "Time Format",
            "Seconds",
            "Date",
            "Text Size",
            "Glass Transparency",
            "Menu Bar Height",
            "Confirmation Countdown",
        ] {
            let l = labels.iter().find(|(t, _)| t == title).expect(title);
            assert_eq!(l.1, "Custom", "{title}");
        }
        // Bawaan: label opsi bernama.
        let d: Vec<(String, String)> =
            groups_for(&Config::default(), Page::Layout, autostart::Mode::Off)
                .into_iter()
                .flat_map(|g| g.rows)
                .filter_map(|r| match r.control {
                    Control::Choice { label, .. } => Some((r.title.to_string(), label)),
                    _ => None,
                })
                .collect();
        assert!(d.contains(&("Time Format".into(), "24-hour".into())));
        assert!(d.contains(&("Date".into(), "Short".into())));
        assert!(d.contains(&("Menu Bar Height".into(), "Compact".into())));
    }

    #[test]
    fn middle_ellipsis_cases() {
        assert_eq!(middle_ellipsis("logo.png", 20), "logo.png");
        assert_eq!(middle_ellipsis("logo.png", 8), "logo.png");
        let r = middle_ellipsis("avatars-XF0QD2iFZabc.png", 20);
        assert_eq!(r.chars().count(), 20);
        assert!(r.ends_with(".png") && r.contains('…'), "{r}");
        assert!(r.starts_with("avatars-"), "{r}");
        let r = middle_ellipsis("abcdefghijklmnopqrstuvwxyz", 9);
        assert_eq!(r, "abcd…wxyz");
        assert_eq!(middle_ellipsis(".abcdefghijkl", 7), ".ab…jkl");
        let r = middle_ellipsis("日本語のロゴ画像ファイル名前.png", 10);
        assert_eq!(r.chars().count(), 10);
        assert!(r.ends_with(".png") && r.contains('…'), "{r}");
        let r = middle_ellipsis("ééééééééééééé", 6);
        assert_eq!(r.chars().count(), 6);
        assert_eq!(middle_ellipsis("abcdef.png", 0), "");
        assert_eq!(middle_ellipsis("abcdef.png", 1), "…");
        assert_eq!(middle_ellipsis("abcdef.png", 2).chars().count(), 2);
        assert_eq!(middle_ellipsis("abcdefgh.png", 5).chars().count(), 5);
        assert_eq!(middle_ellipsis("abcdef.verylongext", 8).chars().count(), 8);
    }

    #[test]
    fn fit_middle_uses_the_measurer() {
        let name = "avatars-XF0QD2iFZabcdefgh.png";
        assert_eq!(fit_middle(name, |_| true), name);
        let r = fit_middle(name, |s| s.chars().count() <= 14);
        assert_eq!(r.chars().count(), 14);
        assert!(r.ends_with(".png"));
        assert_eq!(fit_middle(name, |s| s.is_empty()), "");
        let fonts = Fonts::new("Segoe UI").unwrap();
        let w = 120.0;
        let r = fit_middle(name, |s| text_width(&fonts.factory, &fonts.sub, s) <= w);
        assert!(text_width(&fonts.factory, &fonts.sub, &r) <= w, "{r}");
    }

    #[test]
    fn custom_logo_row_shows_name_in_subtitle_and_short_button() {
        let mut cfg = Config::default();
        cfg.bar.logo_path = r"C:\Users\me\Pictures\avatars-XF0QD2iFZ.png".into();
        let row = groups_for(&cfg, Page::Bar, autostart::Mode::Off)
            .into_iter()
            .flat_map(|g| g.rows)
            .find(|r| r.title == "Custom Logo")
            .unwrap();
        let fonts = Fonts::new("Segoe UI").unwrap();
        assert_eq!(cycle_view(&row.control).0, "Choose…");
        assert_eq!(row_subtitle(&row, &fonts, 1000.0), "avatars-XF0QD2iFZ.png");
        let narrow = row_subtitle(&row, &fonts, 100.0);
        assert!(narrow.ends_with(".png") && narrow.contains('…'), "{narrow}");
        let none = groups_for(&Config::default(), Page::Bar, autostart::Mode::Off)
            .into_iter()
            .flat_map(|g| g.rows)
            .find(|r| r.title == "Custom Logo")
            .unwrap();
        assert_eq!(row_subtitle(&none, &fonts, 300.0), none.subtitle);
    }

    #[test]
    fn every_page_stays_within_the_height_budget() {
        let cfg = Config::default();
        for (page, _, name) in PAGES {
            let h = content_height(&groups_for(&cfg, page, autostart::Mode::Off));
            assert!(h <= 1760.0, "{name}: {h}");
        }
    }

    #[test]
    fn page_keys_are_not_duplicated_between_rows() {
        let cfg = Config::default();
        let mut seen = std::collections::HashSet::new();
        for (page, _, _) in PAGES {
            for g in groups_for(&cfg, page, autostart::Mode::Off) {
                for r in g.rows {
                    let id = match &r.control {
                        Control::Toggle { section, key, .. }
                        | Control::Cycle { section, key, .. } => {
                            format!("{section}.{key}")
                        }
                        Control::Choice { writes, .. } => writes
                            .iter()
                            .map(|(s, k, _)| format!("{s}.{k}"))
                            .collect::<Vec<_>>()
                            .join("+"),
                        _ => continue,
                    };
                    // Tiga baris jam sah berbagi satu kunci (format).
                    if id == "clock.format" {
                        continue;
                    }
                    assert!(seen.insert(id.clone()), "duplikat {id}");
                }
            }
        }
    }

    fn appearance_controls(cfg: &Config) -> Vec<Control> {
        groups_for(cfg, Page::Appearance, autostart::Mode::Off)
            .into_iter()
            .flat_map(|g| g.rows)
            .map(|r| r.control)
            .collect()
    }

    #[test]
    fn bar_text_row_is_dimmed_unless_the_bar_has_no_backdrop() {
        let state = |src: &str| {
            let cfg = Config::parse(src).unwrap();
            groups_for(&cfg, Page::Appearance, autostart::Mode::Off)
                .into_iter()
                .flat_map(|g| g.rows)
                .find(|r| r.title == "Bar Text")
                .map(|r| match r.control {
                    Control::Choice {
                        label,
                        enabled,
                        writes,
                        ..
                    } => (label, enabled, writes[0].2.clone()),
                    _ => panic!("bukan pilihan"),
                })
                .unwrap()
        };
        // Sequoia = acrylic: redup.
        assert!(!state("").1);
        // Tahoe tanpa latar: aktif, siklus Automatic -> White -> Black -> Automatic.
        let tahoe = "[appearance]\nlook = \"tahoe\"\n";
        assert_eq!(state(tahoe), ("Automatic".into(), true, "\"white\"".into()));
        let white = format!("{tahoe}clear_text = \"white\"\n");
        assert_eq!(state(&white), ("White".into(), true, "\"black\"".into()));
        let black = format!("{tahoe}clear_text = \"black\"\n");
        assert_eq!(state(&black), ("Black".into(), true, "\"auto\"".into()));
        // Latar dipaksa acrylic di Tahoe: redup lagi.
        assert!(!state(&format!("{tahoe}backdrop = \"acrylic\"\n")).1);
    }

    #[test]
    fn accent_rows_follow_the_config() {
        let find = |cfg: &Config| {
            let ctrls = appearance_controls(cfg);
            let mode = ctrls.iter().find_map(|c| match c {
                Control::AccentMode { current } => Some(*current),
                _ => None,
            });
            let field = ctrls.into_iter().find_map(|c| match c {
                Control::HexField {
                    text,
                    swatch,
                    editing,
                    error,
                    ..
                } => Some((text, swatch, editing, error)),
                _ => None,
            });
            (mode, field)
        };
        // Bawaan = Blue, tanpa kolom kode.
        assert_eq!(find(&Config::default()), (Some(AccentChoice::Blue), None));
        let accent = Config::parse("[menu]\nhighlight = \"accent\"").unwrap();
        assert_eq!(find(&accent), (Some(AccentChoice::Windows), None));
        // "#RRGGBB" di config: Custom + kodenya (huruf besar) + kotak pratinjau warna itu.
        for v in ["#ff7a00", "#FF7A00"] {
            let c = Config::parse(&format!("[menu]\nhighlight = \"{v}\"")).unwrap();
            assert_eq!(
                find(&c),
                (
                    Some(AccentChoice::Custom),
                    Some(("#FF7A00".to_string(), Rgb(255, 122, 0), false, false))
                )
            );
        }
    }

    #[test]
    fn unknown_highlight_value_never_reaches_the_settings_rows() {
        // Nilai tak dikenali = config tak terbaca (galat parse), bukan crash dan bukan baris Custom.
        for bad in ["purple", "#12345", "#GGGGGG", "", "#ff7a00ff", "accent "] {
            let src = format!("[menu]\nhighlight = \"{bad}\"");
            assert!(Config::parse(&src).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn comment_start_ignores_hash_inside_quotes() {
        assert_eq!(comment_start("a = 1 # c"), Some(6));
        assert_eq!(comment_start("a = \"#FF7A00\""), None);
        assert_eq!(comment_start("a = \"#FF7A00\"  # c"), Some(15));
        assert_eq!(comment_start("a = 'x#y' # c"), Some(10));
        assert_eq!(
            comment_start("a = \"q\\\"#z\" # c"),
            Some(12),
            "escape \\\" tidak menutup teks"
        );
        assert_eq!(comment_start("# seluruhnya komentar"), Some(0));
        assert_eq!(comment_start("tanpa komentar"), None);
        assert_eq!(comment_start("a = \"tak tertutup #x"), None);
    }

    /// Bug v0.2.0: berpindah Custom <-> pilihan lain menumpuk potongan `#XXXXXX"` di komentar baris
    /// `highlight`, karena `#` di dalam "#RRGGBB" dikira awal komentar.
    #[test]
    fn highlight_cycle_keeps_the_comment_intact() {
        let note = "# \"blue\" (bawaan) | \"accent\" (warna aksen Windows) | \"#RRGGBB\"";
        let base = format!("[menu]\nradius = 6.0\nhighlight = \"blue\"    {note}\nblur = true\n");
        let want =
            |v: &str| format!("[menu]\nradius = 6.0\nhighlight = {v}  {note}\nblur = true\n");
        let mut text = base;
        for v in [
            "\"#4A5459\"",
            "\"accent\"",
            "\"#FF7A00\"",
            "\"#FF7A00\"",
            "\"blue\"",
            "\"#123456\"",
        ] {
            text = update_toml_key(&text, "menu", "highlight", v);
            assert_eq!(text, want(v), "setelah {v}");
        }
        // Tetap berupa config yang bisa dibaca.
        assert!(Config::parse(&text).is_ok());
    }

    /// Baris yang sudah terlanjur kotor (dari v0.2.0) tidak membengkak lagi dan nilainya benar.
    #[test]
    fn already_dirty_comment_does_not_grow() {
        let dirty = "[menu]\nhighlight = \"accent\"  #4A5459\"  #4A5459\"  # \"blue\" (bawaan)\n";
        let out = update_toml_key(dirty, "menu", "highlight", "\"blue\"");
        assert_eq!(
            out,
            "[menu]\nhighlight = \"blue\"  #4A5459\"  #4A5459\"  # \"blue\" (bawaan)\n"
        );
        assert_eq!(out.matches("#4A5459").count(), 2);
    }

    #[test]
    fn section_header_with_comment_and_quoted_hash_is_found() {
        let text = "[menu] # gaya \"#x\"\nhighlight = \"blue\"\n";
        assert_eq!(
            update_toml_key(text, "menu", "highlight", "\"#FF7A00\""),
            "[menu] # gaya \"#x\"\nhighlight = \"#FF7A00\"\n"
        );
    }

    #[test]
    fn saving_a_custom_colour_keeps_the_rest_of_the_menu_section() {
        let before = "[menu]\nblur = false\nhighlight = \"blue\"  # warna\nshadow = true\n";
        let after = update_toml_key(before, "menu", "highlight", "\"#FF7A00\"");
        assert_eq!(
            after,
            "[menu]\nblur = false\nhighlight = \"#FF7A00\"  # warna\nshadow = true\n"
        );
        let c = Config::parse(&after).unwrap();
        assert_eq!(c.menu.highlight, Highlight::Fixed(Rgb(255, 122, 0)));
        assert!(!c.menu.blur);
    }

    #[test]
    fn accent_row_keys_do_not_clash_and_fit_the_budget() {
        // "Custom Color" menambah satu baris; halaman Appearance tetap dalam anggaran tinggi.
        let cfg = Config::parse("[menu]\nhighlight = \"#FF7A00\"").unwrap();
        let groups = groups_for(&cfg, Page::Appearance, autostart::Mode::Off);
        assert!(content_height(&groups) <= 1500.0);
        assert_eq!(
            groups
                .iter()
                .find(|g| g.header == "Accent")
                .map(|g| g.rows.len()),
            Some(2)
        );
    }

    /// Halaman Appearance dengan tiap pilihan aksen (Blue, Windows Accent, Custom, Custom sedang
    /// diedit dengan kode benar/tak sah). Berkas `wictop-accent-<kasus>-<terang|gelap>.png` di %TEMP%.
    #[test]
    #[ignore]
    fn render_accent_rows() {
        let fonts = Fonts::new("Segoe UI").unwrap();
        let cases: [(&str, &str, Option<&str>); 6] = [
            ("blue", "blue", None),
            ("windows", "accent", None),
            ("custom", "#FF7A00", None),
            ("custom-typing", "#FF7A00", Some("#FF7A0")),
            ("custom-error", "#FF7A00", Some("#FF7G00")),
            ("custom-select", "#FF7A00", Some("#FF7A00")),
        ];
        for (name, value, typing) in cases {
            let cfg = Config::parse(&format!("[menu]\nhighlight = \"{value}\"")).unwrap();
            let mut groups = groups_for(&cfg, Page::Appearance, autostart::Mode::Off);
            if let Some(buf) = typing {
                let mut ed = FieldEdit::new(FieldKind::Hex, buf);
                ed.selected = name == "custom-select";
                apply_edit(&mut groups, &ed);
            }
            for dark in [false, true] {
                let file = format!(
                    "wictop-accent-{name}-{}.png",
                    if dark { "dark" } else { "light" }
                );
                render_png(&file, 715, 860, |dc| {
                    let mut hits = Vec::new();
                    let mut total_h = 0.0;
                    let hover = HashMap::new();
                    let view = View {
                        w: 715.0,
                        h: 860.0,
                        dark,
                        accent: Rgb(10, 132, 255),
                        page: Page::Appearance,
                        look: LookStyle::Tahoe,
                        dragging_bar: false,
                        scroll: 0.0,
                        sidebar_y: nav_y(2),
                        page_anim: 1.0,
                        hover: &hover,
                        pressed: None,
                        focus: None,
                        save_failed: false,
                    };
                    draw_ui(
                        dc,
                        &fonts,
                        &view,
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
    }

    #[test]
    fn lyrics_settings_live_in_one_island_group() {
        let cfg = Config::default();
        let keys = |page| -> Vec<String> {
            groups_for(&cfg, page, autostart::Mode::Off)
                .into_iter()
                .flat_map(|g| g.rows)
                .filter_map(|r| match r.control {
                    Control::Toggle { section, key, .. } => Some(format!("{section}.{key}")),
                    _ => None,
                })
                .collect()
        };
        let island = groups_for(&cfg, Page::Island, autostart::Mode::Off);
        let g = island
            .iter()
            .find(|g| g.header == "Lyrics")
            .expect("Lyrics group");
        let titles: Vec<&str> = g.rows.iter().map(|r| r.title).collect();
        assert_eq!(
            titles,
            [
                "Lyrics in Menu Bar",
                "Lyrics in Music Player",
                "Find Lyrics Online"
            ]
        );
        for page in [Page::Bar, Page::Appearance, Page::Layout, Page::General] {
            for k in keys(page) {
                assert!(
                    !k.ends_with("lyrics") && k != "lyrics.online",
                    "{page:?} {k}"
                );
            }
        }
        let island_keys = keys(Page::Island);
        for k in ["items.lyrics", "pill.lyrics", "lyrics.online"] {
            assert_eq!(island_keys.iter().filter(|x| *x == k).count(), 1, "{k}");
        }
        assert!(groups_for(&cfg, Page::General, autostart::Mode::Off)
            .iter()
            .any(|g| g.header == "Weather"));
    }
}
