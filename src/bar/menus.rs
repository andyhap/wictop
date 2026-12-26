//! Menu bar contents (English labels) and their actions: logo, app name (bold), app menu
//! titles, input language, volume. Menus are built when opened; `bar` runs the action after the menu
//! closes.

use std::path::PathBuf;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::HKL;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongW, IsWindow, IsZoomed, GWL_STYLE, HMENU, WS_MAXIMIZEBOX, WS_MINIMIZEBOX,
};

#[cfg(test)]
use super::appmenu::Source;
use super::appmenu::{self, AppMenus, Spec};
use super::keyboard;
use crate::config::InputLabel;
use crate::menu::{Menu, Row};
use crate::system::keys::{self, Chord};
use crate::system::tray::TrayApp;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Power {
    Sleep,
    Restart,
    ShutDown,
    SignOut,
    Lock,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// ShellExecute (URI, program, or file) with arguments.
    Open(String, Option<String>),
    Power(Power),
    AboutWictop,
    OpenSettings,
    /// Rescan the AI usage logs now.
    AiRefresh,
    OpenConfig,
    Reload,
    Autostart,
    RestartWictop,
    QuitWictop,
    Layout(isize),
    Mute(bool),
    TouchKeyboard,
    AboutApp,
    HideApp,
    HideOthers,
    ShowAll,
    QuitApp,
    Minimize,
    Zoom,
    BringAllToFront,
    Activate(isize),
    ToggleHidden,
    /// Key combination to the active app.
    Keys(Chord),
    /// WM_COMMAND to the active app's window (native Win32 menu).
    Command(u32),
    /// Open Windows Quick Settings (Win+A).
    QuickSettings,
    /// Open the Windows Notification Center (Win+N).
    WinNotifications,
    /// Focus or open a tray app.
    TrayOpen(TrayApp),
    /// Close a tray app politely (WM_CLOSE).
    TrayQuit(u32),
}

/// The active app the menus act on.
#[derive(Clone, Default)]
pub struct Target {
    /// Root window (topmost owner).
    pub window: HWND,
    /// The window that was really in front before the menu opened (may be a dialog owned by `window`).
    pub focus: HWND,
    pub pid: u32,
    pub name: String,
    pub path: String,
}

/// Action collector: row id = action position + 1.
#[derive(Default)]
pub struct Builder {
    pub actions: Vec<Action>,
}

impl Builder {
    pub fn item(&mut self, label: impl Into<String>, action: Action) -> Row {
        self.actions.push(action);
        Row::item(self.actions.len() as u32, label)
    }

    pub fn get(&self, id: usize) -> Option<&Action> {
        id.checked_sub(1).and_then(|i| self.actions.get(i))
    }
}

fn open(uri: &str) -> Action {
    Action::Open(uri.into(), None)
}

/// Logo menu (Windows equivalents) plus wictop's own menu.
pub fn logo(b: &mut Builder) -> Menu {
    let recent = recent_items();
    let recent = if recent.is_empty() {
        Menu::new(vec![Row::item(0, "No Items").enabled(false)])
    } else {
        Menu::new(
            recent
                .into_iter()
                .map(|(label, path)| b.item(label, Action::Open(path.display().to_string(), None)))
                .collect(),
        )
    };
    let user = std::env::var("USERNAME").unwrap_or_default();
    let log_out = if user.is_empty() {
        "Log Out…".to_string()
    } else {
        format!("Log Out {user}…")
    };
    let wictop = Menu::new(vec![
        b.item("About wictop", Action::AboutWictop),
        Row::separator(),
        b.item("Settings…", Action::OpenSettings),
        b.item("Open Config…", Action::OpenConfig),
        b.item("Reload Config", Action::Reload),
        Row::separator(),
        b.item("Run at Login", Action::Autostart)
            .checked(crate::autostart::enabled()),
    ]);
    Menu::new(vec![
        b.item("About This PC", open("ms-settings:about")),
        Row::separator(),
        b.item("System Settings…", open("ms-settings:")),
        b.item("Microsoft Store…", open("ms-windows-store:")),
        Row::separator(),
        Row::submenu("Recent Items", recent),
        Row::separator(),
        b.item("Force Quit…", Action::Open("taskmgr.exe".into(), None))
            .shortcut("Ctrl+Shift+Esc"),
        Row::separator(),
        b.item("Sleep", Action::Power(Power::Sleep)),
        b.item("Restart…", Action::Power(Power::Restart)),
        b.item("Shut Down…", Action::Power(Power::ShutDown)),
        Row::separator(),
        b.item("Lock Screen", Action::Power(Power::Lock))
            .shortcut("Win+L"),
        b.item(log_out, Action::Power(Power::SignOut)),
        Row::separator(),
        Row::submenu("wictop", wictop),
        b.item("Restart wictop", Action::RestartWictop),
        b.item("Quit wictop", Action::QuitWictop),
    ])
}

