//! Default output device volume through Core Audio, driven by callbacks (no polling).
//! One object is shared by the bar and the pill on the UI thread.

use std::cell::RefCell;
use std::ffi::c_void;

use windows::core::{implement, Interface, Result, GUID, HRESULT, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::{
    IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
    IAudioMeterInformation,
};
use windows::Win32::Media::Audio::{
    eCommunications, eConsole, eMultimedia, eRender, AudioSessionStateExpired, EDataFlow, ERole,
    IAudioSessionControl2, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator,
    IMMNotificationClient, IMMNotificationClient_Impl, ISimpleAudioVolume, MMDeviceEnumerator,
    AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::StructuredStorage::{
    PropVariantClear, PropVariantToStringAlloc, PropVariantToUInt32WithDefault,
};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL, STGM_READ};

use super::Notify;

/// PKEY_Device_FriendlyName ({a45c254e-df1c-4efd-8020-67d146a850e0}, 14).
const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 14,
};

/// PKEY_AudioEndpoint_FormFactor ({1da5d803-d492-4edd-8c23-e0c0ffee7f0e}, 0).
const PKEY_AUDIO_ENDPOINT_FORM_FACTOR: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e),
    pid: 0,
};

/// CLSID_CPolicyConfigClient (undocumented COM class for switching default audio output).
const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
/// IID_IPolicyConfig (Windows 7/10/11).
const IID_POLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);

/// One active audio output device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputDevice {
    pub id: String,
    pub name: String,
    pub default: bool,
    pub headphones: bool,
}

/// One app in the per-app volume mixer (may stand for several sessions of the same process).
#[derive(Clone)]
pub struct AppSession {
    pub name: String,
    pub level: f32,
    pub muted: bool,
    handles: Vec<ISimpleAudioVolume>,
}

impl AppSession {
    pub fn set_volume(&mut self, level: f32) {
        let level = level.clamp(0.0, 1.0);
        self.level = level;
        self.muted = false;
        for h in &self.handles {
            // SAFETY: valid ISimpleAudioVolume handle; the value is clamped to 0..1.
            unsafe {
                let _ = h.SetMasterVolume(level, std::ptr::null());
                let _ = h.SetMute(false, std::ptr::null());
            }
        }
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
        for h in &self.handles {
            // SAFETY: valid ISimpleAudioVolume handle.
            unsafe {
                let _ = h.SetMute(muted, std::ptr::null());
            }
        }
    }
}

#[implement(IAudioEndpointVolumeCallback)]
struct OnVolume(Notify);

impl IAudioEndpointVolumeCallback_Impl for OnVolume_Impl {
    fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        self.0.post(0);
        Ok(())
    }
}

#[implement(IMMNotificationClient)]
struct OnDevice(Notify);

impl IMMNotificationClient_Impl for OnDevice_Impl {
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
        if flow == eRender && role == eConsole {
            self.0.post(0);
        }
        Ok(())
    }
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        self.0.post(1);
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        self.0.post(1);
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        self.0.post(1);
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

pub struct Volume {
    enumerator: IMMDeviceEnumerator,
    endpoint: RefCell<Option<IAudioEndpointVolume>>,
    /// Output peak (for the pill equalizer); read only while music is shown.
    meter: RefCell<Option<IAudioMeterInformation>>,
    on_volume: IAudioEndpointVolumeCallback,
    on_device: IMMNotificationClient,
}

