//! Jendela bantu bar di thread UI yang sama:
//! - `EdgeTrigger` (`WictopEdge`): strip 1 px tak terlihat di tepi atas monitor saat bar
//!   tersembunyi (auto-hide / hide_on_maximized); memicu tampil tanpa polling mouse.
//! - `SecondaryBar` (`WictopBarSecondary`): bar tambahan untuk monitor selain utama saat
//!   `all_monitors = true`, masing-masing dengan AppBar, DPI, dan backdrop sendiri.

use std::cell::{Cell, OnceCell};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ValidateRect;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::Shell::{ABN_FULLSCREENAPP, ABN_POSCHANGED};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::layout::{Item, Slot};
use super::paint::{self, Fonts, Frame, View};
use crate::appbar::{self, AppBar};
use crate::backdrop;
use crate::config::Config;
use crate::render::{Canvas, Gpu};
use crate::theme::BarLook;

pub const CLASS_EDGE: PCWSTR = w!("WictopEdge");
pub const CLASS_SECONDARY: PCWSTR = w!("WictopBarSecondary");

/// Pesan dari EdgeTrigger ke bar utama.
pub const WM_EDGE_ENTER: u32 = WM_APP + 50;
pub const WM_EDGE_LEAVE: u32 = WM_APP + 51;
/// Pesan dari SecondaryBar ke bar utama: wparam = HWND bar sekunder, lparam = x klien (piksel).
pub const WM_SEC_DOWN: u32 = WM_APP + 52;
pub const WM_SEC_UP: u32 = WM_APP + 53;
/// Klik kanan di SecondaryBar: wparam = HWND bar sekunder, lparam = lparam WM_CONTEXTMENU asli.
pub const WM_SEC_CONTEXT: u32 = WM_APP + 54;
/// AppBar callback di SecondaryBar: wparam = HWND bar sekunder.
pub const WM_SEC_APPBAR: u32 = WM_APP + 55;
/// ABN_FULLSCREENAPP di SecondaryBar: minta bar utama membaca ulang fullscreen per monitor.
pub const WM_SEC_FULLSCREEN: u32 = WM_APP + 56;

fn register_classes() {
    thread_local! { static DONE: OnceCell<()> = const { OnceCell::new() }; }
    DONE.with(|d| {
        d.get_or_init(|| {
            // SAFETY: pendaftaran kelas jendela biasa.
            unsafe {
                let Ok(module) = GetModuleHandleW(None) else {
                    return;
                };
                let edge = WNDCLASSW {
                    lpfnWndProc: Some(edge_wndproc),
                    hInstance: module.into(),
                    lpszClassName: CLASS_EDGE,
                    ..Default::default()
                };
                RegisterClassW(&edge);
                let sec = WNDCLASSW {
                    lpfnWndProc: Some(sec_wndproc),
                    hInstance: module.into(),
                    lpszClassName: CLASS_SECONDARY,
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    ..Default::default()
                };
                RegisterClassW(&sec);
            }
        });
    });
}

/// Strip 1 px transparan di tepi atas layar yang membangunkan bar tersembunyi (0% CPU saat diam).
pub struct EdgeTrigger {
    hwnd: HWND,
}

impl EdgeTrigger {
    pub fn new(owner: HWND) -> Option<Self> {
        register_classes();
        // SAFETY: kelas sudah terdaftar; alpha 1/255 tak terlihat namun menerima WM_MOUSEMOVE.
        unsafe {
            let module = GetModuleHandleW(None).ok()?;
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_LAYERED,
                CLASS_EDGE,
                w!("wictop edge"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(module.into()),
                None,
            )
            .ok()?;
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 1, LWA_ALPHA);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, owner.0 as isize);
            Some(Self { hwnd })
        }
    }

    pub fn show(&self, monitor: RECT) {
        // SAFETY: hwnd milik kita.
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                monitor.left,
                monitor.top,
                (monitor.right - monitor.left).max(1),
                1,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }

    pub fn hide(&self) {
        // SAFETY: hwnd milik kita.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }
}

