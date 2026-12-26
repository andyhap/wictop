//! Rekonsiliasi status fullscreen. Pemberitahuan AppBar (ABN_FULLSCREENAPP) bisa hilang atau
//! terlambat (overlay screenshot, game dengan anti-cheat, Explorer restart), sehingga notch
//! tersangkut tersembunyi. Keputusan "benar-benar fullscreen" diambil dari keadaan nyata
//! (`SHQueryUserNotificationState` + jendela latar depan), bukan dari pemberitahuan saja.

use windows::Win32::Foundation::{CloseHandle, HWND, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::{
    SHQueryUserNotificationState, QUNS_ACCEPTS_NOTIFICATIONS, QUNS_APP, QUNS_BUSY,
    QUNS_NOT_PRESENT, QUNS_PRESENTATION_MODE, QUNS_QUIET_TIME, QUNS_RUNNING_D3D_FULL_SCREEN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetWindow, GetWindowLongW, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, GWL_EXSTYLE, GWL_STYLE,
    GW_HWNDPREV, WS_CAPTION, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

/// Selang rekonsiliasi saat flag fullscreen menyala.
pub const RECONCILE_MS: u32 = 2000;
/// Berapa bacaan "bukan fullscreen" berturut-turut sebelum flag dilepas (meredam balapan fokus
/// sesaat setelah ABN true).
pub const CLEAR_AFTER: u8 = 2;

/// Status notifikasi pengguna dari shell (nilai yang relevan saja).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quns {
    Busy,
    D3d,
    Presentation,
    Accepts,
    Other,
}

/// Fakta tentang jendela latar depan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Foreground {
    /// Ada jendela, bukan shell/desktop/milik sendiri, tidak diminimalkan, dan menutup penuh
    /// monitor bar.
    pub covers_monitor: bool,
}

/// Keputusan murni: apakah sekarang benar-benar ada aplikasi fullscreen?
///
/// - Presentation: pilihan eksplisit pengguna, dipercaya tanpa melihat jendela.
/// - Busy / D3D fullscreen: shell menganggap ada aplikasi fullscreen, tetapi BUSY juga bisa
///   tertinggal setelah aplikasinya kehilangan fokus atau selesai; karena itu hanya dipercaya
///   bila jendela latar depan memang menutup monitor.
/// - Accepts / QuietTime / NotPresent / App: bukan fullscreen.
/// - Query gagal (`None`): andalkan geometri jendela.
pub fn decide(quns: Option<Quns>, fg: Foreground) -> bool {
    match quns {
        Some(Quns::Presentation) => true,
        Some(Quns::Busy | Quns::D3d) | None => fg.covers_monitor,
        Some(Quns::Accepts | Quns::Other) => false,
    }
}

/// Jendela dengan rect `win` menutup penuh monitor `mon`, dan layak dihitung sebagai aplikasi.
pub fn covers(win: RECT, mon: RECT, minimized: bool, shell_or_own: bool) -> bool {
    !minimized
        && !shell_or_own
        && win.left <= mon.left
        && win.top <= mon.top
        && win.right >= mon.right
        && win.bottom >= mon.bottom
}

/// Penghitung hysteresis: melepas flag hanya setelah `CLEAR_AFTER` bacaan negatif berturut-turut.
#[derive(Default, Debug)]
pub struct Votes(u8);

impl Votes {
    /// Catat satu bacaan; true bila flag harus dilepas sekarang.
    pub fn observe(&mut self, fullscreen: bool) -> bool {
        if fullscreen {
            self.0 = 0;
            return false;
        }
        self.0 = self.0.saturating_add(1);
        self.0 >= CLEAR_AFTER
    }

    pub fn reset(&mut self) {
        self.0 = 0;
    }
}

fn class_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 64];
    // SAFETY: buffer lokal.
    let n = unsafe { GetClassNameW(hwnd, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n.min(buf.len())])
}

fn query() -> Option<Quns> {
    // SAFETY: tanpa argumen; hasil hanya dibaca.
    let s = unsafe { SHQueryUserNotificationState() }.ok()?;
    Some(match s {
        x if x == QUNS_BUSY => Quns::Busy,
        x if x == QUNS_RUNNING_D3D_FULL_SCREEN => Quns::D3d,
        x if x == QUNS_PRESENTATION_MODE => Quns::Presentation,
        x if x == QUNS_ACCEPTS_NOTIFICATIONS => Quns::Accepts,
        x if x == QUNS_NOT_PRESENT || x == QUNS_QUIET_TIME || x == QUNS_APP => Quns::Other,
        _ => Quns::Other,
    })
}

