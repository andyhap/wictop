//! Bar window: AppBar, backdrop, drawing, input, menus, and every data source of the bar.
//! Everything is message/event driven; there are no timers besides the clock (and a short one while a
//! menu action waits for the app to come back to the foreground).

mod ai_panel;
mod app;
mod appmenu;
pub(crate) mod battery;
pub(crate) mod bluetooth;
mod cc_layout;
mod clamp;
pub(crate) mod clock;
mod keyboard;
mod layout;
mod logo;
mod menus;
pub(crate) mod network;
pub(crate) mod paint;
mod panels;
pub(crate) mod privacy;
mod secondary;
mod stats;
mod volume;
pub(crate) mod wifi;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONULL,
};
use windows::Win32::Graphics::Gdi::{ScreenToClient, ValidateRect};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetCapture, GetKeyState, ReleaseCapture, SetCapture, HKL, VIRTUAL_KEY,
    VK_CONTROL, VK_LBUTTON, VK_LWIN, VK_MENU, VK_RBUTTON, VK_RETURN, VK_RWIN, VK_SHIFT, VK_SPACE,
};
use windows::Win32::UI::Shell::{ABN_FULLSCREENAPP, ABN_POSCHANGED};
use windows::Win32::UI::WindowsAndMessaging::*;

use self::app::Apps;
use self::appmenu::{AppMenus, Source};
use self::layout::{Item, Slot};
use self::menus::{Action, Builder, Power, Target};
use self::paint::{Fonts, Frame, View};
use crate::appbar::{self, AppBar};
use crate::config::{Backdrop, Config};
use crate::menu::{self, Metrics, Rect, Row};
use crate::render::{Canvas, Gpu};
use crate::system::session::{PowerBackend, PowerKind, SystemPower};
use crate::system::{self, audio::Volume, error_box, keys, session, Notify};
use crate::theme::{self, BarLook, Theme};
use crate::{backdrop, pill, wallpaper};
use crate::{frame, fullscreen, hello};
use windows::Win32::System::RemoteDesktop::{
    WTSRegisterSessionNotification, WTSUnRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
};
use windows::Win32::UI::WindowsAndMessaging::WM_WTSSESSION_CHANGE;

pub const CLASS: PCWSTR = w!("WictopBar");

const WM_APPBAR: u32 = WM_APP + 1;
const WM_FOREGROUND: u32 = WM_APP + 2;
const WM_VOLUME: u32 = WM_APP + 3;
const WM_AUDIO_DEVICE: u32 = WM_APP + 4;
const WM_NETWORK: u32 = WM_APP + 5;
/// Wallpaper luminance x 1000 (from `wallpaper::measure`).
const WM_WALLPAPER: u32 = WM_APP + 6;
/// Native Win32 submenu ready to read. wparam = title index in the real menu bar.
const WM_MENU_READY: u32 = WM_APP + 7;
/// Camera/microphone privacy state changed (from `privacy::start`).
const WM_PRIVACY: u32 = WM_APP + 8;
/// An asynchronous radio/Wi-Fi change finished; wparam = panel tag.
const WM_RADIO_DONE: u32 = WM_APP + 10;
/// WMI/DDC brightness probe finished.
const WM_BRIGHTNESS_READY: u32 = WM_APP + 11;
/// Fresh Open-Meteo weather data ready.
const WM_WEATHER: u32 = WM_APP + 12;
/// Reload `config.toml` right away (sent by the Settings window).
pub(crate) const WM_RELOAD_CONFIG: u32 = WM_APP + 13;
/// The Control Center arrangement was just saved: refresh only `control_center` in the in-memory config.
const WM_CC_SAVED: u32 = WM_APP + 14;
/// City search (geocoding) results ready; wparam = search number.
const WM_GEOCODE: u32 = WM_APP + 15;
/// A weather location was just saved: refresh only the `weather` section in memory and fetch again.
const WM_WEATHER_SAVED: u32 = WM_APP + 16;
/// AI usage snapshot changed: refresh the small number next to the AI icon.
const WM_AI_USAGE: u32 = WM_APP + 17;
/// Apply `View` edits deferred because they arrived re-entrantly (see `reentry`).
const WM_VIEW_DEFERRED: u32 = WM_APP + 18;
/// A fullscreen window hiding the screen corners changed position or size (`wParam` = window).
const WM_CORNER_WINDOW: u32 = WM_APP + 19;
/// Result of one sample of the screen behind the bar (`wallpaper::sample`).
const WM_WALL_SAMPLE: u32 = WM_APP + 20;
/// WM_WTSSESSION_CHANGE wParam: session unlocked.
const WTS_SESSION_UNLOCK_EVENT: u32 = 8;
const TIMER_CLOCK: usize = 1;
/// Safety limit for the startup greeting: the bar appears on its own if the pill never reports done.
const TIMER_STARTUP: usize = 10;
/// Fullscreen reconciliation, runs only while the fullscreen flag is on.
const TIMER_FULLSCREEN: usize = 11;
/// Once, 100 ms after a focus change or window move: push the window down from behind the bar.
const TIMER_CLAMP: usize = 12;
/// Recheck of an unconfirmed ABN(true) (one-shot, at most 3 times).
const TIMER_FS_PENDING: usize = 13;
const CLAMP_MS: u32 = 100;
/// Once: the Wi-Fi panel closes itself shortly after connecting.
const TIMER_WIFI_CLOSE: usize = 14;
/// Slow polling while the fullscreen flag is off: focus changes to a game sometimes send no
/// foreground event at all (measured on Silver Palace: focus moved without an event for
/// tens of seconds), so events alone are not enough to enter fullscreen mode.
const TIMER_FS_ENTRY: usize = 15;
const FS_ENTRY_MS: u32 = 1000;
/// One-shot: the next sample in a series of color reads behind the bar.
const TIMER_WALL: usize = 16;
/// One series = 5 samples 400 ms apart (± 2 s). New wallpaper: 10 samples (± 4 s), because
/// Windows announces it before the new image has finished processing and is shown.
const WALL_SAMPLES: u8 = 5;
const WALL_SAMPLES_NEW: u8 = 10;
const WALL_GAP_MS: u32 = 400;
/// Delay of the second sample (quick confirmation after the first) and initial delay after a new
/// wallpaper (measured: the new image shows ±0.5 s after the announcement, often sooner).
const WALL_CONFIRM_MS: u32 = 150;
const WALL_NEW_DELAY_MS: u32 = 250;
/// Duration of the bar text color transition (white <-> black) when the wallpaper changes.
const TEXT_FADE_MS: f64 = 300.0;
const TIMER_INPUT: usize = 2;
const TIMER_DELIVER: usize = 3;
const TIMER_STATS: usize = 4;
const TIMER_REVEAL: usize = 5;
const TIMER_HIDE_POLL: usize = 6;
const TIMER_HIDE: usize = 7;
/// Delay the "is a window maximized" check until the window stops moving.
const TIMER_MAXIMIZED: usize = 8;
const MAXIMIZED_MS: u32 = 150;
/// Refresh Open-Meteo weather every 15 minutes (only when `[items] weather = true`).
const TIMER_WEATHER: usize = 9;
const WEATHER_MS: u32 = 15 * 60 * 1000;
/// The foreground window moved or resized (only with `hide_on_maximized`).
const WM_MOVED: u32 = WM_APP + 9;
/// Auto-hide show/hide delay.
const REVEAL_MS: u32 = 120;
const HIDE_MS: u32 = 400;
/// A key combination waits for the app to be in front and physical keys released: 40 x 25 ms.
const DELIVER_MS: u32 = 25;
const DELIVER_TRIES: u32 = 40;
/// Key used by `system::press_windows`.
const KEY_NOTIFICATIONS: u16 = b'N' as u16;
/// Zone tags for menus (titles that can be hovered to switch menus) and status panels.
const TAG_BRAND: usize = 1;
const TAG_APP: usize = 2;
const TAG_INPUT: usize = 3;
const TAG_VOLUME: usize = 4;
const TAG_BATTERY: usize = 5;
const TAG_WIFI: usize = 6;
const TAG_BLUETOOTH: usize = 7;
const TAG_CONTROL_CENTER: usize = 8;
const TAG_FOCUS: usize = 9;
const TAG_WEATHER: usize = 10;
const TAG_NOTIFICATIONS: usize = 11;
const TAG_TRAY: usize = 12;
/// Far above `TAG_TITLE + index` so it does not collide with app menu titles.
const TAG_AI: usize = 200;
const TAG_TITLE: usize = 10;
/// Desktop and taskbar windows that "Quit" must not close.
const SHELL_CLASSES: [&str; 4] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
];

/// An action waiting for the target app to return to the foreground.
struct Delivery {
    chord: keys::Chord,
    window: HWND,
    focus: HWND,
    tries: u32,
}

/// A `place()` reason that is a real transition (the bar needs to claim the top of topmost again).
fn place_is_transition(reason: &str) -> bool {
    matches!(reason, "show" | "reveal" | "resume" | "taskbar_created")
}

/// SetWindowPos decision in `place()`: `None` = skip; `Some(flags)` = call with HWND_TOPMOST.
/// A bar that is already visible and topmost is not raised again outside real transitions: without
/// SWP_NOZORDER, SetWindowPos(HWND_TOPMOST) on an already topmost window moves it to the top of the band
/// (above the pill); the bar's acrylic blur can then capture the black pill (dark halo).
fn place_flags(
    visible: bool,
    topmost: bool,
    transition: bool,
    rect_changed: bool,
) -> Option<SET_WINDOW_POS_FLAGS> {
    if visible && topmost && !transition {
        return rect_changed.then_some(SWP_NOACTIVATE | SWP_NOZORDER);
    }
    Some(SWP_NOACTIVATE)
}

struct Bar {
    hwnd: HWND,
    appbar: AppBar,
    config: RefCell<Config>,
    gpu: Gpu,
    canvas: RefCell<Option<Canvas>>,
    fonts: RefCell<Option<Fonts>>,
    pill: Cell<HWND>,
    /// Broadcast message when Explorer (re)starts.
    taskbar_created: u32,
    /// Shell hook message (input language changed).
    shell_hook: u32,
    /// Prevents repeated positioning from messages arriving while SetWindowPos/ABM_SETPOS runs.
    placing: Cell<bool>,

    theme: Cell<Theme>,
    look: Cell<BarLook>,
    /// Wallpaper luminance under the bar (measured only for the "none" background).
    wallpaper: Cell<Option<f32>>,
    /// Samples left in the running series (0 = none).
    wall_left: Cell<u8>,
    /// Decision of the previous sample in the series (None = none yet).
    wall_prev: Cell<Option<bool>>,
    /// Series after a new wallpaper: no hysteresis (the new image is judged as is).
    wall_fresh: Cell<bool>,
    /// Read deferred because of fullscreen or lock; runs on leaving fullscreen.
    wall_pending: Cell<bool>,
    /// Text color transition: (start, source color). Alive only ±300 ms after the decision changes.
    text_fade: Cell<Option<(f64, (crate::config::Rgb, f32))>>,

    view: RefCell<View>,
    /// `View` edits arriving while `view` is borrowed (nested message); applied via `WM_VIEW_DEFERRED`.
    view_edits: crate::reentry::EditQueue<View>,
    view_posted: Cell<bool>,
    monitors_busy: Cell<bool>,
    monitors_again: Cell<bool>,
    /// Rounded screen corners (empty when `[corners] enabled = false`).
    corners: RefCell<crate::corners::Corners>,
    /// Position change subscription per fullscreen window that is currently hiding the corners.
    corner_watch: RefCell<Vec<(HWND, app::Hooks)>>,
    slots: RefCell<Vec<Slot>>,
    /// Order of the movable status items (Ctrl+drag).
    order: RefCell<Vec<Item>>,
    /// An item is being dragged with Ctrl+drag: (item, outside the bar = remove).
    reorder: Cell<Option<(Item, bool)>>,
    stats_sampler: RefCell<stats::Sampler>,
    stats_running: Cell<bool>,
    edge: Option<secondary::EdgeTrigger>,
    secondaries: RefCell<Vec<secondary::SecondaryBar>>,
    /// The main bar is in hidden mode (auto_hide or hide_on_maximized).
    hidden_mode: Cell<bool>,
    /// The bar considers a fullscreen app present (notch hidden, bar lowered).
    fullscreen: Cell<bool>,
    /// Tracked fullscreen window (primary monitor); None = Presentation / unknown.
    fs_window: Cell<Option<HWND>>,
    /// During fullscreen: bar and notch are shown temporarily because the Start/Search menu is open.
    peek: Cell<bool>,
    /// Last window pushed down from behind the bar (hwnd, tick).
    last_clamp: Cell<Option<(isize, u64)>>,
    fullscreen_votes: RefCell<fullscreen::Votes>,
    fullscreen_gate: RefCell<fullscreen::Gate>,
    /// The main bar is temporarily shown because the cursor is at the top edge.
    revealed: Cell<bool>,
    /// Startup greeting running: the bar contents are hidden (opacity 0) until the pill reports done.
    startup: Cell<bool>,
    /// Start time (frame::now_ms) and motion mode of the bar appear animation; None = not running.
    reveal_start: Cell<Option<f64>>,
    reveal_reduced: Cell<bool>,
    hide_pending: Cell<bool>,
    /// Bar window the click came from (main or secondary), to anchor menus and panels.
    anchor_hwnd: Cell<HWND>,
    apps: RefCell<Apps>,
    /// Active app menu titles and their source, plus the window owning the native Win32 menu.
    app_menus: RefCell<AppMenus>,
    menu_window: Cell<HWND>,
    volume: Option<Rc<Volume>>,
    wheel: RefCell<volume::Wheel>,
    /// Sound panel state while open (for live updates from WM_VOLUME/WM_AUDIO_DEVICE).
    sound_panel: RefCell<Option<Rc<RefCell<panels::SoundState>>>>,
    wifi_panel: RefCell<Option<Rc<RefCell<panels::WifiPanel>>>>,
    weather_panel: RefCell<Option<Rc<RefCell<panels::WeatherPanel>>>>,
    bt_panel: RefCell<Option<Rc<RefCell<panels::BtPanel>>>>,
    cc_panel: RefCell<Option<Rc<RefCell<panels::ControlCenterPanel>>>>,
    focus_panel: RefCell<Option<Rc<RefCell<panels::FocusPanel>>>>,
    focus_state: Cell<panels::FocusState>,
    ai: RefCell<crate::ai::Service>,
    weather_running: Cell<bool>,
    /// Item whose menu is currently open (highlighted).
    open: Cell<Option<Item>>,
    /// Actions of the open menu's rows (row id = position + 1).
    actions: RefCell<Builder>,
    /// Target of the open menu (the app active when the menu opened).
    target: RefCell<Target>,
    /// Native menu title being prepared: (title, real index, from keyboard).
    pending_real: Cell<Option<(u8, usize, bool)>>,
    /// Windows minimized by Hide / Hide Others (restored by Show All).
    hidden: RefCell<Vec<HWND>>,
    delivery: RefCell<Option<Delivery>>,
    /// Pressed item without a menu; its action runs when the button is released over it.
    pressed: Cell<Option<Item>>,
    /// Exiting to be started again (Restart wictop).
    restart: Cell<bool>,
    /// Last brightness received (the first notification at registration does not trigger the HUD).
    brightness: Cell<Option<u8>>,
    _hooks: app::Hooks,
    move_hooks: RefCell<Option<app::Hooks>>,
    _power: battery::Watch,
}

