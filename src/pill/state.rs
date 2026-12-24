//! Keadaan pill: event masuk, keadaan dan timer keluar. Logika murni (waktu diberikan pemanggil).

use crate::bar::battery::Status;

/// Tab di panel pill terbuka (spesifikasi 4.4).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Tab {
    #[default]
    Home,
    Timer,
    Clipboard,
    Shelf,
    System,
    Calendar,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Hidden,
    Idle,
    Timer,
    Media,
    Volume,
    Battery,
    Brightness,
    CapsLock,
    Copied,
    Notice,
    Open,
}

impl Mode {
    pub const ALL: [Mode; 11] = [
        Mode::Hidden,
        Mode::Idle,
        Mode::Timer,
        Mode::Media,
        Mode::Volume,
        Mode::Battery,
        Mode::Brightness,
        Mode::CapsLock,
        Mode::Copied,
        Mode::Notice,
        Mode::Open,
    ];

    /// Panel besar (jadi notch pada gaya "auto").
    pub fn big(self) -> bool {
        matches!(self, Mode::Notice | Mode::Open)
    }

    /// Pill tertutup yang membesar sedikit saat disorot.
    pub fn closed(self) -> bool {
        matches!(
            self,
            Mode::Idle
                | Mode::Timer
                | Mode::Media
                | Mode::Volume
                | Mode::Battery
                | Mode::Brightness
                | Mode::CapsLock
                | Mode::Copied
        )
    }
}

/// Timer sekali jalan milik mesin keadaan.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Timer {
    HoverOpen,
    LeaveClose,
    NoticeEnd,
    HudEnd,
}

