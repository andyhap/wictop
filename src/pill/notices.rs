//! Notifikasi Windows lewat UserNotificationListener. Event-nya tidak tersedia untuk exe biasa (tanpa
//! paket MSIX) dan mengambil daftarnya lewat RPC cukup mahal, jadi yang dicek tiap detik hanya penghitung
//! perubahan SQLite milik database notifikasi (48 byte); daftar diambil kalau penghitung itu berubah.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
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

/// Kunci stabil sebuah notifikasi: Id Windows (bisa dipakai ulang), waktu pembuatan, dan hash
/// identitas aplikasi (bukan nama). Dua notifikasi berbeda hampir pasti punya kunci berbeda.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct NoticeKey {
    pub id: u32,
    pub time: i64,
    pub app: u64,
}

/// Batas atas himpunan kunci yang sudah dibersihkan pengguna.
const DISMISSED_MAX: usize = 2000;
/// Kunci dibuang setelah sekian bacaan berturut-turut tidak lagi muncul di daftar Windows.
const DISMISSED_PRUNE_AFTER: u32 = 3;

/// Notifikasi yang sudah dibersihkan pengguna (hanya di RAM). Windows kadang tetap menyimpannya
/// (Clear/Remove gagal diam-diam), jadi setiap bacaan disaring dengan himpunan ini.
#[derive(Default)]
pub struct Dismissed {
    /// Kunci -> jumlah bacaan berturut-turut tanpa kunci itu.
    missed: HashMap<NoticeKey, u32>,
    /// Urutan masuk, untuk membuang yang tertua saat penuh.
    order: std::collections::VecDeque<NoticeKey>,
}

impl Dismissed {
    pub fn add(&mut self, key: NoticeKey) {
        if self.missed.insert(key, 0).is_none() {
            self.order.push_back(key);
            while self.order.len() > DISMISSED_MAX {
                if let Some(old) = self.order.pop_front() {
                    self.missed.remove(&old);
                }
            }
        }
    }

    pub fn contains(&self, key: &NoticeKey) -> bool {
        self.missed.contains_key(key)
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.missed.len()
    }

    /// Setelah satu bacaan: `present` = kunci semua notifikasi yang Windows kembalikan. Kunci yang
    /// sudah beberapa bacaan tidak ada lagi dibuang (Windows benar-benar menghapusnya).
    pub fn prune(&mut self, present: &HashSet<NoticeKey>) {
        let mut gone = Vec::new();
        for (key, missed) in self.missed.iter_mut() {
            if present.contains(key) {
                *missed = 0;
            } else {
                *missed += 1;
                if *missed >= DISMISSED_PRUNE_AFTER {
                    gone.push(*key);
                }
            }
        }
        if !gone.is_empty() {
            for key in &gone {
                self.missed.remove(key);
            }
            self.order.retain(|k| self.missed.contains_key(k));
        }
    }
}

static DISMISSED: Mutex<Option<Dismissed>> = Mutex::new(None);

fn with_dismissed<R>(f: impl FnOnce(&mut Dismissed) -> R) -> Option<R> {
    let mut g = DISMISSED.lock().ok()?;
    Some(f(g.get_or_insert_with(Dismissed::default)))
}

/// Satu entri notifikasi lengkap untuk Notification Center.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoticeItem {
    pub key: NoticeKey,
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

/// Naik setiap `SNAPSHOT` berubah: Notification Center yang terbuka membandingkannya dengan versi
/// terakhir yang ia lihat, sehingga daftar atau logo baru tampil segera tanpa menunggu refresh berkala.
static SNAPSHOT_VERSION: AtomicU64 = AtomicU64::new(0);

fn touch() {
    SNAPSHOT_VERSION.fetch_add(1, Ordering::Relaxed);
}

/// Versi `SNAPSHOT` saat ini (lihat `touch`).
pub fn snapshot_version() -> u64 {
    SNAPSHOT_VERSION.load(Ordering::Relaxed)
}

/// Ambil salinan daftar notifikasi terbaru untuk Notification Center (tanpa memblokir UI).
pub fn snapshot() -> NoticeSnapshot {
    SNAPSHOT.lock().map(|g| g.clone()).unwrap_or_default()
}

