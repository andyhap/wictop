//! Pill ala Dynamic Island: jendela sendiri (dimiliki bar, jadi selalu di atasnya), animasi pegas
//! antarkeadaan dalam satu gaya (notch / pulau / notification), dan input. Logika keadaan ada di `state`, geometri di `shape`; di sini hanya Win32.
//! Timer hanya hidup selama ada yang bergerak atau terlihat berubah; diam berarti nol kerja.

mod draw;
mod media;
mod notices;
mod shape;
pub(crate) mod spring;
mod state;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::Ordering;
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
use windows::Win32::UI::WindowsAndMessaging::*;

use self::draw::{Cache, Fonts, Hit, Layer, Scene};
use self::media::{Command, Media, Track};
use self::notices::{Notice, Notices};
use self::shape::{Bar, Morph, Shape, Sizes};
use self::state::{Effect, Event, Fade, Machine, MediaHold, Mode, Timer, EQ_REST};
use crate::bar::privacy::Privacy;
use crate::bar::{battery, clock};
use crate::config::{self, Config, Rgb};
use crate::render::{Canvas, Gpu};
use crate::system::audio::Volume;

/// Pesan dari pill ke bar: buka panel Suara (dari tombol output di pemutar musik).
pub const WM_OPEN_SOUND: u32 = WM_APP + 46;

const WM_MEDIA: u32 = WM_APP + 10;
const WM_VOLUME: u32 = WM_APP + 11;
const WM_AUDIO_DEVICE: u32 = WM_APP + 12;
const WM_NOTICE: u32 = WM_APP + 13;
const WM_LAYOUT: u32 = WM_APP + 14;
const WM_FULLSCREEN: u32 = WM_APP + 15;
const WM_BATTERY: u32 = WM_APP + 16;
const WM_BRIGHTNESS: u32 = WM_APP + 17;
const WM_PRIVACY: u32 = WM_APP + 18;

const TIMER_FRAME: usize = 1;
const TIMER_EQUALIZER: usize = 2;
/// Klik di luar panel: cek tombol mouse dan jendela di bawah kursor, hanya selama panel terbuka.
const TIMER_OUTSIDE: usize = 3;
const TIMER_CLOCK: usize = 4;
const TIMER_MEDIA: usize = 5;
/// Cek status Caps Lock 15 ms setelah tombol ditekan (tunggu toggle Windows).
const TIMER_CAPS: usize = 6;
/// Timer milik `state::Machine` mulai dari id ini.
const TIMER_MACHINE: usize = 10;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Drag {
    Volume,
    Seek(u64),
}

const FRAME_MS: u32 = 15;
const EQUALIZER_MS: u32 = 33;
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
    notice: Notice,
    clock: (String, String),

    hits: Vec<(Hit, D2D_RECT_F)>,
    drag: Option<Drag>,
    seek_hover: bool,
    animating: bool,
    last_frame: u64,
    tracking_mouse: bool,
    outside_running: bool,
    buttons_down: bool,
}

thread_local! {
    static PILL: RefCell<Option<Pill>> = const { RefCell::new(None) };
}

fn now() -> u64 {
    // SAFETY: tanpa prasyarat.
    unsafe { GetTickCount64() }
}

/// "Tampilkan animasi di Windows" dimatikan?
fn reduced_motion() -> bool {
    let mut on: i32 = 1;
    // SAFETY: SPI_GETCLIENTAREAANIMATION menulis satu BOOL.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut on as *mut i32 as *mut _),
            Default::default(),
        )
    };
    read.is_ok() && on == 0
}

/// Membuat jendela pill di atas bar `owner` (bukan owner Win32; urutannya diatur `raise`). Dipanggil sekali dari thread UI (COM sudah siap).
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
            None, // tanpa owner: Windows memindahkan pasangan owned dengan urutan tak menentu
            None,
            Some(instance),
            None,
        )?;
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
            notice: Notice::default(),
            clock: (String::new(), String::new()),
            hits: Vec::new(),
            drag: None,
            seek_hover: false,
            animating: false,
            last_frame: 0,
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

pub fn fullscreen(pill: HWND, on: bool) {
    post(pill, WM_FULLSCREEN, on as usize);
}

