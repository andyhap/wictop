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
use windows::Storage::Streams::IRandomAccessStream;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, IStream, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::WinRT::CreateStreamOverRandomAccessStream;

use crate::config::Rgb;

/// Sisi sampul album yang disimpan (piksel).
pub const ART: u32 = 128;

#[derive(Clone, Default)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    /// BGRA premultiplied ART×ART.
    pub art: Option<Arc<Vec<u8>>>,
}

#[derive(Clone, Copy)]
pub enum Command {
    Previous,
    PlayPause,
    Next,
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
        Some(Self {
            session: session.clone(),
            playback,
            properties,
        })
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.session.RemovePlaybackInfoChanged(self.playback);
        let _ = self.session.RemoveMediaPropertiesChanged(self.properties);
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
    Ok(Track {
        title: properties.Title()?.to_string(),
        artist: properties.Artist()?.to_string(),
        playing: status(session) == Some(Status::Playing),
        art,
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
}
