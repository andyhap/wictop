//! Judul menu aplikasi (File, Edit, View, ...) setelah nama aplikasi aktif.
//!
//! 1. Menu Win32 asli: kalau jendela aplikasi punya menu bar (GetMenu) yang semua judulnya berteks.
//!    Sebelum isinya dibaca, aplikasi diberi WM_INITMENU/WM_INITMENUPOPUP di thread lain (dengan
//!    batas waktu, supaya aplikasi macet tidak menahan bar) agar centang dan baris nonaktif terkini.
//!    Pilihan dikirim sebagai WM_COMMAND ke jendela itu.
//! 2. Selain itu tabel per aplikasi (nama exe) dengan kombinasi tombol yang dikirim ke aplikasi.
//! 3. Menu Window selalu dari wictop: Minimize, Zoom, Bring All to Front, daftar jendela.

use std::ffi::c_void;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetMenu, GetMenuItemCount, GetMenuItemInfoW, GetWindow, GetWindowLongW,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsHungAppWindow, IsMenu,
    IsWindowVisible, SendMessageTimeoutW, GWL_EXSTYLE, GW_OWNER, HMENU, MENUITEMINFOW, MFS_CHECKED,
    MFS_DISABLED, MFT_OWNERDRAW, MFT_SEPARATOR, MIIM_FTYPE, MIIM_ID, MIIM_STATE, MIIM_STRING,
    MIIM_SUBMENU, SMTO_ABORTIFHUNG, SMTO_BLOCK, WM_INITMENU, WM_INITMENUPOPUP, WS_EX_TOOLWINDOW,
};

use crate::system::{from_wide, keys, Notify};

/// Jenis aplikasi untuk tabel menu palsu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Browser,
    Discord,
    WhatsApp,
    Claude,
    Spotify,
    Code,
    Explorer,
    Unknown,
}

/// Pilih tabel dari nama exe (tanpa .exe, huruf bebas). `shell` = jendela Explorer/desktop.
pub fn kind(exe: &str, shell: bool) -> Kind {
    if shell {
        return Kind::Explorer;
    }
    match exe.to_ascii_lowercase().as_str() {
        "chrome" | "msedge" | "brave" | "vivaldi" | "chromium" | "opera" => Kind::Browser,
        "discord" | "discordptb" | "discordcanary" => Kind::Discord,
        "whatsapp" | "whatsapp.root" => Kind::WhatsApp,
        "claude" => Kind::Claude,
        "spotify" => Kind::Spotify,
        "code" | "code - insiders" | "cursor" | "vscodium" => Kind::Code,
        "explorer" => Kind::Explorer,
        _ => Kind::Unknown,
    }
}

/// Baris tabel: (teks, kombinasi tombol atau aksi khusus "@..."); teks "-" = pemisah.
pub type Rows = &'static [(&'static str, &'static str)];
pub type Table = &'static [(&'static str, Rows)];

const SEP: (&str, &str) = ("-", "");
/// Baris Window bersama (diisi wictop: Minimize, Zoom, Bring All to Front, daftar jendela).
pub const WINDOW: &str = "@window";

const EDIT: Rows = &[
    ("Undo", "Ctrl+Z"),
    ("Redo", "Ctrl+Y"),
    SEP,
    ("Cut", "Ctrl+X"),
    ("Copy", "Ctrl+C"),
    ("Paste", "Ctrl+V"),
    ("Select All", "Ctrl+A"),
];
const EDIT_SEARCH: Rows = &[
    ("Undo", "Ctrl+Z"),
    ("Redo", "Ctrl+Y"),
    SEP,
    ("Cut", "Ctrl+X"),
    ("Copy", "Ctrl+C"),
    ("Paste", "Ctrl+V"),
    ("Select All", "Ctrl+A"),
    SEP,
    ("Search", "Ctrl+F"),
];
const ZOOM: Rows = &[
    ("Actual Size", "Ctrl+0"),
    ("Zoom In", "Ctrl+="),
    ("Zoom Out", "Ctrl+-"),
];
const WINDOW_ONLY: Rows = &[("", WINDOW)];
const HELP: Rows = &[("Help", "F1")];