/// Runs the bar until it closes. Ok(true) = asks to be restarted.
pub fn run(config: Config) -> Result<bool> {
    // SAFETY: standard class registration and message loop on one thread.
    unsafe {
        let _ = OleInitialize(None);
        logo::sync(&config.bar.logo_path);
        let instance = GetModuleHandleW(None)?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(windows::core::Error::from_win32());
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP,
            CLASS,
            w!("wictop"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )?;

        let gpu = Gpu::new()?;
        let volume = Volume::new(
            Notify::new(hwnd, WM_VOLUME),
            Notify::new(hwnd, WM_AUDIO_DEVICE),
        )
        .ok()
        .map(Rc::new);
        let theme = theme::read(config.appearance.theme);
        let look = theme::bar_look(&theme, &config.appearance, &config.text, false, None);
        let order = load_order(&config.items.order);
        let mut config = config;
        apply_hidden(&mut config);
        let edge = secondary::EdgeTrigger::new(hwnd);
        let bar = Box::new(Bar {
            hwnd,
            appbar: AppBar::new(hwnd),
            config: RefCell::new(config),
            canvas: RefCell::new(Some(Canvas::new(&gpu, hwnd)?)),
            fonts: RefCell::new(None),
            gpu,
            pill: Cell::new(HWND::default()),
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
            shell_hook: RegisterWindowMessageW(w!("SHELLHOOK")),
            placing: Cell::new(false),
            theme: Cell::new(theme),
            look: Cell::new(look),
            wallpaper: Cell::new(None),
            wall_left: Cell::new(0),
            wall_prev: Cell::new(None),
            wall_fresh: Cell::new(false),
            wall_pending: Cell::new(false),
            text_fade: Cell::new(None),
            view: RefCell::new(View::default()),
            view_edits: Default::default(),
            view_posted: Cell::new(false),
            monitors_busy: Cell::new(false),
            monitors_again: Cell::new(false),
            corners: RefCell::new(crate::corners::Corners::default()),
            corner_watch: RefCell::new(Vec::new()),
            slots: RefCell::new(Vec::new()),
            order: RefCell::new(order),
            reorder: Cell::new(None),
            stats_sampler: RefCell::new(stats::Sampler::default()),
            stats_running: Cell::new(false),
            edge,
            secondaries: RefCell::new(Vec::new()),
            hidden_mode: Cell::new(false),
            fullscreen: Cell::new(false),
            fs_window: Cell::new(None),
            peek: Cell::new(false),
            last_clamp: Cell::new(None),
            fullscreen_votes: RefCell::new(fullscreen::Votes::default()),
            fullscreen_gate: RefCell::new(fullscreen::Gate::default()),
            revealed: Cell::new(false),
            startup: Cell::new(false),
            reveal_start: Cell::new(None),
            reveal_reduced: Cell::new(false),
            hide_pending: Cell::new(false),
            anchor_hwnd: Cell::new(hwnd),
            apps: RefCell::new(Apps::default()),
            app_menus: RefCell::new(AppMenus::default()),
            menu_window: Cell::new(HWND::default()),
            volume,
            wheel: RefCell::new(volume::Wheel::default()),
            ai: RefCell::new(crate::ai::Service::default()),
            sound_panel: RefCell::new(None),
            wifi_panel: RefCell::new(None),
            weather_panel: RefCell::new(None),
            bt_panel: RefCell::new(None),
            cc_panel: RefCell::new(None),
            focus_panel: RefCell::new(None),
            focus_state: Cell::new(panels::FocusState::default()),
            weather_running: Cell::new(false),
            open: Cell::new(None),
            actions: RefCell::new(Builder::default()),
            target: RefCell::new(Target::default()),
            pending_real: Cell::new(None),
            hidden: RefCell::new(Vec::new()),
            delivery: RefCell::new(None),
            pressed: Cell::new(None),
            restart: Cell::new(false),
            brightness: Cell::new(None),
            _hooks: app::hook(hwnd, WM_FOREGROUND),
            move_hooks: RefCell::new(None),
            _power: {
                // Session lock/disconnect (WM_WTSSESSION_CHANGE) pauses animations; unhooked in WM_DESTROY.
                let _ = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
                battery::Watch::new(hwnd)
            },
        });
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, &*bar as *const Bar as isize);

        // Startup greeting: hide the bar contents before the first show (the AppBar is still registered
        // as usual, so the work area does not jump when the bar appears).
        let hello_on = {
            let c = bar.config.borrow();
            c.startup.hello && c.pill.enabled && !c.bar.auto_hide && !c.bar.hide_on_maximized
        };
        if hello_on {
            let hidden = bar
                .canvas
                .borrow()
                .as_ref()
                .is_some_and(|c| c.set_reveal(0.0, 0.0).is_ok());
            bar.startup.set(hidden);
        }

        bar.appbar.register(WM_APPBAR);
        let _ = RegisterShellHookWindow(hwnd);
        bar.refresh_app();
        bar.refresh_volume();
        bar.refresh_battery();
        bar.apply();
        if !bar.hidden_mode.get() {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        match pill::create(hwnd, &bar.gpu, &bar.config.borrow(), bar.volume.clone()) {
            Ok(pill) => bar.pill.set(pill),
            Err(e) => error_box(&format!("failed to create the pill: {}", e.message())),
        }
        if bar.startup.get() {
            if bar.pill.get().is_invalid() {
                bar.finish_startup();
            } else {
                let ms = bar.config.borrow().startup.hello_duration_ms;
                let reduced = crate::motion::reduced();
                pill::start_hello(bar.pill.get(), ms, reduced);
                // Safety net in case the pill never reports done.
                SetTimer(
                    Some(hwnd),
                    TIMER_STARTUP,
                    hello::Timeline::new(ms, reduced).duration_ms + 2500,
                    None,
                );
            }
        }
        // Clock in the notch: the pill only exists after apply(), so send the first clock text now.
        bar.tick_clock();

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        menu::alert::close();
        Ok(bar.restart.get())
    }
}

impl Bar {
    /// Applies the whole configuration: colors and background effect, fonts, position, data sources, drawing.
    fn apply(&self) {
        let config = self.config.borrow();
        match Fonts::new(&config) {
            Ok(fonts) => *self.fonts.borrow_mut() = Some(fonts),
            Err(e) => error_box(&format!("failed to load the font: {}", e.message())),
        }
        if config.items.wifi {
            network::start(Notify::new(self.hwnd, WM_NETWORK));
        }
        if config.items.privacy {
            privacy::start(Notify::new(self.hwnd, WM_PRIVACY));
        }
        drop(config);
        if !self.reads_wallpaper() {
            // The old value may be stale when returning to automatic (wallpaper changed without being read).
            self.wallpaper.set(None);
            self.wall_left.set(0);
        } else if self.wallpaper.get().is_none() && self.wall_left.get() == 0 {
            self.sample_wallpaper_after(1);
        }
        self.restyle();
        self.refresh_app();
        self.tick_clock();
        let watch = self.config.borrow().bar.hide_on_maximized;
        let hooks = watch.then(|| app::watch_moves(self.hwnd, WM_MOVED));
        *self.move_hooks.borrow_mut() = hooks;
        self.sync_visibility();
        if !self.hidden_mode.get() {
            // Not a transition: `apply` also runs on every config reload (e.g. Settings saving);
            // a visible bar must not rise above the pill again. At startup the bar is not
            // visible yet, so `place_flags` still uses plain HWND_TOPMOST.
            self.place("apply");
        }
        self.sync_monitors();
        self.sync_stats_timer();
        self.sync_weather_timer();
        self.sync_suppress();
        self.sync_ai();
    }

    /// Turns the AI log reader on or off per `[ai]` and refreshes the number in the bar.
    fn sync_ai(&self) {
        let cfg = self.config.borrow().ai.clone();
        self.ai
            .borrow_mut()
            .apply(&cfg, Notify::new(self.hwnd, WM_AI_USAGE));
        self.update_ai_bar();
    }

    fn update_ai_bar(&self) {
        let text = {
            let cfg = self.config.borrow();
            (cfg.ai.enabled && cfg.ai.show_in_bar)
                .then(|| crate::ai::model::bar_text(&self.ai.borrow().snapshot()))
                .flatten()
        };
        self.change(|v| v.ai_bar = text);
    }

    /// Re-reads the Windows theme (dark/light, transparency, high contrast, accent) and colors the bar.
    fn restyle(&self) {
        self.restyle_with(true);
    }

    /// Only the color behind the bar changed (wallpaper): the DWM background is not reinstalled while the
    /// material is the same. Reinstalling (accent, frame, dark attribute) makes the bar flicker briefly.
    fn recolor(&self) {
        self.restyle_with(false);
    }

    fn restyle_with(&self, reapply: bool) {
        let config = self.config.borrow();
        let theme = theme::read(config.appearance.theme);
        let wallpaper = (config.appearance.effective_backdrop() == Backdrop::None)
            .then(|| self.wallpaper.get())
            .flatten();
        let base = theme::bar_look(
            &theme,
            &config.appearance,
            &config.text,
            self.saver(),
            wallpaper,
        );
        // Start/Search opened over fullscreen: what is behind the bar is the game, not the wallpaper,
        // so a bar without background uses temporary glass (only the main bar is shown).
        let look = if self.peek.get() && config.appearance.effective_backdrop() == Backdrop::None {
            let mut glass = config.appearance.clone();
            glass.backdrop = Backdrop::Acrylic;
            theme::bar_look(&theme, &glass, &config.text, self.saver(), None)
        } else {
            base
        };
        // During the greeting the background is not installed yet; `finish_startup` installs it fully once.
        let reapply = reapply || self.look.get().material != look.material;
        if !self.startup.get() && reapply {
            backdrop::apply(self.hwnd, &look, config.bar.rounded);
            for sec in self.secondaries.borrow().iter() {
                sec.restyle(&base, config.bar.rounded);
            }
        }
        drop(config);
        self.theme.set(theme);
        self.look.set(look);
        self.draw();
    }

    /// Energy saver active (transparency is turned off, as Windows does).
    fn saver(&self) -> bool {
        self.view.borrow().battery.is_some_and(|b| b.saver)
    }

    fn scale(&self) -> f32 {
        // SAFETY: the hwnd is still alive.
        unsafe { GetDpiForWindow(self.hwnd) }.max(96) as f32 / 96.0
    }

    fn place(&self, reason: &'static str) {
        if self.placing.replace(true) {
            return;
        }
        let scale = self.scale();
        let px = |v: u32| (v as f32 * scale).round() as i32;
        let (height, top, side) = {
            let c = self.config.borrow();
            (
                px(c.bar.height.clamp(16, 200)),
                px(c.bar.margin_top.min(200)),
                px(c.bar.margin_side.min(400)),
            )
        };
        let r = if self.hidden_mode.get() {
            // Hidden mode or temporary show: do not reserve AppBar space.
            let mon = appbar::primary_monitor();
            appbar::inset(appbar::strip(mon, height + top), top, side)
        } else {
            appbar::inset(self.appbar.reserve(height + top), top, side)
        };
        // SAFETY: the hwnd is ours.
        unsafe {
            let visible = IsWindowVisible(self.hwnd).as_bool();
            let topmost = GetWindowLongW(self.hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
            let mut cur = RECT::default();
            let rect_changed = GetWindowRect(self.hwnd, &mut cur).is_err()
                || cur.left != r.left
                || cur.top != r.top
                || cur.right != r.right
                || cur.bottom != r.bottom;
            let flags = place_flags(visible, topmost, place_is_transition(reason), rect_changed);
            if let Some(flags) = flags {
                let _ = SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    flags,
                );
            }
        }
        self.placing.set(false);
        self.raise_corners();
        self.draw();
        pill::bar_moved(self.pill.get());
    }

