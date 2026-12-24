//! Pill ala Dynamic Island: jendela sendiri (dimiliki bar, jadi selalu di atasnya), animasi pegas
//! antarkeadaan dalam satu gaya (notch / pulau / notification), dan input. Logika keadaan ada di `state`, geometri di `shape`; di sini hanya Win32.
//! Timer hanya hidup selama ada yang bergerak atau terlihat berubah; diam berarti nol kerja.

mod calendar;
mod clipboard;
mod draw;
mod lyrics;
mod media;
pub(crate) mod notices;
mod shape;
mod shelf;
pub(crate) mod spring;
pub(crate) mod state;
mod sysmon;
mod timer;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use windows::core::{w, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Gdi::{
    CombineRgn, CreatePolygonRgn, CreateRectRgn, DeleteObject, GetMonitorInfoW, MonitorFromWindow,
    SetWindowRgn, ValidateRect, MONITORINFO, MONITOR_DEFAULTTOPRIMARY, RGN_OR, WINDING,
};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, RemoveClipboardFormatListener,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE,
    TRACKMOUSEEVENT, VK_CAPITAL, VK_LBUTTON, VK_RBUTTON,
};
use windows::Win32::UI::Input::{
    GetRawInputData, RegisterRawInputDevices, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER,
    RIDEV_INPUTSINK, RIDEV_REMOVE, RID_INPUT, RIM_TYPEKEYBOARD,
};
use windows::Win32::UI::Shell::{DragAcceptFiles, HDROP};
use windows::Win32::UI::WindowsAndMessaging::*;

use self::calendar::{Calendar, Labels};
use self::clipboard::{History, FLASH_MS};
use self::draw::{Cache, Fonts, Hit, Layer, Scene};
use self::media::{Command, Media, Track};
use self::notices::{Notice, Notices};
use self::shape::{Area, Bar, Morph, Shape, Sizes};
use self::shelf::Shelf;
use self::state::{
    Effect, Event, Fade, Machine, MediaHold, Mode, Tab, Timer as MachineTimer, EQ_REST,
};
use self::sysmon::SysMon;
use self::timer::Timer as Countdown;
use crate::bar::privacy::Privacy;
use crate::bar::{battery, clock};
use crate::config::{self, Config, PillStyle, Rgb};
use crate::frame;
use crate::hello;
use crate::render::{Canvas, Gpu};
use crate::system;
use crate::system::audio::Volume;

/// Pesan dari pill ke bar: buka panel Suara (dari tombol output di pemutar musik).
pub const WM_OPEN_SOUND: u32 = WM_APP + 46;
/// Pesan dari pill ke bar: baris lirik aktif berubah.
pub const WM_LYRICS_CHANGED: u32 = WM_APP + 47;
/// Pesan dari pill ke bar: buka jendela Settings (dari tombol gear di header pill).
pub const WM_OPEN_SETTINGS: u32 = WM_APP + 48;
/// Pill -> bar: jam di notch diklik, buka Notification Center.
pub const WM_OPEN_NC: u32 = WM_APP + 49;

/// Pill -> bar: sapaan "hello" selesai, bar boleh muncul.
pub const WM_HELLO_DONE: u32 = WM_APP + 60;
/// Bar -> pill: mulai sapaan (wparam = durasi ms, lparam = 1 bila animasi dimatikan).
const WM_HELLO: u32 = WM_APP + 21;
const WM_MEDIA: u32 = WM_APP + 10;
const WM_VOLUME: u32 = WM_APP + 11;
const WM_AUDIO_DEVICE: u32 = WM_APP + 12;
const WM_NOTICE: u32 = WM_APP + 13;
const WM_LAYOUT: u32 = WM_APP + 14;
const WM_FULLSCREEN: u32 = WM_APP + 15;
const WM_BATTERY: u32 = WM_APP + 16;
const WM_BRIGHTNESS: u32 = WM_APP + 17;
const WM_PRIVACY: u32 = WM_APP + 18;
const WM_LYRICS_READY: u32 = WM_APP + 19;
const WM_FOCUS: u32 = WM_APP + 20;
const WM_PAUSED: u32 = WM_APP + 22;

const TIMER_EQUALIZER: usize = 2;
/// Akhir sapaan "hello".
const TIMER_HELLO: usize = 60;
/// Klik di luar panel: cek tombol mouse dan jendela di bawah kursor, hanya selama panel terbuka.
const TIMER_OUTSIDE: usize = 3;
const TIMER_CLOCK: usize = 4;
const TIMER_MEDIA: usize = 5;
/// Cek status Caps Lock 15 ms setelah tombol ditekan (tunggu toggle Windows).
const TIMER_CAPS: usize = 6;
/// Detak hitungan mundur Timer (250 ms, hanya saat berjalan).
const TIMER_COUNTDOWN: usize = 7;
/// Sampel CPU/RAM/jaringan (1 dtk, hanya saat tab System terbuka).
const TIMER_SYSMON: usize = 8;
/// Akhir flash "Copied" pada baris Clipboard (1,2 dtk).
const TIMER_FLASH: usize = 9;
/// Pergantian hari di tab Calendar: sekali, tepat lewat tengah malam (hanya saat tab terlihat).
const TIMER_CALENDAR: usize = 40;
/// Timer milik `state::Machine` mulai dari id ini.
const TIMER_MACHINE: usize = 10;

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    Volume,
    Seek(u64),
    Shelf(usize, f32, f32),
}

const EQUALIZER_MS: u32 = 33;
/// Pegas gulir lirik: periode (detik) dan rasio redaman (1 = kritis, tiba tanpa melewati target).
const LYRIC_SCROLL_PERIOD: f32 = 0.34;
const LYRIC_SCROLL_DAMPING: f32 = 1.0;

/// Bentuk region jendela dalam piksel (poligon + strip tepi atas); sama = tak perlu SetWindowRgn.
#[derive(Clone, Debug, PartialEq, Eq)]
struct RegionKey {
    points: Vec<(i32, i32)>,
    strip: Option<(i32, i32, i32)>,
}
const OUTSIDE_MS: u32 = 50;

/// Cara thread lain membangunkan pill.
#[derive(Clone, Copy)]
struct Notify(isize);

impl Notify {
    fn post(self, message: u32) {
        // SAFETY: PostMessageW aman dari thread mana pun; jendela yang sudah hilang hanya gagal.
        unsafe {
            let _ = PostMessageW(Some(HWND(self.0 as *mut _)), message, WPARAM(0), LPARAM(0));
        }
    }
}

struct Pill {
    hwnd: HWND,
    owner: HWND,
    gpu: Gpu,
    canvas: Option<Canvas>,
    cache: Cache,
    fonts: Fonts,
    settings: config::Pill,
    sizes: Sizes,
    media: Option<Media>,
    /// Jendela penyelesaian setelah perintah putar/jeda/seek pengguna.
    settle: media::Settle,
    volume: Option<Rc<Volume>>,
    notices: Option<Notices>,

    machine: Machine,
    /// Keadaan yang sedang dituju.
    mode: Mode,
    morph: Morph,
    target: Shape,
    motion: (f32, f32),
    fade: Fade,
    /// Posisi bar dan ukuran jendela (piksel logis).
    bar: Bar,
    window: (f32, f32),
    placed: bool,
    region: Option<Shape>,
    /// Region piksel yang terakhir diterapkan ke jendela.
    region_key: Option<RegionKey>,

    hold: MediaHold,
    /// Lagu terakhir yang diketahui; tetap ada selama masa tahan musik.
    track: Option<Track>,
    live: bool,
    media_shown: bool,
    tint: (usize, Rgb),
    bars: [f32; 4],
    level: f32,
    last_equalize: u64,
    battery: Option<battery::Status>,
    brightness: f32,
    caps_on: bool,
    last_copied: Option<u64>,
    privacy: Privacy,
    privacy_enabled: bool,
    raw_input_on: bool,
    clipboard_on: bool,
    drop_on: bool,
    notice: Notice,
    /// Sapaan awal yang sedang berjalan (sumber dayanya dilepas begitu selesai).
    hello: Option<HelloRun>,
    clock: (String, String),
    /// Jam bar yang ditampilkan di notch (None = jam tetap di bar).
    bar_clock: Option<String>,
    tab: Tab,
    countdown: Countdown,
    countdown_running: bool,
    clipboard: History,
    shelf: Shelf,
    sysmon: SysMon,
    sysmon_running: bool,
    calendar: Calendar,
    cal_labels: Labels,
    calendar_running: bool,
    focus_active: bool,
    lyrics_on: bool,
    lyrics_online: bool,
    bar_lyrics: bool,
    lyric_key: String,
    lyric_lines: Vec<lyrics::LyricLine>,
    lyric_load: lyrics::Load,
    last_bar_lyric: String,
    /// Posisi gulir kolom lirik split (satuan indeks baris di tengah kolom), satu pegas.
    lyric_scroll: spring::Spring,
    /// Tampilan split sedang menggambar (untuk melompat ke posisi benar saat baru aktif).
    lyric_split_drawn: bool,

    hits: Vec<(Hit, D2D_RECT_F)>,
    hover_hit: Option<Hit>,
    drag: Option<Drag>,
    seek_hover: bool,
    animating: bool,
    last_frame: f64,
    tracking_mouse: bool,
    outside_running: bool,
    buttons_down: bool,
}

/// Keadaan sapaan awal: huruf (dibangun saat mulai), waktu mulai, dan garis waktunya.
struct HelloRun {
    script: hello::Script,
    start_ms: f64,
    timeline: hello::Timeline,
}

