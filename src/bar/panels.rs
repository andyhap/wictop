//! Isi dan logika panel status Baterai (spesifikasi 3.8) dan Suara (spesifikasi 3.9).
//! Dibangun di atas widget bersama di `crate::menu::widgets` dan host `crate::menu::panel`.

use std::rc::Rc;

use windows::Devices::Radios::RadioKind;

use super::{app, battery, clock, volume};
use crate::config::{TempUnit, Weather as WeatherCfg};
use crate::menu::panel::{Event, Outcome};
use crate::menu::widgets::{CcConnRow, CcMedia, CcSmallTile, PanelSpec, WeatherHourCell, Widget};
use crate::pill::notices::{self, NoticeAccess, NoticeSnapshot};
use crate::pill::{self, MediaSummary};
use crate::system::audio::{AppSession, OutputDevice, Volume};
use crate::system::brightness::{self, MonitorBrightness};
use crate::system::radios::{self, BtState, RadioPower, WifiState};
use crate::system::tray::{self, TrayApp};
use crate::system::trayui;
use crate::system::weather::{self, WeatherData};
use crate::system::{self, Notify};

const ID_BATTERY_SETTINGS: u32 = 1;

const ID_MASTER_SLIDER: u32 = 1;
const ID_MASTER_MUTE: u32 = 2;
const ID_SOUND_SETTINGS: u32 = 3;
const ID_OUTPUT_BASE: u32 = 100;
const ID_APP_SLIDER_BASE: u32 = 200;
const ID_APP_MUTE_BASE: u32 = 300;
const MAX_APPS: usize = 8;

const ID_WIFI_TOGGLE: u32 = 1;
const ID_WIFI_CONNECTED: u32 = 2;
const ID_WIFI_WIN_LIST: u32 = 3;
const ID_WIFI_SETTINGS: u32 = 4;
const ID_WIFI_AVAIL_BASE: u32 = 100;
const ID_WIFI_SAVED_BASE: u32 = 200;

const ID_BT_TOGGLE: u32 = 1;
const ID_BT_SETTINGS: u32 = 2;
const ID_BT_DEV_BASE: u32 = 100;

const ICON_SPEAKER_MUTE: &str = "\u{E74F}";
const ICON_SPEAKER_LOW: &str = "\u{E992}";
const ICON_SPEAKER_HIGH: &str = "\u{E995}";
const ICON_DEVICE_SPEAKER: &str = "\u{E767}";
const ICON_DEVICE_HEADPHONES: &str = "\u{E7F6}";
const ICON_BRIGHT_LOW: &str = "\u{EC8A}";
const ICON_BRIGHT_HIGH: &str = "\u{E706}";
const ICON_WIFI: &str = "\u{E701}";
const ICON_BT: &str = "\u{E702}";
const ICON_AIRDROP: &str = "\u{E704}";
const ICON_STAGE: &str = "\u{E737}";
const ICON_MIRROR: &str = "\u{E7F4}";
const ICON_DARK_MODE: &str = "\u{E7A1}";
const ICON_SCREENSHOT: &str = "\u{E722}";
const ICON_NIGHT_SHIFT: &str = "\u{E793}";
const ICON_FOCUS_DND: &str = "\u{E708}";
const ICON_FOCUS_WORK: &str = "\u{E821}";
const ICON_FOCUS_SLEEP: &str = "\u{E823}";
const ICON_FOCUS_REDUCE: &str = "\u{E7E7}";

const ID_CC_BACK: u32 = 1000;
const ID_CC_WIFI_CIRCLE: u32 = 1001;
const ID_CC_WIFI_DETAIL: u32 = 1002;
const ID_CC_BT_CIRCLE: u32 = 1003;
const ID_CC_BT_DETAIL: u32 = 1004;
const ID_CC_AIRDROP: u32 = 1005;
const ID_CC_FOCUS: u32 = 1006;
const ID_CC_STAGE: u32 = 1007;
const ID_CC_MIRROR: u32 = 1008;
const ID_CC_DISPLAY_HEADER: u32 = 1009;
const ID_CC_DISPLAY_SLIDER: u32 = 1010;
const ID_CC_SOUND_HEADER: u32 = 1011;
const ID_CC_SOUND_SLIDER: u32 = 1012;
const ID_CC_SOUND_MUTE: u32 = 1013;
const ID_CC_SOUND_OUTPUT_BTN: u32 = 1014;
const ID_CC_MEDIA_PLAY: u32 = 1015;
const ID_CC_MEDIA_NEXT: u32 = 1016;
const ID_CC_EDIT: u32 = 1017;
const ID_CC_SCREENSHOT: u32 = 1018;
const ID_CC_DARK_MODE: u32 = 1019;
const ID_CC_NIGHT_SHIFT: u32 = 1020;
const ID_CC_DISPLAY_SETTINGS: u32 = 1021;
const ID_CC_FOCUS_SETTINGS: u32 = 1022;
const ID_CC_MEDIA_PREV: u32 = 1023;
const ID_CC_FOCUS_DND: u32 = 1030;
const ID_CC_FOCUS_WORK: u32 = 1031;
const ID_CC_FOCUS_SLEEP: u32 = 1032;
const ID_CC_FOCUS_REDUCE: u32 = 1033;
const ID_CC_MON_SLIDER_BASE: u32 = 1100;

const ID_FOCUS_DND: u32 = 1;
const ID_FOCUS_1H: u32 = 2;
const ID_FOCUS_EVENING: u32 = 3;
const ID_FOCUS_MORNING: u32 = 4;
const ID_FOCUS_SETTINGS: u32 = 5;

const ID_WEATHER_OPEN: u32 = 1;

const ID_NC_PERMISSION: u32 = 1;
const ID_NC_CLEAR_ALL: u32 = 2;
const ID_NC_COLLAPSE: u32 = 3;
const ID_NC_SETTINGS: u32 = 4;
const ID_NC_GROUP_BASE: u32 = 100;
const ID_NC_CLOSE_BASE: u32 = 200;

const ID_TRAY_APP_BASE: u32 = 100;
const ID_TRAY_SETTINGS: u32 = 1;

/// Panel Baterai: lebar 320, tinggi 90, radius 12 (Sequoia).
pub fn battery_spec(status: Option<battery::Status>) -> PanelSpec {
    let right = status
        .map(|s| format!("{}%", s.percent))
        .unwrap_or_else(|| "—".into());
    let source = match status {
        Some(s) if !s.plugged => "Power Source: Battery",
        _ => "Power Source: Power Adapter",
    };
    PanelSpec {
        width: 320.0,
        radius: 12.0,
        margin: 14.0,
        top_pad: 10.0,
        bottom_pad: 6.0,
        widgets: vec![
            Widget::Title {
                label: "Battery".into(),
                right,
                toggle: None,
            },
            Widget::Subtitle {
                text: source.into(),
            },
            Widget::Separator,
            Widget::ActionRow {
                id: ID_BATTERY_SETTINGS,
                label: "Battery Settings…".into(),
                height: 26.0,
            },
        ],
        enter_id: Some(ID_BATTERY_SETTINGS),
    }
}

pub fn handle_battery(ev: Event) -> Outcome {
    match ev {
        Event::Refresh => Outcome::Update(battery_spec(battery::read())),
        Event::Click(ID_BATTERY_SETTINGS) => {
            system::open("ms-settings:batterysaver", None);
            Outcome::Close
        }
        _ => Outcome::Keep,
    }
}

/// Keadaan panel Suara selama terbuka.
pub struct SoundState {
    volume: Rc<Volume>,
    level: f32,
    muted: bool,
    outputs: Vec<OutputDevice>,
    sessions: Vec<AppSession>,
}

impl SoundState {
    pub fn new(volume: Rc<Volume>) -> Self {
        let mut s = Self {
            volume,
            level: 0.0,
            muted: false,
            outputs: Vec::new(),
            sessions: Vec::new(),
        };
        s.refresh_all();
        s
    }

    pub fn refresh_volume(&mut self) {
        if let Some((level, muted)) = self.volume.read() {
            self.level = level;
            self.muted = muted;
        }
    }

    pub fn refresh_all(&mut self) {
        self.refresh_volume();
        self.outputs = self.volume.outputs();
        self.sessions = self.volume.sessions(MAX_APPS, app::name_for_pid);
    }

    pub fn spec(&self) -> PanelSpec {
        let apps: Vec<(&str, f32, bool)> = self
            .sessions
            .iter()
            .map(|a| (a.name.as_str(), a.level, a.muted))
            .collect();
        sound_spec(self.level, self.muted, &self.outputs, &apps)
    }

