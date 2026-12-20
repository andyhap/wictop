//! Jam frame bersama untuk animasi yang digambar CPU (pil, Pengaturan, ...): satu thread yang
//! menunggu vblank layar (DXGI `WaitForVBlank` pada monitor jendela; cadangan `DwmFlush`) lalu
//! mengirim `message()` ke tiap jendela yang sedang beranimasi. Jadi animasi mengikuti refresh rate
//! layar (180 Hz, 165 Hz, ...), bukan timer 15-16 ms.
//!
//! - Thread hanya hidup selama ada pelanggan; tanpa pelanggan ia tidur di Condvar (CPU 0%).
//! - Satu pesan menunggu per jendela (`pending`): jendela yang lambat tidak menumpuk antrean.
//! - Kemajuan animasi tetap berbasis waktu nyata (dt), jadi dua monitor dengan refresh berbeda
//!   aman: detak mengikuti monitor pelanggan pertama, laju gerak tetap benar di keduanya.
//! - `WICTOP_FRAME_LOG=1`: interval antar-frame per sesi animasi (median, p95) ditulis ke
//!   `%TEMP%\wictop-frames.log`.

use std::collections::HashMap;
use std::io::Write;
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
/// Detak cadangan bila vblank dan DwmFlush sama-sama gagal.
const FALLBACK: Duration = Duration::from_millis(16);

struct Sub {
    hwnd: isize,
    tag: &'static str,
    pending: bool,
}

struct Clock {
    subs: Mutex<Vec<Sub>>,
    wake: Condvar,
}

fn clock() -> &'static Clock {
    static CLOCK: OnceLock<Clock> = OnceLock::new();
    CLOCK.get_or_init(|| {
        let _ = std::thread::Builder::new()
            .name("wictop-frame".into())
            .spawn(run);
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
pub fn start(hwnd: HWND, tag: &'static str) {
    let c = clock();
    let mut subs = c.subs.lock().unwrap_or_else(|e| e.into_inner());
    if !subs.iter().any(|s| s.hwnd == hwnd.0 as isize) {
        subs.push(Sub {
            hwnd: hwnd.0 as isize,
            tag,
            pending: false,
        });
        log::begin(hwnd.0 as isize);
    }
    c.wake.notify_one();
}

/// Berhenti menerima frame (animasi selesai atau jendela ditutup).
pub fn stop(hwnd: HWND) {
    let c = clock();
    let mut subs = c.subs.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(i) = subs.iter().position(|s| s.hwnd == hwnd.0 as isize) {
        let sub = subs.swap_remove(i);
        log::end(sub.hwnd, sub.tag);
    }
}

/// Panggil saat `message()` diterima, sebelum apa pun: izinkan frame berikutnya dikirim.
pub fn ack(hwnd: HWND) {
    let c = clock();
    let mut subs = c.subs.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(s) = subs.iter_mut().find(|s| s.hwnd == hwnd.0 as isize) {
        s.pending = false;
        log::tick(s.hwnd);
    }
}

fn run() {
    let c = clock();
    let msg = message();
    let mut vblank = VBlank::default();
    let mut last = Instant::now();
    loop {
        let monitor = {
            let mut subs = c.subs.lock().unwrap_or_else(|e| e.into_inner());
            while subs.is_empty() {
                // Monitor bisa berubah selama tidur; factory tetap disimpan (membuat ulang factory
                // memunculkan thread driver baru).
                vblank.outputs.clear();
                subs = c.wake.wait(subs).unwrap_or_else(|e| e.into_inner());
            }
            // SAFETY: MonitorFromWindow aman untuk HWND apa pun (yang mati -> monitor utama).
            unsafe { MonitorFromWindow(HWND(subs[0].hwnd as *mut _), MONITOR_DEFAULTTOPRIMARY) }
        };
        vblank.wait(monitor);
        let since = last.elapsed();
        if since < MIN_INTERVAL {
            std::thread::sleep(MIN_INTERVAL - since);
        }
        last = Instant::now();
        let mut subs = c.subs.lock().unwrap_or_else(|e| e.into_inner());
        subs.retain_mut(|s| {
            if s.pending {
                return true;
            }
            // SAFETY: PostMessage ke HWND yang mungkin sudah mati hanya gagal.
            let posted =
                unsafe { PostMessageW(Some(HWND(s.hwnd as *mut _)), msg, WPARAM(0), LPARAM(0)) }
                    .is_ok();
            s.pending = posted;
            if !posted {
                log::end(s.hwnd, s.tag);
            }
            posted
        });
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

/// Catatan interval frame (hanya dengan `WICTOP_FRAME_LOG`).
mod log {
    use super::*;

    struct Session {
        last: Option<Instant>,
        intervals: Vec<f32>,
    }

    fn on() -> bool {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| std::env::var_os("WICTOP_FRAME_LOG").is_some_and(|v| v != "0"))
    }

    fn sessions() -> &'static Mutex<HashMap<isize, Session>> {
        static S: OnceLock<Mutex<HashMap<isize, Session>>> = OnceLock::new();
        S.get_or_init(|| Mutex::new(HashMap::new()))
    }

    pub fn begin(hwnd: isize) {
        if on() {
            let mut s = sessions().lock().unwrap_or_else(|e| e.into_inner());
            s.insert(
                hwnd,
                Session {
                    last: None,
                    intervals: Vec::new(),
                },
            );
        }
    }

    pub fn tick(hwnd: isize) {
        if !on() {
            return;
        }
        let now = Instant::now();
        let mut s = sessions().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(sess) = s.get_mut(&hwnd) {
            if let Some(prev) = sess.last.replace(now) {
                sess.intervals.push((now - prev).as_secs_f32() * 1000.0);
            }
        }
    }

    pub fn end(hwnd: isize, tag: &str) {
        if !on() {
            return;
        }
        let Some(mut sess) = sessions()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&hwnd)
        else {
            return;
        };
        if sess.intervals.is_empty() {
            return;
        }
        let line = summary(tag, &mut sess.intervals);
        let path = std::env::temp_dir().join("wictop-frames.log");
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(f, "{line}");
        }
    }

    /// "tag frames=N median=.. p95=.. min=.. max=.." (ms).
    pub fn summary(tag: &str, v: &mut [f32]) -> String {
        v.sort_by(|a, b| a.total_cmp(b));
        let pick = |q: f32| v[((v.len() - 1) as f32 * q).round() as usize];
        format!(
            "{tag} frames={} median={:.2} p95={:.2} min={:.2} max={:.2}",
            v.len(),
            pick(0.5),
            pick(0.95),
            v[0],
            v[v.len() - 1]
        )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn summary_quantiles() {
        let mut v: Vec<f32> = (1..=100).map(|i| i as f32 / 10.0).collect();
        let s = super::log::summary("x", &mut v);
        assert_eq!(s, "x frames=100 median=5.10 p95=9.50 min=0.10 max=10.00");
    }
}