/// The 10 newest items in the Windows Recent folder (read when the menu opens).
fn recent_items() -> Vec<(String, PathBuf)> {
    let Some(dir) =
        std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join(r"Microsoft\Windows\Recent"))
    else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut items: Vec<(std::time::SystemTime, String, PathBuf)> = entries
        .filter_map(|e| {
            let e = e.ok()?;
            let path = e.path();
            if !path
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("lnk"))
            {
                return None;
            }
            let modified = e.metadata().ok()?.modified().ok()?;
            let label = path.file_stem()?.to_string_lossy().into_owned();
            Some((modified, label, path))
        })
        .collect();
    items.sort_by_key(|i| std::cmp::Reverse(i.0));
    items
        .into_iter()
        .take(10)
        .map(|(_, label, path)| (label, path))
        .collect()
}

/// App name menu. `hidden` = some window was hidden by Hide/Hide Others.
pub fn app(b: &mut Builder, t: &Target, hidden: bool) -> Menu {
    let name = if t.name.is_empty() { "App" } else { &t.name };
    let settings = Chord {
        ctrl: true,
        shift: false,
        alt: false,
        win: false,
        key: keys::Key::Char(','),
    };
    Menu::new(vec![
        b.item(format!("About {name}"), Action::AboutApp),
        Row::separator(),
        b.item("Settings…", Action::Keys(settings))
            .shortcut(keys::label(&settings)),
        Row::separator(),
        b.item(format!("Hide {name}"), Action::HideApp),
        b.item("Hide Others", Action::HideOthers),
        b.item("Show All", Action::ShowAll).enabled(hidden),
        Row::separator(),
        b.item(format!("Quit {name}"), Action::QuitApp),
    ])
}

/// Shared Window rows: Minimize, Zoom, Bring All to Front, then the app's windows (max 20).
fn window_rows(b: &mut Builder, t: &Target) -> Vec<Row> {
    // SAFETY: the window may already be gone; these functions only read.
    let (style, zoomed) = unsafe {
        if IsWindow(Some(t.window)).as_bool() {
            (
                GetWindowLongW(t.window, GWL_STYLE) as u32,
                IsZoomed(t.window).as_bool(),
            )
        } else {
            (0, false)
        }
    };
    let mut rows = vec![
        b.item("Minimize", Action::Minimize)
            .enabled(style & WS_MINIMIZEBOX.0 != 0),
        b.item(if zoomed { "Zoom Out" } else { "Zoom" }, Action::Zoom)
            .enabled(style & WS_MAXIMIZEBOX.0 != 0),
        Row::separator(),
        b.item("Bring All to Front", Action::BringAllToFront),
    ];
    let windows = app_windows(t);
    if !windows.is_empty() {
        rows.push(Row::separator());
        for hwnd in windows.into_iter().take(20) {
            let title = appmenu::title_of(hwnd);
            rows.push(
                b.item(title, Action::Activate(hwnd.0 as isize))
                    .checked(hwnd == t.window),
            );
        }
    }
    rows
}

/// Windows of the target app (UWP windows share the frame host process: only the window itself).
pub fn app_windows(t: &Target) -> Vec<HWND> {
    if t.pid == 0 {
        return Vec::new();
    }
    let all = appmenu::windows_of(appmenu::process_of(t.window));
    if t.path.to_ascii_lowercase().contains("applicationframehost") {
        return all.into_iter().filter(|&h| h == t.window).collect();
    }
    all
}

