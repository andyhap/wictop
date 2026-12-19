//! Jendela bar: AppBar, backdrop, gambar, input, menu, dan semua sumber data bar.
//! Semuanya digerakkan pesan/event; tidak ada timer selain jam (dan timer pendek selama sebuah
//! aksi menu menunggu aplikasi kembali ke depan).

mod app;
mod appmenu;
pub(crate) mod battery;
pub(crate) mod clock;
mod keyboard;
mod layout;
mod menus;
mod network;
mod paint;
mod panels;
pub(crate) mod privacy;
mod volume;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{ScreenToClient, ValidateRect};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, HKL, VIRTUAL_KEY, VK_CONTROL, VK_LBUTTON, VK_LWIN, VK_MENU,
    VK_RBUTTON, VK_RETURN, VK_RWIN, VK_SHIFT, VK_SPACE,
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
use crate::system::{self, audio::Volume, error_box, keys, session, Notify};
use crate::theme::{self, BarLook, Theme};
use crate::{backdrop, pill, wallpaper};

pub const CLASS: PCWSTR = w!("WictopBar");
const WM_APPBAR: u32 = WM_APP + 1;
const WM_FOREGROUND: u32 = WM_APP + 2;
const WM_VOLUME: u32 = WM_APP + 3;
const WM_AUDIO_DEVICE: u32 = WM_APP + 4;
const WM_NETWORK: u32 = WM_APP + 5;
/// Luminans wallpaper x 1000 (dari `wallpaper::measure`).
const WM_WALLPAPER: u32 = WM_APP + 6;
/// Submenu Win32 asli siap dibaca. wparam = indeks judul di menu bar asli.
const WM_MENU_READY: u32 = WM_APP + 7;
/// Status privasi kamera/mikrofon berubah (dari `privacy::start`).
const WM_PRIVACY: u32 = WM_APP + 8;
const TIMER_CLOCK: usize = 1;
const TIMER_INPUT: usize = 2;
const TIMER_DELIVER: usize = 3;
/// Kombinasi tombol menunggu aplikasi di depan dan tombol fisik dilepas: 40 x 25 ms.
const DELIVER_MS: u32 = 25;
const DELIVER_TRIES: u32 = 40;
/// Tombol yang dipakai `system::press_windows`.
const KEY_SEARCH: u16 = b'S' as u16;
const KEY_QUICK_SETTINGS: u16 = b'A' as u16;
const KEY_NOTIFICATIONS: u16 = b'N' as u16;
/// Tag zona menu (judul yang bisa disorot untuk berganti menu) dan panel status.
const TAG_BRAND: usize = 1;
const TAG_APP: usize = 2;
const TAG_INPUT: usize = 3;
const TAG_VOLUME: usize = 4;
const TAG_BATTERY: usize = 5;
const TAG_TITLE: usize = 10;
/// Jendela desktop/taskbar yang tidak boleh ditutup "Quit".
const SHELL_CLASSES: [&str; 4] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
];

/// Aksi yang menunggu aplikasi sasaran kembali ke depan.
struct Delivery {
    chord: keys::Chord,
    window: HWND,
    focus: HWND,
    tries: u32,
}

struct Bar {
    hwnd: HWND,
    appbar: AppBar,
    config: RefCell<Config>,
    gpu: Gpu,
    canvas: RefCell<Option<Canvas>>,
    fonts: RefCell<Option<Fonts>>,
    pill: Cell<HWND>,
    /// Pesan broadcast saat Explorer (re)start.
    taskbar_created: u32,
    /// Pesan shell hook (bahasa input berganti).
    shell_hook: u32,
    /// Mencegah pemosisian berulang dari pesan yang datang saat SetWindowPos/ABM_SETPOS berjalan.
    placing: Cell<bool>,

    theme: Cell<Theme>,
    look: Cell<BarLook>,
    /// Luminans wallpaper di bawah bar (hanya diukur untuk latar "none").
    wallpaper: Cell<Option<f32>>,