const SHELL_CLASSES: [&str; 4] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
];

fn primary_rect() -> Option<RECT> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: struct lokal.
    unsafe {
        let mon = MonitorFromPoint(Default::default(), MONITOR_DEFAULTTOPRIMARY);
        GetMonitorInfoW(mon, &mut info)
            .as_bool()
            .then_some(info.rcMonitor)
    }
}

/// Jendela depan bila ia menutup monitor utama (dan layak dihitung).
fn foreground(own: &[HWND]) -> (Foreground, Option<HWND>) {
    match primary_rect() {
        Some(mon) => foreground_on(mon, own),
        None => (
            Foreground {
                covers_monitor: false,
            },
            None,
        ),
    }
}

/// Jendela depan bila ia menutup monitor `mon` (dan layak dihitung).
fn foreground_on(mon: RECT, own: &[HWND]) -> (Foreground, Option<HWND>) {
    let none = (
        Foreground {
            covers_monitor: false,
        },
        None,
    );
    // SAFETY: hanya membaca jendela latar depan dan monitor utama.
    unsafe {
        let hwnd = GetForegroundWindow();
        let mut win = RECT::default();
        if hwnd.is_invalid() || own.contains(&hwnd) || GetWindowRect(hwnd, &mut win).is_err() {
            return none;
        }
        let shell = SHELL_CLASSES.contains(&class_of(hwnd).as_str());
        if covers(win, mon, IsIconic(hwnd).as_bool(), shell) {
            (
                Foreground {
                    covers_monitor: true,
                },
                Some(hwnd),
            )
        } else {
            none
        }
    }
}

/// Fakta satu jendela fullscreen yang dilacak.
#[derive(Clone, Copy, Debug)]
pub struct WindowFacts {
    /// Masih ada dan terlihat.
    pub alive: bool,
    pub iconic: bool,
    pub cloaked: bool,
    pub rect: RECT,
}

/// Satu jendela di atas jendela fullscreen dalam z-order.
#[derive(Clone, Copy, Debug)]
pub struct Above {
    /// Luas irisannya dengan monitor utama (px persegi).
    pub area: i64,
    /// Overlay/toolwindow/shell/milik wictop: tidak dihitung sebagai penutup.
    pub ignorable: bool,
}

/// Jendela yang dilacak masih benar-benar fullscreen di monitor utama? Tidak bergantung pada
/// jendela depan: fokus pindah ke monitor lain tidak melepas. Tertutup bila ada jendela lain
/// (bukan overlay) di atasnya yang menutup >= 90% luas monitor.
pub fn still_fullscreen(w: WindowFacts, mon: RECT, above: &[Above]) -> bool {
    if !w.alive || w.iconic || w.cloaked || !covers(w.rect, mon, false, false) {
        return false;
    }
    let mon_area = i64::from(mon.right - mon.left) * i64::from(mon.bottom - mon.top);
    !above
        .iter()
        .any(|a| !a.ignorable && a.area * 10 >= mon_area * 9)
}

/// ABN(false) diterima kecuali jendela fullscreen yang dilacak masih benar-benar fullscreen.
pub fn accept_abn_false(tracked: bool, still: bool) -> bool {
    !(tracked && still)
}

fn is_cloaked(hwnd: HWND) -> bool {
    let mut v = 0u32;
    // SAFETY: buffer lokal sebesar atribut.
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut v as *mut u32).cast(),
            size_of::<u32>() as u32,
        )
        .is_ok()
            && v != 0
    }
}

fn rect_of(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    // SAFETY: struct lokal; gagal = rect kosong (tidak menutup).
    unsafe {
        let _ = GetWindowRect(hwnd, &mut r);
    }
    r
}

/// Bacaan nyata untuk jendela fullscreen yang dilacak. `own` = jendela wictop.
pub fn still_fullscreen_now(hwnd: HWND, own: &[HWND]) -> bool {
    match primary_rect() {
        Some(mon) => still_fullscreen_on(hwnd, mon, own),
        None => false,
    }
}

