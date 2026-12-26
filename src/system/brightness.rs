//! Screen brightness (WMI for the internal laptop panel, DDC/CI for external monitors) and the Windows
//! dark mode switch. All WMI/DDC work runs off the UI thread so the interface never stalls and no thread
//! stays alive while idle.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use windows::core::{w, BOOL, BSTR, PCWSTR};
use windows::Win32::Devices::Display::{
    DestroyPhysicalMonitors, GetMonitorBrightness, GetNumberOfPhysicalMonitorsFromHMONITOR,
    GetPhysicalMonitorsFromHMONITOR, SetMonitorBrightness, PHYSICAL_MONITOR,
};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, HDC, HMONITOR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Registry::{
    RegCreateKeyExW, RegGetValueW, RegSetValueExW, HKEY_CURRENT_USER, KEY_SET_VALUE,
    REG_OPTION_NON_VOLATILE, RRF_RT_REG_DWORD,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::System::Wmi::{
    IWbemClassObject, IWbemLocator, IWbemServices, WbemLocator, WBEM_FLAG_FORWARD_ONLY,
    WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_INFINITE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    PostMessageW, SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
};

const RPC_C_AUTHN_WINNT: u32 = 10;
const RPC_C_AUTHZ_NONE: u32 = 0;

const PERSONALIZE_KEY: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrightnessKind {
    Wmi { instance: String },
    Ddc { monitor_idx: usize, phys_idx: usize },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonitorBrightness {
    pub name: String,
    pub value: u8,
    pub kind: BrightnessKind,
}

static CACHED_MONITORS: Mutex<Vec<MonitorBrightness>> = Mutex::new(Vec::new());
static PENDING_SET: Mutex<Option<(BrightnessKind, u8)>> = Mutex::new(None);
static SET_RUNNING: AtomicBool = AtomicBool::new(false);

/// Latest probe result from the in-memory cache.
pub fn cached_monitors() -> Vec<MonitorBrightness> {
    CACHED_MONITORS
        .lock()
        .map(|v| v.clone())
        .unwrap_or_default()
}

/// Probes all monitors that support brightness control on a separate thread,
/// then posts `msg` to `notify`.
pub fn probe_async(notify: HWND, msg: u32) {
    let target = notify.0 as usize;
    let _ = std::thread::Builder::new()
        .name("wictop-bright-probe".into())
        .spawn(move || {
            let monitors = probe_monitors();
            if let Ok(mut guard) = CACHED_MONITORS.lock() {
                *guard = monitors;
            }
            // SAFETY: valid HWND for PostMessageW.
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(target as *mut core::ffi::c_void)),
                    msg,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
}

/// Sets one monitor's brightness asynchronously with coalescing (only the latest value is sent while the
/// slider is dragged). The thread exits once the queue is empty.
pub fn set_async(kind: BrightnessKind, percent: u8) {
    let pct = percent.min(100);
    if let Ok(mut slot) = PENDING_SET.lock() {
        *slot = Some((kind, pct));
    }
    if SET_RUNNING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        let spawned = std::thread::Builder::new()
            .name("wictop-bright-set".into())
            .spawn(|| loop {
                let next = PENDING_SET.lock().ok().and_then(|mut s| s.take());
                match next {
                    Some((k, p)) => {
                        let _ = set_monitor_brightness(&k, p);
                    }
                    None => {
                        SET_RUNNING.store(false, Ordering::Release);
                        // Check once more for a value that arrived just before the flag was released.
                        let again = PENDING_SET.lock().ok().is_some_and(|s| s.is_some());
                        if again
                            && SET_RUNNING
                                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                                .is_ok()
                        {
                            continue;
                        }
                        break;
                    }
                }
            });
        if spawned.is_err() {
            SET_RUNNING.store(false, Ordering::Release);
        }
    }
}

/// Synchronous probe: WMI (laptop) + DDC/CI (external). Do not call on the UI thread.
pub fn probe_monitors() -> Vec<MonitorBrightness> {
    let mut out = Vec::new();
    if let Some(wmi) = read_wmi_brightness() {
        out.push(wmi);
    }
    let ddc = read_ddc_monitors();
    for m in ddc {
        out.push(m);
    }
    out
}

pub fn set_monitor_brightness(kind: &BrightnessKind, percent: u8) -> bool {
    let pct = percent.min(100);
    match kind {
        BrightnessKind::Wmi { instance } => set_wmi_brightness(instance, pct),
        BrightnessKind::Ddc {
            monitor_idx,
            phys_idx,
        } => set_ddc_brightness(*monitor_idx, *phys_idx, pct),
    }
}

/// Scales a raw DDC value in `[min, max]` to `0..=100`.
pub fn ddc_to_percent(cur: u32, min: u32, max: u32) -> u8 {
    if max <= min {
        return 0;
    }
    let clamped = cur.clamp(min, max) - min;
    let span = max - min;
    ((clamped * 100 + span / 2) / span).min(100) as u8
}

/// Scales `0..=100` to a raw DDC value in `[min, max]`.
pub fn percent_to_ddc(percent: u8, min: u32, max: u32) -> u32 {
    if max <= min {
        return min;
    }
    let span = max - min;
    min + ((span * u32::from(percent.min(100)) + 50) / 100)
}

fn connect_wmi() -> Option<(IWbemServices, bool)> {
    // SAFETY: multithreaded COM initialization on the worker thread; the caller calls CoUninitialize.
    unsafe {
        let init_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let locator: IWbemLocator =
            CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER).ok()?;
        let svc = locator
            .ConnectServer(
                &BSTR::from("ROOT\\WMI"),
                &BSTR::new(),
                &BSTR::new(),
                &BSTR::new(),
                0,
                &BSTR::new(),
                None,
            )
            .ok()?;
        let _ = CoSetProxyBlanket(
            &svc,
            RPC_C_AUTHN_WINNT,
            RPC_C_AUTHZ_NONE,
            PCWSTR::null(),
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        );
        Some((svc, init_ok))
    }
}

fn read_wmi_brightness() -> Option<MonitorBrightness> {
    let (svc, init_ok) = connect_wmi()?;
    let result = unsafe {
        let enumerator = svc
            .ExecQuery(
                &BSTR::from("WQL"),
                &BSTR::from("SELECT CurrentBrightness, InstanceName FROM WmiMonitorBrightness"),
                WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                None,
            )
            .ok()?;
        let mut objs: [Option<IWbemClassObject>; 1] = [None];
        let mut returned = 0u32;
        if enumerator
            .Next(WBEM_INFINITE, &mut objs, &mut returned)
            .is_err()
            || returned == 0
        {
            return None;
        }
        let obj = objs[0].as_ref()?;
        let mut val = VARIANT::default();
        obj.Get(w!("CurrentBrightness"), 0, &mut val, None, None)
            .ok()?;
        let pct = val
            .to_string()
            .trim()
            .parse::<i32>()
            .map(|v| v.clamp(0, 100) as u8)
            .unwrap_or(50);

        let mut inst = VARIANT::default();
        let instance = if obj
            .Get(w!("InstanceName"), 0, &mut inst, None, None)
            .is_ok()
        {
            inst.to_string()
        } else {
            String::new()
        };

        Some(MonitorBrightness {
            name: "Built-in Display".into(),
            value: pct.min(100),
            kind: BrightnessKind::Wmi { instance },
        })
    };
    if init_ok {
        // SAFETY: pairs with CoInitializeEx above.
        unsafe { CoUninitialize() };
    }
    result
}

/// Brightness log size limit; past it the file is discarded and rewritten from the start.
const LOG_MAX_BYTES: u64 = 256 * 1024;

/// Logs a WMI failure to `%TEMP%\\wictop-brightness.log` (rare; failures only). A line identical to the
/// previous one is not written again, and the file is capped at `LOG_MAX_BYTES`.
fn log_failure(step: &str, e: &windows::core::Error) {
    use std::io::Write;
    static LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
    let line = format!("{step}: {:#010x} {}", e.code().0, e.message());
    if let Ok(mut last) = LAST.lock() {
        if *last == line {
            return;
        }
        last.clone_from(&line);
    }
    let path = std::env::temp_dir().join("wictop-brightness.log");
    if oversized(&path, LOG_MAX_BYTES) {
        let _ = std::fs::remove_file(&path);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{line}");
    }
}

fn oversized(path: &std::path::Path, max: u64) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.len() > max)
}

