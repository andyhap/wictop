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
mod look_art;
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

/// `wictop [--quit | --autostart on|off|high | --remove-startup-task]`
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
        // Dipanggil pencopot sebelum exe dihapus; tanpa jendela.
        ["--remove-startup-task"] => {
            if autostart::remove_own_task().is_err() {
                std::process::exit(1);
            }
        }
        // Diagnosis D (tanpa jendela, tanpa kunci instance): hasil ke %TEMP%\wictop-tray-probe.log.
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

/// Tunggu taskbar Explorer ada (maks 10 dtk) sebelum mendaftarkan AppBar; kalau Explorer baru
/// restart, bar mendaftar ulang sendiri lewat pesan "TaskbarCreated".
fn wait_for_shell() {
    for _ in 0..40 {
        // SAFETY: hanya mencari jendela menurut nama kelas.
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
    // Dijalankan autostart saat login: exe mungkin sudah dipindah, dan shell bisa belum siap.
    autostart::refresh_path();
    // Sisa pemasang pembaruan sebelumnya (%TEMP%\wictop-update); gagal diabaikan.
    update_install::cleanup_leftovers();
    wait_for_shell();

    // Panic (panic = "abort") tidak menjalankan Drop, jadi AppBar dilepas dari hook.
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        appbar::release();
        system::suppress::restore_moved();
        system::trayui::restore_overflow();
        crashlog::record(info);
        previous(info);
    }));

    // SAFETY: dipanggil sebelum ada jendela.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let config = config::Config::load().unwrap_or_else(|e| {
        system::error_box(&e);
        config::Config::default()
    });
    match bar::run(config) {
        Ok(true) => {
            // Restart wictop: kunci instance dilepas dulu supaya salinan baru bisa jalan.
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

/// Minta instance yang sedang jalan menutup diri (AppBar ikut dilepas).
fn quit() {
    // SAFETY: hanya mengirim WM_CLOSE ke jendela dengan kelas kita.
    unsafe {
        if let Ok(hwnd) = FindWindowW(bar::CLASS, None) {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}