const BROWSER: Table = &[
    (
        "File",
        &[
            ("New Tab", "Ctrl+T"),
            ("New Window", "Ctrl+N"),
            ("New Incognito Window", "Ctrl+Shift+N"),
            ("Reopen Closed Tab", "Ctrl+Shift+T"),
            SEP,
            ("Open File…", "Ctrl+O"),
            ("Open Location…", "Ctrl+L"),
            SEP,
            ("Close Window", "Ctrl+Shift+W"),
            ("Close Tab", "Ctrl+W"),
            ("Save Page As…", "Ctrl+S"),
            SEP,
            ("Print…", "Ctrl+P"),
        ],
    ),
    (
        "Edit",
        &[
            ("Undo", "Ctrl+Z"),
            ("Redo", "Ctrl+Shift+Z"),
            SEP,
            ("Cut", "Ctrl+X"),
            ("Copy", "Ctrl+C"),
            ("Paste", "Ctrl+V"),
            ("Select All", "Ctrl+A"),
            SEP,
            ("Search", "Ctrl+F"),
        ],
    ),
    (
        "View",
        &[
            ("Always Show Bookmarks Bar", "Ctrl+Shift+B"),
            SEP,
            ("Stop", "Esc"),
            ("Reload This Page", "Ctrl+R"),
            ("Force Reload This Page", "Ctrl+Shift+R"),
            SEP,
            ("Enter Full Screen", "F11"),
            ("Actual Size", "Ctrl+0"),
            ("Zoom In", "Ctrl+="),
            ("Zoom Out", "Ctrl+-"),
            SEP,
            ("Developer Tools", "Ctrl+Shift+I"),
            ("View Source", "Ctrl+U"),
        ],
    ),
    (
        "History",
        &[
            ("Home", "Alt+Home"),
            ("Back", "Alt+Left"),
            ("Forward", "Alt+Right"),
            SEP,
            ("Show Full History", "Ctrl+H"),
            ("Clear Browsing Data…", "Ctrl+Shift+Del"),
        ],
    ),
    (
        "Favorites",
        &[
            ("Bookmark Manager", "Ctrl+Shift+O"),
            SEP,
            ("Bookmark This Tab…", "Ctrl+D"),
            ("Bookmark All Tabs…", "Ctrl+Shift+D"),
        ],
    ),
    (
        "Tab",
        &[
            ("Select Next Tab", "Ctrl+Tab"),
            ("Select Previous Tab", "Ctrl+Shift+Tab"),
        ],
    ),
    (
        "Window",
        &[
            ("Downloads", "Ctrl+J"),
            ("Task Manager", "Shift+Esc"),
            SEP,
            ("", WINDOW),
        ],
    ),
    ("Help", &[("Help Center", "F1")]),
];

const DISCORD: Table = &[
    (
        "Edit",
        &[
            ("Undo", "Ctrl+Z"),
            ("Redo", "Ctrl+Shift+Z"),
            SEP,
            ("Cut", "Ctrl+X"),
            ("Copy", "Ctrl+C"),
            ("Paste", "Ctrl+V"),
            ("Select All", "Ctrl+A"),
        ],
    ),
    (
        "View",
        &[
            ("Reload", "Ctrl+R"),
            ("Quick Switcher", "Ctrl+K"),
            SEP,
            ("Actual Size", "Ctrl+0"),
            ("Zoom In", "Ctrl+="),
            ("Zoom Out", "Ctrl+-"),
        ],
    ),
    ("Window", WINDOW_ONLY),
    ("Help", &[("Keyboard Shortcuts", "Ctrl+/")]),
];

