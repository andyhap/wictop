//! Shared frame clock for CPU-drawn animations (pill, Settings, ...): one thread waits for the display's
//! vblank (DXGI `WaitForVBlank` on the window's monitor; `DwmFlush` as fallback) and posts `message()` to
//! every animating window. Animations therefore follow the display refresh rate (180 Hz, 165 Hz, ...),
//! not a 15-16 ms timer.
//!
//! - The thread only works while there are subscribers; with none it sleeps on a Condvar (0% CPU).
//! - One pending message per window (`pending`): a slow window doesn't pile up a queue.
//! - Animation progress is still based on real time (dt), so two monitors with different refresh rates are
//!   safe: the clock follows the first subscriber's monitor and motion speed stays right on both.

use std::collections::HashMap;
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput};
use windows::Win32::Graphics::Gdi::{MonitorFromWindow, HMONITOR, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, RegisterWindowMessageW};

/// Minimum gap between ticks (caps at ~500 Hz) if vblank returns too fast (display off and the like).
const MIN_INTERVAL: Duration = Duration::from_millis(2);
/// Frame rate cap for content animation (fps). Without it a 180 Hz display redraws the panel/pill 180 times
/// a second (wictop GPU 25-56% while animating); animations use the real clock, so the cap doesn't make
/// motion jump. Composition (DWM) animations are not affected.
pub const MAX_FPS: u32 = 60;
/// Separate cap for the pill (most visible motion: open/close spring, tab slide): 90 fps. 180 Hz = every
/// 2nd vblank (90), 165 Hz = every 2nd (82.5), 144 Hz = 144/2 = 72, 60 Hz = 60.
pub const PILL_FPS: u32 = 90;

/// Vblanks per frame to keep the rate ≤ `cap_fps`: the integer nearest to refresh/cap, at least 1
/// (180 Hz/60 = 3; 144 Hz/60 = 2 -> 72 fps; 60 Hz/60 = 1; cap 0 = 1).
pub fn vblanks_per_frame(period_ms: f64, cap_fps: u32) -> u32 {
    if cap_fps == 0 || period_ms <= 0.0 {
        return 1;
    }
    ((1000.0 / (period_ms * f64::from(cap_fps))).round() as u32).max(1)
}

/// Fallback tick when both vblank and DwmFlush fail.
const FALLBACK: Duration = Duration::from_millis(16);

struct Sub {
    hwnd: isize,
    pending: bool,
    /// Since when `pending` has been set (to drop subscribers that never reply).
    since: Instant,
    /// This subscriber's fps cap; 0 = none (Settings: it scrolls a cheap cached bitmap).
    cap_fps: u32,
    /// Vblanks since the last frame was sent to this subscriber.
    skipped: u32,
}

static PAUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Pause/resume all ticking (session locked, display off, ...): the thread sleeps on the Condvar.
pub fn set_paused(paused: bool) {
    let c = clock();
    PAUSED.store(paused, std::sync::atomic::Ordering::Relaxed);
    let _g = c.subs.lock().unwrap_or_else(|e| e.into_inner());
    c.wake.notify_all();
}

/// A subscriber that doesn't reply for this long is considered dead and dropped (else the clock never stops).
const STALE: Duration = Duration::from_secs(2);
/// While every subscriber is still waiting to reply, sleep this long (or until `ack`) instead of spinning.
const IDLE_WAIT: Duration = Duration::from_millis(50);

struct Clock {
    subs: Mutex<Vec<Sub>>,
    wake: Condvar,
}

fn clock() -> &'static Clock {
    static CLOCK: OnceLock<Clock> = OnceLock::new();
    CLOCK.get_or_init(|| {
        std::thread::spawn(run);
        Clock {
            subs: Mutex::new(Vec::new()),
            wake: Condvar::new(),
        }
    })
}

/// Window message posted every vblank while the window is subscribed.
pub fn message() -> u32 {
    static MSG: OnceLock<u32> = OnceLock::new();
    // SAFETY: static string.
    *MSG.get_or_init(|| unsafe { RegisterWindowMessageW(w!("wictop.frame")) })
}

/// Precise time (ms, since the first call) for animation dt; GetTickCount64 is only ~15.6 ms.
pub fn now_ms() -> f64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0
}

