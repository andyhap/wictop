//! Musik yang sedang diputar, dari kontrol media Windows. Thread sendiri, digerakkan event.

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

/// Sisi sampul album yang disimpan (piksel).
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
    /// BGRA premultiplied ART×ART.
    pub art: Option<Arc<Vec<u8>>>,
    /// Durasi & posisi (ms), serta stempel GetTickCount64 saat dibaca untuk interpolasi halus.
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
    /// Posisi saat ini (ms), diinterpolasi hanya bila sedang diputar.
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

/// Waktu sekarang dalam satuan `Windows.Foundation.DateTime` (100 ns sejak 1601).
fn filetime_now() -> i64 {
    const UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;
    let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    UNIX_EPOCH_TICKS + unix.map_or(0, |d| (d.as_nanos() / 100) as i64)
}

/// Format milidetik ke "m:ss" (atau "h:mm:ss" bila >= 1 jam).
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
    PlayPause,
    Next,
    Seek(u64),
    ToggleShuffle,
    CycleRepeat,
}

enum Message {
    Changed,
    Command(Command),
}

pub struct Media {
    sender: Sender<Message>,
    pub track: Arc<Mutex<Option<Track>>>,
}

impl Media {
    /// `changed` dipanggil dari thread pekerja setiap kali `track` diperbarui.
    pub fn start(changed: impl Fn() + Send + 'static) -> Self {
        let (sender, receiver) = channel::<Message>();
        let track = Arc::new(Mutex::new(None));
        let (shared, events) = (track.clone(), sender.clone());
        std::thread::spawn(move || {
            // SAFETY: inisialisasi COM untuk thread ini.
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
            let _ = events.send(Message::Changed);
            while let Ok(first) = receiver.recv() {
                // Satu jeda pendek menggabungkan rentetan event jadi satu pembacaan.
                let mut pending = vec![first];
                std::thread::sleep(Duration::from_millis(50));
                pending.extend(receiver.try_iter());
                let sessions = sessions(&manager);
                for message in &pending {
                    if let (Message::Command(c), Some(s)) = (message, pick(&manager, &sessions)) {
                        send(&s, *c);
                    }
                }
                watched = sessions
                    .iter()
                    .filter_map(|s| Watch::new(s, &events))
                    .collect();
                let now = pick(&manager, &sessions).and_then(|s| read(&s).ok());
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

/// Langganan event satu sesi; dilepas saat di-drop.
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
                let _ = on.send(Message::Changed);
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

/// Yang sedang diputar; kalau tidak ada, sesi "aktif" versi Windows.
fn pick(manager: &Manager, sessions: &[Session]) -> Option<Session> {
    sessions
        .iter()
        .find(|s| status(s) == Some(Status::Playing))
        .cloned()
        .or_else(|| manager.GetCurrentSession().ok())
}

fn send(session: &Session, command: Command) {
    let _ = match command {
        Command::Previous => session.TrySkipPreviousAsync(),
        Command::PlayPause => session.TryTogglePlayPauseAsync(),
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

fn read(session: &Session) -> Result<Track> {
    let properties = session.TryGetMediaPropertiesAsync()?.get()?;
    let art = properties
        .Thumbnail()
        .and_then(|t| t.OpenReadAsync()?.get())
        .and_then(|stream| decode(&stream.cast()?))
        .ok()
        .map(Arc::new);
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
    let (duration_ms, position_ms) = session
        .GetTimelineProperties()
        .ok()
        .map(|tl| {
            let start = tl.StartTime().map(|t| t.Duration).unwrap_or(0);
            let end = tl.EndTime().map(|t| t.Duration).unwrap_or(0);
            let pos = tl.Position().map(|t| t.Duration).unwrap_or(start);
            let dur = (end - start).max(0) as u64 / 10_000;
            let mut cur = (pos - start).max(0) as u64 / 10_000;
            // Posisi berlaku pada LastUpdatedTime, bukan saat dibaca; banyak pemutar jarang
            // memperbaruinya, jadi tambahkan umurnya selama diputar.
            let at = tl.LastUpdatedTime().map(|t| t.UniversalTime).unwrap_or(0);
            if playing && at > 0 {
                let age = (filetime_now() - at).max(0) as u64 / 10_000;
                if age < dur {
                    cur += age;
                }
            }
            (dur, cur.min(dur))
        })
        .unwrap_or((0, 0));
    let can_seek = duration_ms > 0
        && controls
            .as_ref()
            .and_then(|c| c.IsPlaybackPositionEnabled().ok())
            .unwrap_or(false);
    // SAFETY: tanpa prasyarat.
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
    // SAFETY: objek WIC dipakai hanya di thread ini; buffer seukuran ART×ART×4.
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

/// Warna equalizer dari sampul: rata-rata yang condong ke piksel berwarna, dicerahkan, lalu dicampur
/// sedikit putih supaya tetap terbaca di atas hitam. Tanpa piksel yang terlihat: putih.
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
        // Setengah abu-abu, setengah biru: hasilnya tetap kebiruan.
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