const WHATSAPP: Table = &[
    (
        "File",
        &[
            ("New Chat", "Ctrl+N"),
            ("New Group", "Ctrl+Shift+N"),
            SEP,
            ("Close Window", "Alt+F4"),
        ],
    ),
    ("Edit", EDIT_SEARCH),
    ("View", ZOOM),
    ("Window", WINDOW_ONLY),
    ("Help", &[("No Items", "@none")]),
];

const CLAUDE: Table = &[
    (
        "File",
        &[("New Window", "Ctrl+N"), SEP, ("Close Window", "Alt+F4")],
    ),
    ("Edit", EDIT),
    (
        "View",
        &[
            ("Reload", "Ctrl+R"),
            SEP,
            ("Actual Size", "Ctrl+0"),
            ("Zoom In", "Ctrl+="),
            ("Zoom Out", "Ctrl+-"),
        ],
    ),
    ("Window", WINDOW_ONLY),
    ("Help", HELP),
];

const SPOTIFY: Table = &[
    (
        "File",
        &[("New Playlist", "Ctrl+N"), SEP, ("Close Window", "Alt+F4")],
    ),
    (
        "Edit",
        &[
            ("Undo", "Ctrl+Z"),
            ("Redo", "Ctrl+Y"),
            SEP,
            ("Cut", "Ctrl+X"),
            ("Copy", "Ctrl+C"),
            ("Paste", "Ctrl+V"),
            ("Select All", "Ctrl+A"),
            SEP,
            ("Search", "Ctrl+K"),
        ],
    ),
    ("View", ZOOM),
    (
        "Playback",
        &[
            ("Play/Pause", "Space"),
            ("Next", "Ctrl+Right"),
            ("Previous", "Ctrl+Left"),
            SEP,
            ("Volume Up", "Ctrl+Up"),
            ("Volume Down", "Ctrl+Down"),
            SEP,
            ("Repeat", "Ctrl+R"),
            ("Shuffle", "Ctrl+S"),
        ],
    ),
    ("Window", WINDOW_ONLY),
    ("Help", HELP),
];

const CODE: Table = &[
    (
        "File",
        &[
            ("New File", "Ctrl+N"),
            ("New Window", "Ctrl+Shift+N"),
            SEP,
            ("Open…", "Ctrl+O"),
            SEP,
            ("Save", "Ctrl+S"),
            ("Save As…", "Ctrl+Shift+S"),
            SEP,
            ("Close Editor", "Ctrl+F4"),
        ],
    ),
    (
        "Edit",
        &[
            ("Undo", "Ctrl+Z"),
            ("Redo", "Ctrl+Y"),
            SEP,
            ("Cut", "Ctrl+X"),
            ("Copy", "Ctrl+C"),
            ("Paste", "Ctrl+V"),
            SEP,
            ("Search", "Ctrl+F"),
            ("Replace", "Ctrl+H"),
            SEP,
            ("Find in Files", "Ctrl+Shift+F"),
        ],
    ),
    ("Selection", &[("Select All", "Ctrl+A")]),
    (
        "View",
        &[
            ("Command Palette…", "Ctrl+Shift+P"),
            SEP,
            ("Explorer", "Ctrl+Shift+E"),
            ("Find in Files", "Ctrl+Shift+F"),
            ("Source Control", "Ctrl+Shift+G"),
            ("Extensions", "Ctrl+Shift+X"),
            SEP,
            ("Sidebar", "Ctrl+B"),
            SEP,
            ("Zoom In", "Ctrl+="),
            ("Zoom Out", "Ctrl+-"),
        ],
    ),
    (
        "Go",
        &[("Go to File…", "Ctrl+P"), ("Go to Line…", "Ctrl+G")],
    ),
    (
        "Run",
        &[
            ("Start Debugging", "F5"),
            ("Run Without Debugging", "Ctrl+F5"),
        ],
    ),
    ("Window", WINDOW_ONLY),
    ("Help", HELP),
];