/// Bacaan nyata untuk jendela fullscreen yang dilacak di monitor `mon`.
pub fn still_fullscreen_on(hwnd: HWND, mon: RECT, own: &[HWND]) -> bool {
    // SAFETY: hanya membaca jendela dan z-order.
    unsafe {
        let facts = WindowFacts {
            alive: IsWindow(Some(hwnd)).as_bool() && IsWindowVisible(hwnd).as_bool(),
            iconic: IsIconic(hwnd).as_bool(),
            cloaked: is_cloaked(hwnd),
            rect: rect_of(hwnd),
        };
        if !facts.alive || facts.iconic || facts.cloaked {
            return false;
        }
        let me = std::process::id();
        let mut above = Vec::new();
        let mut cur = GetWindow(hwnd, GW_HWNDPREV).ok();
        for _ in 0..300 {
            let Some(w) = cur else { break };
            cur = GetWindow(w, GW_HWNDPREV).ok();
            if !IsWindowVisible(w).as_bool() || IsIconic(w).as_bool() || is_cloaked(w) {
                continue;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(w, Some(&mut pid));
            let ex = GetWindowLongW(w, GWL_EXSTYLE) as u32;
            let r = rect_of(w);
            let (iw, ih) = (
                i64::from((r.right.min(mon.right) - r.left.max(mon.left)).max(0)),
                i64::from((r.bottom.min(mon.bottom) - r.top.max(mon.top)).max(0)),
            );
            above.push(Above {
                area: iw * ih,
                ignorable: pid == me
                    || own.contains(&w)
                    || ex & (WS_EX_TRANSPARENT.0 | WS_EX_TOOLWINDOW.0) != 0
                    || SHELL_CLASSES.contains(&class_of(w).as_str()),
            });
        }
        still_fullscreen(facts, mon, &above)
    }
}

/// Hasil satu langkah gerbang ABN(true).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Terkonfirmasi: terapkan fullscreen.
    Apply,
    /// Belum terkonfirmasi: cek ulang setelah sekian ms.
    Wait(u32),
    /// Semua pengecekan gagal / dibatalkan: buang.
    Drop,
}

/// Gerbang untuk ABN(true): shell kadang melapor fullscreen palsu (mis. jendela Tauri di monitor
/// kedua), jadi "true" mentah tidak diterapkan sebelum keadaan nyata mengonfirmasinya. Bila belum
/// cocok (balapan: foreground belum berpindah), cek ulang beberapa kali dengan timer sekali pakai.
/// Gerbang tidak pernah menghasilkan `Apply` tanpa konfirmasi.
#[derive(Default, Debug)]
pub struct Gate {
    next: Option<usize>,
}

impl Gate {
    /// Jeda cek ulang setelah ABN(true) yang belum terkonfirmasi.
    pub const DELAYS_MS: [u32; 4] = [100, 250, 500, 1000];

    #[cfg(test)]
    pub fn pending(&self) -> bool {
        self.next.is_some()
    }

    /// ABN(true) datang; `confirmed` = keputusan nyata saat ini.
    pub fn on_abn_true(&mut self, confirmed: bool) -> Step {
        if confirmed {
            self.next = None;
            return Step::Apply;
        }
        self.next = Some(1);
        Step::Wait(Self::DELAYS_MS[0])
    }

    /// Timer cek ulang berbunyi.
    pub fn on_timer(&mut self, confirmed: bool) -> Step {
        let Some(i) = self.next else {
            return Step::Drop;
        };
        if confirmed {
            self.next = None;
            return Step::Apply;
        }
        match Self::DELAYS_MS.get(i) {
            Some(&ms) => {
                self.next = Some(i + 1);
                Step::Wait(ms)
            }
            None => {
                self.next = None;
                Step::Drop
            }
        }
    }

    /// ABN(false) atau keadaan sudah diterapkan: buang yang menunggu.
    pub fn cancel(&mut self) {
        self.next = None;
    }
}

/// Bacaan nyata saat ini.
pub struct Probe {
    pub fullscreen: bool,
    /// Jendela depan yang menutup monitor utama (bila ada), untuk dilacak setelah terkonfirmasi.
    pub window: Option<HWND>,
}

/// Bacaan nyata saat ini; `own` = jendela milik wictop yang tidak boleh dihitung.
pub fn probe(own: &[HWND]) -> Probe {
    let (fg, window) = foreground(own);
    Probe {
        fullscreen: decide(query(), fg),
        window,
    }
}