fn set_wmi_brightness(instance: &str, percent: u8) -> bool {
    let Some((svc, init_ok)) = connect_wmi() else {
        return false;
    };
    let ok = unsafe {
        let mut class_obj: Option<IWbemClassObject> = None;
        if svc
            .GetObject(
                &BSTR::from("WmiMonitorBrightnessMethods"),
                Default::default(),
                None,
                Some(&mut class_obj),
                None,
            )
            .is_err()
        {
            false
        } else if let Some(cls) = class_obj {
            let mut in_def: Option<IWbemClassObject> = None;
            if cls
                .GetMethod(w!("WmiSetBrightness"), 0, &mut in_def, std::ptr::null_mut())
                .is_ok()
            {
                if let Some(in_def) = in_def {
                    if let Ok(in_params) = in_def.SpawnInstance(0) {
                        // WMI maps CIM uint32 to VT_I4 (VT_UI4 is rejected: type mismatch)
                        // and uint8 to VT_UI1.
                        // Ignoring a Put failure leaves the brightness unchanged.
                        let timeout = VARIANT::from(0i32);
                        let bright = VARIANT::from(percent);
                        if let Err(e) = in_params.Put(w!("Timeout"), 0, &timeout, 0) {
                            log_failure("Put Timeout", &e);
                        }
                        if let Err(e) = in_params.Put(w!("Brightness"), 0, &bright, 0) {
                            log_failure("Put Brightness", &e);
                        }
                        let path = wmi_method_path(&svc, instance);
                        if path.is_none() {
                            log_failure(
                                "WmiMonitorBrightnessMethods path",
                                &windows::core::Error::empty(),
                            );
                        }
                        if let Some(p) = path {
                            svc.ExecMethod(
                                &BSTR::from(p),
                                &BSTR::from("WmiSetBrightness"),
                                Default::default(),
                                None,
                                &in_params,
                                None,
                                None,
                            )
                            .inspect_err(|e| log_failure("ExecMethod WmiSetBrightness", e))
                            .is_ok()
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                } else {
                    false
                }
            } else {
                false
            }
        } else {
            false
        }
    };
    if init_ok {
        // SAFETY: pairs with CoInitializeEx above.
        unsafe { CoUninitialize() };
    }
    ok
}

/// WMI's own `__RELPATH` for the `WmiMonitorBrightnessMethods` instance matching `instance` (or the first
/// one if it is empty or nothing matches). WMI rejects a hand-built path (0x80041002 WBEM_E_NOT_FOUND)
/// on some machines, so always use the path it returns.
fn wmi_method_path(svc: &IWbemServices, instance: &str) -> Option<String> {
    unsafe {
        let enumerator = svc
            .ExecQuery(
                &BSTR::from("WQL"),
                &BSTR::from("SELECT __RELPATH, InstanceName FROM WmiMonitorBrightnessMethods"),
                WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                None,
            )
            .ok()?;
        let mut first = None;
        loop {
            let mut objs: [Option<IWbemClassObject>; 1] = [None];
            let mut returned = 0u32;
            if enumerator
                .Next(WBEM_INFINITE, &mut objs, &mut returned)
                .is_err()
                || returned == 0
            {
                break;
            }
            let Some(obj) = objs[0].as_ref() else { break };
            let mut rel = VARIANT::default();
            if obj.Get(w!("__RELPATH"), 0, &mut rel, None, None).is_err() {
                continue;
            }
            let path = rel.to_string();
            if path.is_empty() {
                continue;
            }
            let mut name = VARIANT::default();
            let _ = obj.Get(w!("InstanceName"), 0, &mut name, None, None);
            if !instance.is_empty() && name.to_string().eq_ignore_ascii_case(instance) {
                return Some(path);
            }
            first.get_or_insert(path);
        }
        first
    }
}

fn enumerate_hmonitors() -> Vec<HMONITOR> {
    unsafe extern "system" fn cb(hmon: HMONITOR, _hdc: HDC, _rc: *mut RECT, data: LPARAM) -> BOOL {
        let list = &mut *(data.0 as *mut Vec<HMONITOR>);
        list.push(hmon);
        BOOL(1)
    }
    let mut list = Vec::new();
    // SAFETY: the pointer to the local Vec lives for the whole EnumDisplayMonitors call.
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(cb),
            LPARAM(&mut list as *mut Vec<HMONITOR> as isize),
        );
    }
    list
}