const EXPLORER: Table = &[
    (
        "File",
        &[
            ("New Window", "Ctrl+N"),
            ("New Tab", "Ctrl+T"),
            ("New Folder", "Ctrl+Shift+N"),
            SEP,
            ("Open…", "Enter"),
            ("Close Window", "Ctrl+W"),
            SEP,
            ("Get Info", "Alt+Enter"),
            SEP,
            ("Move to Trash", "Del"),
        ],
    ),
    ("Edit", EDIT),
    (
        "View",
        &[
            ("as Icons", "Ctrl+Shift+2"),
            ("as List", "Ctrl+Shift+6"),
            ("as Columns", "Ctrl+Shift+5"),
            ("as Gallery", "Ctrl+Shift+1"),
            SEP,
            ("Show Hidden Files", "@hidden"),
            ("Show View Options", "@open:control.exe folders"),
        ],
    ),
    (
        "Go",
        &[
            ("Back", "Alt+Left"),
            ("Forward", "Alt+Right"),
            ("Enclosing Folder", "Alt+Up"),
            SEP,
            ("Go to Folder…", "Ctrl+L"),
            SEP,
            ("Recents", "@open:explorer.exe shell:Recent"),
            ("Documents", "@open:explorer.exe shell:Personal"),
            ("Desktop", "@open:explorer.exe shell:Desktop"),
            ("Downloads", "@open:explorer.exe shell:Downloads"),
            ("Home", "@open:explorer.exe shell:Profile"),
            ("This PC", "@open:explorer.exe shell:MyComputerFolder"),
            ("Applications", "@open:explorer.exe shell:AppsFolder"),
        ],
    ),
    ("Window", WINDOW_ONLY),
    ("Help", HELP),
];

const UNKNOWN: Table = &[
    (
        "File",
        &[
            ("New Window", "Ctrl+N"),
            ("Open…", "Ctrl+O"),
            SEP,
            ("Close Window", "Alt+F4"),
            ("Save", "Ctrl+S"),
            SEP,
            ("Print…", "Ctrl+P"),
        ],
    ),
    ("Edit", EDIT_SEARCH),
    ("Window", WINDOW_ONLY),
    ("Help", HELP),
];

pub fn table(kind: Kind) -> Table {
    match kind {
        Kind::Browser => BROWSER,
        Kind::Discord => DISCORD,
        Kind::WhatsApp => WHATSAPP,
        Kind::Claude => CLAUDE,
        Kind::Spotify => SPOTIFY,
        Kind::Code => CODE,
        Kind::Explorer => EXPLORER,
        Kind::Unknown => UNKNOWN,
    }
}

/// Isi kolom kedua tabel.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Spec {
    Keys(keys::Chord),
    /// Baris Window bersama.
    Window,
    /// Baris nonaktif ("No Items").
    Disabled,
    /// Centang "Show Hidden Files" Explorer.
    Hidden,
    /// Jalankan program/URI: "program argumen".
    Open(String),
}

pub fn spec(text: &str) -> Option<Spec> {
    match text {
        WINDOW => Some(Spec::Window),
        "@none" => Some(Spec::Disabled),
        "@hidden" => Some(Spec::Hidden),
        _ => match text.strip_prefix("@open:") {
            Some(cmd) => Some(Spec::Open(cmd.to_string())),
            None => keys::parse(text).map(Spec::Keys),
        },
    }
}

/// Sumber menu aplikasi aktif.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum Source {
    #[default]
    None,
    /// Menu bar Win32 milik jendela (handle sebagai isize supaya Send).
    Real(isize),
    Fake(Kind),
}

/// Judul yang ditampilkan dan sumber isinya.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct AppMenus {
    pub titles: Vec<String>,
    pub source: Source,
}

