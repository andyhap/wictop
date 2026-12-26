//! Windows notifications via UserNotificationListener. Its events are unavailable to a plain exe (no MSIX
//! package) and fetching the list over RPC is fairly expensive, so each second only the SQLite change
//! counter of the notification database (48 bytes) is checked; the list is fetched when it changes.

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

/// Permission status of the Windows Notification Listener.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum NoticeAccess {
    #[default]
    Unknown,
    Allowed,
    Denied,
}

/// Stable key of a notification: Windows Id (may be reused), creation time and a hash of the app identity
/// (not the name). Two different notifications almost certainly get different keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct NoticeKey {
    pub id: u32,
    pub time: i64,
    pub app: u64,
}

/// Upper bound of the set of keys the user has cleared.
const DISMISSED_MAX: usize = 2000;
/// A key is dropped after this many consecutive reads without it in the Windows list.
const DISMISSED_PRUNE_AFTER: u32 = 3;

/// Notifications the user has cleared (RAM only). Windows sometimes keeps them (Clear/Remove fails
/// silently), so every read is filtered through this set.
#[derive(Default)]
pub struct Dismissed {
    /// Key -> consecutive reads without that key.
    missed: HashMap<NoticeKey, u32>,
    /// Insertion order, to drop the oldest when full.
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

    /// After a read: `present` = keys of every notification Windows returned. Keys absent for several reads
    /// are dropped (Windows really removed them).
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

/// One full notification entry for the Notification Center.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoticeItem {
    pub key: NoticeKey,
    pub id: u32,
    pub app: String,
    pub title: String,
    pub body: String,
    pub time: i64,
    /// Sending app's logo (from Windows, cached per app).
    pub icon: Option<TrayIcon>,
}

/// Decoded app logo size (34 pt card icon up to 150% scale).
pub const LOGO_PX: u32 = 56;

/// Logo per app (AppUserModelId/name key); `None` = tried and none exists.
/// Cap on stored logos.
const LOGOS_MAX: usize = 128;
static LOGOS: Mutex<Option<HashMap<String, Option<TrayIcon>>>> = Mutex::new(None);
/// Logos for the list load only after the Notification Center is first opened: loading shell icons pulls
/// in shell/codec DLLs (~5 MB private) that are not needed while it has never been viewed.
static WANT_LOGOS: AtomicBool = AtomicBool::new(false);
/// Asks the reader to reread the list right away (without waiting for a database change).
static FORCE_READ: AtomicBool = AtomicBool::new(false);

/// Called when the Notification Center is opened.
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
    // Shell icon first (also covers Win32 apps like Discord/PowerShell that have no package
    // logo), then the package logo as a fallback.
    let icon = crate::system::tray::shell_app_icon(&key, LOGO_PX).or_else(|| {
        info.DisplayInfo()
            .and_then(|d| d.GetLogo(size))
            .and_then(|r| r.OpenReadAsync()?.get())
            .ok()
            .and_then(|s| {
                let s: windows::Storage::Streams::IRandomAccessStream = s.cast().ok()?;
                // SAFETY: COM is already initialized on the notification reader thread.
                let stream = unsafe { CreateStreamOverRandomAccessStream(&s) }.ok()?;
                crate::system::tray::decode_istream(&stream, LOGO_PX)
            })
    });
    if let Ok(mut g) = LOGOS.lock() {
        let map = g.get_or_insert_with(HashMap::new);
        if map.len() >= LOGOS_MAX {
            map.clear(); // rebuilt when needed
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

/// Bumped whenever `SNAPSHOT` changes: an open Notification Center compares it with the last version it
/// saw, so a new list or logo shows right away without waiting for the periodic refresh.
static SNAPSHOT_VERSION: AtomicU64 = AtomicU64::new(0);

fn touch() {
    SNAPSHOT_VERSION.fetch_add(1, Ordering::Relaxed);
}

/// Current `SNAPSHOT` version (see `touch`).
pub fn snapshot_version() -> u64 {
    SNAPSHOT_VERSION.load(Ordering::Relaxed)
}

/// Copy of the latest notification list for the Notification Center (does not block the UI).
pub fn snapshot() -> NoticeSnapshot {
    SNAPSHOT.lock().map(|g| g.clone()).unwrap_or_default()
}

/// Removes one notification from the Windows Action Center asynchronously.
pub fn dismiss(id: u32) {
    if let Ok(mut g) = SNAPSHOT.lock() {
        // Remember the key first: the next read filters out cleared ones.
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
            // SAFETY: multithreaded COM for WinRT on the worker thread.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            if let Ok(listener) = Listener::Current() {
                let _ = listener.RemoveNotification(id);
            }
        });
}