impl Timer {
    pub const ALL: [Timer; 4] = [
        Timer::HoverOpen,
        Timer::LeaveClose,
        Timer::NoticeEnd,
        Timer::HudEnd,
    ];
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Event {
    Enter,
    Leave,
    /// Klik kiri pada bentuk; `empty` = bukan pada tombol/slider.
    Click {
        empty: bool,
    },
    RightClick,
    OutsideClick,
    DragStart,
    DragEnd,
    Notice,
    /// Peek dengan durasi khusus (mis. "Timer done" 6 dtk).
    NoticeFor(u32),
    Volume,
    Battery,
    Brightness,
    CapsLock,
    Copied,
    Fullscreen(bool),
    /// Musik ditampilkan atau tidak (sudah lewat `MediaHold`).
    Media(bool),
    /// Timer sedang berjalan (tampil saat pill tertutup).
    Timer(bool),
    Elapsed(Timer),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Effect {
    Start(Timer, u32),
    Stop(Timer),
}

pub const HOVER_OPEN_MS: u32 = 200;
pub const HOVER_CLOSE_MS: u32 = 250;
/// Panel yang dibuka dengan klik tetap terbuka selama ini setelah kursor pergi.
pub const STICKY_CLOSE_MS: u32 = 3500;
pub const NOTICE_MS: u32 = 4500;
pub const NOTICE_LEAVE_MS: u32 = 1500;
pub const VOLUME_MS: u32 = 1500;
pub const BATTERY_MS: u32 = 2500;
pub const BRIGHTNESS_MS: u32 = 1500;
pub const CAPS_MS: u32 = 1300;
pub const COPIED_MS: u32 = 1300;
pub const COPIED_BURST_MS: u64 = 700;

/// Abaikan salinan beruntun dalam 700 ms (spesifikasi 4.6).
pub fn copied_allowed(last_ms: Option<u64>, now_ms: u64) -> bool {
    last_ms.is_none_or(|t| now_ms.saturating_sub(t) >= COPIED_BURST_MS)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hud {
    Volume,
    Battery,
    Brightness,
    CapsLock,
    Copied,
}

#[derive(Default)]
pub struct Machine {
    pub open_on_hover: bool,
    pub hover: bool,
    pub dragging: bool,
    fullscreen: bool,
    notice: bool,
    open: bool,
    /// Dibuka dengan klik: menutup 3,5 detik setelah kursor pergi, bukan 250 ms.
    sticky: bool,
    hud: Option<Hud>,
    media: bool,
    timer: bool,
}

impl Machine {
    pub fn new(open_on_hover: bool) -> Self {
        Self {
            open_on_hover,
            ..Default::default()
        }
    }

    /// Prioritas: fullscreen > notifikasi > panel > HUD > musik > diam.
    pub fn mode(&self) -> Mode {
        if self.fullscreen {
            Mode::Hidden
        } else if self.notice {
            Mode::Notice
        } else if self.open {
            Mode::Open
        } else if let Some(hud) = self.hud {
            match hud {
                Hud::Volume => Mode::Volume,
                Hud::Battery => Mode::Battery,
                Hud::Brightness => Mode::Brightness,
                Hud::CapsLock => Mode::CapsLock,
                Hud::Copied => Mode::Copied,
            }
        } else if self.media {
            Mode::Media
        } else if self.timer {
            Mode::Timer
        } else {
            Mode::Idle
        }
    }

    fn leave_delay(&self) -> u32 {
        if self.sticky {
            STICKY_CLOSE_MS
        } else {
            HOVER_CLOSE_MS
        }
    }

    fn close(&mut self, fx: &mut Vec<Effect>) {
        (self.open, self.sticky) = (false, false);
        fx.push(Effect::Stop(Timer::LeaveClose));
        fx.push(Effect::Stop(Timer::HoverOpen));
    }

    fn dismiss(&mut self, fx: &mut Vec<Effect>) {
        self.notice = false;
        fx.push(Effect::Stop(Timer::NoticeEnd));
    }

    pub fn handle(&mut self, event: Event) -> Vec<Effect> {
        use Effect::{Start, Stop};
        let mut fx = Vec::new();
        match event {
            Event::Enter => {
                self.hover = true;
                fx.push(Stop(Timer::LeaveClose));
                if self.notice {
                    fx.push(Stop(Timer::NoticeEnd)); // tetap tampil selama disorot
                } else if !self.open && self.open_on_hover {
                    fx.push(Start(Timer::HoverOpen, HOVER_OPEN_MS));
                }
            }
            Event::Leave => {
                self.hover = false;
                fx.push(Stop(Timer::HoverOpen));
                if self.notice {
                    fx.push(Start(Timer::NoticeEnd, NOTICE_LEAVE_MS));
                }
                if self.open && !self.dragging {
                    fx.push(Start(Timer::LeaveClose, self.leave_delay()));
                }
            }
            Event::Click { empty } => {
                if self.notice {
                    self.dismiss(&mut fx);
                } else if !self.open {
                    (self.open, self.sticky) = (true, true);
                    fx.push(Stop(Timer::HoverOpen));
                    fx.push(Stop(Timer::LeaveClose));
                } else if !self.sticky {
                    // Klik pada panel yang terbuka karena sorotan: tahan, jangan tutup.
                    self.sticky = true;
                } else if empty {
                    self.close(&mut fx);
                }
            }
            Event::RightClick => {
                if self.notice {
                    self.dismiss(&mut fx);
                }
                self.close(&mut fx);
            }
            Event::OutsideClick => self.close(&mut fx),
            Event::DragStart => {
                self.dragging = true;
                fx.push(Stop(Timer::LeaveClose));
            }
            Event::DragEnd => {
                self.dragging = false;
                if self.open && !self.hover {
                    fx.push(Start(Timer::LeaveClose, self.leave_delay()));
                }
            }
            Event::Notice => {
                self.notice = true;
                fx.push(Start(Timer::NoticeEnd, NOTICE_MS));
            }
            Event::NoticeFor(ms) => {
                self.notice = true;
                fx.push(Start(Timer::NoticeEnd, ms));
            }
            Event::Volume => {
                // Panel terbuka sudah menampilkan slider volume.
                if !self.open {
                    self.hud = Some(Hud::Volume);
                    fx.push(Start(Timer::HudEnd, VOLUME_MS));
                }
            }
            Event::Battery => {
                self.hud = Some(Hud::Battery);
                fx.push(Start(Timer::HudEnd, BATTERY_MS));
            }
            Event::Brightness => {
                self.hud = Some(Hud::Brightness);
                fx.push(Start(Timer::HudEnd, BRIGHTNESS_MS));
            }
            Event::CapsLock => {
                self.hud = Some(Hud::CapsLock);
                fx.push(Start(Timer::HudEnd, CAPS_MS));
            }
            Event::Copied => {
                self.hud = Some(Hud::Copied);
                fx.push(Start(Timer::HudEnd, COPIED_MS));
            }
            Event::Fullscreen(on) => {
                self.fullscreen = on;
                if on {
                    self.close(&mut fx);
                }
            }
            Event::Media(shown) => self.media = shown,
            Event::Timer(running) => self.timer = running,
            Event::Elapsed(timer) => match timer {
                Timer::HoverOpen => {
                    if self.hover && !self.open && !self.notice {
                        (self.open, self.sticky) = (true, false);
                    }
                }
                Timer::LeaveClose => {
                    if !self.hover && !self.dragging {
                        self.close(&mut fx);
                    }
                }
                Timer::NoticeEnd => {
                    if !self.hover {
                        self.notice = false;
                    }
                }
                Timer::HudEnd => self.hud = None,
            },
        }
        fx
    }
}

/// Musik tetap tampil 5 detik setelah dijeda; sesi yang hilang baru dipercaya setelah 1,5 detik
/// (antarlagu sesi sering hilang sebentar).
pub const PAUSE_HOLD_MS: u64 = 5000;
pub const GONE_HOLD_MS: u64 = 1500;

#[derive(Default)]
pub struct MediaHold {
    shown: bool,
    since: Option<u64>,
}

impl MediaHold {
    /// (tampil, periksa lagi setelah ms)
    pub fn update(&mut self, now: u64, present: bool, playing: bool) -> (bool, Option<u64>) {
        if present && playing {
            (self.shown, self.since) = (true, None);
            return (true, None);
        }
        if !self.shown {
            return (false, None);
        }
        let hold = if present { PAUSE_HOLD_MS } else { GONE_HOLD_MS };
        let since = *self.since.get_or_insert(now);
        match (since + hold).saturating_sub(now) {
            0 => {
                (self.shown, self.since) = (false, None);
                (false, None)
            }
            left => (true, Some(left)),
        }
    }
}

/// HUD baterai: charger dicolok/dicabut, atau baterai turun melewati 20/10/5% tanpa charger.
pub fn battery_alert(before: Option<Status>, now: Option<Status>) -> bool {
    let (Some(b), Some(n)) = (before, now) else {
        return false;
    };
    b.plugged != n.plugged
        || (!n.plugged && [20, 10, 5].iter().any(|&t| b.percent > t && n.percent <= t))
}

/// (response, damping) pegas. Animasi Windows dimatikan: cepat dan tanpa pantulan.
pub fn motion(from: Mode, to: Mode, reduced: bool) -> (f32, f32) {
    if reduced {
        return (0.2, 1.0);
    }
    match (from.big(), to.big()) {
        (_, true) => (0.48, 0.82),
        (true, false) => (0.42, 0.90),
        _ => (0.36, 0.82),
    }
}

/// Peralihan isi: yang lama memudar cepat, yang baru muncul ease-out setelah jeda.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Fade {
    pub from: Mode,
    pub to: Mode,
    start: u64,
    from_alpha: f32,
    delay: u32,
    reduced: bool,
}

const OUT_MS: f32 = 70.0;
const IN_MS: f32 = 200.0;

impl Fade {
    pub fn settled(mode: Mode) -> Self {
        Self {
            from: mode,
            to: mode,
            start: 0,
            from_alpha: 0.0,
            delay: 0,
            reduced: false,
        }
    }

    fn durations(&self) -> (f32, f32) {
        if self.reduced {
            (40.0, 80.0)
        } else {
            (OUT_MS, IN_MS)
        }
    }

    /// Mulai menuju `to`. Isi yang paling terlihat saat ini menjadi isi lama, jadi menyela tidak meloncat.
    pub fn begin(&self, now: u64, to: Mode, reduced: bool) -> Self {
        let (out, inn) = self.alphas(now);
        let (from, from_alpha) = if inn >= out {
            (self.to, inn)
        } else {
            (self.from, out)
        };
        let delay = if reduced || to == Mode::Open {
            0
        } else if self.to.big() {
            110
        } else {
            40
        };
        Self {
            from,
            to,
            start: now,
            from_alpha,
            delay,
            reduced,
        }
    }

    /// (keburaman isi lama, keburaman isi baru)
    pub fn alphas(&self, now: u64) -> (f32, f32) {
        let (out_ms, in_ms) = self.durations();
        let t = now.saturating_sub(self.start) as f32;
        let out = self.from_alpha * (1.0 - t / out_ms).max(0.0);
        let p = ((t - self.delay as f32) / in_ms).clamp(0.0, 1.0);
        (out, 1.0 - (1.0 - p).powi(3))
    }

    pub fn done(&self, now: u64) -> bool {
        let (out_ms, in_ms) = self.durations();
        now.saturating_sub(self.start) as f32 >= (self.delay as f32 + in_ms).max(out_ms)
    }
}

/// Batang equalizer saat diam.
pub const EQ_REST: f32 = 0.18;

/// Satu langkah equalizer: `level` = puncak keluaran yang dihaluskan (~70 ms), tiap batang
/// dimodulasi sinus lambatnya sendiri. `t` detik, `dt` milidetik.
pub fn equalize(bars: &mut [f32; 4], level: &mut f32, peak: f32, t: f32, dt: f32) {
    let k = 1.0 - (-dt.max(0.0) / 70.0).exp();
    *level += (peak.clamp(0.0, 1.0) - *level) * k;
    let loud = level.powf(0.6);
    for (i, bar) in bars.iter_mut().enumerate() {
        let i = i as f32;
        let wobble = 0.5 + 0.5 * (t * (2.3 + 0.9 * i) + 1.7 * i).sin();
        let target = EQ_REST + (1.0 - EQ_REST) * (loud * (0.45 + 0.55 * wobble)).min(1.0);
        *bar += (target - *bar) * k;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(m: &mut Machine, events: &[Event]) -> Vec<Effect> {
        events.iter().flat_map(|e| m.handle(*e)).collect()
    }

    #[test]
    fn priority() {
        let mut m = Machine::default();
        assert_eq!(m.mode(), Mode::Idle);
        m.handle(Event::Media(true));
        assert_eq!(m.mode(), Mode::Media);
        m.handle(Event::Volume);
        assert_eq!(m.mode(), Mode::Volume);
        m.handle(Event::Battery);
        assert_eq!(m.mode(), Mode::Battery);
        m.handle(Event::Click { empty: true });
        assert_eq!(m.mode(), Mode::Open);
        m.handle(Event::Notice);
        assert_eq!(m.mode(), Mode::Notice);
        m.handle(Event::Fullscreen(true));
        assert_eq!(m.mode(), Mode::Hidden);
        m.handle(Event::Fullscreen(false));
        assert_eq!(m.mode(), Mode::Notice, "panel ditutup saat fullscreen");
        m.handle(Event::Elapsed(Timer::NoticeEnd));
        m.handle(Event::Elapsed(Timer::HudEnd));
        assert_eq!(m.mode(), Mode::Media);
    }

    #[test]
    fn fullscreen_false_is_idempotent() {
        let mut m = Machine::default();
        m.handle(Event::Fullscreen(false));
        m.handle(Event::Fullscreen(false));
        assert_eq!(m.mode(), Mode::Idle);
        m.handle(Event::Fullscreen(true));
        m.handle(Event::Fullscreen(false));
        m.handle(Event::Fullscreen(false));
        assert_eq!(m.mode(), Mode::Idle);
    }

    /// Lompat lagu + HUD saat tersembunyi, lalu fullscreen berakhir: mode akhir benar dan tidak
    /// ada keadaan tersangkut (HUD tetap berakhir lewat timernya).
    #[test]
    fn events_while_fullscreen_resolve_after_exit() {
        let mut m = Machine::default();
        m.handle(Event::Media(true));
        m.handle(Event::Fullscreen(true));
        assert_eq!(m.mode(), Mode::Hidden);
        m.handle(Event::Media(true)); // ganti lagu
        m.handle(Event::Volume);
        m.handle(Event::Media(true));
        assert_eq!(m.mode(), Mode::Hidden);
        m.handle(Event::Fullscreen(false));
        assert_eq!(m.mode(), Mode::Volume, "HUD aktif muncul setelah keluar");
        m.handle(Event::Elapsed(Timer::HudEnd));
        assert_eq!(m.mode(), Mode::Media);
        m.handle(Event::Media(false));
        assert_eq!(m.mode(), Mode::Idle);
    }

    #[test]
    fn click_opens_sticky_and_closes_after_leaving() {
        let mut m = Machine::default();
        run(&mut m, &[Event::Enter]);
        assert_eq!(m.mode(), Mode::Idle, "sorotan saja tidak membuka");
        run(&mut m, &[Event::Click { empty: true }]);
        assert_eq!(m.mode(), Mode::Open);
        let fx = run(&mut m, &[Event::Leave]);
        assert!(fx.contains(&Effect::Start(Timer::LeaveClose, STICKY_CLOSE_MS)));
        // Kembali sebelum waktunya: tetap terbuka.
        let fx = run(&mut m, &[Event::Enter]);
        assert!(fx.contains(&Effect::Stop(Timer::LeaveClose)));
        run(&mut m, &[Event::Leave, Event::Elapsed(Timer::LeaveClose)]);
        assert_eq!(m.mode(), Mode::Idle);
    }

    #[test]
    fn closing_clicks() {
        let open = || {
            let mut m = Machine::default();
            run(&mut m, &[Event::Enter, Event::Click { empty: true }]);
            m
        };
        let mut m = open();
        run(&mut m, &[Event::Click { empty: false }]);
        assert_eq!(m.mode(), Mode::Open, "tombol tidak menutup panel");
        run(&mut m, &[Event::Click { empty: true }]);
        assert_eq!(m.mode(), Mode::Idle, "klik kedua di area kosong menutup");
        let mut m = open();
        run(&mut m, &[Event::RightClick]);
        assert_eq!(m.mode(), Mode::Idle);
        let mut m = open();
        run(&mut m, &[Event::OutsideClick]);
        assert_eq!(m.mode(), Mode::Idle);
    }

    #[test]
    fn dragging_keeps_it_open() {
        let mut m = Machine::default();
        run(
            &mut m,
            &[Event::Enter, Event::Click { empty: true }, Event::DragStart],
        );
        let fx = run(&mut m, &[Event::Leave]);
        assert!(!fx
            .iter()
            .any(|f| matches!(f, Effect::Start(Timer::LeaveClose, _))));
        run(&mut m, &[Event::Elapsed(Timer::LeaveClose)]);
        assert_eq!(m.mode(), Mode::Open);
        let fx = run(&mut m, &[Event::DragEnd]);
        assert!(fx.contains(&Effect::Start(Timer::LeaveClose, STICKY_CLOSE_MS)));
    }

    #[test]
    fn open_on_hover() {
        let mut m = Machine::new(true);
        let fx = run(&mut m, &[Event::Enter]);
        assert!(fx.contains(&Effect::Start(Timer::HoverOpen, HOVER_OPEN_MS)));
        run(&mut m, &[Event::Elapsed(Timer::HoverOpen)]);
        assert_eq!(m.mode(), Mode::Open);
        let fx = run(&mut m, &[Event::Leave]);
        assert!(fx.contains(&Effect::Start(Timer::LeaveClose, HOVER_CLOSE_MS)));
        run(&mut m, &[Event::Elapsed(Timer::LeaveClose)]);
        assert_eq!(m.mode(), Mode::Idle);
        // Lewat sebentar: timer dibatalkan, dan kalau tetap menyala pun diabaikan.
        let fx = run(&mut m, &[Event::Enter, Event::Leave]);
        assert!(fx.contains(&Effect::Stop(Timer::HoverOpen)));
        run(&mut m, &[Event::Elapsed(Timer::HoverOpen)]);
        assert_eq!(m.mode(), Mode::Idle);
        // Klik pada panel yang terbuka karena sorotan menahannya terbuka.
        run(&mut m, &[Event::Enter, Event::Elapsed(Timer::HoverOpen)]);
        run(&mut m, &[Event::Click { empty: true }]);
        assert_eq!(m.mode(), Mode::Open);
        let fx = run(&mut m, &[Event::Leave]);
        assert!(fx.contains(&Effect::Start(Timer::LeaveClose, STICKY_CLOSE_MS)));
    }

    #[test]
    fn notice_stays_while_hovered_and_click_dismisses() {
        let mut m = Machine::default();
        let fx = run(&mut m, &[Event::Notice]);
        assert!(fx.contains(&Effect::Start(Timer::NoticeEnd, NOTICE_MS)));
        let fx = run(&mut m, &[Event::Enter]);
        assert!(fx.contains(&Effect::Stop(Timer::NoticeEnd)));
        run(&mut m, &[Event::Elapsed(Timer::NoticeEnd)]);
        assert_eq!(m.mode(), Mode::Notice);
        let fx = run(&mut m, &[Event::Leave]);
        assert!(fx.contains(&Effect::Start(Timer::NoticeEnd, NOTICE_LEAVE_MS)));
        run(&mut m, &[Event::Elapsed(Timer::NoticeEnd)]);
        assert_eq!(m.mode(), Mode::Idle);

        run(
            &mut m,
            &[Event::Notice, Event::Enter, Event::Click { empty: true }],
        );
        assert_eq!(
            m.mode(),
            Mode::Idle,
            "klik menutup notifikasi, bukan membuka panel"
        );
    }

    #[test]
    fn huds() {
        let mut m = Machine::default();
        let fx = run(&mut m, &[Event::Volume]);
        assert_eq!(fx, vec![Effect::Start(Timer::HudEnd, VOLUME_MS)]);
        let fx = run(&mut m, &[Event::Battery]);
        assert_eq!(fx, vec![Effect::Start(Timer::HudEnd, BATTERY_MS)]);
        assert_eq!(m.mode(), Mode::Battery);
        run(&mut m, &[Event::Elapsed(Timer::HudEnd)]);
        assert_eq!(m.mode(), Mode::Idle);
        run(&mut m, &[Event::Click { empty: true }, Event::Volume]);
        run(&mut m, &[Event::OutsideClick]);
        assert_eq!(
            m.mode(),
            Mode::Idle,
            "volume dari slider panel tidak memunculkan HUD"
        );
        let fx = run(&mut m, &[Event::Brightness]);
        assert_eq!(fx, vec![Effect::Start(Timer::HudEnd, BRIGHTNESS_MS)]);
        assert_eq!(m.mode(), Mode::Brightness);
        let fx = run(&mut m, &[Event::CapsLock]);
        assert_eq!(fx, vec![Effect::Start(Timer::HudEnd, CAPS_MS)]);
        assert_eq!(m.mode(), Mode::CapsLock);
        let fx = run(&mut m, &[Event::Copied]);
        assert_eq!(fx, vec![Effect::Start(Timer::HudEnd, COPIED_MS)]);
        assert_eq!(m.mode(), Mode::Copied);
        assert!(copied_allowed(None, 100));
        assert!(!copied_allowed(Some(100), 799));
        assert!(copied_allowed(Some(100), 800));
    }

    #[test]
    fn media_hold() {
        let mut h = MediaHold::default();
        assert_eq!(
            h.update(0, true, false),
            (false, None),
            "jeda sejak awal: tidak tampil"
        );
        assert_eq!(h.update(10, true, true), (true, None));
        assert_eq!(h.update(1000, true, false), (true, Some(5000)));
        assert_eq!(h.update(5999, true, false), (true, Some(1)));
        assert_eq!(h.update(6000, true, false), (false, None));
        // Antarlagu: sesi hilang sebentar lalu kembali.
        h.update(7000, true, true);
        assert_eq!(h.update(8000, false, false), (true, Some(1500)));
        assert_eq!(h.update(8400, true, true), (true, None));
        assert_eq!(h.update(9000, false, false), (true, Some(1500)));
        assert_eq!(h.update(10_500, false, false), (false, None));
    }

    #[test]
    fn battery_alerts() {
        let s = |percent, plugged| {
            Some(Status {
                percent,
                plugged,
                charging: plugged,
                saver: false,
            })
        };
        assert!(battery_alert(s(50, false), s(50, true)));
        assert!(battery_alert(s(50, true), s(50, false)));
        assert!(battery_alert(s(21, false), s(20, false)));
        assert!(battery_alert(s(11, false), s(9, false)));
        assert!(battery_alert(s(6, false), s(5, false)));
        assert!(!battery_alert(s(20, false), s(19, false)));
        assert!(!battery_alert(s(21, true), s(20, true)), "sedang dicas");
        assert!(!battery_alert(s(19, false), s(21, false)));
        assert!(!battery_alert(None, s(10, false)));
    }

    #[test]
    fn motions() {
        assert_eq!(motion(Mode::Idle, Mode::Open, false), (0.48, 0.82));
        assert_eq!(motion(Mode::Notice, Mode::Media, false), (0.42, 0.90));
        assert_eq!(motion(Mode::Idle, Mode::Volume, false), (0.36, 0.82));
        assert_eq!(motion(Mode::Idle, Mode::Open, true).1, 1.0);
    }

    #[test]
    fn crossfade() {
        let f = Fade::settled(Mode::Idle).begin(1000, Mode::Media, false);
        assert_eq!((f.from, f.to), (Mode::Idle, Mode::Media));
        assert_eq!(f.alphas(1000), (1.0, 0.0));
        let (out, inn) = f.alphas(1035);
        assert!((out - 0.5).abs() < 1e-3 && inn == 0.0, "jeda 40 ms");
        assert_eq!(f.alphas(1070).0, 0.0);
        assert!(f.alphas(1140).1 > 0.5, "ease-out: cepat di awal");
        assert!(!f.done(1239) && f.done(1240));

        let open = Fade::settled(Mode::Idle).begin(5000, Mode::Open, false);
        assert!(open.alphas(5010).1 > 0.0, "ke panel tanpa jeda");
        let back = Fade::settled(Mode::Open).begin(5000, Mode::Idle, false);
        assert_eq!(back.alphas(5000).0, 1.0);
        assert_eq!(back.alphas(5109).1, 0.0, "dari panel besar: jeda 110 ms");

        // Disela: yang lebih terlihat menjadi isi lama, tanpa meloncat ke 1.
        let g = f.begin(1100, Mode::Open, false);
        assert_eq!(g.from, Mode::Media);
        assert!((g.alphas(1100).0 - f.alphas(1100).1).abs() < 1e-6);
    }

    #[test]
    fn equalizer_rests_low_and_follows_level() {
        let (mut bars, mut level) = ([0.9; 4], 0.0);
        for i in 0..100 {
            equalize(&mut bars, &mut level, 0.0, i as f32 * 0.033, 33.0);
        }
        assert!(bars.iter().all(|b| (b - EQ_REST).abs() < 0.01), "{bars:?}");
        for i in 0..100 {
            equalize(&mut bars, &mut level, 0.8, i as f32 * 0.033, 33.0);
        }
        assert!(bars.iter().all(|b| *b > 0.4 && *b <= 1.0), "{bars:?}");
        let spread =
            bars.iter().fold(0.0f32, |m, b| m.max(*b)) - bars.iter().fold(1.0f32, |m, b| m.min(*b));
        assert!(spread > 0.02, "batang tidak boleh bergerak seragam");
    }
}
