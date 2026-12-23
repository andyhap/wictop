//! Notifikasi Windows lewat UserNotificationListener. Event-nya tidak tersedia untuk exe biasa (tanpa
//! paket MSIX) dan mengambil daftarnya lewat RPC cukup mahal, jadi yang dicek tiap detik hanya penghitung
//! perubahan SQLite milik database notifikasi (48 byte); daftar diambil kalau penghitung itu berubah.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows::core::{Interface, Result};
use windows::Win32::System::WinRT::CreateStreamOverRandomAccessStream;

use crate::system::tray::TrayIcon;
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
    /// Logo aplikasi pengirim (dari Windows, di-cache per aplikasi).
    pub icon: Option<TrayIcon>,
}

/// Ukuran logo aplikasi hasil decode (ikon kartu 34 pt hingga skala 150%).
pub const LOGO_PX: u32 = 56;

/// Logo per aplikasi (kunci AppUserModelId/nama); `None` = sudah dicoba dan tidak ada.
/// Batas jumlah logo yang disimpan.
const LOGOS_MAX: usize = 128;
static LOGOS: Mutex<Option<HashMap<String, Option<TrayIcon>>>> = Mutex::new(None);
/// Logo daftar notifikasi baru dimuat setelah Notification Center pertama kali dibuka: memuat ikon
/// shell menarik DLL shell/codec (~5 MB privat) yang tidak perlu selama NC belum pernah dilihat.
static WANT_LOGOS: AtomicBool = AtomicBool::new(false);
/// Minta pembaca membaca ulang daftar segera (tanpa menunggu perubahan database).
static FORCE_READ: AtomicBool = AtomicBool::new(false);

/// Dipanggil saat Notification Center dibuka.
pub fn want_logos() {
    if !WANT_LOGOS.swap(true, Ordering::Relaxed) {
        FORCE_READ.store(true, Ordering::Relaxed);
    }
}