/// Jendela tanpa title bar yang persis seukuran monitor = fullscreen, apa pun status shell
/// (fullscreen web di WebView, game borderless). Jendela maximized tidak cocok: rect-nya melewati
/// tepi monitor (bingkai tersembunyi) atau berhenti di batas taskbar.
pub fn exact_borderless(win: RECT, mon: RECT, style: u32) -> bool {
    win == mon && style & WS_CAPTION.0 != WS_CAPTION.0
}

/// Jendela fullscreen di monitor `mon` sekarang? Aturan monitor utama (`decide`): jendela depan
/// menutup penuh monitor itu dan shell tidak menyatakan "Accepts"; ditambah `exact_borderless`.
/// Bacaan murah: query shell hanya dilakukan bila jendela depan menutup monitor.
pub fn fullscreen_window_on(mon: RECT, own: &[HWND]) -> Option<HWND> {
    let (fg, window) = foreground_on(mon, own);
    let window = window.filter(|_| fg.covers_monitor)?;
    if decide(query(), fg) {
        return Some(window);
    }
    // SAFETY: hanya membaca gaya jendela.
    let style = unsafe { GetWindowLongW(window, GWL_STYLE) } as u32;
    exact_borderless(rect_of(window), mon, style).then_some(window)
}

/// Jendela depan (sekarang) menutup penuh monitor utama? Bacaan murah (tanpa query shell) untuk
/// polling: query status notifikasi baru dilakukan bila ini benar.
pub fn foreground_covers_monitor(own: &[HWND]) -> bool {
    foreground(own).0.covers_monitor
}

/// Jendela depan (sekarang) milik wictop sendiri?
pub fn foreground_is_own(own: &[HWND]) -> bool {
    // SAFETY: hanya membaca jendela latar depan.
    own.contains(&unsafe { GetForegroundWindow() })
}

/// Hasil jalur foreground untuk flag yang mati.
pub enum Enter {
    /// Keputusan `decide` benar: terapkan sekarang.
    Apply(Probe),
    /// Jendela depan menutup monitor tetapi shell belum menandainya (status notifikasi menyusul
    /// beberapa puluh ms setelah fokus pindah): cek ulang lewat `Gate`.
    Settle(Probe),
    /// Bukan kandidat, atau tidak perlu probe.
    Ignore,
}

/// Jalur foreground untuk flag yang MATI: game yang menampilkan jendelanya lebih dulu dan baru
/// mengambil fokus belasan detik kemudian sudah melewati gerbang ABN(true). Saat jendela depan
/// berganti, `probe` dipanggil (hanya bila flag mati dan jendela depan bukan milik wictop).
/// Syarat menerapkan sama dengan gerbang (`decide`), tidak dilonggarkan. Bila jendela depan
/// menutup monitor tetapi `decide` belum benar, hasilnya `Settle`: status shell memang baru
/// berubah sekitar 80 ms setelah pergantian fokus (terukur pada Silver Palace), jadi satu bacaan
/// saat event terlalu cepat. Flag yang sudah menyala diurus rekonsiliasi dan ABN(false).
pub fn enter_on_foreground(flag_on: bool, fg_is_own: bool, probe: impl FnOnce() -> Probe) -> Enter {
    if flag_on || fg_is_own {
        return Enter::Ignore;
    }
    let p = probe();
    if p.fullscreen {
        Enter::Apply(p)
    } else if p.window.is_some() {
        Enter::Settle(p)
    } else {
        Enter::Ignore
    }
}

