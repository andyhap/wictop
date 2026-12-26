//! Status panel window (Battery, Sound, and later panels) on top of the `menu::host` blur engine.
//!
//! Closes automatically on focus loss (click outside, Alt+Tab, Windows key), on Esc, or on a second
//! click on the bar (with a 300 ms guard so that click does not reopen it at once).
//! No timers while closed; the refresh timer (optional, e.g. 1 s for Battery) lives only while the panel
//! is open.

use std::cell::{OnceCell, RefCell};
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use windows::Win32::Graphics::Gdi::{ScreenToClient, ValidateRect};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE,
    TRACKMOUSEEVENT, VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE,
    VK_HOME, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::anim::{self, LeaveAnim, RowAnim, RowFx};
use super::draw;
use super::host::Host;
use super::model::{self, Rect};
use super::textedit;
use super::widgets::{self, Hit, Leaving, PanelCard, PanelFonts, PanelLayout, PanelSpec, Press};
use super::{bring_to_front, monitor_at, post, with_composer};
use crate::frame;
use crate::motion::Motion;
use crate::render::Gpu;
use crate::theme::PanelLook;

/// Panel closed. wparam = panel tag.
pub const WM_PANEL_DONE: u32 = WM_APP + 45;

const CLASS: PCWSTR = w!("WictopPanel");
const SHADOW_MARGIN: f32 = 24.0;
const SCREEN_EDGE: f32 = 5.0;
const TIMER_REFRESH: usize = 1;
const TIMER_GHOST: usize = 2;
const REOPEN_GUARD: Duration = Duration::from_millis(300);

/// Interaction event from inside the panel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    Click(u32),
    /// Right click on a clickable row (e.g. a tray app: its native context menu).
    RightClick(u32),
    Toggle(u32),
    Slide(u32, f32),
    WheelSlider(u32, i32, bool),
    Refresh,
    /// Text field contents changed (field id).
    Changed(u32),
    /// Enter in a text field (field id).
    Submit(u32),
    /// Esc while a text field exists: cancel input mode (not close the panel).
    Cancel,
}

/// Owner's response to a panel event.
pub enum Outcome {
    Keep,
    Update(PanelSpec),
    Close,
}

/// Panel event callback.
pub type Handler = Box<dyn FnMut(Event) -> Outcome>;

pub struct Request {
    pub owner: HWND,
    pub tag: usize,
    /// Top-left corner of the card (screen pixels): left edge of the item, bottom of the bar + 1 pt.
    pub x: i32,
    pub y: i32,
    pub look: PanelLook,
    pub font: String,
    pub font_size: f32,
    pub spec: PanelSpec,
    /// Minimum radius of the look (`min_radius`); applies to the initial spec AND every update.
    pub min_radius: f32,
    /// Refresh interval while open (ms); None = no timer.
    pub refresh_ms: Option<u32>,
    pub on_event: Handler,
}

struct Session {
    owner: HWND,
    /// Foreground window before the panel opened; focus returns there when it closes.
    previous: HWND,
    tag: usize,
    hwnd: HWND,
    gpu: Gpu,
    host: Option<Host>,
    fonts: PanelFonts,
    look: PanelLook,
    scale: f32,
    area: Rect,
    anchor_x: i32,
    anchor_y: i32,
    margin: f32,
    spec: PanelSpec,
    min_radius: f32,
    layout: PanelLayout,
    card: Rect,
    view: f32,
    offset: f32,
    hover: Option<usize>,
    hover_id: Option<u32>,
    pressed: Option<Hit>,
    drag: Option<(u32, f32, f32)>,
    tracking: bool,
    shadow_dirty: bool,
    /// The last page painted was separate glass modules.
    floating: bool,
    refresh_ms: Option<u32>,
    on_event: Box<dyn FnMut(Event) -> Outcome>,
    /// Last mouse position (card coordinates); None = outside. Used to recompute hover when content changes.
    mouse: Option<(f32, f32)>,
    /// Text field holding keyboard focus.
    focus: Option<u32>,
    /// Time of the last input (frame-clock ms): the caret is lit right after typing.
    last_input: f64,
    /// Last painted caret blink phase.
    caret_phase: bool,
    /// High half of a surrogate pair from WM_CHAR.
    high: Option<u16>,
    /// Mouse drag is selecting text in this field.
    field_drag: Option<u32>,
    anim: Option<Anim>,
    press: Option<Pressing>,
    /// Subscribed to the frame clock (only while animating).
    framing: bool,
    last_ms: f64,
    /// The visible card height is changing smoothly (the window is not resized per frame).
    card_anim: Option<CardAnim>,
    /// When the text field gained focus (the focus ring fades in).
    focus_since: f64,
    /// Primary button fading between enabled and disabled.
    btn: Option<BtnFade>,
}

/// Primary button (ButtonPair) enable/disable fade: from `from` to `to` starting at `since`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct BtnFade {
    ok_id: u32,
    from: f32,
    to: f32,
    since: f64,
}

impl BtnFade {
    fn amount(&self, now: f64) -> f32 {
        anim::lerp_fade(self.from, self.to, self.since, now, anim::BTN_FADE_MS)
    }

    fn done(&self, now: f64) -> bool {
        now >= self.since + anim::BTN_FADE_MS
    }
}

/// First primary button in the spec: (ok_id, enabled).
fn main_button(spec: &PanelSpec) -> Option<(u32, bool)> {
    spec.widgets.iter().find_map(|w| match w {
        widgets::Widget::ButtonPair {
            ok_id, ok_enabled, ..
        } => Some((*ok_id, *ok_enabled)),
        _ => None,
    })
}

/// New spec content is animated only if system animations are on and both specs take part
/// (reduce motion = straight to the end state).
pub(crate) fn should_animate(motion: bool, old: &PanelSpec, new: &PanelSpec) -> bool {
    motion && widgets::animates_content(old) && widgets::animates_content(new)
}

/// Change of the visible card height: from `from` to `to` (pixels) since `start`. The window is resized
/// only twice: to the largest height at the start (if needed) and to `target` at the end.
#[derive(Clone, Copy, Debug, PartialEq)]
struct CardAnim {
    from: f32,
    to: f32,
    start: f64,
    /// Final card (screen coordinates) applied to the window when done.
    target: Rect,
}

impl CardAnim {
    fn height(&self, now: f64) -> f32 {
        anim::card_height(self.from, self.to, now - self.start)
    }

    fn done(&self, now: f64) -> bool {
        now >= self.start + anim::CARD_MS
    }
}

/// What to do about a card height change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum CardMove {
    /// Jump to the final size (reduce motion, same height, or the top position changed).
    Immediate,
    /// Animate from `from` to `to`; `grow_window` = the window must be enlarged first (once).
    Animate {
        from: f32,
        to: f32,
        grow_window: bool,
    },
}

/// `window_h` = card height the window has now, `shown_h` = height currently visible (an interruption
/// starts from here), `new_h` = final height; all in pixels.
pub(crate) fn plan_card(
    motion: bool,
    same_top: bool,
    window_h: i32,
    shown_h: f32,
    new_h: i32,
) -> CardMove {
    if !motion || !same_top || (shown_h - new_h as f32).abs() < 1.0 {
        return CardMove::Immediate;
    }
    CardMove::Animate {
        from: shown_h,
        to: new_h as f32,
        grow_window: new_h > window_h,
    }
}

/// After the animation the window only needs a change if its size differs from the final card.
pub(crate) fn needs_final_resize(window_h: i32, target_h: i32) -> bool {
    window_h != target_h
}

/// While the height changes, window area below the visible card does not capture clicks.
pub(crate) fn outside_card(card: Rect, shown_h: f32, x: i32, y: i32) -> bool {
    x < card.left || x >= card.right || y < card.top || (y as f32) >= card.top as f32 + shown_h
}