impl Drop for EdgeTrigger {
    fn drop(&mut self) {
        // SAFETY: hwnd milik kita.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

/// Bar tambahan pada monitor selain utama (saat `all_monitors = true`).
pub struct SecondaryBar {
    pub hwnd: HWND,
    pub device: String,
    pub monitor: RECT,
    pub appbar: AppBar,
    canvas: Option<Canvas>,
    pub slots: Vec<Slot>,
    /// Ada aplikasi fullscreen di monitor ini: bar turun di bawah jendela (z-order), tidak dihapus.
    covered: Cell<Option<HWND>>,
}

impl SecondaryBar {
    pub fn new(owner: HWND, gpu: &Gpu, device: String, monitor: RECT) -> Option<Self> {
        register_classes();
        // SAFETY: kelas sudah terdaftar; GWLP_USERDATA menyimpan owner HWND.
        unsafe {
            let module = GetModuleHandleW(None).ok()?;
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP,
                CLASS_SECONDARY,
                w!("wictop"),
                WS_POPUP,
                monitor.left,
                monitor.top,
                (monitor.right - monitor.left).max(1),
                24,
                None,
                None,
                Some(module.into()),
                None,
            )
            .ok()?;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, owner.0 as isize);
            let appbar = AppBar::new(hwnd);
            let canvas = Canvas::new(gpu, hwnd).ok();
            Some(Self {
                hwnd,
                device,
                monitor,
                appbar,
                canvas,
                slots: Vec::new(),
                covered: Cell::new(None),
            })
        }
    }

    pub fn scale(&self) -> f32 {
        // SAFETY: hwnd milik kita.
        unsafe { GetDpiForWindow(self.hwnd) }.max(96) as f32 / 96.0
    }

    /// Jendela fullscreen yang sedang dilacak di monitor ini (None = tidak ada).
    pub fn covered_by(&self) -> Option<HWND> {
        self.covered.get()
    }