/// "&File" -> "File", "&&" -> "&"; teks setelah tab dibuang (lihat `split`).
pub fn strip_mnemonic(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' {
            if chars.peek() == Some(&'&') {
                out.push('&');
                chars.next();
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// Teks item menu Win32 "&Save\tCtrl+S" -> ("Save", "Ctrl+S").
pub fn split(text: &str) -> (String, String) {
    let (label, key) = text.split_once('\t').unwrap_or((text, ""));
    (
        strip_mnemonic(label).trim().to_string(),
        key.trim().to_string(),
    )
}

/// Judul menu untuk jendela `window` (aplikasi dengan nama exe `exe`).
pub fn detect(window: HWND, exe: &str, shell: bool) -> AppMenus {
    if let Some((menu, titles)) = real_titles(window) {
        let mut titles = titles;
        if !titles.iter().any(|t| t.eq_ignore_ascii_case("window")) {
            // Menu Window wictop disisipkan sebelum Help (atau di akhir).
            let at = titles
                .iter()
                .position(|t| t.eq_ignore_ascii_case("help"))
                .unwrap_or(titles.len());
            titles.insert(at, "Window".into());
        }
        return AppMenus {
            titles,
            source: Source::Real(menu.0 as isize),
        };
    }
    let kind = kind(exe, shell);
    AppMenus {
        titles: table(kind).iter().map(|(t, _)| t.to_string()).collect(),
        source: Source::Fake(kind),
    }
}

/// Satu item menu Win32.
pub struct RawItem {
    pub separator: bool,
    /// Kosong untuk item yang digambar pemiliknya (teksnya tidak bisa dibaca).
    pub text: String,
    pub id: u32,
    pub disabled: bool,
    pub checked: bool,
    pub submenu: Option<HMENU>,
}

pub fn items(menu: HMENU) -> Vec<RawItem> {
    // SAFETY: handle menu boleh milik proses lain (objek USER); buffer lokal.
    unsafe {
        let n = GetMenuItemCount(Some(menu));
        (0..n.max(0) as u32)
            .filter_map(|i| {
                let mut buffer = [0u16; 256];
                let mut info = MENUITEMINFOW {
                    cbSize: size_of::<MENUITEMINFOW>() as u32,
                    fMask: MIIM_FTYPE | MIIM_STATE | MIIM_ID | MIIM_SUBMENU | MIIM_STRING,
                    dwTypeData: windows::core::PWSTR(buffer.as_mut_ptr()),
                    cch: buffer.len() as u32 - 1,
                    ..Default::default()
                };
                GetMenuItemInfoW(menu, i, true, &mut info).ok()?;
                Some(RawItem {
                    separator: info.fType.0 & MFT_SEPARATOR.0 != 0,
                    text: if info.fType.0 & MFT_OWNERDRAW.0 != 0 {
                        String::new()
                    } else {
                        from_wide(&buffer)
                    },
                    id: info.wID,
                    disabled: info.fState.0 & MFS_DISABLED.0 != 0,
                    checked: info.fState.0 & MFS_CHECKED.0 != 0,
                    submenu: (!info.hSubMenu.is_invalid()).then_some(info.hSubMenu),
                })
            })
            .collect()
    }
}

/// Menu bar Win32 yang bisa ditampilkan: ada, tidak macet, semua judul berteks.
fn real_titles(window: HWND) -> Option<(HMENU, Vec<String>)> {
    // SAFETY: jendela/menu boleh sudah hilang; fungsi hanya membaca.
    unsafe {
        if window.is_invalid() || IsHungAppWindow(window).as_bool() {
            return None;
        }
        let menu = GetMenu(window);
        if menu.is_invalid() || !IsMenu(menu).as_bool() {
            return None;
        }
        let titles: Vec<String> = items(menu)
            .into_iter()
            .filter(|i| !i.separator)
            .map(|i| split(&i.text).0)
            .collect();
        (!titles.is_empty() && titles.iter().all(|t| !t.is_empty())).then_some((menu, titles))
    }
}

/// Minta aplikasi menyiapkan submenu ke-`index` (centang, nonaktif) di thread lain; `done`
/// dikirim setelah selesai atau batas waktu habis.
pub fn prepare(window: HWND, menu: isize, index: usize, done: Notify) {
    let window = window.0 as isize;
    std::thread::spawn(move || {
        let window = HWND(window as *mut c_void);
        let menu = HMENU(menu as *mut c_void);
        let send = |msg: u32, wparam: usize, lparam: isize| {
            // SAFETY: pesan tanpa pointer; batas waktu mencegah menunggu aplikasi macet.
            unsafe {
                SendMessageTimeoutW(
                    window,
                    msg,
                    WPARAM(wparam),
                    LPARAM(lparam),
                    SMTO_ABORTIFHUNG | SMTO_BLOCK,
                    400,
                    None,
                );
            }
        };
        send(WM_INITMENU, menu.0 as usize, 0);
        if let Some((position, sub)) = submenu(menu.0 as isize, index) {
            send(WM_INITMENUPOPUP, sub.0 as usize, position as isize);
            for (j, item) in items(sub).iter().enumerate().take(16) {
                if let Some(child) = item.submenu {
                    send(WM_INITMENUPOPUP, child.0 as usize, j as isize);
                }
            }
        }
        done.post(index);
    });
}

/// Submenu judul ke-`index` dari menu bar (judul = item bukan pemisah) dan posisinya di menu.
pub fn submenu(menu: isize, index: usize) -> Option<(usize, HMENU)> {
    let menu = HMENU(menu as *mut c_void);
    items(menu)
        .into_iter()
        .enumerate()
        .filter(|(_, item)| !item.separator)
        .nth(index)
        .and_then(|(position, item)| item.submenu.map(|s| (position, s)))
}

/// Jendela tingkat atas milik proses `pid` yang tampil di Alt+Tab, urut depan ke belakang.
pub fn windows_of(pid: u32) -> Vec<HWND> {
    alt_tab_windows()
        .into_iter()
        .filter(|&h| process_of(h) == pid)
        .collect()
}

pub fn process_of(hwnd: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: keluaran ke variabel lokal.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

/// Semua jendela tingkat atas yang terlihat, berjudul, tanpa pemilik, bukan tool window, tidak
/// disembunyikan DWM (urutan z: depan dulu).
pub fn alt_tab_windows() -> Vec<HWND> {
    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
        // SAFETY: lparam menunjuk Vec milik pemanggil selama enumerasi.
        let list = unsafe { &mut *(lparam.0 as *mut Vec<HWND>) };
        let mut cloaked = 0u32;
        // SAFETY: hanya membaca atribut jendela.
        let shown = unsafe {
            IsWindowVisible(hwnd).as_bool()
                && GetWindow(hwnd, GW_OWNER).is_err()
                && GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 == 0
                && GetWindowTextLengthW(hwnd) > 0
                && (DwmGetWindowAttribute(
                    hwnd,
                    DWMWA_CLOAKED,
                    &mut cloaked as *mut u32 as *mut c_void,
                    4,
                )
                .is_err()
                    || cloaked == 0)
        };
        if shown {
            list.push(hwnd);
        }
        true.into()
    }
    let mut list: Vec<HWND> = Vec::new();
    // SAFETY: `list` hidup selama enumerasi yang sinkron.
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&mut list as *mut Vec<HWND> as isize));
    }
    list
}