/// Mulai sapaan "hello" di pill (dari bar). Bar menunggu `WM_HELLO_DONE` sebagai tanda selesai.
pub fn start_hello(pill: HWND, duration_ms: u32, reduced: bool) {
    if !pill.is_invalid() {
        // SAFETY: pesan tanpa pointer.
        unsafe {
            let _ = PostMessageW(
                Some(pill),
                WM_HELLO,
                WPARAM(duration_ms as usize),
                LPARAM(reduced as isize),
            );
        }
    }
}

thread_local! {
    static PILL: RefCell<Option<Pill>> = const { RefCell::new(None) };
}

fn now() -> u64 {
    // SAFETY: tanpa prasyarat.
    unsafe { GetTickCount64() }
}

/// Membuat jendela pill di atas bar `owner` (bukan owner Win32: pill harus tetap tampil saat bar disembunyikan). Dipanggil sekali dari thread UI (COM sudah siap).
/// Volume dipakai bersama bar; bar meneruskan event-nya lewat `volume_changed`.
pub fn create(owner: HWND, gpu: &Gpu, config: &Config, volume: Option<Rc<Volume>>) -> Result<HWND> {
    // SAFETY: pendaftaran kelas dan jendela biasa.
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            lpszClassName: w!("WictopPill"),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP,
            class.lpszClassName,
            w!("wictop pill"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None, // tanpa owner: owned window ikut hilang saat bar di-SW_HIDE (auto_hide); urutan dijaga ensure_above
            None,
            Some(instance),
            None,
        )?;
        PILL_HWND.store(hwnd.0 as isize, std::sync::atomic::Ordering::Relaxed);
        let sizes = Sizes::new(&config.pill);
        let bar = Bar {
            top: 0.0,
            height: config.bar.height as f32,
        };
        let target = sizes.target(Mode::Idle, false, bar);
        let pill = Pill {
            hwnd,
            owner,
            gpu: gpu.clone(),
            canvas: None,
            cache: Cache::default(),
            fonts: Fonts::new(&config.text)?,
            settings: config.pill,
            sizes,
            media: None,
            settle: media::Settle::default(),
            volume,
            notices: None,
            machine: Machine::new(config.pill.open_on_hover),
            mode: Mode::Idle,
            morph: Morph::at(target),
            target,
            motion: state::motion(Mode::Idle, Mode::Idle, false),
            fade: Fade::settled(Mode::Idle),
            bar,
            window: sizes.window(bar),
            placed: false,
            region: None,
            region_key: None,
            hold: MediaHold::default(),
            track: None,
            live: false,
            media_shown: false,
            tint: (0, Rgb(255, 255, 255)),
            bars: [EQ_REST; 4],
            level: 0.0,
            last_equalize: 0,
            battery: battery::read(),
            brightness: 0.5,
            caps_on: false,
            last_copied: None,
            privacy: Privacy::None,
            privacy_enabled: config.items.privacy,
            raw_input_on: false,
            clipboard_on: false,
            drop_on: false,
            notice: Notice::default(),
            hello: None,
            clock: (String::new(), String::new()),
            bar_clock: None,
            tab: Tab::Home,
            countdown: Countdown::default(),
            countdown_running: false,
            clipboard: History::default(),
            shelf: Shelf::default(),
            sysmon: SysMon::default(),
            sysmon_running: false,
            calendar: Calendar::new(calendar::today(), calendar::system_week_start()),
            cal_labels: Labels::default(),
            calendar_running: false,
            focus_active: false,
            lyrics_on: config.pill.lyrics,
            lyrics_online: config.lyrics.online,
            bar_lyrics: config.items.lyrics,
            lyric_key: String::new(),
            lyric_lines: Vec::new(),
            lyric_load: lyrics::Load::Pending,
            last_bar_lyric: String::new(),
            lyric_scroll: spring::Spring::default(),
            lyric_split_drawn: false,
            hits: Vec::new(),
            hover_hit: None,
            drag: None,
            seek_hover: false,
            animating: false,
            last_frame: 0.0,
            tracking_mouse: false,
            outside_running: false,
            buttons_down: false,
        };
        PILL.set(Some(pill));
        post(hwnd, WM_LAYOUT, 0);
        Ok(hwnd)
    }
}

fn post(hwnd: HWND, message: u32, value: usize) {
    if !hwnd.is_invalid() {
        // SAFETY: pesan tanpa pointer.
        unsafe {
            let _ = PostMessageW(Some(hwnd), message, WPARAM(value), LPARAM(0));
        }
    }
}

pub fn bar_moved(pill: HWND) {
    post(pill, WM_LAYOUT, 0);
}

/// Jeda (`true`) atau lanjutkan animasi pill saat sesi terkunci/layar mati.
pub fn set_paused(pill: HWND, paused: bool) {
    post(pill, WM_PAUSED, paused as usize);
}

pub fn fullscreen(pill: HWND, on: bool) {
    post(pill, WM_FULLSCREEN, on as usize);
}

/// Samakan urutan tumpukan pill dengan bar, dipanggil setiap bar pindah urutan: di atas bar,
/// atau turun bersamanya (aplikasi fullscreen).
pub fn follow(pill: HWND, topmost: bool) {
    thread_local! { static BUSY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
    if pill.is_invalid() || BUSY.replace(true) {
        return;
    }
    // SAFETY: hwnd milik kita; hanya membaca/mengubah urutan tumpukan.
    unsafe {
        // Sudah benar: jangan memanggil SetWindowPos (tiap panggilan memicu WM_WINDOWPOSCHANGED di
        // pill dan bar yang bisa memanggil `follow` lagi).
        let is_topmost = GetWindowLongW(pill, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
        // Bar (pemilik logis) dari state pill; tak terbaca (sedang dipinjam) = anggap belum benar.
        let bar = PILL.with(|slot| {
            slot.try_borrow()
                .ok()
                .and_then(|p| p.as_ref().map(|p| p.owner))
        });
        let right = if topmost {
            is_topmost && bar.is_some_and(|b| above_owner(pill, b))
        } else {
            !is_topmost
        };
        if !right {
            let _ = SetWindowPos(
                pill,
                Some(if topmost { HWND_TOPMOST } else { HWND_BOTTOM }),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
    BUSY.set(false);
}

static PILL_HWND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// Pill ada di atas `owner` di urutan tumpukan (tanpa owner dianggap benar).
fn above_owner(pill: HWND, owner: HWND) -> bool {
    if owner.is_invalid() {
        return true;
    }
    // SAFETY: hanya membaca urutan tumpukan.
    let above = std::iter::successors(unsafe { GetWindow(owner, GW_HWNDPREV).ok() }, |&h| unsafe {
        GetWindow(h, GW_HWNDPREV).ok()
    });
    sits_above(above, pill)
}

/// Apakah `pill` ada di antara jendela di atas bar? `above` = jendela dari tepat di atas bar naik ke
/// puncak (urutan `GW_HWNDPREV`). Murni, supaya bisa diuji tanpa desktop.
pub fn sits_above(above: impl IntoIterator<Item = HWND>, pill: HWND) -> bool {
    above.into_iter().any(|h| h == pill)
}

/// Pastikan pill benar-benar di atas bar. Bar acrylic mengaburkan semua yang ada di bawahnya, jadi
/// kalau pill sempat turun di bawah bar (urutan tumpukan berubah tanpa pesan z-order yang sampai ke
/// `follow`), notch hitam ikut dikaburkan menjadi halo gelap melebar di sekitarnya.
pub fn ensure_above(pill: HWND, bar: HWND) {
    if pill.is_invalid() || bar.is_invalid() {
        return;
    }
    // SAFETY: hanya membaca style jendela.
    let bar_topmost = unsafe { GetWindowLongW(bar, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 };
    if should_raise(bar_topmost, above_owner(pill, bar)) {
        follow_force(pill);
    }
}

/// Pill dinaikkan hanya bila bar ada di band topmost (saat bar turun untuk fullscreen, pill ikut turun
/// dan tidak boleh dilawan) dan pill ternyata di bawah bar.
fn should_raise(bar_topmost: bool, pill_above_bar: bool) -> bool {
    bar_topmost && !pill_above_bar
}

/// Naikkan pill tanpa memeriksa dulu (dipakai setelah `above_owner` menyatakan salah).
fn follow_force(pill: HWND) {
    // SAFETY: hwnd milik kita.
    unsafe {
        let _ = SetWindowPos(
            pill,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

/// Jendela pill tidak ikut hancur sendiri bersama bar.
pub fn destroy(pill: HWND) {
    PILL_HWND.store(0, std::sync::atomic::Ordering::Relaxed);
    if !pill.is_invalid() {
        // SAFETY: hwnd milik kita, di thread yang sama.
        let _ = unsafe { DestroyWindow(pill) };
    }
}

pub fn volume_changed(pill: HWND) {
    post(pill, WM_VOLUME, 0);
}

pub fn audio_device_changed(pill: HWND) {
    post(pill, WM_AUDIO_DEVICE, 0);
}

/// Status daya berubah (dari WM_POWERBROADCAST bar).
pub fn battery_changed(pill: HWND) {
    post(pill, WM_BATTERY, 0);
}

/// Kecerahan layar berubah (persen 0..=100, dari WM_POWERBROADCAST bar).
pub fn brightness_changed(pill: HWND, percent: u8) {
    post(pill, WM_BRIGHTNESS, percent as usize);
}

/// Status privasi kamera/mikrofon berubah (dari bar).
pub fn privacy_changed(pill: HWND, privacy: Privacy) {
    post(pill, WM_PRIVACY, privacy.encode());
}

/// Status Focus / Do Not Disturb berubah (dari bar). Saat aktif, notifikasi pill diredam.
pub fn set_focus_active(pill: HWND, active: bool) {
    post(pill, WM_FOCUS, active as usize);
}

/// Jam bar dipindah ke notch (`Some(teks lengkap)`) atau dikembalikan ke bar (`None`).
/// Dipanggil bar utama setiap jam berganti; pill menggambar ulang hanya bila berubah.
pub fn set_bar_clock(text: Option<String>) {
    let value = text;
    PILL.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            if let Some(p) = slot.as_mut() {
                if p.bar_clock != value {
                    p.bar_clock = value;
                    if !p.animating {
                        p.paint();
                    }
                }
            }
        }
    });
}

/// Baris lirik aktif saat ini untuk ditampilkan di bar.
pub fn current_lyric() -> String {
    PILL.with(|slot| {
        slot.try_borrow()
            .ok()
            .and_then(|s| s.as_ref().map(|p| p.last_bar_lyric.clone()))
            .unwrap_or_default()
    })
}

/// Nyalakan/matikan lirik (dari klik baris lirik di bar); sama dengan tombol lirik di pemutar notch.
pub fn toggle_lyrics() {
    PILL.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            if let Some(p) = slot.as_mut() {
                p.switch_lyrics();
            }
        }
    });
}

/// Ringkasan lagu yang sedang diputar untuk ubin Now Playing di Pusat Kontrol.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaSummary {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub tint: Option<Rgb>,
    /// Piksel sampul (BGRA premultiplied, sisi persegi) yang sama dengan milik pill; tidak didekode ulang.
    pub art: Option<std::sync::Arc<Vec<u8>>>,
}

/// Baca ringkasan media saat ini dari pill (thread UI sama).
pub fn media_snapshot() -> Option<MediaSummary> {
    PILL.with(|slot| {
        let slot = slot.try_borrow().ok()?;
        let p = slot.as_ref()?;
        let t = p.track.as_ref()?;
        if t.title.is_empty() && t.artist.is_empty() {
            return None;
        }
        Some(MediaSummary {
            title: t.title.clone(),
            artist: t.artist.clone(),
            playing: t.playing,
            tint: t.art.as_ref().map(|_| p.tint.1),
            art: t.art.clone(),
        })
    })
}

/// Kirim perintah putar/jeda ke sesi media aktif.
pub fn media_play_pause() {
    PILL.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            if let Some(p) = slot.as_mut() {
                let want = p.begin_play_pause();
                if let Some(m) = p.media.as_ref() {
                    m.command(Command::SetPlaying(want));
                }
            }
        }
    });
}

