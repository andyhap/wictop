//! Pill (notch/island): its own window (not Win32-owned by the bar, kept above it), spring animation
//! between states within one look (notch / island / notification), and input. State logic lives in `state`,
//! geometry in `shape`; only Win32 here.
//! Timers live only while something moves or visibly changes; idle means zero work.

mod calendar;
mod clipboard;
mod draw;
mod icons;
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

/// Pill to bar: the active lyric line changed.
pub const WM_LYRICS_CHANGED: u32 = WM_APP + 47;
/// Pill to bar: open the Settings window (from the gear button in the pill header).
pub const WM_OPEN_SETTINGS: u32 = WM_APP + 48;
/// Pill -> bar: the notch clock was clicked, open the Notification Center.
pub const WM_OPEN_NC: u32 = WM_APP + 49;

/// Pill -> bar: the "hello" greeting finished, the bar may appear.
pub const WM_HELLO_DONE: u32 = WM_APP + 60;
/// Bar -> pill: start the greeting (wparam = duration in ms, lparam = 1 when animations are off).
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
const TIMER_HELLO: usize = 60;
/// Click outside the panel: checks the mouse button and the window under the cursor, only while open.
const TIMER_OUTSIDE: usize = 3;
const TIMER_CLOCK: usize = 4;
const TIMER_MEDIA: usize = 5;
/// Checks Caps Lock state 15 ms after the key press (waits for Windows to toggle).
const TIMER_CAPS: usize = 6;
/// Timer countdown tick (250 ms, only while running).
const TIMER_COUNTDOWN: usize = 7;
/// CPU/RAM/network sample (1 s, only while the System tab is open).
const TIMER_SYSMON: usize = 8;
/// End of the "Copied" flash on a Clipboard row (1.2 s).
const TIMER_FLASH: usize = 9;
/// Day change on the Calendar tab: once, just past midnight (only while the tab is visible).
const TIMER_CALENDAR: usize = 40;
/// `state::Machine` timers start at this id.
const TIMER_MACHINE: usize = 10;

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    Volume,
    Seek(u64),
    Shelf(usize, f32, f32),
}

const EQUALIZER_MS: u32 = 33;
/// Lyric scroll spring: period (seconds) and damping ratio (1 = critical, arrives without overshoot).
const LYRIC_SCROLL_PERIOD: f32 = 0.34;
const LYRIC_SCROLL_DAMPING: f32 = 1.0;

/// Window region shape in pixels (polygon + top edge strip); unchanged means no SetWindowRgn needed.
#[derive(Clone, Debug, PartialEq, Eq)]
struct RegionKey {
    points: Vec<(i32, i32)>,
    strip: Option<(i32, i32, i32)>,
}
const OUTSIDE_MS: u32 = 50;

/// How other threads wake the pill.
#[derive(Clone, Copy)]
struct Notify(isize);

