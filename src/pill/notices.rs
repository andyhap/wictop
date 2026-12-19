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

/// Status izin Windows Notification Listener.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum NoticeAccess {
    #[default]
    Unknown,
    Allowed,
    Denied,
}

/// Satu entri notifikasi lengkap untuk Notification Center.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoticeItem {
    pub id: u32,
    pub app: String,
    pub title: String,
    pub body: String,
    pub time: i64,
}

#[derive(Clone, Debug, Default)]
pub struct NoticeSnapshot {
    pub access: NoticeAccess,
    pub items: Vec<NoticeItem>,
}

static SNAPSHOT: Mutex<NoticeSnapshot> = Mutex::new(NoticeSnapshot {
    access: NoticeAccess::Unknown,
    items: Vec::new(),
});

/// Ambil salinan daftar notifikasi terbaru untuk Notification Center (tanpa memblokir UI).
pub fn snapshot() -> NoticeSnapshot {
    SNAPSHOT.lock().map(|g| g.clone()).unwrap_or_default()
}

/// Hapus satu notifikasi dari Windows Action Center secara asinkron.
pub fn dismiss(id: u32) {
    if let Ok(mut g) = SNAPSHOT.lock() {
        g.items.retain(|n| n.id != id);
    }
    let _ = std::thread::Builder::new()
        .name("wictop-notif-dismiss".into())
        .spawn(move || {
            // SAFETY: COM multithreaded untuk WinRT di thread pekerja.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            if let Ok(listener) = Listener::Current() {
                let _ = listener.RemoveNotification(id);
            }
        });
}

/// Hapus semua notifikasi dari Windows Action Center secara asinkron.
pub fn clear_all() {
    if let Ok(mut g) = SNAPSHOT.lock() {
        g.items.clear();
    }
    let _ = std::thread::Builder::new()
        .name("wictop-notif-clear".into())
        .spawn(move || {
            // SAFETY: COM multithreaded untuk WinRT di thread pekerja.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            if let Ok(listener) = Listener::Current() {
                let _ = listener.ClearNotifications();
            }
        });
}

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
            let listener = match access() {
                Ok(l) => {
                    if let Ok(mut g) = SNAPSHOT.lock() {
                        g.access = NoticeAccess::Allowed;
                    }
                    l
                }
                Err(_) => {
                    if let Ok(mut g) = SNAPSHOT.lock() {
                        g.access = NoticeAccess::Denied;
                    }
                    return;
                }
            };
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
                    let mut items: Vec<NoticeItem> = all.iter().filter_map(read_item).collect();
                    items.sort_by_key(|a| std::cmp::Reverse(a.time));
                    if let Ok(mut g) = SNAPSHOT.lock() {
                        g.access = NoticeAccess::Allowed;
                        g.items = items;
                    }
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
    let item = read_item(n).ok_or_else(windows::core::Error::empty)?;
    Ok(Notice {
        title: item.title,
        body: if item.body.is_empty() {
            item.app
        } else {
            item.body
        },
    })
}

fn read_item(n: &UserNotification) -> Option<NoticeItem> {
    let id = n.Id().ok()?;
    let time = n.CreationTime().map(|t| t.UniversalTime).unwrap_or(0);
    let app = n
        .AppInfo()
        .and_then(|a| a.DisplayInfo()?.DisplayName())
        .map(|s| s.to_string())
        .unwrap_or_else(|_| "Notification".into());
    let texts: Vec<String> = n
        .Notification()
        .ok()?
        .Visual()
        .ok()?
        .GetBinding(&KnownNotificationBindings::ToastGeneric().ok()?)
        .ok()?
        .GetTextElements()
        .ok()?
        .into_iter()
        .filter_map(|t| t.Text().ok())
        .map(|t| t.to_string())
        .collect();
    let (title, body) = match texts.split_first() {
        Some((title, rest)) => (title.clone(), rest.join(" ")),
        None => (app.clone(), String::new()),
    };
    Some(NoticeItem {
        id,
        app,
        title,
        body,
        time,
    })
}
