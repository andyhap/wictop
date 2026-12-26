//! Now playing, from the Windows media controls. Own thread, event driven.

use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows::core::{Interface, Result};
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Media::MediaPlaybackAutoRepeatMode;
use windows::Storage::Streams::IRandomAccessStream;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, IStream, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::WinRT::CreateStreamOverRandomAccessStream;

use crate::config::Rgb;

/// Side of the stored album art (pixels).
pub const ART: u32 = 128;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Repeat {
    #[default]
    None,
    List,
    Track,
}

impl Repeat {
    pub fn next(self) -> Self {
        match self {
            Self::None => Self::List,
            Self::List => Self::Track,
            Self::Track => Self::None,
        }
    }

    fn from_winrt(m: MediaPlaybackAutoRepeatMode) -> Self {
        if m == MediaPlaybackAutoRepeatMode::Track {
            Self::Track
        } else if m == MediaPlaybackAutoRepeatMode::List {
            Self::List
        } else {
            Self::None
        }
    }

    fn to_winrt(self) -> MediaPlaybackAutoRepeatMode {
        match self {
            Self::None => MediaPlaybackAutoRepeatMode::None,
            Self::List => MediaPlaybackAutoRepeatMode::List,
            Self::Track => MediaPlaybackAutoRepeatMode::Track,
        }
    }
}

#[derive(Clone, Default)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    /// Premultiplied BGRA, ART×ART.
    pub art: Option<Arc<Vec<u8>>>,
    /// Duration and position (ms), plus the GetTickCount64 stamp of the read for smooth interpolation.
    pub duration_ms: u64,
    pub position_ms: u64,
    pub updated_ms: u64,
    pub can_seek: bool,
    pub can_shuffle: bool,
    pub shuffle: bool,
    pub can_repeat: bool,
    pub repeat: Repeat,
}

impl Track {
    /// Current position (ms), interpolated only while playing.
    pub fn position_at(&self, now_ms: u64) -> u64 {
        let pos = if self.playing {
            self.position_ms
                .saturating_add(now_ms.saturating_sub(self.updated_ms))
        } else {
            self.position_ms
        };
        if self.duration_ms > 0 {
            pos.min(self.duration_ms)
        } else {
            pos
        }
    }
}

/// Now in `Windows.Foundation.DateTime` units (100 ns since 1601).
fn filetime_now() -> i64 {
    const UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;
    let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    UNIX_EPOCH_TICKS + unix.map_or(0, |d| (d.as_nanos() / 100) as i64)
}