    view: RefCell<View>,
    slots: RefCell<Vec<Slot>>,
    apps: RefCell<Apps>,
    /// Judul menu aplikasi aktif dan sumbernya, plus jendela pemilik menu Win32 asli.
    app_menus: RefCell<AppMenus>,
    menu_window: Cell<HWND>,
    volume: Option<Rc<Volume>>,
    wheel: RefCell<volume::Wheel>,
    /// Keadaan panel Suara selama terbuka (untuk pembaruan langsung dari WM_VOLUME/WM_AUDIO_DEVICE).
    sound_panel: RefCell<Option<Rc<RefCell<panels::SoundState>>>>,
    /// Item yang menunya sedang terbuka (disorot).
    open: Cell<Option<Item>>,
    /// Aksi baris menu yang terbuka (id baris = posisi + 1).
    actions: RefCell<Builder>,
    /// Sasaran menu yang terbuka (aplikasi aktif saat menu dibuka).
    target: RefCell<Target>,
    /// Judul menu asli yang sedang disiapkan: (judul, indeks asli, dari keyboard).
    pending_real: Cell<Option<(u8, usize, bool)>>,
    /// Jendela yang diminimalkan Hide / Hide Others (dipulihkan Show All).
    hidden: RefCell<Vec<HWND>>,
    delivery: RefCell<Option<Delivery>>,
    /// Item tanpa menu yang ditekan; aksinya saat tombol dilepas di atasnya.
    pressed: Cell<Option<Item>>,
    /// Keluar untuk dijalankan ulang (Restart wictop).
    restart: Cell<bool>,
    /// Kecerahan terakhir yang diterima (pemberitahuan pertama saat daftar tidak memicu HUD).
    brightness: Cell<Option<u8>>,
    _hooks: app::Hooks,
    _power: battery::Watch,
}

/// Jalankan bar sampai ditutup. Ok(true) = minta dijalankan ulang.
pub fn run(config: Config) -> Result<bool> {
    // SAFETY: pendaftaran kelas dan message loop standar di satu thread.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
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
            view: RefCell::new(View::default()),
            slots: RefCell::new(Vec::new()),
            apps: RefCell::new(Apps::default()),
            app_menus: RefCell::new(AppMenus::default()),
            menu_window: Cell::new(HWND::default()),
            volume,
            wheel: RefCell::new(volume::Wheel::default()),
            sound_panel: RefCell::new(None),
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
            _power: battery::Watch::new(hwnd),
        });
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, &*bar as *const Bar as isize);

        bar.appbar.register(WM_APPBAR);
        let _ = RegisterShellHookWindow(hwnd);
        bar.refresh_app();
        bar.refresh_volume();
        bar.refresh_battery();
        bar.apply();
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        match pill::create(hwnd, &bar.gpu, &bar.config.borrow(), bar.volume.clone()) {
            Ok(pill) => bar.pill.set(pill),
            Err(e) => error_box(&format!("pill gagal dibuat: {}", e.message())),
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        Ok(bar.restart.get())
    }
}

impl Bar {
    /// Terapkan seluruh konfigurasi: warna dan efek latar, huruf, posisi, sumber data, gambar.
    fn apply(&self) {
        let config = self.config.borrow();
        match Fonts::new(&config) {
            Ok(fonts) => *self.fonts.borrow_mut() = Some(fonts),
            Err(e) => error_box(&format!("huruf gagal dimuat: {}", e.message())),
        }
        if config.items.wifi {
            network::start(Notify::new(self.hwnd, WM_NETWORK));
        }
        if config.items.privacy {
            privacy::start(Notify::new(self.hwnd, WM_PRIVACY));
        }
        let none = config.appearance.backdrop == Backdrop::None;
        drop(config);
        if none && self.wallpaper.get().is_none() {
            wallpaper::measure(Notify::new(self.hwnd, WM_WALLPAPER));
        }
        self.restyle();
        self.refresh_app();
        self.tick_clock();
        self.place();
    }