/// Nama exe (huruf kecil) pemilik jendela, atau kosong bila tidak terbaca.
fn exe_name_of(hwnd: HWND) -> String {
    // SAFETY: hanya membaca pid jendela lalu nama image proses (hak query terbatas).
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            h,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(h);
        if !ok {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        path.rsplit(['\\', '/'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
    }
}

/// Murni: apakah (kelas, exe) adalah UI Start/Search milik shell? Terukur di Windows 11:
/// Start = `StartMenuExperienceHost.exe`, Search/Start baru = `SearchHost.exe`, keduanya kelas
/// `Windows.UI.Core.CoreWindow`. Toast (`ShellExperienceHost`) dan papan ketik
/// (`TextInputHost`) memakai kelas yang sama tetapi bukan Start, jadi exe ikut diperiksa.
pub fn is_start_ui_parts(class: &str, exe_lower: &str) -> bool {
    class == "Windows.UI.Core.CoreWindow"
        && matches!(exe_lower, "startmenuexperiencehost.exe" | "searchhost.exe")
}

/// Jendela depan sekarang adalah menu Start/Search (tombol Windows ditekan)?
pub fn foreground_is_start_ui() -> bool {
    // SAFETY: hanya membaca jendela depan.
    let h = unsafe { GetForegroundWindow() };
    if h.is_invalid() {
        return false;
    }
    let class = class_of(h);
    class == "Windows.UI.Core.CoreWindow" && is_start_ui_parts(&class, &exe_name_of(h))
}

/// Bacaan untuk rekonsiliasi: jendela yang dilacak bila ada, selain itu keputusan lama.
pub fn is_fullscreen_now(tracked: Option<HWND>, own: &[HWND]) -> bool {
    match tracked {
        Some(w) => still_fullscreen_now(w, own),
        None => probe(own).fullscreen,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_borderless_window_counts_but_maximized_does_not() {
        let mon = RECT {
            left: 1920,
            top: 0,
            right: 3840,
            bottom: 1080,
        };
        let popup = 0x8000_0000u32; // WS_POPUP
        assert!(exact_borderless(mon, mon, popup));
        // Maximized: bingkai 8 px melewati tepi, dan punya title bar.
        let maxed = RECT {
            left: 1912,
            top: -8,
            right: 3848,
            bottom: 1088,
        };
        assert!(!exact_borderless(maxed, mon, WS_CAPTION.0));
        assert!(!exact_borderless(maxed, mon, popup));
        // Seukuran monitor tetapi masih ber-title bar (jendela biasa diseret pas): bukan.
        assert!(!exact_borderless(mon, mon, WS_CAPTION.0));
    }

    const FG: Foreground = Foreground {
        covers_monitor: true,
    };
    const NOFG: Foreground = Foreground {
        covers_monitor: false,
    };

    #[test]
    fn decision_table() {
        let cases = [
            (Some(Quns::Presentation), NOFG, true),
            (Some(Quns::Presentation), FG, true),
            (Some(Quns::Busy), FG, true),
            (Some(Quns::Busy), NOFG, false),
            (Some(Quns::D3d), FG, true),
            (Some(Quns::D3d), NOFG, false),
            (Some(Quns::Accepts), FG, false),
            (Some(Quns::Accepts), NOFG, false),
            (Some(Quns::Other), FG, false),
            (Some(Quns::Other), NOFG, false),
            (None, FG, true),
            (None, NOFG, false),
        ];
        for (q, fg, want) in cases {
            assert_eq!(decide(q, fg), want, "{q:?} {fg:?}");
        }
    }

    fn r(l: i32, t: i32, rr: i32, b: i32) -> RECT {
        RECT {
            left: l,
            top: t,
            right: rr,
            bottom: b,
        }
    }

    #[test]
    fn covers_rules() {
        let mon = r(0, 0, 1920, 1080);
        assert!(covers(r(0, 0, 1920, 1080), mon, false, false));
        assert!(covers(r(-8, -8, 1928, 1088), mon, false, false));
        assert!(
            !covers(r(0, 0, 1920, 1040), mon, false, false),
            "kurang dari penuh"
        );
        assert!(
            !covers(r(0, 0, 1920, 1080), mon, true, false),
            "diminimalkan"
        );
        assert!(
            !covers(r(0, 0, 1920, 1080), mon, false, true),
            "desktop/shell/milik sendiri"
        );
    }

    #[test]
    fn votes_need_consecutive_negatives() {
        let mut v = Votes::default();
        assert!(!v.observe(false));
        assert!(!v.observe(true), "bacaan positif mengulang hitungan");
        assert!(!v.observe(false));
        assert!(v.observe(false));
        v.reset();
        assert!(!v.observe(false));
    }

    const MON: RECT = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };

    fn facts(rect: RECT) -> WindowFacts {
        WindowFacts {
            alive: true,
            iconic: false,
            cloaked: false,
            rect,
        }
    }

    #[test]
    fn still_fullscreen_table() {
        let full = r(0, 0, 1920, 1080);
        let maxed = Above {
            area: 1920 * 1040,
            ignorable: false,
        };
        let small = Above {
            area: 400 * 600,
            ignorable: false,
        };
        let overlay = Above {
            area: 1920 * 1080,
            ignorable: true,
        };
        assert!(still_fullscreen(facts(full), MON, &[]));
        assert!(
            still_fullscreen(facts(full), MON, &[small]),
            "jendela kecil di atas"
        );
        assert!(
            still_fullscreen(facts(full), MON, &[overlay]),
            "overlay diabaikan"
        );
        assert!(
            !still_fullscreen(facts(full), MON, &[maxed]),
            "tertutup maximize"
        );
        assert!(!still_fullscreen(facts(full), MON, &[small, maxed]));
        let mut w = facts(full);
        w.alive = false;
        assert!(!still_fullscreen(w, MON, &[]), "hilang");
        let mut w = facts(full);
        w.iconic = true;
        assert!(!still_fullscreen(w, MON, &[]));
        let mut w = facts(full);
        w.cloaked = true;
        assert!(!still_fullscreen(w, MON, &[]));
        assert!(
            !still_fullscreen(facts(r(0, 0, 1920, 1040)), MON, &[]),
            "tak menutup"
        );
    }

    #[test]
    fn abn_false_ignored_only_while_tracked_window_is_still_fullscreen() {
        assert!(!accept_abn_false(true, true));
        assert!(
            accept_abn_false(true, false),
            "jendela hilang/tertutup/keluar fullscreen"
        );
        assert!(
            accept_abn_false(false, true),
            "tanpa jendela dilacak: logika lama"
        );
        assert!(accept_abn_false(false, false));
    }

    /// Fokus pindah ke monitor lain: jendela fullscreen tetap menutup, tidak ada suara negatif.
    /// Pelepasan sah (tertutup maximize) tetap lewat hysteresis dua bacaan.
    #[test]
    fn focus_on_other_monitor_keeps_flag_but_real_exit_releases() {
        let full = facts(r(0, 0, 1920, 1080));
        let mut v = Votes::default();
        for _ in 0..5 {
            assert!(!v.observe(still_fullscreen(full, MON, &[])));
        }
        let maxed = [Above {
            area: 1920 * 1080,
            ignorable: false,
        }];
        assert!(!v.observe(still_fullscreen(full, MON, &maxed)));
        assert!(v.observe(still_fullscreen(full, MON, &maxed)));
    }

    #[test]
    fn abn_true_acceptance_table() {
        let cases = [
            (Some(Quns::Busy), NOFG, false),
            (Some(Quns::Busy), FG, true),
            (Some(Quns::D3d), FG, true),
            (Some(Quns::D3d), NOFG, false),
            (Some(Quns::Presentation), NOFG, true),
            (Some(Quns::Accepts), FG, false),
            (Some(Quns::Other), FG, false),
        ];
        for (q, fg, want) in cases {
            assert_eq!(decide(q, fg), want, "{q:?} {fg:?}");
        }
    }

    fn probe_of(q: Option<Quns>, fg: Foreground) -> Probe {
        Probe {
            fullscreen: decide(q, fg),
            window: fg.covers_monitor.then(HWND::default),
        }
    }

    /// Flag mati + jendela depan berganti: terapkan hanya bila `decide` benar; probe tidak
    /// dipanggil bila tidak perlu.
    #[test]
    fn foreground_entry_table() {
        // (flag menyala, depan milik sendiri, quns, fg, diharapkan terapkan, jendela ikut)
        let cases = [
            (false, false, Some(Quns::Busy), FG, true, true),
            (false, false, Some(Quns::D3d), FG, true, true),
            (false, false, Some(Quns::Busy), NOFG, false, false),
            (false, false, Some(Quns::Accepts), FG, false, false),
            (false, false, Some(Quns::Other), FG, false, false),
            (false, false, Some(Quns::Presentation), NOFG, true, false),
            (false, false, None, FG, true, true),
            (false, false, None, NOFG, false, false),
            (true, false, Some(Quns::Busy), FG, false, false),
            (false, true, Some(Quns::Busy), FG, false, false),
            (false, true, Some(Quns::Presentation), NOFG, false, false),
        ];
        for (on, own, q, fg, want, has_win) in cases {
            let mut probed = false;
            let got = enter_on_foreground(on, own, || {
                probed = true;
                probe_of(q, fg)
            });
            let ctx = format!("on={on} own={own} {q:?} {fg:?}");
            assert_eq!(matches!(got, Enter::Apply(_)), want, "{ctx}");
            if let Enter::Apply(p) = got {
                assert_eq!(p.window.is_some(), has_win, "{ctx}");
            }
            assert_eq!(probed, !on && !own, "probe hanya bila perlu: {ctx}");
        }
    }

    /// Terukur: saat fokus pindah ke game, status shell masih "Other" ~80 ms. Jendela yang
    /// menutup monitor tetapi belum diputuskan harus masuk `Settle` (dicek ulang), bukan dibuang.
    #[test]
    fn covering_window_with_stale_status_settles() {
        for q in [Some(Quns::Other), Some(Quns::Accepts)] {
            let got = enter_on_foreground(false, false, || probe_of(q, FG));
            assert!(matches!(got, Enter::Settle(_)), "{q:?}");
        }
        // Tidak menutup monitor (mis. jendela biasa): tidak ada cek ulang.
        let got = enter_on_foreground(false, false, || probe_of(Some(Quns::Other), NOFG));
        assert!(matches!(got, Enter::Ignore));
        // Flag sudah menyala / depan milik sendiri: tanpa probe sama sekali.
        let got = enter_on_foreground(true, false, || unreachable!());
        assert!(matches!(got, Enter::Ignore));
        let got = enter_on_foreground(false, true, || unreachable!());
        assert!(matches!(got, Enter::Ignore));
    }

    #[test]
    fn start_ui_is_recognised_by_class_and_exe() {
        let core = "Windows.UI.Core.CoreWindow";
        assert!(is_start_ui_parts(core, "searchhost.exe"));
        assert!(is_start_ui_parts(core, "startmenuexperiencehost.exe"));
        // Toast dan papan ketik: kelas sama, bukan Start.
        assert!(!is_start_ui_parts(core, "shellexperiencehost.exe"));
        assert!(!is_start_ui_parts(core, "textinputhost.exe"));
        // Game dan task switcher (Alt+Tab / Win+Tab) tidak memunculkan bar.
        assert!(!is_start_ui_parts(
            "UnrealWindow",
            "silverpalaceclient-win64-shipping.exe"
        ));
        assert!(!is_start_ui_parts(
            "XamlExplorerHostIslandWindow",
            "explorer.exe"
        ));
        assert!(!is_start_ui_parts("Windows.UI.Core.CoreWindow", ""));
    }

    #[test]
    fn gate_confirms_immediately() {
        let mut g = Gate::default();
        assert_eq!(g.on_abn_true(true), Step::Apply);
        assert!(!g.pending());
    }

    #[test]
    fn gate_confirms_on_second_recheck() {
        let mut g = Gate::default();
        assert_eq!(g.on_abn_true(false), Step::Wait(100));
        assert!(g.pending());
        assert_eq!(g.on_timer(false), Step::Wait(250));
        assert_eq!(g.on_timer(true), Step::Apply);
        assert!(!g.pending());
    }

    #[test]
    fn gate_drops_after_all_rechecks_fail() {
        let mut g = Gate::default();
        let mut applied = false;
        let mut step = g.on_abn_true(false);
        let mut waits = 0;
        while let Step::Wait(_) = step {
            waits += 1;
            step = g.on_timer(false);
            applied |= step == Step::Apply;
        }
        assert_eq!((waits, step, applied), (4, Step::Drop, false));
        assert!(!g.pending());
        assert_eq!(
            g.on_timer(true),
            Step::Drop,
            "timer nyasar tidak menerapkan"
        );
    }

    #[test]
    fn abn_false_cancels_pending() {
        let mut g = Gate::default();
        g.on_abn_true(false);
        g.cancel();
        assert!(!g.pending());
        assert_eq!(g.on_timer(true), Step::Drop);
    }

    /// Kasus ditolak tidak pernah sampai ke Machine: tanpa Apply tidak ada Event::Fullscreen(true).
    #[test]
    fn rejected_true_never_hides_the_pill() {
        use crate::pill::state::{Event, Machine, Mode};
        let mut m = Machine::default();
        let mut g = Gate::default();
        let mut step = g.on_abn_true(decide(Some(Quns::Busy), NOFG));
        loop {
            match step {
                Step::Apply => {
                    m.handle(Event::Fullscreen(true));
                    break;
                }
                Step::Wait(_) => step = g.on_timer(decide(Some(Quns::Busy), NOFG)),
                Step::Drop => break,
            }
        }
        assert_eq!(m.mode(), Mode::Idle);
    }
}