    pub fn handle(&mut self, ev: Event) -> Outcome {
        match ev {
            Event::Slide(ID_MASTER_SLIDER, val) => {
                let val = val.clamp(0.0, 1.0);
                self.level = val;
                self.muted = false;
                self.volume.set(val);
                Outcome::Update(self.spec())
            }
            Event::WheelSlider(ID_MASTER_SLIDER, notches, fine) => {
                let next =
                    ((self.level + notches as f32 * volume::step(fine)) * 100.0).round() / 100.0;
                let next = next.clamp(0.0, 1.0);
                self.level = next;
                self.muted = false;
                self.volume.set(next);
                Outcome::Update(self.spec())
            }
            Event::Click(ID_MASTER_MUTE) => {
                self.muted = !self.muted;
                self.volume.set_muted(self.muted);
                Outcome::Update(self.spec())
            }
            Event::Click(ID_SOUND_SETTINGS) => {
                system::open("ms-settings:sound", None);
                Outcome::Close
            }
            Event::Click(id) if (ID_OUTPUT_BASE..ID_APP_SLIDER_BASE).contains(&id) => {
                let idx = (id - ID_OUTPUT_BASE) as usize;
                if let Some(dev) = self.outputs.get(idx) {
                    if !dev.default {
                        let target = dev.id.clone();
                        if self.volume.set_default_output(&target).is_ok() {
                            self.volume.rebind();
                            self.refresh_all();
                            return Outcome::Update(self.spec());
                        }
                    }
                }
                Outcome::Keep
            }
            Event::Slide(id, val) if (ID_APP_SLIDER_BASE..ID_APP_MUTE_BASE).contains(&id) => {
                let idx = (id - ID_APP_SLIDER_BASE) as usize;
                if let Some(app) = self.sessions.get_mut(idx) {
                    app.set_volume(val);
                    return Outcome::Update(self.spec());
                }
                Outcome::Keep
            }
            Event::WheelSlider(id, notches, fine)
                if (ID_APP_SLIDER_BASE..ID_APP_MUTE_BASE).contains(&id) =>
            {
                let idx = (id - ID_APP_SLIDER_BASE) as usize;
                if let Some(app) = self.sessions.get_mut(idx) {
                    let next =
                        ((app.level + notches as f32 * volume::step(fine)) * 100.0).round() / 100.0;
                    app.set_volume(next.clamp(0.0, 1.0));
                    return Outcome::Update(self.spec());
                }
                Outcome::Keep
            }
            Event::Click(id) if id >= ID_APP_MUTE_BASE => {
                let idx = (id - ID_APP_MUTE_BASE) as usize;
                if let Some(app) = self.sessions.get_mut(idx) {
                    app.set_muted(!app.muted);
                    return Outcome::Update(self.spec());
                }
                Outcome::Keep
            }
            _ => Outcome::Keep,
        }
    }
}

/// Bangun spesifikasi panel Suara (murni, bisa dites tanpa COM).
pub fn sound_spec(
    level: f32,
    muted: bool,
    outputs: &[OutputDevice],
    apps: &[(&str, f32, bool)],
) -> PanelSpec {
    let right = if muted {
        "Muted".into()
    } else {
        format!("{}%", (level.clamp(0.0, 1.0) * 100.0).round() as u32)
    };
    let mut widgets = vec![
        Widget::Title {
            label: "Sound".into(),
            right,
            toggle: None,
        },
        Widget::Slider {
            id: ID_MASTER_SLIDER,
            mute_id: ID_MASTER_MUTE,
            value: level.clamp(0.0, 1.0),
            muted,
            left_icon: if muted {
                ICON_SPEAKER_MUTE
            } else {
                ICON_SPEAKER_LOW
            },
            right_icon: ICON_SPEAKER_HIGH,
        },
        Widget::Separator,
        Widget::SectionHeader {
            label: "Output".into(),
        },
    ];
    if outputs.is_empty() {
        widgets.push(Widget::Subtitle {
            text: "No Output Devices".into(),
        });
    } else {
        for (i, dev) in outputs.iter().enumerate() {
            widgets.push(Widget::CircleRow {
                id: ID_OUTPUT_BASE + i as u32,
                label: dev.name.clone(),
                icon: if dev.headphones {
                    ICON_DEVICE_HEADPHONES
                } else {
                    ICON_DEVICE_SPEAKER
                },
                active: dev.default,
            });
        }
    }
    if !apps.is_empty() {
        widgets.push(Widget::Separator);
        widgets.push(Widget::SectionHeader {
            label: "Apps".into(),
        });
        for (i, &(name, app_level, app_muted)) in apps.iter().take(MAX_APPS).enumerate() {
            widgets.push(Widget::LabeledSlider {
                id: ID_APP_SLIDER_BASE + i as u32,
                mute_id: ID_APP_MUTE_BASE + i as u32,
                label: name.into(),
                value: app_level.clamp(0.0, 1.0),
                muted: app_muted,
            });
        }
    }
    widgets.push(Widget::Separator);
    widgets.push(Widget::ActionRow {
        id: ID_SOUND_SETTINGS,
        label: "Sound Settings…".into(),
        height: 28.0,
    });
    PanelSpec {
        width: 320.0,
        radius: 10.0,
        margin: 14.0,
        top_pad: 10.0,
        bottom_pad: 6.0,
        widgets,
        enter_id: None,
    }
}

/// Keadaan panel Wi-Fi selama terbuka.
pub struct WifiPanel {
    state: WifiState,
    notify: Notify,
    tag: usize,
}

impl WifiPanel {
    pub fn new(notify: Notify, tag: usize) -> Self {
        Self {
            state: radios::read_wifi(),
            notify,
            tag,
        }
    }

    pub fn refresh(&mut self) {
        self.state = radios::read_wifi();
    }

    pub fn spec(&self) -> PanelSpec {
        wifi_spec(&self.state)
    }

    pub fn handle(&mut self, ev: Event) -> Outcome {
        match ev {
            Event::Toggle(ID_WIFI_TOGGLE) => {
                let target_on = self.state.radio != RadioPower::On;
                self.state.radio = if target_on {
                    RadioPower::On
                } else {
                    RadioPower::Off
                };
                radios::set_radio(RadioKind::WiFi, target_on, self.notify, self.tag);
                Outcome::Update(self.spec())
            }
            Event::Click(ID_WIFI_CONNECTED) => {
                if self.state.location_denied {
                    system::open("ms-availablenetworks:", None);
                    return Outcome::Close;
                }
                radios::disconnect_wifi(self.notify, self.tag);
                Outcome::Keep
            }
            Event::Click(ID_WIFI_WIN_LIST) => {
                system::open("ms-availablenetworks:", None);
                Outcome::Close
            }
            Event::Click(ID_WIFI_SETTINGS) => {
                system::open("ms-settings:network-wifi", None);
                Outcome::Close
            }
            Event::Click(id) if (ID_WIFI_AVAIL_BASE..ID_WIFI_SAVED_BASE).contains(&id) => {
                let idx = (id - ID_WIFI_AVAIL_BASE) as usize;
                if let Some(net) = self.state.available.get(idx) {
                    if net.known {
                        radios::connect_profile(net.ssid.clone(), self.notify, self.tag);
                        return Outcome::Keep;
                    }
                    system::open("ms-availablenetworks:", None);
                    return Outcome::Close;
                }
                Outcome::Keep
            }
            Event::Click(id) if id >= ID_WIFI_SAVED_BASE => {
                let idx = (id - ID_WIFI_SAVED_BASE) as usize;
                if let Some(name) = self.state.saved.get(idx) {
                    radios::connect_profile(name.clone(), self.notify, self.tag);
                }
                Outcome::Keep
            }
            _ => Outcome::Keep,
        }
    }
}

/// Bangun spesifikasi panel Wi-Fi (spesifikasi 3.7, lebar 298, radius 12; murni).
pub fn wifi_spec(s: &WifiState) -> PanelSpec {
    let toggle =
        (s.radio != RadioPower::Unavailable).then_some((ID_WIFI_TOGGLE, s.radio == RadioPower::On));
    let mut widgets = vec![Widget::Title {
        label: "Wi-Fi".into(),
        right: String::new(),
        toggle,
    }];
    if s.ethernet {
        widgets.push(Widget::Subtitle {
            text: "Ethernet — Connected".into(),
        });
    }
    match s.radio {
        RadioPower::Unavailable => {
            widgets.push(Widget::Subtitle {
                text: "No Wi-Fi adapter found".into(),
            });
        }
        RadioPower::Off => {
            widgets.push(Widget::Subtitle {
                text: "Wi-Fi is turned off".into(),
            });
        }
        RadioPower::On => {
            if let Some((ssid, arcs)) = &s.connected {
                widgets.push(Widget::SectionHeader {
                    label: "Known Network".into(),
                });
                widgets.push(Widget::CircleRow {
                    id: ID_WIFI_CONNECTED,
                    label: ssid.clone(),
                    icon: radios::wifi_icon(*arcs),
                    active: true,
                });
            }
            if !s.available.is_empty() {
                widgets.push(Widget::SectionHeader {
                    label: "Other Networks".into(),
                });
                for (i, net) in s.available.iter().enumerate() {
                    let arcs = if net.signal >= 72 {
                        3
                    } else if net.signal >= 45 {
                        2
                    } else {
                        1
                    };
                    widgets.push(Widget::CircleRow {
                        id: ID_WIFI_AVAIL_BASE + i as u32,
                        label: net.ssid.clone(),
                        icon: radios::wifi_icon(arcs),
                        active: false,
                    });
                }
            } else if !s.saved.is_empty() {
                widgets.push(Widget::SectionHeader {
                    label: "Saved Networks".into(),
                });
                for (i, name) in s.saved.iter().enumerate() {
                    widgets.push(Widget::CircleRow {
                        id: ID_WIFI_SAVED_BASE + i as u32,
                        label: name.clone(),
                        icon: radios::wifi_icon(3),
                        active: false,
                    });
                }
            }
            if s.location_denied {
                widgets.push(Widget::Subtitle {
                    text: "Location is off — nearby scan unavailable.".into(),
                });
                widgets.push(Widget::ActionRow {
                    id: ID_WIFI_WIN_LIST,
                    label: "Windows Wi-Fi List…".into(),
                    height: 28.0,
                });
            }
        }
    }
    widgets.push(Widget::Separator);
    widgets.push(Widget::ActionRow {
        id: ID_WIFI_SETTINGS,
        label: "Wi-Fi Settings…".into(),
        height: 30.0,
    });
    PanelSpec {
        width: 298.0,
        radius: 12.0,
        margin: 14.0,
        top_pad: 10.0,
        bottom_pad: 6.0,
        widgets,
        enter_id: None,
    }
}
/// Keadaan panel Bluetooth selama terbuka.
pub struct BtPanel {
    state: BtState,
    notify: Notify,
    tag: usize,
}