impl Notify {
    fn post(self, message: u32) {
        // SAFETY: PostMessageW is safe from any thread; a window that is gone just fails.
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
    /// Settle window after a user play/pause/seek command.
    settle: media::Settle,
    volume: Option<Rc<Volume>>,
    notices: Option<Notices>,

    machine: Machine,
    /// State being moved toward.
    mode: Mode,
    morph: Morph,
    target: Shape,
    motion: (f32, f32),
    fade: Fade,
    /// Bar position and window size (logical pixels).
    bar: Bar,
    window: (f32, f32),
    placed: bool,
    region: Option<Shape>,
    /// Pixel region last applied to the window.
    region_key: Option<RegionKey>,

    hold: MediaHold,
    /// Last known song; kept through the music hold period.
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
    /// The running first greeting (its resources are released when done).
    hello: Option<HelloRun>,
    clock: (String, String),
    /// Bar clock shown in the notch (None = the clock stays on the bar).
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
    /// Split lyrics column scroll position (line index at the column center), one spring.
    lyric_scroll: spring::Spring,
    /// The split view is drawing (to jump to the right position when it has just become active).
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

/// First greeting state: letters (built at start), start time and timeline.
struct HelloRun {
    script: hello::Script,
    start_ms: f64,
    timeline: hello::Timeline,
}

/// Starts the "hello" greeting on the pill (from the bar). The bar waits for `WM_HELLO_DONE`.
pub fn start_hello(pill: HWND, duration_ms: u32, reduced: bool) {
    if !pill.is_invalid() {
        // SAFETY: message without pointers.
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
    // SAFETY: no preconditions.
    unsafe { GetTickCount64() }
}

/// Creates the pill window above bar `owner` (not as Win32 owner: the pill must stay visible when the
/// bar is hidden). Called once from the UI thread (COM ready). Volume is shared with the bar, which
/// forwards its events through `volume_changed`.
pub fn create(owner: HWND, gpu: &Gpu, config: &Config, volume: Option<Rc<Volume>>) -> Result<HWND> {
    // SAFETY: ordinary class registration and window creation.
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
            None, // no owner: owned windows hide with the bar (SW_HIDE, auto_hide); ensure_above keeps order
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
        // SAFETY: message without pointers.
        unsafe {
            let _ = PostMessageW(Some(hwnd), message, WPARAM(value), LPARAM(0));
        }
    }
}

pub fn bar_moved(pill: HWND) {
    post(pill, WM_LAYOUT, 0);
}

/// Pauses (`true`) or resumes pill animation when the session is locked or the screen is off.
pub fn set_paused(pill: HWND, paused: bool) {
    post(pill, WM_PAUSED, paused as usize);
}

pub fn fullscreen(pill: HWND, on: bool) {
    post(pill, WM_FULLSCREEN, on as usize);
}

/// Aligns the pill's z-order with the bar, on every bar reorder: above the bar, or lowered with it
/// (fullscreen app).
pub fn follow(pill: HWND, topmost: bool) {
    thread_local! { static BUSY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
    if pill.is_invalid() || BUSY.replace(true) {
        return;
    }
    // SAFETY: our own hwnd; only reads and changes z-order.
    unsafe {
        // Already right: do not call SetWindowPos (each call fires WM_WINDOWPOSCHANGED on the pill and
        // bar, which may call `follow` again).
        let is_topmost = GetWindowLongW(pill, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
        // The bar (logical owner) from pill state; unreadable (borrowed) = assume not right yet.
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

/// Whether the pill is above `owner` in the z-order (no owner counts as yes).
fn above_owner(pill: HWND, owner: HWND) -> bool {
    if owner.is_invalid() {
        return true;
    }
    // SAFETY: only reads the z-order.
    let above = std::iter::successors(unsafe { GetWindow(owner, GW_HWNDPREV).ok() }, |&h| unsafe {
        GetWindow(h, GW_HWNDPREV).ok()
    });
    sits_above(above, pill)
}

/// Whether `pill` is among the windows above the bar. `above` = windows from just above the bar up to the
/// top (`GW_HWNDPREV` order). Pure, so it can be tested without a desktop.
pub fn sits_above(above: impl IntoIterator<Item = HWND>, pill: HWND) -> bool {
    above.into_iter().any(|h| h == pill)
}

/// Makes sure the pill is really above the bar. The bar's acrylic blurs everything below it, so if the
/// pill drops under it (z-order change with no z-order message reaching `follow`), the black notch
/// gets blurred into a wide dark halo around it.
pub fn ensure_above(pill: HWND, bar: HWND) {
    if pill.is_invalid() || bar.is_invalid() {
        return;
    }
    // SAFETY: only reads window style.
    let bar_topmost = unsafe { GetWindowLongW(bar, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 };
    if should_raise(bar_topmost, above_owner(pill, bar)) {
        follow_force(pill);
    }
}

/// Raise the pill only when the bar is in the topmost band (when the bar drops for fullscreen, the pill
/// drops too and must not fight it) and the pill is actually below the bar.
fn should_raise(bar_topmost: bool, pill_above_bar: bool) -> bool {
    bar_topmost && !pill_above_bar
}

/// Raises the pill without checking first (used after `above_owner` returned false).
fn follow_force(pill: HWND) {
    // SAFETY: our own hwnd.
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

/// The pill window is not destroyed along with the bar on its own.
pub fn destroy(pill: HWND) {
    PILL_HWND.store(0, std::sync::atomic::Ordering::Relaxed);
    if !pill.is_invalid() {
        // SAFETY: our own hwnd, on the same thread.
        let _ = unsafe { DestroyWindow(pill) };
    }
}

pub fn volume_changed(pill: HWND) {
    post(pill, WM_VOLUME, 0);
}

pub fn audio_device_changed(pill: HWND) {
    post(pill, WM_AUDIO_DEVICE, 0);
}

/// Power status changed (from the bar's WM_POWERBROADCAST).
pub fn battery_changed(pill: HWND) {
    post(pill, WM_BATTERY, 0);
}

/// Screen brightness changed (percent 0..=100, from the bar's WM_POWERBROADCAST).
pub fn brightness_changed(pill: HWND, percent: u8) {
    post(pill, WM_BRIGHTNESS, percent as usize);
}

/// Camera/microphone privacy status changed (from the bar).
pub fn privacy_changed(pill: HWND, privacy: Privacy) {
    post(pill, WM_PRIVACY, privacy.encode());
}

/// Focus / Do Not Disturb changed (from the bar). While active, pill notifications are muted.
pub fn set_focus_active(pill: HWND, active: bool) {
    post(pill, WM_FOCUS, active as usize);
}

/// Moves the bar clock into the notch (`Some(full text)`) or returns it to the bar (`None`).
/// The main bar calls this on every clock change; the pill repaints only when it differs.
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

/// Current active lyric line, for display on the bar.
pub fn current_lyric() -> String {
    PILL.with(|slot| {
        slot.try_borrow()
            .ok()
            .and_then(|s| s.as_ref().map(|p| p.last_bar_lyric.clone()))
            .unwrap_or_default()
    })
}

/// Toggles lyrics (from clicking the lyric line on the bar); same as the lyrics button in the notch player.
pub fn toggle_lyrics() {
    PILL.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            if let Some(p) = slot.as_mut() {
                p.switch_lyrics();
            }
        }
    });
}

/// Now playing summary for the Now Playing tile in the Control Center.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaSummary {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub tint: Option<Rgb>,
    /// The same art pixels (premultiplied BGRA, square) as the pill's; not decoded again.
    pub art: Option<std::sync::Arc<Vec<u8>>>,
}

/// Current media summary from the pill (same UI thread).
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

pub fn media_previous() {
    PILL.with(|slot| {
        if let Ok(slot) = slot.try_borrow() {
            if let Some(m) = slot.as_ref().and_then(|p| p.media.as_ref()) {
                m.command(Command::Previous);
            }
        }
    });
}

pub fn media_next() {
    PILL.with(|slot| {
        if let Ok(slot) = slot.try_borrow() {
            if let Some(m) = slot.as_ref().and_then(|p| p.media.as_ref()) {
                m.command(Command::Next);
            }
        }
    });
}

/// Middle of the bar that other items must not occupy: the widest closed pill/notch, hover included.
pub fn center_width(settings: &config::Pill) -> f32 {
    Sizes::new(settings).closed_width()
}

pub fn reconfigure(pill: HWND, config: &Config) {
    PILL.with_borrow_mut(|slot| {
        if let Some(p) = slot {
            if p.settings.style != config.pill.style {
                // Look change: jump to the new shape, no transition between looks.
                p.placed = false;
                p.fade = Fade::settled(p.mode);
            }
            p.settings = config.pill;
            p.privacy_enabled = config.items.privacy;
            // The config is the source of truth: lyrics button, Settings and config always agree.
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
        // SAFETY: live hwnd.
        unsafe { GetDpiForWindow(self.hwnd) }.max(96) as f32 / 96.0
    }

    fn cx(&self) -> f32 {
        self.window.0 / 2.0
    }

    /// Enables or disables data sources per the config, then places the window: top of the screen, centered
    /// on the bar, big enough for the largest state plus overshoot (not resized during animation).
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
        // SAFETY: owner and hwnd are ours; the output struct is complete.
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
        // SAFETY: our own hwnd.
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
            // First position: placed directly, no animation from the initial guess.
            self.placed = true;
            self.morph = Morph::at(self.target);
        }
        self.paint();
    }

    /// Sends an event to the state machine, runs the timers it asks for, then updates the shape.
    fn send(&mut self, event: Event) {
        for effect in self.machine.handle(event) {
            let id = |t: MachineTimer| {
                TIMER_MACHINE + MachineTimer::ALL.iter().position(|x| *x == t).unwrap_or(0)
            };
            // SAFETY: timer on our own window.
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

    /// Enables or disables the event-driven listeners for Caps Lock (asynchronous Raw Input, no hook) and
    /// Copied (AddClipboardFormatListener, never reading the clipboard contents).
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
            // SAFETY: complete RAWINPUTDEVICE struct and our own hwnd.
            let ok = unsafe { RegisterRawInputDevices(&[rid], size_of::<RAWINPUTDEVICE>() as u32) }
                .is_ok();
            if ok || !want_caps {
                self.raw_input_on = want_caps;
            }
        }
        let want_clip = self.settings.enabled && (self.settings.copied || self.settings.clipboard);
        if want_clip != self.clipboard_on {
            // SAFETY: our own hwnd.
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
            // SAFETY: our own hwnd.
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

    /// New target from the current state; animation starts if anything changed.
    fn refresh(&mut self) {
        let next = self.machine.mode();
        if self.mode != Mode::Open && next == Mode::Open {
            // Opening from a running timer lands directly on the Timer tab.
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

    /// Timers that live only while needed: equalizer, outside click, panel clock.
    fn schedule(&mut self) {
        let hwnd = Some(self.hwnd);
        // Windows motion effects off: the equalizer stays still (no 30 Hz timer).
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
        // SAFETY: timer on our own window; SetTimer with the same id just reschedules.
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
                    // A button still held from the opening click does not count.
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
                    // Every time the tab appears: the latest month, today and week start.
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
        // SAFETY: live device; only creates the factory/geometry on the UI thread.
        let script = unsafe { self.gpu.d2d().GetFactory() }
            .ok()
            .and_then(|f| hello::Script::build(&f).ok());
        let Some(script) = script else {
            // Font/geometry unavailable: skip the greeting, the bar appears right away.
            post(self.owner, WM_HELLO_DONE, 0);
            return;
        };
        // Notch fits the text: width = ink + margin, height = ink + top and bottom space.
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
        // SAFETY: timer on our own window. Ends after the notch shrinks back.
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_HELLO, timeline.total_ms(), None);
        }
        self.animate();
        self.paint();
    }

    /// Greeting done: release the letters, tell the bar, close the banner if it has not closed itself.
    fn finish_hello(&mut self) {
        // SAFETY: timer on our own window.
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
            // One tick per display vblank (180/165 Hz), not a 15 ms timer; the pill is capped at 90 fps.
            frame::start_at(self.hwnd, frame::PILL_FPS);
        }
    }

    fn frame(&mut self) {
        let t = now();
        let dt = frame::step(&mut self.last_frame);
        let moving = self.morph.step(dt, self.motion);
        // Split lyrics scroll: critically damped spring (no bounce); frames stop once at rest.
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

    /// Split lyrics view in use: Home tab, lyrics on, a song and lyrics loaded.
    fn split_on(&self) -> bool {
        lyrics::split_active(
            self.tab == Tab::Home,
            self.lyrics_on,
            self.track().is_some(),
            !self.lyric_lines.is_empty(),
        )
    }

    /// Panel width follows `split_on`; recompute the shape only when the decision changes.
    fn sync_split(&mut self) {
        if self.split_on() != self.sizes.wide_open {
            self.refresh();
        }
    }

    /// Scroll position from the playback position: snap when split just became active, then animate every
    /// active line change. Called from `paint_with`; frames run only while the spring moves.
    fn sync_scroll(&mut self, position_ms: u64) {
        if !self.split_on() {
            self.lyric_split_drawn = false;
            return;
        }
        let target = lyrics::scroll_target(lyrics::active_index(&self.lyric_lines, position_ms));
        if !self.lyric_split_drawn || crate::motion::reduced() {
            // Just appeared (or motion effects off): go straight to the right position, no scrolling.
            self.lyric_scroll = spring::Spring::at(target);
            self.lyric_split_drawn = true;
        } else if target != self.lyric_scroll.target {
            self.lyric_scroll.x = lyrics::clamp_scroll_start(self.lyric_scroll.x, target);
            self.lyric_scroll.target = target;
            self.animate();
        }
    }

    /// Seeks to `ms` through SMTC (like releasing a seek bar drag).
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

    /// Displayed song: the current session's, or the last one during the hold period.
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
        // SAFETY: timer on our own window.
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

    /// Lyrics button: turning on enables `[pill] lyrics` and `[lyrics] online`; turning off only `[pill]
    /// lyrics`. Saved to the config, then the bar reloads it (Settings stays in sync).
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
            // Idle media: only the equalizer bars change, so only that area is repainted.
            let steady = self.mode == Mode::Media && self.fade.done(t) && self.hello.is_none();
            self.paint_with(steady);
        }
    }

    fn load_calendar_labels(&mut self) {
        self.cal_labels = Labels::load(self.calendar.view, self.calendar.week_start);
    }

    /// Changes month (negative = back) and reloads its title.
    fn calendar_step(&mut self, delta: i32) {
        if self.calendar.step(delta) {
            self.load_calendar_labels();
        }
    }

    /// Past midnight: today changes. The view follows to the new month only if it was on the old day's month;
    /// the timer is rearmed for the next midnight.
    fn tick_calendar(&mut self) {
        if !(self.mode == Mode::Open && self.tab == Tab::Calendar) {
            // SAFETY: timer on our own window.
            unsafe {
                let _ = KillTimer(Some(self.hwnd), TIMER_CALENDAR);
            }
            return;
        }
        self.calendar.roll(calendar::today());
        self.load_calendar_labels();
        // SAFETY: timer on our own window.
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
        // SAFETY: timer on our own window.
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_CLOCK, delay, None);
        }
    }

    /// A click anywhere but the pill closes the panel. Only a button's press edge counts.
    fn poll_outside(&mut self) {
        let down = buttons_down();
        let pressed = down && !self.buttons_down;
        self.buttons_down = down;
        if !pressed || self.machine.dragging {
            return;
        }
        let mut at = POINT::default();
        // SAFETY: output struct.
        let under = unsafe { GetCursorPos(&mut at).ok().map(|_| WindowFromPoint(at)) };
        if under != Some(self.hwnd) {
            self.send(Event::OutsideClick);
        }
    }

    fn paint(&mut self) {
        self.paint_with(false);
    }

    /// `eq_only`: update only the equalizer bars (idle Media fast path); if that is not possible (no full
    /// draw yet / size changed) fall back to a full draw.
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
            Err(_) => self.canvas = None, // recreated on the next paint
        }
    }