/// Content animation plan for a spec change: screen change (old leaves, new enters) or row transition
/// by identity key, plus a shake if the shake counter went up. Pure (no Win32) so it can be tested and
/// rendered as a filmstrip.
pub(crate) fn plan_content(
    old: &PanelSpec,
    old_rows: &[(f32, f32)],
    new: &PanelSpec,
    new_rows: &[(f32, f32)],
) -> Option<(anim::Transition, bool)> {
    if !widgets::animates_content(old) || !widgets::animates_content(new) {
        return None;
    }
    let screen_change = match (old.anim.screen, new.anim.screen) {
        (Some(a), Some(b)) => a != b,
        _ => false,
    };
    let scales: Vec<Option<f32>> = new.widgets.iter().map(widgets::enter_scale).collect();
    let mut t = if screen_change {
        let dir = anim::screen_dir(
            old.anim.screen.unwrap_or_default(),
            new.anim.screen.unwrap_or_default(),
        );
        let mut t = anim::screen_transition(old.widgets.len(), new.widgets.len(), dir);
        anim::style_rows(&mut t, &[], &[], &scales);
        t
    } else {
        let keyed = |sp: &PanelSpec, rows: &[(f32, f32)]| -> Vec<anim::KeyedRow> {
            sp.widgets
                .iter()
                .zip(rows)
                .map(|(w, r)| (widgets::row_key(w), *r))
                .collect()
        };
        let mut t = anim::plan_transition(&keyed(old, old_rows), &keyed(new, new_rows));
        let dys: Vec<Option<f32>> = new.widgets.iter().map(widgets::enter_dy).collect();
        let pops: Vec<bool> = t
            .matched
            .iter()
            .zip(&new.widgets)
            .map(|(m, nw)| {
                m.is_some_and(|o| !widgets::pop_state(&old.widgets[o]) && widgets::pop_state(nw))
            })
            .collect();
        anim::style_rows(&mut t, &dys, &pops, &scales);
        t
    };
    if new.anim.shake != old.anim.shake {
        let fields: Vec<usize> = new
            .widgets
            .iter()
            .enumerate()
            .filter(|(_, w)| matches!(w, widgets::Widget::TextField { .. }))
            .map(|(i, _)| i)
            .collect();
        anim::add_shake(&mut t.rows, &fields, screen_change);
    }
    (!t.is_empty()).then_some((t, screen_change))
}

struct Ghost {
    hwnd: HWND,
    _host: Host,
}

/// Content animation in progress (clock: `frame::now_ms`).
struct Anim {
    start: f64,
    /// Parallel to `spec.widgets`.
    rows: Vec<RowAnim>,
    /// Control Center grid cells (`widgets::GRID_SLOTS`); empty unless this is a sequenced panel.
    cells: Vec<RowAnim>,
    /// Leaving rows: schedule, old widget, and its old position on the card.
    leaving: Vec<(LeaveAnim, widgets::Widget, (f32, f32))>,
    /// Total duration (ms since `start`).
    end: f64,
}

/// Row being pressed, for press feedback.
#[derive(Clone, Copy)]
struct Pressing {
    row: usize,
    id: Option<u32>,
    amount: f32,
    target: f32,
}

thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
    static GHOSTS: RefCell<Vec<Ghost>> = const { RefCell::new(Vec::new()) };
    static LAST_CLOSED: RefCell<Option<(usize, Instant)>> = const { RefCell::new(None) };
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

