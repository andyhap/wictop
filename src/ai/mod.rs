//! AI usage from local logs (read-only, no network). One reader thread exists only while the feature is
//! on; turning it off stops the thread and frees its memory. It scans only while the panel is open or the
//! bar number is enabled; otherwise it sleeps without a timer (idle CPU ~0).

pub mod json;
pub mod model;
mod scan;

use crate::config;
use crate::system::Notify;
use model::Snapshot;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::GetLocalTime;

const INTERVAL: Duration = Duration::from_secs(10);
const INTERVAL_BATTERY: Duration = Duration::from_secs(30);

#[derive(Default)]
struct Ctl {
    viewing: bool,
    show_in_bar: bool,
    kick: bool,
    roots: Vec<String>,
}

struct Shared {
    stop: AtomicBool,
    ctl: Mutex<Ctl>,
    cv: Condvar,
    snapshot: Mutex<Arc<Snapshot>>,
}

/// Owner of the reader thread. Used from the UI thread only.
#[derive(Default)]
pub struct Service {
    shared: Option<Arc<Shared>>,
}

impl Service {
    /// Starts, updates or stops the thread to match the configuration.
    pub fn apply(&mut self, cfg: &config::Ai, notify: Notify) {
        if !cfg.enabled {
            self.stop();
            return;
        }
        let roots = roots_for(cfg);
        if let Some(sh) = &self.shared {
            let mut c = lock(&sh.ctl);
            if c.roots != roots || c.show_in_bar != cfg.show_in_bar {
                c.roots = roots;
                c.show_in_bar = cfg.show_in_bar;
                c.kick = true;
                sh.cv.notify_all();
            }
            return;
        }
        let sh = Arc::new(Shared {
            stop: AtomicBool::new(false),
            ctl: Mutex::new(Ctl {
                viewing: false,
                show_in_bar: cfg.show_in_bar,
                kick: cfg.show_in_bar,
                roots,
            }),
            cv: Condvar::new(),
            snapshot: Mutex::new(Arc::new(Snapshot::default())),
        });
        self.shared = Some(sh.clone());
        let spawned = std::thread::Builder::new()
            .name("ai-usage".into())
            .spawn(move || worker(&sh, notify));
        if spawned.is_err() {
            self.shared = None;
        }
    }

    /// Asks the thread to stop; it exits at its next checkpoint and frees its memory.
    pub fn stop(&mut self) {
        if let Some(sh) = self.shared.take() {
            sh.stop.store(true, Ordering::SeqCst);
            let _g = lock(&sh.ctl);
            sh.cv.notify_all();
        }
    }

    /// Panel opened or closed: starts or stops periodic scanning.
    pub fn set_viewing(&self, on: bool) {
        if let Some(sh) = &self.shared {
            let mut c = lock(&sh.ctl);
            if c.viewing != on {
                c.viewing = on;
                c.kick = on;
                sh.cv.notify_all();
            }
        }
    }

    /// Scans now (the "Refresh" menu item).
    pub fn refresh(&self) {
        if let Some(sh) = &self.shared {
            lock(&sh.ctl).kick = true;
            sh.cv.notify_all();
        }
    }

    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.shared
            .as_ref()
            .map_or_else(Default::default, |sh| lock(&sh.snapshot).clone())
    }
}

/// Read-only handle to the latest snapshot (held by an open panel).
pub struct Reader(Arc<Shared>);

impl Reader {
    pub fn snapshot(&self) -> Arc<Snapshot> {
        lock(&self.0.snapshot).clone()
    }
}

impl Service {
    pub fn reader(&self) -> Option<Reader> {
        self.shared.clone().map(Reader)
    }
}

pub fn now_ms() -> i64 {
    clock().0
}

impl Drop for Service {
    fn drop(&mut self) {
        self.stop();
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Windows profile (always, if present) plus extra roots from the configuration.
fn roots_for(cfg: &config::Ai) -> Vec<String> {
    let mut v = Vec::new();
    if let Some(p) = std::env::var_os("USERPROFILE") {
        v.push(p.to_string_lossy().into_owned());
    }
    for r in &cfg.extra_roots {
        let r = r.trim();
        if !r.is_empty() && !v.iter().any(|x| x.eq_ignore_ascii_case(r)) {
            v.push(r.to_string());
        }
    }
    v
}

fn worker(sh: &Shared, notify: Notify) {
    let mut scanner = scan::Scanner::default();
    let mut guard = lock(&sh.ctl);
    loop {
        // Sleep without a timer until there is something to scan.
        while !sh.stop.load(Ordering::SeqCst) && !(guard.viewing || guard.show_in_bar) {
            guard = sh.cv.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
        if sh.stop.load(Ordering::SeqCst) {
            return;
        }
        guard.kick = false;
        let roots = guard.roots.clone();
        drop(guard);

        let (now_ms, midnight_ms) = clock();
        let snap = scanner.scan(&roots, now_ms, midnight_ms, wsl_awake, &|| {
            sh.stop.load(Ordering::SeqCst)
        });
        if sh.stop.load(Ordering::SeqCst) {
            return;
        }
        {
            let mut s = lock(&sh.snapshot);
            if **s != snap {
                *s = Arc::new(snap);
                notify.post(0);
            }
        }

        guard = lock(&sh.ctl);
        let wait = if on_battery() {
            INTERVAL_BATTERY
        } else {
            INTERVAL
        };
        let deadline = std::time::Instant::now() + wait;
        while !sh.stop.load(Ordering::SeqCst) && !guard.kick && (guard.viewing || guard.show_in_bar)
        {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                break;
            }
            guard = sh
                .cv
                .wait_timeout(guard, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
}

/// (now in Unix ms, start of the local day in Unix ms).
fn clock() -> (i64, i64) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64);
    // SAFETY: no preconditions.
    let t = unsafe { GetLocalTime() };
    let since_midnight =
        (i64::from(t.wHour) * 3600 + i64::from(t.wMinute) * 60 + i64::from(t.wSecond)) * 1000
            + i64::from(t.wMilliseconds);
    (now, now - since_midnight)
}

fn on_battery() -> bool {
    let mut p = SYSTEM_POWER_STATUS::default();
    // SAFETY: out struct.
    unsafe { GetSystemPowerStatus(&mut p) }.is_ok() && p.ACLineStatus == 0
}

/// Passive: is the WSL VM (`vmmemWSL`) running? Only reads the process list; never touches
/// `\\wsl.localhost` or runs wsl.exe. A bare `vmmem` name is not trusted.
fn wsl_awake() -> bool {
    let mut found = false;
    // SAFETY: standard Win32 process snapshot; the handle is closed before returning.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return false;
        };
        let mut e = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut e).is_ok() {
            loop {
                let end = e
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(e.szExeFile.len());
                let name = String::from_utf16_lossy(&e.szExeFile[..end]);
                if name.eq_ignore_ascii_case("vmmemWSL") {
                    found = true;
                    break;
                }
                if Process32NextW(snap, &mut e).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    found
}