fn read_ddc_monitors() -> Vec<MonitorBrightness> {
    let hmons = enumerate_hmonitors();
    let mut out = Vec::new();
    for (monitor_idx, hmon) in hmons.into_iter().enumerate() {
        let mut count = 0u32;
        // SAFETY: standard Win32 dxva2 calls; every handle is released with DestroyPhysicalMonitors.
        unsafe {
            if GetNumberOfPhysicalMonitorsFromHMONITOR(hmon, &mut count).is_err() || count == 0 {
                continue;
            }
            let mut pms = vec![PHYSICAL_MONITOR::default(); count as usize];
            if GetPhysicalMonitorsFromHMONITOR(hmon, &mut pms).is_err() {
                continue;
            }
            for (phys_idx, pm) in pms.iter().enumerate() {
                let mut min = 0u32;
                let mut cur = 0u32;
                let mut max = 0u32;
                if GetMonitorBrightness(pm.hPhysicalMonitor, &mut min, &mut cur, &mut max) != 0
                    && max > min
                {
                    let desc = pm.szPhysicalMonitorDescription;
                    let raw_name = utf16_z(&desc);
                    let name = if raw_name.is_empty() || raw_name == "Generic PnP Monitor" {
                        format!("Display {}", monitor_idx + 1)
                    } else {
                        raw_name
                    };
                    out.push(MonitorBrightness {
                        name,
                        value: ddc_to_percent(cur, min, max),
                        kind: BrightnessKind::Ddc {
                            monitor_idx,
                            phys_idx,
                        },
                    });
                }
            }
            let _ = DestroyPhysicalMonitors(&pms);
        }
    }
    out
}