/// Frame time step (ms) that is safe for springs: 0.5..50 ms.
pub fn step(last: &mut f64) -> f32 {
    let t = now_ms();
    let dt = (t - *last).clamp(0.5, 50.0) as f32;
    *last = t;
    dt
}

/// Start receiving `message()` every display frame. Safe to call repeatedly.
pub fn start(hwnd: HWND) {
    start_with(hwnd, MAX_FPS);
}

/// Like [`start`] but with its own fps cap (pill: [`PILL_FPS`]).
pub fn start_at(hwnd: HWND, max_fps: u32) {
    start_with(hwnd, max_fps);
}

/// Like [`start`] but uncapped (only for cheap animations, e.g. Settings scrolling).
pub fn start_uncapped(hwnd: HWND) {
    start_with(hwnd, 0);
}

fn start_with(hwnd: HWND, cap_fps: u32) {
    let c = clock();
    let mut subs = c.subs.lock().unwrap_or_else(|e| e.into_inner());
    if !subs.iter().any(|s| s.hwnd == hwnd.0 as isize) {
        subs.push(Sub {
            hwnd: hwnd.0 as isize,
            pending: false,
            since: Instant::now(),
            cap_fps,
            skipped: 0,
        });
    }
    c.wake.notify_one();
}

/// Stop receiving frames (animation finished or window closed).
pub fn stop(hwnd: HWND) {
    let c = clock();
    let mut subs = c.subs.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(i) = subs.iter().position(|s| s.hwnd == hwnd.0 as isize) {
        subs.swap_remove(i);
    }
}

/// Call first thing on receiving `message()`: allows the next frame to be sent.
pub fn ack(hwnd: HWND) {
    let c = clock();
    let mut subs = c.subs.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(s) = subs.iter_mut().find(|s| s.hwnd == hwnd.0 as isize) {
        s.pending = false;
        c.wake.notify_one();
    }
}

/// Every subscriber is still waiting to reply (and there is one): the clock must sleep, not spin.
fn all_waiting(pending: impl IntoIterator<Item = bool>) -> bool {
    let mut any = false;
    for p in pending {
        if !p {
            return false;
        }
        any = true;
    }
    any
}

fn is_stale(waited: Duration) -> bool {
    waited > STALE
}

fn run() {
    let c = clock();
    let msg = message();
    let mut vblank = VBlank::default();
    let mut last = Instant::now();
    // Measured vblank period (ms).
    let mut period_ms = 0.0f64;
    let mut last_vblank = Instant::now();
    loop {
        let monitor = {
            let mut subs = c.subs.lock().unwrap_or_else(|e| e.into_inner());
            while subs.is_empty() || PAUSED.load(std::sync::atomic::Ordering::Relaxed) {
                // The monitor may change while asleep; the factory is kept (recreating it spawns a new driver
                // thread).
                vblank.outputs.clear();
                subs = c.wake.wait(subs).unwrap_or_else(|e| e.into_inner());
            }
            // SAFETY: MonitorFromWindow is safe for any HWND (a dead one -> primary monitor).
            unsafe { MonitorFromWindow(HWND(subs[0].hwnd as *mut _), MONITOR_DEFAULTTOPRIMARY) }
        };
        vblank.wait(monitor);
        // Measure the vblank period; fps-capped subscribers skip some vblanks below.
        let vb = Instant::now();
        let dt = vb.duration_since(last_vblank).as_secs_f64() * 1000.0;
        last_vblank = vb;
        if dt > 0.5 && dt < 40.0 {
            period_ms = if period_ms == 0.0 {
                dt
            } else {
                0.9 * period_ms + 0.1 * dt
            };
        }
        let since = last.elapsed();
        if since < MIN_INTERVAL {
            std::thread::sleep(MIN_INTERVAL - since);
        }
        last = Instant::now();
        let mut subs = c.subs.lock().unwrap_or_else(|e| e.into_inner());
        subs.retain_mut(|s| {
            if s.pending {
                if is_stale(s.since.elapsed()) {
                    return false;
                }
                return true;
            }
            if s.cap_fps > 0 {
                s.skipped += 1;
                if s.skipped < vblanks_per_frame(period_ms, s.cap_fps) {
                    return true;
                }
                s.skipped = 0;
            }
            // SAFETY: PostMessage to a possibly dead HWND merely fails.
            let posted =
                unsafe { PostMessageW(Some(HWND(s.hwnd as *mut _)), msg, WPARAM(0), LPARAM(0)) }
                    .is_ok();
            s.pending = posted;
            s.since = Instant::now();
            posted
        });
        // All subscribers await a reply (busy/stuck window): don't spin at 500 Hz, wait for `ack`.
        if all_waiting(subs.iter().map(|s| s.pending)) {
            let _ = c.wake.wait_timeout(subs, IDLE_WAIT);
        }
    }
}