/// Kirim perintah lagu sebelumnya ke sesi media aktif.
pub fn media_previous() {
    PILL.with(|slot| {
        if let Ok(slot) = slot.try_borrow() {
            if let Some(m) = slot.as_ref().and_then(|p| p.media.as_ref()) {
                m.command(Command::Previous);
            }
        }
    });
}

/// Kirim perintah lagu berikutnya ke sesi media aktif.
pub fn media_next() {
    PILL.with(|slot| {
        if let Ok(slot) = slot.try_borrow() {
            if let Some(m) = slot.as_ref().and_then(|p| p.media.as_ref()) {
                m.command(Command::Next);
            }
        }
    });
}

/// Ruang tengah bar yang tidak boleh terisi item lain: pill/notch tertutup terlebar, termasuk sorotan.
pub fn center_width(settings: &config::Pill) -> f32 {
    Sizes::new(settings).closed_width()
}

pub fn reconfigure(pill: HWND, config: &Config) {
    PILL.with_borrow_mut(|slot| {
        if let Some(p) = slot {
            if p.settings.style != config.pill.style {
                // Ganti gaya: langsung ke bentuk baru, tanpa peralihan antargaya.
                p.placed = false;
                p.fade = Fade::settled(p.mode);
            }
            p.settings = config.pill;
            p.privacy_enabled = config.items.privacy;
            // Config adalah sumber kebenaran: tombol lirik, Settings, dan config selalu searah.
            p.lyrics_online = config.lyrics.online;
            p.bar_lyrics = config.items.lyrics;
            p.lyrics_on = config.pill.lyrics;
            p.sync_lyrics(now());
            if !config.pill.clipboard {
                p.clipboard.clear();
            }
            if !p.tab_enabled(p.tab) {
                p.tab = Tab::Home;
            }
            p.sizes = Sizes::new(&config.pill);
            p.sizes.tall_open = p.tab == Tab::Calendar;
            p.sizes.wide_open = p.split_on();
            p.machine.open_on_hover = config.pill.open_on_hover;
            if let Ok(fonts) = Fonts::new(&config.text) {
                p.fonts = fonts;
            }
            p.region = None;
        }
    });
    post(pill, WM_LAYOUT, 0);
}

impl Pill {
    fn scale(&self) -> f32 {
        // SAFETY: hwnd hidup.
        unsafe { GetDpiForWindow(self.hwnd) }.max(96) as f32 / 96.0
    }

    fn cx(&self) -> f32 {
        self.window.0 / 2.0
    }