/// Fallback plan for Clear: ClearNotifications can fail (ERROR_NOT_FOUND) while Windows keeps everything;
/// only on failure, remove every snapshot id one by one.
/// Pure function (no WinRT) so it can be tested.
fn clear_fallback_plan(clear_ok: bool, ids: &[u32]) -> Vec<u32> {
    if clear_ok {
        Vec::new()
    } else {
        ids.to_vec()
    }
}

/// Removes all notifications from the Windows Action Center asynchronously.
pub fn clear_all() {
    let mut ids: Vec<u32> = Vec::new();
    if let Ok(mut g) = SNAPSHOT.lock() {
        // Remember every key first: the next read filters out cleared ones.
        ids = g.items.iter().map(|n| n.id).collect();
        with_dismissed(|d| g.items.iter().for_each(|n| d.add(n.key)));
        g.items.clear();
        touch();
    }
    let _ = std::thread::Builder::new()
        .name("wictop-notif-clear".into())
        .spawn(move || {
            // SAFETY: multithreaded COM for WinRT on the worker thread.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            if let Ok(listener) = Listener::Current() {
                let r = listener.ClearNotifications();
                // ClearNotifications can fail (ERROR_NOT_FOUND) while Windows keeps everything;
                // then remove them one by one.
                for id in clear_fallback_plan(r.is_ok(), &ids) {
                    let _ = listener.RemoveNotification(id);
                }
            }
        });
}

const TICK: Duration = Duration::from_secs(1);
/// Still fetch the list now and then, in case the counter does not change or cannot be read.
const FALLBACK_TICKS: u32 = 30;
/// Without the counter: plain polling.
const BLIND_TICKS: u32 = 3;
/// Without the counter and an unchanged list several times in a row: poll less often.
const BLIND_IDLE_TICKS: u32 = 6;
const BLIND_IDLE_AFTER: u32 = 5;

/// The reader thread sleeps here (not a 1 s sleep) while notifications are off.
static PARK: (Mutex<()>, std::sync::Condvar) = (Mutex::new(()), std::sync::Condvar::new());

/// Distance (in TICKs) to the next forced read.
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
    /// Sending app's name (empty if unknown).
    pub app: String,
    pub icon: Option<TrayIcon>,
}

pub struct Notices {
    pub latest: Arc<Mutex<Notice>>,
    pub active: Arc<AtomicBool>,
}

impl Notices {
    /// Turns it on or off; while off the reader thread sleeps entirely until turned on again.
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
            // SAFETY: COM initialization for this thread.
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
                    // Off: sleep until `set_active(true)`; old ones are not replayed.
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
                    // Filter out what the user cleared even if Windows still keeps it.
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

/// WAL index header: changes on every transaction. Read only, no locks.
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

/// The first text is the title, the rest the body. Without text: the app name.
fn read(n: &UserNotification) -> Result<Notice> {
    // The notch banner always uses the logo.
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

/// Stable key from a Windows notification.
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
        // Another app with the same Id and time is not filtered either.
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
        // Adding the same key twice does not duplicate it.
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