pub fn title_of(hwnd: HWND) -> String {
    let mut buffer = [0u16; 256];
    // SAFETY: buffer lokal.
    let n = unsafe { GetWindowTextW(hwnd, &mut buffer) }.max(0) as usize;
    String::from_utf16_lossy(&buffer[..n])
}

/// Lebar judul yang muat sebelum `limit`: judul dari kiri dipertahankan, sisanya disembunyikan
/// (tidak pernah dipotong di tengah). `widths` sudah termasuk padding.
pub fn fit(widths: &[f32], start: f32, limit: f32) -> usize {
    let mut x = start;
    widths
        .iter()
        .take_while(|&&w| {
            x += w;
            x <= limit
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_selection() {
        assert_eq!(kind("chrome", false), Kind::Browser);
        assert_eq!(kind("MSEdge", false), Kind::Browser);
        assert_eq!(kind("Discord", false), Kind::Discord);
        assert_eq!(kind("WhatsApp.Root", false), Kind::WhatsApp);
        assert_eq!(kind("Code", false), Kind::Code);
        assert_eq!(kind("Cursor", false), Kind::Code);
        assert_eq!(kind("Spotify", false), Kind::Spotify);
        assert_eq!(kind("claude", false), Kind::Claude);
        assert_eq!(kind("explorer", false), Kind::Explorer);
        assert_eq!(kind("notepad", true), Kind::Explorer);
        assert_eq!(kind("notepad", false), Kind::Unknown);
        assert_eq!(kind("", false), Kind::Unknown);
    }

    #[test]
    fn every_table_row_is_valid() {
        let kinds = [
            Kind::Browser,
            Kind::Discord,
            Kind::WhatsApp,
            Kind::Claude,
            Kind::Spotify,
            Kind::Code,
            Kind::Explorer,
            Kind::Unknown,
        ];
        for k in kinds {
            let t = table(k);
            assert!(t.iter().any(|(title, _)| *title == "Window"), "{k:?}");
            for (title, rows) in t {
                assert!(!rows.is_empty(), "{k:?} {title}");
                for (label, chord) in rows.iter() {
                    if *label == "-" {
                        continue;
                    }
                    let parsed = spec(chord);
                    assert!(parsed.is_some(), "{k:?} {title} {label}: {chord}");
                    // Teks tampilan sama dengan teks di tabel (tidak ada ejaan ganda).
                    if let Some(Spec::Keys(c)) = parsed {
                        assert_eq!(keys::label(&c), *chord, "{k:?} {title} {label}");
                    }
                }
            }
        }
        assert_eq!(
            table(Kind::Browser).iter().map(|t| t.0).collect::<Vec<_>>(),
            [
                "File",
                "Edit",
                "View",
                "History",
                "Favorites",
                "Tab",
                "Window",
                "Help"
            ]
        );
    }

    #[test]
    fn specs() {
        assert_eq!(spec("@window"), Some(Spec::Window));
        assert_eq!(spec("@none"), Some(Spec::Disabled));
        assert_eq!(spec("@hidden"), Some(Spec::Hidden));
        assert_eq!(
            spec("@open:explorer.exe shell:Downloads"),
            Some(Spec::Open("explorer.exe shell:Downloads".into()))
        );
        assert!(matches!(spec("Ctrl+T"), Some(Spec::Keys(_))));
        assert_eq!(spec("@bogus"), None);
        assert_eq!(spec(""), None);
    }

    #[test]
    fn mnemonics() {
        assert_eq!(strip_mnemonic("&File"), "File");
        assert_eq!(strip_mnemonic("Save &As..."), "Save As...");
        assert_eq!(strip_mnemonic("Fish && Chips"), "Fish & Chips");
        assert_eq!(strip_mnemonic("&&&Edit"), "&Edit");
        assert_eq!(
            split("&Save\tCtrl+S"),
            ("Save".to_string(), "Ctrl+S".to_string())
        );
        assert_eq!(split("E&xit"), ("Exit".to_string(), String::new()));
    }

    #[test]
    fn titles_hide_from_the_end() {
        let w = [40.0, 40.0, 50.0, 60.0];
        assert_eq!(fit(&w, 100.0, 1000.0), 4);
        assert_eq!(fit(&w, 100.0, 230.0), 3);
        assert_eq!(fit(&w, 100.0, 229.0), 2);
        assert_eq!(fit(&w, 100.0, 139.0), 0);
        assert_eq!(fit(&[], 0.0, 10.0), 0);
    }
}
