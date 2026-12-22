//! Jendela panel status (Baterai, Suara, dan panel berikutnya) di atas mesin blur `menu::host`.
//!
//! Menutup otomatis saat kehilangan fokus (klik di luar, Alt+Tab, tombol Windows), tekan Esc,
//! atau klik ulang di bar (dengan penjaga 300 ms agar klik ulang tidak langsung membuka lagi).
//! Tidak ada timer saat tertutup; timer segarkan (opsional, mis. 1 dtk untuk Baterai) hanya hidup
//! selama panel terbuka.

use std::cell::{OnceCell, RefCell};
use std::time::{Duration, Instant};

use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use windows::Win32::Graphics::Gdi::{ScreenToClient, ValidateRect};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE,
    TRACKMOUSEEVENT, VIRTUAL_KEY, VK_ESCAPE, VK_RETURN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::draw;
use super::host::Host;
use super::model::{self, Rect};
use super::widgets::{self, Hit, PanelCard, PanelFonts, PanelLayout, PanelSpec};
use super::{bring_to_front, monitor_at, post, with_composer};
use crate::motion::Motion;
use crate::render::Gpu;
use crate::theme::PanelLook;

/// Panel tertutup. wparam = tag panel.
pub const WM_PANEL_DONE: u32 = WM_APP + 45;

const CLASS: PCWSTR = w!("WictopPanel");
const SHADOW_MARGIN: f32 = 24.0;
const SCREEN_EDGE: f32 = 5.0;
const TIMER_REFRESH: usize = 1;
const TIMER_GHOST: usize = 2;
const REOPEN_GUARD: Duration = Duration::from_millis(300);

/// Kejadian interaksi dari dalam panel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    Click(u32),
    /// Klik kanan pada baris yang bisa diklik (mis. aplikasi tray: menu konteks aslinya).
    RightClick(u32),
    Toggle(u32),
    Slide(u32, f32),
    WheelSlider(u32, i32, bool),
    Refresh,
}

/// Tanggapan pemilik terhadap kejadian panel.
pub enum Outcome {
    Keep,
    Update(PanelSpec),
    Close,
}

/// Callback kejadian panel.
pub type Handler = Box<dyn FnMut(Event) -> Outcome>;

pub struct Request {
    pub owner: HWND,
    pub tag: usize,
    /// Sudut kiri atas kartu (piksel layar): tepi kiri item, tepi bawah bar + 1 pt.
    pub x: i32,
    pub y: i32,
    pub look: PanelLook,
    pub font: String,
    pub font_size: f32,
    pub spec: PanelSpec,
    /// Interval segarkan saat terbuka (ms); None = tanpa timer.
    pub refresh_ms: Option<u32>,
    pub on_event: Handler,
}

struct Session {
    owner: HWND,
    /// Jendela depan sebelum panel dibuka; fokus dikembalikan ke sana saat panel ditutup.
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
    /// Halaman terakhir digambar sebagai modul kaca terpisah.
    floating: bool,
    refresh_ms: Option<u32>,
    on_event: Box<dyn FnMut(Event) -> Outcome>,
}

struct Ghost {
    hwnd: HWND,
    _host: Host,
}

thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
    static GHOSTS: RefCell<Vec<Ghost>> = const { RefCell::new(Vec::new()) };
    static LAST_CLOSED: RefCell<Option<(usize, Instant)>> = const { RefCell::new(None) };
}