/// Formats milliseconds as "m:ss" (or "h:mm:ss" from 1 hour).
pub fn format_time(ms: u64) -> String {
    let total = ms / 1000;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[derive(Clone, Copy)]
pub enum Command {
    Previous,
    /// Explicit play/pause (not a toggle): `true` = play.
    SetPlaying(bool),
    Next,
    Seek(u64),
    ToggleShuffle,
    CycleRepeat,
}

enum Message {
    Changed,
    /// Only position/duration changed: light path (no property read, art decode or resubscription).
    Timeline,
    Command(Command),
}

/// Song identity for the art cache.
#[derive(Clone, PartialEq, Eq, Debug)]
struct ArtKey {
    artist: String,
    title: String,
    album: String,
}

/// Last decoded album art.
#[derive(Default)]
struct ArtCache {
    key: Option<ArtKey>,
    art: Option<Arc<Vec<u8>>>,
    /// How many times the same song was tried and its art stayed empty.
    misses: u8,
}

/// Retry empty art for the same song at most this many times (thumbnails often arrive late), after that
/// it is considered absent.
const ART_RETRIES: u8 = 3;

/// Whether the art needs decoding again. Not if the song is the same and the art exists (or was tried
/// often enough).
fn needs_art_decode(cache: &ArtCache, key: &ArtKey) -> bool {
    if cache.key.as_ref() != Some(key) {
        return true;
    }
    cache.art.is_none() && cache.misses < ART_RETRIES
}

/// Whether the session list changed (need to resubscribe).
fn sessions_changed(watched: &[String], now: &[String]) -> bool {
    watched != now
}

pub struct Media {
    sender: Sender<Message>,
    pub track: Arc<Mutex<Option<Track>>>,
}

impl Media {
    /// `changed` is called from the worker thread every time `track` is updated.
    pub fn start(changed: impl Fn() + Send + 'static) -> Self {
        let (sender, receiver) = channel::<Message>();
        let track = Arc::new(Mutex::new(None));
        let (shared, events) = (track.clone(), sender.clone());
        std::thread::spawn(move || {
            // SAFETY: COM initialization for this thread.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            let Ok(manager) = Manager::RequestAsync().and_then(|op| op.get()) else {
                return;
            };
            let on = events.clone();
            let _ = manager.SessionsChanged(&TypedEventHandler::new(move |_, _| {
                let _ = on.send(Message::Changed);
                Ok(())
            }));
            let on = events.clone();
            let _ = manager.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
                let _ = on.send(Message::Changed);
                Ok(())
            }));

            let mut watched: Vec<Watch> = Vec::new();
            let mut watched_ids: Vec<String> = Vec::new();
            let mut art = ArtCache::default();
            let _ = events.send(Message::Changed);
            while let Ok(first) = receiver.recv() {
                // One short pause merges a burst of events into a single read.
                let mut pending = vec![first];
                std::thread::sleep(Duration::from_millis(50));
                pending.extend(receiver.try_iter());
                let timeline_only = pending.iter().all(|m| matches!(m, Message::Timeline));
                let sessions = sessions(&manager);
                for message in &pending {
                    if let (Message::Command(c), Some(s)) = (message, pick(&manager, &sessions)) {
                        send(&s, *c);
                    }
                }
                let ids: Vec<String> = sessions
                    .iter()
                    .map(|s| {
                        s.SourceAppUserModelId()
                            .map(|h| h.to_string())
                            .unwrap_or_default()
                    })
                    .collect();
                if sessions_changed(&watched_ids, &ids) {
                    watched = sessions
                        .iter()
                        .filter_map(|s| Watch::new(s, &events))
                        .collect();
                    watched_ids = ids;
                }
                let picked = pick(&manager, &sessions);
                let current = shared.lock().ok().and_then(|g| g.clone());
                let now = match (timeline_only, current) {
                    (true, Some(cur)) => picked.map(|s| with_timeline(&s, cur)),
                    _ => picked.and_then(|s| read(&s, &mut art).ok()),
                };
                if let Ok(mut slot) = shared.lock() {
                    *slot = now;
                }
                changed();
            }
            drop(watched);
        });
        Self { sender, track }
    }

    pub fn command(&self, command: Command) {
        let _ = self.sender.send(Message::Command(command));
    }
}

/// Event subscriptions of one session; released on drop.
struct Watch {
    session: Session,
    playback: i64,
    properties: i64,
    timeline: i64,
}

impl Watch {
    fn new(session: &Session, events: &Sender<Message>) -> Option<Self> {
        let on = events.clone();
        let playback = session
            .PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                let _ = on.send(Message::Changed);
                Ok(())
            }))
            .ok()?;
        let on = events.clone();
        let properties = session
            .MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                let _ = on.send(Message::Changed);
                Ok(())
            }))
            .ok()?;
        let on = events.clone();
        let timeline = session
            .TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
                let _ = on.send(Message::Timeline);
                Ok(())
            }))
            .ok()
            .unwrap_or(0);
        Some(Self {
            session: session.clone(),
            playback,
            properties,
            timeline,
        })
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.session.RemovePlaybackInfoChanged(self.playback);
        let _ = self.session.RemoveMediaPropertiesChanged(self.properties);
        if self.timeline != 0 {
            let _ = self.session.RemoveTimelinePropertiesChanged(self.timeline);
        }
    }
}

fn sessions(manager: &Manager) -> Vec<Session> {
    manager
        .GetSessions()
        .map(|all| all.into_iter().collect())
        .unwrap_or_default()
}

fn status(session: &Session) -> Option<Status> {
    session
        .GetPlaybackInfo()
        .and_then(|p| p.PlaybackStatus())
        .ok()
}

/// The playing session; if none, the one Windows considers "current".
fn pick(manager: &Manager, sessions: &[Session]) -> Option<Session> {
    sessions
        .iter()
        .find(|s| status(s) == Some(Status::Playing))
        .cloned()
        .or_else(|| manager.GetCurrentSession().ok())
}