impl BtPanel {
    pub fn new(notify: Notify, tag: usize) -> Self {
        Self {
            state: radios::read_bluetooth(),
            notify,
            tag,
        }
    }

    pub fn refresh(&mut self) {
        self.state = radios::read_bluetooth();
    }

    pub fn spec(&self) -> PanelSpec {
        bt_spec(&self.state)
    }

    pub fn handle(&mut self, ev: Event) -> Outcome {
        match ev {
            Event::Toggle(ID_BT_TOGGLE) => {
                let target_on = self.state.radio != RadioPower::On;
                self.state.radio = if target_on {
                    RadioPower::On
                } else {
                    RadioPower::Off
                };
                radios::set_radio(RadioKind::Bluetooth, target_on, self.notify, self.tag);
                Outcome::Update(self.spec())
            }
            Event::Click(ID_BT_SETTINGS) => {
                system::open("ms-settings:bluetooth", None);
                Outcome::Close
            }
            Event::Click(id) if id >= ID_BT_DEV_BASE => {
                system::open("ms-settings:bluetooth", None);
                Outcome::Close
            }
            _ => Outcome::Keep,
        }
    }
}

/// Bangun spesifikasi panel Bluetooth (lebar 298, radius 12; murni).
pub fn bt_spec(s: &BtState) -> PanelSpec {
    let toggle =
        (s.radio != RadioPower::Unavailable).then_some((ID_BT_TOGGLE, s.radio == RadioPower::On));
    let mut widgets = vec![Widget::Title {
        label: "Bluetooth".into(),
        right: String::new(),
        toggle,
    }];
    match s.radio {
        RadioPower::Unavailable => {
            widgets.push(Widget::Subtitle {
                text: "No Bluetooth adapter found".into(),
            });
        }
        RadioPower::Off => {
            widgets.push(Widget::Subtitle {
                text: "Bluetooth is turned off".into(),
            });
        }
        RadioPower::On => {
            widgets.push(Widget::SectionHeader {
                label: "Devices".into(),
            });
            if s.devices.is_empty() {
                widgets.push(Widget::Subtitle {
                    text: "No Paired Devices".into(),
                });
            } else {
                for (i, dev) in s.devices.iter().enumerate() {
                    widgets.push(Widget::CircleRow {
                        id: ID_BT_DEV_BASE + i as u32,
                        label: dev.name.clone(),
                        icon: dev.icon,
                        active: dev.connected,
                    });
                }
            }
        }
    }
    widgets.push(Widget::Separator);
    widgets.push(Widget::ActionRow {
        id: ID_BT_SETTINGS,
        label: "Bluetooth Settings…".into(),
        height: 30.0,
    });
    PanelSpec {
        width: 298.0,
        radius: 12.0,
        margin: 14.0,
        top_pad: 10.0,
        bottom_pad: 6.0,
        widgets,
        enter_id: None,
    }
}

/// Mode Focus aktif (persisten selama proses berjalan, siap untuk Tahap 11).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FocusMode {
    #[default]
    Off,
    DoNotDisturb,
    Work,
    Sleep,
    ReduceInterruptions,
}