fn register() {
    thread_local! { static DONE: OnceCell<()> = const { OnceCell::new() }; }
    DONE.with(|d| {
        d.get_or_init(|| {
            // SAFETY: ordinary window class registration.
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

pub fn open(gpu: &Gpu, req: Request) -> bool {
    register();
    // Instantly close the old panel and any leftover close animation.
    drop_ghosts();
    let old = SESSION.with_borrow_mut(|slot| slot.take());
    if let Some(s) = old {
        finish(s, false);
    }
    let session = Session::new(gpu, req);
    let ok = session.is_some();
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

pub fn close() {
    let session = SESSION.with_borrow_mut(|slot| slot.take());
    if let Some(s) = session {
        finish(s, true);
    }
    widgets::release_caches();
}

pub fn is_open() -> bool {
    SESSION.with(|slot| slot.try_borrow().map(|s| s.is_some()).unwrap_or(true))
}

pub fn open_tag() -> Option<usize> {
    SESSION.with(|slot| {
        slot.try_borrow()
            .ok()
            .and_then(|s| s.as_ref().map(|p| p.tag))
    })
}

/// True if the panel with this `tag` was just closed (< 300 ms ago).
pub fn recently_closed(tag: usize) -> bool {
    LAST_CLOSED
        .with_borrow(|last| last.is_some_and(|(t, at)| t == tag && at.elapsed() < REOPEN_GUARD))
}

/// Update the open panel's content (e.g. from WM_VOLUME / WM_POWERBROADCAST).
/// Card radius used by the panel: a spec asking for less than the look's minimum is raised to it.
pub fn effective_radius(requested: f32, min_radius: f32) -> f32 {
    requested.max(min_radius)
}

/// Minimum panel card radius per look.
pub fn min_radius(look: crate::config::LookStyle) -> f32 {
    use crate::config::LookStyle;
    match look {
        LookStyle::Classic => 0.0,
        LookStyle::Clear => 20.0,
        LookStyle::Frosted => 14.0,
    }
}

pub fn update(spec: PanelSpec) {
    SESSION.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            if let Some(s) = slot.as_mut() {
                s.apply_spec(spec);
            }
        }
    });
}

/// Raise the panel above the bar and pill.
pub fn raise() {
    SESSION.with(|slot| {
        if let Ok(slot) = slot.try_borrow() {
            if let Some(s) = slot.as_ref() {
                // SAFETY: our own window.
                unsafe {
                    let _ = SetWindowPos(
                        s.hwnd,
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

fn finish(s: Session, animate: bool) {
    let owner = s.owner;
    let tag = s.tag;
    LAST_CLOSED.with_borrow_mut(|slot| *slot = Some((tag, Instant::now())));
    s.destroy(animate);
    post(owner, WM_PANEL_DONE, tag, 0);
}

impl Session {
    /// Open/close motion: Clear/Frosted Control Center has its own curve.
    fn motion(&self) -> Motion {
        if self.look.floating {
            Motion::control_center()
        } else {
            Motion::panel(self.look.glass)
        }
    }

    fn new(gpu: &Gpu, mut r: Request) -> Option<Self> {
        r.spec.radius = effective_radius(r.spec.radius, r.min_radius);
        let (scale, area) = monitor_at(r.x, r.y);
        let margin = (SHADOW_MARGIN * scale).round() / scale;
        let fonts = PanelFonts::new(&r.font, r.font_size).ok()?;
        let layout = widgets::layout(&r.spec);
        let px = |v: f32| (v * scale).round() as i32;
        let card = model::place_root(
            r.x,
            r.y,
            (px(layout.width), px(layout.height)),
            area,
            px(SCREEN_EDGE),
        );
        let view = card.height() as f32 / scale;
        let m = px(margin);
        let (wx, wy, ww, wh) = (
            card.left - m,
            card.top - m,
            card.width() + 2 * m,
            card.height() + 2 * m,
        );
        // SAFETY: the class is registered; popup window with no data pointer.
        let hwnd = unsafe {
            let module = GetModuleHandleW(None).ok()?;
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP,
                CLASS,
                w!("wictop panel"),
                WS_POPUP,
                wx,
                wy,
                ww,
                wh,
                None,
                None,
                Some(module.into()),
                None,
            )
            .ok()?
        };
        let host = with_composer(gpu, |c| Host::new(c, gpu, hwnd, r.look.glass).ok());
        let mut s = Self {
            owner: r.owner,
            // SAFETY: no preconditions; read before the panel takes focus.
            previous: unsafe { GetForegroundWindow() },
            tag: r.tag,
            hwnd,
            gpu: gpu.clone(),
            host,
            fonts,
            look: r.look,
            scale,
            area,
            anchor_x: r.x,
            anchor_y: r.y,
            margin,
            spec: r.spec,
            min_radius: r.min_radius,
            layout,
            card,
            view,
            offset: 0.0,
            hover: None,
            hover_id: None,
            pressed: None,
            drag: None,
            tracking: false,
            shadow_dirty: true,
            floating: false,
            refresh_ms: r.refresh_ms,
            on_event: r.on_event,
            mouse: None,
            focus: None,
            last_input: 0.0,
            caret_phase: true,
            high: None,
            field_drag: None,
            anim: None,
            press: None,
            framing: false,
            last_ms: 0.0,
            card_anim: None,
            focus_since: 0.0,
            btn: None,
        };
        s.arrange();
        s.sync_live();
        let ordered = widgets::staggers_on_open(&s.spec);
        if !crate::motion::reduced() && (ordered || widgets::animates(&s.spec)) {
            let (rows, cells) = if ordered {
                widgets::stagger_plan(&s.spec)
            } else {
                (anim::enter_plan(s.spec.widgets.len()), Vec::new())
            };
            let end = rows
                .iter()
                .chain(cells.iter())
                .map(RowAnim::end)
                .fold(0.0, f64::max);
            s.anim = Some(Anim {
                start: frame::now_ms(),
                rows,
                cells,
                leaving: Vec::new(),
                end,
            });
            s.ensure_frames();
        }
        s.paint();
        if !crate::motion::reduced() {
            let m_px = s.px(s.margin) as f32;
            let anchor = (m_px + s.card.width() as f32 / 2.0, m_px);
            with_composer(&s.gpu, |c| {
                if let Some(h) = s.host.as_ref() {
                    h.open_anim(c, anchor, &s.motion());
                }
            });
        }
        // SAFETY: our own window.
        unsafe {
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), wx, wy, ww, wh, SWP_SHOWWINDOW);
            if let Some(ms) = s.refresh_ms {
                SetTimer(Some(hwnd), TIMER_REFRESH, ms, None);
            }
        }
        Some(s)
    }

    fn activate(&self) {
        bring_to_front(self.hwnd);
    }

    fn px(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    fn window_rect(&self) -> (i32, i32, i32, i32) {
        let m = self.px(self.margin);
        (
            self.card.left - m,
            self.card.top - m,
            self.card.width() + 2 * m,
            self.card.height() + 2 * m,
        )
    }

    /// Visible card height (pixels): interpolated during `card_anim`.
    fn shown_px(&self, now: f64) -> f32 {
        self.card_anim
            .map_or(self.card.height() as f32, |a| a.height(now))
    }

    /// Hit test: while the height changes, window area outside the visible card is click-through.
    fn click_through(&self, x: i32, y: i32) -> bool {
        self.card_anim
            .is_some_and(|a| outside_card(self.card, a.height(frame::now_ms()), x, y))
    }

    fn arrange(&mut self) {
        let (_, _, w, h) = self.window_rect();
        let m = self.px(self.margin) as f32;
        let card = (
            m,
            m,
            self.card.width() as f32,
            self.shown_px(frame::now_ms()),
        );
        let radius = self.spec.radius * self.scale;
        if let Some(host) = self.host.as_mut() {
            if host
                .arrange((w as u32, h as u32), card, radius, self.look.blur)
                .is_err()
            {
                self.host = None;
            }
        }
        self.shadow_dirty = true;
    }

    fn paint(&mut self) {
        let elapsed = self
            .anim
            .as_ref()
            .map_or(0.0, |a| frame::now_ms() - a.start);
        let fx: Vec<RowFx> = self
            .anim
            .as_ref()
            .map(|a| a.rows.iter().map(|r| r.fx(elapsed)).collect())
            .unwrap_or_default();
        let cell_fx: Vec<RowFx> = self
            .anim
            .as_ref()
            .map(|a| a.cells.iter().map(|r| r.fx(elapsed)).collect())
            .unwrap_or_default();
        let leaving: Vec<Leaving> = self
            .anim
            .iter()
            .flat_map(|a| a.leaving.iter())
            .filter(|(l, _, _)| !l.finished(elapsed))
            .map(|(l, wd, rows)| Leaving {
                widget: wd,
                rows: *rows,
                fx: l.fx(elapsed),
            })
            .collect();
        let press = self.press.filter(|p| p.amount > 0.0).map(|p| Press {
            row: p.row,
            id: p.id,
            amount: p.amount,
        });
        // Floating glass has no container: while the height changes, paint across the whole window (leaving
        // rows are not clipped); an ordinary container follows the visible height.
        let draw_view = if self.card_anim.is_some() && widgets::floats(&self.spec, &self.look) {
            self.card.height() as f32 / self.scale
        } else {
            self.view
        };
        let card = PanelCard {
            fx: &fx,
            cells: &cell_fx,
            leaving: &leaving,
            press,
            focus: self.focus,
            caret_on: textedit::caret_on(frame::now_ms(), self.last_input),
            focus_amt: anim::fade_amount(self.focus_since, frame::now_ms(), anim::FOCUS_FADE_MS),
            btn: self
                .btn
                .filter(|b| !b.done(frame::now_ms()))
                .map(|b| (b.ok_id, b.amount(frame::now_ms()))),
            spec: &self.spec,
            layout: &self.layout,
            hover: self.hover,
            hover_id: self.hover_id,
            offset: self.offset,
            view: draw_view,
            margin: self.margin,
            look: &self.look,
            scale: self.scale,
        };
        let size = (self.layout.width, draw_view);
        let margin = self.margin;
        let radius = self.spec.radius;
        // Separate glass modules: no container shadow.
        let floating = widgets::floats(&self.spec, &self.look);
        if floating != self.floating {
            self.floating = floating;
            self.shadow_dirty = true;
        }
        let shadow_alpha = if floating { 0.0 } else { self.look.shadow };
        let shadow = |dc: &ID2D1DeviceContext| {
            draw::shadow_raw(dc, size, margin, radius, shadow_alpha, true)
        };
        let content = |dc: &ID2D1DeviceContext| widgets::draw_panel(dc, &self.fonts, &card);
        if let Some(host) = self.host.as_mut() {
            match host.draw(self.scale, self.shadow_dirty, &shadow, &content) {
                Ok(()) => self.shadow_dirty = false,
                Err(_) => self.host = None,
            }
        }
        let scale = self.scale;
        let pieces: Vec<[f32; 6]> = widgets::take_pieces()
            .into_iter()
            .map(|[x, y, w, h, r, a]| [x * scale, y * scale, w * scale, h * scale, r * scale, a])
            .collect();
        if let Some(host) = self.host.as_mut() {
            host.set_pieces(&pieces);
        }
    }

    /// Resize the window and card to `new_card` (once, to the final size).
    fn resize_to(&mut self, new_card: Rect) {
        self.card_anim = None;
        let resized = new_card != self.card;
        self.card = new_card;
        self.view = self.card.height() as f32 / self.scale;
        if resized {
            let (wx, wy, ww, wh) = self.window_rect();
            // SAFETY: our own window.
            unsafe {
                let _ = SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    wx,
                    wy,
                    ww,
                    wh,
                    SWP_NOACTIVATE,
                );
            }
            self.arrange();
        }
    }

    /// Move/resize the window (SetWindowPos) to `card` without touching the visible height.
    fn resize_window(&mut self, card: Rect) {
        if card == self.card {
            return;
        }
        self.card = card;
        let (wx, wy, ww, wh) = self.window_rect();
        // SAFETY: our own window.
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                wx,
                wy,
                ww,
                wh,
                SWP_NOACTIVATE,
            );
        }
        self.arrange();
    }

    /// The visible logical height for hover, scroll, and paint follows `card_anim`.
    fn sync_view(&mut self, now: f64) {
        self.view = self.shown_px(now) / self.scale;
    }

    fn apply_spec(&mut self, mut spec: PanelSpec) {
        // Owner updates do not carry the look's minimum radius; without this the card corners and blur region
        // would change radius on the first update.
        spec.radius = effective_radius(spec.radius, self.min_radius);
        // Screen-numbered panel: a periodic refresh that changes nothing need not repaint.
        if spec.anim.screen.is_some() && spec == self.spec {
            return;
        }
        let motion = !crate::motion::reduced();
        let animate = should_animate(motion, &self.spec, &spec);
        let old_rows = self.layout.rows.clone();
        let old_widgets = animate.then(|| self.spec.widgets.clone());
        let old_spec = animate.then(|| self.spec.clone());
        let old_button = main_button(&self.spec);
        let new_layout = widgets::layout(&spec);
        let new_card = model::place_root(
            self.anchor_x,
            self.anchor_y,
            (self.px(new_layout.width), self.px(new_layout.height)),
            self.area,
            self.px(SCREEN_EDGE),
        );
        let radius_changed = (spec.radius - self.spec.radius).abs() > 0.01;
        let keep_anim_len = self.anim.as_ref().map(|a| a.rows.len());
        self.spec = spec;
        self.layout = new_layout;
        self.press = None;
        if radius_changed {
            self.arrange();
        }
        // Content transition: screen change, rows moving/entering/leaving, shake.
        let mut planned = false;
        let mut screen_change = false;
        if let (Some(old_widgets), Some(old_spec)) = (old_widgets, old_spec) {
            if let Some((t, sc)) = plan_content(&old_spec, &old_rows, &self.spec, &self.layout.rows)
            {
                screen_change = sc;
                let end = t.end();
                let leaving = t
                    .leaving
                    .iter()
                    .map(|l| (*l, old_widgets[l.old_index].clone(), old_rows[l.old_index]))
                    .collect();
                self.anim = Some(Anim {
                    start: frame::now_ms(),
                    rows: t.rows,
                    cells: Vec::new(),
                    leaving,
                    end,
                });
                self.ensure_frames();
                planned = true;
            }
        }
        if !planned && keep_anim_len != Some(self.spec.widgets.len()) {
            self.anim = None;
        }
        // Primary button enabled state fades (no jump).
        if motion && !screen_change {
            let now = frame::now_ms();
            if let (Some((id0, _)), Some((id1, en1))) = (old_button, main_button(&self.spec)) {
                let cur = self.btn.filter(|b| b.ok_id == id1 && !b.done(now));
                let shown = cur.map_or(old_button.map_or(0.0, |(_, e)| e as u8 as f32), |b| {
                    b.amount(now)
                });
                let target = en1 as u8 as f32;
                if id0 == id1 && (shown - target).abs() > f32::EPSILON {
                    let was = cur.map_or(old_button.is_some_and(|(_, e)| e), |b| b.to > 0.5);
                    if was != en1 {
                        self.btn = Some(BtnFade {
                            ok_id: id1,
                            from: shown,
                            to: target,
                            since: now,
                        });
                        self.ensure_frames();
                    }
                }
            }
        } else {
            self.btn = None;
        }
        // Shrinking panel: the window shrinks only after rows finish moving (floating glass has no container,
        // so the old height is invisible); a screen-numbered panel also waits so fading old content is not
        // clipped; otherwise go straight to the final size.
        let now = frame::now_ms();
        if self.card_anim.is_some_and(|a| a.target == new_card) {
            // Final height unchanged: keep the running animation.
        } else {
            let shown = self.shown_px(now);
            let same_top = new_card.top == self.card.top && new_card.left == self.card.left;
            match plan_card(
                motion,
                same_top,
                self.card.height(),
                shown,
                new_card.height(),
            ) {
                CardMove::Immediate => self.resize_to(new_card),
                CardMove::Animate {
                    from,
                    to,
                    grow_window,
                } => {
                    if grow_window {
                        // The only window enlargement: to the final height; the visible card stays at
                        // `from` and grows inside it.
                        let big = Rect {
                            bottom: new_card.bottom,
                            ..self.card
                        };
                        self.card_anim = Some(CardAnim {
                            from,
                            to,
                            start: now,
                            target: new_card,
                        });
                        self.resize_window(big);
                    }
                    self.card_anim = Some(CardAnim {
                        from,
                        to,
                        start: now,
                        target: new_card,
                    });
                    self.ensure_frames();
                }
            }
        }
        self.sync_view(now);
        let max_off = (self.layout.height - self.view).max(0.0);
        self.offset = self.offset.clamp(0.0, max_off);
        self.refresh_hover();
        self.sync_live();
        self.paint();
    }

    /// Text field focus follows the spec; spinner and caret need the frame clock.
    fn sync_live(&mut self) {
        let fields = widgets::fields(&self.spec);
        if self.focus.is_none_or(|f| !fields.contains(&f)) {
            self.focus = fields.first().copied();
            self.last_input = frame::now_ms();
            // The focus ring fades in; without system animations it is full at once.
            self.focus_since = if !crate::motion::reduced() {
                frame::now_ms()
            } else {
                frame::now_ms() - anim::FOCUS_FADE_MS
            };
        }
        if self.focus.is_some() || widgets::spins(&self.spec) {
            self.ensure_frames();
        }
    }

    fn ensure_frames(&mut self) {
        if !self.framing {
            frame::start(self.hwnd);
            self.framing = true;
            self.last_ms = frame::now_ms();
        }
    }

    /// One frame-clock step: advance press feedback and content animation, paint, stop when done.
    fn tick(&mut self) -> bool {
        let now = frame::now_ms();
        let dt = (now - self.last_ms).clamp(0.0, 50.0);
        self.last_ms = now;
        let mut busy = false;
        if let Some(p) = self.press.as_mut() {
            p.amount = anim::press_step(p.amount, p.target, dt);
            busy |= p.amount != p.target;
        }
        if self
            .press
            .is_some_and(|p| p.target == 0.0 && p.amount == 0.0)
        {
            self.press = None;
        }
        if let Some(a) = &self.anim {
            if now >= a.start + a.end {
                self.anim = None;
            } else {
                busy = true;
            }
        }
        if let Some(a) = self.card_anim {
            if a.done(now) {
                // End: shrink the window once to the final card (if it is in fact larger).
                let target = a.target;
                self.card_anim = None;
                if needs_final_resize(self.card.height(), target.height()) {
                    self.resize_window(target);
                }
                self.arrange();
                self.sync_view(now);
                busy = true;
            } else {
                self.sync_view(now);
                self.arrange();
                busy = true;
            }
        }
        if self.btn.is_some_and(|b| b.done(now)) {
            self.btn = None;
            busy = true;
        }
        busy |= self.btn.is_some();
        let ring_fading = self.focus.is_some() && now < self.focus_since + anim::FOCUS_FADE_MS;
        busy |= ring_fading;
        let spinning = widgets::spins(&self.spec);
        let phase = self.focus.is_some() && textedit::caret_on(now, self.last_input);
        let blink = self.focus.is_some() && phase != self.caret_phase;
        self.caret_phase = phase;
        if busy || spinning || blink || self.anim.is_some() {
            self.paint();
        }
        busy |= spinning || self.focus.is_some();
        if !busy && self.framing {
            frame::stop(self.hwnd);
            self.framing = false;
        }
        false
    }

    /// Hover (row and id) at card point `(cx, cy)`.
    fn hover_at(&self, cx: f32, cy: f32) -> (Option<usize>, Option<u32>) {
        if cx < 0.0 || cx > self.layout.width || cy < 0.0 || cy > self.view {
            return (None, None);
        }
        let hid =
            widgets::hit(&self.spec, &self.layout, cx, cy, self.offset).and_then(
                |(_, h)| match h {
                    Hit::Click(id) | Hit::Toggle(id) => Some(id),
                    Hit::Slider { .. } => None,
                },
            );
        let row = widgets::row_at(&self.layout, cy, self.offset)
            .filter(|&i| self.spec.widgets[i].hoverable())
            // The Clear capsule only lights when the cursor is inside it.
            .filter(|&i| {
                !matches!(self.spec.widgets[i], widgets::Widget::NcClear { .. }) || hid.is_some()
            });
        (row, hid)
    }

    /// Recompute hover from the last mouse position (content may move under a still cursor).
    fn refresh_hover(&mut self) {
        let (row, id) = match self.mouse {
            Some((cx, cy)) => self.hover_at(cx, cy),
            None => (None, None),
        };
        self.hover = row;
        self.hover_id = id;
    }

    fn card_point(&self, lparam: LPARAM) -> (f32, f32) {
        let cx = (lparam.0 & 0xFFFF) as i16 as f32 / self.scale - self.margin;
        let cy = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / self.scale - self.margin;
        (cx, cy)
    }

    fn emit(&mut self, ev: Event) -> bool {
        match (self.on_event)(ev) {
            Outcome::Keep => false,
            Outcome::Update(mut spec) => {
                spec.radius = effective_radius(spec.radius, self.min_radius);
                // Periodic refresh with unchanged content: no repaint needed.
                if matches!(ev, Event::Refresh) && !anim::needs_repaint(&self.spec, &spec) {
                    return false;
                }
                self.apply_spec(spec);
                false
            }
            Outcome::Close => true,
        }
    }

    fn mouse_move(&mut self, lparam: LPARAM) -> bool {
        let (cx, cy) = self.card_point(lparam);
        if let Some((id, left, right)) = self.drag {
            let val = widgets::slider_value(cx, left, right);
            return self.emit(Event::Slide(id, val));
        }
        if let Some(id) = self.field_drag {
            let (ox, _) = widgets::field_text_origin(&self.spec);
            let idx = widgets::field_caret_at(id, self.masked(id), cx - ox, &self.fonts);
            textedit::with(id, |t| t.set_caret(idx, true));
            self.paint();
            return false;
        }
        if !self.tracking {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            // SAFETY: valid local struct.
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
            self.tracking = true;
        }
        self.mouse = Some((cx, cy));
        let (next, next_id) = self.hover_at(cx, cy);
        if next != self.hover || next_id != self.hover_id {
            self.hover = next;
            self.hover_id = next_id;
            self.paint();
        }
        false
    }

    fn button_down(&mut self, lparam: LPARAM) -> bool {
        let (cx, cy) = self.card_point(lparam);
        if cx < 0.0 || cx > self.layout.width || cy < 0.0 || cy > self.view {
            // A click in the shadow area outside the card closes the panel.
            return true;
        }
        let Some((_, hit)) = widgets::hit(&self.spec, &self.layout, cx, cy, self.offset) else {
            return false;
        };
        if let Hit::Click(id) = hit {
            if widgets::fields(&self.spec).contains(&id) {
                // Click in a text field: focus and place the caret (no Click sent to the owner).
                let (ox, _) = widgets::field_text_origin(&self.spec);
                let masked = self.masked(id);
                let idx = widgets::field_caret_at(id, masked, cx - ox, &self.fonts);
                let extend = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
                textedit::with(id, |t| t.set_caret(idx, extend));
                self.focus = Some(id);
                self.field_drag = Some(id);
                self.last_input = frame::now_ms();
                // SAFETY: our own window.
                unsafe {
                    SetCapture(self.hwnd);
                }
                self.paint();
                return false;
            }
        }
        match hit {
            Hit::Slider {
                id,
                track_left,
                track_right,
            } => {
                self.drag = Some((id, track_left, track_right));
                // SAFETY: our own window.
                unsafe {
                    SetCapture(self.hwnd);
                }
                let val = widgets::slider_value(cx, track_left, track_right);
                self.emit(Event::Slide(id, val))
            }
            other => {
                self.pressed = Some(other);
                if let Some((row, hit)) =
                    widgets::hit(&self.spec, &self.layout, cx, cy, self.offset)
                {
                    let id = match hit {
                        Hit::Click(id) | Hit::Toggle(id) => Some(id),
                        Hit::Slider { .. } => None,
                    };
                    let instant = crate::motion::reduced();
                    self.press = Some(Pressing {
                        row,
                        id,
                        amount: if instant { 1.0 } else { 0.0 },
                        target: 1.0,
                    });
                    if instant {
                        self.paint();
                    } else {
                        self.ensure_frames();
                    }
                }
                false
            }
        }
    }

    fn button_up(&mut self, lparam: LPARAM) -> bool {
        if self.drag.take().is_some() {
            // SAFETY: our own capture.
            unsafe {
                if GetCapture() == self.hwnd {
                    let _ = ReleaseCapture();
                }
            }
            return false;
        }
        if self.field_drag.take().is_some() {
            // SAFETY: our own capture.
            unsafe {
                if GetCapture() == self.hwnd {
                    let _ = ReleaseCapture();
                }
            }
            return false;
        }
        self.release_press();
        let Some(pressed) = self.pressed.take() else {
            return false;
        };
        let (cx, cy) = self.card_point(lparam);
        let Some((_, now)) = widgets::hit(&self.spec, &self.layout, cx, cy, self.offset) else {
            return false;
        };
        if now != pressed {
            return false;
        }
        match now {
            Hit::Click(id) => self.emit(Event::Click(id)),
            Hit::Toggle(id) => self.emit(Event::Toggle(id)),
            Hit::Slider { .. } => false,
        }
    }

    fn release_press(&mut self) {
        if let Some(p) = self.press.as_mut() {
            p.target = 0.0;
            if !crate::motion::reduced() {
                self.ensure_frames();
            } else {
                self.press = None;
                self.paint();
            }
        }
    }

    fn right_up(&mut self, lparam: LPARAM) -> bool {
        let (cx, cy) = self.card_point(lparam);
        match widgets::hit(&self.spec, &self.layout, cx, cy, self.offset) {
            Some((_, Hit::Click(id))) => self.emit(Event::RightClick(id)),
            _ => false,
        }
    }

    fn wheel(&mut self, wparam: WPARAM, lparam: LPARAM) -> bool {
        let mut p = POINT {
            x: (lparam.0 & 0xFFFF) as i16 as i32,
            y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
        };
        // SAFETY: our own hwnd.
        if !unsafe { ScreenToClient(self.hwnd, &mut p) }.as_bool() {
            return false;
        }
        let cx = p.x as f32 / self.scale - self.margin;
        let cy = p.y as f32 / self.scale - self.margin;
        let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as i32;
        let notches = delta / 120;
        if notches == 0 {
            return false;
        }
        if let Some((_, Hit::Slider { id, .. })) =
            widgets::hit(&self.spec, &self.layout, cx, cy, self.offset)
        {
            // SAFETY: no preconditions.
            let fine = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
            return self.emit(Event::WheelSlider(id, notches, fine));
        }
        let max_off = (self.layout.height - self.view).max(0.0);
        if max_off > 0.5 {
            let next = (self.offset - notches as f32 * 36.0).clamp(0.0, max_off);
            if (next - self.offset).abs() > 0.1 {
                self.offset = next;
                self.paint();
            }
        }
        false
    }

    /// A field changed: notify the owner, then repaint.
    fn field_changed(&mut self, id: u32) -> bool {
        self.last_input = frame::now_ms();
        let close = self.emit(Event::Changed(id));
        if !close {
            self.paint();
        }
        close
    }

    fn masked(&self, id: u32) -> bool {
        widgets::field_info(&self.spec, id).unwrap_or(false)
    }

    fn key(&mut self, vk: u16) -> bool {
        // SAFETY: no preconditions.
        let (ctrl, shift) = unsafe {
            (
                GetKeyState(VK_CONTROL.0 as i32) < 0,
                GetKeyState(VK_SHIFT.0 as i32) < 0,
            )
        };
        let key = VIRTUAL_KEY(vk);
        if let Some(f) = self.focus {
            // 0 = nothing, 1 = only the caret/selection moved, 2 = content changed.
            let effect = match key {
                VK_ESCAPE => return self.emit(Event::Cancel),
                VK_RETURN => return self.emit(Event::Submit(f)),
                VK_TAB => {
                    let fields = widgets::fields(&self.spec);
                    if fields.len() > 1 {
                        let at = fields.iter().position(|&x| x == f).unwrap_or(0);
                        let next = if shift {
                            (at + fields.len() - 1) % fields.len()
                        } else {
                            (at + 1) % fields.len()
                        };
                        self.focus = Some(fields[next]);
                        self.last_input = frame::now_ms();
                        self.paint();
                    }
                    return false;
                }
                VK_LEFT => {
                    textedit::with(f, |t| t.left(shift));
                    1
                }
                VK_RIGHT => {
                    textedit::with(f, |t| t.right(shift));
                    1
                }
                VK_HOME => {
                    textedit::with(f, |t| t.home(shift));
                    1
                }
                VK_END => {
                    textedit::with(f, |t| t.end(shift));
                    1
                }
                VK_BACK => 1 + u8::from(textedit::with(f, |t| t.backspace())),
                VK_DELETE => 1 + u8::from(textedit::with(f, |t| t.delete())),
                VIRTUAL_KEY(0x41) if ctrl => {
                    textedit::with(f, |t| t.select_all());
                    1
                }
                VIRTUAL_KEY(0x56) if ctrl => match read_clipboard_text() {
                    Some(mut c) => {
                        let changed = textedit::with(f, |t| t.paste(&c));
                        crate::system::wifi_model::zeroize(&mut c);
                        1 + u8::from(changed)
                    }
                    None => 0,
                },
                VIRTUAL_KEY(0x43) | VIRTUAL_KEY(0x58) if ctrl => {
                    // Copy/cut only when not masked.
                    let mut e = 0;
                    if !self.masked(f) {
                        let sel = textedit::with(f, |t| t.selected_text());
                        if !sel.is_empty() {
                            write_clipboard_text(self.hwnd, &sel);
                            if key == VIRTUAL_KEY(0x58) {
                                textedit::with(f, |t| t.backspace());
                                e = 2;
                            }
                        }
                    }
                    e
                }
                _ => 0,
            };
            return match effect {
                2 => self.field_changed(f),
                1 => {
                    self.last_input = frame::now_ms();
                    self.paint();
                    false
                }
                _ => false,
            };
        }
        let dir = match key {
            VK_UP => Some(widgets::NavDir::Up),
            VK_DOWN => Some(widgets::NavDir::Down),
            VK_LEFT => Some(widgets::NavDir::Left),
            VK_RIGHT => Some(widgets::NavDir::Right),
            _ => None,
        };
        if let Some(dir) = dir {
            // Picker (control list): arrows move the highlight, same as mouse hover.
            let items = widgets::nav_items(&self.spec);
            let cur = self
                .hover_id
                .and_then(|id| items.iter().position(|&(_, x)| x == id));
            if let Some(next) = widgets::nav_step(cur, items.len(), 1, dir) {
                let (row, id) = items[next];
                if self.hover != Some(row) || self.hover_id != Some(id) {
                    self.hover = Some(row);
                    self.hover_id = Some(id);
                    self.paint();
                }
            }
            return false;
        }
        match key {
            VK_ESCAPE if self.spec.anim.esc_cancel => self.emit(Event::Cancel),
            VK_ESCAPE => true,
            VK_RETURN | VK_SPACE if self.hover_id.is_some() && self.spec.anim.esc_cancel => {
                match self.hover_id {
                    Some(id) => self.emit(Event::Click(id)),
                    None => false,
                }
            }
            VK_SPACE => false,
            VK_RETURN => {
                if let (true, Some(id)) = (self.spec.anim.esc_cancel, self.hover_id) {
                    self.emit(Event::Click(id))
                } else if let Some(id) = self.spec.enter_id {
                    self.emit(Event::Click(id))
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    /// WM_CHAR: insert a character into the focused field (surrogates joined; IME arrives here).
    fn on_char(&mut self, unit: u16) -> bool {
        let Some(f) = self.focus else {
            return false;
        };
        let ch = match unit {
            0xD800..=0xDBFF => {
                self.high = Some(unit);
                return false;
            }
            0xDC00..=0xDFFF => match self.high.take() {
                Some(h) => char::decode_utf16([h, unit]).next().and_then(|r| r.ok()),
                None => None,
            },
            u => {
                self.high = None;
                char::from_u32(u as u32)
            }
        };
        let Some(ch) = ch.filter(|c| !c.is_control()) else {
            return false;
        };
        let mut buf = [0u8; 4];
        let changed = textedit::with(f, |t| t.insert(ch.encode_utf8(&mut buf)));
        if changed {
            self.field_changed(f)
        } else {
            false
        }
    }

    fn destroy(mut self, animate: bool) {
        let hwnd = self.hwnd;
        // SAFETY: our own window and timer.
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_REFRESH);
            frame::stop(hwnd);
            textedit::clear_all();
            if GetCapture() == hwnd {
                let _ = ReleaseCapture();
            }
            // Return focus right away so user input is not delayed by the close animation.
            if GetForegroundWindow() == hwnd && IsWindow(Some(self.previous)).as_bool() {
                let _ = SetForegroundWindow(self.previous);
            }
        }
        if animate && !crate::motion::reduced() {
            if let Some(host) = self.host.take() {
                let m_px = self.px(self.margin) as f32;
                let anchor = (m_px + self.card.width() as f32 / 2.0, m_px);
                let motion = self.motion();
                let started = with_composer(&self.gpu, |c| host.close_anim(c, anchor, &motion));
                if started {
                    // Make the window click-through while the close animation runs.
                    // SAFETY: our own window.
                    unsafe {
                        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
                        SetWindowLongW(
                            hwnd,
                            GWL_EXSTYLE,
                            ex | (WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0) as i32,
                        );
                        SetTimer(Some(hwnd), TIMER_GHOST, motion.fade_out.ms + 20, None);
                    }
                    GHOSTS.with_borrow_mut(|g| g.push(Ghost { hwnd, _host: host }));
                    return;
                }
                drop(host);
            }
        }
        drop(self.host);
        // SAFETY: our own window, on this thread.
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }
}

/// Clipboard text (CF_UNICODETEXT) or None.
pub(crate) fn read_clipboard_text() -> Option<String> {
    use windows::Win32::Foundation::{HANDLE, HGLOBAL};
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    const CF_UNICODETEXT: u32 = 13;
    // SAFETY: the clipboard is opened and closed here; global memory is locked while read.
    unsafe {
        OpenClipboard(None).ok()?;
        let result = (|| {
            let h: HANDLE = GetClipboardData(CF_UNICODETEXT).ok()?;
            let ptr = GlobalLock(HGLOBAL(h.0)) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let mut len = 0usize;
            while len < 4096 && *ptr.add(len) != 0 {
                len += 1;
            }
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
            let _ = GlobalUnlock(HGLOBAL(h.0));
            Some(text)
        })();
        let _ = CloseClipboard();
        result
    }
}

/// Copy text to the clipboard (CF_UNICODETEXT).
fn write_clipboard_text(owner: HWND, text: &str) {
    use windows::Win32::Foundation::{HANDLE, HGLOBAL};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    const CF_UNICODETEXT: u32 = 13;
    let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    // SAFETY: global memory is handed to the clipboard on success; the system frees it.
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) {
            let ptr = GlobalLock(mem) as *mut u16;
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
                let _ = GlobalUnlock(mem);
                let _ = SetClipboardData(CF_UNICODETEXT, Some(HANDLE(HGLOBAL(mem.0).0)));
            }
        }
        let _ = CloseClipboard();
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_PAINT {
        let _ = ValidateRect(Some(hwnd), None);
        return LRESULT(0);
    }
    if msg == WM_TIMER && wparam.0 == TIMER_GHOST {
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
    if msg == WM_NCHITTEST {
        // While the card height changes, window area outside the visible card is click-through.
        let through = SESSION.with(|slot| {
            slot.try_borrow().ok().is_some_and(|slot| {
                slot.as_ref().is_some_and(|s| {
                    s.hwnd == hwnd
                        && s.click_through(
                            (lparam.0 & 0xFFFF) as i16 as i32,
                            ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                        )
                })
            })
        });
        if through {
            return LRESULT(HTTRANSPARENT as isize);
        }
    }
    if msg == frame::message() {
        // Before the borrow: the next frame may be posted even if this message is not handled.
        frame::ack(hwnd);
    }
    let handled = SESSION.with(|slot| {
        let mut slot = slot.try_borrow_mut().ok()?;
        let s = slot.as_mut()?;
        if s.hwnd != hwnd {
            return None;
        }
        let close_now = match msg {
            WM_MOUSEMOVE => s.mouse_move(lparam),
            WM_MOUSELEAVE => {
                s.tracking = false;
                s.mouse = None;
                s.release_press();
                let changed = s.hover.take().is_some() || s.hover_id.take().is_some();
                if changed {
                    s.paint();
                }
                false
            }
            WM_LBUTTONDOWN => s.button_down(lparam),
            WM_LBUTTONUP => s.button_up(lparam),
            WM_RBUTTONUP => s.right_up(lparam),
            WM_MOUSEWHEEL => s.wheel(wparam, lparam),
            WM_KEYDOWN | WM_SYSKEYDOWN => s.key(wparam.0 as u16),
            WM_CHAR => s.on_char(wparam.0 as u16),
            WM_TIMER if wparam.0 == TIMER_REFRESH => s.emit(Event::Refresh),
            _ if msg == frame::message() => s.tick(),
            WM_CAPTURECHANGED => {
                s.drag = None;
                false
            }
            WM_ACTIVATE if (wparam.0 & 0xFFFF) as u32 == WA_INACTIVE => true,
            WM_CANCELMODE => true,
            _ => return None,
        };
        if close_now {
            if let Some(done) = slot.take() {
                finish(done, true);
            }
        }
        Some(())
    });
    if handled.is_some() && msg != WM_ACTIVATE && msg != WM_CAPTURECHANGED {
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

#[cfg(test)]
mod anim_tests {
    use super::*;
    use crate::bar::{bluetooth, wifi};
    use crate::menu::widgets::{layout, SpecAnim, Widget};

    fn plan(old: &PanelSpec, new: &PanelSpec) -> Option<(anim::Transition, bool)> {
        plan_content(old, &layout(old).rows, new, &layout(new).rows)
    }

    #[test]
    fn list_to_password_slides_forward_and_back_reverses() {
        let (list, pw) = (wifi::preview_spec("list"), wifi::preview_spec("password"));
        let (t, screen) = plan(&list, &pw).unwrap();
        assert!(screen);
        assert_eq!(t.leaving.len(), list.widgets.len());
        assert_eq!(t.rows.len(), pw.widgets.len());
        // Forward: old content to the left (-6), new content from the right (+8).
        assert!(t.leaving.iter().all(|l| l.slide == -anim::SCREEN_OUT_SLIDE));
        assert!(t
            .rows
            .iter()
            .all(|r| r.dx0 == anim::SCREEN_IN_SLIDE && r.alpha0 == 0.0));
        let (b, _) = plan(&pw, &list).unwrap();
        assert!(b.leaving.iter().all(|l| l.slide == anim::SCREEN_OUT_SLIDE));
        assert!(b.rows.iter().all(|r| r.dx0 == -anim::SCREEN_IN_SLIDE));
    }

    #[test]
    fn phases_are_ordered_and_total_within_250ms() {
        let (t, _) = plan(&wifi::preview_spec("list"), &wifi::preview_spec("password")).unwrap();
        let out_end = t
            .leaving
            .iter()
            .map(anim::LeaveAnim::end)
            .fold(0.0, f64::max);
        assert_eq!(out_end, anim::SCREEN_OUT_MS);
        let in_start = t.rows.iter().map(|r| r.delay).fold(f64::MAX, f64::min);
        assert!(
            in_start < out_end,
            "new content starts before the old one ends"
        );
        assert!(in_start > 0.0);
        assert!(t.end() <= 250.0);
        // Start: old content full, new content invisible; end: the reverse.
        assert_eq!(t.leaving[0].fx(0.0).alpha, 1.0);
        assert_eq!(t.rows[0].fx(0.0).alpha, 0.0);
        assert_eq!(t.leaving[0].fx(t.end()).alpha, 0.0);
        assert_eq!(t.rows[0].fx(t.end()), anim::RowFx::NONE);
        // Monotonic progress.
        let a: Vec<f32> = (0..=25)
            .map(|k| t.rows[0].fx(k as f64 * 10.0).alpha)
            .collect();
        assert!(a.windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn identical_spec_has_no_animation_and_interrupt_reaches_final_state() {
        let list = wifi::preview_spec("list");
        assert!(plan(&list, &list).is_none());
        // Interruption: list -> password, then back to the list before finishing: the new plan is computed
        // from the current spec, and the end state is the new spec with no leftover effects.
        let pw = wifi::preview_spec("password");
        let (t, _) = plan(&pw, &list).unwrap();
        assert_eq!(t.rows.len(), list.widgets.len());
        assert!(t.rows.iter().all(|r| r.fx(t.end()) == anim::RowFx::NONE));
        assert!(t.leaving.iter().all(|l| l.finished(t.end())));
    }

    #[test]
    fn wrong_password_shakes_only_the_field_within_220ms() {
        let (pw, wrong) = (
            wifi::preview_spec("password"),
            wifi::preview_spec("password-shake"),
        );
        let (t, screen) = plan(&pw, &wrong).unwrap();
        assert!(!screen);
        let field = wrong
            .widgets
            .iter()
            .position(|w| matches!(w, Widget::TextField { .. }))
            .unwrap();
        assert_eq!(t.rows[field].shake, anim::SHAKE_AMP);
        assert!(t
            .rows
            .iter()
            .enumerate()
            .all(|(i, r)| i == field || r.shake == 0.0));
        assert!(t.end() <= 250.0);
        // The error message drops from above (-6) while fading in.
        let err = wrong
            .widgets
            .iter()
            .position(|w| matches!(w, Widget::Paragraph { error: true, .. }))
            .unwrap();
        assert_eq!(t.rows[err].dy0, -anim::ERROR_DROP);
        assert_eq!(t.rows[err].alpha0, 0.0);
        // Shake: two cycles, within +-4 pt, ending at rest.
        let samples: Vec<f32> = (0..220).map(|ms| t.rows[field].fx(ms as f64).dx).collect();
        assert!(samples.iter().all(|d| d.abs() <= anim::SHAKE_AMP + 1e-3));
        let crossings = samples.windows(2).filter(|w| w[0] * w[1] < 0.0).count();
        assert!((3..=5).contains(&crossings), "{crossings}");
        assert_eq!(t.rows[field].fx(t.end()).dx, 0.0);
    }

    #[test]
    fn shake_with_screen_change_still_fits_250ms() {
        let (list, wrong) = (
            wifi::preview_spec("list"),
            wifi::preview_spec("password-shake"),
        );
        let (t, screen) = plan(&list, &wrong).unwrap();
        assert!(screen);
        assert!(t.end() <= 250.0, "{}", t.end());
        assert!(t.rows.iter().any(|r| r.shake > 0.0));
    }

    #[test]
    fn effective_radius_never_below_style_minimum() {
        use crate::config::LookStyle::{Classic, Clear, Frosted};
        for req in [10.0_f32, 12.0, 16.0, 18.0] {
            for look in [Classic, Clear, Frosted] {
                assert!(effective_radius(req, min_radius(look)) >= min_radius(look));
                assert!(effective_radius(req, min_radius(look)) >= req);
            }
        }
        assert_eq!(effective_radius(12.0, min_radius(Classic)), 12.0);
        assert_eq!(effective_radius(12.0, min_radius(Clear)), 20.0);
        assert_eq!(effective_radius(12.0, min_radius(Frosted)), 14.0);
        assert_eq!(effective_radius(18.0, min_radius(Clear)), 20.0);
    }

    #[test]
    fn reduce_motion_means_no_animation_at_all() {
        let (a, b) = (wifi::preview_spec("list"), wifi::preview_spec("password"));
        assert!(should_animate(true, &a, &b));
        assert!(!should_animate(false, &a, &b));
        // Panels without a screen number, other than Notification Center, take no part.
        let plain = PanelSpec {
            anim: SpecAnim::default(),
            ..a.clone()
        };
        assert!(!should_animate(true, &plain, &b));
    }

    #[test]
    fn card_height_is_monotone_from_old_to_new_both_ways() {
        for (from, to) in [(600.0_f32, 160.0_f32), (160.0, 600.0)] {
            assert_eq!(anim::card_height(from, to, 0.0), from);
            assert_eq!(anim::card_height(from, to, anim::CARD_MS), to);
            assert_eq!(anim::card_height(from, to, anim::CARD_MS * 3.0), to);
            let hs: Vec<f32> = (0..=25)
                .map(|k| anim::card_height(from, to, k as f64 * 10.0))
                .collect();
            let dir = (to - from).signum();
            assert!(hs.windows(2).all(|w| (w[1] - w[0]) * dir >= 0.0), "{hs:?}");
            assert!(hs.iter().all(|h| *h >= from.min(to) && *h <= from.max(to)));
        }
        // Ease-out: more than half way at mid time.
        let mid = anim::card_height(600.0, 160.0, anim::CARD_MS / 2.0);
        assert!(mid < 380.0, "{mid}");
    }

    #[test]
    fn card_move_decisions() {
        // Reduce motion, same height, or the top position changed: jump.
        assert_eq!(plan_card(false, true, 600, 600.0, 160), CardMove::Immediate);
        assert_eq!(plan_card(true, false, 600, 600.0, 160), CardMove::Immediate);
        assert_eq!(plan_card(true, true, 600, 160.0, 160), CardMove::Immediate);
        // Shrinking: the window is not enlarged; animate from the visible height.
        assert_eq!(
            plan_card(true, true, 600, 600.0, 160),
            CardMove::Animate {
                from: 600.0,
                to: 160.0,
                grow_window: false
            }
        );
        // Growing: the window is enlarged once.
        assert_eq!(
            plan_card(true, true, 160, 160.0, 600),
            CardMove::Animate {
                from: 160.0,
                to: 600.0,
                grow_window: true
            }
        );
    }

    /// Count SetWindowPos calls over a sequence of height changes (pure window model).
    fn window_calls(steps: &[(f32, i32)]) -> (usize, i32) {
        // (visible height at the change, new height); the window starts at the first height.
        let mut window = steps[0].1;
        let mut calls = 0;
        let mut target = window;
        for &(shown, new_h) in &steps[1..] {
            if let CardMove::Animate { grow_window, .. } =
                plan_card(true, true, window, shown, new_h)
            {
                if grow_window {
                    window = new_h;
                    calls += 1;
                }
                target = new_h;
            }
        }
        if needs_final_resize(window, target) {
            window = target;
            calls += 1;
        }
        (calls, window)
    }

    #[test]
    fn window_is_resized_at_most_twice_per_transition() {
        // Shrinking: 0 at the start + 1 at the end. Growing: 1 at the start + 0 at the end.
        assert_eq!(window_calls(&[(600.0, 600), (600.0, 160)]), (1, 160));
        assert_eq!(window_calls(&[(160.0, 160), (160.0, 600)]), (1, 600));
        // Interruption: shrink, then grow midway (visible 400): the window is still 600,
        // so no enlargement is needed; 1 call at the end.
        assert_eq!(
            window_calls(&[(600.0, 600), (600.0, 160), (400.0, 500)]),
            (1, 500)
        );
        // Grow then shrink midway: 1 enlargement + 1 at the end = 2.
        assert_eq!(
            window_calls(&[(160.0, 160), (160.0, 600), (300.0, 100)]),
            (2, 100)
        );
    }

    #[test]
    fn interrupt_starts_from_visible_height_not_old_target() {
        let a = CardAnim {
            from: 600.0,
            to: 160.0,
            start: 1000.0,
            target: Rect::default(),
        };
        let mid = a.height(1100.0);
        assert!(mid < 600.0 && mid > 160.0);
        // Interrupt to 400: the new animation starts from `mid`, not 160 or 600.
        match plan_card(true, true, 600, mid, 400) {
            CardMove::Animate { from, to, .. } => {
                assert_eq!((from, to), (mid, 400.0));
                let b = CardAnim {
                    from,
                    to,
                    start: 1100.0,
                    target: Rect::default(),
                };
                assert_eq!(b.height(1100.0), mid);
                assert_eq!(b.height(1100.0 + anim::CARD_MS), 400.0);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn area_outside_visible_card_is_click_through() {
        let card = Rect {
            left: 100,
            top: 50,
            right: 420,
            bottom: 650,
        };
        // Visible height 200: y up to 250 belongs to the card, below that is click-through.
        assert!(!outside_card(card, 200.0, 200, 100));
        assert!(!outside_card(card, 200.0, 100, 50));
        assert!(outside_card(card, 200.0, 200, 250));
        assert!(outside_card(card, 200.0, 200, 640));
        assert!(outside_card(card, 200.0, 99, 100));
        assert!(outside_card(card, 200.0, 420, 100));
        assert!(outside_card(card, 200.0, 200, 49));
    }

    #[test]
    fn rows_move_between_sections_instead_of_leaving() {
        // A device moving from Other to My Devices is recognized by name (the id changes).
        let dev = |id: u32, label: &str| Widget::DeviceRow {
            id,
            label: label.into(),
            icon: "\u{E702}",
            status: String::new(),
            active: false,
            busy: false,
            forget_id: 0,
        };
        assert_eq!(
            widgets::row_key(&dev(100, "Soundbar")),
            widgets::row_key(&dev(103, "Soundbar"))
        );
        assert_ne!(
            widgets::row_key(&dev(100, "Soundbar")),
            widgets::row_key(&dev(100, "Pixel 8"))
        );
        let mut old = bluetooth::preview_spec("list");
        let mut new = old.clone();
        // The last device (Unknown Device) is removed, the first moves to the end.
        new.widgets.pop();
        assert!(old.anim.screen == new.anim.screen);
        old.widgets.push(Widget::Separator);
        let (t, screen) = plan(&old, &new).unwrap();
        assert!(!screen);
        assert!(t.matched.iter().filter(|m| m.is_some()).count() >= new.widgets.len() - 1);
        assert!(!t.leaving.is_empty());
    }

    #[test]
    fn connected_check_pops_in_and_pin_code_scales_in() {
        let (c, ok) = (
            wifi::preview_spec("connecting"),
            wifi::preview_spec("connected"),
        );
        let (t, screen) = plan(&c, &ok).unwrap();
        assert!(!screen);
        let pops: Vec<&anim::RowAnim> = t
            .rows
            .iter()
            .filter(|r| r.scale0 == anim::POP_FROM)
            .collect();
        assert_eq!(pops.len(), 1);
        assert_eq!(pops[0].dur, anim::POP_MS);
        assert!(pops[0].fx(0.0).scale < 1.0 && pops[0].fx(anim::POP_MS).scale == 1.0);
        // PIN code: scale 0.96 -> 1 plus fade when the pairing screen enters.
        let (t, _) = plan(
            &bluetooth::preview_spec("list"),
            &bluetooth::preview_spec("pair-match"),
        )
        .unwrap();
        let spec = bluetooth::preview_spec("pair-match");
        let code = spec
            .widgets
            .iter()
            .position(|w| matches!(w, Widget::BigCode { .. }))
            .unwrap();
        assert_eq!(t.rows[code].scale0, anim::CODE_FROM);
        assert_eq!(t.rows[code].alpha0, 0.0);
    }

    #[test]
    fn button_and_focus_fades_are_smooth_and_interruptible() {
        let f = BtnFade {
            ok_id: 11,
            from: 0.0,
            to: 1.0,
            since: 1000.0,
        };
        assert_eq!(f.amount(1000.0), 0.0);
        assert!((f.amount(1000.0 + anim::BTN_FADE_MS) - 1.0).abs() < 1e-6);
        assert!(f.done(1100.0));
        let v: Vec<f32> = (0..=10)
            .map(|k| f.amount(1000.0 + 10.0 * k as f64))
            .collect();
        assert!(v.windows(2).all(|w| w[0] <= w[1]));
        // Reversed midway: starts from the visible value (no jump).
        let mid = f.amount(1040.0);
        let back = BtnFade {
            ok_id: 11,
            from: mid,
            to: 0.0,
            since: 1040.0,
        };
        assert!((back.amount(1040.0) - mid).abs() < 1e-6);
        assert!(back.amount(1140.0) < 1e-6);
        // Focus ring: 0 -> 1 over 120 ms.
        assert_eq!(anim::fade_amount(5.0, 5.0, anim::FOCUS_FADE_MS), 0.0);
        assert_eq!(
            anim::fade_amount(5.0, 5.0 + anim::FOCUS_FADE_MS, anim::FOCUS_FADE_MS),
            1.0
        );
    }

    #[test]
    fn card_radius_never_drops_below_the_look_minimum_on_updates() {
        use crate::config::LookStyle;
        // The initial spec and periodic updates (radius 12 from the owner) must end up with the same radius.
        for look in [LookStyle::Classic, LookStyle::Clear, LookStyle::Frosted] {
            let min = min_radius(look);
            let open = effective_radius(12.0, min);
            let refreshed = effective_radius(12.0, min);
            assert_eq!(open, refreshed, "{look:?}");
            assert!(open >= min && open >= 12.0);
        }
        assert_eq!(effective_radius(12.0, 20.0), 20.0);
        assert_eq!(effective_radius(18.0, 14.0), 18.0);
    }
}
