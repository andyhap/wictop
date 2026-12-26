//! Own dropdown menu engine (replaces Win32 popup menus), used by every bar menu.
//!
//! Each level (main menu, submenu) is a topmost popup window with DWM blur behind a rounded card, a
//! color layer, a 1 px edge, and a shadow (see `host` and `draw`). The main menu becomes the foreground
//! window and holds mouse capture while open, so all moves, clicks, and keys arrive here without hooks:
//! a click outside closes it (and is not passed on), a click on the bar is passed to the bar, and hovering
//! another title on the bar asks the bar to switch menus.
//!
//! There are no timers while closed; while open only one-shot timers (submenu delay, choice blink, fade)
//! and edge scrolling while the cursor rests in an arrow zone. Windows and surfaces are released when the
//! menu closes.
//!
//! The owner (the bar) receives `WM_MENU_*` messages through PostMessage, so there are no nested
//! callbacks.

pub mod alert;
pub mod anim;
pub(crate) mod draw;
mod glass;
mod host;
pub mod model;
pub mod panel;
pub mod textedit;
pub mod widgets;

use std::cell::{OnceCell, RefCell};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MonitorFromPoint, ValidateRect, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, ReleaseCapture, SetCapture, VIRTUAL_KEY, VK_DOWN, VK_END, VK_ESCAPE, VK_F10,
    VK_HOME, VK_LEFT, VK_MENU, VK_RETURN, VK_RIGHT, VK_SPACE, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use self::draw::{Card, Fonts};
use self::host::{Composer, Host};
use self::model::Layout;
pub use self::model::{Menu, Metrics, Rect, Row};
use crate::motion::Motion;
use crate::render::Gpu;
use crate::theme::MenuLook;

/// Menu closed. wparam = chosen row id, 0 = closed without a choice.
pub const WM_MENU_DONE: u32 = WM_APP + 40;
/// Cursor hovers another zone (a bar title). wparam = zone tag.
pub const WM_MENU_ZONE: u32 = WM_APP + 41;
/// Click on the bar while the menu is open. wparam = x, lparam = y (screen pixels).
pub const WM_MENU_BAR: u32 = WM_APP + 42;
/// Left/right arrow in the main menu: move to the adjacent title. wparam = 1 right, 0 left.
pub const WM_MENU_TRAVEL: u32 = WM_APP + 43;

const CLASS: PCWSTR = w!("WictopMenu");
const TIMER_OPEN: usize = 1;
const TIMER_CLOSE: usize = 2;
const TIMER_SCROLL: usize = 3;
const TIMER_BLINK: usize = 4;
const TIMER_FADE: usize = 5;
const TIMER_GHOST: usize = 6;
/// A submenu opens after this long hovered and closes after this long left.
const OPEN_MS: u32 = 140;
const CLOSE_MS: u32 = 260;
/// Edge scroll: one row per step.
const SCROLL_MS: u32 = 50;
/// The choice blinks (off, on), then the menu fades.
const BLINK_MS: u32 = 50;
const FADE_MS: u32 = 160;
/// Mouse wheel: rows per notch.
const WHEEL_ROWS: f32 = 3.0;

/// Request to open a menu.
pub struct Request {
    /// Receiver of the `WM_MENU_*` messages.
    pub owner: HWND,
    pub menu: Menu,
    /// Top-left corner of the card (screen pixels): left edge of the title highlight, bottom of the bar.
    pub x: i32,
    pub y: i32,
    /// Zones that switch menus when hovered (bar titles), with their tags.
    pub zones: Vec<(Rect, usize)>,
    /// This menu's zone tag (triggers nothing).
    pub tag: usize,
    /// Clicks here are passed to the owner.
    pub bar: Rect,
    pub look: MenuLook,
    pub metrics: Metrics,
    pub font: String,
    /// Opened from the keyboard: the first row is highlighted right away.
    pub keyboard: bool,
    /// Window that gets the foreground back when the menu closes (while the menu is still foreground, so
    /// Windows allows it). Not used if another app has taken focus.
    pub restore: HWND,
}

struct Level {
    hwnd: HWND,
    menu: Menu,
    layout: Layout,
    /// Card on screen (pixels).
    card: Rect,
    /// Visible card height (logical pixels).
    view: f32,
    offset: f32,
    hover: Option<usize>,
    /// Row in the parent level that opened this level.
    parent: usize,
    host: Option<Host>,
    shadow_dirty: bool,
    /// Main menu (attached under the bar).
    root: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Open,
    /// Choice blink: step 0 off, 1 on.
    Blink(u8),
    Fading,
}