fn send(session: &Session, command: Command) {
    if let Command::SetPlaying(want) = command {
        let explicit = if want {
            session.TryPlayAsync()
        } else {
            session.TryPauseAsync()
        };
        // Fallback: sessions that ignore the explicit command and are still in the opposite state.
        if !explicit.and_then(|op| op.get()).unwrap_or(false)
            && (status(session) == Some(Status::Playing)) != want
        {
            let _ = session.TryTogglePlayPauseAsync().and_then(|op| op.get());
        }
        return;
    }
    let _ = match command {
        Command::SetPlaying(_) => return,
        Command::Previous => session.TrySkipPreviousAsync(),
        Command::Next => session.TrySkipNextAsync(),
        Command::Seek(ms) => {
            let start = session
                .GetTimelineProperties()
                .and_then(|t| t.StartTime())
                .map(|t| t.Duration)
                .unwrap_or(0);
            let ticks = start.saturating_add((ms as i64).saturating_mul(10_000));
            session.TryChangePlaybackPositionAsync(ticks)
        }
        Command::ToggleShuffle => {
            let on = session
                .GetPlaybackInfo()
                .and_then(|p| p.IsShuffleActive())
                .and_then(|r| r.Value())
                .unwrap_or(false);
            session.TryChangeShuffleActiveAsync(!on)
        }
        Command::CycleRepeat => {
            let cur = session
                .GetPlaybackInfo()
                .and_then(|p| p.AutoRepeatMode())
                .and_then(|r| r.Value())
                .map(Repeat::from_winrt)
                .unwrap_or(Repeat::None);
            session.TryChangeAutoRepeatModeAsync(cur.next().to_winrt())
        }
    }
    .and_then(|op| op.get());
}

/// (duration, position) in ms from the session timeline.
fn timeline(session: &Session, playing: bool) -> (u64, u64) {
    session
        .GetTimelineProperties()
        .ok()
        .map(|tl| {
            let start = tl.StartTime().map(|t| t.Duration).unwrap_or(0);
            let end = tl.EndTime().map(|t| t.Duration).unwrap_or(0);
            let pos = tl.Position().map(|t| t.Duration).unwrap_or(start);
            let dur = (end - start).max(0) as u64 / 10_000;
            let mut cur = (pos - start).max(0) as u64 / 10_000;
            // The position is valid at LastUpdatedTime, not at read time; many players rarely refresh it,
            // so add its age while playing.
            let at = tl.LastUpdatedTime().map(|t| t.UniversalTime).unwrap_or(0);
            if playing && at > 0 {
                let age = (filetime_now() - at).max(0) as u64 / 10_000;
                if age < dur {
                    cur += age;
                }
            }
            (dur, cur.min(dur))
        })
        .unwrap_or((0, 0))
}

/// Light path for timeline events: only position/duration/play state are updated.
fn with_timeline(session: &Session, mut track: Track) -> Track {
    track.playing = status(session) == Some(Status::Playing);
    let (duration_ms, position_ms) = timeline(session, track.playing);
    track.duration_ms = duration_ms;
    track.position_ms = position_ms;
    // SAFETY: no preconditions.
    track.updated_ms = unsafe { GetTickCount64() };
    track
}

/// Length of the settle window after a user command.
pub const SETTLE_MS: u64 = 1500;
/// Position difference (ms) still considered a match for a seek result.
const SEEK_TOLERANCE_MS: u64 = 2500;

enum Intent {
    Play(bool),
    Seek { target: u64, at: u64 },
}

struct Window {
    intent: Intent,
    until: u64,
    title: String,
}

/// Settle window: right after the user plays, pauses or seeks, SMTC reports that contradict the intent
/// (remote players often alternate stale state/position) are ignored until a matching report arrives or
/// 1.5 s pass. Outside the window the display follows reports fully. Pure logic: the caller supplies the
/// time.
#[derive(Default)]
pub struct Settle {
    window: Option<Window>,
}

impl Settle {
    /// The user asked to play or pause.
    pub fn play(&mut self, want: bool, title: &str, now: u64) {
        self.window = Some(Window {
            intent: Intent::Play(want),
            until: now + SETTLE_MS,
            title: title.to_owned(),
        });
    }

    /// The user asked for position `target` (ms).
    pub fn seek(&mut self, target: u64, title: &str, now: u64) {
        self.window = Some(Window {
            intent: Intent::Seek { target, at: now },
            until: now + SETTLE_MS,
            title: title.to_owned(),
        });
    }