#[derive(Default)]
struct VBlank {
    factory: Option<IDXGIFactory1>,
    outputs: HashMap<isize, Option<IDXGIOutput>>,
}

impl VBlank {
    fn wait(&mut self, monitor: HMONITOR) {
        if let Some(output) = self.output(monitor) {
            // SAFETY: the output lives for the duration of the call.
            if unsafe { output.WaitForVBlank() }.is_ok() {
                return;
            }
            self.outputs.insert(monitor.0 as isize, None);
        }
        // SAFETY: no preconditions.
        if unsafe { DwmFlush() }.is_err() {
            std::thread::sleep(FALLBACK);
        }
    }

    fn output(&mut self, monitor: HMONITOR) -> Option<IDXGIOutput> {
        let key = monitor.0 as isize;
        if let Some(found) = self.outputs.get(&key) {
            return found.clone();
        }
        let found = self.find(monitor);
        self.outputs.insert(key, found.clone());
        found
    }

    fn find(&mut self, monitor: HMONITOR) -> Option<IDXGIOutput> {
        // SAFETY: the factory is alive; IsCurrent = false after an adapter/monitor change.
        if self
            .factory
            .as_ref()
            .is_some_and(|f| !unsafe { f.IsCurrent() }.as_bool())
        {
            self.factory = None;
        }
        if self.factory.is_none() {
            // SAFETY: no preconditions.
            self.factory = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }.ok();
        }
        let factory = self.factory.as_ref()?;
        // SAFETY: ordinary DXGI enumeration; stops at the first failing index.
        unsafe {
            for a in 0.. {
                let Ok(adapter) = factory.EnumAdapters1(a) else {
                    break;
                };
                for o in 0.. {
                    let Ok(output) = adapter.EnumOutputs(o) else {
                        break;
                    };
                    if output.GetDesc().is_ok_and(|d| d.Monitor == monitor) {
                        return Some(output);
                    }
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    #[test]
    fn frame_cap_skips_vblanks_by_refresh_rate() {
        use super::vblanks_per_frame as n;
        assert_eq!(n(1000.0 / 180.0, 60), 3);
        assert_eq!(n(1000.0 / 144.0, 60), 2);
        assert_eq!(n(1000.0 / 60.0, 60), 1);
        assert_eq!(n(1000.0 / 30.0, 60), 1);
        assert_eq!(n(1000.0 / 180.0, 0), 1);
        assert_eq!(n(0.0, 60), 1);
        assert_eq!(n(1000.0 / 180.0, 90), 2);
        // Pill (90 fps): 180 Hz -> 2 vblanks (90), 165 Hz -> 2 (82.5), 144 Hz -> 2 (72), 60 Hz -> 1.
        assert_eq!(n(1000.0 / 165.0, super::PILL_FPS), 2);
        assert_eq!(n(1000.0 / 144.0, super::PILL_FPS), 2);
        assert_eq!(n(1000.0 / 60.0, super::PILL_FPS), 1);
    }

    #[test]
    fn idle_only_when_every_subscriber_is_waiting() {
        assert!(super::all_waiting([true, true]));
        assert!(!super::all_waiting([true, false]));
        assert!(!super::all_waiting(std::iter::empty()));
    }

    #[test]
    fn silent_subscriber_is_dropped_after_the_stale_limit() {
        assert!(!super::is_stale(Duration::from_millis(500)));
        assert!(super::is_stale(Duration::from_secs(3)));
    }
}