/// Continue or close the session after handling input.
#[derive(PartialEq, Eq)]
enum Flow {
    Keep,
    Dismiss,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Spot {
    Row(usize, Option<usize>),
    ScrollUp(usize),
    ScrollDown(usize),
    Zone(usize),
    Bar,
    Outside,
}

struct Session {
    owner: HWND,
    gpu: Gpu,
    levels: Vec<Level>,
    scale: f32,
    /// Monitor work area (screen pixels).
    area: Rect,
    zones: Vec<(Rect, usize)>,
    tag: usize,
    /// Tag already requested through WM_MENU_ZONE (so it is not sent repeatedly).
    asked: Option<usize>,
    bar: Rect,
    restore: HWND,
    look: MenuLook,
    /// Size including `margin`, rounded to physical pixels.
    metrics: Metrics,
    fonts: Fonts,
    phase: Phase,
    chosen: (u32, usize, usize),
    pending_open: Option<(usize, usize)>,
    /// Level to keep when TIMER_CLOSE fires (deeper ones are closed).
    pending_close: Option<usize>,
    /// Edge scroll in progress: (level, direction).
    scrolling: Option<(usize, f32)>,
}

struct MenuGhost {
    hwnd: HWND,
    _host: Host,
}

thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
    static GHOSTS: RefCell<Vec<MenuGhost>> = const { RefCell::new(Vec::new()) };
    /// Inner None = compositor unavailable (use the fallback path without blur).
    static COMPOSER: OnceCell<Option<Composer>> = const { OnceCell::new() };
}

fn drop_ghosts() {
    let list = GHOSTS.with_borrow_mut(std::mem::take);
    for g in list {
        // SAFETY: our own window.
        unsafe {
            let _ = KillTimer(Some(g.hwnd), TIMER_GHOST);
            drop(g._host);
            let _ = DestroyWindow(g.hwnd);
        }
    }
}

fn with_composer<R>(gpu: &Gpu, f: impl FnOnce(Option<&Composer>) -> R) -> R {
    COMPOSER.with(|c| f(c.get_or_init(|| Composer::new(gpu).ok()).as_ref()))
}

fn register() {
    thread_local! { static DONE: OnceCell<()> = const { OnceCell::new() }; }
    DONE.with(|d| {
        d.get_or_init(|| {
            // SAFETY: ordinary class registration.
            unsafe {
                let Ok(module) = GetModuleHandleW(None) else {
                    return;
                };
                let class = WNDCLASSW {
                    lpfnWndProc: Some(wndproc),
                    hInstance: module.into(),
                    lpszClassName: CLASS,
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    ..Default::default()
                };
                RegisterClassW(&class);
            }
        });
    });
}

/// Open a menu, or replace the contents of the open main menu (its window is reused, so switching titles
/// does not flicker or lose capture). false if creation failed.
pub fn open(gpu: &Gpu, request: Request) -> bool {
    register();
    drop_ghosts();
    let replaced = SESSION.with_borrow_mut(|slot| {
        if let Some(s) = slot.as_mut().filter(|s| s.phase == Phase::Open) {
            s.replace(request);
            return None;
        }
        // An old menu still fading is closed right away.
        if let Some(old) = slot.take() {
            old.destroy();
        }
        Some(request)
    });
    let Some(request) = replaced else {
        return true;
    };
    let session = Session::new(gpu, request);
    let ok = session.is_some();
    // Created outside the borrow: nested messages from CreateWindow/SetCapture fall to the default.
    SESSION.with_borrow_mut(|slot| *slot = session);
    if ok {
        SESSION.with_borrow_mut(|slot| {
            if let Some(s) = slot {
                s.activate();
            }
        });
    }
    ok
}

/// Close without a choice (the owner still gets WM_MENU_DONE with 0).
pub fn close() {
    let session = SESSION.with_borrow_mut(|slot| slot.take());
    if let Some(s) = session {
        finish(s, true);
    }
}