    /// Only the shape area (plus 1 px for the smooth edge) takes clicks; the rest passes to the windows
    /// behind, including the bar. The region is rebuilt only when its shape changes.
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
        // Ear tips in the top pixel row are thinner than half a pixel, so they miss the polygon;
        // without this strip their smooth edge is clipped.
        let strip = (points.len() >= 3 && shape.top <= 0.01).then(|| {
            let o = grown.resolve(self.cx());
            (px(o.left), px(o.right), px(1.0).max(1))
        });
        // The spring shape creeps below 1 pixel; a region in the same pixels need not be reapplied
        // (SetWindowRgn forces DWM to recompose the window).
        let key = RegionKey {
            points: points.iter().map(|p| (p.x, p.y)).collect(),
            strip,
        };
        if self.region_key.as_ref() == Some(&key) {
            return;
        }
        self.region_key = Some(key);
        // SAFETY: the region is handed to the system after SetWindowRgn; the helper region is deleted here.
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
            // Success: the system owns the region. Failure (0): it is still ours and must be freed.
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
            // SAFETY: complete struct.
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
                    // SAFETY: capture is released before DoDragDrop (COPY/LINK only).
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

    /// Click on the closed notch clock (Idle: the whole content width; Media: between art and equalizer).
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
                    // The panel size can differ per tab (Calendar is taller).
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
                // Clicking a lyric line seeks to its time (only when the source supports seeking).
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
                    // SAFETY: timer on our own window.
                    unsafe {
                        SetTimer(Some(self.hwnd), TIMER_FLASH, FLASH_MS as u32, None);
                    }
                    self.paint();
                }
                return self.send(Event::Click { empty: false });
            }
            Some(Hit::ShelfItem(idx)) => {
                // SAFETY: capture is released on button release or when drag_out starts.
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
            Some(Hit::Seek) => {
                if let Some(ms) = self.seek_ms(x) {
                    // SAFETY: capture is released on button release.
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
                // SAFETY: capture is released on button release.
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

    /// Play/pause from the current view: the display changes at once (optimistic) and the settle window
    /// opens. Returns the requested state.
    fn begin_play_pause(&mut self) -> bool {
        let want = !self.track.as_ref().is_some_and(|t| t.playing);
        if let Some(t) = self.track.as_mut() {
            // Move the interpolation point to now so the position does not jump when the status changes.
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
                // Click without drag: open the file (never moves or modifies it).
                if let Some(path) = self.shelf.items.get(idx).map(|it| it.path.clone()) {
                    system::open(&path.display().to_string(), None);
                }
            }
            _ => {}
        }
        self.drag = None;
        // SAFETY: releases our own capture.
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
        // SAFETY: output struct.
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
                // SAFETY: timer on our own window; GetKeyState has no preconditions.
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
                // SAFETY: timer on our own window.
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), TIMER_FLASH);
                }
                if self.clipboard.expire_flash(now()) {
                    self.paint();
                }
            }
            _ => {
                if let Some(&t) = MachineTimer::ALL.get(id.wrapping_sub(TIMER_MACHINE)) {
                    // SAFETY: one-shot timer.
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
                    // Wait 15 ms so Windows has updated the Caps Lock toggle state.
                    // SAFETY: timer on our own window.
                    unsafe {
                        SetTimer(Some(self.hwnd), TIMER_CAPS, 15, None);
                    }
                }
            }
            WM_CLIPBOARDUPDATE => {
                let self_copy = self.clipboard.ignore_next;
                if self.settings.clipboard {
                    // History on: read every change (honoring the exclusion formats).
                    self.clipboard.capture(self.hwnd);
                } else {
                    self.clipboard.ignore_next = false;
                }
                // The "Copied" HUD still works with clipboard=false, without ever opening the clipboard.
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
                    // Wheel up = previous month.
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
                // Results for an earlier song are ignored; an entry for this one ends "searching".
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
                // Locked/screen off: timers are paused in schedule(); on resume, one full repaint.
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
                // While dragging a slider the cursor may leave; Leave is sent when the button is released.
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
                // SAFETY: the compositor already holds the content.
                unsafe {
                    let _ = ValidateRect(Some(self.hwnd), None);
                }
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

/// True when the WM_INPUT message is a Caps Lock key press (not release).
fn is_caps_keydown(lparam: LPARAM) -> bool {
    let mut raw = RAWINPUT::default();
    let mut size = size_of::<RAWINPUT>() as u32;
    // SAFETY: local RAWINPUT buffer of the correct size.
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
    // SAFETY: dwType was checked == RIM_TYPEKEYBOARD.
    let kb = unsafe { raw.data.keyboard };
    const RI_KEY_BREAK: u16 = 1;
    kb.VKey == VK_CAPITAL.0 && (kb.Flags & RI_KEY_BREAK) == 0
}

fn buttons_down() -> bool {
    // SAFETY: no preconditions.
    unsafe {
        GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 || GetAsyncKeyState(VK_RBUTTON.0 as i32) < 0
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == frame::message() {
        // Before borrowing: the next frame may be posted even if this message goes unhandled.
        frame::ack(hwnd);
    }
    if msg == WM_WINDOWPOSCHANGED {
        // SAFETY: lparam of this message always points to a WINDOWPOS.
        let pos = &*(lparam.0 as *const WINDOWPOS);
        if !pos.flags.contains(SWP_NOZORDER) {
            // The pill itself was reordered (system window/overlay): make sure it is still above the bar.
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
    // Nested messages (from SetWindowPos, ReleaseCapture, etc.) go to the default handler.
    let handled = PILL.with(|slot| {
        let mut slot = slot.try_borrow_mut().ok()?;
        match msg {
            WM_DESTROY => {
                frame::stop(hwnd);
                if let Some(p) = slot.as_mut() {
                    if p.clipboard_on {
                        // SAFETY: our own hwnd.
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
                        // SAFETY: removes our own raw input registration.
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
        // Bottom-to-top order from the bar: menu (3), pill (2).
        assert!(sits_above([h(3), h(2)], h(2)));
    }

    #[test]
    fn raise_only_when_bar_is_topmost_and_pill_is_below() {
        use super::should_raise;
        assert!(should_raise(true, false));
        assert!(!should_raise(true, true));
        // Bar lowered (fullscreen) or hidden: the pill is not fought.
        assert!(!should_raise(false, false));
    }

    #[test]
    fn pill_below_bar_is_detected() {
        // Only the menu is above the bar; the pill is not there, so it is below and must be raised.
        assert!(!sits_above([h(3)], h(2)));
        assert!(!sits_above(std::iter::empty(), h(2)));
    }
}