    /// Song changed / command without a window.
    pub fn clear(&mut self) {
        self.window = None;
    }

    /// Track to display for report `report` at time `now`.
    pub fn apply(&mut self, mut report: Track, now: u64) -> Track {
        let Some(w) = &self.window else {
            return report;
        };
        let other_track = !report.title.is_empty() && report.title != w.title;
        let matches = match w.intent {
            Intent::Play(want) => report.playing == want,
            Intent::Seek { target, at } => {
                let expect = if report.playing {
                    target.saturating_add(now.saturating_sub(at))
                } else {
                    target
                };
                report.position_at(now).abs_diff(expect) <= SEEK_TOLERANCE_MS
            }
        };
        if now >= w.until || other_track || matches {
            self.window = None;
            return report;
        }
        match w.intent {
            Intent::Play(want) => report.playing = want,
            Intent::Seek { target, at } => {
                report.position_ms = target;
                report.updated_ms = at;
            }
        }
        report
    }
}

fn read(session: &Session, cache: &mut ArtCache) -> Result<Track> {
    let properties = session.TryGetMediaPropertiesAsync()?.get()?;
    let key = ArtKey {
        artist: properties.Artist()?.to_string(),
        title: properties.Title()?.to_string(),
        album: properties
            .AlbumTitle()
            .map(|a| a.to_string())
            .unwrap_or_default(),
    };
    if needs_art_decode(cache, &key) {
        let same = cache.key.as_ref() == Some(&key);
        let decoded = properties
            .Thumbnail()
            .and_then(|t| t.OpenReadAsync()?.get())
            .and_then(|stream| decode(&stream.cast()?))
            .ok()
            .map(Arc::new);
        cache.misses = if same && decoded.is_none() {
            cache.misses.saturating_add(1)
        } else {
            0
        };
        cache.art = decoded;
        cache.key = Some(key);
    }
    // Reusing the same Arc keeps the pill's bitmap brush and tint keys unchanged.
    let art = cache.art.clone();
    let info = session.GetPlaybackInfo().ok();
    let playing = info
        .as_ref()
        .and_then(|p| p.PlaybackStatus().ok())
        .is_some_and(|s| s == Status::Playing);
    let controls = info.as_ref().and_then(|p| p.Controls().ok());
    let can_shuffle = controls
        .as_ref()
        .and_then(|c| c.IsShuffleEnabled().ok())
        .unwrap_or(false);
    let can_repeat = controls
        .as_ref()
        .and_then(|c| c.IsRepeatEnabled().ok())
        .unwrap_or(false);
    let shuffle = info
        .as_ref()
        .and_then(|p| p.IsShuffleActive().ok())
        .and_then(|r| r.Value().ok())
        .unwrap_or(false);
    let repeat = info
        .as_ref()
        .and_then(|p| p.AutoRepeatMode().ok())
        .and_then(|r| r.Value().ok())
        .map(Repeat::from_winrt)
        .unwrap_or(Repeat::None);
    let (duration_ms, position_ms) = timeline(session, playing);
    let can_seek = duration_ms > 0
        && controls
            .as_ref()
            .and_then(|c| c.IsPlaybackPositionEnabled().ok())
            .unwrap_or(false);
    // SAFETY: no preconditions.
    let updated_ms = unsafe { GetTickCount64() };
    Ok(Track {
        title: properties.Title()?.to_string(),
        artist: properties.Artist()?.to_string(),
        playing,
        art,
        duration_ms,
        position_ms,
        updated_ms,
        can_seek,
        can_shuffle,
        shuffle,
        can_repeat,
        repeat,
    })
}

