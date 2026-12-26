//! Camera/microphone privacy dot: reads the CapabilityAccessManager registry and waits for changes
//! via RegNotifyChangeKeyValue (no polling, 0% CPU while idle).

use std::sync::OnceLock;
use std::time::Duration;

use windows::core::{w, Owned, PCWSTR};
use windows::Win32::Foundation::{ERROR_NO_MORE_ITEMS, HANDLE};
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegGetValueW, RegNotifyChangeKeyValue, RegOpenKeyExW, HKEY,
    HKEY_CURRENT_USER, KEY_NOTIFY, KEY_READ, REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME,
    RRF_RT_REG_QWORD,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForMultipleObjects, INFINITE};

use crate::config::Rgb;
use crate::system::Notify;

const WEBCAM_PATH: PCWSTR =
    w!(r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\webcam");
const MIC_PATH: PCWSTR = w!(
    r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone"
);

/// Green (0.20, 0.78, 0.35) for the camera; orange (1.0, 0.58, 0.0) for the microphone only.
pub const CAMERA_COLOR: Rgb = Rgb(51, 199, 89);
pub const MIC_COLOR: Rgb = Rgb(255, 148, 0);

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Privacy {
    #[default]
    None,
    Mic,
    Camera,
}

impl Privacy {
    pub fn from_flags(camera: bool, mic: bool) -> Self {
        if camera {
            Self::Camera
        } else if mic {
            Self::Mic
        } else {
            Self::None
        }
    }

    pub fn color(self) -> Option<Rgb> {
        match self {
            Self::Camera => Some(CAMERA_COLOR),
            Self::Mic => Some(MIC_COLOR),
            Self::None => None,
        }
    }

    pub fn encode(self) -> usize {
        match self {
            Self::None => 0,
            Self::Mic => 1,
            Self::Camera => 2,
        }
    }

    pub fn decode(v: usize) -> Self {
        match v {
            1 => Self::Mic,
            2 => Self::Camera,
            _ => Self::None,
        }
    }
}

static STARTED: OnceLock<()> = OnceLock::new();

/// Starts the registry watcher once; every change is sent to `notify` as `Privacy::encode`.
pub fn start(notify: Notify) {
    if STARTED.set(()).is_err() {
        return;
    }
    std::thread::spawn(move || {
        // SAFETY: the registry handles and events are owned by this thread for as long as it lives.
        unsafe {
            // [camera, microphone], each with its own event.
            let stores = [WEBCAM_PATH, MIC_PATH].map(|path| {
                let key = open_key(HKEY_CURRENT_USER, path, KEY_READ | KEY_NOTIFY)?;
                let event = CreateEventW(None, false, false, None).ok()?;
                Some((Owned::new(key), Owned::new(event)))
            });
            // One registration per key; register again ONLY after the previous one has fired, otherwise
            // every loop stacks up another pending wait (a leak).
            let arm = |key: HKEY, event: HANDLE| {
                let filter = REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_CHANGE_NAME;
                let _ = RegNotifyChangeKeyValue(key, true, filter, Some(event), true);
            };
            let waits: Vec<(HKEY, HANDLE)> =
                stores.iter().flatten().map(|(k, e)| (**k, **e)).collect();
            if waits.is_empty() {
                return;
            }
            let events: Vec<HANDLE> = waits.iter().map(|w| w.1).collect();
            // Registered BEFORE reading so a change during the read is not missed.
            waits.iter().for_each(|&(k, e)| arm(k, e));
            let mut last = None;
            loop {
                let active = |i: usize| stores[i].as_ref().is_some_and(|(k, _)| store_active(**k));
                let now = Privacy::from_flags(active(0), active(1));
                if last != Some(now) {
                    notify.post(now.encode());
                    last = Some(now);
                }
                let fired = WaitForMultipleObjects(&events, false, INFINITE).0 as usize;
                let Some(&(key, event)) = waits.get(fired) else {
                    break;
                };
                // Coalesce bursts of registry writes (e.g. when the camera or mic starts being used).
                std::thread::sleep(Duration::from_millis(400));
                arm(key, event);
            }
        }
    });
}

unsafe fn open_key(
    root: HKEY,
    path: PCWSTR,
    access: windows::Win32::System::Registry::REG_SAM_FLAGS,
) -> Option<HKEY> {
    let mut out = HKEY::default();
    RegOpenKeyExW(root, path, Some(0), access, &mut out)
        .ok()
        .ok()?;
    Some(out)
}

/// True if any app (packaged or NonPackaged) has LastUsedTimeStart > 0 && Stop == 0.
unsafe fn store_active(root: HKEY) -> bool {
    if any_child_active(root) {
        return true;
    }
    if let Some(non_packaged) = open_key(root, w!("NonPackaged"), KEY_READ) {
        let active = any_child_active(non_packaged);
        let _ = RegCloseKey(non_packaged);
        return active;
    }
    false
}

unsafe fn any_child_active(parent: HKEY) -> bool {
    let mut index = 0u32;
    let mut name = [0u16; 256];
    loop {
        let mut len = name.len() as u32;
        let err = RegEnumKeyExW(
            parent,
            index,
            Some(windows::core::PWSTR(name.as_mut_ptr())),
            &mut len,
            None,
            None,
            None,
            None,
        );
        if err == ERROR_NO_MORE_ITEMS {
            return false;
        }
        if err.is_err() {
            return false;
        }
        index += 1;
        if let Some(sub) = open_key(parent, PCWSTR(name.as_ptr()), KEY_READ) {
            let start = qword(sub, w!("LastUsedTimeStart")).unwrap_or(0);
            let stop = qword(sub, w!("LastUsedTimeStop")).unwrap_or(0);
            let _ = RegCloseKey(sub);
            if start > 0 && stop == 0 {
                return true;
            }
        }
    }
}

unsafe fn qword(key: HKEY, value: PCWSTR) -> Option<u64> {
    let mut data = 0u64;
    let mut size = size_of::<u64>() as u32;
    RegGetValueW(
        key,
        None,
        value,
        RRF_RT_REG_QWORD,
        None,
        Some(&mut data as *mut u64 as *mut _),
        Some(&mut size),
    )
    .ok()
    .ok()?;
    Some(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn priority_and_colors() {
        assert_eq!(Privacy::from_flags(false, false), Privacy::None);
        assert_eq!(Privacy::from_flags(false, true), Privacy::Mic);
        assert_eq!(Privacy::from_flags(true, false), Privacy::Camera);
        assert_eq!(Privacy::from_flags(true, true), Privacy::Camera);
        assert_eq!(Privacy::Camera.color(), Some(CAMERA_COLOR));
        assert_eq!(Privacy::Mic.color(), Some(MIC_COLOR));
        assert_eq!(Privacy::None.color(), None);
        for p in [Privacy::None, Privacy::Mic, Privacy::Camera] {
            assert_eq!(Privacy::decode(p.encode()), p);
        }
    }
}