fn set_ddc_brightness(monitor_idx: usize, phys_idx: usize, percent: u8) -> bool {
    let hmons = enumerate_hmonitors();
    let Some(&hmon) = hmons.get(monitor_idx) else {
        return false;
    };
    let mut count = 0u32;
    // SAFETY: standard Win32 dxva2 calls; every handle is released with DestroyPhysicalMonitors.
    unsafe {
        if GetNumberOfPhysicalMonitorsFromHMONITOR(hmon, &mut count).is_err()
            || phys_idx >= count as usize
        {
            return false;
        }
        let mut pms = vec![PHYSICAL_MONITOR::default(); count as usize];
        if GetPhysicalMonitorsFromHMONITOR(hmon, &mut pms).is_err() {
            return false;
        }
        let pm = &pms[phys_idx];
        let mut min = 0u32;
        let mut cur = 0u32;
        let mut max = 0u32;
        let ok = if GetMonitorBrightness(pm.hPhysicalMonitor, &mut min, &mut cur, &mut max) != 0
            && max > min
        {
            let target = percent_to_ddc(percent, min, max);
            SetMonitorBrightness(pm.hPhysicalMonitor, target) != 0
        } else {
            false
        };
        let _ = DestroyPhysicalMonitors(&pms);
        ok
    }
}

fn utf16_z(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_string()
}

/// True if the Windows app theme is dark (`AppsUseLightTheme == 0`).
pub fn is_dark_mode() -> bool {
    let mut val = 0u32;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: reads a DWORD from HKCU Personalize.
    let err = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PERSONALIZE_KEY,
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut val as *mut u32 as *mut core::ffi::c_void),
            Some(&mut size),
        )
    };
    if err.is_ok() {
        val == 0
    } else {
        true
    }
}

/// Sets Windows dark/light mode (`AppsUseLightTheme` and `SystemUsesLightTheme`) and broadcasts
/// `WM_SETTINGCHANGE("ImmersiveColorSet")`.
pub fn set_dark_mode(dark: bool) -> bool {
    let val: u32 = u32::from(!dark);
    let bytes = val.to_le_bytes();
    // SAFETY: writes a DWORD to HKCU Personalize, then broadcasts the theme change.
    unsafe {
        let mut hkey = windows::Win32::System::Registry::HKEY::default();
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PERSONALIZE_KEY,
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut hkey,
            None,
        )
        .is_err()
        {
            return false;
        }
        let ok1 = RegSetValueExW(
            hkey,
            w!("AppsUseLightTheme"),
            None,
            windows::Win32::System::Registry::REG_DWORD,
            Some(&bytes),
        )
        .is_ok();
        let ok2 = RegSetValueExW(
            hkey,
            w!("SystemUsesLightTheme"),
            None,
            windows::Win32::System::Registry::REG_DWORD,
            Some(&bytes),
        )
        .is_ok();
        let _ = windows::Win32::System::Registry::RegCloseKey(hkey);
        if ok1 || ok2 {
            let param = w!("ImmersiveColorSet");
            let _ = SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                WPARAM(0),
                LPARAM(param.as_ptr() as isize),
                SMTO_ABORTIFHUNG,
                500,
                None,
            );
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ddc_scaling_round_trips() {
        assert_eq!(ddc_to_percent(0, 0, 100), 0);
        assert_eq!(ddc_to_percent(50, 0, 100), 50);
        assert_eq!(ddc_to_percent(100, 0, 100), 100);
        assert_eq!(ddc_to_percent(60, 20, 100), 50);
        assert_eq!(percent_to_ddc(50, 20, 100), 60);
        assert_eq!(percent_to_ddc(0, 20, 100), 20);
        assert_eq!(percent_to_ddc(100, 20, 100), 100);
        assert_eq!(ddc_to_percent(50, 50, 50), 0);
        assert_eq!(percent_to_ddc(50, 50, 50), 50);
    }
}

#[cfg(test)]
mod log_tests {
    #[test]
    fn oversized_log_is_detected() {
        let p = std::env::temp_dir().join(format!("wictop-log-test-{}.log", std::process::id()));
        std::fs::write(&p, vec![b'x'; 300]).unwrap();
        assert!(super::oversized(&p, 100));
        assert!(!super::oversized(&p, 1000));
        assert!(!super::oversized(&p.with_extension("nope"), 1));
        let _ = std::fs::remove_file(&p);
    }
}