    /// Baca ulang tema Windows (gelap/terang, transparansi, kontras tinggi, aksen) dan warnai bar.
    fn restyle(&self) {
        let config = self.config.borrow();
        let theme = theme::read(config.appearance.theme);
        let wallpaper = (config.appearance.backdrop == Backdrop::None)
            .then(|| self.wallpaper.get())
            .flatten();
        let look = theme::bar_look(
            &theme,
            &config.appearance,
            &config.text,
            self.saver(),
            wallpaper,
        );
        backdrop::apply(self.hwnd, &look, config.bar.rounded);
        drop(config);
        self.theme.set(theme);
        self.look.set(look);
        self.draw();
    }

    /// Penghemat energi aktif (transparansi dimatikan seperti Windows).
    fn saver(&self) -> bool {
        self.view.borrow().battery.is_some_and(|b| b.saver)
    }

    fn scale(&self) -> f32 {
        // SAFETY: hwnd masih hidup.
        unsafe { GetDpiForWindow(self.hwnd) }.max(96) as f32 / 96.0
    }

    fn place(&self) {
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
        let r = appbar::inset(self.appbar.reserve(height + top), top, side);
        // SAFETY: hwnd milik kita.
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOACTIVATE,
            );
        }
        self.placing.set(false);
        self.draw();
        pill::bar_moved(self.pill.get());
    }

    fn draw(&self) {
        let mut rect = RECT::default();
        // SAFETY: hwnd milik kita.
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
        let slots = paint::arrange(fonts, &config, &view, width, center);
        let look = self.look.get();
        let frame = Frame {
            config: &config,
            look: &look,
            view: &view,
            slots: &slots,
            open: self.open.get(),
            width,
            height,
            scale,
        };
        // Permukaan bisa hilang (update driver, sleep): buat ulang sekali.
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
    }

    /// Ubah yang ditampilkan; gambar ulang hanya kalau ada yang berbeda.
    fn change(&self, edit: impl FnOnce(&mut View)) {
        let changed = {
            let mut view = self.view.borrow_mut();
            let before = view.clone();
            edit(&mut view);
            *view != before
        };
        if changed {
            self.draw();
        }
    }

    fn refresh_app(&self) {
        let (name, window, exe, shell) = {
            let mut apps = self.apps.borrow_mut();
            apps.update();
            (apps.name.clone(), apps.window, apps.exe(), apps.shell)
        };
        // Judul tidak berganti selagi menu terbuka (zona sorot menu masih memakai yang lama).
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
        self.change(|v| v.speaker = speaker);
    }

    fn refresh_battery(&self) {
        let before = self.saver();
        let status = battery::read();
        self.change(|v| v.battery = status);
        if self.saver() != before {
            self.restyle();
        }
    }

    /// Perbarui jam lalu jadwalkan tepat di pergantian menit/detik berikutnya.
    fn tick_clock(&self) {
        let pattern = self.config.borrow().clock.format.clone();
        let text = clock::text(&pattern);
        self.change(|v| v.clock = text);
        let delay = clock::until_next(&clock::now().0, clock::shows_seconds(&pattern));
        // SAFETY: timer pada jendela sendiri; id yang sama menggantikan jadwal lama.
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_CLOCK, delay, None);
        }
    }

    /// Bangun dari tidur: semua bisa sudah berubah.
    fn resume(&self) {
        network::refresh();
        self.refresh_battery();
        self.refresh_volume();
        self.refresh_app();
        self.tick_clock();
        self.place();
    }

    fn reload(&self) {
        match Config::load() {
            Ok(config) => {
                *self.config.borrow_mut() = config;
                self.apply();
                pill::reconfigure(self.pill.get(), &self.config.borrow());
            }
            Err(e) => error_box(&e),
        }
    }

    /// Posisi kursor dalam piksel logis dari lparam pesan mouse (koordinat klien).
    fn client_x(&self, lparam: LPARAM) -> f32 {
        (lparam.0 & 0xFFFF) as i16 as f32 / self.scale()
    }

    fn hit(&self, x: f32) -> Option<Item> {
        layout::hit(&self.slots.borrow(), x)
    }

    fn button_down(&self, x: f32) {
        // Judul menu asli yang belum siap dibatalkan oleh klik berikutnya.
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

    fn button_up(&self, x: f32) {
        let Some(item) = self.pressed.take() else {
            return;
        };
        if self.hit(x) != Some(item) {
            return;
        }
        match item {
            Item::Wifi => system::open("ms-availablenetworks:", None),
            Item::Search => system::press_windows(KEY_SEARCH),
            Item::Control => system::press_windows(KEY_QUICK_SETTINGS),
            Item::Clock => system::press_windows(KEY_NOTIFICATIONS),
            _ => {}
        }
    }

    /// Klik kanan di bar: Baterai buka pengaturan daya, Volume buka menu cepat (Mute/Settings/Mixer),
    /// selainnya buka menu logo.
    fn context_menu(&self, lparam: LPARAM) {
        let mut p = POINT {
            x: (lparam.0 & 0xFFFF) as i16 as i32,
            y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
        };
        // SAFETY: hwnd milik kita.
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
            Some(Item::Volume) => {
                menu::panel::close();
                self.open_menu(Item::Volume, false);
            }
            _ => self.open_menu(Item::Brand, false),
        }
    }

    fn bar_rect(&self) -> Option<RECT> {
        let mut window = RECT::default();
        // SAFETY: hwnd milik kita.
        unsafe { GetWindowRect(self.hwnd, &mut window) }
            .ok()
            .map(|_| window)
    }

    /// Area sorotan item (piksel layar, setinggi bar).
    fn item_rect(&self, slot: &Slot, bar: &RECT) -> Rect {
        let scale = self.scale();
        let (left, right) = layout::highlight(slot);
        Rect {
            left: bar.left + (left * scale).round() as i32,
            top: bar.top,
            right: bar.left + (right * scale).round() as i32,
            bottom: bar.bottom,
        }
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

    /// Bangun dan tampilkan menu item (atau ganti menu yang sedang terbuka).
    fn open_menu(&self, item: Item, keyboard: bool) {
        menu::panel::close();
        self.pending_real.set(None);
        if !menu::is_open() {
            // Pemberitahuan ganti jendela bisa terlewat; pastikan lagi tepat saat diklik (bar
            // tidak pernah mengambil fokus). Kalau ternyata berganti, judul lama sudah basi.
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
            Item::Title(i) => self.title_menu(&mut b, &target, i, keyboard),
            _ => None,
        };
        if let Some(m) = built {
            self.show(item, m, b, keyboard);
        }
    }

    /// Isi judul menu aplikasi ke-`i`. Menu asli disiapkan dulu di thread lain (None di sini;
    /// menu dibuka saat WM_MENU_READY datang).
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
                        // Judul langsung disorot selama aplikasi menyiapkan isinya.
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

    /// Submenu asli siap: bangun dan tampilkan kalau masih yang diminta.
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

    fn show(&self, item: Item, m: menu::Menu, b: Builder, keyboard: bool) {
        let Some(bar) = self.bar_rect() else { return };
        let slots = self.slots.borrow().clone();
        let Some(slot) = slots.iter().find(|s| s.item == item) else {
            return;
        };
        let anchor = self.item_rect(slot, &bar);
        let zones = slots
            .iter()
            .filter(|s| layout::switchable(s.item))
            .filter_map(|s| tag_of(s.item).map(|t| (self.item_rect(s, &bar), t)))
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
            metrics: metrics(&config.menu),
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

    /// Buka panel status (Baterai, Suara).
    fn open_panel(&self, item: Item) {
        menu::close();
        let Some(bar) = self.bar_rect() else { return };
        let slots = self.slots.borrow().clone();
        let Some(slot) = slots.iter().find(|s| s.item == item) else {
            return;
        };
        let anchor = self.item_rect(slot, &bar);
        let y = bar.bottom + (1.0 * self.scale()).round() as i32;
        let config = self.config.borrow();
        let look = theme::panel_look(
            &self.theme.get(),
            &config.appearance,
            &config.menu,
            self.saver(),
        );
        let font = config.text.font.clone();
        let font_size = config.menu.font_size;
        drop(config);
        let tag = tag_of(item).unwrap_or(0);
        let (spec, refresh_ms, on_event): (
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
            _ => return,
        };
        let req = menu::panel::Request {
            owner: self.hwnd,
            tag,
            x: anchor.left,
            y,
            look,
            font,
            font_size,
            spec,
            refresh_ms,
            on_event,
        };
        if menu::panel::open(&self.gpu, req) {
            self.open.set(Some(item));
        } else {
            *self.sound_panel.borrow_mut() = None;
            self.open.set(None);
        }
        self.draw();
    }

    fn panel_done(&self) {
        if menu::panel::is_open() {
            return;
        }
        *self.sound_panel.borrow_mut() = None;
        if !menu::is_open() {
            self.open.set(None);
            self.draw();
        }
    }

    /// Menu ditutup (`id` 0 = tanpa pilihan).
    fn menu_done(&self, id: usize) {
        // Pesan basi: menu baru sudah terbuka lagi.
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

    /// Kursor menyorot judul lain selagi menu terbuka.
    fn menu_zone(&self, tag: usize) {
        let item = self
            .slots
            .borrow()
            .iter()
            .map(|s| s.item)
            .find(|&i| tag_of(i) == Some(tag));
        // Pinjaman `slots` sudah lepas: open_menu menggambar ulang bar.
        if let Some(item) = item {
            self.open_menu(item, false);
        }
    }

    /// Klik di bar selagi menu terbuka (menu memegang mouse).
    fn menu_bar_click(&self, x: i32, y: i32) {
        let mut p = POINT { x, y };
        // SAFETY: hwnd milik kita.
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
                // Tombol dilepas di bar setelah capture menu lepas: aksinya di button_up.
                self.pressed.set(other);
            }
        }
    }

    /// Panah kiri/kanan di menu utama: judul sebelah (berputar).
    fn menu_travel(&self, right: bool) {
        let items: Vec<Item> = self
            .slots
            .borrow()
            .iter()
            .map(|s| s.item)
            .filter(|&i| layout::switchable(i))
            .collect();
        // Judul asli yang masih disiapkan dihitung sebagai yang terbuka (panah cepat berturut).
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
        // SAFETY: hanya membaca keadaan jendela.
        self.hidden
            .borrow_mut()
            .retain(|&h| unsafe { IsWindow(Some(h)).as_bool() && IsIconic(h).as_bool() });
    }

    /// Jalankan aksi menu (menu sudah tertutup, aplikasi sasaran sudah diminta kembali ke depan).
    fn run(&self, action: Action) {
        let t = self.target.borrow().clone();
        match action {
            Action::Open(target, args) => system::open(&target, args.as_deref()),
            Action::Power(p) => power_action(p),
            Action::AboutWictop => system::info_box(concat!(
                "wictop ",
                env!("CARGO_PKG_VERSION"),
                "\n\nMenu bar + pill ringan untuk Windows 11.\nPemakaian pribadi."
            )),
            Action::OpenConfig => {
                let path = Config::path();
                system::open("notepad.exe", Some(&format!("\"{}\"", path.display())));
            }
            Action::Reload => self.reload(),
            Action::Autostart => {
                if let Err(e) = crate::autostart::set(!crate::autostart::enabled()) {
                    error_box(&e.message());
                }
            }
            Action::RestartWictop => {
                self.restart.set(true);
                // SAFETY: hwnd milik kita.
                unsafe {
                    let _ = DestroyWindow(self.hwnd);
                }
            }
            // SAFETY: hwnd milik kita.
            Action::QuitWictop => unsafe {
                let _ = DestroyWindow(self.hwnd);
            },
            Action::Layout(l) => {
                keyboard::switch(t.window, HKL(l as *mut _));
                // Pergantian layout berjalan asinkron di aplikasi itu.
                // SAFETY: timer sekali pakai pada jendela sendiri.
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
                        // SAFETY: pesan tanpa pointer; aplikasi boleh bertanya "simpan?".
                        unsafe {
                            let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
                        }
                    }
                }
            }
            Action::Minimize => syscommand(t.window, SC_MINIMIZE),
            Action::Zoom => {
                // SAFETY: hanya membaca.
                let zoomed = unsafe { IsZoomed(t.window).as_bool() };
                syscommand(t.window, if zoomed { SC_RESTORE } else { SC_MAXIMIZE });
            }
            Action::BringAllToFront => {
                let windows = menus::app_windows(&t);
                // SAFETY: jendela boleh sudah hilang; semua panggilan hanya gagal.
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
                // SAFETY: seperti di atas.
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
                // SAFETY: timer pada jendela sendiri.
                unsafe {
                    SetTimer(Some(self.hwnd), TIMER_DELIVER, DELIVER_MS, None);
                }
            }
            Action::Command(id) => {
                // SAFETY: pesan tanpa pointer ke jendela pemilik menu.
                unsafe {
                    let _ = PostMessageW(
                        Some(self.menu_window.get()),
                        WM_COMMAND,
                        WPARAM(id as usize & 0xFFFF),
                        LPARAM(0),
                    );
                }
            }
        }
    }

    /// "Hide" = minimalkan (jendela tetap di taskbar; Show All memulihkannya).
    fn hide(&self, h: HWND) {
        // SAFETY: hanya membaca.
        if unsafe { IsIconic(h).as_bool() } {
            return;
        }
        syscommand(h, SC_MINIMIZE);
        self.hidden.borrow_mut().push(h);
    }

    /// Kirim kombinasi tombol hanya kalau aplikasi sasaran sudah di depan dan tidak ada tombol
    /// fisik yang masih ditekan (Enter dari menu, pengubah); kalau tidak terjadi dalam ~1 detik,
    /// dibatalkan (tidak pernah dikirim ke jendela lain).
    fn deliver(&self) {
        let mut slot = self.delivery.borrow_mut();
        let Some(d) = slot.as_mut() else {
            self.kill(TIMER_DELIVER);
            return;
        };
        d.tries += 1;
        // SAFETY: hanya membaca keadaan jendela dan tombol.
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
            // SAFETY: hanya membaca.
            let thread = unsafe { GetWindowThreadProcessId(d.focus, None) };
            keys::send(&d.chord, thread);
        } else if d.tries < DELIVER_TRIES {
            return;
        }
        *slot = None;
        self.kill(TIMER_DELIVER);
    }

    fn kill(&self, id: usize) {
        // SAFETY: timer pada jendela sendiri.
        unsafe {
            let _ = KillTimer(Some(self.hwnd), id);
        }
    }

    fn wheel(&self, wparam: WPARAM, lparam: LPARAM) {
        let mut at = POINT {
            x: (lparam.0 & 0xFFFF) as i16 as i32,
            y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
        };
        // SAFETY: hwnd milik kita.
        if !unsafe { ScreenToClient(self.hwnd, &mut at) }.as_bool()
            || self.hit(at.x as f32 / self.scale()) != Some(Item::Volume)
        {
            return;
        }
        let Some(volume) = &self.volume else { return };
        let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as i32;
        let notches = self.wheel.borrow_mut().add(delta);
        // SAFETY: tanpa prasyarat.
        let fine = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
        if notches != 0 {
            volume.step(notches as f32 * volume::step(fine));
        }
    }

    fn power(&self, event: u32, lparam: LPARAM) {
        match event {
            PBT_POWERSETTINGCHANGE => {
                if let Some(pct) = battery::brightness_from_lparam(lparam.0) {
                    if let Some(prev) = self.brightness.replace(Some(pct)) {
                        if prev != pct {
                            pill::brightness_changed(self.pill.get(), pct);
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

    /// WM_SETTINGCHANGE: tema, kontras tinggi, wallpaper, atau zona waktu/bahasa.
    fn setting_changed(&self, wparam: WPARAM, lparam: LPARAM) {
        let area = if lparam.0 == 0 {
            String::new()
        } else {
            // SAFETY: lparam pesan ini (kalau ada) adalah string NUL-terminated.
            unsafe { PCWSTR(lparam.0 as *const u16).to_string() }.unwrap_or_default()
        };
        let action = SYSTEM_PARAMETERS_INFO_ACTION(wparam.0 as u32);
        if action == SPI_SETDESKWALLPAPER
            && self.config.borrow().appearance.backdrop == Backdrop::None
        {
            wallpaper::measure(Notify::new(self.hwnd, WM_WALLPAPER));
        }
        if area == "ImmersiveColorSet" || action == SPI_SETHIGHCONTRAST {
            self.restyle();
        }
        // Zona waktu, jam, atau bahasa (nama hari/bulan) bisa berubah.
        self.tick_clock();
    }

    fn timer(&self, id: usize) {
        match id {
            TIMER_CLOCK => self.tick_clock(),
            TIMER_INPUT => {
                self.kill(TIMER_INPUT);
                self.refresh_input();
            }
            TIMER_DELIVER => self.deliver(),
            _ => {}
        }
    }
}

/// Item yang membuka menu dropdown saat diklik.
fn has_menu(item: Item) -> bool {
    matches!(item, Item::Brand | Item::App | Item::Title(_) | Item::Input)
}

/// Item yang membuka panel status saat diklik.
fn has_panel(item: Item) -> bool {
    matches!(item, Item::Battery | Item::Volume)
}

fn tag_of(item: Item) -> Option<usize> {
    match item {
        Item::Brand => Some(TAG_BRAND),
        Item::App => Some(TAG_APP),
        Item::Input => Some(TAG_INPUT),
        Item::Volume => Some(TAG_VOLUME),
        Item::Battery => Some(TAG_BATTERY),
        Item::Title(i) => Some(TAG_TITLE + i as usize),
        _ => None,
    }
}

/// Ukuran menu dari config (nilai Sequoia sebagai bawaan).
fn metrics(m: &crate::config::Menu) -> Metrics {
    let d = Metrics::default();
    let row = m.row_height.clamp(16.0, 40.0);
    let font = m.font_size.clamp(9.0, 20.0);
    let radius = m.radius.clamp(0.0, 16.0);
    Metrics {
        row,
        header: (d.header * row / d.row).round(),
        font,
        header_font: (d.header_font * font / d.font).round(),
        radius,
        highlight_radius: d.highlight_radius.min(radius),
        ..d
    }
}

fn syscommand(h: HWND, command: u32) {
    // SAFETY: pesan tanpa pointer; ditangani DefWindowProc aplikasi itu.
    unsafe {
        let _ = PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM(command as usize), LPARAM(0));
    }
}

fn is_shell(h: HWND) -> bool {
    let mut buffer = [0u16; 64];
    // SAFETY: buffer lokal.
    let n = unsafe { GetClassNameW(h, &mut buffer) }.max(0) as usize;
    let class = String::from_utf16_lossy(&buffer[..n]);
    SHELL_CLASSES.contains(&class.as_str())
}

/// Tidur langsung; mulai ulang, matikan, dan keluar akun minta konfirmasi dulu.
fn power_action(p: Power) {
    match p {
        Power::Sleep => session::sleep(),
        Power::Lock => session::lock(),
        Power::Restart => {
            if system::confirm("Are you sure you want to restart your computer now?") {
                session::restart();
            }
        }
        Power::ShutDown => {
            if system::confirm("Are you sure you want to shut down your computer now?") {
                session::shut_down();
            }
        }
        Power::SignOut => {
            if system::confirm("Are you sure you want to quit all applications and log out now?") {
                session::sign_out();
            }
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let default = |w: WPARAM| DefWindowProcW(hwnd, msg, w, lparam);
    // SAFETY: pointer diisi `run` dan dikosongkan sebelum Box dilepas.
    let Some(bar) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Bar).as_ref() else {
        return default(wparam);
    };
    match msg {
        WM_APPBAR => {
            match wparam.0 as u32 {
                ABN_POSCHANGED => bar.place(),
                // Aplikasi fullscreen (game, video): bar mundur, lalu naik lagi.
                ABN_FULLSCREENAPP => {
                    pill::fullscreen(bar.pill.get(), lparam.0 != 0);
                    let z = if lparam.0 != 0 {
                        HWND_BOTTOM
                    } else {
                        HWND_TOPMOST
                    };
                    let _ = SetWindowPos(
                        hwnd,
                        Some(z),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_FOREGROUND => {
            bar.refresh_app();
            LRESULT(0)
        }
        WM_VOLUME => {
            bar.refresh_volume();
            pill::volume_changed(bar.pill.get());
            if menu::panel::is_open() {
                if let Some(sp) = bar.sound_panel.borrow().as_ref() {
                    // try_: panel bisa sedang memegang keadaan ini (panggilan COM di dalamnya
                    // boleh memompa pesan); borrow ganda akan mematikan proses.
                    if let Ok(mut state) = sp.try_borrow_mut() {
                        state.refresh_volume();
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
                    // try_: panel bisa sedang memegang keadaan ini (panggilan COM di dalamnya
                    // boleh memompa pesan); borrow ganda akan mematikan proses.
                    if let Ok(mut state) = sp.try_borrow_mut() {
                        state.refresh_all();
                        menu::panel::update(state.spec());
                    }
                }
            }
            LRESULT(0)
        }
        WM_NETWORK => {
            bar.change(|v| v.net = network::decode(wparam.0));
            LRESULT(0)
        }
        WM_WALLPAPER => {
            bar.wallpaper.set(Some(wparam.0 as f32 / 1000.0));
            bar.restyle();
            LRESULT(0)
        }
        WM_MENU_READY => {
            bar.real_ready(wparam.0);
            LRESULT(0)
        }
        WM_PRIVACY => {
            let p = privacy::Privacy::decode(wparam.0);
            bar.change(|v| v.privacy = p);
            pill::privacy_changed(bar.pill.get(), p);
            LRESULT(0)
        }
        pill::WM_OPEN_SOUND => {
            bar.open_panel(Item::Volume);
            LRESULT(0)
        }
        menu::WM_MENU_DONE => {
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
            bar.panel_done();
            LRESULT(0)
        }
        WM_TIMER => {
            bar.timer(wparam.0);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            bar.button_down(bar.client_x(lparam));
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            bar.button_up(bar.client_x(lparam));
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
        WM_TIMECHANGE => {
            bar.tick_clock();
            default(wparam)
        }
        WM_DWMCOLORIZATIONCOLORCHANGED | WM_SYSCOLORCHANGE | WM_THEMECHANGED => {
            bar.restyle();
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
            // SAFETY: lparam pesan ini selalu menunjuk WINDOWPOS.
            let pos = &*(lparam.0 as *const WINDOWPOS);
            if !pos.flags.contains(SWP_NOZORDER) {
                let topmost = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
                pill::follow(bar.pill.get(), topmost);
                // Menu/panel yang terbuka selalu di atas bar dan pill.
                menu::raise();
                menu::panel::raise();
            }
            bar.appbar.window_pos_changed();
            default(wparam)
        }
        // Mica memudar pada jendela tidak aktif; bar selalu dianggap aktif.
        WM_NCACTIVATE => default(WPARAM(1)),
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            menu::close();
            menu::panel::close();
            bar.place();
            LRESULT(0)
        }
        WM_PAINT => {
            let _ = ValidateRect(Some(hwnd), None);
            bar.draw();
            LRESULT(0)
        }
        // Logoff/shutdown: proses bisa dimatikan tanpa WM_DESTROY.
        WM_ENDSESSION if wparam.0 != 0 => {
            bar.appbar.remove();
            LRESULT(0)
        }
        WM_DESTROY => {
            menu::close();
            menu::panel::close();
            bar.kill(TIMER_DELIVER);
            pill::destroy(bar.pill.get());
            bar.appbar.remove();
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
            bar.appbar.register(WM_APPBAR);
            let _ = DeregisterShellHookWindow(hwnd);
            let _ = RegisterShellHookWindow(hwnd);
            bar.place();
            bar.refresh_app();
            LRESULT(0)
        }
        _ => default(wparam),
    }
}
