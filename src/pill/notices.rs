//! Notifikasi Windows lewat UserNotificationListener. Event-nya tidak tersedia untuk exe biasa (tanpa
//! paket MSIX) dan mengambil daftarnya lewat RPC cukup mahal, jadi yang dicek tiap detik hanya penghitung
//! perubahan SQLite milik database notifikasi (48 byte); daftar diambil kalau penghitung itu berubah.

use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows::core::Result;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::UI::Notifications::Management::{
    UserNotificationListener as Listener, UserNotificationListenerAccessStatus as Access,
};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds, UserNotification};

const TICK: Duration = Duration::from_secs(1);
/// Tetap ambil daftar sesekali, kalau-kalau penghitungnya tidak berubah atau tidak terbaca.
const FALLBACK_TICKS: u32 = 30;
/// Tanpa penghitung: polling biasa.
const BLIND_TICKS: u32 = 3;

#[derive(Clone, Default)]
pub struct Notice {
    pub title: String,
    pub body: String,
}

pub struct Notices {
    pub latest: Arc<Mutex<Notice>>,
    pub active: Arc<AtomicBool>,
}

impl Notices {
    pub fn start(arrived: impl Fn() + Send + 'static) -> Self {
        let latest = Arc::new(Mutex::new(Notice::default()));
        let active = Arc::new(AtomicBool::new(true));
        let (slot, on) = (latest.clone(), active.clone());
        std::thread::spawn(move || {
            // SAFETY: inisialisasi COM untuk thread ini.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            let Ok(listener) = access() else { return };
            let mut seen: Option<HashSet<u32>> = None;
            let index = index_path();
            let mut last: Option<[u8; 48]> = None;
            let mut ticks = 0;
            loop {
                let now = index.as_deref().and_then(read_counter);
                let due = if now.is_some() {
                    FALLBACK_TICKS
                } else {
                    BLIND_TICKS
                };
                ticks += 1;
                if now == last && ticks < due && seen.is_some() {
                    std::thread::sleep(TICK);
                    continue;
                }
                (last, ticks) = (now, 0);
                if !on.load(Ordering::Relaxed) {
                    seen = None; // saat dinyalakan lagi, yang lama tidak diputar ulang
                } else if let Ok(list) = listener
                    .GetNotificationsAsync(NotificationKinds::Toast)
                    .and_then(|op| op.get())
                {
                    let all: Vec<UserNotification> = list.into_iter().collect();
                    let ids: HashSet<u32> = all.iter().filter_map(|n| n.Id().ok()).collect();
                    let newest = all
                        .iter()
                        .filter(|n| {
                            seen.as_ref()
                                .is_some_and(|s| n.Id().is_ok_and(|id| !s.contains(&id)))
                        })
                        .max_by_key(|n| n.CreationTime().map(|t| t.UniversalTime).unwrap_or(0));
                    if let Some(notice) = newest.and_then(|n| read(n).ok()) {
                        if let Ok(mut slot) = slot.lock() {
                            *slot = notice;
                        }
                        arrived();
                    }
                    seen = Some(ids);
                }
                std::thread::sleep(TICK);
            }
        });
        Self { latest, active }
    }
}

fn index_path() -> Option<PathBuf> {
    let base = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
    Some(base.join(r"Microsoft\Windows\Notifications\wpndatabase.db-shm"))
}

/// Header indeks WAL: berubah pada setiap transaksi. Hanya dibaca, tanpa kunci.
fn read_counter(path: &std::path::Path) -> Option<[u8; 48]> {
    let mut header = [0; 48];
    File::open(path).ok()?.read_exact(&mut header).ok()?;
    Some(header)
}

fn access() -> Result<Listener> {
    let listener = Listener::Current()?;
    let mut status = listener.GetAccessStatus()?;
    if status == Access::Unspecified {
        status = listener.RequestAccessAsync()?.get()?;
    }
    if status == Access::Allowed {
        Ok(listener)
    } else {
        Err(windows::core::Error::empty())
    }
}

/// Teks pertama jadi judul, sisanya isi. Tanpa teks: nama aplikasinya.
fn read(n: &UserNotification) -> Result<Notice> {
    let app = n
        .AppInfo()
        .and_then(|a| a.DisplayInfo()?.DisplayName())
        .map(|s| s.to_string())
        .unwrap_or_default();
    let texts: Vec<String> = n
        .Notification()?
        .Visual()?
        .GetBinding(&KnownNotificationBindings::ToastGeneric()?)?
        .GetTextElements()?
        .into_iter()
        .filter_map(|t| t.Text().ok())
        .map(|t| t.to_string())
        .collect();
    Ok(match texts.split_first() {
        Some((title, rest)) => Notice {
            title: title.clone(),
            body: if rest.is_empty() { app } else { rest.join(" ") },
        },
        None => Notice {
            title: app,
            body: String::new(),
        },
    })
}