fn logo(n: &UserNotification, fallback_key: &str) -> Option<TrayIcon> {
    let info = n.AppInfo().ok()?;
    let key = info
        .AppUserModelId()
        .map(|s| s.to_string())
        .unwrap_or_else(|_| fallback_key.to_string());
    if let Some(hit) = LOGOS
        .lock()
        .ok()?
        .get_or_insert_with(HashMap::new)
        .get(&key)
    {
        return hit.clone();
    }
    let size = windows::Foundation::Size {
        Width: LOGO_PX as f32,
        Height: LOGO_PX as f32,
    };
    // Ikon shell dulu (berlaku juga untuk aplikasi Win32 seperti Discord/PowerShell yang tidak
    // punya logo paket), lalu logo paket sebagai cadangan.
    let icon = crate::system::tray::shell_app_icon(&key, LOGO_PX).or_else(|| {
        info.DisplayInfo()
            .and_then(|d| d.GetLogo(size))
            .and_then(|r| r.OpenReadAsync()?.get())
            .ok()
            .and_then(|s| {
                let s: windows::Storage::Streams::IRandomAccessStream = s.cast().ok()?;
                // SAFETY: COM sudah aktif di thread pembaca notifikasi.
                let stream = unsafe { CreateStreamOverRandomAccessStream(&s) }.ok()?;
                crate::system::tray::decode_istream(&stream, LOGO_PX)
            })
    });
    if let Ok(mut g) = LOGOS.lock() {
        let map = g.get_or_insert_with(HashMap::new);
        if map.len() >= LOGOS_MAX {
            map.clear(); // dibangun ulang saat dibutuhkan
        }
        map.insert(key, icon.clone());
    }
    icon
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
/// Tanpa penghitung dan daftar tak berubah beberapa kali berturut-turut: jarangkan polling.
const BLIND_IDLE_TICKS: u32 = 6;
const BLIND_IDLE_AFTER: u32 = 5;

/// Thread pembaca tidur di sini (bukan sleep 1 detik) selama notifikasi dimatikan.
static PARK: (Mutex<()>, std::sync::Condvar) = (Mutex::new(()), std::sync::Condvar::new());

/// Jarak (dalam TICK) sampai pembacaan paksa berikutnya.
fn due_ticks(has_counter: bool, unchanged_reads: u32) -> u32 {
    if has_counter {
        FALLBACK_TICKS
    } else if unchanged_reads >= BLIND_IDLE_AFTER {
        BLIND_IDLE_TICKS
    } else {
        BLIND_TICKS
    }
}

#[derive(Clone, Default)]
pub struct Notice {
    pub title: String,
    pub body: String,
    /// Nama aplikasi pengirim (kosong kalau tidak diketahui).
    pub app: String,
    /// Logo aplikasi pengirim.
    pub icon: Option<TrayIcon>,
}

pub struct Notices {
    pub latest: Arc<Mutex<Notice>>,
    pub active: Arc<AtomicBool>,
}

impl Notices {
    /// Nyalakan/matikan; saat dimatikan thread pembaca tidur total sampai dinyalakan lagi.
    pub fn set_active(&self, on: bool) {
        self.active.store(on, Ordering::Relaxed);
        let _g = PARK.0.lock().unwrap_or_else(|e| e.into_inner());
        PARK.1.notify_all();
    }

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
            let mut unchanged = 0u32;
            loop {
                if !on.load(Ordering::Relaxed) {
                    // Dimatikan: tidur sampai `set_active(true)`; yang lama tidak diputar ulang.
                    seen = None;
                    let g = PARK.0.lock().unwrap_or_else(|e| e.into_inner());
                    drop(
                        PARK.1
                            .wait_while(g, |_| !on.load(Ordering::Relaxed))
                            .unwrap_or_else(|e| e.into_inner()),
                    );
                    last = None;
                    unchanged = 0;
                }
                let now = index.as_deref().and_then(read_counter);
                let due = due_ticks(now.is_some(), unchanged);
                ticks += 1;
                if now == last
                    && ticks < due
                    && seen.is_some()
                    && !FORCE_READ.swap(false, Ordering::Relaxed)
                {
                    std::thread::sleep(TICK);
                    continue;
                }
                (last, ticks) = (now, 0);
                if let Ok(list) = listener
                    .GetNotificationsAsync(NotificationKinds::Toast)
                    .and_then(|op| op.get())
                {
                    let all: Vec<UserNotification> = list.into_iter().collect();
                    let mut items: Vec<NoticeItem> = all
                        .iter()
                        .filter_map(|n| read_item(n, WANT_LOGOS.load(Ordering::Relaxed)))
                        .collect();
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
                    unchanged = if seen.as_ref() == Some(&ids) {
                        unchanged + 1
                    } else {
                        0
                    };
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
    // Banner notch selalu memakai logo.
    let item = read_item(n, true).ok_or_else(windows::core::Error::empty)?;
    Ok(Notice {
        title: item.title,
        body: if item.body.is_empty() {
            item.app.clone()
        } else {
            item.body
        },
        app: item.app,
        icon: item.icon,
    })
}

fn read_item(n: &UserNotification, with_logo: bool) -> Option<NoticeItem> {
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
    let icon = if with_logo { logo(n, &app) } else { None };
    Some(NoticeItem {
        id,
        app,
        title,
        body,
        time,
        icon,
    })
}

#[cfg(test)]
mod poll_tests {
    use super::*;

    #[test]
    fn polling_backs_off_only_without_a_counter() {
        assert_eq!(due_ticks(true, 0), FALLBACK_TICKS);
        assert_eq!(due_ticks(true, 99), FALLBACK_TICKS);
        assert_eq!(due_ticks(false, 0), BLIND_TICKS);
        assert_eq!(due_ticks(false, BLIND_IDLE_AFTER), BLIND_IDLE_TICKS);
    }
}