/// Samakan urutan tumpukan pill dengan bar, dipanggil setiap bar pindah urutan: di atas bar,
/// atau turun bersamanya (aplikasi fullscreen).
pub fn follow(pill: HWND, topmost: bool) {
    if pill.is_invalid() {
        return;
    }
    // SAFETY: hwnd milik kita; hanya urutan tumpukan yang diubah.
    unsafe {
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

/// Jendela pill tidak ikut hancur sendiri bersama bar.
pub fn destroy(pill: HWND) {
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
            p.sizes = Sizes::new(&config.pill);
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
            n.active
                .store(on.enabled && on.notifications, Ordering::Relaxed);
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
            let id =
                |t: Timer| TIMER_MACHINE + Timer::ALL.iter().position(|x| *x == t).unwrap_or(0);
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
        let want_clip = self.settings.enabled && self.settings.copied;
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
        let priv_on = self.effective_privacy() != Privacy::None;
        let target = self
            .sizes
            .target_with_privacy(next, self.machine.hover, priv_on, self.bar);
        if next != self.mode {
            let reduced = reduced_motion();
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
        let equalize = self.playing()
            && (self.mode == Mode::Media || (self.mode == Mode::Open && self.track().is_some()));
        let outside = self.mode == Mode::Open;
        let clock = self.mode == Mode::Open && self.track().is_none();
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
        }
    }

    fn animate(&mut self) {
        if !self.animating {
            self.animating = true;
            self.last_frame = now();
            // SAFETY: timer pada jendela sendiri.
            unsafe {
                SetTimer(Some(self.hwnd), TIMER_FRAME, FRAME_MS, None);
            }
        }
    }

    fn frame(&mut self) {
        let t = now();
        let dt = (t - self.last_frame).clamp(1, 50) as f32;
        self.last_frame = t;
        let moving = self.morph.step(dt, self.motion);
        if !moving && self.fade.done(t) {
            self.animating = false;
            // SAFETY: timer pada jendela sendiri.
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_FRAME);
            }
        }
        self.paint();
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
            .and_then(|m| m.track.lock().ok()?.clone());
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

    fn equalize(&mut self) {
        let t = now();
        let dt = t.saturating_sub(self.last_equalize) as f32;
        self.last_equalize = t;
        let peak = self.volume.as_ref().map_or(0.0, |v| v.peak());
        state::equalize(&mut self.bars, &mut self.level, peak, t as f32 / 1000.0, dt);
        if !self.animating {
            self.paint();
        }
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
        let t = now();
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
        let position_ms = match self.drag {
            Some(Drag::Seek(ms)) => ms,
            _ => track.map_or(0, |tr| tr.position_at(t)),
        };
        let seek_hot = self.seek_hover || matches!(self.drag, Some(Drag::Seek(_)));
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
        // SAFETY: region diserahkan ke sistem setelah SetWindowRgn; region bantu dihapus sendiri.
        unsafe {
            let region = if points.len() >= 3 {
                CreatePolygonRgn(&points, WINDING)
            } else {
                CreateRectRgn(0, 0, 0, 0)
            };
            // Ujung telinga di baris piksel teratas lebih tipis dari setengah piksel, jadi tidak
            // masuk poligon; tanpa strip ini tepi halusnya terpotong.
            if points.len() >= 3 && shape.top <= 0.01 {
                let o = grown.resolve(self.cx());
                let strip = CreateRectRgn(px(o.left), 0, px(o.right), px(1.0).max(1));
                CombineRgn(Some(region), Some(region), Some(strip), RGN_OR);
                let _ = DeleteObject(strip.into());
            }
            SetWindowRgn(self.hwnd, Some(region), false);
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
            None if self.mode == Mode::Open => {
                let hot = self.hits.iter().any(|(h, r)| {
                    *h == Hit::Seek && x >= r.left && x < r.right && y >= r.top && y < r.bottom
                });
                if hot != self.seek_hover {
                    self.seek_hover = hot;
                    self.paint();
                }
            }
            None => {}
        }
    }

    fn click(&mut self, lparam: LPARAM) {
        if self.mode != Mode::Open {
            return self.send(Event::Click { empty: true });
        }
        let (x, y) = self.point(lparam);
        // Slider dibuat lebih mudah dikenai daripada tingginya yang 6 px.
        let hit = self.hits.iter().find(|(hit, r)| {
            let pad = if *hit == Hit::Slider { 7.0 } else { 0.0 };
            x >= r.left && x < r.right && y >= r.top - pad && y < r.bottom + pad
        });
        let command = match hit.map(|h| h.0) {
            Some(Hit::Shuffle) => Command::ToggleShuffle,
            Some(Hit::Previous) => Command::Previous,
            Some(Hit::PlayPause) => Command::PlayPause,
            Some(Hit::Next) => Command::Next,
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

    fn release(&mut self) {
        if !self.machine.dragging {
            return;
        }
        if let Some(Drag::Seek(ms)) = self.drag.take() {
            if let Some(t) = self.track.as_mut() {
                t.position_ms = ms;
                t.updated_ms = now();
            }
            if let Some(media) = &self.media {
                media.command(Command::Seek(ms));
            }
        }
        self.drag = None;
        // SAFETY: melepas capture milik sendiri.
        unsafe {
            let _ = ReleaseCapture();
        }
        self.send(Event::DragEnd);
        if !self.cursor_inside() {
            self.tracking_mouse = false;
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
            TIMER_FRAME => self.frame(),
            TIMER_EQUALIZER => self.equalize(),
            TIMER_OUTSIDE => self.poll_outside(),
            TIMER_CLOCK => {
                self.tick_clock();
                self.paint();
            }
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
            _ => {
                if let Some(&t) = Timer::ALL.get(id.wrapping_sub(TIMER_MACHINE)) {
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
        match msg {
            WM_LAYOUT | WM_DPICHANGED => self.layout(),
            WM_TIMER => self.timer(wparam.0),
            WM_MEDIA => {
                self.media_changed();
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
                // Jangan pernah membuka atau membaca isi clipboard; hanya cek jeda burst 700 ms.
                let t = now();
                if self.settings.copied && state::copied_allowed(self.last_copied, t) {
                    self.last_copied = Some(t);
                    self.send(Event::Copied);
                    self.paint();
                }
            }
            WM_NOTICE => {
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
            WM_FULLSCREEN => self.send(Event::Fullscreen(wparam.0 != 0)),
            WM_MOUSEMOVE => self.mouse_move(lparam),
            WM_MOUSELEAVE => {
                self.tracking_mouse = false;
                if self.seek_hover {
                    self.seek_hover = false;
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
            WM_RBUTTONUP => self.send(Event::RightClick),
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
    // Pesan yang datang bersarang (dari SetWindowPos, ReleaseCapture, dll.) diteruskan ke bawaan.
    let handled = PILL.with(|slot| {
        let mut slot = slot.try_borrow_mut().ok()?;
        match msg {
            WM_DESTROY => {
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