fn decode(stream: &IRandomAccessStream) -> Result<Vec<u8>> {
    // SAFETY: WIC objects are used only on this thread; the buffer is ART×ART×4.
    unsafe {
        let stream: IStream = CreateStreamOverRandomAccessStream(stream)?;
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let decoder =
            wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let scaler = wic.CreateBitmapScaler()?;
        scaler.Initialize(
            &decoder.GetFrame(0)?,
            ART,
            ART,
            WICBitmapInterpolationModeFant,
        )?;
        let converter = wic.CreateFormatConverter()?;
        converter.Initialize(
            &scaler,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let mut pixels = vec![0u8; (ART * ART * 4) as usize];
        converter.CopyPixels(std::ptr::null(), ART * 4, &mut pixels)?;
        Ok(pixels)
    }
}

/// Equalizer color from the album art: an average biased toward colorful pixels, brightened, then mixed
/// with a little white so it stays readable on black. No visible pixels: white.
pub fn tint(bgra: &[u8]) -> Rgb {
    let (mut sum, mut weight) = ([0.0f32; 3], 0.0f32);
    for &[b, g, r, a] in bgra.as_chunks::<4>().0.iter().step_by(3) {
        let (b, g, r) = (b as f32, g as f32, r as f32);
        if a < 128 {
            continue;
        }
        let w = r.max(g).max(b) - r.min(g).min(b) + 8.0;
        sum = [sum[0] + r * w, sum[1] + g * w, sum[2] + b * w];
        weight += w;
    }
    if weight == 0.0 {
        return Rgb(255, 255, 255);
    }
    let avg = sum.map(|c| c / weight);
    let brighten = 235.0 / avg.iter().fold(1.0f32, |m, c| m.max(*c));
    let c = avg.map(|c| (c * brighten * 0.75 + 255.0 * 0.25).round().min(255.0) as u8);
    Rgb(c[0], c[1], c[2])
}

#[cfg(test)]
mod tests {
    fn trk(title: &str, playing: bool, pos: u64, updated: u64) -> Track {
        Track {
            title: title.into(),
            playing,
            duration_ms: 200_000,
            position_ms: pos,
            updated_ms: updated,
            ..Default::default()
        }
    }

    #[test]
    fn pause_ignores_stale_playing_then_accepts_paused() {
        let mut s = Settle::default();
        s.play(false, "a", 1000);
        assert!(
            !s.apply(trk("a", true, 5000, 1100), 1100).playing,
            "niat dipertahankan"
        );
        assert!(!s.apply(trk("a", true, 5000, 1300), 1300).playing);
        assert!(
            !s.apply(trk("a", false, 5000, 1500), 1500).playing,
            "cocok, jendela tutup"
        );
        // Once closed, flapping follows the reports.
        assert!(s.apply(trk("a", true, 5000, 1600), 1600).playing);
    }

    #[test]
    fn play_window_expires_after_1500ms() {
        let mut s = Settle::default();
        s.play(true, "a", 1000);
        assert!(s.apply(trk("a", false, 0, 1500), 1500).playing);
        assert!(
            !s.apply(trk("a", false, 0, 2500), 2500).playing,
            "kadaluarsa: ikuti laporan"
        );
        assert!(!s.apply(trk("a", false, 0, 2600), 2600).playing);
    }

    #[test]
    fn seek_ignores_alternating_old_positions_until_match() {
        let mut s = Settle::default();
        s.seek(48_600, "a", 10_000);
        let r = s.apply(trk("a", true, 24_300, 10_200), 10_200);
        assert_eq!(
            r.position_at(10_200),
            48_600 + 200,
            "posisi niat + waktu berlalu"
        );
        let r = s.apply(trk("a", true, 161_200, 10_500), 10_500);
        assert_eq!(r.position_at(10_500), 48_600 + 500);
        let r = s.apply(trk("a", true, 49_000, 10_700), 10_700);
        assert_eq!(r.position_ms, 49_000, "cocok: laporan dipakai");
        let r = s.apply(trk("a", true, 161_200, 10_800), 10_800);
        assert_eq!(r.position_ms, 161_200, "jendela sudah tutup");
    }

    #[test]
    fn seek_while_paused_does_not_add_elapsed_time() {
        let mut s = Settle::default();
        s.seek(30_000, "a", 5000);
        let r = s.apply(trk("a", false, 90_000, 5400), 5400);
        assert_eq!(r.position_at(6000), 30_000);
        let r = s.apply(trk("a", false, 31_000, 5600), 5600);
        assert_eq!(r.position_ms, 31_000);
    }

    #[test]
    fn seek_window_expires() {
        let mut s = Settle::default();
        s.seek(30_000, "a", 5000);
        let r = s.apply(trk("a", true, 90_000, 6600), 6600);
        assert_eq!(r.position_ms, 90_000);
    }

    #[test]
    fn next_previous_clear_window_and_track_change_closes_it() {
        let mut s = Settle::default();
        s.play(false, "a", 0);
        s.clear();
        assert!(s.apply(trk("b", true, 0, 100), 100).playing);
        s.seek(30_000, "a", 0);
        let r = s.apply(trk("b", true, 1000, 100), 100);
        assert_eq!(r.position_ms, 1000, "lagu lain: laporan dipakai");
    }

    #[test]
    fn second_command_replaces_first_window() {
        let mut s = Settle::default();
        s.play(false, "a", 0);
        s.play(true, "a", 400);
        assert!(s.apply(trk("a", false, 0, 500), 500).playing);
        // The first window expired at 1500, the second still holds until 1900.
        assert!(s.apply(trk("a", false, 0, 1600), 1600).playing);
        assert!(!s.apply(trk("a", false, 0, 2000), 2000).playing);
    }

    use super::*;

    fn image(b: u8, g: u8, r: u8) -> Vec<u8> {
        [b, g, r, 255].repeat(64)
    }

    #[test]
    fn tint_keeps_hue_and_brightens() {
        let Rgb(r, g, b) = tint(&image(10, 10, 90));
        assert!(r > 200 && g < 100 && b < 100, "{r} {g} {b}");
        let Rgb(r, g, b) = tint(&image(20, 20, 20));
        assert!(r == g && g == b && r > 200, "abu-abu gelap jadi terang");
        assert_eq!(tint(&[]), Rgb(255, 255, 255));
        assert_eq!(tint(&[0, 0, 0, 0].repeat(16)), Rgb(255, 255, 255));
    }

    #[test]
    fn tint_prefers_colour_over_grey() {
        // Half gray, half blue: the result stays bluish.
        let mut px = image(128, 128, 128);
        px.extend(image(200, 40, 0));
        let Rgb(r, _, b) = tint(&px);
        assert!(b > r + 60, "{r} {b}");
    }

    #[test]
    fn time_format_and_interpolation() {
        assert_eq!(format_time(0), "0:00");
        assert_eq!(format_time(5_900), "0:05");
        assert_eq!(format_time(83_000), "1:23");
        assert_eq!(format_time(3_725_000), "1:02:05");
        assert_eq!(Repeat::None.next(), Repeat::List);
        assert_eq!(Repeat::List.next(), Repeat::Track);
        assert_eq!(Repeat::Track.next(), Repeat::None);

        let playing = Track {
            playing: true,
            duration_ms: 120_000,
            position_ms: 10_000,
            updated_ms: 1000,
            ..Default::default()
        };
        assert_eq!(playing.position_at(3500), 12_500);
        assert_eq!(playing.position_at(500_000), 120_000);
        let paused = Track {
            playing: false,
            ..playing
        };
        assert_eq!(paused.position_at(3500), 10_000);
    }
}

#[cfg(test)]
mod art_tests {
    use super::*;

    fn key(t: &str) -> ArtKey {
        ArtKey {
            artist: "A".into(),
            title: t.into(),
            album: "X".into(),
        }
    }

    #[test]
    fn same_track_with_art_is_not_decoded_again() {
        let cache = ArtCache {
            key: Some(key("lagu")),
            art: Some(Arc::new(vec![1])),
            misses: 0,
        };
        assert!(!needs_art_decode(&cache, &key("lagu")));
        assert!(needs_art_decode(&cache, &key("lagu lain")));
        assert!(needs_art_decode(&ArtCache::default(), &key("lagu")));
    }

    #[test]
    fn missing_art_is_retried_a_few_times_then_given_up() {
        let mut cache = ArtCache {
            key: Some(key("lagu")),
            art: None,
            misses: 0,
        };
        assert!(needs_art_decode(&cache, &key("lagu")));
        cache.misses = ART_RETRIES;
        assert!(!needs_art_decode(&cache, &key("lagu")));
        // A new song is always tried.
        assert!(needs_art_decode(&cache, &key("baru")));
    }

    #[test]
    fn subscriptions_only_change_with_the_session_list() {
        let a = vec!["x".to_string(), "y".to_string()];
        assert!(!sessions_changed(&a, &a.clone()));
        assert!(sessions_changed(&a, &["x".to_string()]));
        assert!(sessions_changed(&[], &a));
    }
}