    /// Nyalakan/matikan mode "ada aplikasi fullscreen di monitor ini": bar mundur ke dasar urutan z
    /// (tertutup aplikasi) atau kembali di atas. Mengembalikan true bila keadaan berubah.
    pub fn set_covered(&self, window: Option<HWND>) -> bool {
        let was = self.covered.replace(window);
        if was.is_some() == window.is_some() {
            return false;
        }
        let z = if window.is_some() {
            HWND_BOTTOM
        } else {
            HWND_TOPMOST
        };
        // SAFETY: hwnd milik kita; hanya urutan z.
        unsafe {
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
        true
    }

    pub fn restyle(&self, look: &BarLook, rounded: bool) {
        backdrop::apply(self.hwnd, look, rounded);
    }

    /// Animasi muncul: opasitas + geser isi bar sekunder (latar sudah terpasang penuh).
    pub fn reveal(&mut self, gpu: &Gpu, items: f32, offset_y: f32) {
        if self.canvas.is_none() {
            self.canvas = Canvas::new(gpu, self.hwnd).ok();
        }
        if let Some(c) = &self.canvas {
            let _ = c.set_reveal(items, offset_y);
        }
    }

    /// Posisikan bar sekunder; bila `hidden` = true, lepas AppBar dan sembunyikan jendela.
    pub fn place(&self, config: &Config, hidden: bool) {
        if hidden {
            self.appbar.remove();
            // SAFETY: hwnd milik kita.
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            return;
        }
        self.appbar.register(WM_SEC_APPBAR);
        let scale = self.scale();
        let px = |v: u32| (v as f32 * scale).round() as i32;
        let height = px(config.bar.height.clamp(16, 200));
        let top = px(config.bar.margin_top.min(200));
        let side = px(config.bar.margin_side.min(400));
        let r = appbar::inset(
            self.appbar.reserve_on(self.monitor, height + top),
            top,
            side,
        );
        let z = if self.covered.get().is_some() {
            HWND_BOTTOM
        } else {
            HWND_TOPMOST
        };
        // SAFETY: hwnd milik kita.
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(z),
                r.left,
                r.top,
                (r.right - r.left).max(1),
                (r.bottom - r.top).max(1),
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }

    pub fn draw(
        &mut self,
        gpu: &Gpu,
        fonts: &Fonts,
        config: &Config,
        look: &BarLook,
        view: &View,
        order: &[Item],
    ) {
        let mut rect = RECT::default();
        // SAFETY: hwnd milik kita.
        if unsafe { GetClientRect(self.hwnd, &mut rect) }.is_err()
            || rect.right <= 0
            || rect.bottom <= 0
        {
            return;
        }
        let (w, h, scale) = (rect.right as u32, rect.bottom as u32, self.scale());
        let (width, height) = (w as f32 / scale, h as f32 / scale);
        // Monitor sekunder tidak memiliki pill di tengah.
        let slots = paint::arrange(fonts, config, view, order, width, 0.0, false);
        let frame = Frame {
            config,
            look,
            view,
            slots: &slots,
            open: None,
            dragging: None,
            width,
            height,
            scale,
            clock_in_notch: false,
        };
        for _ in 0..2 {
            if self.canvas.is_none() {
                self.canvas = Canvas::new(gpu, self.hwnd).ok();
            }
            let Some(canvas) = self.canvas.as_mut() else {
                break;
            };
            if canvas
                .frame(w, h, scale, |dc| paint::paint(dc, fonts, &frame))
                .is_ok()
            {
                break;
            }
            self.canvas = None;
        }
        self.slots = slots;
    }
}

impl Drop for SecondaryBar {
    fn drop(&mut self) {
        self.appbar.remove();
        // SAFETY: hwnd milik kita.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

unsafe extern "system" fn edge_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let owner = HWND(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut _);
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            let _ = TrackMouseEvent(&mut tme);
            if !owner.is_invalid() {
                let _ = PostMessageW(Some(owner), WM_EDGE_ENTER, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if !owner.is_invalid() {
                let _ = PostMessageW(Some(owner), WM_EDGE_LEAVE, WPARAM(0), LPARAM(0));
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe extern "system" fn sec_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let owner = HWND(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut _);
    match msg {
        WM_PAINT => {
            let _ = ValidateRect(Some(hwnd), None);
            LRESULT(0)
        }
        WM_NCACTIVATE => DefWindowProcW(hwnd, msg, WPARAM(1), lparam),
        // Sama seperti bar utama: klik tidak boleh mengaktifkan/mengangkat bar di atas pill.
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONDOWN => {
            if !owner.is_invalid() {
                let x = (lparam.0 & 0xFFFF) as i16 as isize;
                let _ = PostMessageW(Some(owner), WM_SEC_DOWN, WPARAM(hwnd.0 as usize), LPARAM(x));
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if !owner.is_invalid() {
                let x = (lparam.0 & 0xFFFF) as i16 as isize;
                let _ = PostMessageW(Some(owner), WM_SEC_UP, WPARAM(hwnd.0 as usize), LPARAM(x));
            }
            LRESULT(0)
        }
        WM_CONTEXTMENU => {
            if !owner.is_invalid() {
                let _ = PostMessageW(Some(owner), WM_SEC_CONTEXT, WPARAM(hwnd.0 as usize), lparam);
            }
            LRESULT(0)
        }
        WM_SEC_APPBAR => {
            if wparam.0 as u32 == ABN_FULLSCREENAPP {
                // Pemberitahuan bisa terlambat atau palsu: bar utama membaca keadaan nyata
                // (`sync_secondary_fullscreen`) dan menaikkan/menurunkan bar ini.
                if !owner.is_invalid() {
                    let _ = PostMessageW(Some(owner), WM_SEC_FULLSCREEN, WPARAM(0), LPARAM(0));
                }
            } else if wparam.0 as u32 == ABN_POSCHANGED && !owner.is_invalid() {
                let _ = PostMessageW(Some(owner), WM_SEC_APPBAR, WPARAM(hwnd.0 as usize), lparam);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
