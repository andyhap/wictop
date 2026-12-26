#![cfg_attr(not(test), windows_subsystem = "windows")]

mod about;
mod activity;
mod ai;
mod appbar;
mod autostart;
mod backdrop;
mod bar;
mod config;
mod corners;
mod crashlog;
mod frame;
mod fullscreen;
mod hello;
mod menu;
mod motion;
mod persist;
mod pill;
mod reentry;
mod render;
mod secret;
mod settings;
mod settings_opts;
mod single_instance;
mod startup_task;
mod system;
#[cfg(test)]
mod testutil;
mod theme;
mod tokens;
mod ui_util;
mod update;
mod update_install;
mod wallpaper;

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_CLOSE};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        [] => start(),
        ["--quit"] => quit(),
        ["--autostart", state @ ("on" | "off" | "high")] => {
            let result = match *state {
                "high" => autostart::set_mode(autostart::Mode::High),
                on => autostart::set(on == "on"),
            };
            if let Err(e) = result {
                system::error_box(&e.message());
                std::process::exit(1);
            }
        }
        // Called by the uninstaller before the exe is deleted; no window.
        ["--remove-startup-task"] => {
            if autostart::remove_own_task().is_err() {
                std::process::exit(1);
            }
        }
        // Diagnostic D (no window, no instance lock): output to %TEMP%\wictop-tray-probe.log.
        ["--tray-probe", "list"] => probe_log(&format!("{:?}", system::trayui::visible_names())),
        ["--tray-guard", pid, prev] => {
            if let (Ok(pid), Ok(prev)) = (pid.parse::<u32>(), prev.parse::<isize>()) {
                system::trayui::guard(pid, windows::Win32::Foundation::HWND(prev as *mut _));
            }
        }
        ["--tray-probe", "apps"] => {
            for app in system::tray::running_tray_apps() {
                probe_log(&format!(
                    "{} | {} | {:?}",
                    app.name,
                    app.exe_path,
                    app.hints()
                ));
            }
        }
        ["--tray-probe", hint, act @ ("left" | "right")] => {
            let action = if *act == "left" {
                system::trayui::Action::Left
            } else {
                system::trayui::Action::Right
            };
            let t = std::time::Instant::now();
            let out = system::trayui::perform(&[hint.to_string()], action);
            probe_log(&format!(
                "{hint} {act}: {out:?} in {} ms",
                t.elapsed().as_millis()
            ));
        }
        _ => system::error_box("Pemakaian: wictop [--quit | --autostart on|off|high]"),
    }
}

fn probe_log(line: &str) {
    use std::io::Write;
    let path = std::env::temp_dir().join("wictop-tray-probe.log");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{line}");
    }
}

/// Waits for the Explorer taskbar (max 10 s) before registering the AppBar; if Explorer restarts later, the
/// bar re-registers itself on the "TaskbarCreated" message.
fn wait_for_shell() {
    for _ in 0..40 {
        // SAFETY: only looks up a window by class name.
        let found = unsafe { FindWindowW(windows::core::w!("Shell_TrayWnd"), None) };
        if found.is_ok_and(|h| !h.is_invalid()) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

fn start() {
    let Some(instance) = single_instance::acquire() else {
        return;
    };
    // May be launched by autostart at login: the exe may have moved and the shell may not be ready.
    autostart::refresh_path();
    // Leftovers of an earlier update installer (%TEMP%\wictop-update); failures ignored.
    update_install::cleanup_leftovers();
    wait_for_shell();

    // A panic (panic = "abort") doesn't run Drop, so the AppBar is released from the hook.
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        appbar::release();
        system::suppress::restore_moved();
        system::trayui::restore_overflow();
        crashlog::record(info);
        previous(info);
    }));

    // SAFETY: called before any window exists.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let config = config::Config::load().unwrap_or_else(|e| {
        system::error_box(&e);
        config::Config::default()
    });
    match bar::run(config) {
        Ok(true) => {
            // Restart wictop: release the instance lock first so the new copy can run.
            drop(instance);
            if let Ok(exe) = std::env::current_exe() {
                let _ = std::process::Command::new(exe).spawn();
            }
        }
        Ok(false) => {}
        Err(e) => {
            appbar::release();
            system::error_box(&e.message());
            std::process::exit(1);
        }
    }
}

/// Asks the running instance to close (which releases its AppBar).
fn quit() {
    // SAFETY: only sends WM_CLOSE to a window of our class.
    unsafe {
        if let Ok(hwnd) = FindWindowW(bar::CLASS, None) {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}