impl FocusMode {
    pub fn label(self) -> &'static str {
        match self {
            FocusMode::Off => "",
            FocusMode::DoNotDisturb => "Do Not Disturb",
            FocusMode::Work => "Work",
            FocusMode::Sleep => "Sleep",
            FocusMode::ReduceInterruptions => "Reduce Interruptions",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CcPage {
    Main,
    Wifi,
    Bluetooth,
    Focus,
    Display,
    Sound,
}

/// State panel Pusat Kontrol Sequoia (spesifikasi 3.14).
pub struct ControlCenterPanel {
    page: CcPage,
    wifi: WifiState,
    bt: BtState,
    focus: FocusMode,
    monitors: Vec<MonitorBrightness>,
    fallback_brightness: Option<u8>,
    dark_mode: bool,
    volume: Option<Rc<Volume>>,
    outputs: Vec<OutputDevice>,
    media: Option<MediaSummary>,
    notify: Notify,
    open_settings: Notify,
    tag: usize,
    /// Tahoe/Golden Gate: halaman utama memakai kisi modul kaca (`CcGrid`).
    liquid: bool,
}

impl ControlCenterPanel {
    pub fn new(
        volume: Option<Rc<Volume>>,
        fallback_brightness: Option<u8>,
        focus: FocusMode,
        notify: Notify,
        open_settings: Notify,
        tag: usize,
    ) -> Self {
        Self {
            page: CcPage::Main,
            wifi: radios::read_wifi(),
            bt: radios::read_bluetooth(),
            focus,
            monitors: brightness::cached_monitors(),
            fallback_brightness,
            dark_mode: brightness::is_dark_mode(),
            outputs: volume.as_ref().map(|v| v.outputs()).unwrap_or_default(),
            volume,
            media: pill::media_snapshot(),
            notify,
            open_settings,
            tag,
            liquid: false,
        }
    }

    /// Pakai tata letak Tahoe/Golden Gate untuk halaman utama.
    pub fn set_liquid(&mut self, liquid: bool) {
        self.liquid = liquid;
    }

    pub fn focus(&self) -> FocusMode {
        self.focus
    }

    pub fn refresh_radios(&mut self) {
        self.wifi = radios::read_wifi();
        self.bt = radios::read_bluetooth();
    }

    pub fn refresh_brightness(&mut self) {
        self.monitors = brightness::cached_monitors();
        if let Some(m) = self.monitors.first() {
            self.fallback_brightness = Some(m.value);
        }
    }

    pub fn set_system_brightness(&mut self, percent: u8) {
        let pct = percent.min(100);
        self.fallback_brightness = Some(pct);
        if let Some(m) = self
            .monitors
            .iter_mut()
            .find(|m| matches!(m.kind, brightness::BrightnessKind::Wmi { .. }))
        {
            m.value = pct;
        }
    }

    pub fn refresh_audio(&mut self) {
        self.outputs = self
            .volume
            .as_ref()
            .map(|v| v.outputs())
            .unwrap_or_default();
    }

    pub fn refresh_theme(&mut self) {
        self.dark_mode = brightness::is_dark_mode();
    }

    fn primary_brightness(&self) -> (f32, String, bool) {
        if let Some(m) = self.monitors.first() {
            (f32::from(m.value) / 100.0, format!("{}%", m.value), true)
        } else if let Some(pct) = self.fallback_brightness {
            (f32::from(pct) / 100.0, format!("{pct}%"), false)
        } else {
            (0.5, "Unavailable".into(), false)
        }
    }

    fn wifi_subtitle(&self) -> String {
        match self.wifi.radio {
            RadioPower::Off => "Off".into(),
            RadioPower::Unavailable => {
                if self.wifi.ethernet {
                    "Ethernet".into()
                } else {
                    "Unavailable".into()
                }
            }
            RadioPower::On => {
                if let Some((ssid, _)) = &self.wifi.connected {
                    ssid.clone()
                } else if self.wifi.ethernet {
                    "Ethernet".into()
                } else {
                    "Not Connected".into()
                }
            }
        }
    }

    fn bt_subtitle(&self) -> String {
        match self.bt.radio {
            RadioPower::Off => "Off".into(),
            RadioPower::Unavailable => "Unavailable".into(),
            RadioPower::On => {
                let connected: Vec<&str> = self
                    .bt
                    .devices
                    .iter()
                    .filter(|d| d.connected)
                    .map(|d| d.name.as_str())
                    .collect();
                match connected.len() {
                    0 => "On".into(),
                    1 => connected[0].to_string(),
                    n => format!("{} +{}", connected[0], n - 1),
                }
            }
        }
    }

    pub fn spec(&self) -> PanelSpec {
        match self.page {
            CcPage::Main => self.main_spec(),
            CcPage::Wifi => self.wifi_detail_spec(),
            CcPage::Bluetooth => self.bt_detail_spec(),
            CcPage::Focus => self.focus_detail_spec(),
            CcPage::Display => self.display_detail_spec(),
            CcPage::Sound => self.sound_detail_spec(),
        }
    }

    fn main_spec(&self) -> PanelSpec {
        let spec = self.sequoia_main_spec();
        if self.liquid {
            liquid_main_spec(spec, self.dark_mode)
        } else {
            spec
        }
    }

    fn sequoia_main_spec(&self) -> PanelSpec {
        let (bright_val, bright_status, bright_enabled) = self.primary_brightness();
        let (vol, muted) = self
            .volume
            .as_ref()
            .and_then(|v| v.read())
            .unwrap_or((0.0, true));
        let (media_title, media_artist, media_playing, media_tint) = match &self.media {
            Some(m) => (m.title.clone(), m.artist.clone(), m.playing, m.tint),
            None => (String::new(), String::new(), false, None),
        };
        let wifi_active = self.wifi.radio == RadioPower::On || self.wifi.ethernet;
        let bt_active = self.bt.radio == RadioPower::On;
        let focus_active = self.focus != FocusMode::Off;
        PanelSpec {
            width: 320.0,
            radius: 18.0,
            margin: 10.0,
            top_pad: 10.0,
            bottom_pad: 10.0,
            widgets: vec![
                Widget::CcTopRow {
                    conn: Box::new([
                        CcConnRow {
                            circle_id: if self.wifi.radio != RadioPower::Unavailable {
                                ID_CC_WIFI_CIRCLE
                            } else {
                                ID_CC_WIFI_DETAIL
                            },
                            detail_id: ID_CC_WIFI_DETAIL,
                            icon: ICON_WIFI,
                            title: "Wi-Fi".into(),
                            subtitle: self.wifi_subtitle(),
                            active: wifi_active,
                        },
                        CcConnRow {
                            circle_id: if self.bt.radio != RadioPower::Unavailable {
                                ID_CC_BT_CIRCLE
                            } else {
                                ID_CC_BT_DETAIL
                            },
                            detail_id: ID_CC_BT_DETAIL,
                            icon: ICON_BT,
                            title: "Bluetooth".into(),
                            subtitle: self.bt_subtitle(),
                            active: bt_active,
                        },
                        CcConnRow {
                            circle_id: ID_CC_AIRDROP,
                            detail_id: ID_CC_AIRDROP,
                            icon: ICON_AIRDROP,
                            title: "AirDrop".into(),
                            subtitle: "Nearby".into(),
                            active: false,
                        },
                    ]),
                    focus_id: ID_CC_FOCUS,
                    focus_label: "Focus".into(),
                    focus_sub: self.focus.label().into(),
                    focus_active,
                    left_small: CcSmallTile {
                        id: ID_CC_STAGE,
                        icon: ICON_STAGE,
                        label: "Stage Manager".into(),
                        active: false,
                    },
                    right_small: CcSmallTile {
                        id: ID_CC_MIRROR,
                        icon: ICON_MIRROR,
                        label: "Screen Mirroring".into(),
                        active: false,
                    },
                },
                Widget::CcSliderTile {
                    title: "Display".into(),
                    status: bright_status,
                    header_id: ID_CC_DISPLAY_HEADER,
                    slider_id: ID_CC_DISPLAY_SLIDER,
                    mute_id: 0,
                    action_id: 0,
                    action_icon: "",
                    value: bright_val,
                    muted: false,
                    enabled: bright_enabled,
                    left_icon: ICON_BRIGHT_LOW,
                    right_icon: ICON_BRIGHT_HIGH,
                },
                Widget::CcSliderTile {
                    title: "Sound".into(),
                    status: if muted {
                        "Muted".into()
                    } else {
                        format!("{}%", (vol * 100.0).round() as u32)
                    },
                    header_id: ID_CC_SOUND_HEADER,
                    slider_id: ID_CC_SOUND_SLIDER,
                    mute_id: ID_CC_SOUND_MUTE,
                    action_id: ID_CC_SOUND_OUTPUT_BTN,
                    action_icon: ICON_DEVICE_SPEAKER,
                    value: vol,
                    muted,
                    enabled: self.volume.is_some(),
                    left_icon: if muted || vol < 0.005 {
                        ICON_SPEAKER_MUTE
                    } else {
                        ICON_SPEAKER_LOW
                    },
                    right_icon: ICON_SPEAKER_HIGH,
                },
                Widget::CcMediaTile {
                    title: media_title,
                    artist: media_artist,
                    playing: media_playing,
                    play_id: ID_CC_MEDIA_PLAY,
                    next_id: ID_CC_MEDIA_NEXT,
                    tint: media_tint,
                },
                Widget::CcBottomRow {
                    edit_id: ID_CC_EDIT,
                    shot_id: ID_CC_SCREENSHOT,
                },
            ],
            enter_id: None,
        }
    }

    fn wifi_detail_spec(&self) -> PanelSpec {
        let mut base = wifi_spec(&self.wifi);
        let toggle = (self.wifi.radio != RadioPower::Unavailable)
            .then_some((ID_WIFI_TOGGLE, self.wifi.radio == RadioPower::On));
        if !base.widgets.is_empty() {
            base.widgets[0] = Widget::BackHeader {
                back_id: ID_CC_BACK,
                label: "Wi-Fi".into(),
                toggle,
            };
        }
        // Batasi Other/Saved Networks maksimal 6 sesuai spesifikasi 3.14.
        let mut other_count = 0usize;
        base.widgets.retain(|w| {
            if let Widget::CircleRow { id, .. } = w {
                if *id >= ID_WIFI_AVAIL_BASE {
                    other_count += 1;
                    return other_count <= 6;
                }
            }
            true
        });
        base.width = 320.0;
        base.radius = 18.0;
        base
    }

    fn bt_detail_spec(&self) -> PanelSpec {
        let mut base = bt_spec(&self.bt);
        let toggle = (self.bt.radio != RadioPower::Unavailable)
            .then_some((ID_BT_TOGGLE, self.bt.radio == RadioPower::On));
        if !base.widgets.is_empty() {
            base.widgets[0] = Widget::BackHeader {
                back_id: ID_CC_BACK,
                label: "Bluetooth".into(),
                toggle,
            };
        }
        let mut dev_count = 0usize;
        base.widgets.retain(|w| {
            if let Widget::CircleRow { id, .. } = w {
                if *id >= ID_BT_DEV_BASE {
                    dev_count += 1;
                    return dev_count <= 6;
                }
            }
            true
        });
        base.width = 320.0;
        base.radius = 18.0;
        base
    }

    fn focus_detail_spec(&self) -> PanelSpec {
        let modes = [
            (ID_CC_FOCUS_DND, FocusMode::DoNotDisturb, ICON_FOCUS_DND),
            (ID_CC_FOCUS_WORK, FocusMode::Work, ICON_FOCUS_WORK),
            (ID_CC_FOCUS_SLEEP, FocusMode::Sleep, ICON_FOCUS_SLEEP),
            (
                ID_CC_FOCUS_REDUCE,
                FocusMode::ReduceInterruptions,
                ICON_FOCUS_REDUCE,
            ),
        ];
        let mut widgets = vec![Widget::BackHeader {
            back_id: ID_CC_BACK,
            label: "Focus".into(),
            toggle: None,
        }];
        for (id, mode, icon) in modes {
            widgets.push(Widget::CircleRow {
                id,
                label: mode.label().into(),
                icon,
                active: self.focus == mode,
            });
        }
        widgets.push(Widget::Separator);
        widgets.push(Widget::ActionRow {
            id: ID_CC_FOCUS_SETTINGS,
            label: "Focus Settings…".into(),
            height: 30.0,
        });
        PanelSpec {
            width: 320.0,
            radius: 18.0,
            margin: 14.0,
            top_pad: 10.0,
            bottom_pad: 8.0,
            widgets,
            enter_id: None,
        }
    }

    fn display_detail_spec(&self) -> PanelSpec {
        let mut widgets = vec![Widget::BackHeader {
            back_id: ID_CC_BACK,
            label: "Display".into(),
            toggle: None,
        }];
        if self.monitors.is_empty() {
            widgets.push(Widget::Subtitle {
                text: "No controllable displays found".into(),
            });
        } else if self.monitors.len() == 1 {
            let m = &self.monitors[0];
            widgets.push(Widget::SectionHeader {
                label: format!("{} — {}%", m.name, m.value),
            });
            widgets.push(Widget::Slider {
                id: ID_CC_MON_SLIDER_BASE,
                mute_id: 0,
                value: f32::from(m.value) / 100.0,
                muted: false,
                left_icon: ICON_BRIGHT_LOW,
                right_icon: ICON_BRIGHT_HIGH,
            });
        } else {
            widgets.push(Widget::SectionHeader {
                label: "Brightness".into(),
            });
            for (i, m) in self.monitors.iter().enumerate() {
                widgets.push(Widget::LabeledSlider {
                    id: ID_CC_MON_SLIDER_BASE + i as u32,
                    mute_id: 0,
                    label: m.name.clone(),
                    value: f32::from(m.value) / 100.0,
                    muted: false,
                });
            }
        }
        widgets.push(Widget::Separator);
        widgets.push(Widget::CcCardPair {
            left: CcSmallTile {
                id: ID_CC_DARK_MODE,
                icon: ICON_DARK_MODE,
                label: "Dark Mode".into(),
                active: self.dark_mode,
            },
            right: CcSmallTile {
                id: ID_CC_NIGHT_SHIFT,
                icon: ICON_NIGHT_SHIFT,
                label: "Night Shift".into(),
                active: false,
            },
        });
        widgets.push(Widget::Separator);
        widgets.push(Widget::ActionRow {
            id: ID_CC_DISPLAY_SETTINGS,
            label: "Displays Settings…".into(),
            height: 30.0,
        });
        PanelSpec {
            width: 320.0,
            radius: 18.0,
            margin: 14.0,
            top_pad: 10.0,
            bottom_pad: 8.0,
            widgets,
            enter_id: None,
        }
    }

    fn sound_detail_spec(&self) -> PanelSpec {
        let (vol, muted) = self
            .volume
            .as_ref()
            .and_then(|v| v.read())
            .unwrap_or((0.0, true));
        let mut widgets = vec![
            Widget::BackHeader {
                back_id: ID_CC_BACK,
                label: "Sound".into(),
                toggle: None,
            },
            Widget::Slider {
                id: ID_CC_SOUND_SLIDER,
                mute_id: ID_CC_SOUND_MUTE,
                value: vol,
                muted,
                left_icon: if muted || vol < 0.005 {
                    ICON_SPEAKER_MUTE
                } else {
                    ICON_SPEAKER_LOW
                },
                right_icon: ICON_SPEAKER_HIGH,
            },
        ];
        if !self.outputs.is_empty() {
            widgets.push(Widget::Separator);
            widgets.push(Widget::SectionHeader {
                label: "Output".into(),
            });
            for (i, dev) in self.outputs.iter().enumerate() {
                widgets.push(Widget::CircleRow {
                    id: ID_OUTPUT_BASE + i as u32,
                    label: dev.name.clone(),
                    icon: if dev.headphones {
                        ICON_DEVICE_HEADPHONES
                    } else {
                        ICON_DEVICE_SPEAKER
                    },
                    active: dev.default,
                });
            }
        }
        widgets.push(Widget::Separator);
        widgets.push(Widget::ActionRow {
            id: ID_SOUND_SETTINGS,
            label: "Sound Settings…".into(),
            height: 30.0,
        });
        PanelSpec {
            width: 320.0,
            radius: 18.0,
            margin: 14.0,
            top_pad: 10.0,
            bottom_pad: 8.0,
            widgets,
            enter_id: None,
        }
    }

    fn set_monitor_value(&mut self, index: usize, value: f32) {
        let pct = (value.clamp(0.0, 1.0) * 100.0).round() as u8;
        if let Some(m) = self.monitors.get_mut(index) {
            m.value = pct;
            if index == 0 {
                self.fallback_brightness = Some(pct);
            }
            brightness::set_async(m.kind.clone(), pct);
        }
    }

    pub fn handle(&mut self, ev: Event) -> Outcome {
        match ev {
            Event::Click(ID_CC_BACK) => {
                self.page = CcPage::Main;
                Outcome::Update(self.spec())
            }
            Event::Click(ID_CC_WIFI_CIRCLE) => {
                let target_on = self.wifi.radio != RadioPower::On;
                self.wifi.radio = if target_on {
                    RadioPower::On
                } else {
                    RadioPower::Off
                };
                radios::set_radio(RadioKind::WiFi, target_on, self.notify, self.tag);
                Outcome::Update(self.spec())
            }
            Event::Toggle(ID_WIFI_TOGGLE) if self.page == CcPage::Wifi => {
                let target_on = self.wifi.radio != RadioPower::On;
                self.wifi.radio = if target_on {
                    RadioPower::On
                } else {
                    RadioPower::Off
                };
                radios::set_radio(RadioKind::WiFi, target_on, self.notify, self.tag);
                Outcome::Update(self.spec())
            }
            Event::Click(ID_CC_WIFI_DETAIL) => {
                self.wifi = radios::read_wifi();
                self.page = CcPage::Wifi;
                Outcome::Update(self.spec())
            }
            Event::Click(ID_CC_BT_CIRCLE) => {
                let target_on = self.bt.radio != RadioPower::On;
                self.bt.radio = if target_on {
                    RadioPower::On
                } else {
                    RadioPower::Off
                };
                radios::set_radio(RadioKind::Bluetooth, target_on, self.notify, self.tag);
                Outcome::Update(self.spec())
            }
            Event::Toggle(ID_BT_TOGGLE) if self.page == CcPage::Bluetooth => {
                let target_on = self.bt.radio != RadioPower::On;
                self.bt.radio = if target_on {
                    RadioPower::On
                } else {
                    RadioPower::Off
                };
                radios::set_radio(RadioKind::Bluetooth, target_on, self.notify, self.tag);
                Outcome::Update(self.spec())
            }
            Event::Click(ID_CC_BT_DETAIL) => {
                self.bt = radios::read_bluetooth();
                self.page = CcPage::Bluetooth;
                Outcome::Update(self.spec())
            }
            Event::Click(ID_CC_AIRDROP) => {
                system::open("ms-settings:crossdevice", None);
                Outcome::Close
            }
            Event::Click(ID_CC_FOCUS) => {
                self.page = CcPage::Focus;
                Outcome::Update(self.spec())
            }
            Event::Click(ID_CC_STAGE) => {
                system::open("ms-settings:multitasking", None);
                Outcome::Close
            }
            Event::Click(ID_CC_MIRROR) => {
                system::open("ms-settings:project", None);
                Outcome::Close
            }
            Event::Click(ID_CC_DISPLAY_HEADER) => {
                self.dark_mode = brightness::is_dark_mode();
                self.page = CcPage::Display;
                Outcome::Update(self.spec())
            }
            Event::Click(ID_CC_SOUND_HEADER) | Event::Click(ID_CC_SOUND_OUTPUT_BTN) => {
                self.refresh_audio();
                self.page = CcPage::Sound;
                Outcome::Update(self.spec())
            }
            Event::Slide(ID_CC_DISPLAY_SLIDER, v) => {
                self.set_monitor_value(0, v);
                Outcome::Update(self.spec())
            }
            Event::WheelSlider(ID_CC_DISPLAY_SLIDER, notches, fine) => {
                if let Some(m) = self.monitors.first() {
                    let step = if fine { 0.02 } else { 0.05 };
                    let next = (f32::from(m.value) / 100.0 + notches as f32 * step).clamp(0.0, 1.0);
                    self.set_monitor_value(0, next);
                    return Outcome::Update(self.spec());
                }
                Outcome::Keep
            }
            Event::Slide(id, v) if id >= ID_CC_MON_SLIDER_BASE => {
                self.set_monitor_value((id - ID_CC_MON_SLIDER_BASE) as usize, v);
                Outcome::Update(self.spec())
            }
            Event::WheelSlider(id, notches, fine) if id >= ID_CC_MON_SLIDER_BASE => {
                let idx = (id - ID_CC_MON_SLIDER_BASE) as usize;
                if let Some(m) = self.monitors.get(idx) {
                    let step = if fine { 0.02 } else { 0.05 };
                    let next = (f32::from(m.value) / 100.0 + notches as f32 * step).clamp(0.0, 1.0);
                    self.set_monitor_value(idx, next);
                    return Outcome::Update(self.spec());
                }
                Outcome::Keep
            }
            Event::Slide(ID_CC_SOUND_SLIDER, v) => {
                if let Some(vol) = &self.volume {
                    vol.set(v.clamp(0.0, 1.0));
                }
                Outcome::Update(self.spec())
            }
            Event::WheelSlider(ID_CC_SOUND_SLIDER, notches, fine) => {
                if let Some(vol) = &self.volume {
                    let cur = vol.read().map(|(l, _)| l).unwrap_or(0.0);
                    let next =
                        ((cur + notches as f32 * volume::step(fine)) * 100.0).round() / 100.0;
                    vol.set(next.clamp(0.0, 1.0));
                }
                Outcome::Update(self.spec())
            }
            Event::Click(ID_CC_SOUND_MUTE) => {
                if let Some(vol) = &self.volume {
                    let muted = vol.read().map(|(_, m)| m).unwrap_or(false);
                    vol.set_muted(!muted);
                }
                Outcome::Update(self.spec())
            }
            Event::Click(ID_CC_MEDIA_PLAY) => {
                pill::media_play_pause();
                if let Some(m) = self.media.as_mut() {
                    m.playing = !m.playing;
                }
                Outcome::Update(self.spec())
            }
            Event::Click(ID_CC_MEDIA_NEXT) => {
                pill::media_next();
                Outcome::Keep
            }
            Event::Click(ID_CC_MEDIA_PREV) => {
                pill::media_previous();
                Outcome::Keep
            }
            Event::Click(ID_CC_EDIT) => {
                self.open_settings.post(0);
                Outcome::Close
            }
            Event::Click(ID_CC_SCREENSHOT) => {
                system::open("ms-screenclip:", None);
                Outcome::Close
            }
            Event::Click(ID_CC_DARK_MODE) => {
                let next = !self.dark_mode;
                if brightness::set_dark_mode(next) {
                    self.dark_mode = next;
                }
                Outcome::Update(self.spec())
            }
            Event::Click(ID_CC_NIGHT_SHIFT) => {
                system::open("ms-settings:nightlight", None);
                Outcome::Close
            }
            Event::Click(ID_CC_DISPLAY_SETTINGS) => {
                system::open("ms-settings:display", None);
                Outcome::Close
            }
            Event::Click(ID_CC_FOCUS_SETTINGS) => {
                system::open("ms-settings:quiethours", None);
                Outcome::Close
            }
            Event::Click(id @ ID_CC_FOCUS_DND..=ID_CC_FOCUS_REDUCE) => {
                let target = match id {
                    ID_CC_FOCUS_DND => FocusMode::DoNotDisturb,
                    ID_CC_FOCUS_WORK => FocusMode::Work,
                    ID_CC_FOCUS_SLEEP => FocusMode::Sleep,
                    _ => FocusMode::ReduceInterruptions,
                };
                self.focus = if self.focus == target {
                    FocusMode::Off
                } else {
                    target
                };
                Outcome::Update(self.spec())
            }
            Event::Click(ID_WIFI_CONNECTED) if self.page == CcPage::Wifi => {
                radios::disconnect_wifi(self.notify, self.tag);
                Outcome::Keep
            }
            Event::Click(ID_WIFI_WIN_LIST) if self.page == CcPage::Wifi => {
                system::open("ms-availablenetworks:", None);
                Outcome::Close
            }
            Event::Click(ID_WIFI_SETTINGS) if self.page == CcPage::Wifi => {
                system::open("ms-settings:network-wifi", None);
                Outcome::Close
            }
            Event::Click(id) if self.page == CcPage::Wifi && id >= ID_WIFI_SAVED_BASE => {
                let idx = (id - ID_WIFI_SAVED_BASE) as usize;
                if let Some(profile) = self.wifi.saved.get(idx) {
                    radios::connect_profile(profile.clone(), self.notify, self.tag);
                }
                Outcome::Keep
            }
            Event::Click(id) if self.page == CcPage::Wifi && id >= ID_WIFI_AVAIL_BASE => {
                let idx = (id - ID_WIFI_AVAIL_BASE) as usize;
                if let Some(net) = self.wifi.available.get(idx) {
                    if net.known {
                        radios::connect_profile(net.ssid.clone(), self.notify, self.tag);
                        return Outcome::Keep;
                    }
                    system::open("ms-availablenetworks:", None);
                    return Outcome::Close;
                }
                Outcome::Keep
            }
            Event::Click(ID_BT_SETTINGS) if self.page == CcPage::Bluetooth => {
                system::open("ms-settings:bluetooth", None);
                Outcome::Close
            }
            Event::Click(id) if self.page == CcPage::Bluetooth && id >= ID_BT_DEV_BASE => {
                system::open("ms-settings:bluetooth", None);
                Outcome::Close
            }
            Event::Click(ID_SOUND_SETTINGS) if self.page == CcPage::Sound => {
                system::open("ms-settings:sound", None);
                Outcome::Close
            }
            Event::Click(id)
                if self.page == CcPage::Sound && (ID_OUTPUT_BASE..ID_CC_BACK).contains(&id) =>
            {
                let idx = (id - ID_OUTPUT_BASE) as usize;
                if let Some(vol) = &self.volume {
                    if let Some(dev) = self.outputs.get(idx) {
                        if !dev.default && vol.set_default_output(&dev.id).is_ok() {
                            vol.rebind();
                            self.refresh_audio();
                            return Outcome::Update(self.spec());
                        }
                    }
                }
                Outcome::Keep
            }
            _ => Outcome::Keep,
        }
    }
}

/// Status Focus lengkap beserta batas waktu otomatis (bila dipilih).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct FocusState {
    pub mode: FocusMode,
    /// Jam:menit lokal berakhirnya Focus (ditampilkan sebagai "Until HH:MM").
    pub until_hm: Option<(u8, u8)>,
    /// Batas waktu dalam ms monotonic (`GetTickCount64`) untuk matikan otomatis.
    pub until_tick: Option<u64>,
}

impl FocusState {
    pub fn active(self) -> bool {
        self.mode != FocusMode::Off
    }