fn drop_ghosts() {
    let list = GHOSTS.with_borrow_mut(std::mem::take);
    for g in list {
        // SAFETY: jendela milik kita.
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
            // SAFETY: pendaftaran kelas jendela biasa.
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

pub(super) fn animations_enabled() -> bool {
    let mut enabled = BOOL(1);
    // SAFETY: struct keluaran BOOL dengan ukuran yang sesuai.
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut enabled as *mut BOOL as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    enabled.as_bool()
}

pub fn open(gpu: &Gpu, req: Request) -> bool {
    register();
    // Tutup panel lama dan sisa animasi tutup sebelumnya secara instan.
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

/// True kalau panel dengan `tag` ini baru saja ditutup (< 300 ms lalu).
pub fn recently_closed(tag: usize) -> bool {
    LAST_CLOSED
        .with_borrow(|last| last.is_some_and(|(t, at)| t == tag && at.elapsed() < REOPEN_GUARD))
}

/// Perbarui isi panel yang sedang terbuka (mis. dari WM_VOLUME / WM_POWERBROADCAST).
pub fn update(spec: PanelSpec) {
    SESSION.with(|slot| {
        if let Ok(mut slot) = slot.try_borrow_mut() {
            if let Some(s) = slot.as_mut() {
                s.apply_spec(spec);
            }
        }
    });
}

/// Naikkan panel ke atas bar dan pill.
pub fn raise() {
    SESSION.with(|slot| {
        if let Ok(slot) = slot.try_borrow() {
            if let Some(s) = slot.as_ref() {
                // SAFETY: jendela milik kita.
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
    /// Gerak buka/tutup: Pusat Kontrol Tahoe/Golden Gate punya kurvanya sendiri.
    fn motion(&self) -> Motion {
        if self.look.floating {
            Motion::control_center()
        } else {
            Motion::panel(self.look.glass)
        }
    }

    fn new(gpu: &Gpu, r: Request) -> Option<Self> {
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
        // SAFETY: kelas sudah terdaftar; jendela popup tanpa pointer data.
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
            // SAFETY: tanpa prasyarat; dibaca sebelum panel mengambil fokus.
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
        };
        s.arrange();
        s.paint();
        if animations_enabled() {
            let m_px = s.px(s.margin) as f32;
            let anchor = (m_px + s.card.width() as f32 / 2.0, m_px);
            with_composer(&s.gpu, |c| {
                if let Some(h) = s.host.as_ref() {
                    h.open_anim(c, anchor, &s.motion());
                }
            });
        }
        // SAFETY: jendela milik kita.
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

    fn arrange(&mut self) {
        let (_, _, w, h) = self.window_rect();
        let m = self.px(self.margin) as f32;
        let card = (m, m, self.card.width() as f32, self.card.height() as f32);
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
        let card = PanelCard {
            spec: &self.spec,
            layout: &self.layout,
            hover: self.hover,
            hover_id: self.hover_id,
            offset: self.offset,
            view: self.view,
            margin: self.margin,
            look: &self.look,
            scale: self.scale,
        };
        let size = (self.layout.width, self.view);
        let margin = self.margin;
        let radius = self.spec.radius;
        // Modul kaca terpisah: tanpa bayangan wadah.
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
        let pieces: Vec<[f32; 5]> = widgets::take_pieces()
            .into_iter()
            .map(|p| p.map(|v| v * scale))
            .collect();
        if let Some(host) = self.host.as_mut() {
            host.set_pieces(&pieces);
        }
    }

    fn apply_spec(&mut self, spec: PanelSpec) {
        let new_layout = widgets::layout(&spec);
        let new_card = model::place_root(
            self.anchor_x,
            self.anchor_y,
            (self.px(new_layout.width), self.px(new_layout.height)),
            self.area,
            self.px(SCREEN_EDGE),
        );
        let resized = new_card != self.card || (spec.radius - self.spec.radius).abs() > 0.01;
        self.spec = spec;
        self.layout = new_layout;
        self.card = new_card;
        self.view = self.card.height() as f32 / self.scale;
        let max_off = (self.layout.height - self.view).max(0.0);
        self.offset = self.offset.clamp(0.0, max_off);
        if let Some(h) = self.hover {
            if h >= self.spec.widgets.len() || !self.spec.widgets[h].hoverable() {
                self.hover = None;
            }
        }
        self.hover_id = None;
        if resized {
            let (wx, wy, ww, wh) = self.window_rect();
            // SAFETY: jendela milik kita.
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
        self.paint();
    }

    fn card_point(&self, lparam: LPARAM) -> (f32, f32) {
        let cx = (lparam.0 & 0xFFFF) as i16 as f32 / self.scale - self.margin;
        let cy = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / self.scale - self.margin;
        (cx, cy)
    }

    fn emit(&mut self, ev: Event) -> bool {
        match (self.on_event)(ev) {
            Outcome::Keep => false,
            Outcome::Update(spec) => {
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
        if !self.tracking {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.hwnd,
                dwHoverTime: 0,
            };
            // SAFETY: struct lokal valid.
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
            self.tracking = true;
        }
        let (next, next_id) =
            if cx >= 0.0 && cx <= self.layout.width && cy >= 0.0 && cy <= self.view {
                let row = widgets::row_at(&self.layout, cy, self.offset)
                    .filter(|&i| self.spec.widgets[i].hoverable());
                let hid = widgets::hit(&self.spec, &self.layout, cx, cy, self.offset).and_then(
                    |(_, h)| match h {
                        Hit::Click(id) | Hit::Toggle(id) => Some(id),
                        Hit::Slider { .. } => None,
                    },
                );
                (row, hid)
            } else {
                (None, None)
            };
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
            // Klik di area bayangan di luar kartu -> tutup panel.
            return true;
        }
        let Some((_, hit)) = widgets::hit(&self.spec, &self.layout, cx, cy, self.offset) else {
            return false;
        };
        match hit {
            Hit::Slider {
                id,
                track_left,
                track_right,
            } => {
                self.drag = Some((id, track_left, track_right));
                // SAFETY: jendela milik kita.
                unsafe {
                    SetCapture(self.hwnd);
                }
                let val = widgets::slider_value(cx, track_left, track_right);
                self.emit(Event::Slide(id, val))
            }
            other => {
                self.pressed = Some(other);
                false
            }
        }
    }

    fn button_up(&mut self, lparam: LPARAM) -> bool {
        if self.drag.take().is_some() {
            // SAFETY: capture milik kita.
            unsafe {
                if GetCapture() == self.hwnd {
                    let _ = ReleaseCapture();
                }
            }
            return false;
        }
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
        // SAFETY: hwnd milik kita.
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
            // SAFETY: tanpa prasyarat.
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

    fn key(&mut self, vk: u16) -> bool {
        match VIRTUAL_KEY(vk) {
            VK_ESCAPE => true,
            VK_RETURN => {
                if let Some(id) = self.spec.enter_id {
                    self.emit(Event::Click(id))
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    fn destroy(mut self, animate: bool) {
        let hwnd = self.hwnd;
        // SAFETY: jendela dan timer milik kita.
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_REFRESH);
            if GetCapture() == hwnd {
                let _ = ReleaseCapture();
            }
            // Kembalikan fokus segera supaya interaksi pengguna tidak tertunda oleh animasi tutup.
            if GetForegroundWindow() == hwnd && IsWindow(Some(self.previous)).as_bool() {
                let _ = SetForegroundWindow(self.previous);
            }
        }
        if animate && animations_enabled() {
            if let Some(host) = self.host.take() {
                let m_px = self.px(self.margin) as f32;
                let anchor = (m_px + self.card.width() as f32 / 2.0, m_px);
                let motion = self.motion();
                let started = with_composer(&self.gpu, |c| host.close_anim(c, anchor, &motion));
                if started {
                    // Jadikan jendela tembus klik selama animasi tutup berlangsung.
                    // SAFETY: jendela milik kita.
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
        // SAFETY: jendela milik kita, di thread ini.
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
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
            WM_TIMER if wparam.0 == TIMER_REFRESH => s.emit(Event::Refresh),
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
