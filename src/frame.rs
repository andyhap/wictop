//! Jam frame bersama untuk animasi yang digambar CPU (pil, Pengaturan, ...): satu thread yang
//! menunggu vblank layar (DXGI `WaitForVBlank` pada monitor jendela; cadangan `DwmFlush`) lalu
//! mengirim `message()` ke tiap jendela yang sedang beranimasi. Jadi animasi mengikuti refresh rate
//! layar (180 Hz, 165 Hz, ...), bukan timer 15-16 ms.
//!
//! - Thread hanya hidup selama ada pelanggan; tanpa pelanggan ia tidur di Condvar (CPU 0%).
//! - Satu pesan menunggu per jendela (`pending`): jendela yang lambat tidak menumpuk antrean.
//! - Kemajuan animasi tetap berbasis waktu nyata (dt), jadi dua monitor dengan refresh berbeda
//!   aman: detak mengikuti monitor pelanggan pertama, laju gerak tetap benar di keduanya.

use std::collections::HashMap;
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput};
use windows::Win32::Graphics::Gdi::{MonitorFromWindow, HMONITOR, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, RegisterWindowMessageW};

/// Jarak minimum antar-detak (batas ~500 Hz) bila vblank kembali terlalu cepat (layar mati, dsb.).
const MIN_INTERVAL: Duration = Duration::from_millis(2);
/// Batas laju frame animasi konten (fps). Layar 180 Hz menggambar ulang panel/pill 180x per detik
/// tanpa batas ini (GPU wictop 25-56% saat animasi); animasi memakai jam nyata sehingga batas
/// tidak membuat gerak melompat. Animasi Composition (DWM) tidak terpengaruh.
pub const MAX_FPS: u32 = 60;
/// Batas khusus pill (gerak paling terlihat: pegas buka/tutup, geser tab): 90 fps. Layar 180 Hz = tiap
/// 2 vblank (90), 165 Hz = tiap 2 vblank (82,5), 144 Hz = 144/2 = 72, 60 Hz = 60.
pub const PILL_FPS: u32 = 90;

/// Berapa vblank per satu frame agar laju ≤ `cap_fps`: bilangan bulat terdekat dari
/// refresh/cap, minimal 1 (180 Hz/60 = 3; 144 Hz/60 = 2 -> 72 fps; 60 Hz/60 = 1; cap 0 = 1).
pub fn vblanks_per_frame(period_ms: f64, cap_fps: u32) -> u32 {
    if cap_fps == 0 || period_ms <= 0.0 {
        return 1;
    }
    ((1000.0 / (period_ms * f64::from(cap_fps))).round() as u32).max(1)
}

/// Detak cadangan bila vblank dan DwmFlush sama-sama gagal.
const FALLBACK: Duration = Duration::from_millis(16);

struct Sub {
    hwnd: isize,
    pending: bool,
    /// Sejak kapan `pending` (untuk membuang pelanggan yang tak pernah membalas).
    since: Instant,
    /// Batas fps pelanggan ini; 0 = tanpa batas (Settings: ia menggulir bitmap cache yang murah).
    cap_fps: u32,
    /// Vblank sejak frame terakhir dikirim ke pelanggan ini.
    skipped: u32,
}

static PAUSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Jeda/lanjutkan seluruh detak (sesi terkunci, layar mati, ...): thread tidur di Condvar.
pub fn set_paused(paused: bool) {
    let c = clock();
    PAUSED.store(paused, std::sync::atomic::Ordering::Relaxed);
    let _g = c.subs.lock().unwrap_or_else(|e| e.into_inner());
    c.wake.notify_all();
}

/// Pelanggan yang tak membalas selama ini dianggap mati dan dilepas (tanpa itu detak terus berputar).
const STALE: Duration = Duration::from_secs(2);
/// Bila semua pelanggan masih menunggu balasan, tidur selama ini (atau sampai `ack`) alih-alih berputar.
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

/// Pesan jendela yang dikirim tiap vblank selama jendela berlangganan.
pub fn message() -> u32 {
    static MSG: OnceLock<u32> = OnceLock::new();
    // SAFETY: string statis.
    *MSG.get_or_init(|| unsafe { RegisterWindowMessageW(w!("wictop.frame")) })
}