    pub fn expired(self, now_tick: u64) -> bool {
        self.active() && self.until_tick.is_some_and(|t| now_tick >= t)
    }

    pub fn clear(&mut self) {
        self.mode = FocusMode::Off;
        self.until_hm = None;
        self.until_tick = None;
    }
}

/// Hitung `(hh, mm, durasi_ms)` untuk durasi Focus: 1 jam, sampai 19:00, atau sampai 07:00 besok.
pub fn focus_deadline(now_h: u8, now_m: u8, kind: u32) -> (u8, u8, u64) {
    let now_min = u32::from(now_h) * 60 + u32::from(now_m);
    let (target_min, wait_min) = match kind {
        ID_FOCUS_1H => ((now_min + 60) % 1440, 60),
        ID_FOCUS_EVENING => {
            let eve = 19 * 60;
            if now_min < eve {
                (eve, eve - now_min)
            } else {
                (eve, 1440 - now_min + eve)
            }
        }
        _ => {
            let morn = 7 * 60;
            if now_min < morn {
                (morn, morn - now_min)
            } else {
                (morn, 1440 - now_min + morn)
            }
        }
    };
    (
        (target_min / 60) as u8,
        (target_min % 60) as u8,
        u64::from(wait_min) * 60_000,
    )
}

/// Panel Focus dari ikon bar (spesifikasi 3.11: lebar 295, margin 13).
pub fn focus_spec(s: &FocusState) -> PanelSpec {
    let mut widgets = vec![
        Widget::Title {
            label: "Focus".into(),
            right: String::new(),
            toggle: None,
        },
        Widget::Separator,
        Widget::CircleRow {
            id: ID_FOCUS_DND,
            label: "Do Not Disturb".into(),
            icon: ICON_FOCUS_DND,
            active: s.active(),
        },
    ];
    if let Some((h, m)) = s.until_hm.filter(|_| s.active()) {
        widgets.push(Widget::Subtitle {
            text: format!("Until {h:02}:{m:02}"),
        });
    }
    widgets.push(Widget::ActionRow {
        id: ID_FOCUS_1H,
        label: "    For 1 hour".into(),
        height: 25.0,
    });
    widgets.push(Widget::ActionRow {
        id: ID_FOCUS_EVENING,
        label: "    Until this evening".into(),
        height: 25.0,
    });
    widgets.push(Widget::ActionRow {
        id: ID_FOCUS_MORNING,
        label: "    Until tomorrow morning".into(),
        height: 25.0,
    });
    widgets.push(Widget::Separator);
    widgets.push(Widget::ActionRow {
        id: ID_FOCUS_SETTINGS,
        label: "Focus Settings…".into(),
        height: 28.0,
    });
    PanelSpec {
        width: 295.0,
        radius: 12.0,
        margin: 13.0,
        top_pad: 10.0,
        bottom_pad: 6.0,
        widgets,
        enter_id: None,
    }
}

pub struct FocusPanel {
    state: FocusState,
}

impl FocusPanel {
    pub fn new(state: FocusState) -> Self {
        Self { state }
    }