impl Volume {
    /// `changed` is posted when level or mute changes, `device` when the default device changes
    /// (the receiver then calls `rebind`). The calling thread must already have initialized COM.
    pub fn new(changed: Notify, device: Notify) -> Result<Self> {
        // SAFETY: COM interfaces used on the UI thread.
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let on_device: IMMNotificationClient = OnDevice(device).into();
            enumerator.RegisterEndpointNotificationCallback(&on_device)?;
            let volume = Self {
                enumerator,
                endpoint: RefCell::new(None),
                meter: RefCell::new(None),
                on_volume: OnVolume(changed).into(),
                on_device,
            };
            volume.rebind();
            Ok(volume)
        }
    }

    /// Switches to whichever output device is now the default.
    pub fn rebind(&self) {
        self.release();
        // SAFETY: as above.
        unsafe {
            let device = self
                .enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .ok();
            let endpoint = device
                .as_ref()
                .and_then(|d| d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok());
            if let Some(endpoint) = &endpoint {
                let _ = endpoint.RegisterControlChangeNotify(&self.on_volume);
            }
            *self.endpoint.borrow_mut() = endpoint;
            *self.meter.borrow_mut() = device
                .as_ref()
                .and_then(|d| d.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None).ok());
        }
    }

    fn endpoint(&self) -> Option<IAudioEndpointVolume> {
        self.endpoint.borrow().clone()
    }

    /// (level 0..1, muted)
    pub fn read(&self) -> Option<(f32, bool)> {
        let endpoint = self.endpoint()?;
        // SAFETY: valid endpoint.
        unsafe {
            Some((
                endpoint.GetMasterVolumeLevelScalar().ok()?,
                endpoint.GetMute().ok()?.as_bool(),
            ))
        }
    }

    /// Current output peak 0..1 (master volume already applied).
    pub fn peak(&self) -> f32 {
        let meter = self.meter.borrow().clone();
        // SAFETY: valid meter.
        meter
            .and_then(|m| unsafe { m.GetPeakValue() }.ok())
            .unwrap_or(0.0)
    }

    /// Sets the level (0..1) and unmutes.
    pub fn set(&self, level: f32) {
        if let Some(endpoint) = self.endpoint() {
            // SAFETY: the value is clamped to the legal range.
            unsafe {
                let _ =
                    endpoint.SetMasterVolumeLevelScalar(level.clamp(0.0, 1.0), std::ptr::null());
                let _ = endpoint.SetMute(false, std::ptr::null());
            }
        }
    }

    /// Steps by `delta` (0..1), rounded to the nearest percent.
    pub fn step(&self, delta: f32) {
        if let Some((level, _)) = self.read() {
            self.set(((level + delta) * 100.0).round() / 100.0);
        }
    }

    pub fn set_muted(&self, muted: bool) {
        if let Some(endpoint) = self.endpoint() {
            // SAFETY: valid endpoint.
            unsafe {
                let _ = endpoint.SetMute(muted, std::ptr::null());
            }
        }
    }

    /// Active audio output devices, in Windows order (the default is not necessarily first).
    pub fn outputs(&self) -> Vec<OutputDevice> {
        let mut out = Vec::new();
        // SAFETY: valid COM interfaces on the UI thread; GetId/PropVariant result strings are freed.
        unsafe {
            let default_id = self
                .enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .ok()
                .and_then(|d| device_id(&d));
            let Ok(list) = self
                .enumerator
                .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
            else {
                return out;
            };
            let count = list.GetCount().unwrap_or(0);
            for i in 0..count {
                let Ok(device) = list.Item(i) else { continue };
                let Some(id) = device_id(&device) else {
                    continue;
                };
                let (name, headphones) = device_info(&device);
                let default = default_id.as_deref() == Some(id.as_str());
                out.push(OutputDevice {
                    id,
                    name,
                    default,
                    headphones,
                });
            }
        }
        out
    }

    /// Changes the Windows default output device (Console, Multimedia, Communications).
    pub fn set_default_output(&self, id: &str) -> Result<()> {
        set_default_endpoint(id)
    }

    /// Per-app audio sessions on the default output device (at most `max`).
    pub fn sessions(
        &self,
        max: usize,
        resolve_pid: impl Fn(u32) -> Option<String>,
    ) -> Vec<AppSession> {
        let mut out: Vec<AppSession> = Vec::new();
        // SAFETY: valid COM interfaces on the UI thread.
        unsafe {
            let Ok(device) = self.enumerator.GetDefaultAudioEndpoint(eRender, eConsole) else {
                return out;
            };
            let Ok(manager) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
                return out;
            };
            let Ok(enumerator) = manager.GetSessionEnumerator() else {
                return out;
            };
            let count = enumerator.GetCount().unwrap_or(0);
            for i in 0..count {
                let Ok(ctrl) = enumerator.GetSession(i) else {
                    continue;
                };
                if ctrl.GetState().ok() == Some(AudioSessionStateExpired) {
                    continue;
                }
                let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                    continue;
                };
                if ctrl2.IsSystemSoundsSession() == HRESULT(0) {
                    continue;
                }
                let Ok(vol) = ctrl.cast::<ISimpleAudioVolume>() else {
                    continue;
                };
                let level = vol.GetMasterVolume().unwrap_or(1.0).clamp(0.0, 1.0);
                let muted = vol.GetMute().map(|b| b.as_bool()).unwrap_or(false);
                let pid = ctrl2.GetProcessId().unwrap_or(0);
                let display = ctrl
                    .GetDisplayName()
                    .ok()
                    .and_then(|p| take_pwstr(p))
                    .filter(|s| !s.is_empty() && !s.starts_with('@'));
                let name = display
                    .or_else(|| resolve_pid(pid))
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "App".into());
                if let Some(existing) = out.iter_mut().find(|s| s.name.eq_ignore_ascii_case(&name))
                {
                    existing.handles.push(vol);
                } else if out.len() < max {
                    out.push(AppSession {
                        name,
                        level,
                        muted,
                        handles: vec![vol],
                    });
                }
            }
        }
        out
    }

    fn release(&self) {
        self.meter.borrow_mut().take();
        if let Some(endpoint) = self.endpoint.borrow_mut().take() {
            // SAFETY: the same callback that was registered.
            unsafe {
                let _ = endpoint.UnregisterControlChangeNotify(&self.on_volume);
            }
        }
    }
}