/// wictop's Window menu (for apps with a native Win32 menu that lacks a Window menu).
pub fn window_menu(b: &mut Builder, t: &Target) -> Menu {
    Menu::new(window_rows(b, t)).tidy()
}

/// Menu for title number `index` from the fake table for `kind`.
pub fn fake(b: &mut Builder, t: &Target, kind: appmenu::Kind, index: usize) -> Option<Menu> {
    let (_, rows) = appmenu::table(kind).get(index)?;
    let mut out = Vec::new();
    for &(label, text) in rows.iter() {
        if label == "-" {
            out.push(Row::separator());
            continue;
        }
        match appmenu::spec(text) {
            Some(Spec::Keys(c)) => out.push(b.item(label, Action::Keys(c)).shortcut(text)),
            Some(Spec::Window) => out.extend(window_rows(b, t)),
            Some(Spec::Disabled) => out.push(Row::item(0, label).enabled(false)),
            Some(Spec::Hidden) => {
                out.push(b.item(label, Action::ToggleHidden).checked(hidden_files()))
            }
            Some(Spec::Open(cmd)) => {
                let (program, args) = cmd.split_once(' ').unwrap_or((cmd.as_str(), ""));
                let args = (!args.is_empty()).then(|| args.to_string());
                out.push(b.item(label, Action::Open(program.into(), args)));
            }
            None => {}
        }
    }
    Some(Menu::new(out).tidy())
}

/// Index of title `index` in the real menu bar (skipping the "Window" entry wictop inserted).
pub fn real_index(menus: &AppMenus, index: usize, real_titles: usize) -> Option<usize> {
    let inserted = menus.titles.len() > real_titles;
    let window_at = menus.titles.iter().position(|t| t == "Window");
    match (inserted, window_at) {
        (true, Some(w)) if index == w => None,
        (true, Some(w)) if index > w => Some(index - 1),
        _ => Some(index),
    }
}

/// Contents of a native Win32 submenu: one level of submenus is kept, deeper ones are flattened
/// with separators. Items without text (owner-drawn) are skipped.
pub fn real(b: &mut Builder, menu: HMENU, depth: u32) -> Menu {
    let mut rows = Vec::new();
    for item in appmenu::items(menu) {
        if item.separator {
            rows.push(Row::separator());
            continue;
        }
        let (label, shortcut) = appmenu::split(&item.text);
        if label.is_empty() {
            continue;
        }
        match item.submenu {
            Some(sub) if depth == 0 => rows.push(Row::submenu(label, real(b, sub, 1))),
            Some(sub) => {
                rows.push(Row::separator());
                rows.extend(real(b, sub, depth + 1).rows);
                rows.push(Row::separator());
            }
            None => {
                let mut row = b
                    .item(label, Action::Command(item.id))
                    .shortcut(shortcut)
                    .enabled(!item.disabled);
                if item.checked {
                    row = row.checked(true);
                }
                rows.push(row);
            }
        }
    }
    Menu::new(rows).tidy()
}

/// Input language: one row per layout, "<badge>   <name>".
pub fn input(b: &mut Builder, target: HWND, label: InputLabel) -> Menu {
    let current = keyboard::current(target);
    let mut rows: Vec<Row> = keyboard::installed()
        .into_iter()
        .map(|l: HKL| {
            let text = format!("{}   {}", keyboard::label(l, label), keyboard::name(l));
            b.item(text, Action::Layout(l.0 as isize))
                .checked(l == current)
        })
        .collect();
    rows.push(Row::separator());
    rows.push(b.item("Open Windows Touch Keyboard", Action::TouchKeyboard));
    rows.push(b.item(
        "Open Keyboard Settings…",
        open("ms-settings:regionlanguage"),
    ));
    Menu::new(rows)
}

pub fn volume(b: &mut Builder, muted: bool) -> Menu {
    Menu::new(vec![
        b.item("Mute", Action::Mute(!muted)).checked(muted),
        Row::separator(),
        b.item("Sound Settings…", open("ms-settings:sound")),
        b.item("Volume Mixer…", open("ms-settings:apps-volume")),
    ])
}

/// Right-click menu of the AI icon: refresh usage or open Settings.
pub fn ai_context(b: &mut Builder) -> Menu {
    Menu::new(vec![
        b.item("Refresh", Action::AiRefresh),
        Row::separator(),
        b.item("Settings…", Action::OpenSettings),
    ])
}