    /// Startup greeting done (or failed): install the background, create the secondary bars, then bring in
    /// the bar contents all at once with a short fade + slide following the frame clock.
    fn finish_startup(&self) {
        if !self.startup.replace(false) {
            return;
        }
        self.kill(TIMER_STARTUP);
        // SAFETY: timer on our own window.
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_FS_ENTRY, FS_ENTRY_MS, None);
        }
        // Refills all initial state before the bar is visible (foreground window or desktop, volume,
        // battery, clock, stats, cached weather), so no item waits for an event.
        self.prime();
        // The background is installed fully once while contents are still at opacity 0 (no flicker); after
        // that only the contents fade + slide.
        self.reveal_reduced.set(crate::motion::reduced());
        self.reveal_start.set(Some(frame::now_ms()));
        self.restyle();
        self.sync_monitors();
        frame::start(self.hwnd);
        self.reveal_tick();
    }

    /// Reads the initial state of every item and lays out the bar again.
    fn prime(&self) {
        self.refresh_app();
        self.refresh_volume();
        self.refresh_battery();
        self.tick_clock();
        self.tick_stats();
        self.refresh_weather_view();
        self.draw();
    }

    fn reveal_tick(&self) {
        let Some(t0) = self.reveal_start.get() else {
            if self.text_fade.get().is_none() {
                frame::stop(self.hwnd);
            }
            return;
        };
        let reduced = self.reveal_reduced.get();
        let p = hello::reveal((frame::now_ms() - t0) as f32, reduced);
        let slide = if reduced {
            0.0
        } else {
            -hello::REVEAL_SLIDE * (1.0 - p) * self.scale()
        };
        if let Ok(slot) = self.canvas.try_borrow() {
            if let Some(canvas) = slot.as_ref() {
                let _ = canvas.set_reveal(p, slide);
            }
        }
        if let Ok(mut list) = self.secondaries.try_borrow_mut() {
            for sec in list.iter_mut() {
                sec.reveal(&self.gpu, p, slide);
            }
        }
        if p >= 1.0 {
            self.reveal_start.set(None);
            if self.text_fade.get().is_none() {
                frame::stop(self.hwnd);
            }
            // One full redraw after the reveal: no item waits for an event.
            self.draw();
        }
    }

    /// One frame of the text color transition; when done, stop receiving frames (unless a reveal is running).
    fn fade_tick(&self) {
        let Some((t0, _)) = self.text_fade.get() else {
            return;
        };
        if frame::now_ms() - t0 >= TEXT_FADE_MS {
            self.text_fade.set(None);
            if self.reveal_start.get().is_none() {
                frame::stop(self.hwnd);
            }
        }
        self.draw();
    }

    /// Text color to draw: during a transition, a mix from source to target color (ease-out).
    fn fading_text(&self, to: (crate::config::Rgb, f32)) -> (crate::config::Rgb, f32) {
        let Some((t0, from)) = self.text_fade.get() else {
            return to;
        };
        let p = ((frame::now_ms() - t0) / TEXT_FADE_MS).clamp(0.0, 1.0) as f32;
        let e = 1.0 - (1.0 - p) * (1.0 - p);
        let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * e).round() as u8;
        (
            crate::config::Rgb(
                mix(from.0 .0, to.0 .0),
                mix(from.0 .1, to.0 .1),
                mix(from.0 .2, to.0 .2),
            ),
            from.1 + (to.1 - from.1) * e,
        )
    }

    /// Syncs hidden mode (auto_hide / hide_on_maximized) with the AppBar and EdgeTrigger.
    fn sync_visibility(&self) {
        let (auto_hide, hide_max) = {
            let c = self.config.borrow();
            (c.bar.auto_hide, c.bar.hide_on_maximized)
        };
        let mon = appbar::primary_monitor();
        let want_hide = auto_hide || (hide_max && app::has_maximized_on(mon));
        if want_hide == self.hidden_mode.get() {
            return;
        }
        if want_hide {
            // Do not hide while a menu, panel, or drag is open.
            if menu::is_open() || menu::panel::is_open() || self.reorder.get().is_some() {
                return;
            }
            self.hidden_mode.set(true);
            self.revealed.set(false);
            self.hide_pending.set(false);
            self.kill(TIMER_REVEAL);
            self.kill(TIMER_HIDE_POLL);
            self.kill(TIMER_HIDE);
            self.appbar.remove();
            // Stays registered without reserving space, so fullscreen notifications still arrive.
            self.appbar.register(WM_APPBAR);
            // SAFETY: the hwnd is ours.
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            if let Some(edge) = &self.edge {
                edge.show(mon);
            }
        } else {
            self.hidden_mode.set(false);
            self.revealed.set(false);
            self.hide_pending.set(false);
            self.kill(TIMER_REVEAL);
            self.kill(TIMER_HIDE_POLL);
            self.kill(TIMER_HIDE);
            if let Some(edge) = &self.edge {
                edge.hide();
            }
            self.appbar.register(WM_APPBAR);
            self.place("show");
            // SAFETY: the hwnd is ours.
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
        }
        self.sync_stats_timer();
        self.sync_weather_timer();
        self.sync_suppress();
    }

    /// Shows the bar temporarily when the cursor rests 120 ms at the top edge (no AppBar reservation).
    fn reveal_now(&self) {
        self.kill(TIMER_REVEAL);
        if !self.hidden_mode.get() || self.revealed.get() {
            return;
        }
        self.revealed.set(true);
        self.hide_pending.set(false);
        if let Some(edge) = &self.edge {
            edge.hide();
        }
        self.place("reveal");
        // SAFETY: the hwnd is ours.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            SetTimer(Some(self.hwnd), TIMER_HIDE_POLL, 100, None);
        }
        pill::follow(self.pill.get(), true);
        self.sync_stats_timer();
        self.sync_weather_timer();
        self.sync_suppress();
    }

    /// Checks whether the cursor has gone below the bar + 12 pt (runs only while temporarily shown).
    fn poll_hide(&self) {
        if !self.hidden_mode.get() || !self.revealed.get() {
            self.kill(TIMER_HIDE_POLL);
            self.kill(TIMER_HIDE);
            self.hide_pending.set(false);
            return;
        }
        let busy = menu::is_open()
            || menu::panel::is_open()
            || self.reorder.get().is_some()
            || unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 };
        let mut cur = POINT::default();
        let outside = !busy
            && self.bar_rect().is_some_and(|r| {
                // SAFETY: local output struct.
                unsafe { GetCursorPos(&mut cur) }.is_ok()
                    && cur.y > r.bottom + (12.0 * self.scale()).round() as i32
            });
        if outside {
            if !self.hide_pending.replace(true) {
                // SAFETY: timer on our own window.
                unsafe {
                    SetTimer(Some(self.hwnd), TIMER_HIDE, HIDE_MS, None);
                }
            }
        } else if self.hide_pending.replace(false) {
            self.kill(TIMER_HIDE);
        }
    }

    fn hide_now(&self) {
        self.kill(TIMER_HIDE);
        self.hide_pending.set(false);
        if !self.hidden_mode.get() || !self.revealed.get() {
            return;
        }
        if menu::is_open() || menu::panel::is_open() || self.reorder.get().is_some() {
            return;
        }
        self.revealed.set(false);
        self.kill(TIMER_HIDE_POLL);
        // SAFETY: the hwnd is ours.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        if let Some(edge) = &self.edge {
            edge.show(appbar::primary_monitor());
        }
        self.sync_stats_timer();
        self.sync_weather_timer();
        self.sync_suppress();
    }

    /// Syncs the secondary bars with the currently attached monitors.
    fn sync_monitors(&self) {
        if self.startup.get() {
            return; // secondary bars are created after the greeting finishes
        }
        // Re-entrant (display/AppBar message while SHAppBarMessage waits): run again afterwards.
        if self.monitors_busy.replace(true) {
            self.monitors_again.set(true);
            return;
        }
        loop {
            self.monitors_again.set(false);
            self.sync_monitors_once();
            if !self.monitors_again.get() {
                break;
            }
        }
        self.monitors_busy.set(false);
        self.sync_corners();
    }

    /// Matches the screen corner windows to config and monitors, then applies the fullscreen state.
    fn sync_corners(&self) {
        let cfg = self.config.borrow().corners;
        let monitors = if cfg.enabled {
            appbar::monitors()
        } else {
            Vec::new()
        };
        if let Ok(mut c) = self.corners.try_borrow_mut() {
            c.sync(&cfg, &monitors);
        }
        self.sync_corner_fullscreen();
        self.raise_corners();
    }

    /// Corners per monitor: track the fullscreen app on that monitor (same rule as the secondary bar)
    /// and hide its corners if `[corners] fullscreen = "hide"`. Other monitors are unaffected.
    fn sync_corner_fullscreen(&self) {
        let tracked = match self.corners.try_borrow() {
            Ok(c) if !c.is_empty() => c.tracked(),
            Ok(_) => {
                self.watch_corner_windows(&[]);
                return;
            }
            Err(_) => return,
        };
        let own = [self.hwnd, self.pill.get()];
        let own_fg = fullscreen::foreground_is_own(&own);
        let covered: Vec<Option<HWND>> = tracked
            .iter()
            .map(|&(mon, current)| {
                if let Some(w) = current {
                    if fullscreen::still_fullscreen_on(w, mon, &own) {
                        return Some(w);
                    }
                }
                if own_fg {
                    return None;
                }
                fullscreen::fullscreen_window_on(mon, &own)
            })
            .collect();
        let watched = match self.corners.try_borrow_mut() {
            Ok(mut c) => {
                c.set_tracked(&covered);
                c.watched()
            }
            Err(_) => return,
        };
        self.watch_corner_windows(&watched);
    }

    /// Subscribes only for the windows in `windows`, drops the rest. Without fullscreen windows there
    /// are no subscriptions at all.
    fn watch_corner_windows(&self, windows: &[HWND]) {
        let Ok(mut watch) = self.corner_watch.try_borrow_mut() else {
            return;
        };
        watch.retain(|(w, _)| windows.contains(w));
        for &w in windows {
            if !watch.iter().any(|(x, _)| *x == w) {
                watch.push((w, app::watch_window(self.hwnd, WM_CORNER_WINDOW, w)));
            }
        }
    }

    /// Corners go back to the top of the topmost layer (after the bar or taskbar rises).
    fn raise_corners(&self) {
        if let Ok(c) = self.corners.try_borrow() {
            c.raise();
        }
    }

    fn sync_monitors_once(&self) {
        let config = self.config.borrow();
        if !config.bar.all_monitors {
            self.secondaries.borrow_mut().clear();
            return;
        }
        let wanted: Vec<appbar::Monitor> = appbar::monitors()
            .into_iter()
            .filter(|m| {
                !m.primary
                    && !config
                        .bar
                        .exclude_monitors
                        .iter()
                        .any(|ex| ex.eq_ignore_ascii_case(&m.device))
            })
            .collect();
        let mut guard = self.secondaries.borrow_mut();
        guard.retain(|s| {
            wanted
                .iter()
                .any(|m| m.device == s.device && m.rect == s.monitor)
        });
        for m in &wanted {
            if !guard.iter().any(|s| s.device == m.device) {
                if let Some(sec) =
                    secondary::SecondaryBar::new(self.hwnd, &self.gpu, m.device.clone(), m.rect)
                {
                    let mut sec = sec;
                    if self.reveal_start.get().is_some() {
                        // Contents stay transparent until `reveal_tick` raises them along with the main bar.
                        sec.reveal(&self.gpu, 0.0, 0.0);
                    }
                    guard.push(sec);
                }
            }
        }
        // `place` calls SHAppBarMessage, which handles posted Explorer messages (WM_APPBAR, power, display)
        // while waiting: the list is taken out of the RefCell and `view`/`order`/`fonts` are not borrowed
        // during that time, so nested handlers do not hit a borrow ("RefCell already borrowed").
        let mut list = std::mem::take(&mut *guard);
        drop(guard);
        let look = self.look.get();
        let hidden: Vec<bool> = list
            .iter()
            .map(|sec| {
                config.bar.auto_hide
                    || (config.bar.hide_on_maximized && app::has_maximized_on(sec.monitor))
            })
            .collect();
        for (sec, &sec_hidden) in list.iter().zip(&hidden) {
            sec.restyle(&look, config.bar.rounded);
            sec.place(&config, sec_hidden);
        }
        {
            let view = self.view.borrow();
            let order = self.order.borrow();
            let fonts = self.fonts.borrow();
            if let Some(f) = fonts.as_ref() {
                for (sec, _) in list.iter_mut().zip(&hidden).filter(|(_, h)| !**h) {
                    sec.draw(&self.gpu, f, &config, &look, &view, &order);
                }
            }
        }
        let mut cell = self.secondaries.borrow_mut();
        // Re-entrant calls are already blocked (`monitors_busy`), so the cell is empty; otherwise the old one
        // is used.
        if cell.is_empty() {
            *cell = list;
        }
    }

    fn bar_visible(&self) -> bool {
        !self.hidden_mode.get() || self.revealed.get()
    }

    fn wants_stats(&self) -> bool {
        let i = &self.config.borrow().items;
        i.stats_cpu || i.stats_mem || i.stats_disk || i.stats_net
    }

    fn sync_stats_timer(&self) {
        let want = self.wants_stats() && self.bar_visible() && !crate::activity::paused();
        if want == self.stats_running.get() {
            return;
        }
        self.stats_running.set(want);
        if want {
            self.stats_sampler.borrow_mut().reset();
            self.tick_stats();
            // SAFETY: 1 Hz timer on our own window (only while stats are on and the bar is visible).
            unsafe {
                SetTimer(Some(self.hwnd), TIMER_STATS, 1000, None);
            }
        } else {
            self.kill(TIMER_STATS);
        }
    }

    fn sync_focus(&self, state: panels::FocusState) {
        self.focus_state.set(state);
        let active = state.active();
        self.change(move |v| v.focus_active = active);
        pill::set_focus_active(self.pill.get(), active);
    }

    fn sync_suppress(&self) {
        let p = &self.config.borrow().pill;
        let hide_osd = p.enabled && p.hide_windows_osd && (p.volume || p.brightness);
        let hide_toasts = p.enabled && p.hide_windows_toasts && p.notifications;
        system::suppress::configure(hide_osd, hide_toasts);
    }

    fn sync_weather_timer(&self) {
        let want = self.config.borrow().items.weather;
        if want == self.weather_running.get() {
            return;
        }
        self.weather_running.set(want);
        if want {
            self.fetch_weather();
            // SAFETY: 15 minute timer on our own window (only when weather=true).
            unsafe {
                SetTimer(Some(self.hwnd), TIMER_WEATHER, WEATHER_MS, None);
            }
        } else {
            self.kill(TIMER_WEATHER);
            self.change(|v| v.weather = None);
        }
    }

    fn fetch_weather(&self) {
        let cfg = self.config.borrow().weather.clone();
        system::weather::fetch_async(cfg, self.hwnd, WM_WEATHER);
    }

    fn refresh_weather_view(&self) {
        let cfg = self.config.borrow().weather.clone();
        let data = system::weather::cached();
        let bar_weather = data.as_ref().map(|d| {
            let (_, icon, color) = system::weather::wmo_info(d.code);
            let txt = format!("{}°", d.display_temp(cfg.unit));
            (icon, txt, color)
        });
        self.change(|v| v.weather = bar_weather);
        if menu::panel::open_tag() == Some(TAG_WEATHER) {
            let panel = self.weather_panel.borrow().clone();
            match panel {
                Some(p) => {
                    if let Ok(mut p) = p.try_borrow_mut() {
                        p.set_data(data, &cfg);
                        menu::panel::update(p.spec());
                    }
                }
                None => menu::panel::update(panels::weather_spec(data.as_ref(), &cfg)),
            }
        }
    }

    fn tick_stats(&self) {
        let (cpu, mem, disk, net) = {
            let i = &self.config.borrow().items;
            (i.stats_cpu, i.stats_mem, i.stats_disk, i.stats_net)
        };
        if !(cpu || mem || disk || net) || !self.bar_visible() {
            self.sync_stats_timer();
            self.sync_weather_timer();
            return;
        }
        // SAFETY: no preconditions.
        let now_ms = unsafe { GetTickCount64() };
        let snap = self
            .stats_sampler
            .borrow_mut()
            .sample(cpu, mem, disk, net, now_ms);
        self.change(|v| v.stats = snap);
    }

    fn draw(&self) {
        let mut rect = RECT::default();
        // SAFETY: the hwnd is ours.
        if unsafe { GetClientRect(self.hwnd, &mut rect) }.is_err()
            || rect.right <= 0
            || rect.bottom <= 0
        {
            return;
        }
        let Ok(mut slot) = self.canvas.try_borrow_mut() else {
            return;
        };
        let config = self.config.borrow();
        let view = self.view.borrow();
        let fonts = self.fonts.borrow();
        let Some(fonts) = fonts.as_ref() else { return };
        let (w, h, scale) = (rect.right as u32, rect.bottom as u32, self.scale());
        let (width, height) = (w as f32 / scale, h as f32 / scale);
        let center = if config.pill.enabled {
            pill::center_width(&config.pill)
        } else {
            0.0
        };
        let order = self.order.borrow();
        let slots = paint::arrange(
            fonts,
            &config,
            &view,
            &order,
            width,
            center,
            config.pill.clock_in_notch(),
        );
        let mut look = self.look.get();
        look.text = self.fading_text(look.text);
        let frame = Frame {
            config: &config,
            look: &look,
            view: &view,
            slots: &slots,
            open: self.open.get(),
            dragging: self.reorder.get(),
            width,
            height,
            scale,
            clock_in_notch: config.pill.clock_in_notch(),
        };
        // The surface can be lost (driver update, sleep): recreate it once.
        for _ in 0..2 {
            if slot.is_none() {
                *slot = Canvas::new(&self.gpu, self.hwnd).ok();
            }
            let Some(canvas) = slot.as_mut() else { break };
            if canvas
                .frame(w, h, scale, |dc| paint::paint(dc, fonts, &frame))
                .is_ok()
            {
                break;
            }
            *slot = None;
        }
        *self.slots.borrow_mut() = slots;
        if let Ok(mut secs) = self.secondaries.try_borrow_mut() {
            for sec in secs.iter_mut() {
                sec.draw(&self.gpu, fonts, &config, &look, &view, &order);
            }
        }
    }

    /// Changes what is displayed; redraws only if something differs.
    /// If `view` is borrowed (a posted message arrived nested, e.g. during `SHAppBarMessage`), the edit
    /// is deferred and applied via `WM_VIEW_DEFERRED` instead of panicking.
    fn change(&self, edit: impl FnOnce(&mut View) + 'static) {
        match self.view_edits.apply(&self.view, Box::new(edit)) {
            crate::reentry::Applied::Changed => self.draw(),
            crate::reentry::Applied::Unchanged => {}
            crate::reentry::Applied::Deferred => {
                if !self.view_posted.replace(true) {
                    // SAFETY: message to our own window.
                    unsafe {
                        let _ =
                            PostMessageW(Some(self.hwnd), WM_VIEW_DEFERRED, WPARAM(0), LPARAM(0));
                    }
                }
            }
        }
    }

    fn apply_deferred_view(&self) {
        self.view_posted.set(false);
        for edit in self.view_edits.take() {
            self.change(edit);
        }
    }

    fn refresh_app(&self) {
        let (name, window, exe, shell) = {
            let mut apps = self.apps.borrow_mut();
            apps.update_or_desktop();
            (apps.name.clone(), apps.window, apps.exe(), apps.shell)
        };
        // The titles do not change while a menu is open (the menu hover zones still use the old ones).
        if !menu::is_open() && self.pending_real.get().is_none() {
            let menus = if self.config.borrow().items.app_menus && !name.is_empty() {
                appmenu::detect(window, &exe, shell)
            } else {
                AppMenus::default()
            };
            let titles = menus.titles.clone();
            *self.app_menus.borrow_mut() = menus;
            self.menu_window.set(window);
            self.change(|v| {
                v.app = name;
                v.titles = titles;
            });
        } else {
            self.change(|v| v.app = name);
        }
        self.refresh_input();
        self.sync_visibility();
        if self.config.borrow().bar.all_monitors && self.config.borrow().bar.hide_on_maximized {
            self.sync_monitors();
        }
    }

    fn refresh_input(&self) {
        let target = self.apps.borrow().window;
        let kind = self.config.borrow().items.input_label;
        let label = keyboard::label(keyboard::current(target), kind);
        self.change(|v| v.input = label);
    }

    fn refresh_volume(&self) {
        let speaker = self
            .volume
            .as_ref()
            .and_then(|v| v.read())
            .map(|(level, muted)| volume::speaker(level, muted));
        self.change(move |v| v.speaker = speaker);
    }

    fn refresh_battery(&self) {
        let before = self.saver();
        let status = battery::read();
        self.change(move |v| v.battery = status);
        if self.saver() != before {
            self.restyle();
        }
    }

    /// Updates the clock, then schedules exactly at the next minute or second change.
    fn tick_clock(&self) {
        // Turns off a time-limited Focus without an extra timer.
        // SAFETY: no preconditions.
        let now_tick = unsafe { GetTickCount64() };
        if self.focus_state.get().expired(now_tick) {
            self.sync_focus(panels::FocusState::default());
        }
        let (pattern, in_notch) = {
            let c = self.config.borrow();
            (c.clock.format.clone(), c.pill.clock_in_notch())
        };
        let text = clock::text(&pattern);
        let (date_pattern, time_pattern) = clock::split(&pattern);
        pill::set_bar_clock(in_notch.then(|| clock::text(&time_pattern)));
        let date = clock::text(&date_pattern);
        self.change(|v| {
            v.clock = text;
            v.date = date;
        });
        let delay = clock::until_next(&clock::now().0, clock::shows_seconds(&pattern));
        // SAFETY: timer on our own window; the same id replaces the old schedule.
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_CLOCK, delay, None);
        }
    }

    /// Waking from sleep: anything may have changed.
    /// Session locked/disconnected or display off/on: pause or resume timers, the frame clock, and the
    /// pill animation; on resume, redraw fully once.
    fn activity_changed(&self) {
        let paused = crate::activity::paused();
        frame::set_paused(paused);
        pill::set_paused(self.pill.get(), paused);
        self.sync_stats_timer();
        if !paused {
            self.tick_clock();
            self.draw();
        }
    }

    fn resume(&self) {
        network::refresh();
        self.refresh_battery();
        self.refresh_volume();
        self.refresh_app();
        self.tick_clock();
        self.place("resume");
        // Slideshow/Spotlight can change the wallpaper during sleep. Still locked: deferred.
        self.sample_wallpaper_after(1500);
    }

    fn reload(&self) {
        match Config::load() {
            Ok(mut config) => {
                apply_hidden(&mut config);
                *self.order.borrow_mut() = load_order(&config.items.order);
                logo::sync(&config.bar.logo_path);
                let style_changed = panel_style_changed(&self.config.borrow(), &config);
                *self.config.borrow_mut() = config;
                self.apply();
                if style_changed {
                    // Panel and About look, scale, and fonts are set when opened: close them, do not rebuild.
                    menu::panel::close();
                    crate::about::close();
                }
                pill::reconfigure(self.pill.get(), &self.config.borrow());
                // Changes made outside Settings (e.g. the lyrics button) also show in the Settings window.
                crate::settings::sync_config();
            }
            Err(e) => error_box(&e),
        }
    }

    /// Cursor position in logical pixels from a mouse message's lparam (client coordinates).
    fn client_x(&self, lparam: LPARAM) -> f32 {
        (lparam.0 & 0xFFFF) as i16 as f32 / self.scale()
    }

    fn hit(&self, x: f32) -> Option<Item> {
        layout::hit(&self.slots.borrow(), x)
    }

    fn button_down(&self, x: f32) {
        self.anchor_hwnd.set(self.hwnd);
        // A native menu title that is not ready yet is cancelled by the next click.
        if self.pending_real.take().is_some() && !menu::is_open() {
            self.open.set(None);
            self.draw();
        }
        let item = self.hit(x);
        if menu::panel::is_open() {
            let open_tag = menu::panel::open_tag();
            menu::panel::close();
            if item.and_then(tag_of) == open_tag {
                return;
            }
        }
        let Some(item) = item else { return };
        // Ctrl+drag on a movable status item: reorder (or drag out to hide).
        // SAFETY: no preconditions.
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
        if ctrl && layout::is_movable(item) {
            menu::close();
            menu::panel::close();
            self.reorder.set(Some((item, false)));
            // SAFETY: the hwnd is ours.
            unsafe {
                SetCapture(self.hwnd);
            }
            self.draw();
            return;
        }
        if has_panel(item) {
            if let Some(tag) = tag_of(item) {
                if menu::panel::recently_closed(tag) {
                    return;
                }
            }
            self.open_panel(item);
        } else if has_menu(item) {
            self.open_menu(item, false);
        } else {
            self.pressed.set(Some(item));
        }
    }

    fn mouse_move(&self, lparam: LPARAM) {
        let Some((drag_item, prev_rem)) = self.reorder.get() else {
            // Cursor approaching the clock: load notification logos early (once, cheap) so that
            // Notification Center does not wait for icons when opening. Not run at startup.
            if self.hit(self.client_x(lparam)) == Some(Item::Clock) {
                crate::pill::notices::want_logos();
            }
            return;
        };
        let scale = self.scale();
        let x = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
        let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;
        let bar_h = self.config.borrow().bar.height as f32;
        let removing = y > bar_h + 18.0;
        let mut changed = removing != prev_rem;
        if !removing {
            if let Some(target) = self.hit(x) {
                if layout::is_movable(target)
                    && layout::reorder_move(&mut self.order.borrow_mut(), drag_item, target)
                {
                    changed = true;
                }
            }
        }
        if changed {
            self.reorder.set(Some((drag_item, removing)));
            self.draw();
        }
    }

    fn finish_reorder(&self, apply: bool) {
        let Some((item, removing)) = self.reorder.take() else {
            return;
        };
        // SAFETY: releases our own capture.
        unsafe {
            if GetCapture() == self.hwnd {
                let _ = ReleaseCapture();
            }
        }
        if apply {
            if removing {
                hide_item(&mut self.config.borrow_mut(), item);
            }
            save_order(&self.order.borrow(), removing.then_some(item));
        }
        self.draw();
    }

    fn button_up(&self, x: f32) {
        if self.reorder.get().is_some() {
            self.finish_reorder(true);
            return;
        }
        let Some(item) = self.pressed.take() else {
            return;
        };
        if self.hit(x) != Some(item) {
            return;
        }
        self.run_simple_item(item);
    }

    fn run_simple_item(&self, item: Item) {
        match item {
            Item::Lyrics => pill::toggle_lyrics(),
            Item::StatCpu | Item::StatMem | Item::StatDisk | Item::StatNet => {
                system::open("taskmgr.exe", None);
            }
            _ => {}
        }
    }

    /// Click on a secondary bar: anchor menus and panels to that bar's monitor.
    fn sec_down(&self, sec_hwnd: HWND, x_px: i32) {
        let item = {
            let secs = self.secondaries.borrow();
            let Some(sec) = secs.iter().find(|s| s.hwnd == sec_hwnd) else {
                return;
            };
            layout::hit(&sec.slots, x_px as f32 / sec.scale())
        };
        self.anchor_hwnd.set(sec_hwnd);
        if menu::panel::is_open() {
            let open_tag = menu::panel::open_tag();
            menu::panel::close();
            if item.and_then(tag_of) == open_tag {
                return;
            }
        }
        let Some(item) = item else { return };
        if has_panel(item) {
            if let Some(tag) = tag_of(item) {
                if menu::panel::recently_closed(tag) {
                    return;
                }
            }
            self.open_panel(item);
        } else if has_menu(item) {
            self.open_menu(item, false);
        } else {
            self.pressed.set(Some(item));
        }
    }

    fn sec_up(&self, sec_hwnd: HWND, x_px: i32) {
        let Some(item) = self.pressed.take() else {
            return;
        };
        let hit = {
            let secs = self.secondaries.borrow();
            secs.iter()
                .find(|s| s.hwnd == sec_hwnd)
                .and_then(|s| layout::hit(&s.slots, x_px as f32 / s.scale()))
        };
        if hit == Some(item) {
            self.run_simple_item(item);
        }
    }

    fn sec_context(&self, sec_hwnd: HWND, lparam: LPARAM) {
        self.anchor_hwnd.set(sec_hwnd);
        let mut p = POINT {
            x: (lparam.0 & 0xFFFF) as i16 as i32,
            y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
        };
        // SAFETY: the hwnd is ours.
        let item = if unsafe { ScreenToClient(sec_hwnd, &mut p) }.as_bool() {
            let secs = self.secondaries.borrow();
            secs.iter()
                .find(|s| s.hwnd == sec_hwnd)
                .and_then(|s| layout::hit(&s.slots, p.x as f32 / s.scale()))
        } else {
            None
        };
        match item {
            Some(Item::Battery) => {
                menu::panel::close();
                menu::close();
                system::open("ms-settings:batterysaver", None);
            }
            Some(Item::Wifi) => {
                menu::panel::close();
                menu::close();
                system::open("ms-settings:network-wifi", None);
            }
            Some(Item::Bluetooth) => {
                menu::panel::close();
                menu::close();
                system::open("ms-settings:bluetooth", None);
            }
            Some(Item::Control) => {
                menu::panel::close();
                self.open_menu(Item::Control, false);
            }
            Some(Item::Clock) => {
                menu::panel::close();
                self.open_menu(Item::Clock, false);
            }
            Some(Item::Focus) => {
                menu::panel::close();
                menu::close();
                system::open("ms-settings:quiethours", None);
            }
            Some(Item::Weather) => {
                menu::panel::close();
                self.open_menu(Item::Weather, false);
            }
            Some(Item::Volume) => {
                menu::panel::close();
                self.open_menu(Item::Volume, false);
            }
            Some(Item::Search) => {
                menu::panel::close();
                self.open_menu(Item::Search, false);
            }
            _ => self.open_menu(Item::Brand, false),
        }
    }

    /// Right-click on the bar: Battery opens power settings, Volume opens a quick menu (Mute/Settings/Mixer),
    /// anything else opens the logo menu.
    fn context_menu(&self, lparam: LPARAM) {
        let mut p = POINT {
            x: (lparam.0 & 0xFFFF) as i16 as i32,
            y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
        };
        // SAFETY: the hwnd is ours.
        let item = if unsafe { ScreenToClient(self.hwnd, &mut p) }.as_bool() {
            self.hit(p.x as f32 / self.scale())
        } else {
            None
        };
        match item {
            Some(Item::Battery) => {
                menu::panel::close();
                menu::close();
                system::open("ms-settings:batterysaver", None);
            }
            Some(Item::Wifi) => {
                menu::panel::close();
                menu::close();
                system::open("ms-settings:network-wifi", None);
            }
            Some(Item::Bluetooth) => {
                menu::panel::close();
                menu::close();
                system::open("ms-settings:bluetooth", None);
            }
            Some(Item::Control) => {
                menu::panel::close();
                self.open_menu(Item::Control, false);
            }
            Some(Item::Clock) => {
                menu::panel::close();
                self.open_menu(Item::Clock, false);
            }
            Some(Item::Focus) => {
                menu::panel::close();
                menu::close();
                system::open("ms-settings:quiethours", None);
            }
            Some(Item::Weather) => {
                menu::panel::close();
                self.open_menu(Item::Weather, false);
            }
            Some(Item::Volume) => {
                menu::panel::close();
                self.open_menu(Item::Volume, false);
            }
            Some(Item::Search) => {
                menu::panel::close();
                self.open_menu(Item::Search, false);
            }
            _ => self.open_menu(Item::Brand, false),
        }
    }

    fn bar_rect(&self) -> Option<RECT> {
        let mut window = RECT::default();
        // SAFETY: the hwnd is ours.
        unsafe { GetWindowRect(self.hwnd, &mut window) }
            .ok()
            .map(|_| window)
    }

    fn target_now(&self) -> Target {
        let apps = self.apps.borrow();
        Target {
            window: apps.window,
            focus: apps.focus,
            pid: apps.pid,
            name: apps.name.clone(),
            path: apps.path.clone(),
        }
    }

    /// Builds and shows the item's menu (or replaces the open menu).
    fn open_menu(&self, item: Item, keyboard: bool) {
        menu::panel::close();
        self.pending_real.set(None);
        if !menu::is_open() {
            // A window change notification can be missed; check again right at the click (the bar
            // never takes focus). If it did change, the old titles are stale.
            if self.apps.borrow_mut().update() {
                self.refresh_app();
                if matches!(item, Item::Title(_)) {
                    return;
                }
            }
            *self.target.borrow_mut() = self.target_now();
        }
        let target = self.target.borrow().clone();
        let mut b = Builder::default();
        let built = match item {
            Item::Brand => Some(menus::logo(&mut b)),
            Item::App => {
                self.prune_hidden();
                let hidden = !self.hidden.borrow().is_empty();
                Some(menus::app(&mut b, &target, hidden))
            }
            Item::Input => {
                let kind = self.config.borrow().items.input_label;
                Some(menus::input(&mut b, target.window, kind))
            }
            Item::Volume => self.volume.as_ref().map(|v| {
                let muted = v.read().is_some_and(|(_, m)| m);
                menus::volume(&mut b, muted)
            }),
            Item::Clock => {
                let long_date = clock::text("%A, %e %B %Y");
                Some(menus::clock_context(&mut b, &long_date))
            }
            Item::Control => {
                let apps = system::tray::running_tray_apps();
                Some(menus::control_context(&mut b, &apps))
            }
            Item::Search => Some(menus::ai_context(&mut b)),
            Item::Title(i) => self.title_menu(&mut b, &target, i, keyboard),
            _ => None,
        };
        if let Some(m) = built {
            self.show(item, m, b, keyboard);
        }
    }

    /// Contents of app menu title number `i`. A native menu is first prepared on another thread (None here;
    /// the menu opens when WM_MENU_READY arrives).
    fn title_menu(&self, b: &mut Builder, t: &Target, i: u8, keyboard: bool) -> Option<menu::Menu> {
        let menus = self.app_menus.borrow();
        match menus.source {
            Source::Fake(kind) => menus::fake(b, t, kind, i as usize),
            Source::Real(handle) => {
                let real_titles = appmenu::items(windows::Win32::UI::WindowsAndMessaging::HMENU(
                    handle as *mut _,
                ))
                .iter()
                .filter(|it| !it.separator)
                .count();
                match menus::real_index(&menus, i as usize, real_titles) {
                    None => Some(menus::window_menu(b, t)),
                    Some(ri) => {
                        self.pending_real.set(Some((i, ri, keyboard)));
                        appmenu::prepare(
                            self.menu_window.get(),
                            handle,
                            ri,
                            Notify::new(self.hwnd, WM_MENU_READY),
                        );
                        // The title is highlighted right away while the app prepares its contents.
                        if !menu::is_open() {
                            self.open.set(Some(Item::Title(i)));
                            self.draw();
                        }
                        None
                    }
                }
            }
            Source::None => None,
        }
    }

    /// Native submenu ready: build and show it if it is still the one requested.
    fn real_ready(&self, ri: usize) {
        let Some((i, wanted, keyboard)) = self.pending_real.get() else {
            return;
        };
        if wanted != ri {
            return;
        }
        self.pending_real.set(None);
        let Source::Real(handle) = self.app_menus.borrow().source else {
            return;
        };
        let mut b = Builder::default();
        let built = appmenu::submenu(handle, ri).map(|(_, sub)| menus::real(&mut b, sub, 0));
        let mut m = built.unwrap_or_else(|| menu::Menu::new(Vec::new()));
        if m.rows.is_empty() {
            m.rows.push(Row::item(0, "No Items").enabled(false));
        }
        self.show(Item::Title(i), m, b, keyboard);
    }

    /// Rect, DPI scale, and slot list of the bar window the click came from (main or secondary).
    fn anchor_geometry(&self) -> Option<(RECT, f32, Vec<Slot>)> {
        let h = self.anchor_hwnd.get();
        if h != self.hwnd {
            let secs = self.secondaries.borrow();
            if let Some(sec) = secs.iter().find(|s| s.hwnd == h) {
                let mut r = RECT::default();
                // SAFETY: the hwnd is ours.
                if unsafe { GetWindowRect(sec.hwnd, &mut r) }.is_ok() {
                    return Some((r, sec.scale(), sec.slots.clone()));
                }
            }
        }
        Some((self.bar_rect()?, self.scale(), self.slots.borrow().clone()))
    }

    fn show(&self, item: Item, m: menu::Menu, b: Builder, keyboard: bool) {
        let Some((bar, scale, slots)) = self.anchor_geometry() else {
            return;
        };
        let Some(slot) = slots.iter().find(|s| s.item == item) else {
            return;
        };
        let rect_of = |s: &Slot| {
            let (left, right) = layout::highlight(s);
            Rect {
                left: bar.left + (left * scale).round() as i32,
                top: bar.top,
                right: bar.left + (right * scale).round() as i32,
                bottom: bar.bottom,
            }
        };
        let anchor = rect_of(slot);
        let zones = slots
            .iter()
            .filter(|s| layout::switchable(s.item))
            .filter_map(|s| tag_of(s.item).map(|t| (rect_of(s), t)))
            .collect();
        let config = self.config.borrow();
        let look = theme::menu_look(
            &self.theme.get(),
            &config.appearance,
            &config.menu,
            self.saver(),
        );
        let request = menu::Request {
            owner: self.hwnd,
            menu: m,
            x: anchor.left,
            y: bar.bottom,
            zones,
            tag: tag_of(item).unwrap_or(0),
            bar: Rect {
                left: bar.left,
                top: bar.top,
                right: bar.right,
                bottom: bar.bottom,
            },
            look,
            metrics: metrics(&config.menu, config.appearance.look),
            font: config.text.font.clone(),
            keyboard,
            restore: self.target.borrow().focus,
        };
        drop(config);
        *self.actions.borrow_mut() = b;
        if menu::open(&self.gpu, request) {
            self.open.set(Some(item));
        } else {
            self.open.set(None);
        }
        self.draw();
    }

    /// Opens a status panel (Battery, Sound).
    fn open_panel(&self, item: Item) {
        menu::close();
        let Some((bar, scale, slots)) = self.anchor_geometry() else {
            return;
        };
        // Control Center and Notification Center attach to the right edge of the bar, so they need no slot
        // (the clock can move to the notch: there is no Clock slot, and NC must still open).
        let slot = slots.iter().find(|s| s.item == item);
        if slot.is_none() && !matches!(item, Item::Control | Item::Clock) {
            return;
        }
        let (anchor_left, y) = if item == Item::Control {
            (
                bar.right - ((320.0 + 8.0) * scale).round() as i32,
                bar.bottom + (6.0 * scale).round() as i32,
            )
        } else if item == Item::Clock {
            (
                bar.right - ((364.0 + 8.0) * scale).round() as i32,
                bar.bottom + (6.0 * scale).round() as i32,
            )
        } else if let Some(slot) = slot {
            let (left, _) = layout::highlight(slot);
            (
                bar.left + (left * scale).round() as i32,
                bar.bottom + (1.0 * scale).round() as i32,
            )
        } else {
            return;
        };
        let config = self.config.borrow();
        let mut look = theme::panel_look(
            &self.theme.get(),
            &config.appearance,
            &config.menu,
            self.saver(),
        );
        look.floating = matches!(item, Item::Control | Item::Clock)
            && look.glass != theme::GlassMaterial::Classic;
        let font = config.text.font.clone();
        let font_size = config.menu.font_size;
        let look_style = config.appearance.look;
        drop(config);
        let tag = tag_of(item).unwrap_or(0);
        let (mut spec, refresh_ms, on_event): (
            menu::widgets::PanelSpec,
            Option<u32>,
            menu::panel::Handler,
        ) = match item {
            Item::Battery => {
                let status = self.view.borrow().battery.or_else(battery::read);
                (
                    panels::battery_spec(status),
                    Some(1000),
                    Box::new(panels::handle_battery),
                )
            }
            Item::Volume => {
                let Some(volume) = self.volume.clone() else {
                    return;
                };
                let state = Rc::new(RefCell::new(panels::SoundState::new(volume)));
                let spec = state.borrow().spec();
                *self.sound_panel.borrow_mut() = Some(state.clone());
                (
                    spec,
                    None,
                    Box::new(move |ev| state.borrow_mut().handle(ev)),
                )
            }
            Item::Wifi => {
                let notify = Notify::new(self.hwnd, WM_RADIO_DONE);
                let state = Rc::new(RefCell::new(panels::WifiPanel::for_panel(notify, tag)));
                let spec = state.borrow().spec();
                *self.wifi_panel.borrow_mut() = Some(state.clone());
                (
                    spec,
                    Some(1000),
                    Box::new(move |ev| state.borrow_mut().handle(ev)),
                )
            }
            Item::Bluetooth => {
                let notify = Notify::new(self.hwnd, WM_RADIO_DONE);
                let state = Rc::new(RefCell::new(panels::BtPanel::new(notify, tag)));
                let spec = state.borrow().spec();
                *self.bt_panel.borrow_mut() = Some(state.clone());
                (
                    spec,
                    Some(1000),
                    Box::new(move |ev| state.borrow_mut().handle(ev)),
                )
            }
            Item::Control => {
                let notify = Notify::new(self.hwnd, WM_RADIO_DONE);
                let open_settings = Notify::new(self.hwnd, pill::WM_OPEN_SETTINGS);
                let state = Rc::new(RefCell::new(panels::ControlCenterPanel::new(
                    self.volume.clone(),
                    self.brightness.get(),
                    self.focus_state.get().mode,
                    notify,
                    open_settings,
                    tag,
                )));
                state.borrow_mut().set_glass(look.floating);
                state
                    .borrow_mut()
                    .set_config(cc_layout::CcConfig::from_section(
                        &self.config.borrow().control_center,
                    ));
                state
                    .borrow_mut()
                    .set_saved_notify(Notify::new(self.hwnd, WM_CC_SAVED));
                let spec = state.borrow().spec();
                *self.cc_panel.borrow_mut() = Some(state.clone());
                system::brightness::probe_async(self.hwnd, WM_BRIGHTNESS_READY);
                (
                    spec,
                    Some(1000),
                    Box::new(move |ev| state.borrow_mut().handle(ev)),
                )
            }
            Item::Focus => {
                let state = Rc::new(RefCell::new(panels::FocusPanel::new(
                    self.focus_state.get(),
                )));
                let spec = state.borrow().spec();
                *self.focus_panel.borrow_mut() = Some(state.clone());
                (
                    spec,
                    None,
                    Box::new(move |ev| {
                        let (st, _) = clock::now();
                        // SAFETY: no preconditions.
                        let tick = unsafe { GetTickCount64() };
                        state.borrow_mut().handle(ev, st.hour, st.minute, tick)
                    }),
                )
            }
            Item::Weather => {
                let cfg = self.config.borrow().weather.clone();
                let data = system::weather::cached();
                if data.is_none() {
                    self.fetch_weather();
                }
                let state = Rc::new(RefCell::new(panels::WeatherPanel::new(
                    cfg,
                    data,
                    Notify::new(self.hwnd, WM_GEOCODE),
                    Notify::new(self.hwnd, WM_WEATHER_SAVED),
                )));
                let spec = state.borrow().spec();
                *self.weather_panel.borrow_mut() = Some(state.clone());
                (
                    spec,
                    None,
                    Box::new(move |ev| state.borrow_mut().handle(ev)),
                )
            }
            Item::Clock => {
                let state = Rc::new(RefCell::new(panels::NotificationCenterPanel::new()));
                state.borrow_mut().set_glass(look.floating);
                let spec = state.borrow_mut().spec();
                (
                    spec,
                    Some(panels::NC_TICK_MS),
                    Box::new(move |ev| state.borrow_mut().handle(ev)),
                )
            }
            Item::TrayOverflow => {
                let state = Rc::new(RefCell::new(panels::TrayPanel::new()));
                let spec = state.borrow().spec();
                (
                    spec,
                    None,
                    Box::new(move |ev| state.borrow_mut().handle(ev)),
                )
            }
            Item::Search => {
                let reader = self.ai.borrow().reader();
                let state = Rc::new(RefCell::new(ai_panel::AiPanel::new(
                    reader,
                    Notify::new(self.hwnd, pill::WM_OPEN_SETTINGS),
                )));
                let spec = state.borrow().spec();
                self.ai.borrow().set_viewing(true);
                (
                    spec,
                    Some(1000),
                    Box::new(move |ev| state.borrow_mut().handle(ev)),
                )
            }
            _ => return,
        };
        let min_radius = menu::panel::min_radius(look_style);
        spec.radius = menu::panel::effective_radius(spec.radius, min_radius);
        let req = menu::panel::Request {
            owner: self.hwnd,
            tag,
            x: anchor_left,
            y,
            look,
            font,
            font_size,
            spec,
            min_radius,
            refresh_ms,
            on_event,
        };
        if menu::panel::open(&self.gpu, req) {
            self.open.set(Some(item));
        } else {
            *self.sound_panel.borrow_mut() = None;
            *self.wifi_panel.borrow_mut() = None;
            *self.weather_panel.borrow_mut() = None;
            *self.bt_panel.borrow_mut() = None;
            *self.cc_panel.borrow_mut() = None;
            *self.focus_panel.borrow_mut() = None;
            self.open.set(None);
        }
        self.draw();
    }

    fn panel_done(&self) {
        if menu::panel::open_tag() != Some(TAG_AI) {
            self.ai.borrow().set_viewing(false);
        }
        if menu::panel::is_open() {
            return;
        }
        if let Some(cc) = self.cc_panel.borrow().as_ref() {
            if let Ok(c) = cc.try_borrow() {
                let prev = self.focus_state.get();
                let next_mode = c.focus();
                if next_mode != prev.mode {
                    self.sync_focus(panels::FocusState {
                        mode: next_mode,
                        until_hm: None,
                        until_tick: None,
                    });
                }
            }
        }
        if let Some(fp) = self.focus_panel.borrow().as_ref() {
            if let Ok(f) = fp.try_borrow() {
                self.sync_focus(f.state());
            }
        }
        *self.sound_panel.borrow_mut() = None;
        *self.wifi_panel.borrow_mut() = None;
        *self.weather_panel.borrow_mut() = None;
        *self.bt_panel.borrow_mut() = None;
        *self.cc_panel.borrow_mut() = None;
        *self.focus_panel.borrow_mut() = None;
        if !menu::is_open() {
            self.open.set(None);
            self.draw();
        }
    }

    /// Menu closed (`id` 0 = nothing picked).
    fn menu_done(&self, id: usize) {
        // Stale message: a new menu is already open.
        if menu::is_open() || menu::panel::is_open() {
            return;
        }
        self.open.set(None);
        self.pending_real.set(None);
        self.draw();
        let action = self.actions.borrow().get(id).cloned();
        *self.actions.borrow_mut() = Builder::default();
        if let Some(action) = action {
            self.run(action);
        }
    }

    /// The cursor hovers another title while a menu is open.
    fn menu_zone(&self, tag: usize) {
        let item = self
            .slots
            .borrow()
            .iter()
            .map(|s| s.item)
            .find(|&i| tag_of(i) == Some(tag));
        // The `slots` borrow is released: open_menu redraws the bar.
        if let Some(item) = item {
            self.open_menu(item, false);
        }
    }

    /// Click on the bar while a menu is open (the menu holds the mouse).
    fn menu_bar_click(&self, x: i32, y: i32) {
        let mut p = POINT { x, y };
        // SAFETY: the hwnd is ours.
        if !unsafe { ScreenToClient(self.hwnd, &mut p) }.as_bool() {
            return;
        }
        let item = self.hit(p.x as f32 / self.scale());
        match item {
            Some(item) if Some(item) == self.open.get() => menu::close(),
            Some(item) if has_panel(item) => self.open_panel(item),
            Some(item) if has_menu(item) => self.open_menu(item, false),
            other => {
                menu::close();
                // Button released on the bar after the menu capture is gone: its action is in button_up.
                self.pressed.set(other);
            }
        }
    }

    /// Left/right arrow in the top-level menu: the neighboring title (wraps around).
    fn menu_travel(&self, right: bool) {
        let items: Vec<Item> = self
            .slots
            .borrow()
            .iter()
            .map(|s| s.item)
            .filter(|&i| layout::switchable(i))
            .collect();
        // A native title still being prepared counts as the open one (rapid repeated arrows).
        let current = self
            .pending_real
            .get()
            .map(|(i, _, _)| Item::Title(i))
            .or(self.open.get());
        let Some(open) = current else { return };
        let Some(at) = items.iter().position(|&i| i == open) else {
            return;
        };
        let n = items.len();
        let next = if right {
            (at + 1) % n
        } else {
            (at + n - 1) % n
        };
        if next != at {
            self.open_menu(items[next], true);
        }
    }

    fn prune_hidden(&self) {
        // SAFETY: only reads window state.
        self.hidden
            .borrow_mut()
            .retain(|&h| unsafe { IsWindow(Some(h)).as_bool() && IsIconic(h).as_bool() });
    }

    /// Runs the menu action (the menu is closed, the target app already asked back to the foreground).
    fn run(&self, action: Action) {
        let t = self.target.borrow().clone();
        match action {
            Action::Open(target, args) => system::open(&target, args.as_deref()),
            Action::Power(p) => power_action(self, p),
            Action::AboutWictop => {
                let cfg = self.config.borrow();
                crate::about::open(self.hwnd, &self.gpu, &cfg);
            }
            Action::OpenSettings => {
                let cfg = self.config.borrow();
                crate::settings::open(self.hwnd, WM_RELOAD_CONFIG, &self.gpu, &cfg);
            }
            Action::OpenConfig => {
                let path = Config::path();
                system::open("notepad.exe", Some(&format!("\"{}\"", path.display())));
            }
            Action::AiRefresh => self.ai.borrow().refresh(),
            Action::Reload => self.reload(),
            Action::Autostart => {
                if let Err(e) = crate::autostart::set(!crate::autostart::enabled()) {
                    // On another thread: a UI thread modal box would pump messages while Bar is borrowed.
                    let msg = e.message();
                    std::thread::spawn(move || error_box(&msg));
                }
            }
            Action::RestartWictop => {
                self.restart.set(true);
                // SAFETY: the hwnd is ours.
                unsafe {
                    let _ = DestroyWindow(self.hwnd);
                }
            }
            // SAFETY: the hwnd is ours.
            Action::QuitWictop => unsafe {
                let _ = DestroyWindow(self.hwnd);
            },
            Action::Layout(l) => {
                keyboard::switch(t.window, HKL(l as *mut _));
                // The layout switch happens asynchronously in that app.
                // SAFETY: one-shot timer on our own window.
                unsafe {
                    SetTimer(Some(self.hwnd), TIMER_INPUT, 200, None);
                }
            }
            Action::Mute(on) => {
                if let Some(v) = &self.volume {
                    v.set_muted(on);
                }
            }
            Action::TouchKeyboard => system::touch_keyboard(),
            Action::AboutApp => {
                let name = if t.name.is_empty() { "App" } else { &t.name };
                let mut text = name.to_string();
                if let Some(v) = app::version(&t.path) {
                    text.push_str(&format!("\nVersion {v}"));
                }
                if !t.path.is_empty() {
                    text.push_str(&format!("\n\n{}", t.path));
                }
                system::info_box(&text);
            }
            Action::HideApp => {
                for h in menus::app_windows(&t) {
                    self.hide(h);
                }
            }
            Action::HideOthers => {
                for h in appmenu::alt_tab_windows() {
                    if appmenu::process_of(h) != t.pid && !is_shell(h) {
                        self.hide(h);
                    }
                }
            }
            Action::ShowAll => {
                self.prune_hidden();
                for h in self.hidden.take().into_iter().rev() {
                    syscommand(h, SC_RESTORE);
                }
            }
            Action::QuitApp => {
                for h in menus::app_windows(&t) {
                    if !is_shell(h) {
                        // SAFETY: message without pointers; the app may ask "save?".
                        unsafe {
                            let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
                        }
                    }
                }
            }
            Action::Minimize => syscommand(t.window, SC_MINIMIZE),
            Action::Zoom => {
                // SAFETY: read only.
                let zoomed = unsafe { IsZoomed(t.window).as_bool() };
                syscommand(t.window, if zoomed { SC_RESTORE } else { SC_MAXIMIZE });
            }
            Action::BringAllToFront => {
                let windows = menus::app_windows(&t);
                // SAFETY: the window may already be gone; every call just fails.
                unsafe {
                    for &h in windows.iter().rev() {
                        if !IsIconic(h).as_bool() {
                            let _ = SetWindowPos(
                                h,
                                Some(HWND_TOP),
                                0,
                                0,
                                0,
                                0,
                                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                            );
                        }
                    }
                    let _ = SetForegroundWindow(t.focus);
                }
            }
            Action::Activate(h) => {
                let h = HWND(h as *mut _);
                // SAFETY: same as above.
                unsafe {
                    if IsIconic(h).as_bool() {
                        let _ = ShowWindow(h, SW_RESTORE);
                    }
                    let _ = SetForegroundWindow(h);
                }
            }
            Action::ToggleHidden => menus::toggle_hidden_files(),
            Action::Keys(chord) => {
                *self.delivery.borrow_mut() = Some(Delivery {
                    chord,
                    window: t.window,
                    focus: t.focus,
                    tries: 0,
                });
                // SAFETY: timer on our own window.
                unsafe {
                    SetTimer(Some(self.hwnd), TIMER_DELIVER, DELIVER_MS, None);
                }
            }
            Action::Command(id) => {
                // SAFETY: message without pointers to the menu owner window.
                unsafe {
                    let _ = PostMessageW(
                        Some(self.menu_window.get()),
                        WM_COMMAND,
                        WPARAM(id as usize & 0xFFFF),
                        LPARAM(0),
                    );
                }
            }
            Action::QuickSettings => system::open_quick_settings(),
            Action::WinNotifications => system::press_windows(KEY_NOTIFICATIONS),
            Action::TrayOpen(app) => system::tray::activate(&app),
            Action::TrayQuit(pid) => system::tray::quit(pid),
        }
    }

    /// "Hide" = minimize (the window stays on the taskbar; Show All restores it).
    fn hide(&self, h: HWND) {
        // SAFETY: read only.
        if unsafe { IsIconic(h).as_bool() } {
            return;
        }
        syscommand(h, SC_MINIMIZE);
        self.hidden.borrow_mut().push(h);
    }

    /// Send the key combination only when the target app is in front and no physical key is still
    /// held (Enter from the menu, modifiers); if that does not happen within ~1 second,
    /// it is cancelled (never sent to another window).
    fn deliver(&self) {
        let mut slot = self.delivery.borrow_mut();
        let Some(d) = slot.as_mut() else {
            self.kill(TIMER_DELIVER);
            return;
        };
        d.tries += 1;
        // SAFETY: only reads window and key state.
        let (front, held) = unsafe {
            let fg = GetForegroundWindow();
            let root = GetAncestor(fg, GA_ROOTOWNER);
            let held = [
                VK_LBUTTON, VK_RBUTTON, VK_RETURN, VK_SPACE, VK_SHIFT, VK_CONTROL, VK_MENU,
                VK_LWIN, VK_RWIN,
            ]
            .iter()
            .any(|&k: &VIRTUAL_KEY| GetAsyncKeyState(k.0 as i32) < 0);
            (
                !fg.is_invalid() && (fg == d.focus || root == d.window),
                held,
            )
        };
        if front && !held {
            // SAFETY: read only.
            let thread = unsafe { GetWindowThreadProcessId(d.focus, None) };
            keys::send(&d.chord, thread);
        } else if d.tries < DELIVER_TRIES {
            return;
        }
        *slot = None;
        self.kill(TIMER_DELIVER);
    }

    /// ABN_FULLSCREENAPP: "false" is applied as is; "true" is validated first (the shell sometimes
    /// falsely reports windows on another monitor), with a short recheck for races.
    fn on_abn_fullscreen(&self, on: bool) {
        let own = [self.hwnd, self.pill.get()];
        if !on {
            self.fullscreen_gate.borrow_mut().cancel();
            self.kill(TIMER_FS_PENDING);
            // Focus moving to another monitor makes the shell report "false" although the fullscreen
            // window still covers the primary monitor: ignore it.
            let tracked = self.fs_window.get();
            let still = self.fullscreen.get()
                && tracked.is_some_and(|w| fullscreen::still_fullscreen_now(w, &own));
            if fullscreen::accept_abn_false(tracked.is_some() && self.fullscreen.get(), still) {
                self.set_fullscreen(false);
            }
            return;
        }
        let p = fullscreen::probe(&own);
        let step = self.fullscreen_gate.borrow_mut().on_abn_true(p.fullscreen);
        self.run_gate_step(step, p.window);
    }

    fn fullscreen_pending_timer(&self) {
        self.kill(TIMER_FS_PENDING);
        let own = [self.hwnd, self.pill.get()];
        let p = fullscreen::probe(&own);
        let step = self.fullscreen_gate.borrow_mut().on_timer(p.fullscreen);
        self.run_gate_step(step, p.window);
    }

    fn run_gate_step(&self, step: fullscreen::Step, window: Option<HWND>) {
        match step {
            fullscreen::Step::Apply => {
                self.set_fullscreen(true);
                // After set_fullscreen: the next ABN(true) (new window) replaces the old one.
                self.fs_window.set(window);
            }
            fullscreen::Step::Wait(ms) => {
                // SAFETY: timer on our own window.
                unsafe {
                    SetTimer(Some(self.hwnd), TIMER_FS_PENDING, ms, None);
                }
            }
            fullscreen::Step::Drop => {}
        }
    }

    /// The single fullscreen enter/exit path: used by ABN and reconciliation.
    fn set_fullscreen(&self, on: bool) {
        self.fullscreen.set(on);
        let peeked = self.peek.replace(false);
        if !on {
            self.fs_window.set(None);
        }
        if peeked && self.clear_backdrop() {
            self.restyle();
        }
        if !on && self.wall_pending.replace(false) {
            self.sample_wallpaper_after(500);
        }
        self.fullscreen_votes.borrow_mut().reset();
        // SAFETY: the window is ours; the timer lives only during fullscreen.
        unsafe {
            if on {
                SetTimer(
                    Some(self.hwnd),
                    TIMER_FULLSCREEN,
                    fullscreen::RECONCILE_MS,
                    None,
                );
            } else {
                self.kill(TIMER_FULLSCREEN);
            }
            pill::fullscreen(self.pill.get(), on);
            // While hidden: the top edge trigger must not cover the fullscreen app.
            if self.hidden_mode.get() {
                if on {
                    self.hide_now();
                }
                if let Some(edge) = &self.edge {
                    if on {
                        edge.hide();
                    } else {
                        edge.show(appbar::primary_monitor());
                    }
                }
            }
            let z = if on { HWND_BOTTOM } else { HWND_TOPMOST };
            let _ = SetWindowPos(
                self.hwnd,
                Some(z),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    /// Matches the flag to the real state; active only while the flag is on. Releases the flag through the
    /// same path as ABN(false), after several consecutive negative reads.
    /// Entering (flag off) goes only through `enter_fullscreen_on_foreground` and the ABN(true) gate.
    fn reconcile_fullscreen(&self) {
        if !self.fullscreen.get() {
            return;
        }
        let own = [self.hwnd, self.pill.get()];
        let real = fullscreen::is_fullscreen_now(self.fs_window.get(), &own);
        if self.fullscreen_votes.borrow_mut().observe(real) {
            self.set_fullscreen(false);
        }
    }

    /// Foreground window changed while the flag is off: a game that takes focus after the ABN(true) gate
    /// gave up must still hide the notch. Same conditions as the gate
    /// (`decide`); applied through the same path as `run_gate_step`.
    fn enter_fullscreen_on_foreground(&self) {
        let own = [self.hwnd, self.pill.get()];
        let enter = fullscreen::enter_on_foreground(
            self.fullscreen.get(),
            fullscreen::foreground_is_own(&own),
            || fullscreen::probe(&own),
        );
        match enter {
            fullscreen::Enter::Apply(p) => self.apply_enter(p.window),
            // The shell state lags a few tens of ms behind the focus change: recheck briefly
            // through the same gate as ABN(true) (never applies without confirmation).
            fullscreen::Enter::Settle(p) => {
                let step = self.fullscreen_gate.borrow_mut().on_abn_true(false);
                self.run_gate_step(step, p.window);
            }
            fullscreen::Enter::Ignore => {}
        }
    }

    /// Non-primary monitor bars: drop below a fullscreen app on their own monitor and rise
    /// again when it ends. Based on real reads (foreground window covering that monitor + shell state),
    /// not just the AppBar notification. Does not touch the main bar or notch.
    fn sync_secondary_fullscreen(&self) {
        let Ok(secs) = self.secondaries.try_borrow() else {
            return;
        };
        if secs.is_empty() {
            return;
        }
        let own = [self.hwnd, self.pill.get()];
        let own_fg = fullscreen::foreground_is_own(&own);
        for sec in secs.iter() {
            // An already tracked window stays covering while the real state supports it, even if focus
            // moves to another window (e.g. fullscreen video on monitor two, a click on the primary one).
            if let Some(w) = sec.covered_by() {
                if fullscreen::still_fullscreen_on(w, sec.monitor, &own) {
                    continue;
                }
                sec.set_covered(None);
            }
            if own_fg {
                continue;
            }
            if let Some(w) = fullscreen::fullscreen_window_on(sec.monitor, &own) {
                sec.set_covered(Some(w));
            }
        }
    }

    fn apply_enter(&self, window: Option<HWND>) {
        self.fullscreen_gate.borrow_mut().cancel();
        self.kill(TIMER_FS_PENDING);
        self.set_fullscreen(true);
        self.fs_window.set(window);
    }

    /// Safety net for foreground events that never arrive: exactly the same entry conditions
    /// (`decide`), only triggered by a timer. Cheap: one foreground window read, and a shell query only
    /// if the foreground window covers the monitor. Does not start the recheck gate (that is for events).
    fn poll_fullscreen_entry(&self) {
        self.sync_secondary_fullscreen();
        self.sync_corner_fullscreen();
        if self.fullscreen.get() {
            return;
        }
        let own = [self.hwnd, self.pill.get()];
        if fullscreen::foreground_is_own(&own) || !fullscreen::foreground_covers_monitor(&own) {
            return;
        }
        if let fullscreen::Enter::Apply(p) =
            fullscreen::enter_on_foreground(false, false, || fullscreen::probe(&own))
        {
            self.apply_enter(p.window);
        }
    }

    /// Windows key pressed during fullscreen: the Start/Search menu is over the game. Bar and notch
    /// show while that menu is open and drop again when focus returns to the game. The fullscreen state
    /// and tracked window are untouched. Task switchers (Alt+Tab/Win+Tab) deliberately do not
    /// bring up the bar. Auto-hide mode does not take part (the bar is meant to be hidden).
    fn sync_start_peek(&self) {
        if !self.fullscreen.get() || self.hidden_mode.get() {
            return;
        }
        let own = [self.hwnd, self.pill.get()];
        // A wictop menu or panel opened from the currently shown bar: leave as is.
        if fullscreen::foreground_is_own(&own) {
            return;
        }
        let want = fullscreen::foreground_is_start_ui();
        if want == self.peek.get() {
            return;
        }
        self.peek.set(want);
        // Bar without background: glass goes on before rising and comes off after dropping (see `restyle`).
        let glass = self.clear_backdrop();
        if glass && want {
            self.restyle();
        }
        // SAFETY: the window is ours; z-order only, no activation.
        unsafe {
            let z = if want { HWND_TOPMOST } else { HWND_BOTTOM };
            let _ = SetWindowPos(
                self.hwnd,
                Some(z),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        // After the z-order change: the pill rises or drops too, then animates in or out.
        pill::fullscreen(self.pill.get(), !want);
        if glass && !want {
            self.restyle();
        }
    }

    /// Bar without background and automatic text: only then is the screen behind the bar read.
    fn reads_wallpaper(&self) -> bool {
        let c = self.config.borrow();
        c.appearance.effective_backdrop() == Backdrop::None
            && c.appearance.clear_text == crate::config::ClearText::Auto
    }

    /// Background switch: used by Start over fullscreen (glass), whatever the text color choice.
    fn clear_backdrop(&self) -> bool {
        self.config.borrow().appearance.effective_backdrop() == Backdrop::None
    }

    /// Starts a series of color reads behind the bar after `delay_ms` (only a bar without background).
    /// A running series starts over.
    fn sample_wallpaper_after(&self, delay_ms: u32) {
        self.sample_wallpaper(delay_ms, WALL_SAMPLES);
    }

    fn sample_wallpaper(&self, delay_ms: u32, samples: u8) {
        if !self.reads_wallpaper() {
            return;
        }
        self.wall_left.set(samples);
        self.wall_prev.set(None);
        self.wall_fresh.set(samples == WALL_SAMPLES_NEW);
        // SAFETY: one-shot timer on our own window.
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_WALL, delay_ms.max(1), None);
        }
    }

    /// TIMER_WALL: take one sample. Fullscreen or locked: what shows is not the desktop, defer.
    fn wall_tick(&self) {
        self.kill(TIMER_WALL);
        if self.wall_left.get() == 0 {
            return;
        }
        if self.fullscreen.get() || crate::activity::paused() {
            self.wall_left.set(0);
            self.wall_pending.set(true);
            return;
        }
        wallpaper::sample(self.wall_strip(), Notify::new(self.hwnd, WM_WALL_SAMPLE));
    }

    /// Top row of the primary monitor, without the notch column and the left/right ends (screen corners).
    fn wall_strip(&self) -> wallpaper::Strip {
        let mon = appbar::primary_monitor();
        let edge = (48.0 * self.scale()).round() as i32;
        let mut skip = Vec::new();
        let pill = self.pill.get();
        let mut r = RECT::default();
        // SAFETY: only reads the position of our own pill window.
        if unsafe { IsWindowVisible(pill).as_bool() && GetWindowRect(pill, &mut r).is_ok() } {
            skip.push((r.left, r.right));
        }
        wallpaper::Strip {
            left: mon.left + edge,
            right: mon.right - edge,
            top: mon.top,
            skip,
        }
    }

    /// Result of one sample. No value yet (start): the first sample is used directly. Otherwise a new
    /// decision is used only if two consecutive samples agree: one frame of a moving wallpaper does not
    /// flip the color, and a new wallpaper appearing mid-series is still picked up.
    fn wall_sampled(&self, value: usize) {
        let left = self.wall_left.get();
        if left == 0 {
            return;
        }
        if value == wallpaper::SAMPLE_FAILED {
            self.wall_left.set(0);
            // Fallback: luminance of the wallpaper file (the old way).
            if self.wallpaper.get().is_none() {
                wallpaper::measure(Notify::new(self.hwnd, WM_WALLPAPER));
            }
            return;
        }
        let lum = value as f32 / 1000.0;
        let current = self.wallpaper.get().map(|l| l < wallpaper::DARK_BELOW);
        // Hysteresis only for the same image (moving wallpaper, wake, unlock); a new wallpaper is judged
        // with the plain threshold (measured: 0.752 stayed white because of hysteresis).
        let basis = if self.wall_fresh.get() { None } else { current };
        let dark = wallpaper::is_dark(lum, basis);
        let prev = self.wall_prev.replace(Some(dark));
        self.wall_left.set(left - 1);
        let decided = wallpaper::settle(current, prev, dark);
        if let Some(dark) = decided {
            let l = if dark {
                lum.min(wallpaper::DARK_BELOW - 0.001)
            } else {
                lum.max(wallpaper::DARK_BELOW)
            };
            self.set_wallpaper(l);
        }
        if left > 1 {
            // A sample suggesting a change is confirmed quickly (measured: the new image appears
            // ±400 ms after the announcement), the rest are spaced normally.
            let gap = if prev.is_none() || (decided.is_none() && Some(dark) != current) {
                WALL_CONFIRM_MS
            } else {
                WALL_GAP_MS
            };
            // SAFETY: one-shot timer on our own window.
            unsafe {
                SetTimer(Some(self.hwnd), TIMER_WALL, gap, None);
            }
        }
    }

    /// Stores the luminance behind the bar; redraws only if the light/dark decision changes.
    fn set_wallpaper(&self, lum: f32) {
        let before = self.wallpaper.get().map(|l| l < wallpaper::DARK_BELOW);
        self.wallpaper.set(Some(lum));
        if before == Some(lum < wallpaper::DARK_BELOW) {
            return;
        }
        // Changing from a decision already shown: the text transitions smoothly from the color currently
        // drawn (also when the previous transition had not finished).
        // The transition is set up before drawing, so the first frame is still the source color (no flash
        // of the target color before the animation starts).
        let from = self.fading_text(self.look.get().text);
        let fade = before.is_some() && !self.startup.get() && !crate::motion::reduced();
        if fade {
            self.text_fade.set(Some((frame::now_ms(), from)));
        }
        self.recolor();
        if fade {
            frame::start(self.hwnd);
        }
        if menu::panel::open_tag() == Some(TAG_CONTROL_CENTER) {
            if let Some(cc) = self.cc_panel.borrow().as_ref() {
                if let Ok(mut c) = cc.try_borrow_mut() {
                    c.refresh_theme();
                    menu::panel::update(c.spec());
                }
            }
        }
    }

    /// Pushes down a foreground window whose top is behind the bar (see `clamp::clamp_top`).
    fn clamp_foreground(&self) {
        if !self.config.borrow().bar.keep_windows_below
            || self.hidden_mode.get()
            || self.fullscreen.get()
        {
            return;
        }
        // SAFETY: only reads foreground window facts, then one SetWindowPos without size/z/activation.
        unsafe {
            let h = GetForegroundWindow();
            if h.is_invalid() || h == self.hwnd || h == self.pill.get() {
                return;
            }
            let mut win = RECT::default();
            let mon = MonitorFromWindow(h, MONITOR_DEFAULTTONULL);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if mon.is_invalid()
                || GetWindowRect(h, &mut win).is_err()
                || !GetMonitorInfoW(mon, &mut info).as_bool()
            {
                return;
            }
            let style = GetWindowLongW(h, GWL_STYLE) as u32;
            let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
            let mut pid = 0u32;
            let thread = GetWindowThreadProcessId(h, Some(&mut pid));
            let mut gui = GUITHREADINFO {
                cbSize: size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            let dragging =
                GetGUIThreadInfo(thread, &mut gui).is_ok() && gui.flags.0 & GUI_INMOVESIZE.0 != 0;
            let flags = clamp::Flags {
                visible: IsWindowVisible(h).as_bool(),
                iconic: IsIconic(h).as_bool(),
                zoomed: IsZoomed(h).as_bool(),
                caption: style & WS_CAPTION.0 == WS_CAPTION.0,
                tool_window: ex & WS_EX_TOOLWINDOW.0 != 0,
                own_process: pid == std::process::id(),
                shell: is_shell(h),
                dragging,
            };
            let Some(top) = clamp::clamp_top(win, info.rcMonitor, info.rcWork, flags) else {
                return;
            };
            let now = GetTickCount64();
            if !clamp::rate_ok(self.last_clamp.get(), h, now) {
                return;
            }
            self.last_clamp.set(Some((h.0 as isize, now)));
            let _ = SetWindowPos(
                h,
                None,
                win.left,
                top,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    fn kill(&self, id: usize) {
        // SAFETY: timer on our own window.
        unsafe {
            let _ = KillTimer(Some(self.hwnd), id);
        }
    }

    fn wheel(&self, wparam: WPARAM, lparam: LPARAM) {
        let mut at = POINT {
            x: (lparam.0 & 0xFFFF) as i16 as i32,
            y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
        };
        // SAFETY: the hwnd is ours.
        if !unsafe { ScreenToClient(self.hwnd, &mut at) }.as_bool()
            || self.hit(at.x as f32 / self.scale()) != Some(Item::Volume)
        {
            return;
        }
        let Some(volume) = &self.volume else { return };
        let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as i32;
        let notches = self.wheel.borrow_mut().add(delta);
        // SAFETY: no preconditions.
        let fine = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
        if notches != 0 {
            volume.step(notches as f32 * volume::step(fine));
        }
    }

    fn power(&self, event: u32, lparam: LPARAM) {
        match event {
            PBT_POWERSETTINGCHANGE => {
                if let Some(state) = battery::display_from_lparam(lparam.0) {
                    if crate::activity::display_event(state) {
                        self.activity_changed();
                    }
                    return;
                }
                if let Some(pct) = battery::brightness_from_lparam(lparam.0) {
                    if let Some(prev) = self.brightness.replace(Some(pct)) {
                        if prev != pct {
                            pill::brightness_changed(self.pill.get(), pct);
                        }
                    }
                    if menu::panel::open_tag() == Some(TAG_CONTROL_CENTER) {
                        if let Some(cc) = self.cc_panel.borrow().as_ref() {
                            if let Ok(mut c) = cc.try_borrow_mut() {
                                c.set_system_brightness(pct);
                                menu::panel::update(c.spec());
                            }
                        }
                    }
                    return;
                }
                self.refresh_battery();
                pill::battery_changed(self.pill.get());
                if menu::panel::open_tag() == Some(TAG_BATTERY) {
                    menu::panel::update(panels::battery_spec(self.view.borrow().battery));
                }
            }
            PBT_APMPOWERSTATUSCHANGE => {
                self.refresh_battery();
                pill::battery_changed(self.pill.get());
                if menu::panel::open_tag() == Some(TAG_BATTERY) {
                    menu::panel::update(panels::battery_spec(self.view.borrow().battery));
                }
            }
            PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => self.resume(),
            _ => {}
        }
    }

    /// WM_SETTINGCHANGE: theme, high contrast, wallpaper, or time zone/language.
    fn setting_changed(&self, wparam: WPARAM, lparam: LPARAM) {
        let area = if lparam.0 == 0 {
            String::new()
        } else {
            // SAFETY: this message's lparam (if any) is a NUL-terminated string.
            unsafe { PCWSTR(lparam.0 as *const u16).to_string() }.unwrap_or_default()
        };
        let action = SYSTEM_PARAMETERS_INFO_ACTION(wparam.0 as u32);
        // Windows Settings sends SPI_SETDESKWALLPAPER; "Set as background" in Explorer only sends
        // wParam 0 + "WindowsThemeElement" (measured), so both trigger a read.
        if action == SPI_SETDESKWALLPAPER || area == "WindowsThemeElement" {
            self.sample_wallpaper(WALL_NEW_DELAY_MS, WALL_SAMPLES_NEW);
        }
        if area == "ImmersiveColorSet" || action == SPI_SETHIGHCONTRAST {
            self.restyle();
            self.close_stale_on_theme_change();
        }
        // Time zone, time, or language (day and month names) may have changed.
        self.tick_clock();
    }

    /// System theme/color changed: open panels (except Control Center, which refreshes itself)
    /// and About still use the old look, so they are closed.
    fn close_stale_on_theme_change(&self) {
        if close_panel_on_theme_change(menu::panel::open_tag()) {
            menu::panel::close();
        }
        crate::about::close();
    }

    fn timer(&self, id: usize) {
        match id {
            TIMER_STARTUP => self.finish_startup(),
            TIMER_FULLSCREEN => self.reconcile_fullscreen(),
            TIMER_FS_PENDING => self.fullscreen_pending_timer(),
            TIMER_FS_ENTRY => self.poll_fullscreen_entry(),
            TIMER_WALL => self.wall_tick(),
            TIMER_WIFI_CLOSE => {
                self.kill(TIMER_WIFI_CLOSE);
                let due = menu::panel::open_tag() == Some(TAG_WIFI)
                    && self
                        .wifi_panel
                        .borrow()
                        .as_ref()
                        .and_then(|wp| wp.try_borrow_mut().ok().map(|mut w| w.close_if_due()))
                        .unwrap_or(false);
                if due {
                    menu::panel::close();
                }
            }
            TIMER_CLAMP => {
                self.kill(TIMER_CLAMP);
                self.clamp_foreground();
            }
            TIMER_MAXIMIZED => {
                self.kill(TIMER_MAXIMIZED);
                self.sync_visibility();
                if self.config.borrow().bar.all_monitors {
                    self.sync_monitors();
                }
            }
            TIMER_CLOCK => self.tick_clock(),
            TIMER_INPUT => {
                self.kill(TIMER_INPUT);
                self.refresh_input();
            }
            TIMER_DELIVER => self.deliver(),
            TIMER_STATS => self.tick_stats(),
            TIMER_WEATHER => self.fetch_weather(),
            TIMER_REVEAL => self.reveal_now(),
            TIMER_HIDE_POLL => self.poll_hide(),
            TIMER_HIDE => self.hide_now(),
            _ => {}
        }
    }
}

/// Items that open a dropdown menu when clicked.
fn has_menu(item: Item) -> bool {
    matches!(item, Item::Brand | Item::App | Item::Title(_) | Item::Input)
}

/// Items that open a status panel when clicked.
fn has_panel(item: Item) -> bool {
    matches!(
        item,
        Item::Battery
            | Item::Volume
            | Item::Wifi
            | Item::Bluetooth
            | Item::Control
            | Item::Focus
            | Item::Weather
            | Item::Clock
            | Item::TrayOverflow
            | Item::Search
    )
}

fn tag_of(item: Item) -> Option<usize> {
    match item {
        Item::Brand => Some(TAG_BRAND),
        Item::App => Some(TAG_APP),
        Item::Input => Some(TAG_INPUT),
        Item::Volume => Some(TAG_VOLUME),
        Item::Battery => Some(TAG_BATTERY),
        Item::Wifi => Some(TAG_WIFI),
        Item::Bluetooth => Some(TAG_BLUETOOTH),
        Item::Control => Some(TAG_CONTROL_CENTER),
        Item::Focus => Some(TAG_FOCUS),
        Item::Weather => Some(TAG_WEATHER),
        Item::Clock => Some(TAG_NOTIFICATIONS),
        Item::TrayOverflow => Some(TAG_TRAY),
        Item::Search => Some(TAG_AI),
        Item::Title(i) => Some(TAG_TITLE + i as usize),
        _ => None,
    }
}

/// Menu metrics from config. Default = Classic style; Clear and Frosted use a more compact context menu
/// size (row 24, separator 11) as long as row_height/radius are still the defaults.
fn metrics(m: &crate::config::Menu, look: crate::config::LookStyle) -> Metrics {
    use crate::config::LookStyle;
    let d = Metrics::default();
    let default_row = (m.row_height - d.row).abs() < 0.01;
    let default_radius = (m.radius - d.radius).abs() < 0.01;
    let font = m.font_size.clamp(9.0, 20.0);
    // (row, card radius, highlight radius, highlight inset, top/bottom pad, text x)
    let (row, radius, highlight_radius, highlight_inset, pad, text_x) = match look {
        LookStyle::Classic => (
            m.row_height.clamp(16.0, 40.0),
            m.radius.clamp(0.0, 16.0),
            d.highlight_radius,
            d.highlight_inset,
            d.pad,
            d.text_x,
        ),
        LookStyle::Clear => (
            if default_row {
                24.0
            } else {
                m.row_height.clamp(16.0, 40.0)
            },
            if default_radius {
                14.0
            } else {
                m.radius.clamp(0.0, 16.0)
            },
            8.0,
            5.0,
            5.0,
            14.0,
        ),
        LookStyle::Frosted => (
            if default_row {
                24.0
            } else {
                m.row_height.clamp(16.0, 40.0)
            },
            if default_radius {
                10.0
            } else {
                m.radius.clamp(0.0, 16.0)
            },
            7.0,
            5.5,
            5.5,
            16.0,
        ),
    };
    Metrics {
        row,
        header: (d.header * row / d.row).round(),
        font,
        header_font: (d.header_font * font / d.font).round(),
        radius,
        highlight_radius: highlight_radius.min(radius),
        highlight_inset,
        pad,
        text_x,
        // Clear look: 14 text right margin.
        right_pad: if look == LookStyle::Clear {
            14.0
        } else {
            d.right_pad
        },
        ..d
    }
}

/// Path of the status item order file (same folder as config.toml, so config comments stay intact).
fn load_order(from_config: &[String]) -> Vec<Item> {
    if !from_config.is_empty() {
        return layout::resolve_order(from_config);
    }
    if let Some(text) = crate::persist::read_sibling("order.txt") {
        let names: Vec<String> = text
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .collect();
        if !names.is_empty() {
            return layout::resolve_order(&names);
        }
    }
    layout::resolve_order(&[])
}

/// Items once dragged off the bar: "-name" entries in order.txt.
fn hidden_keys(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c == ',' || c.is_whitespace())
        .filter_map(|s| s.strip_prefix('-'))
}

fn apply_hidden(config: &mut Config) {
    let Some(text) = crate::persist::read_sibling("order.txt") else {
        return;
    };
    for item in hidden_keys(&text).filter_map(layout::item_from_key) {
        hide_item(config, item);
    }
}

fn hide_item(config: &mut Config, item: Item) {
    match item {
        Item::Focus => config.items.focus = crate::config::FocusVisibility::Off,
        Item::Input => config.items.input = false,
        Item::Bluetooth => config.items.bluetooth = false,
        Item::Volume => config.items.volume = false,
        Item::Battery => config.items.battery = false,
        Item::Wifi => config.items.wifi = false,
        Item::Search => config.items.search = false,
        _ => {}
    }
}

fn save_order(order: &[Item], removed: Option<Item>) {
    let previous = crate::persist::read_sibling("order.txt").unwrap_or_default();
    let mut names: Vec<String> = order
        .iter()
        .filter_map(|&i| layout::item_key(i))
        .map(str::to_string)
        .collect();
    let removed = removed.and_then(layout::item_key);
    for key in hidden_keys(&previous).chain(removed) {
        let entry = format!("-{key}");
        if !names.contains(&entry) {
            names.push(entry);
        }
    }
    let _ = crate::persist::save_sibling("order.txt", &names.join(","));
}

fn syscommand(h: HWND, command: u32) {
    // SAFETY: message without pointers; handled by that app's DefWindowProc.
    unsafe {
        let _ = PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM(command as usize), LPARAM(0));
    }
}

fn is_shell(h: HWND) -> bool {
    let mut buffer = [0u16; 64];
    // SAFETY: local buffer.
    let n = unsafe { GetClassNameW(h, &mut buffer) }.max(0) as usize;
    let class = String::from_utf16_lossy(&buffer[..n]);
    SHELL_CLASSES.contains(&class.as_str())
}

/// Sleep and lock happen at once. Restart, shut down, and sign out go through a glass confirmation
/// alert (`menu::alert`), or run directly when `[power] confirm = false`.
fn power_action(bar: &Bar, p: Power) {
    let kind = match p {
        Power::Sleep => return session::sleep(),
        Power::Lock => return session::lock(),
        Power::Restart => PowerKind::Restart,
        Power::ShutDown => PowerKind::ShutDown,
        Power::SignOut => PowerKind::SignOut,
    };
    let config = bar.config.borrow();
    if !config.power.confirm {
        drop(config);
        return SystemPower.run(kind);
    }
    let look = theme::panel_look(
        &bar.theme.get(),
        &config.appearance,
        &config.menu,
        bar.saver(),
    );
    let req = menu::alert::Request {
        kind,
        timeout_s: config.power.confirm_timeout_s,
        look,
        font: config.text.font.clone(),
        font_size: config.menu.font_size,
        backend: Rc::new(SystemPower),
    };
    drop(config);
    if !menu::alert::open(&bar.gpu, req) {
        // Alert failed to create: fall back to the built-in message box so the action stays usable.
        let text = match kind {
            PowerKind::Restart => "Are you sure you want to restart your computer now?",
            PowerKind::ShutDown => "Are you sure you want to shut down your computer now?",
            PowerKind::SignOut => "Are you sure you want to quit all applications and log out now?",
        };
        if system::confirm(text) {
            SystemPower.run(kind);
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let default = |w: WPARAM| DefWindowProcW(hwnd, msg, w, lparam);
    // SAFETY: the pointer is set by `run` and cleared before the Box is dropped.
    let Some(bar) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Bar).as_ref() else {
        return default(wparam);
    };
    match msg {
        WM_APPBAR => {
            match wparam.0 as u32 {
                ABN_POSCHANGED => bar.place("abn_poschanged"),
                // Fullscreen app (game, video): the bar steps back, then rises again.
                ABN_FULLSCREENAPP => bar.on_abn_fullscreen(lparam.0 != 0),
                _ => {}
            }
            LRESULT(0)
        }
        WM_MOVED => {
            SetTimer(Some(hwnd), TIMER_MAXIMIZED, MAXIMIZED_MS, None);
            LRESULT(0)
        }
        WM_VIEW_DEFERRED => {
            bar.apply_deferred_view();
            LRESULT(0)
        }
        WM_CORNER_WINDOW => {
            // Only a window that is actually hiding corners (the same thread may own other windows,
            // e.g. tooltips).
            let w = HWND(wparam.0 as *mut _);
            if bar.corner_watch.borrow().iter().any(|(x, _)| *x == w) {
                bar.sync_corner_fullscreen();
            }
            LRESULT(0)
        }
        WM_FOREGROUND => {
            bar.reconcile_fullscreen();
            bar.enter_fullscreen_on_foreground();
            bar.sync_secondary_fullscreen();
            bar.sync_corner_fullscreen();
            bar.raise_corners();
            bar.sync_start_peek();
            if bar.config.borrow().bar.keep_windows_below {
                // Re-arm a one-shot timer: bursts of events are coalesced.
                SetTimer(Some(hwnd), TIMER_CLAMP, CLAMP_MS, None);
            }
            bar.refresh_app();
            LRESULT(0)
        }
        WM_VOLUME => {
            bar.refresh_volume();
            pill::volume_changed(bar.pill.get());
            if menu::panel::is_open() {
                if let Some(sp) = bar.sound_panel.borrow().as_ref() {
                    // try_: the panel may be holding this state (COM calls inside it
                    // can pump messages); a double borrow would kill the process.
                    if let Ok(mut state) = sp.try_borrow_mut() {
                        state.refresh_volume();
                        menu::panel::update(state.spec());
                    }
                }
                if let Some(cc) = bar.cc_panel.borrow().as_ref() {
                    if let Ok(state) = cc.try_borrow() {
                        menu::panel::update(state.spec());
                    }
                }
            }
            LRESULT(0)
        }
        WM_AUDIO_DEVICE => {
            if wparam.0 == 0 {
                if let Some(v) = &bar.volume {
                    v.rebind();
                }
                bar.refresh_volume();
                pill::audio_device_changed(bar.pill.get());
            }
            if menu::panel::is_open() {
                if let Some(sp) = bar.sound_panel.borrow().as_ref() {
                    // try_: the panel may be holding this state (COM calls inside it
                    // can pump messages); a double borrow would kill the process.
                    if let Ok(mut state) = sp.try_borrow_mut() {
                        state.refresh_all();
                        menu::panel::update(state.spec());
                    }
                }
                if let Some(cc) = bar.cc_panel.borrow().as_ref() {
                    if let Ok(mut state) = cc.try_borrow_mut() {
                        state.refresh_audio();
                        menu::panel::update(state.spec());
                    }
                }
            }
            LRESULT(0)
        }
        WM_NETWORK => {
            let code = wparam.0;
            bar.change(move |v| v.net = network::decode(code));
            if menu::panel::open_tag() == Some(TAG_CONTROL_CENTER) {
                if let Some(cc) = bar.cc_panel.borrow().as_ref() {
                    if let Ok(mut c) = cc.try_borrow_mut() {
                        c.refresh_radios();
                        menu::panel::update(c.spec());
                    }
                }
            }
            LRESULT(0)
        }
        WM_WALLPAPER => {
            bar.set_wallpaper(wparam.0 as f32 / 1000.0);
            LRESULT(0)
        }
        WM_WALL_SAMPLE => {
            bar.wall_sampled(wparam.0);
            LRESULT(0)
        }
        WM_MENU_READY => {
            bar.real_ready(wparam.0);
            LRESULT(0)
        }
        WM_PRIVACY => {
            let p = privacy::Privacy::decode(wparam.0);
            bar.change(move |v| v.privacy = p);
            pill::privacy_changed(bar.pill.get(), p);
            LRESULT(0)
        }
        WM_RADIO_DONE => {
            if menu::panel::open_tag() == Some(wparam.0) {
                if wparam.0 == TAG_WIFI {
                    if let Some(wp) = bar.wifi_panel.borrow().as_ref() {
                        if let Ok(mut w) = wp.try_borrow_mut() {
                            w.refresh();
                            menu::panel::update(w.spec());
                            if let Some(ms) = w.take_close_delay() {
                                SetTimer(Some(hwnd), TIMER_WIFI_CLOSE, ms, None);
                            }
                        }
                    }
                } else if wparam.0 == TAG_BLUETOOTH {
                    if let Some(bp) = bar.bt_panel.borrow().as_ref() {
                        if let Ok(mut b) = bp.try_borrow_mut() {
                            b.refresh();
                            menu::panel::update(b.spec());
                        }
                    }
                } else if wparam.0 == TAG_CONTROL_CENTER {
                    if let Some(cc) = bar.cc_panel.borrow().as_ref() {
                        if let Ok(mut c) = cc.try_borrow_mut() {
                            c.refresh_radios();
                            menu::panel::update(c.spec());
                        }
                    }
                }
            }
            network::refresh();
            LRESULT(0)
        }
        WM_BRIGHTNESS_READY => {
            if menu::panel::open_tag() == Some(TAG_CONTROL_CENTER) {
                if let Some(cc) = bar.cc_panel.borrow().as_ref() {
                    if let Ok(mut c) = cc.try_borrow_mut() {
                        c.refresh_brightness();
                        menu::panel::update(c.spec());
                    }
                }
            }
            LRESULT(0)
        }
        WM_AI_USAGE => {
            bar.update_ai_bar();
            LRESULT(0)
        }
        WM_WEATHER => {
            bar.refresh_weather_view();
            LRESULT(0)
        }
        pill::WM_LYRICS_CHANGED => {
            let line = pill::current_lyric();
            bar.change(|v| v.lyric = line);
            LRESULT(0)
        }
        pill::WM_OPEN_NC => {
            // Clock in the notch clicked: Notification Center on the main bar (like clicking the bar clock).
            // A second click closes NC. The pill never activates (WS_EX_NOACTIVATE), so the panel does not
            // close itself from that click: check the tag of the open panel.
            let tag = tag_of(Item::Clock);
            if tag.is_some() && menu::panel::open_tag() == tag {
                menu::panel::close();
            } else if !tag.is_some_and(menu::panel::recently_closed) {
                bar.anchor_hwnd.set(bar.hwnd);
                bar.open_panel(Item::Clock);
            }
            LRESULT(0)
        }
        pill::WM_OPEN_SETTINGS => {
            let cfg = bar.config.borrow();
            crate::settings::open(bar.hwnd, WM_RELOAD_CONFIG, &bar.gpu, &cfg);
            LRESULT(0)
        }
        WM_GEOCODE => {
            let panel = bar.weather_panel.borrow().clone();
            if let Some(p) = panel {
                if let Ok(mut p) = p.try_borrow_mut() {
                    if p.on_geo_done(wparam.0 as u64)
                        && menu::panel::open_tag() == Some(TAG_WEATHER)
                    {
                        menu::panel::update(p.spec());
                    }
                }
            }
            LRESULT(0)
        }
        WM_WEATHER_SAVED => {
            // Weather section only: no apply()/place()/reconfigure, open panels are undisturbed.
            if let Ok(fresh) = crate::config::Config::load() {
                bar.config.borrow_mut().weather = fresh.weather;
            }
            system::weather::clear();
            bar.fetch_weather();
            bar.refresh_weather_view();
            LRESULT(0)
        }
        WM_CC_SAVED => {
            // control_center section only: no apply()/place()/reconfigure, open panels are undisturbed.
            if let Ok(fresh) = crate::config::Config::load() {
                bar.config.borrow_mut().control_center = fresh.control_center;
            }
            LRESULT(0)
        }
        WM_RELOAD_CONFIG => {
            bar.reload();
            LRESULT(0)
        }
        menu::WM_MENU_DONE => {
            pill::ensure_above(bar.pill.get(), hwnd);
            bar.menu_done(wparam.0);
            LRESULT(0)
        }
        menu::WM_MENU_ZONE => {
            bar.menu_zone(wparam.0);
            LRESULT(0)
        }
        menu::WM_MENU_BAR => {
            bar.menu_bar_click(wparam.0 as i32, lparam.0 as i32);
            LRESULT(0)
        }
        menu::WM_MENU_TRAVEL => {
            bar.menu_travel(wparam.0 != 0);
            LRESULT(0)
        }
        menu::panel::WM_PANEL_DONE => {
            pill::ensure_above(bar.pill.get(), hwnd);
            bar.panel_done();
            LRESULT(0)
        }
        WM_TIMER => {
            bar.timer(wparam.0);
            LRESULT(0)
        }
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEMOVE if bar.startup.get() => LRESULT(0),
        pill::WM_HELLO_DONE => {
            bar.finish_startup();
            LRESULT(0)
        }
        m if m == frame::message() => {
            frame::ack(hwnd);
            bar.reveal_tick();
            bar.fade_tick();
            LRESULT(0)
        }
        // The bar has WS_EX_NOACTIVATE, but DefWindowProc still activates it on click and
        // lifts it above the pill (cause of the halo). Mouse input still arrives; menus and panels hold their
        // own capture, so close-on-outside-click does not depend on bar activation.
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONDOWN => {
            bar.button_down(bar.client_x(lparam));
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            bar.mouse_move(lparam);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            bar.button_up(bar.client_x(lparam));
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            if bar.reorder.get().is_some() {
                bar.finish_reorder(false);
            }
            LRESULT(0)
        }
        secondary::WM_EDGE_ENTER => {
            if bar.hidden_mode.get() && !bar.revealed.get() {
                SetTimer(Some(hwnd), TIMER_REVEAL, REVEAL_MS, None);
            }
            LRESULT(0)
        }
        secondary::WM_EDGE_LEAVE => {
            bar.kill(TIMER_REVEAL);
            LRESULT(0)
        }
        secondary::WM_SEC_DOWN => {
            bar.sec_down(HWND(wparam.0 as *mut _), lparam.0 as i32);
            LRESULT(0)
        }
        secondary::WM_SEC_UP => {
            bar.sec_up(HWND(wparam.0 as *mut _), lparam.0 as i32);
            LRESULT(0)
        }
        secondary::WM_SEC_CONTEXT => {
            bar.sec_context(HWND(wparam.0 as *mut _), lparam);
            LRESULT(0)
        }
        secondary::WM_SEC_APPBAR => {
            bar.sync_monitors();
            LRESULT(0)
        }
        secondary::WM_SEC_FULLSCREEN => {
            bar.sync_secondary_fullscreen();
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            bar.wheel(wparam, lparam);
            LRESULT(0)
        }
        WM_CONTEXTMENU => {
            bar.context_menu(lparam);
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            bar.power(wparam.0 as u32, lparam);
            LRESULT(1)
        }
        WM_SETTINGCHANGE => {
            bar.setting_changed(wparam, lparam);
            default(wparam)
        }
        WM_WTSSESSION_CHANGE => {
            if crate::activity::session_event(wparam.0 as u32) {
                bar.activity_changed();
            }
            if wparam.0 as u32 == WTS_SESSION_UNLOCK_EVENT {
                bar.sample_wallpaper_after(1000);
            }
            LRESULT(0)
        }
        WM_TIMECHANGE => {
            bar.tick_clock();
            default(wparam)
        }
        WM_DWMCOLORIZATIONCOLORCHANGED | WM_SYSCOLORCHANGE | WM_THEMECHANGED => {
            bar.restyle();
            bar.close_stale_on_theme_change();
            if menu::panel::open_tag() == Some(TAG_CONTROL_CENTER) {
                if let Some(cc) = bar.cc_panel.borrow().as_ref() {
                    if let Ok(mut c) = cc.try_borrow_mut() {
                        c.refresh_theme();
                        menu::panel::update(c.spec());
                    }
                }
            }
            default(wparam)
        }
        WM_INPUTLANGCHANGE => {
            bar.refresh_input();
            default(wparam)
        }
        WM_ACTIVATE => {
            bar.appbar.activate();
            default(wparam)
        }
        WM_WINDOWPOSCHANGED => {
            // SAFETY: this message's lparam always points to a WINDOWPOS.
            let pos = &*(lparam.0 as *const WINDOWPOS);
            if !pos.flags.contains(SWP_NOZORDER) {
                let topmost = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
                pill::follow(bar.pill.get(), topmost);
                // Open menus and panels always stay above the bar and pill.
                menu::raise();
                menu::panel::raise();
            }
            if GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 {
                pill::ensure_above(bar.pill.get(), hwnd);
            }
            bar.appbar.window_pos_changed();
            default(wparam)
        }
        // Mica fades on inactive windows; the bar is always treated as active.
        WM_NCACTIVATE => default(WPARAM(1)),
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            menu::close();
            menu::panel::close();
            bar.sync_visibility();
            if !bar.hidden_mode.get() {
                bar.place("displaychange");
            } else if !bar.revealed.get() {
                if let Some(edge) = &bar.edge {
                    edge.show(appbar::primary_monitor());
                }
            }
            bar.sync_monitors();
            bar.sample_wallpaper_after(800);
            LRESULT(0)
        }
        WM_PAINT => {
            let _ = ValidateRect(Some(hwnd), None);
            bar.draw();
            LRESULT(0)
        }
        // Logoff/shutdown: the process may be killed without WM_DESTROY.
        WM_ENDSESSION if wparam.0 != 0 => {
            system::suppress::stop();
            system::trayui::restore_overflow();
            bar.secondaries.borrow_mut().clear();
            bar.appbar.remove();
            appbar::release();
            LRESULT(0)
        }
        WM_DESTROY => {
            menu::close();
            menu::panel::close();
            // SAFETY: registered for this hwnd when it was created.
            let _ = WTSUnRegisterSessionNotification(hwnd);
            bar.kill(TIMER_DELIVER);
            bar.kill(TIMER_STATS);
            bar.kill(TIMER_WEATHER);
            system::suppress::stop();
            system::trayui::restore_overflow();
            crate::settings::close();
            crate::about::close();
            bar.kill(TIMER_REVEAL);
            bar.kill(TIMER_HIDE_POLL);
            bar.kill(TIMER_HIDE);
            bar.kill(TIMER_MAXIMIZED);
            bar.move_hooks.borrow_mut().take();
            bar.secondaries.borrow_mut().clear();
            pill::destroy(bar.pill.get());
            bar.appbar.remove();
            appbar::release();
            let _ = DeregisterShellHookWindow(hwnd);
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ if msg == bar.shell_hook => {
            if wparam.0 as u32 == HSHELL_LANGUAGE {
                bar.refresh_input();
            }
            LRESULT(0)
        }
        _ if msg == bar.taskbar_created => {
            bar.appbar.forget();
            for sec in bar.secondaries.borrow().iter() {
                sec.appbar.forget();
            }
            if !bar.hidden_mode.get() {
                bar.appbar.register(WM_APPBAR);
                bar.place("taskbar_created");
            }
            bar.sync_monitors();
            let _ = DeregisterShellHookWindow(hwnd);
            let _ = RegisterShellHookWindow(hwnd);
            bar.refresh_app();
            LRESULT(0)
        }
        _ => default(wparam),
    }
}

/// Does the new config change the panel look, scale, or font? (style, theme, background, transparency,
/// or menu.) Panels and About use those values from when they opened, so these changes close them.
fn panel_style_changed(old: &Config, new: &Config) -> bool {
    let (a, b) = (&old.appearance, &new.appearance);
    a.look != b.look
        || a.theme != b.theme
        || a.backdrop != b.backdrop
        || a.color != b.color
        || a.opacity != b.opacity
        || a.transparency != b.transparency
        || a.reduce_transparency != b.reduce_transparency
        || old.menu != new.menu
}

/// System theme change: close open panels except Control Center (it reloads its theme
/// itself, and its Dark Mode tile triggers this change).
fn close_panel_on_theme_change(open_tag: Option<usize>) -> bool {
    open_tag.is_some_and(|t| t != TAG_CONTROL_CENTER)
}

#[cfg(test)]
mod place_tests {
    use super::*;

    #[test]
    fn skips_when_rect_unchanged_and_keeps_z_when_changed() {
        assert_eq!(place_flags(true, true, false, false), None);
        assert_eq!(
            place_flags(true, true, false, true),
            Some(SWP_NOACTIVATE | SWP_NOZORDER)
        );
    }

    #[test]
    fn still_claims_top_on_real_transitions_or_when_not_topmost() {
        assert_eq!(place_flags(true, true, true, false), Some(SWP_NOACTIVATE));
        assert_eq!(place_flags(false, true, false, true), Some(SWP_NOACTIVATE));
        assert_eq!(place_flags(true, false, false, false), Some(SWP_NOACTIVATE));
    }

    #[test]
    fn only_expected_reasons_are_transitions() {
        for r in ["show", "reveal", "resume", "taskbar_created"] {
            assert!(place_is_transition(r), "{r}");
        }
        for r in ["apply", "abn_poschanged", "displaychange"] {
            assert!(!place_is_transition(r), "{r}");
        }
    }

    #[test]
    fn panel_style_change_detection() {
        let base = Config::default();
        assert!(!panel_style_changed(&base, &Config::default()));
        let mut c = Config::default();
        c.appearance.look = crate::config::LookStyle::Clear;
        assert!(panel_style_changed(&base, &c));
        let mut c = Config::default();
        c.appearance.theme = if base.appearance.theme == crate::config::Theme::Dark {
            crate::config::Theme::Light
        } else {
            crate::config::Theme::Dark
        };
        assert!(panel_style_changed(&base, &c));
        let mut c = Config::default();
        c.menu.font_size += 1.0;
        assert!(panel_style_changed(&base, &c));
        // Bar settings that do not affect the panel do not close it.
        let mut c = Config::default();
        c.bar.height += 4;
        assert!(!panel_style_changed(&base, &c));
    }

    #[test]
    fn theme_change_closes_every_panel_except_control_center() {
        assert!(!close_panel_on_theme_change(None));
        assert!(!close_panel_on_theme_change(Some(TAG_CONTROL_CENTER)));
        assert!(close_panel_on_theme_change(Some(TAG_WIFI)));
    }
}