    /// Nyalakan atau matikan sumber data sesuai config, lalu letakkan jendela: tepi atas layar,
    /// di tengah bar, cukup besar untuk keadaan terbesar plus pantulan (tidak diubah selama animasi).
    fn layout(&mut self) {
        let notify = Notify(self.hwnd.0 as isize);
        let on = self.settings;
        if on.enabled && on.media && self.media.is_none() {
            self.media = Some(Media::start(move || notify.post(WM_MEDIA)));
        }
        if on.enabled && on.notifications && self.notices.is_none() {
            self.notices = Some(Notices::start(move || notify.post(WM_NOTICE)));
        }
        if let Some(n) = &self.notices {
            n.set_active(on.enabled && on.notifications);
        }
        self.sync_listeners();

        let scale = self.scale();
        let mut bar = RECT::default();
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: owner dan hwnd milik kita; struct keluaran lengkap.
        unsafe {
            if GetWindowRect(self.owner, &mut bar).is_err()
                || !GetMonitorInfoW(
                    MonitorFromWindow(self.owner, MONITOR_DEFAULTTOPRIMARY),
                    &mut monitor,
                )
                .as_bool()
            {
                return;
            }
        }
        let screen_top = monitor.rcMonitor.top;
        self.bar = Bar {
            top: (bar.top - screen_top).max(0) as f32 / scale,
            height: (bar.bottom - bar.top).max(1) as f32 / scale,
        };
        self.window = self.sizes.window(self.bar);
        let (w, h) = (
            (self.window.0 * scale).round() as i32,
            (self.window.1 * scale).round() as i32,
        );
        let x = (bar.left + bar.right - w) / 2;
        // SAFETY: hwnd milik kita.
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                None,
                x,
                screen_top,
                w,
                h,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
            let _ = ShowWindow(
                self.hwnd,
                if on.enabled {
                    SW_SHOWNOACTIVATE
                } else {
                    SW_HIDE
                },
            );
        }
        self.region = None;
        self.media_changed();
        if !self.placed {
            // Posisi pertama: langsung di tempat, tanpa animasi dari tebakan awal.
            self.placed = true;
            self.morph = Morph::at(self.target);
        }
        self.paint();
    }

    /// Kirim event ke mesin keadaan, jalankan timer yang dimintanya, lalu sesuaikan bentuk.
    fn send(&mut self, event: Event) {
        for effect in self.machine.handle(event) {
            let id = |t: MachineTimer| {
                TIMER_MACHINE + MachineTimer::ALL.iter().position(|x| *x == t).unwrap_or(0)
            };
            // SAFETY: timer pada jendela sendiri.
            unsafe {
                match effect {
                    Effect::Start(t, ms) => {
                        SetTimer(Some(self.hwnd), id(t), ms, None);
                    }
                    Effect::Stop(t) => {
                        let _ = KillTimer(Some(self.hwnd), id(t));
                    }
                }
            }
        }
        self.refresh();
    }

    /// Aktifkan/matikan listener event-driven untuk Caps Lock (Raw Input asinkron, tanpa hook)
    /// dan Copied (AddClipboardFormatListener, tanpa pernah membaca isi clipboard).
    fn sync_listeners(&mut self) {
        let want_caps = self.settings.enabled && self.settings.caps_lock;
        if want_caps != self.raw_input_on {
            let rid = RAWINPUTDEVICE {
                usUsagePage: 0x01,
                usUsage: 0x06,
                dwFlags: if want_caps {
                    RIDEV_INPUTSINK
                } else {
                    RIDEV_REMOVE
                },
                hwndTarget: if want_caps {
                    self.hwnd
                } else {
                    HWND::default()
                },
            };
            // SAFETY: struct RAWINPUTDEVICE lengkap dan hwnd milik kita.
            let ok = unsafe { RegisterRawInputDevices(&[rid], size_of::<RAWINPUTDEVICE>() as u32) }
                .is_ok();
            if ok || !want_caps {
                self.raw_input_on = want_caps;
            }
        }
        let want_clip = self.settings.enabled && (self.settings.copied || self.settings.clipboard);
        if want_clip != self.clipboard_on {
            // SAFETY: hwnd milik kita.
            let ok = unsafe {
                if want_clip {
                    AddClipboardFormatListener(self.hwnd).is_ok()
                } else {
                    let _ = RemoveClipboardFormatListener(self.hwnd);
                    true
                }
            };
            if ok || !want_clip {
                self.clipboard_on = want_clip;
            }
        }
        let want_drop = self.settings.enabled && self.settings.shelf;
        if want_drop != self.drop_on {
            // SAFETY: hwnd milik kita.
            unsafe {
                DragAcceptFiles(self.hwnd, want_drop);
            }
            self.drop_on = want_drop;
        }
    }

    fn tab_enabled(&self, tab: Tab) -> bool {
        match tab {
            Tab::Home => true,
            Tab::Timer => self.settings.timer,
            Tab::Clipboard => self.settings.clipboard,
            Tab::Shelf => self.settings.shelf,
            Tab::System => self.settings.system,
            Tab::Calendar => self.settings.calendar,
        }
    }

    fn enabled_tabs(&self) -> Vec<Tab> {
        [
            Tab::Home,
            Tab::Timer,
            Tab::Clipboard,
            Tab::Shelf,
            Tab::System,
            Tab::Calendar,
        ]
        .into_iter()
        .filter(|&t| self.tab_enabled(t))
        .collect()
    }

    fn effective_privacy(&self) -> Privacy {
        if self.privacy_enabled {
            self.privacy
        } else {
            Privacy::None
        }
    }

    /// Tujuan baru dari keadaan sekarang; animasi dimulai kalau ada yang berubah.
    fn refresh(&mut self) {
        let next = self.machine.mode();
        if self.mode != Mode::Open && next == Mode::Open {
            // Membuka dari timer yang berjalan langsung mendarat di tab Timer (spesifikasi 4.3).
            if self.countdown.is_running() && self.settings.timer {
                self.tab = Tab::Timer;
            }
            if !self.tab_enabled(self.tab) {
                self.tab = Tab::Home;
            }
        }
        let priv_on = self.effective_privacy() != Privacy::None;
        self.sizes.tall_open = self.tab == Tab::Calendar;
        self.sizes.wide_open = self.split_on();
        let target = self
            .sizes
            .target_with_privacy(next, self.machine.hover, priv_on, self.bar);
        if next != self.mode {
            let reduced = crate::motion::reduced();
            self.motion = state::motion(self.mode, next, reduced);
            self.fade = self.fade.begin(now(), next, reduced);
            self.mode = next;
        }
        if target != self.target {
            self.target = target;
            self.morph.retarget(target);
        }
        self.animate();
        self.schedule();
    }

    /// Timer yang hanya hidup selama dibutuhkan: equalizer, klik di luar, jam panel.
    fn schedule(&mut self) {
        let hwnd = Some(self.hwnd);
        // Efek gerak dimatikan di Windows: equalizer diam (tanpa timer 30 Hz).
        let paused = crate::activity::paused();
        let equalize = self.playing()
            && !paused
            && !crate::motion::reduced()
            && (self.mode == Mode::Media
                || (self.mode == Mode::Open && self.tab == Tab::Home && self.track().is_some()));
        let outside = self.mode == Mode::Open;
        let clock = self.mode == Mode::Open && self.tab == Tab::Home && self.track().is_none();
        let countdown = self.countdown.is_running();
        let sysmon = self.mode == Mode::Open && self.tab == Tab::System && !paused;
        let calendar = self.mode == Mode::Open && self.tab == Tab::Calendar;
        // SAFETY: timer pada jendela sendiri; SetTimer dengan id yang sama hanya mengganti jadwal.
        unsafe {
            if equalize {
                if self.last_equalize == 0 {
                    self.last_equalize = now();
                    SetTimer(hwnd, TIMER_EQUALIZER, EQUALIZER_MS, None);
                }
            } else if self.last_equalize != 0 {
                self.last_equalize = 0;
                (self.bars, self.level) = ([EQ_REST; 4], 0.0);
                let _ = KillTimer(hwnd, TIMER_EQUALIZER);
            }
            if outside != self.outside_running {
                self.outside_running = outside;
                if outside {
                    // Tombol yang masih ditekan dari klik pembuka tidak dihitung.
                    self.buttons_down = buttons_down();
                    SetTimer(hwnd, TIMER_OUTSIDE, OUTSIDE_MS, None);
                } else {
                    self.hover_hit = None;
                    let _ = KillTimer(hwnd, TIMER_OUTSIDE);
                }
            }
            if clock {
                if self.clock.0.is_empty() {
                    self.tick_clock();
                }
            } else if !self.clock.0.is_empty() {
                self.clock = (String::new(), String::new());
                let _ = KillTimer(hwnd, TIMER_CLOCK);
            }
            if countdown != self.countdown_running {
                self.countdown_running = countdown;
                if countdown {
                    SetTimer(hwnd, TIMER_COUNTDOWN, 250, None);
                } else {
                    let _ = KillTimer(hwnd, TIMER_COUNTDOWN);
                }
            }
            if calendar != self.calendar_running {
                self.calendar_running = calendar;
                if calendar {
                    // Tiap kali tab muncul: bulan sekarang, hari ini, dan awal pekan yang terbaru.
                    self.calendar = Calendar::new(calendar::today(), calendar::system_week_start());
                    self.load_calendar_labels();
                    SetTimer(hwnd, TIMER_CALENDAR, calendar::ms_until_midnight(), None);
                } else {
                    let _ = KillTimer(hwnd, TIMER_CALENDAR);
                }
            }
            if sysmon != self.sysmon_running {
                self.sysmon_running = sysmon;
                if sysmon {
                    self.sysmon.prime(now());
                    SetTimer(hwnd, TIMER_SYSMON, 1000, None);
                } else {
                    let _ = KillTimer(hwnd, TIMER_SYSMON);
                }
            }
        }
    }

    fn start_hello(&mut self, duration_ms: u32, reduced: bool) {
        let timeline = hello::Timeline::new(duration_ms, reduced);
        // SAFETY: perangkat hidup; hanya membuat pabrik/geometri di thread UI.
        let script = unsafe { self.gpu.d2d().GetFactory() }
            .ok()
            .and_then(|f| hello::Script::build(&f).ok());
        let Some(script) = script else {
            // Font/geometri tidak tersedia: lewati sapaan, bar langsung muncul.
            post(self.owner, WM_HELLO_DONE, 0);
            return;
        };
        // Notch pas dengan tulisan: lebar = tinta + margin, tinggi = tinta + ruang atas/bawah.
        let text_w = script.ink_width(hello::INK_HEIGHT);
        let width = (text_w + hello::SIDE_PAD * 2.0).clamp(200.0, 330.0);
        let strip = self.bar.strip();
        let below = if self.sizes.style == PillStyle::Notch {
            (hello::INK_HEIGHT + 28.0 - strip).max(14.0)
        } else {
            hello::INK_HEIGHT + 24.0
        };
        self.sizes.hello = Some((width, below));
        self.hello = Some(HelloRun {
            script,
            start_ms: frame::now_ms(),
            timeline,
        });
        self.notice = Notice::default();
        self.send(Event::NoticeFor(timeline.duration_ms));
        // SAFETY: timer pada jendela sendiri. Selesai setelah notch kembali menciut.
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_HELLO, timeline.total_ms(), None);
        }
        self.animate();
        self.paint();
    }

    /// Sapaan selesai: lepas huruf, beri tahu bar, tutup banner kalau belum menutup sendiri.
    fn finish_hello(&mut self) {
        // SAFETY: timer pada jendela sendiri.
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_HELLO);
        }
        self.sizes.hello = None;
        if self.hello.take().is_some() {
            post(self.owner, WM_HELLO_DONE, 0);
        }
        self.paint();
    }

    fn animate(&mut self) {
        if !self.animating {
            self.animating = true;
            self.last_frame = frame::now_ms();
            // Detak per vblank layar (180/165 Hz), bukan timer 15 ms.
            frame::start(self.hwnd);
        }
    }

    fn frame(&mut self) {
        let t = now();
        let dt = frame::step(&mut self.last_frame);
        let moving = self.morph.step(dt, self.motion);
        // Gulir lirik split: pegas kritis (tanpa pantulan); frame berhenti begitu diam.
        let scrolling = self.lyric_split_drawn
            && self
                .lyric_scroll
                .step(dt, LYRIC_SCROLL_PERIOD, LYRIC_SCROLL_DAMPING);
        if !moving && !scrolling && self.fade.done(t) && self.hello.is_none() {
            self.animating = false;
            frame::stop(self.hwnd);
        }
        self.paint();
    }

    /// Tampilan lirik split dipakai: tab Home, lirik dinyalakan, ada lagu, dan lirik termuat.
    fn split_on(&self) -> bool {
        lyrics::split_active(
            self.tab == Tab::Home,
            self.lyrics_on,
            self.track().is_some(),
            !self.lyric_lines.is_empty(),
        )
    }

    /// Lebar panel mengikuti `split_on`; hitung ulang bentuk hanya bila keputusan berubah.
    fn sync_split(&mut self) {
        if self.split_on() != self.sizes.wide_open {
            self.refresh();
        }
    }

    /// Posisi gulir menurut posisi putar: jepit saat split baru aktif, lalu animasikan tiap ganti
    /// baris aktif. Dipanggil dari `paint_with`; frame hanya berjalan selama pegas bergerak.
    fn sync_scroll(&mut self, position_ms: u64) {
        if !self.split_on() {
            self.lyric_split_drawn = false;
            return;
        }
        let target = lyrics::scroll_target(lyrics::active_index(&self.lyric_lines, position_ms));
        if !self.lyric_split_drawn || crate::motion::reduced() {
            // Baru muncul (atau efek gerak dimatikan): langsung di posisi benar, tanpa gulir.
            self.lyric_scroll = spring::Spring::at(target);
            self.lyric_split_drawn = true;
        } else if target != self.lyric_scroll.target {
            self.lyric_scroll.x = lyrics::clamp_scroll_start(self.lyric_scroll.x, target);
            self.lyric_scroll.target = target;
            self.animate();
        }
    }

    /// Lompat ke waktu `ms` lewat SMTC (seperti melepas seret seek bar).
    fn seek_to(&mut self, ms: u64) {
        if let Some(t) = self.track.as_mut() {
            t.position_ms = ms;
            t.updated_ms = now();
            self.settle.seek(ms, &t.title, now());
        }
        if let Some(media) = &self.media {
            media.command(Command::Seek(ms));
        }
    }

    /// Lagu yang ditampilkan: sesi yang ada sekarang, atau yang terakhir selama masa tahan.
    fn track(&self) -> Option<&Track> {
        self.track
            .as_ref()
            .filter(|_| self.live || self.media_shown)
    }

    fn playing(&self) -> bool {
        self.live && self.track.as_ref().is_some_and(|t| t.playing)
    }

    fn media_changed(&mut self) {
        let live = self
            .media
            .as_ref()
            .filter(|_| self.settings.media)
            .and_then(|m| m.track.lock().ok()?.clone())
            .map(|t| self.settle.apply(t, now()));
        self.live = live.is_some();
        let playing = live.as_ref().is_some_and(|t| t.playing);
        if let Some(t) = live {
            self.track = Some(t);
        }
        let (shown, recheck) = self.hold.update(now(), self.live, playing);
        self.media_shown = shown;
        if !shown && !self.live {
            self.track = None;
        }
        let art = self.track.as_ref().and_then(|t| t.art.clone());
        let key = art.as_ref().map_or(0, |a| Arc::as_ptr(a) as usize);
        if key != self.tint.0 {
            let tint = art.map_or(Rgb(255, 255, 255), |a| media::tint(&a));
            self.tint = (key, tint);
        }
        // SAFETY: timer pada jendela sendiri.
        unsafe {
            match recheck {
                Some(ms) => {
                    SetTimer(Some(self.hwnd), TIMER_MEDIA, ms as u32 + 10, None);
                }
                None => {
                    let _ = KillTimer(Some(self.hwnd), TIMER_MEDIA);
                }
            }
        }
        self.send(Event::Media(shown));
    }

    /// Tombol lirik: menyalakan = `[pill] lyrics` dan `[lyrics] online` menyala; mematikan = hanya
    /// `[pill] lyrics`. Disimpan ke config, lalu bar memuat ulang (Settings ikut tersinkron).
    fn switch_lyrics(&mut self) {
        let on = !self.lyrics_on;
        self.lyrics_on = on;
        if on {
            self.lyrics_online = true;
        }
        if lyrics::persist_switch(on) {
            post(self.owner, crate::bar::WM_RELOAD_CONFIG, 0);
        }
        self.sync_lyrics(now());
        self.sync_split();
        self.paint();
    }

    fn sync_lyrics(&mut self, t: u64) {
        let want = self.lyrics_on || self.bar_lyrics;
        if !want {
            if !self.last_bar_lyric.is_empty() {
                self.last_bar_lyric.clear();
                post(self.owner, WM_LYRICS_CHANGED, 0);
            }
            return;
        }
        let track = self
            .track
            .as_ref()
            .filter(|_| self.live || self.media_shown);
        let Some(tr) = track else {
            if !self.last_bar_lyric.is_empty() {
                self.last_bar_lyric.clear();
                post(self.owner, WM_LYRICS_CHANGED, 0);
            }
            return;
        };
        let key = lyrics::track_key(&tr.artist, &tr.title);
        if key != self.lyric_key {
            self.lyric_key = key.clone();
            (self.lyric_lines, self.lyric_load) = match lyrics::entry(&key) {
                Some((lines, online)) => (lines, lyrics::Load::Done { online }),
                None => (Vec::new(), lyrics::Load::Pending),
            };
        }
        if lyrics::needs_load(
            self.lyric_load,
            !self.lyric_lines.is_empty(),
            self.lyrics_online,
        ) {
            self.lyric_load = lyrics::Load::Searching;
            lyrics::fetch_async(
                tr.artist.clone(),
                tr.title.clone(),
                self.lyrics_online,
                self.hwnd,
                WM_LYRICS_READY,
            );
        }
        let next_bar = if self.bar_lyrics && tr.playing {
            let pos = tr.position_at(t);
            lyrics::line_at(&self.lyric_lines, pos)
                .unwrap_or("")
                .to_string()
        } else {
            String::new()
        };
        if next_bar != self.last_bar_lyric {
            self.last_bar_lyric = next_bar;
            post(self.owner, WM_LYRICS_CHANGED, 0);
        }
    }

    fn equalize(&mut self) {
        let t = now();
        let dt = t.saturating_sub(self.last_equalize) as f32;
        self.last_equalize = t;
        let peak = self.volume.as_ref().map_or(0.0, |v| v.peak());
        state::equalize(&mut self.bars, &mut self.level, peak, t as f32 / 1000.0, dt);
        if self.bar_lyrics {
            self.sync_lyrics(t);
        }
        if !self.animating {
            // Media diam: hanya batang equalizer yang berubah, jadi hanya area itu digambar ulang.
            let steady = self.mode == Mode::Media && self.fade.done(t) && self.hello.is_none();
            self.paint_with(steady);
        }
    }

    fn load_calendar_labels(&mut self) {
        self.cal_labels = Labels::load(self.calendar.view, self.calendar.week_start);
    }

    /// Pindah bulan (negatif = mundur) dan muat ulang judulnya.
    fn calendar_step(&mut self, delta: i32) {
        if self.calendar.step(delta) {
            self.load_calendar_labels();
        }
    }

    /// Lewat tengah malam: hari ini berganti. Tampilan ikut pindah bulan hanya bila sedang melihat
    /// bulan hari lama; timer dipasang lagi untuk tengah malam berikutnya.
    fn tick_calendar(&mut self) {
        if !(self.mode == Mode::Open && self.tab == Tab::Calendar) {
            // SAFETY: timer pada jendela sendiri.
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_CALENDAR);
            }
            return;
        }
        self.calendar.roll(calendar::today());
        self.load_calendar_labels();
        // SAFETY: timer pada jendela sendiri.
        unsafe {
            SetTimer(
                Some(self.hwnd),
                TIMER_CALENDAR,
                calendar::ms_until_midnight(),
                None,
            );
        }
        self.paint();
    }

    fn tick_clock(&mut self) {
        self.clock = (clock::text("%H:%M"), clock::text("%A, %e %B"));
        let delay = clock::until_next(&clock::now().0, false);
        // SAFETY: timer pada jendela sendiri.
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_CLOCK, delay, None);
        }
    }

    /// Klik di mana pun selain pill menutup panel. Hanya tepi naik tombol yang dihitung.
    fn poll_outside(&mut self) {
        let down = buttons_down();
        let pressed = down && !self.buttons_down;
        self.buttons_down = down;
        if !pressed || self.machine.dragging {
            return;
        }
        let mut at = POINT::default();
        // SAFETY: struct keluaran.
        let under = unsafe { GetCursorPos(&mut at).ok().map(|_| WindowFromPoint(at)) };
        if under != Some(self.hwnd) {
            self.send(Event::OutsideClick);
        }
    }

    fn paint(&mut self) {
        self.paint_with(false);
    }

    /// `eq_only`: hanya perbarui batang equalizer (jalur cepat Media diam); kalau tak memungkinkan
    /// (belum ada gambar penuh / ukuran berubah) jatuh ke gambar penuh.
    fn paint_with(&mut self, eq_only: bool) {
        let t = now();
        let position_ms = match self.drag {
            Some(Drag::Seek(ms)) => ms,
            _ => self.track().map_or(0, |tr| tr.position_at(t)),
        };
        self.sync_scroll(position_ms);
        let split = self.lyric_split_drawn;
        let scale = self.scale();
        let shape = self.morph.now();
        self.clip(shape, scale);
        let (cx, bar) = (self.cx(), self.bar);
        let (out, inn) = self.fade.alphas(t);
        let privacy = self.effective_privacy();
        let priv_on = privacy != Privacy::None;
        let layer = |mode: Mode, alpha: f32, grow: bool| Layer {
            mode,
            area: self.sizes.area_with_privacy(mode, priv_on, bar, cx),
            alpha,
            scale: if grow && mode != Mode::Open {
                0.92 + 0.08 * alpha
            } else {
                1.0
            },
        };
        let layers = [
            layer(self.fade.from, out, false),
            layer(self.fade.to, inn, true),
        ];
        let track = self
            .track
            .as_ref()
            .filter(|_| self.live || self.media_shown);
        let seek_hot = self.seek_hover || matches!(self.drag, Some(Drag::Seek(_)));
        let tabs = self.enabled_tabs();
        let notch_header = (self.settings.style == PillStyle::Notch).then(|| {
            let (l, r) = self
                .sizes
                .target_with_privacy(Mode::Open, false, priv_on, bar)
                .resolve(cx)
                .body();
            Area {
                x: l,
                y: 0.0,
                w: r - l,
                h: bar.strip(),
            }
        });
        let lyric_row = lyrics::row(
            track
                .filter(|_| !self.lyric_lines.is_empty())
                .and_then(|_| lyrics::line_at(&self.lyric_lines, position_ms)),
            !self.lyric_lines.is_empty(),
            self.lyric_load,
            self.lyrics_online,
        );
        let scene = Scene {
            shape,
            cx,
            fill: self.settings.color,
            opacity: self.settings.opacity.clamp(0.0, 1.0),
            rim: self.settings.rim_opacity.clamp(0.0, 1.0),
            layers,
            track,
            notice: &self.notice,
            volume: self
                .volume
                .as_ref()
                .and_then(|v| v.read())
                .unwrap_or((0.0, false)),
            battery: self.battery,
            brightness: self.brightness,
            caps_on: self.caps_on,
            privacy,
            position_ms,
            seek_hot,
            bars: self.bars,
            tint: self.tint.1,
            clock: &self.clock,
            tab: self.tab,
            tabs: &tabs,
            notch_header,
            hover_hit: self.hover_hit,
            now_ms: t,
            timer: &self.countdown,
            clipboard: &self.clipboard,
            shelf: &self.shelf,
            sysmon: &self.sysmon,
            calendar: &self.calendar,
            cal_labels: &self.cal_labels,
            lyrics_on: self.lyrics_on,
            lyric: lyric_row,
            split: draw::Split {
                on: split,
                lines: &self.lyric_lines,
                scroll: self.lyric_scroll.x,
            },
            bar_clock: self.bar_clock.as_ref(),
            hello: self.hello.as_ref().and_then(|h| {
                match h.timeline.phase((frame::now_ms() - h.start_ms) as f32) {
                    hello::Phase::Drawing { write, alpha } => Some((&h.script, write, alpha)),
                    hello::Phase::Done => None,
                }
            }),
        };
        let (w, h) = (
            (self.window.0 * scale).round() as u32,
            (self.window.1 * scale).round() as u32,
        );
        if self.canvas.is_none() {
            self.canvas = Canvas::new(&self.gpu, self.hwnd).ok();
            self.cache = Cache::default();
        }
        let Some(canvas) = self.canvas.as_mut() else {
            return;
        };
        let mut hits = Vec::new();
        let cache = &mut self.cache;
        let fonts = &self.fonts;
        if eq_only {
            let a = scene.layers[1].area;
            let pad = if privacy != Privacy::None { 16.0 } else { 0.0 };
            let x = a.x + (a.w - pad).max(0.0) - 22.5;
            let middle = a.y + a.h / 2.0;
            let px = |v: f32, up: bool| (if up { v.ceil() } else { v.floor() }) as i32;
            let dirty = (
                px((x - 1.0) * scale, false),
                px((middle - 8.0) * scale, false),
                px((x + 16.5) * scale, true),
                px((middle + 8.0) * scale, true),
            );
            let done = canvas.frame_rect(w, h, scale, dirty, |dc| {
                draw::paint_equalizer(dc, fonts, &scene, x, middle)
            });
            match done {
                Ok(true) => return,
                Ok(false) => {}
                Err(_) => {
                    self.canvas = None;
                    return;
                }
            }
        }
        let painted = canvas.frame(w, h, scale, |dc| {
            hits = draw::paint(dc, fonts, &scene, cache)?;
            Ok(())
        });
        match painted {
            Ok(()) => self.hits = hits,
            Err(_) => self.canvas = None, // dibuat ulang pada gambar berikutnya
        }
    }

    /// Hanya area bentuk (plus 1 px untuk tepi halus) yang menerima klik; sisanya tembus ke jendela
    /// di belakang, termasuk bar. Region hanya dibuat ulang kalau bentuknya berubah.
    fn clip(&mut self, shape: Shape, scale: f32) {
        if self.region == Some(shape) {
            return;
        }
        self.region = Some(shape);
        let px = |v: f32| (v * scale).round() as i32;
        let grown = shape.grown(1.0);
        let points: Vec<POINT> = if self.mode == Mode::Hidden || shape.alpha < 0.05 {
            Vec::new()
        } else {
            grown
                .outline(self.cx())
                .0
                .iter()
                .map(|&(x, y)| POINT { x: px(x), y: px(y) })
                .collect()
        };
        // Ujung telinga di baris piksel teratas lebih tipis dari setengah piksel, jadi tidak
        // masuk poligon; tanpa strip ini tepi halusnya terpotong.
        let strip = (points.len() >= 3 && shape.top <= 0.01).then(|| {
            let o = grown.resolve(self.cx());
            (px(o.left), px(o.right), px(1.0).max(1))
        });
        // Bentuk pegas merayap di bawah 1 piksel; region dalam piksel yang sama tidak perlu
        // diterapkan ulang (SetWindowRgn memaksa DWM menyusun ulang jendela).
        let key = RegionKey {
            points: points.iter().map(|p| (p.x, p.y)).collect(),
            strip,
        };
        if self.region_key.as_ref() == Some(&key) {
            return;
        }
        self.region_key = Some(key);
        // SAFETY: region diserahkan ke sistem setelah SetWindowRgn; region bantu dihapus sendiri.
        unsafe {
            let region = if points.len() >= 3 {
                CreatePolygonRgn(&points, WINDING)
            } else {
                CreateRectRgn(0, 0, 0, 0)
            };
            if let Some((left, right, height)) = strip {
                let strip = CreateRectRgn(left, 0, right, height);
                CombineRgn(Some(region), Some(region), Some(strip), RGN_OR);
                let _ = DeleteObject(strip.into());
            }
            // Berhasil: region milik sistem. Gagal (0): region tetap milik kita dan harus dibebaskan.
            if SetWindowRgn(self.hwnd, Some(region), false) == 0 {
                let _ = DeleteObject(region.into());
            }
        }
    }

    fn point(&self, lparam: LPARAM) -> (f32, f32) {
        let scale = self.scale();
        let x = (lparam.0 & 0xFFFF) as i16 as f32;
        let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
        (x / scale, y / scale)
    }

    fn mouse_move(&mut self, lparam: LPARAM) {
        if !self.tracking_mouse {
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            // SAFETY: struct lengkap.
            self.tracking_mouse = unsafe { TrackMouseEvent(&mut track) }.is_ok();
            if !self.machine.hover {
                self.send(Event::Enter);
            }
        }
        let (x, y) = self.point(lparam);
        match self.drag {
            Some(Drag::Volume) => self.seek_volume(x),
            Some(Drag::Seek(_)) => {
                if let Some(ms) = self.seek_ms(x) {
                    self.drag = Some(Drag::Seek(ms));
                    self.paint();
                }
            }
            Some(Drag::Shelf(idx, sx, sy)) => {
                if (x - sx).hypot(y - sy) >= 6.0 {
                    self.drag = None;
                    // SAFETY: lepas capture sebelum DoDragDrop (COPY/LINK saja).
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    if let Some(path) = self.shelf.items.get(idx).map(|it| it.path.clone()) {
                        shelf::drag_out(&path);
                    }
                    self.send(Event::DragEnd);
                }
            }
            None if self.mode == Mode::Open => {
                let hovered = self.hit_at(x, y);
                let hot = hovered == Some(Hit::Seek);
                if hovered != self.hover_hit || hot != self.seek_hover {
                    self.hover_hit = hovered;
                    self.seek_hover = hot;
                    self.paint();
                }
            }
            None => {}
        }
    }

    /// Klik pada jam notch saat tertutup (Idle: seluruh lebar isi; Media: di antara sampul dan equalizer).
    fn on_closed_clock(&self, x: f32) -> bool {
        if self.bar_clock.is_none() || !matches!(self.mode, Mode::Idle | Mode::Media) {
            return false;
        }
        let priv_on = self.effective_privacy() != Privacy::None;
        let a = self
            .sizes
            .area_with_privacy(self.mode, priv_on, self.bar, self.cx());
        let cw = (a.w - if priv_on { 16.0 } else { 0.0 }).max(0.0);
        let (l, r) = match self.mode {
            Mode::Media => draw::clock_span(a.x, cw),
            _ => (a.x, a.x + cw),
        };
        x >= l && x < r
    }

    fn hit_at(&self, x: f32, y: f32) -> Option<Hit> {
        self.hits
            .iter()
            .find(|(hit, r)| {
                let pad = if *hit == Hit::Slider { 7.0 } else { 0.0 };
                x >= r.left && x < r.right && y >= r.top - pad && y < r.bottom + pad
            })
            .map(|h| h.0)
    }

    fn click(&mut self, lparam: LPARAM) {
        if self.mode != Mode::Open {
            let (x, _) = self.point(lparam);
            if self.on_closed_clock(x) {
                self.send(Event::OutsideClick);
                post(self.owner, WM_OPEN_NC, 0);
                return;
            }
            return self.send(Event::Click { empty: true });
        }
        let (x, y) = self.point(lparam);
        let command = match self.hit_at(x, y) {
            Some(Hit::Clock) => {
                self.send(Event::OutsideClick);
                post(self.owner, WM_OPEN_NC, 0);
                return;
            }
            Some(Hit::Tab(tab)) => {
                if self.tab_enabled(tab) && self.tab != tab {
                    self.tab = tab;
                    self.hover_hit = None;
                    self.seek_hover = false;
                    // Ukuran panel bisa berbeda per tab (Calendar lebih tinggi).
                    self.refresh();
                    self.paint();
                }
                return self.send(Event::Click { empty: false });
            }
            Some(Hit::Gear) => {
                self.send(Event::OutsideClick);
                post(self.owner, WM_OPEN_SETTINGS, 0);
                return;
            }
            Some(Hit::Clear) => {
                match self.tab {
                    Tab::Clipboard => self.clipboard.clear(),
                    Tab::Shelf => self.shelf.clear(),
                    _ => {}
                }
                self.paint();
                return self.send(Event::Click { empty: false });
            }
            Some(Hit::CalPrev) => {
                self.calendar_step(-1);
                self.paint();
                return self.send(Event::Click { empty: false });
            }
            Some(Hit::CalNext) => {
                self.calendar_step(1);
                self.paint();
                return self.send(Event::Click { empty: false });
            }
            Some(Hit::CalToday) => {
                self.calendar.go_today();
                self.load_calendar_labels();
                self.paint();
                return self.send(Event::Click { empty: false });
            }
            Some(Hit::CalGrid) | Some(Hit::LyricCol) => {
                return self.send(Event::Click { empty: false })
            }
            Some(Hit::LyricLine(idx)) => {
                // Klik baris lirik = lompat ke waktunya (hanya bila sumber mendukung seek).
                let ms = self.lyric_lines.get(idx).map(|l| l.time_ms);
                if let (Some(ms), true) = (ms, self.track().is_some_and(|t| t.can_seek)) {
                    self.seek_to(ms);
                    self.paint();
                }
                return self.send(Event::Click { empty: false });
            }
            Some(Hit::TimerPreset(mins)) => {
                self.countdown.start(mins, now());
                self.send(Event::Timer(true));
                self.schedule();
                self.paint();
                return self.send(Event::Click { empty: false });
            }
            Some(Hit::TimerSub) => {
                self.countdown.sub_minute(now());
                self.paint();
                return self.send(Event::Click { empty: false });
            }
            Some(Hit::TimerToggle) => {
                self.countdown.toggle_pause(now());
                self.send(Event::Timer(self.countdown.is_running()));
                self.schedule();
                self.paint();
                return self.send(Event::Click { empty: false });
            }
            Some(Hit::TimerStop) => {
                self.countdown.stop();
                self.send(Event::Timer(false));
                self.schedule();
                self.paint();
                return self.send(Event::Click { empty: false });
            }
            Some(Hit::TimerAdd) => {
                self.countdown.add_minute(now());
                self.paint();
                return self.send(Event::Click { empty: false });
            }
            Some(Hit::ClipRow(idx)) => {
                if self.clipboard.copy(idx, self.hwnd, now()) {
                    // SAFETY: timer pada jendela sendiri.
                    unsafe {
                        SetTimer(Some(self.hwnd), TIMER_FLASH, FLASH_MS as u32, None);
                    }
                    self.paint();
                }
                return self.send(Event::Click { empty: false });
            }
            Some(Hit::ShelfItem(idx)) => {
                // SAFETY: capture dilepas saat tombol dilepas atau saat drag_out dimulai.
                unsafe {
                    SetCapture(self.hwnd);
                }
                self.drag = Some(Drag::Shelf(idx, x, y));
                self.send(Event::DragStart);
                return;
            }
            Some(Hit::Lyrics) => {
                self.switch_lyrics();
                return;
            }
            Some(Hit::Shuffle) => Command::ToggleShuffle,
            Some(Hit::Previous) => {
                self.settle.clear();
                Command::Previous
            }
            Some(Hit::PlayPause) => Command::SetPlaying(self.begin_play_pause()),
            Some(Hit::Next) => {
                self.settle.clear();
                Command::Next
            }
            Some(Hit::Repeat) => Command::CycleRepeat,
            Some(Hit::Output) => {
                self.send(Event::OutsideClick);
                post(self.owner, WM_OPEN_SOUND, 0);
                return;
            }
            Some(Hit::Seek) => {
                if let Some(ms) = self.seek_ms(x) {
                    // SAFETY: capture dilepas saat tombol dilepas.
                    unsafe {
                        SetCapture(self.hwnd);
                    }
                    self.drag = Some(Drag::Seek(ms));
                    self.send(Event::DragStart);
                    self.paint();
                }
                return;
            }
            Some(Hit::Slider) => {
                // SAFETY: capture dilepas saat tombol dilepas.
                unsafe {
                    SetCapture(self.hwnd);
                }
                self.drag = Some(Drag::Volume);
                self.send(Event::DragStart);
                return self.seek_volume(x);
            }
            None => return self.send(Event::Click { empty: true }),
        };
        if let Some(media) = &self.media {
            media.command(command);
        }
        self.send(Event::Click { empty: false });
    }

    /// Putar/jeda dari tampilan sekarang: tampilan langsung berubah (optimistis) dan jendela
    /// penyelesaian dibuka. Mengembalikan keadaan yang diminta.
    fn begin_play_pause(&mut self) -> bool {
        let want = !self.track.as_ref().is_some_and(|t| t.playing);
        if let Some(t) = self.track.as_mut() {
            // Titik interpolasi dipindah ke sekarang agar posisi tidak melompat saat status berubah.
            t.position_ms = t.position_at(now());
            t.updated_ms = now();
            t.playing = want;
            self.settle.play(want, &t.title, now());
        }
        want
    }

    fn release(&mut self) {
        if !self.machine.dragging {
            return;
        }
        match self.drag.take() {
            Some(Drag::Seek(ms)) => self.seek_to(ms),
            Some(Drag::Shelf(idx, _, _)) => {
                // Klik tanpa menyeret: buka file (tidak memindah/mengubah file).
                if let Some(path) = self.shelf.items.get(idx).map(|it| it.path.clone()) {
                    system::open(&path.display().to_string(), None);
                }
            }
            _ => {}
        }
        self.drag = None;
        // SAFETY: melepas capture milik sendiri.
        unsafe {
            let _ = ReleaseCapture();
        }
        self.send(Event::DragEnd);
        if !self.cursor_inside() {
            self.tracking_mouse = false;
            self.hover_hit = None;
            self.seek_hover = false;
            self.send(Event::Leave);
        }
    }

    fn seek_ms(&self, x: f32) -> Option<u64> {
        let dur = self.track()?.duration_ms;
        if dur == 0 {
            return None;
        }
        let (_, bar) = self.hits.iter().find(|h| h.0 == Hit::Seek)?;
        let ratio = ((x - bar.left) / (bar.right - bar.left).max(1.0)).clamp(0.0, 1.0);
        Some((ratio * dur as f32).round() as u64)
    }

    fn cursor_inside(&self) -> bool {
        let mut at = POINT::default();
        // SAFETY: struct keluaran.
        unsafe { GetCursorPos(&mut at).is_ok() && WindowFromPoint(at) == self.hwnd }
    }

    fn seek_volume(&mut self, x: f32) {
        let Some((_, bar)) = self.hits.iter().find(|h| h.0 == Hit::Slider) else {
            return;
        };
        if let Some(volume) = &self.volume {
            volume.set((x - bar.left) / (bar.right - bar.left));
        }
    }

    fn timer(&mut self, id: usize) {
        match id {
            TIMER_EQUALIZER => self.equalize(),
            TIMER_HELLO => self.finish_hello(),
            TIMER_OUTSIDE => self.poll_outside(),
            TIMER_CLOCK => {
                self.tick_clock();
                self.paint();
            }
            TIMER_CALENDAR => self.tick_calendar(),
            TIMER_MEDIA => self.media_changed(),
            TIMER_CAPS => {
                // SAFETY: timer pada jendela sendiri; GetKeyState tanpa prasyarat.
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), TIMER_CAPS);
                    self.caps_on = (GetKeyState(VK_CAPITAL.0 as i32) & 1) != 0;
                }
                if self.settings.caps_lock {
                    self.send(Event::CapsLock);
                }
                self.paint();
            }
            TIMER_COUNTDOWN => {
                let t = now();
                if self.countdown.tick(t) {
                    timer::chime();
                    self.notice = Notice {
                        title: "Timer done".into(),
                        body: "Your countdown has finished.".into(),
                        app: "Timer".into(),
                        icon: None,
                    };
                    self.send(Event::Timer(false));
                    self.send(Event::NoticeFor(6000));
                    self.schedule();
                }
                if self.mode == Mode::Timer || (self.mode == Mode::Open && self.tab == Tab::Timer) {
                    self.paint();
                }
            }
            TIMER_SYSMON => {
                if self.mode == Mode::Open && self.tab == Tab::System {
                    self.sysmon.sample(now());
                    self.paint();
                } else {
                    self.schedule();
                }
            }
            TIMER_FLASH => {
                // SAFETY: timer pada jendela sendiri.
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), TIMER_FLASH);
                }
                if self.clipboard.expire_flash(now()) {
                    self.paint();
                }
            }
            _ => {
                if let Some(&t) = MachineTimer::ALL.get(id.wrapping_sub(TIMER_MACHINE)) {
                    // SAFETY: timer sekali pakai.
                    unsafe {
                        let _ = KillTimer(Some(self.hwnd), id);
                    }
                    self.send(Event::Elapsed(t));
                }
            }
        }
    }

    fn message(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        if msg == frame::message() {
            if self.animating {
                self.frame();
            }
            return Some(LRESULT(0));
        }
        match msg {
            WM_LAYOUT | WM_DPICHANGED => self.layout(),
            WM_TIMER => self.timer(wparam.0),
            WM_MEDIA => {
                self.media_changed();
                self.sync_lyrics(now());
                self.sync_split();
                self.paint();
            }
            WM_VOLUME => {
                if self.settings.volume {
                    self.send(Event::Volume);
                }
                self.paint();
            }
            WM_AUDIO_DEVICE => self.paint(),
            WM_BATTERY => {
                let now = battery::read();
                let alert = state::battery_alert(self.battery, now);
                self.battery = now;
                if alert && self.settings.battery {
                    self.send(Event::Battery);
                }
                self.paint();
            }
            WM_BRIGHTNESS => {
                self.brightness = (wparam.0.min(100) as f32) / 100.0;
                if self.settings.brightness {
                    self.send(Event::Brightness);
                }
                self.paint();
            }
            WM_PRIVACY => {
                self.privacy = Privacy::decode(wparam.0);
                self.refresh();
                self.paint();
            }
            WM_INPUT => {
                if self.settings.caps_lock && is_caps_keydown(lparam) {
                    // Tunggu 15 ms supaya status toggle Caps Lock di Windows sudah diperbarui.
                    // SAFETY: timer pada jendela sendiri.
                    unsafe {
                        SetTimer(Some(self.hwnd), TIMER_CAPS, 15, None);
                    }
                }
            }
            WM_CLIPBOARDUPDATE => {
                let self_copy = self.clipboard.ignore_next;
                if self.settings.clipboard {
                    // Riwayat aktif: baca setiap perubahan (menghormati format pengecualian).
                    self.clipboard.capture(self.hwnd);
                } else {
                    self.clipboard.ignore_next = false;
                }
                // HUD "Copied" tetap jalan saat clipboard=false tanpa pernah membuka clipboard.
                let t = now();
                if !self_copy && self.settings.copied && state::copied_allowed(self.last_copied, t)
                {
                    self.last_copied = Some(t);
                    self.send(Event::Copied);
                }
                self.paint();
            }
            WM_DROPFILES => {
                if self.settings.shelf {
                    let added = self.shelf.accept_drop(HDROP(wparam.0 as *mut _));
                    if added > 0 {
                        self.tab = Tab::Shelf;
                        if self.mode != Mode::Open {
                            self.send(Event::Click { empty: true });
                        }
                        self.refresh();
                        self.paint();
                    }
                }
            }
            WM_MOUSEWHEEL => {
                if self.mode == Mode::Open && self.tab == Tab::Calendar {
                    // Roda ke atas = bulan sebelumnya.
                    let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as isize;
                    let notches = (delta / 120) as i32;
                    if notches != 0 {
                        self.calendar_step(-notches);
                        self.paint();
                    }
                } else if self.mode == Mode::Open && self.tab == Tab::Clipboard {
                    let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as isize;
                    let notches = delta / 120;
                    if notches != 0 {
                        self.clipboard.scroll_by(-notches);
                        self.paint();
                    }
                }
            }
            WM_NOTICE => {
                if !self.focus_active {
                    if let Some(n) = self
                        .notices
                        .as_ref()
                        .and_then(|n| Some(n.latest.lock().ok()?.clone()))
                    {
                        self.notice = n;
                        self.send(Event::Notice);
                        self.paint();
                    }
                }
            }
            WM_FOCUS => {
                self.focus_active = wparam.0 != 0;
            }
            WM_HELLO => self.start_hello(wparam.0 as u32, lparam.0 != 0),
            WM_LYRICS_READY => {
                // Hasil lagu lain (sudah berganti) diabaikan; entri lagu ini mengakhiri "mencari".
                if let Some((lines, online)) = lyrics::entry(&self.lyric_key) {
                    self.lyric_lines = lines;
                    self.lyric_load = lyrics::Load::Done { online };
                }
                self.sync_lyrics(now());
                self.sync_split();
                self.paint();
            }
            WM_FULLSCREEN => self.send(Event::Fullscreen(wparam.0 != 0)),
            WM_PAUSED => {
                // Terkunci/layar mati: timer dijeda di schedule(); saat lanjut gambar ulang penuh sekali.
                self.schedule();
                if wparam.0 == 0 {
                    self.paint();
                }
            }
            WM_MOUSEMOVE => self.mouse_move(lparam),
            WM_MOUSELEAVE => {
                self.tracking_mouse = false;
                if self.seek_hover || self.hover_hit.is_some() {
                    self.seek_hover = false;
                    self.hover_hit = None;
                    self.paint();
                }
                // Saat menggeser slider kursor boleh keluar; Leave dikirim waktu tombol dilepas.
                if !self.machine.dragging {
                    self.send(Event::Leave);
                }
            }
            WM_LBUTTONDOWN => self.click(lparam),
            WM_LBUTTONUP => self.release(),
            WM_RBUTTONDOWN => {}
            WM_RBUTTONUP => {
                if self.mode == Mode::Open && self.tab == Tab::Shelf {
                    let (x, y) = self.point(lparam);
                    if let Some(Hit::ShelfItem(idx)) = self.hit_at(x, y) {
                        self.shelf.remove(idx);
                        self.paint();
                        return Some(LRESULT(0));
                    }
                }
                self.send(Event::RightClick);
            }
            WM_MOUSEACTIVATE => return Some(LRESULT(MA_NOACTIVATE as isize)),
            WM_PAINT => {
                // SAFETY: isi sudah dipegang compositor.
                unsafe {
                    let _ = ValidateRect(Some(self.hwnd), None);
                }
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

/// True bila pesan WM_INPUT adalah penekanan tombol Caps Lock (bukan lepas).
fn is_caps_keydown(lparam: LPARAM) -> bool {
    let mut raw = RAWINPUT::default();
    let mut size = size_of::<RAWINPUT>() as u32;
    // SAFETY: buffer RAWINPUT lokal dengan ukuran yang benar.
    let read = unsafe {
        GetRawInputData(
            HRAWINPUT(lparam.0 as *mut _),
            RID_INPUT,
            Some(&mut raw as *mut RAWINPUT as *mut _),
            &mut size,
            size_of::<RAWINPUTHEADER>() as u32,
        )
    };
    if read == u32::MAX || raw.header.dwType != RIM_TYPEKEYBOARD.0 {
        return false;
    }
    // SAFETY: dwType sudah diperiksa == RIM_TYPEKEYBOARD.
    let kb = unsafe { raw.data.keyboard };
    const RI_KEY_BREAK: u16 = 1;
    kb.VKey == VK_CAPITAL.0 && (kb.Flags & RI_KEY_BREAK) == 0
}

fn buttons_down() -> bool {
    // SAFETY: tanpa prasyarat.
    unsafe {
        GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 || GetAsyncKeyState(VK_RBUTTON.0 as i32) < 0
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == frame::message() {
        // Sebelum borrow: frame berikutnya boleh dikirim walau pesan ini tidak tertangani.
        frame::ack(hwnd);
    }
    if msg == WM_WINDOWPOSCHANGED {
        // SAFETY: lparam pesan ini selalu menunjuk WINDOWPOS.
        let pos = &*(lparam.0 as *const WINDOWPOS);
        if !pos.flags.contains(SWP_NOZORDER) {
            // Pill sendiri dipindah urutannya (jendela sistem/overlay): pastikan masih di atas bar.
            let bar = PILL.with(|slot| {
                slot.try_borrow()
                    .ok()
                    .and_then(|p| p.as_ref().map(|p| p.owner))
            });
            if let Some(bar) = bar {
                ensure_above(hwnd, bar);
            }
        }
    }
    // Pesan yang datang bersarang (dari SetWindowPos, ReleaseCapture, dll.) diteruskan ke bawaan.
    let handled = PILL.with(|slot| {
        let mut slot = slot.try_borrow_mut().ok()?;
        match msg {
            WM_DESTROY => {
                frame::stop(hwnd);
                if let Some(p) = slot.as_mut() {
                    if p.clipboard_on {
                        // SAFETY: hwnd milik kita.
                        unsafe {
                            let _ = RemoveClipboardFormatListener(p.hwnd);
                        }
                        p.clipboard_on = false;
                    }
                    if p.raw_input_on {
                        let rid = RAWINPUTDEVICE {
                            usUsagePage: 0x01,
                            usUsage: 0x06,
                            dwFlags: RIDEV_REMOVE,
                            hwndTarget: HWND::default(),
                        };
                        // SAFETY: melepas pendaftaran raw input sendiri.
                        unsafe {
                            let _ =
                                RegisterRawInputDevices(&[rid], size_of::<RAWINPUTDEVICE>() as u32);
                        }
                        p.raw_input_on = false;
                    }
                }
                *slot = None;
                None
            }
            _ => slot.as_mut()?.message(msg, wparam, lparam),
        }
    });
    handled.unwrap_or_else(|| DefWindowProcW(hwnd, msg, wparam, lparam))
}

#[cfg(test)]
mod z_tests {
    #[test]
    fn region_key_equal_for_same_pixels_and_differs_on_any_change() {
        let a = RegionKey {
            points: vec![(0, 0), (10, 0), (10, 5)],
            strip: Some((0, 10, 1)),
        };
        assert_eq!(a, a.clone());
        let mut b = a.clone();
        b.points[2] = (10, 6);
        assert_ne!(a, b);
        let c = RegionKey {
            strip: None,
            ..a.clone()
        };
        assert_ne!(a, c);
    }

    use super::{sits_above, RegionKey};
    use windows::Win32::Foundation::HWND;

    fn h(n: usize) -> HWND {
        HWND(n as *mut _)
    }

    #[test]
    fn pill_above_bar_is_detected() {
        // Urutan naik dari bar: menu (3), pill (2).
        assert!(sits_above([h(3), h(2)], h(2)));
    }

    #[test]
    fn raise_only_when_bar_is_topmost_and_pill_is_below() {
        use super::should_raise;
        assert!(should_raise(true, false));
        assert!(!should_raise(true, true));
        // Bar turun (fullscreen) atau disembunyikan: pill tidak dilawan.
        assert!(!should_raise(false, false));
    }

    #[test]
    fn pill_below_bar_is_detected() {
        // Di atas bar hanya menu; pill tidak ada, jadi ada di bawah bar dan harus dinaikkan.
        assert!(!sits_above([h(3)], h(2)));
        assert!(!sits_above(std::iter::empty(), h(2)));
    }
}