    pub fn state(&self) -> FocusState {
        self.state
    }

    pub fn spec(&self) -> PanelSpec {
        focus_spec(&self.state)
    }

    pub fn handle(&mut self, ev: Event, now_h: u8, now_m: u8, now_tick: u64) -> Outcome {
        match ev {
            Event::Click(ID_FOCUS_DND) => {
                if self.state.active() {
                    self.state.clear();
                } else {
                    self.state = FocusState {
                        mode: FocusMode::DoNotDisturb,
                        until_hm: None,
                        until_tick: None,
                    };
                }
                Outcome::Update(self.spec())
            }
            Event::Click(id @ ID_FOCUS_1H..=ID_FOCUS_MORNING) => {
                let (h, m, dur_ms) = focus_deadline(now_h, now_m, id);
                self.state = FocusState {
                    mode: FocusMode::DoNotDisturb,
                    until_hm: Some((h, m)),
                    until_tick: Some(now_tick.saturating_add(dur_ms)),
                };
                Outcome::Update(self.spec())
            }
            Event::Click(ID_FOCUS_SETTINGS) => {
                system::open("ms-settings:quiethours", None);
                Outcome::Close
            }
            _ => Outcome::Keep,
        }
    }
}

/// Panel Cuaca (spesifikasi 3.12: lebar 330, suhu 34 pt, 5 kolom per jam, Open Weather).
pub fn weather_spec(data: Option<&WeatherData>, cfg: &WeatherCfg) -> PanelSpec {
    let mut widgets = Vec::new();
    match data {
        Some(w) => {
            let (cond, icon, color) = weather::wmo_info(w.code);
            let unit_ch = match cfg.unit {
                TempUnit::C => "°C",
                TempUnit::F => "°F",
            };
            widgets.push(Widget::WeatherHeader {
                city: w.city.clone(),
                temp: format!("{}{}", w.display_temp(cfg.unit), unit_ch),
                condition: cond.into(),
                range: format!(
                    "H:{}°  L:{}°",
                    w.display_high(cfg.unit),
                    w.display_low(cfg.unit)
                ),
                icon,
                icon_color: cfg.colored_icons.then_some(color),
            });
            if let Some(warn) = w.storm_warning() {
                widgets.push(Widget::Subtitle { text: warn.into() });
            }
            if !w.hourly.is_empty() {
                widgets.push(Widget::Separator);
                let hours = w
                    .hourly
                    .iter()
                    .take(5)
                    .map(|h| {
                        let (_, hicon, hcol) = weather::wmo_info(h.code);
                        let t = weather::convert_temp(h.temp_c, cfg.unit).round() as i32;
                        WeatherHourCell {
                            label: h.label.clone(),
                            icon: hicon,
                            icon_color: cfg.colored_icons.then_some(hcol),
                            rain: if h.rain_pct > 0 {
                                format!("{}%", h.rain_pct)
                            } else {
                                String::new()
                            },
                            temp: format!("{t}°"),
                        }
                    })
                    .collect();
                widgets.push(Widget::WeatherHourly { hours });
            }
        }
        None => {
            widgets.push(Widget::Title {
                label: cfg.city.clone(),
                right: String::new(),
                toggle: None,
            });
            widgets.push(Widget::Subtitle {
                text: "Loading weather…".into(),
            });
        }
    }
    widgets.push(Widget::Separator);
    widgets.push(Widget::ActionRow {
        id: ID_WEATHER_OPEN,
        label: "Open Weather".into(),
        height: 33.0,
    });
    PanelSpec {
        width: 330.0,
        radius: 12.0,
        margin: 14.0,
        top_pad: 10.0,
        bottom_pad: 6.0,
        widgets,
        enter_id: Some(ID_WEATHER_OPEN),
    }
}

pub fn handle_weather(ev: Event) -> Outcome {
    match ev {
        Event::Click(ID_WEATHER_OPEN) => {
            system::open("bingweather:", None);
            Outcome::Close
        }
        _ => Outcome::Keep,
    }
}

/// Panel Notification Center (spesifikasi 3.15: kartu 344 + margin 10 = 364, tumpukan per app, widget Calendar & Clock).
pub struct NotificationCenterPanel {
    snap: NoticeSnapshot,
    expanded_app: Option<String>,
    group_apps: Vec<String>,
    close_ids: Vec<u32>,
    /// Tahoe/Golden Gate: modul kaca tanpa wadah (tanpa judul, "Clear" pill, gear Settings).
    liquid: bool,
    open_settings: Option<Notify>,
}

impl NotificationCenterPanel {
    pub fn set_liquid(&mut self, liquid: bool, open_settings: Notify) {
        self.liquid = liquid;
        self.open_settings = Some(open_settings);
    }