/// Waktu presisi (ms, sejak pemanggilan pertama) untuk dt animasi; GetTickCount64 hanya ~15.6 ms.
pub fn now_ms() -> f64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0
}

/// Langkah waktu antar-frame (ms) yang aman untuk pegas: 0.5..50 ms.
pub fn step(last: &mut f64) -> f32 {
    let t = now_ms();
    let dt = (t - *last).clamp(0.5, 50.0) as f32;
    *last = t;
    dt
}

/// Mulai menerima `message()` tiap frame layar. Aman dipanggil berulang.
pub fn start(hwnd: HWND) {
    start_with(hwnd, MAX_FPS);
}

/// Seperti [`start`] tetapi dengan batas fps sendiri (pill: [`PILL_FPS`]).
pub fn start_at(hwnd: HWND, max_fps: u32) {
    start_with(hwnd, max_fps);
}

/// Seperti [`start`] tetapi tanpa batas fps (hanya untuk animasi yang murah, mis. gulir Settings).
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

/// Berhenti menerima frame (animasi selesai atau jendela ditutup).
pub fn stop(hwnd: HWND) {
    let c = clock();
    let mut subs = c.subs.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(i) = subs.iter().position(|s| s.hwnd == hwnd.0 as isize) {
        subs.swap_remove(i);
    }
}

/// Panggil saat `message()` diterima, sebelum apa pun: izinkan frame berikutnya dikirim.
pub fn ack(hwnd: HWND) {
    let c = clock();
    let mut subs = c.subs.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(s) = subs.iter_mut().find(|s| s.hwnd == hwnd.0 as isize) {
        s.pending = false;
        c.wake.notify_one();
    }
}

/// Semua pelanggan masih menunggu balasan (dan ada pelanggan): detak harus tidur, bukan berputar.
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
    // Periode vblank terukur (ms).
    let mut period_ms = 0.0f64;
    let mut last_vblank = Instant::now();
    loop {
        let monitor = {
            let mut subs = c.subs.lock().unwrap_or_else(|e| e.into_inner());
            while subs.is_empty() || PAUSED.load(std::sync::atomic::Ordering::Relaxed) {
                // Monitor bisa berubah selama tidur; factory tetap disimpan (membuat ulang factory
                // memunculkan thread driver baru).
                vblank.outputs.clear();
                subs = c.wake.wait(subs).unwrap_or_else(|e| e.into_inner());
            }
            // SAFETY: MonitorFromWindow aman untuk HWND apa pun (yang mati -> monitor utama).
            unsafe { MonitorFromWindow(HWND(subs[0].hwnd as *mut _), MONITOR_DEFAULTTOPRIMARY) }
        };
        vblank.wait(monitor);
        // Ukur periode vblank; pelanggan yang kena batas fps melewati sebagian vblank di bawah.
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
            // SAFETY: PostMessage ke HWND yang mungkin sudah mati hanya gagal.
            let posted =
                unsafe { PostMessageW(Some(HWND(s.hwnd as *mut _)), msg, WPARAM(0), LPARAM(0)) }
                    .is_ok();
            s.pending = posted;
            s.since = Instant::now();
            posted
        });
        // Semua pelanggan menunggu balasan (jendela sibuk/macet): jangan berputar 500 Hz, tunggu `ack`.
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
            // SAFETY: output hidup selama panggilan.
            if unsafe { output.WaitForVBlank() }.is_ok() {
                return;
            }
            self.outputs.insert(monitor.0 as isize, None);
        }
        // SAFETY: tanpa prasyarat.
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
        // SAFETY: factory hidup; IsCurrent = false setelah adapter/monitor berubah.
        if self
            .factory
            .as_ref()
            .is_some_and(|f| !unsafe { f.IsCurrent() }.as_bool())
        {
            self.factory = None;
        }
        if self.factory.is_none() {
            // SAFETY: tanpa prasyarat.
            self.factory = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }.ok();
        }
        let factory = self.factory.as_ref()?;
        // SAFETY: enumerasi DXGI biasa; berhenti di indeks yang gagal.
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
        // Pill (90 fps): 180 Hz -> 2 vblank (90), 165 Hz -> 2 (82,5), 144 Hz -> 2 (72), 60 Hz -> 1.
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