/// Right-click menu of the clock: long date, Date & Time Settings, Windows Notification Center.
pub fn clock_context(b: &mut Builder, long_date: &str) -> Menu {
    Menu::new(vec![
        Row::header(long_date),
        Row::separator(),
        b.item("Date & Time Settings…", open("ms-settings:dateandtime")),
        b.item("Windows Notification Center", Action::WinNotifications),
    ])
}

/// Right-click menu of Control Center: hidden tray apps + Windows Quick Settings.
pub fn control_context(b: &mut Builder, tray_apps: &[TrayApp]) -> Menu {
    let mut rows = Vec::new();
    if tray_apps.is_empty() {
        rows.push(Row::header("No Background Tray Apps"));
    } else {
        let mut sub_rows = Vec::new();
        for app in tray_apps.iter().take(15) {
            let app_sub = Menu::new(vec![
                b.item("Open", Action::TrayOpen(app.clone())),
                Row::separator(),
                b.item("Quit", Action::TrayQuit(app.pid)),
            ]);
            sub_rows.push(Row::submenu(app.name.clone(), app_sub));
        }
        rows.push(Row::submenu("Tray Apps", Menu::new(sub_rows)));
    }
    rows.push(Row::separator());
    rows.push(b.item("Windows Quick Settings", Action::QuickSettings));
    Menu::new(rows)
}

const ADVANCED: windows::core::PCWSTR =
    windows::core::w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced");

/// Is Explorer showing hidden files?
pub fn hidden_files() -> bool {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let mut value = 0u32;
    let mut size = 4u32;
    // SAFETY: output goes to a local variable of the correct size.
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            ADVANCED,
            windows::core::w!("Hidden"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        )
    }
    .is_ok();
    ok && value == 1
}

/// Toggles "Show Hidden Files", then asks Explorer windows to refresh their view.
pub fn toggle_hidden_files() {
    use windows::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD};
    use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
    let value: u32 = if hidden_files() { 2 } else { 1 };
    // SAFETY: 4 bytes of local data.
    unsafe {
        let _ = RegSetKeyValueW(
            HKEY_CURRENT_USER,
            ADVANCED,
            windows::core::w!("Hidden"),
            REG_DWORD.0,
            Some(&value as *const u32 as *const _),
            4,
        );
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menus(titles: &[&str]) -> AppMenus {
        AppMenus {
            titles: titles.iter().map(|s| s.to_string()).collect(),
            source: Source::Real(1),
        }
    }

    #[test]
    fn real_index_skips_inserted_window() {
        let m = menus(&["File", "Edit", "Window", "Help"]);
        assert_eq!(real_index(&m, 0, 3), Some(0));
        assert_eq!(real_index(&m, 1, 3), Some(1));
        assert_eq!(real_index(&m, 2, 3), None);
        assert_eq!(real_index(&m, 3, 3), Some(2));
        // The app has its own Window menu: nothing inserted.
        assert_eq!(real_index(&m, 2, 4), Some(2));
    }

    #[test]
    fn builder_ids() {
        let mut b = Builder::default();
        let a = b.item("a", Action::Reload);
        let c = b.item("c", Action::QuitWictop);
        assert_eq!((a.id, c.id), (1, 2));
        assert_eq!(b.get(2), Some(&Action::QuitWictop));
        assert_eq!(b.get(0), None);
        assert_eq!(b.get(3), None);
    }

    #[test]
    fn logo_menu_rows() {
        let mut b = Builder::default();
        let m = logo(&mut b);
        let labels: Vec<&str> = m.rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels[0], "About This PC");
        assert!(labels.contains(&"Force Quit…"));
        assert!(labels.contains(&"Recent Items"));
        assert_eq!(labels.last(), Some(&"Quit wictop"));
        let wictop = m.rows.iter().find(|r| r.label == "wictop").unwrap();
        let sub: Vec<&str> = wictop
            .submenu
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .map(|r| r.label.as_str())
            .collect();
        assert!(sub.contains(&"Open Config…") && sub.contains(&"Reload Config"));
        assert!(sub.contains(&"Run at Login") && sub.contains(&"About wictop"));
    }
}