    pub fn new() -> Self {
        notices::want_logos();
        let mut s = Self {
            snap: notices::snapshot(),
            expanded_app: None,
            group_apps: Vec::new(),
            close_ids: Vec::new(),
            liquid: false,
            open_settings: None,
        };
        s.rebuild_index();
        s
    }

    pub fn refresh(&mut self) {
        self.snap = notices::snapshot();
        self.rebuild_index();
    }

    fn rebuild_index(&mut self) {
        self.group_apps.clear();
        self.close_ids.clear();
        for item in &self.snap.items {
            if !self.group_apps.contains(&item.app) {
                self.group_apps.push(item.app.clone());
            }
        }
    }

    pub fn spec(&mut self) -> PanelSpec {
        let cal_weekday = clock::text("%A").to_uppercase();
        let cal_day = clock::text("%e").trim().to_string();
        let cal_month = clock::text("%B %Y");
        let clock_time = clock::text("%H:%M");
        let clock_date = clock::text("%a, %d %b");
        self.build_spec(&cal_weekday, &cal_day, &cal_month, &clock_time, &clock_date)
    }

    pub fn build_spec(
        &mut self,
        cal_weekday: &str,
        cal_day: &str,
        cal_month: &str,
        clock_time: &str,
        clock_date: &str,
    ) -> PanelSpec {
        self.rebuild_index();
        let mut widgets = if self.liquid {
            Vec::new()
        } else {
            vec![Widget::Title {
                label: "Notification Center".into(),
                right: String::new(),
                toggle: None,
            }]
        };

        if self.snap.access == NoticeAccess::Denied {
            widgets.push(Widget::Subtitle {
                text: "Notification access is turned off in Windows".into(),
            });
            widgets.push(Widget::ActionRow {
                id: ID_NC_PERMISSION,
                label: "Allow Access to Notifications…".into(),
                height: 28.0,
            });
        } else if self.snap.items.is_empty() {
            widgets.push(Widget::Subtitle {
                text: "No Notifications".into(),
            });
        } else if let Some(exp) = self.expanded_app.clone() {
            widgets.push(Widget::ActionRow {
                id: ID_NC_COLLAPSE,
                label: format!("‹  {exp} — Show less"),
                height: 26.0,
            });
            let matching: Vec<_> = self
                .snap
                .items
                .iter()
                .filter(|n| n.app == exp)
                .take(20)
                .collect();
            if matching.is_empty() {
                self.expanded_app = None;
            } else {
                for n in matching {
                    let cid = ID_NC_CLOSE_BASE + self.close_ids.len() as u32;
                    self.close_ids.push(n.id);
                    widgets.push(Widget::NotifCard {
                        id: 0,
                        close_id: cid,
                        app: n.app.clone(),
                        title: n.title.clone(),
                        body: n.body.clone(),
                        time: relative_time(n.time, unix_now()),
                        icon: n.icon.clone(),
                        stack_count: 1,
                    });
                }
            }
        } else {
            for (gi, app_name) in self.group_apps.iter().take(6).enumerate() {
                let mut count = 0usize;
                let mut first = None;
                for n in &self.snap.items {
                    if &n.app == app_name {
                        if first.is_none() {
                            first = Some(n);
                        }
                        count += 1;
                    }
                }
                if let Some(n) = first {
                    let cid = ID_NC_CLOSE_BASE + self.close_ids.len() as u32;
                    self.close_ids.push(n.id);
                    widgets.push(Widget::NotifCard {
                        id: if count > 1 {
                            ID_NC_GROUP_BASE + gi as u32
                        } else {
                            0
                        },
                        close_id: cid,
                        app: n.app.clone(),
                        title: n.title.clone(),
                        body: n.body.clone(),
                        time: relative_time(n.time, unix_now()),
                        icon: n.icon.clone(),
                        stack_count: count,
                    });
                }
            }
            if self.group_apps.len() > 6 {
                widgets.push(Widget::Subtitle {
                    text: format!("{} more notifications", self.group_apps.len() - 6),
                });
            }
            if self.liquid {
                widgets.push(Widget::NcClear {
                    id: ID_NC_CLEAR_ALL,
                    label: "Clear".into(),
                });
            } else {
                widgets.push(Widget::ActionRow {
                    id: ID_NC_CLEAR_ALL,
                    label: "Clear All".into(),
                    height: 26.0,
                });
            }
        }

        widgets.push(Widget::Separator);
        widgets.push(Widget::NcWidgets {
            cal_weekday: cal_weekday.into(),
            cal_day: cal_day.into(),
            cal_month: cal_month.into(),
            clock_time: clock_time.into(),
            clock_date: clock_date.into(),
        });
        if self.liquid {
            widgets.push(Widget::NcFooter {
                gear_id: ID_NC_SETTINGS,
            });
        }

        PanelSpec {
            width: 364.0,
            radius: 16.0,
            margin: 10.0,
            top_pad: 10.0,
            bottom_pad: 10.0,
            widgets,
            enter_id: None,
        }
    }