/// Release the session: restore focus (if `restore`), run the close animation (or destroy), and notify
/// the owner immediately.
fn finish(mut s: Session, restore: bool) {
    let notify = s.phase != Phase::Fading;
    if restore && notify {
        s.give_back();
    }
    let owner = s.owner;
    if notify && !crate::motion::reduced() {
        s.stop_timers();
        // SAFETY: our own capture.
        unsafe {
            if GetCapture() == s.root() {
                let _ = ReleaseCapture();
            }
        }
        let m_px = s.px(s.metrics.margin) as f32;
        let gpu = s.gpu.clone();
        let motion = Motion::panel(s.look.glass);
        for mut level in s.levels.drain(..).rev() {
            let hwnd = level.hwnd;
            if let Some(host) = level.host.take() {
                let anchor = (m_px + level.card.width() as f32 / 2.0, m_px);
                let started = with_composer(&gpu, |c| host.close_anim(c, anchor, &motion));
                if started {
                    // SAFETY: our own window; click-through while fading.
                    unsafe {
                        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
                        SetWindowLongW(
                            hwnd,
                            GWL_EXSTYLE,
                            ex | (WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0) as i32,
                        );
                        SetTimer(Some(hwnd), TIMER_GHOST, motion.fade_out.ms + 20, None);
                    }
                    GHOSTS.with_borrow_mut(|g| g.push(MenuGhost { hwnd, _host: host }));
                    continue;
                }
                drop(host);
            }
            // SAFETY: our own window.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    } else {
        s.destroy();
    }
    if notify {
        post(owner, WM_MENU_DONE, 0, 0);
    }
}

pub fn is_open() -> bool {
    SESSION.with(|slot| {
        slot.try_borrow()
            .map(|s| s.as_ref().is_some_and(|s| s.phase != Phase::Fading))
            .unwrap_or(true)
    })
}

/// Raise all menu windows to the top of the topmost stack (called after the bar/pill reorders).
pub fn raise() {
    SESSION.with(|slot| {
        if let Ok(slot) = slot.try_borrow() {
            for level in slot.iter().flat_map(|s| s.levels.iter()) {
                // SAFETY: our own window.
                unsafe {
                    let _ = SetWindowPos(
                        level.hwnd,
                        Some(HWND_TOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
        }
    });
}

/// Make `hwnd` the foreground window. Usually allowed at once (a click on the bar or a key in the menu is
/// the last input). If Windows refuses (e.g. the menu was opened by another program's message), briefly
/// attach to the foreground thread's input queue, then detach; without foreground status the menu gets no
/// keyboard or outside clicks, and the app does not get its focus back.
fn bring_to_front(hwnd: HWND) {
    // SAFETY: AttachThreadInput is always detached again; a window that is already gone just fails.
    unsafe {
        if SetForegroundWindow(hwnd).as_bool() {
            return;
        }
        let ours = GetCurrentThreadId();
        let front = GetForegroundWindow();
        let theirs = if front.is_invalid() {
            0
        } else {
            GetWindowThreadProcessId(front, None)
        };
        let theirs = if theirs == 0 || theirs == ours {
            GetWindowThreadProcessId(hwnd, None)
        } else {
            theirs
        };
        if theirs != 0 && theirs != ours && AttachThreadInput(ours, theirs, true).as_bool() {
            let _ = SetForegroundWindow(hwnd);
            let _ = AttachThreadInput(ours, theirs, false);
        }
    }
}

fn post(hwnd: HWND, message: u32, wparam: usize, lparam: isize) {
    // SAFETY: message with no pointers.
    unsafe {
        let _ = PostMessageW(Some(hwnd), message, WPARAM(wparam), LPARAM(lparam));
    }
}

/// DPI scale and work area of the monitor at point (x, y).
fn monitor_at(x: i32, y: i32) -> (f32, Rect) {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let (mut dpi, mut unused) = (96u32, 96u32);
    // SAFETY: the out structs are fully sized.
    unsafe {
        let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let _ = GetMonitorInfoW(monitor, &mut info);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut unused);
    }
    let r = info.rcWork;
    (
        dpi.max(96) as f32 / 96.0,
        Rect {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        },
    )
}

impl Session {
    fn new(gpu: &Gpu, r: Request) -> Option<Self> {
        let (scale, area) = monitor_at(r.x, r.y);
        let mut metrics = r.metrics;
        metrics.margin = (metrics.margin * scale).round() / scale;
        let fonts = Fonts::new(&r.font, &metrics).ok()?;
        let mut session = Self {
            owner: r.owner,
            gpu: gpu.clone(),
            levels: Vec::new(),
            scale,
            area,
            zones: r.zones,
            tag: r.tag,
            asked: None,
            bar: r.bar,
            restore: r.restore,
            look: r.look,
            metrics,
            fonts,
            phase: Phase::Open,
            chosen: (0, 0, 0),
            pending_open: None,
            pending_close: None,
            scrolling: None,
        };
        let (layout, card, view) = session.place_root(&r.menu, r.x, r.y);
        let hover = if r.keyboard {
            model::step(&r.menu, None, 1)
        } else {
            None
        };
        let level = session.create_level(r.menu, layout, card, view, 0, hover)?;
        session.levels.push(level);
        Some(session)
    }

    /// The main window becomes foreground and holds mouse capture.
    fn activate(&self) {
        let root = self.root();
        bring_to_front(root);
        // SAFETY: our own window, on this thread.
        unsafe {
            SetCapture(root);
        }
    }

    fn root(&self) -> HWND {
        self.levels[0].hwnd
    }

    /// Bring the app window back to the foreground, only if our menu is still foreground.
    fn give_back(&self) {
        // SAFETY: the window may already be gone; the call just fails.
        unsafe {
            if GetForegroundWindow() == self.root() && IsWindow(Some(self.restore)).as_bool() {
                bring_to_front(self.restore);
            }
        }
    }

    fn px(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    fn layout(&self, menu: &Menu) -> Layout {
        model::layout(menu, &self.metrics, &|t, f| self.fonts.measure(t, f))
    }

    fn place_root(&self, menu: &Menu, x: i32, y: i32) -> (Layout, Rect, f32) {
        let layout = self.layout(menu);
        let size = (self.px(layout.width), self.px(layout.height));
        let card = model::place_root(x, y, size, self.area, self.px(self.metrics.edge));
        let view = card.height() as f32 / self.scale;
        (layout, card, view)
    }

    /// Window (x, y, w, h) in screen pixels for card `card`.
    fn window_rect(&self, card: Rect) -> (i32, i32, i32, i32) {
        let m = self.px(self.metrics.margin);
        (
            card.left - m,
            card.top - m,
            card.width() + 2 * m,
            card.height() + 2 * m,
        )
    }

    fn create_level(
        &self,
        menu: Menu,
        layout: Layout,
        card: Rect,
        view: f32,
        parent: usize,
        hover: Option<usize>,
    ) -> Option<Level> {
        let root = self.levels.is_empty();
        let (x, y, w, h) = self.window_rect(card);
        let mut ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP;
        if !root {
            ex |= WS_EX_NOACTIVATE;
        }
        // SAFETY: the class is registered; window with no data pointer.
        let hwnd = unsafe {
            let module = GetModuleHandleW(None).ok()?;
            CreateWindowExW(
                ex,
                CLASS,
                w!("wictop menu"),
                WS_POPUP,
                x,
                y,
                w,
                h,
                None,
                None,
                Some(module.into()),
                None,
            )
            .ok()?
        };
        let host = with_composer(&self.gpu, |c| {
            Host::new(c, &self.gpu, hwnd, self.look.glass).ok()
        });
        let offset = layout
            .offsets(view, self.metrics.scroll_zone, self.metrics.pad)
            .0;
        let mut level = Level {
            hwnd,
            menu,
            layout,
            card,
            view,
            offset,
            hover,
            parent,
            host,
            shadow_dirty: true,
            root,
        };
        if let Some(i) = hover {
            level.offset = level.layout.reveal(
                i,
                level.offset,
                view,
                self.metrics.scroll_zone,
                self.metrics.pad,
            );
        }
        self.arrange(&mut level);
        self.paint(&mut level);
        if !crate::motion::reduced() {
            let m_px = self.px(self.metrics.margin) as f32;
            with_composer(&self.gpu, |c| {
                if let Some(h) = level.host.as_ref() {
                    if root {
                        let anchor = (m_px + level.card.width() as f32 / 2.0, m_px);
                        h.open_anim(c, anchor, &Motion::panel(self.look.glass));
                    } else {
                        let parent_left = self.levels.last().map_or(card.left, |p| p.card.left);
                        let from_left = card.left >= parent_left;
                        let anchor_x = if from_left {
                            m_px
                        } else {
                            m_px + level.card.width() as f32
                        };
                        let anchor = (anchor_x, m_px + level.card.height() as f32 * 0.25);
                        let slide_x = if from_left { -5.0 } else { 5.0 } * self.scale;
                        h.open_submenu_anim(c, anchor, slide_x);
                    }
                }
            });
        }
        let mut flags = SWP_SHOWWINDOW;
        if !root {
            flags |= SWP_NOACTIVATE;
        }
        // SAFETY: our own window.
        unsafe {
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, w, h, flags);
        }
        Some(level)
    }

    fn arrange(&self, level: &mut Level) {
        let (_, _, w, h) = self.window_rect(level.card);
        let m = self.px(self.metrics.margin) as f32;
        let card = (m, m, level.card.width() as f32, level.card.height() as f32);
        let radius = self.metrics.radius * self.scale;
        if let Some(host) = level.host.as_mut() {
            if host
                .arrange((w as u32, h as u32), card, radius, self.look.blur)
                .is_err()
            {
                level.host = None;
            }
        }
        level.shadow_dirty = true;
    }

    fn paint(&self, level: &mut Level) {
        let card = Card {
            menu: &level.menu,
            layout: &level.layout,
            hover: level.hover,
            offset: level.offset,
            view: level.view,
            look: &self.look,
            metrics: &self.metrics,
            scale: self.scale,
        };
        let size = (level.layout.width, level.view);
        let cut_above = level.root;
        let shadow =
            |dc: &ID2D1DeviceContext| draw::shadow(dc, size, &self.metrics, &self.look, cut_above);
        let content = |dc: &ID2D1DeviceContext| draw::card(dc, &self.fonts, &card);
        if let Some(host) = level.host.as_mut() {
            match host.draw(self.scale, level.shadow_dirty, &shadow, &content) {
                Ok(()) => level.shadow_dirty = false,
                Err(_) => level.host = None,
            }
        }
    }

    fn redraw(&mut self, i: usize) {
        if i >= self.levels.len() {
            return;
        }
        let mut level = self.levels.remove(i);
        self.paint(&mut level);
        self.levels.insert(i, level);
    }

    /// Replace the main menu contents (title switch): submenus close, the window is moved and resized.
    fn replace(&mut self, r: Request) {
        self.truncate(1);
        self.stop_timers();
        self.zones = r.zones;
        self.tag = r.tag;
        self.asked = None;
        self.bar = r.bar;
        self.restore = r.restore;
        self.look = r.look;
        let (layout, card, view) = self.place_root(&r.menu, r.x, r.y);
        let hover = if r.keyboard {
            model::step(&r.menu, None, 1)
        } else {
            None
        };
        let (x, y, w, h) = self.window_rect(card);
        let mut level = self.levels.remove(0);
        level.offset = layout
            .offsets(view, self.metrics.scroll_zone, self.metrics.pad)
            .0;
        level.menu = r.menu;
        level.layout = layout;
        level.card = card;
        level.view = view;
        level.hover = hover;
        if let Some(i) = hover {
            level.offset = level.layout.reveal(
                i,
                level.offset,
                view,
                self.metrics.scroll_zone,
                self.metrics.pad,
            );
        }
        // SAFETY: our own window.
        unsafe {
            let _ = SetWindowPos(level.hwnd, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE);
        }
        self.arrange(&mut level);
        self.paint(&mut level);
        self.levels.insert(0, level);
    }

    /// Close level `keep` and deeper (with a smooth close animation when enabled).
    fn truncate(&mut self, keep: usize) {
        let animate = !crate::motion::reduced();
        let m_px = self.px(self.metrics.margin) as f32;
        while self.levels.len() > keep.max(1) {
            if let Some(mut level) = self.levels.pop() {
                if animate {
                    if let Some(host) = level.host.take() {
                        let anchor = (m_px + level.card.width() as f32 / 2.0, m_px);
                        let motion = Motion::panel(self.look.glass);
                        let started =
                            with_composer(&self.gpu, |c| host.close_anim(c, anchor, &motion));
                        if started {
                            let hwnd = level.hwnd;
                            // SAFETY: our own window; click-through while fading.
                            unsafe {
                                let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
                                SetWindowLongW(
                                    hwnd,
                                    GWL_EXSTYLE,
                                    ex | (WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0) as i32,
                                );
                                SetTimer(Some(hwnd), TIMER_GHOST, motion.fade_out.ms + 20, None);
                            }
                            GHOSTS.with_borrow_mut(|g| g.push(MenuGhost { hwnd, _host: host }));
                            continue;
                        }
                        drop(host);
                    }
                }
                destroy_level(level);
            }
        }
    }

    fn stop_timers(&mut self) {
        self.pending_open = None;
        self.pending_close = None;
        self.scrolling = None;
        let root = self.root();
        // SAFETY: timer on our own window.
        unsafe {
            for id in [TIMER_OPEN, TIMER_CLOSE, TIMER_SCROLL] {
                let _ = KillTimer(Some(root), id);
            }
        }
    }

    fn timer(&self, id: usize, ms: u32) {
        // SAFETY: timer on our own window; the same id replaces the old schedule.
        unsafe {
            SetTimer(Some(self.root()), id, ms, None);
        }
    }

    fn kill(&self, id: usize) {
        // SAFETY: timer on our own window.
        unsafe {
            let _ = KillTimer(Some(self.root()), id);
        }
    }

    fn destroy(mut self) {
        // SAFETY: our own capture (if still held).
        unsafe {
            if GetCapture() == self.root() {
                let _ = ReleaseCapture();
            }
        }
        while let Some(level) = self.levels.pop() {
            destroy_level(level);
        }
    }

    fn set_hover(&mut self, i: usize, row: Option<usize>) {
        if self.levels[i].hover != row {
            self.levels[i].hover = row;
            self.redraw(i);
        }
    }

    fn route(&self, x: i32, y: i32) -> Spot {
        for (i, level) in self.levels.iter().enumerate().rev() {
            if !level.card.contains(x, y) {
                continue;
            }
            let cy = (y - level.card.top) as f32 / self.scale;
            if level.layout.scrolls(level.view) {
                let zone = self.metrics.scroll_zone;
                if cy < zone {
                    return Spot::ScrollUp(i);
                }
                if cy > level.view - zone {
                    return Spot::ScrollDown(i);
                }
            }
            return Spot::Row(i, level.layout.hit(cy, level.offset));
        }
        if let Some(&(_, tag)) = self.zones.iter().find(|(r, _)| r.contains(x, y)) {
            return Spot::Zone(tag);
        }
        if self.bar.contains(x, y) {
            return Spot::Bar;
        }
        Spot::Outside
    }

    fn mouse_move(&mut self, x: i32, y: i32) {
        let spot = self.route(x, y);
        if !matches!(spot, Spot::ScrollUp(_) | Spot::ScrollDown(_)) && self.scrolling.is_some() {
            self.scrolling = None;
            self.kill(TIMER_SCROLL);
        }
        match spot {
            Spot::Row(i, row) => {
                let row = row.filter(|&r| self.levels[i].menu.rows[r].selectable());
                // Back to the submenu's parent: keep the submenu; another row: close after the delay.
                if self.levels.len() > i + 1 {
                    if row == Some(self.levels[i + 1].parent) {
                        self.pending_close = None;
                        self.kill(TIMER_CLOSE);
                    } else if self.pending_close.is_none() {
                        self.pending_close = Some(i + 1);
                        self.timer(TIMER_CLOSE, CLOSE_MS);
                    }
                } else {
                    self.pending_close = None;
                }
                // Levels above keep highlighting the row that opened their child.
                for j in 0..i {
                    let parent = self.levels[j + 1].parent;
                    self.set_hover(j, Some(parent));
                }
                self.set_hover(i, row);
                let opens = row.filter(|&r| {
                    self.levels[i].menu.rows[r].submenu.is_some()
                        && self.levels.get(i + 1).is_none_or(|l| l.parent != r)
                });
                match opens {
                    Some(r) if self.pending_open != Some((i, r)) => {
                        self.pending_open = Some((i, r));
                        self.timer(TIMER_OPEN, OPEN_MS);
                    }
                    Some(_) => {}
                    None => {
                        self.pending_open = None;
                        self.kill(TIMER_OPEN);
                    }
                }
            }
            Spot::ScrollUp(i) | Spot::ScrollDown(i) => {
                let dir = if matches!(spot, Spot::ScrollUp(_)) {
                    -1.0
                } else {
                    1.0
                };
                if self.scrolling != Some((i, dir)) {
                    self.scrolling = Some((i, dir));
                    self.timer(TIMER_SCROLL, SCROLL_MS);
                }
            }
            Spot::Zone(tag) if tag != self.tag => {
                if self.asked != Some(tag) && self.phase == Phase::Open {
                    self.asked = Some(tag);
                    post(self.owner, WM_MENU_ZONE, tag, 0);
                }
            }
            Spot::Zone(_) | Spot::Bar | Spot::Outside => {
                let deepest = self.levels.len() - 1;
                self.set_hover(deepest, None);
                self.pending_open = None;
                self.kill(TIMER_OPEN);
            }
        }
    }

    fn button_down(&mut self, x: i32, y: i32, right: bool) -> Flow {
        match self.route(x, y) {
            Spot::Row(i, Some(r)) if !right => {
                let row = &self.levels[i].menu.rows[r];
                if row.selectable() && row.submenu.is_some() {
                    self.open_sub(i, r, false);
                }
                Flow::Keep
            }
            Spot::Row(..) | Spot::ScrollUp(_) | Spot::ScrollDown(_) => Flow::Keep,
            Spot::Zone(_) | Spot::Bar if !right => {
                post(self.owner, WM_MENU_BAR, x as usize, y as isize);
                Flow::Keep
            }
            _ => Flow::Dismiss,
        }
    }

    fn button_up(&mut self, x: i32, y: i32) {
        if let Spot::Row(i, Some(r)) = self.route(x, y) {
            let row = &self.levels[i].menu.rows[r];
            if row.selectable() && row.submenu.is_none() {
                self.choose(i, r);
            }
        }
    }

    fn open_sub(&mut self, i: usize, r: usize, keyboard: bool) {
        self.pending_open = None;
        self.kill(TIMER_OPEN);
        if self.levels.get(i + 1).is_some_and(|l| l.parent == r) {
            if keyboard {
                let first = model::step(&self.levels[i + 1].menu, None, 1);
                self.set_hover(i + 1, first);
            }
            return;
        }
        self.truncate(i + 1);
        self.pending_close = None;
        self.kill(TIMER_CLOSE);
        let Some(menu) = self.levels[i].menu.rows[r].submenu.clone() else {
            return;
        };
        let layout = self.layout(&menu);
        let parent = &self.levels[i];
        let row_top = parent.card.top + self.px(parent.layout.rows[r].0 - parent.offset);
        let size = (self.px(layout.width), self.px(layout.height));
        let m = &self.metrics;
        let card = model::place_sub(
            parent.card,
            row_top,
            size,
            self.area,
            self.px(m.overlap),
            self.px(m.pad),
            self.px(m.edge),
        );
        let view = card.height() as f32 / self.scale;
        let hover = if keyboard {
            model::step(&menu, None, 1)
        } else {
            None
        };
        self.set_hover(i, Some(r));
        if let Some(level) = self.create_level(menu, layout, card, view, r, hover) {
            self.levels.push(level);
        }
    }

    /// Row chosen: blink (off 50 ms, on 50 ms), then the owner is notified and the menu fades.
    fn choose(&mut self, i: usize, r: usize) {
        let id = self.levels[i].menu.rows[r].id;
        self.stop_timers();
        self.chosen = (id, i, r);
        self.phase = Phase::Blink(0);
        self.set_hover(i, None);
        self.timer(TIMER_BLINK, BLINK_MS);
    }

    fn blink(&mut self) {
        let (id, i, r) = self.chosen;
        match self.phase {
            Phase::Blink(0) => {
                self.phase = Phase::Blink(1);
                self.set_hover(i, Some(r));
                self.timer(TIMER_BLINK, BLINK_MS);
            }
            Phase::Blink(_) => {
                self.kill(TIMER_BLINK);
                self.phase = Phase::Fading;
                // The app returns to the foreground before its action (a key combination) runs.
                self.give_back();
                // SAFETY: our own capture.
                unsafe {
                    let _ = ReleaseCapture();
                }
                let m_px = self.px(self.metrics.margin) as f32;
                // After the blink the menu only fades over 160 ms (no shrink).
                let motion = Motion {
                    fade_out: crate::motion::Track {
                        ms: FADE_MS,
                        curve: crate::motion::EASE,
                    },
                    scale_to: 1.0,
                    ..Motion::panel(self.look.glass)
                };
                let faded = with_composer(&self.gpu, |c| {
                    self.levels.iter().all(|l| {
                        let anchor = (m_px + l.card.width() as f32 / 2.0, m_px);
                        l.host
                            .as_ref()
                            .is_some_and(|h| h.close_anim(c, anchor, &motion))
                    })
                });
                // The action runs while the menu fades.
                post(self.owner, WM_MENU_DONE, id as usize, 0);
                self.timer(TIMER_FADE, if faded { FADE_MS + 20 } else { 1 });
            }
            _ => {}
        }
    }

    fn scroll_by(&mut self, i: usize, delta: f32) {
        let m = self.metrics;
        let level = &mut self.levels[i];
        let (min, max) = level.layout.offsets(level.view, m.scroll_zone, m.pad);
        let next = (level.offset + delta).clamp(min, max);
        if next != level.offset {
            level.offset = next;
            self.redraw(i);
        }
    }

    fn key(&mut self, vk: u16) -> Flow {
        self.pending_open = None;
        self.pending_close = None;
        let d = self.levels.len() - 1;
        let hover = self.levels[d].hover;
        let row = hover.map(|r| &self.levels[d].menu.rows[r]);
        let has_sub = row.is_some_and(|r| r.selectable() && r.submenu.is_some());
        match VIRTUAL_KEY(vk) {
            k @ (VK_DOWN | VK_UP | VK_HOME | VK_END) => {
                let menu = &self.levels[d].menu;
                let next = match k {
                    VK_DOWN => model::step(menu, hover, 1),
                    VK_UP => model::step(menu, hover, -1),
                    VK_HOME => model::step(menu, None, 1),
                    _ => model::step(menu, None, -1),
                };
                self.select(d, next);
            }
            VK_RIGHT => {
                if has_sub {
                    self.open_sub(d, hover.unwrap_or(0), true);
                } else {
                    post(self.owner, WM_MENU_TRAVEL, 1, 0);
                }
            }
            VK_LEFT => {
                if d > 0 {
                    self.truncate(d);
                } else {
                    post(self.owner, WM_MENU_TRAVEL, 0, 0);
                }
            }
            VK_RETURN | VK_SPACE => {
                if let Some(r) = hover {
                    if has_sub {
                        self.open_sub(d, r, true);
                    } else if row.is_some_and(|r| r.selectable()) {
                        self.choose(d, r);
                    }
                }
            }
            VK_ESCAPE => {
                if d > 0 {
                    self.truncate(d);
                } else {
                    return Flow::Dismiss;
                }
            }
            VK_MENU | VK_F10 => return Flow::Dismiss,
            _ => {}
        }
        Flow::Keep
    }

    fn select(&mut self, i: usize, row: Option<usize>) {
        if let Some(r) = row {
            let m = self.metrics;
            let level = &mut self.levels[i];
            level.offset = level
                .layout
                .reveal(r, level.offset, level.view, m.scroll_zone, m.pad);
        }
        self.levels[i].hover = row;
        self.redraw(i);
    }

    fn letter(&mut self, c: char) {
        let d = self.levels.len() - 1;
        let next = model::find_letter(&self.levels[d].menu, self.levels[d].hover, c);
        if next.is_some() {
            self.select(d, next);
        }
    }

    fn on_timer(&mut self, id: usize) -> Flow {
        match id {
            TIMER_OPEN => {
                self.kill(TIMER_OPEN);
                if let Some((i, r)) = self.pending_open.take() {
                    if self.levels.get(i).is_some_and(|l| l.hover == Some(r)) {
                        self.open_sub(i, r, false);
                    }
                }
            }
            TIMER_CLOSE => {
                self.kill(TIMER_CLOSE);
                if let Some(keep) = self.pending_close.take() {
                    self.truncate(keep);
                    // The newly highlighted row may have its own submenu.
                    let i = keep - 1;
                    if let Some(r) = self.levels.get(i).and_then(|l| l.hover) {
                        if self.levels[i].menu.rows[r].submenu.is_some() {
                            self.open_sub(i, r, false);
                        }
                    }
                }
            }
            TIMER_SCROLL => match self.scrolling {
                Some((i, dir)) if i < self.levels.len() => {
                    self.scroll_by(i, dir * self.metrics.row);
                }
                _ => self.kill(TIMER_SCROLL),
            },
            TIMER_BLINK => self.blink(),
            TIMER_FADE => return Flow::Dismiss,
            _ => {}
        }
        Flow::Keep
    }

    fn wheel(&mut self, x: i32, y: i32, delta: i16) {
        let i = match self.route(x, y) {
            Spot::Row(i, _) | Spot::ScrollUp(i) | Spot::ScrollDown(i) => i,
            _ => self.levels.len() - 1,
        };
        let notches = delta as f32 / 120.0;
        self.scroll_by(i, -notches * WHEEL_ROWS * self.metrics.row);
        self.mouse_move(x, y);
    }
}

fn destroy_level(level: Level) {
    let hwnd = level.hwnd;
    drop(level.host);
    // SAFETY: our own window, on this thread.
    unsafe {
        let _ = DestroyWindow(hwnd);
    }
}

/// Screen point from a mouse message lparam (client coordinates of `hwnd`).
fn screen_point(hwnd: HWND, lparam: LPARAM) -> (i32, i32) {
    let mut p = POINT {
        x: (lparam.0 & 0xFFFF) as i16 as i32,
        y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
    };
    // SAFETY: local struct.
    unsafe {
        let _ = ClientToScreen(hwnd, &mut p);
    }
    (p.x, p.y)
}

fn handle(s: &mut Session, hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<Flow> {
    let open = s.phase == Phase::Open;
    let flow = match msg {
        WM_MOUSEMOVE if open => {
            let (x, y) = screen_point(hwnd, lparam);
            s.mouse_move(x, y);
            Flow::Keep
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN if open => {
            let (x, y) = screen_point(hwnd, lparam);
            s.button_down(x, y, msg != WM_LBUTTONDOWN)
        }
        WM_LBUTTONUP if open => {
            let (x, y) = screen_point(hwnd, lparam);
            s.button_up(x, y);
            Flow::Keep
        }
        WM_MOUSEWHEEL if open => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            s.wheel(x, y, ((wparam.0 >> 16) & 0xFFFF) as i16);
            Flow::Keep
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if open => s.key(wparam.0 as u16),
        WM_CHAR if open => {
            if let Some(c) = char::from_u32(wparam.0 as u32).filter(|c| !c.is_control()) {
                s.letter(c);
            }
            Flow::Keep
        }
        WM_TIMER => s.on_timer(wparam.0),
        // Another window took capture or activation (Alt+Tab, Windows key, ...): close.
        WM_CAPTURECHANGED if open && HWND(lparam.0 as *mut _) != s.root() => Flow::Dismiss,
        WM_ACTIVATE if open && (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE => Flow::Dismiss,
        WM_CANCELMODE if open => Flow::Dismiss,
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_LBUTTONUP
        | WM_KEYDOWN | WM_SYSKEYDOWN | WM_CHAR | WM_MOUSEWHEEL => Flow::Keep,
        _ => return None,
    };
    Some(flow)
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => {
            // A submenu is never activated; the main menu may be.
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            if ex & WS_EX_NOACTIVATE.0 != 0 {
                return LRESULT(MA_NOACTIVATE as isize);
            }
        }
        WM_PAINT => {
            let _ = ValidateRect(Some(hwnd), None);
            return LRESULT(0);
        }
        WM_TIMER if wparam.0 == TIMER_GHOST => {
            let dead = GHOSTS.with_borrow_mut(|list| {
                list.iter()
                    .position(|g| g.hwnd == hwnd)
                    .map(|i| list.remove(i))
            });
            if let Some(g) = dead {
                let _ = KillTimer(Some(g.hwnd), TIMER_GHOST);
                drop(g._host);
                let _ = DestroyWindow(g.hwnd);
            }
            return LRESULT(0);
        }
        _ => {}
    }
    // Nested messages (from SetWindowPos, DestroyWindow, SetCapture, ...) fall to the default.
    let outcome = SESSION.with(|slot| {
        let mut slot = slot.try_borrow_mut().ok()?;
        let session = slot.as_mut()?;
        if !session.levels.iter().any(|l| l.hwnd == hwnd) {
            return None;
        }
        let flow = handle(session, hwnd, msg, wparam, lparam)?;
        if flow == Flow::Dismiss {
            let s = slot.take()?;
            // Another app took focus/capture: leave it.
            let restore = msg != WM_ACTIVATE && msg != WM_CAPTURECHANGED;
            finish(s, restore);
        }
        Some(())
    });
    if outcome.is_some() && msg != WM_ACTIVATE && msg != WM_CAPTURECHANGED {
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