/// Hapus satu notifikasi dari Windows Action Center secara asinkron.
pub fn dismiss(id: u32) {
    if let Ok(mut g) = SNAPSHOT.lock() {
        // Ingat kuncinya dulu: bacaan berikutnya menyaring yang sudah dibersihkan.
        let keys: Vec<NoticeKey> = g
            .items
            .iter()
            .filter(|n| n.id == id)
            .map(|n| n.key)
            .collect();
        with_dismissed(|d| keys.into_iter().for_each(|k| d.add(k)));
        g.items.retain(|n| n.id != id);
        touch();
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

/// Rencana cadangan Clear: ClearNotifications bisa gagal (ERROR_NOT_FOUND) sementara Windows
/// tetap menyimpan semuanya; hanya bila gagal, hapus satu per satu semua id snapshot.
/// Fungsi murni (tanpa WinRT) agar bisa diuji.
fn clear_fallback_plan(clear_ok: bool, ids: &[u32]) -> Vec<u32> {
    if clear_ok {
        Vec::new()
    } else {
        ids.to_vec()
    }
}

/// Hapus semua notifikasi dari Windows Action Center secara asinkron.
pub fn clear_all() {
    let mut ids: Vec<u32> = Vec::new();
    if let Ok(mut g) = SNAPSHOT.lock() {
        // Ingat kunci semuanya dulu: bacaan berikutnya menyaring yang sudah dibersihkan.
        ids = g.items.iter().map(|n| n.id).collect();
        with_dismissed(|d| g.items.iter().for_each(|n| d.add(n.key)));
        g.items.clear();
        touch();
    }
    let _ = std::thread::Builder::new()
        .name("wictop-notif-clear".into())
        .spawn(move || {
            // SAFETY: COM multithreaded untuk WinRT di thread pekerja.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            if let Ok(listener) = Listener::Current() {
                let r = listener.ClearNotifications();
                // ClearNotifications bisa gagal (ERROR_NOT_FOUND) sementara Windows tetap menyimpan
                // semuanya; kalau begitu hapus satu per satu.
                for id in clear_fallback_plan(r.is_ok(), &ids) {
                    let _ = listener.RemoveNotification(id);
                }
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
                        touch();
                    }
                    l
                }
                Err(_) => {
                    if let Ok(mut g) = SNAPSHOT.lock() {
                        g.access = NoticeAccess::Denied;
                        touch();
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
                    // Saring yang sudah dibersihkan pengguna walau Windows masih menyimpannya.
                    let present: HashSet<NoticeKey> = all.iter().filter_map(key_of).collect();
                    with_dismissed(|d| {
                        d.prune(&present);
                        items.retain(|i| !d.contains(&i.key));
                    });
                    items.sort_by_key(|a| std::cmp::Reverse(a.time));
                    if let Ok(mut g) = SNAPSHOT.lock() {
                        g.access = NoticeAccess::Allowed;
                        g.items = items;
                        touch();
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

/// Kunci stabil dari notifikasi Windows.
fn key_of(n: &UserNotification) -> Option<NoticeKey> {
    use std::hash::{Hash, Hasher};
    let id = n.Id().ok()?;
    let time = n.CreationTime().map(|t| t.UniversalTime).unwrap_or(0);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    if let Ok(aumid) = n.AppInfo().and_then(|a| a.AppUserModelId()) {
        aumid.to_string().hash(&mut hasher);
    }
    Some(NoticeKey {
        id,
        time,
        app: hasher.finish(),
    })
}

fn read_item(n: &UserNotification, with_logo: bool) -> Option<NoticeItem> {
    let key = key_of(n)?;
    let (id, time) = (key.id, key.time);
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
        key,
        id,
        app,
        title,
        body,
        time,
        icon,
    })
}

#[cfg(test)]
mod dismissed_tests {
    use super::*;

    fn k(id: u32, time: i64) -> NoticeKey {
        NoticeKey { id, time, app: 7 }
    }

    #[test]
    fn clear_fallback_runs_only_when_clear_failed() {
        assert!(clear_fallback_plan(true, &[1, 2, 3]).is_empty());
        assert_eq!(clear_fallback_plan(false, &[7, 3, 9]), vec![7, 3, 9]);
        assert!(clear_fallback_plan(false, &[]).is_empty());
    }

    #[test]
    fn dismissed_key_is_filtered_but_new_ones_pass() {
        let mut d = Dismissed::default();
        d.add(k(1, 100));
        d.add(k(2, 200));
        assert!(d.contains(&k(1, 100)) && d.contains(&k(2, 200)));
        assert!(!d.contains(&k(3, 300)));
    }

    #[test]
    fn reused_id_with_new_creation_time_passes() {
        let mut d = Dismissed::default();
        d.add(k(1, 100));
        assert!(!d.contains(&k(1, 999)));
        // Aplikasi lain dengan Id dan waktu sama juga tidak ikut tersaring.
        assert!(!d.contains(&NoticeKey {
            app: 8,
            ..k(1, 100)
        }));
    }

    #[test]
    fn keys_gone_from_windows_are_pruned_after_a_few_reads() {
        let mut d = Dismissed::default();
        d.add(k(1, 100));
        d.add(k(2, 200));
        let only_two: HashSet<NoticeKey> = [k(2, 200)].into_iter().collect();
        for _ in 0..DISMISSED_PRUNE_AFTER - 1 {
            d.prune(&only_two);
            assert!(d.contains(&k(1, 100)), "belum waktunya dibuang");
        }
        d.prune(&only_two);
        assert!(!d.contains(&k(1, 100)));
        assert!(
            d.contains(&k(2, 200)),
            "yang masih ada di Windows tetap disaring"
        );
        assert_eq!(d.len(), 1);
    }

    #[test]
    fn reappearing_key_resets_its_miss_counter() {
        let mut d = Dismissed::default();
        d.add(k(1, 100));
        let none = HashSet::new();
        let with: HashSet<NoticeKey> = [k(1, 100)].into_iter().collect();
        d.prune(&none);
        d.prune(&none);
        d.prune(&with);
        d.prune(&none);
        d.prune(&none);
        assert!(d.contains(&k(1, 100)));
    }

    #[test]
    fn set_size_is_capped_dropping_oldest() {
        let mut d = Dismissed::default();
        for i in 0..(DISMISSED_MAX as u32 + 50) {
            d.add(k(i, i64::from(i)));
        }
        assert_eq!(d.len(), DISMISSED_MAX);
        assert!(!d.contains(&k(0, 0)));
        assert!(d.contains(&k(DISMISSED_MAX as u32 + 49, DISMISSED_MAX as i64 + 49)));
        // Menambah kunci yang sama dua kali tidak menggandakan.
        d.add(k(60, 60));
        assert_eq!(d.len(), DISMISSED_MAX);
    }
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