    pub fn handle(&mut self, ev: Event) -> Outcome {
        match ev {
            Event::Refresh => {
                self.refresh();
                Outcome::Update(self.spec())
            }
            Event::Click(ID_NC_PERMISSION) => {
                system::open("ms-settings:notifications", None);
                Outcome::Close
            }
            Event::Click(ID_NC_CLEAR_ALL) => {
                notices::clear_all();
                self.snap.items.clear();
                self.expanded_app = None;
                Outcome::Update(self.spec())
            }
            Event::Click(ID_NC_SETTINGS) => {
                if let Some(n) = &self.open_settings {
                    n.post(0);
                }
                Outcome::Close
            }
            Event::Click(ID_NC_COLLAPSE) => {
                self.expanded_app = None;
                Outcome::Update(self.spec())
            }
            Event::Click(id) if (ID_NC_GROUP_BASE..ID_NC_CLOSE_BASE).contains(&id) => {
                let idx = (id - ID_NC_GROUP_BASE) as usize;
                if let Some(app_name) = self.group_apps.get(idx).cloned() {
                    self.expanded_app = Some(app_name);
                    return Outcome::Update(self.spec());
                }
                Outcome::Keep
            }
            Event::Click(id) if id >= ID_NC_CLOSE_BASE => {
                let idx = (id - ID_NC_CLOSE_BASE) as usize;
                if let Some(&notif_id) = self.close_ids.get(idx) {
                    notices::dismiss(notif_id);
                    self.snap.items.retain(|n| n.id != notif_id);
                    return Outcome::Update(self.spec());
                }
                Outcome::Keep
            }
            _ => Outcome::Keep,
        }
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Waktu notifikasi gaya macOS: "now", "5m ago", "3h ago", lalu "Yesterday" / jumlah hari.
/// `ticks` = UniversalTime WinRT (100 ns sejak 1601), `now` = detik Unix.
fn relative_time(ticks: i64, now: i64) -> String {
    if ticks <= 0 {
        return String::new();
    }
    let secs = ticks / 10_000_000 - 11_644_473_600;
    let age = (now - secs).max(0);
    match age {
        0..60 => "now".into(),
        60..3_600 => format!("{}m ago", age / 60),
        3_600..86_400 => format!("{}h ago", age / 3_600),
        86_400..172_800 => "Yesterday".into(),
        _ => format!("{}d ago", age / 86_400),
    }
}

/// Panel overflow ikon tray (`»` di bar saat `[items] tray_icons = "grouped"`).
pub struct TrayPanel {
    apps: Vec<TrayApp>,
}

impl TrayPanel {
    pub fn new() -> Self {
        Self {
            apps: tray::running_tray_apps(),
        }
    }

    pub fn spec(&self) -> PanelSpec {
        tray_spec(&self.apps)
    }

    pub fn handle(&mut self, ev: Event) -> Outcome {
        match ev {
            Event::Click(ID_TRAY_SETTINGS) => {
                system::open("ms-settings:taskbar", None);
                Outcome::Close
            }
            Event::Click(id) | Event::RightClick(id) if id >= ID_TRAY_APP_BASE => {
                let idx = (id - ID_TRAY_APP_BASE) as usize;
                let Some(app) = self.apps.get(idx).cloned() else {
                    return Outcome::Keep;
                };
                let action = if matches!(ev, Event::RightClick(_)) {
                    trayui::Action::Right
                } else {
                    trayui::Action::Left
                };
                // UIA memblokir hingga ~1 s dan butuh loop pesan sendiri: jalankan di thread pekerja
                // setelah dropdown tertutup (menu konteks aplikasi butuh fokus).
                let _ = std::thread::Builder::new()
                    .name("wictop-tray-action".into())
                    .spawn(move || {
                        let out = trayui::perform(&app.hints(), action);
                        // Ikon tidak terjangkau lewat area notifikasi: klik kiri tetap membuka
                        // jendela/exe aplikasi; klik kanan tidak punya padanan yang jujur.
                        if out == trayui::Outcome::NotFound && action == trayui::Action::Left {
                            tray::activate(&app);
                        }
                    });
                Outcome::Close
            }
            _ => Outcome::Keep,
        }
    }
}

pub fn tray_spec(apps: &[TrayApp]) -> PanelSpec {
    let mut widgets = vec![Widget::Title {
        label: "Background Apps".into(),
        right: if apps.is_empty() {
            String::new()
        } else {
            apps.len().to_string()
        },
        toggle: None,
    }];
    if apps.is_empty() {
        widgets.push(Widget::Subtitle {
            text: "No background tray apps".into(),
        });
    } else {
        for (i, app) in apps.iter().take(16).enumerate() {
            widgets.push(Widget::TrayRow {
                id: ID_TRAY_APP_BASE + i as u32,
                label: app.name.clone(),
                icon: app.icon.clone(),
            });
        }
    }
    widgets.push(Widget::Separator);
    widgets.push(Widget::ActionRow {
        id: ID_TRAY_SETTINGS,
        label: "Taskbar Tray Settings…".into(),
        height: 28.0,
    });
    PanelSpec {
        width: 270.0,
        radius: 12.0,
        margin: 14.0,
        top_pad: 10.0,
        bottom_pad: 6.0,
        widgets,
        enter_id: None,
    }
}

/// Tata letak Pusat Kontrol Tahoe/Golden Gate dari isi Sequoia yang sama: kisi
/// kapsul + Now Playing persegi + tombol bulat + Focus, lalu Display, Sound, dan "Edit Controls".
fn liquid_main_spec(spec: PanelSpec, dark_mode: bool) -> PanelSpec {
    let mut grid = None;
    let mut media = None;
    let mut sliders = Vec::new();
    for w in spec.widgets {
        match w {
            Widget::CcTopRow {
                conn,
                focus_id,
                focus_active,
                left_small,
                right_small,
                ..
            } => grid = Some((conn, focus_id, focus_active, left_small, right_small)),
            Widget::CcMediaTile {
                title,
                artist,
                playing,
                play_id,
                next_id,
                tint,
            } => {
                media = Some(CcMedia {
                    title,
                    artist,
                    playing,
                    prev_id: if play_id != 0 { ID_CC_MEDIA_PREV } else { 0 },
                    play_id,
                    next_id,
                    tint,
                })
            }
            Widget::CcSliderTile { .. } => sliders.push(w),
            _ => {}
        }
    }
    let mut widgets = Vec::new();
    if let Some((conn, focus_id, focus_active, stage, mirror)) = grid {
        widgets.push(Widget::CcGrid {
            conn,
            media: media.unwrap_or(CcMedia {
                title: String::new(),
                artist: String::new(),
                playing: false,
                prev_id: 0,
                play_id: 0,
                next_id: 0,
                tint: None,
            }),
            circles: Box::new([
                stage,
                mirror,
                CcSmallTile {
                    id: ID_CC_DARK_MODE,
                    icon: ICON_DARK_MODE,
                    label: "Dark Mode".into(),
                    active: dark_mode,
                },
                CcSmallTile {
                    id: ID_CC_SCREENSHOT,
                    icon: ICON_SCREENSHOT,
                    label: "Screenshot".into(),
                    active: false,
                },
            ]),
            focus_id,
            focus_active,
        });
    }
    widgets.extend(sliders);
    widgets.push(Widget::CcEditButton {
        id: ID_CC_EDIT,
        label: "Edit Controls".into(),
    });
    PanelSpec {
        width: 310.0,
        widgets,
        ..spec
    }
}

#[cfg(test)]
mod relative_time_tests {
    use super::relative_time;

    #[test]
    fn notification_ages_read_like_macos() {
        let now = 1_766_300_000; // detik Unix
        let at = |age: i64| (now - age + 11_644_473_600) * 10_000_000;
        assert_eq!(relative_time(at(5), now), "now");
        assert_eq!(relative_time(at(5 * 60), now), "5m ago");
        assert_eq!(relative_time(at(3 * 3600), now), "3h ago");
        assert_eq!(relative_time(at(30 * 3600), now), "Yesterday");
        assert_eq!(relative_time(at(4 * 86_400), now), "4d ago");
        assert_eq!(relative_time(0, now), "");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::menu::widgets;

    #[test]
    fn battery_panel_layout_and_text() {
        let plugged = battery_spec(Some(battery::Status {
            percent: 82,
            plugged: true,
            charging: true,
            saver: false,
        }));
        let l = widgets::layout(&plugged);
        assert_eq!((l.width, l.height), (320.0, 90.0));
        assert_eq!(
            plugged.widgets[0],
            Widget::Title {
                label: "Battery".into(),
                right: "82%".into(),
                toggle: None,
            }
        );
        assert_eq!(
            plugged.widgets[1],
            Widget::Subtitle {
                text: "Power Source: Power Adapter".into(),
            }
        );

        let unplugged = battery_spec(Some(battery::Status {
            percent: 45,
            plugged: false,
            charging: false,
            saver: false,
        }));
        assert_eq!(
            unplugged.widgets[1],
            Widget::Subtitle {
                text: "Power Source: Battery".into(),
            }
        );
    }

    #[test]
    fn sound_panel_sections_and_slider_y() {
        let outputs = vec![
            OutputDevice {
                id: "1".into(),
                name: "Speakers".into(),
                default: true,
                headphones: false,
            },
            OutputDevice {
                id: "2".into(),
                name: "Headphones".into(),
                default: false,
                headphones: true,
            },
        ];
        let apps = vec![("Spotify", 0.7, false), ("Chrome", 0.5, true)];
        let spec = sound_spec(0.42, false, &outputs, &apps);
        let l = widgets::layout(&spec);
        assert_eq!(l.width, 320.0);
        // Slider utama berada di y=30..58 (tengah y=44, dekat spesifikasi y=46).
        let (top, bottom) = l.rows[1];
        let mid = (top + bottom) / 2.0;
        assert!((mid - 44.0).abs() <= 2.5, "slider mid={mid}");
        assert!(spec
            .widgets
            .iter()
            .any(|w| matches!(w, Widget::SectionHeader { label } if label == "Output")));
        assert!(spec
            .widgets
            .iter()
            .any(|w| matches!(w, Widget::SectionHeader { label } if label == "Apps")));
        // Tanpa aplikasi: bagian Apps tidak muncul.
        let no_apps = sound_spec(0.5, true, &outputs, &[]);
        assert!(!no_apps
            .widgets
            .iter()
            .any(|w| matches!(w, Widget::SectionHeader { label } if label == "Apps")));
        assert_eq!(
            no_apps.widgets[0],
            Widget::Title {
                label: "Sound".into(),
                right: "Muted".into(),
                toggle: None,
            }
        );
    }

    #[test]
    fn wifi_and_bluetooth_panel_states() {
        let w = WifiState {
            radio: RadioPower::On,
            ethernet: true,
            connected: Some(("HomeWiFi".into(), 3)),
            available: Vec::new(),
            saved: Vec::new(),
            location_denied: true,
        };
        let spec = wifi_spec(&w);
        assert_eq!((spec.width, spec.radius), (298.0, 12.0));
        assert!(spec
            .widgets
            .iter()
            .any(|x| matches!(x, Widget::Subtitle { text } if text.contains("Ethernet"))));
        assert!(spec.widgets.iter().any(
            |x| matches!(x, Widget::CircleRow { label, active: true, .. } if label == "HomeWiFi")
        ));
        assert!(spec.widgets.iter().any(
            |x| matches!(x, Widget::ActionRow { label, .. } if label.contains("Windows Wi-Fi List"))
        ));

        let bt = BtState {
            radio: RadioPower::On,
            devices: vec![radios::BtDevice {
                name: "Headset".into(),
                connected: true,
                icon: "\u{E7F6}",
            }],
        };
        let bspec = bt_spec(&bt);
        assert_eq!((bspec.width, bspec.radius), (298.0, 12.0));
        assert!(bspec.widgets.iter().any(
            |x| matches!(x, Widget::CircleRow { label, active: true, .. } if label == "Headset")
        ));
    }

    #[test]
    fn focus_and_weather_panels() {
        let (h, m, ms) = focus_deadline(14, 30, ID_FOCUS_1H);
        assert_eq!((h, m, ms), (15, 30, 60 * 60_000));
        let (h, m, _) = focus_deadline(14, 30, ID_FOCUS_EVENING);
        assert_eq!((h, m), (19, 0));
        let (h, m, _) = focus_deadline(20, 0, ID_FOCUS_MORNING);
        assert_eq!((h, m), (7, 0));

        let fs = FocusState {
            mode: FocusMode::DoNotDisturb,
            until_hm: Some((19, 0)),
            until_tick: Some(1000),
        };
        assert!(!fs.expired(999));
        assert!(fs.expired(1000));
        let spec = focus_spec(&fs);
        assert_eq!(spec.width, 295.0);
        assert!(spec
            .widgets
            .iter()
            .any(|w| matches!(w, Widget::Subtitle { text } if text == "Until 19:00")));

        let cfg = WeatherCfg::default();
        let loading = weather_spec(None, &cfg);
        assert_eq!(loading.width, 330.0);
        let data = WeatherData {
            city: "Jakarta".into(),
            temp_c: 30.0,
            high_c: 33.0,
            low_c: 25.0,
            code: 95,
            hourly: vec![weather::HourForecast {
                label: "16:00".into(),
                code: 61,
                rain_pct: 70,
                temp_c: 29.0,
            }],
        };
        let ws = weather_spec(Some(&data), &cfg);
        assert!(ws
            .widgets
            .iter()
            .any(|w| matches!(w, Widget::WeatherHeader { .. })));
        assert!(ws
            .widgets
            .iter()
            .any(|w| matches!(w, Widget::Subtitle { text } if text.contains("Thunderstorm"))));
        assert!(ws
            .widgets
            .iter()
            .any(|w| matches!(w, Widget::WeatherHourly { hours } if hours.len() == 1)));
    }
}