impl Drop for Volume {
    fn drop(&mut self) {
        self.release();
        // SAFETY: as above.
        unsafe {
            let _ = self
                .enumerator
                .UnregisterEndpointNotificationCallback(&self.on_device);
        }
    }
}

/// Reads a CoTaskMem-allocated PWSTR, then frees it.
unsafe fn take_pwstr(p: PWSTR) -> Option<String> {
    if p.is_null() {
        return None;
    }
    let text = p.to_string().ok();
    CoTaskMemFree(Some(p.0 as *const c_void));
    text
}

unsafe fn device_id(device: &IMMDevice) -> Option<String> {
    take_pwstr(device.GetId().ok()?).filter(|s| !s.is_empty())
}

unsafe fn device_info(device: &IMMDevice) -> (String, bool) {
    let Ok(store) = device.OpenPropertyStore(STGM_READ) else {
        return ("Output".into(), false);
    };
    let name = store
        .GetValue(&PKEY_DEVICE_FRIENDLY_NAME)
        .ok()
        .and_then(|mut pv| {
            let text = PropVariantToStringAlloc(&pv).ok();
            let _ = PropVariantClear(&mut pv);
            text.and_then(|p| take_pwstr(p))
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Output".into());
    // EndpointFormFactor: 3 = Headphones, 5 = Headset.
    let form = store
        .GetValue(&PKEY_AUDIO_ENDPOINT_FORM_FACTOR)
        .ok()
        .map(|mut pv| {
            let v = PropVariantToUInt32WithDefault(&pv, 0);
            let _ = PropVariantClear(&mut pv);
            v
        })
        .unwrap_or(0);
    (name, form == 3 || form == 5)
}

/// Calls IPolicyConfig::SetDefaultEndpoint (vtable slot 13) for Console/Multimedia/Communications.
fn set_default_endpoint(id: &str) -> Result<()> {
    use windows::Win32::System::Com::CoCreateInstance as Create;
    #[repr(C)]
    struct PolicyConfigVtbl {
        query_interface: *const c_void,
        add_ref: *const c_void,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        _methods: [*const c_void; 10],
        set_default_endpoint: unsafe extern "system" fn(*mut c_void, PCWSTR, ERole) -> HRESULT,
    }
    #[repr(C)]
    struct PolicyConfig {
        vtbl: *const PolicyConfigVtbl,
    }
    let wide = HSTRING::from(id);
    // SAFETY: CoCreateInstance with the IPolicyConfig CLSID/IID; Release is always called before returning.
    unsafe {
        let mut raw: *mut c_void = std::ptr::null_mut();
        // Create an IUnknown with windows-core's CoCreateInstance<IUnknown>, then QueryInterface.
        let unk: windows::core::IUnknown = Create(&CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_ALL)?;
        let hr = (unk.vtable().QueryInterface)(unk.as_raw(), &IID_POLICY_CONFIG, &mut raw);
        hr.ok()?;
        if raw.is_null() {
            return Err(windows::core::Error::from(HRESULT(-1)));
        }
        let pc = raw as *mut PolicyConfig;
        let vtbl = &*(*pc).vtbl;
        let mut res = HRESULT(0);
        for role in [eConsole, eMultimedia, eCommunications] {
            let r = (vtbl.set_default_endpoint)(raw, PCWSTR(wide.as_ptr()), role);
            if r.is_err() && res.is_ok() {
                res = r;
            }
        }
        (vtbl.release)(raw);
        res.ok()
    }
}
