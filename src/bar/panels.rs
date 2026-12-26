//! Contents and logic of the Battery and Sound status panels.
//! Built on the shared widgets in `crate::menu::widgets` and the `crate::menu::panel` host.

use std::rc::Rc;

use windows::Devices::Radios::RadioKind;

use super::cc_layout::{self, Act, CcConfig, Removed, Slot};
use super::{app, battery, clock, volume};
use crate::config::Rgb;
use crate::config::{TempUnit, Weather as WeatherCfg};
use crate::menu::panel::{Event, Outcome};
use crate::menu::textedit;
use crate::menu::widgets::{
    ArtPixels, CcConnRow, CcMedia, CcSmallTile, ListMark, PanelSpec, SpecAnim, WeatherHourCell,
    Widget,
};
use crate::pill::notices::{self, NoticeAccess, NoticeSnapshot};
use crate::pill::{self, MediaSummary};
use crate::system::airplane;
use crate::system::audio::{AppSession, OutputDevice, Volume};
use crate::system::brightness::{self, MonitorBrightness};
use crate::system::geocode::{self, Place};
use crate::system::hotspot::{self, Hotspot};
use crate::system::nightlight;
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

const ICON_SPEAKER_MUTE: &str = "\u{E74F}";
const ICON_SPEAKER_LOW: &str = "\u{E992}";
const ICON_SPEAKER_HIGH: &str = "\u{E995}";
const ICON_DEVICE_SPEAKER: &str = "\u{E767}";
const ICON_DEVICE_HEADPHONES: &str = "\u{E7F6}";
const ICON_BRIGHT_LOW: &str = "\u{EC8A}";
const ICON_BRIGHT_HIGH: &str = "\u{E706}";
const ICON_WIFI: &str = "\u{E701}";
const ICON_BT: &str = "\u{E702}";
const ICON_AIRPLANE: &str = "\u{E709}";
const ICON_STAGE: &str = "\u{E737}";
const ICON_MIRROR: &str = "\u{E7F4}";
const ICON_DARK_MODE: &str = "\u{E7A1}";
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
const ID_CC_AIRPLANE: u32 = 1005;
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
/// "Windows Controls" button: opens the built-in Windows Quick Settings.
const ID_CC_WINDOWS: u32 = 1034;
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
// Control Center edit mode (above 1100 + number of monitors).
const ID_EDIT_OK: u32 = 1200;
const ID_EDIT_RESET: u32 = 1201;
const ID_PICK_CANCEL: u32 = 1202;
const ID_EDIT_MEDIA_REMOVE: u32 = 1203;
const ID_EDIT_CAP_BASE: u32 = 1210;
const ID_EDIT_CIRCLE_BASE: u32 = 1220;
const ID_EDIT_SLIDER_BASE: u32 = 1230;
const ID_EDIT_SLIDER_REMOVE_BASE: u32 = 1240;
const ID_EDIT_ADD_BASE: u32 = 1250;
const ID_PICK_BASE: u32 = 1300;
/// Catalog controls that only launch something: ACT_BASE + catalog index.
const ID_CC_ACT_BASE: u32 = 1400;
const FOCUS_TINT: Rgb = Rgb(125, 92, 245);

const ID_FOCUS_DND: u32 = 1;
const ID_FOCUS_1H: u32 = 2;
const ID_FOCUS_EVENING: u32 = 3;
const ID_FOCUS_MORNING: u32 = 4;
const ID_FOCUS_SETTINGS: u32 = 5;

const ID_WEATHER_LOC: u32 = 2;
const ID_LOC_BACK: u32 = 3;
const ID_LOC_FIELD: u32 = 20;
const ID_LOC_RESULT_BASE: u32 = 100;
const ID_LOC_RECENT_BASE: u32 = 200;

const ID_NC_PERMISSION: u32 = 1;
const ID_NC_CLEAR_ALL: u32 = 2;
const ID_NC_COLLAPSE: u32 = 3;
const ID_NC_GROUP_BASE: u32 = 100;
const ID_NC_CLOSE_BASE: u32 = 200;

const ID_TRAY_APP_BASE: u32 = 100;
const ID_TRAY_SETTINGS: u32 = 1;

/// Battery panel: width 320, height 90, radius 12 (Classic).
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
        radius: crate::tokens::PANEL_R,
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
        anim: Default::default(),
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

/// Sound panel state while open.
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

/// Builds the Sound panel spec (pure, testable without COM).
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
        radius: crate::tokens::PANEL_R,
        margin: 14.0,
        top_pad: 10.0,
        bottom_pad: 6.0,
        widgets,
        enter_id: None,
        anim: Default::default(),
    }
}
pub use super::wifi::WifiManager as WifiPanel;

pub use super::bluetooth::BtManager as BtPanel;

/// Active Focus mode (persists while the process runs, ready for Stage 11).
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

/// State of the Classic Control Center panel.
pub struct ControlCenterPanel {
    page: CcPage,
    wifi: WifiState,
    /// The Wi-Fi manager only lives while the Wi-Fi page is open.
    wifi_mgr: Option<WifiPanel>,
    /// The Bluetooth manager only lives while the Bluetooth page is open (searching stops with it).
    bt_mgr: Option<BtPanel>,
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
    /// Clear/Frosted: the main page uses the glass module grid (`CcGrid`).
    glass: bool,
    /// Clear/Frosted control arrangement (from `[control_center]`).
    cfg: CcConfig,
    /// Edit mode active (Clear/Frosted only, main page).
    edit: Option<EditState>,
    /// Airplane Mode according to the radios (None = no radio).
    airplane: Option<bool>,
    /// Mobile Hotspot (read when the panel opens or refreshes; no polling).
    hotspot: Hotspot,
    /// The last hotspot operation failed (the next click opens Settings).
    hotspot_failed: bool,
    /// Night Light (None = key missing or format not recognized).
    night_light: Option<bool>,
    /// Sent after the arrangement is saved so Bar refreshes `control_center` in its in-memory config.
    saved: Option<Notify>,
}

/// Edit mode state: the slot being reassigned ("Choose a control" list).
#[derive(Clone, Copy, Debug, Default)]
struct EditState {
    pick: Option<Slot>,
}

fn onoff(on: bool) -> &'static str {
    if on {
        "On"
    } else {
        "Off"
    }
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
            wifi_mgr: None,
            bt_mgr: None,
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
            glass: false,
            cfg: CcConfig::default(),
            edit: None,
            airplane: airplane::read(),
            hotspot: hotspot::read(),
            hotspot_failed: false,
            night_light: nightlight::read(),
            saved: None,
        }
    }

    pub fn set_saved_notify(&mut self, n: Notify) {
        self.saved = Some(n);
    }

    /// Applies the arrangement from config.toml (already validated through `CcConfig::from_raw`).
    pub fn set_config(&mut self, cfg: CcConfig) {
        self.cfg = cfg;
    }

    /// Use the Clear/Frosted layout for the main page.
    pub fn set_glass(&mut self, glass: bool) {
        self.glass = glass;
    }

    pub fn focus(&self) -> FocusMode {
        self.focus
    }

    pub fn refresh_radios(&mut self) {
        self.wifi = radios::read_wifi();
        if let Some(m) = self.wifi_mgr.as_mut() {
            m.refresh();
        }
        self.bt = radios::read_bluetooth();
        if let Some(m) = self.bt_mgr.as_mut() {
            m.refresh();
        }
        self.airplane = airplane::read();
        if hotspot::take_failed() {
            self.hotspot_failed = true;
        }
        self.hotspot = hotspot::read();
        self.night_light = nightlight::read();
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
        let mut spec = self.page_spec();
        if self.glass {
            // Screen id for the transition animation: main 0, edit 1, pick 2, other pages 1 (+ screens
            // inside the Wi-Fi/Bluetooth managers).
            spec.anim.screen = Some(match (self.page, &self.edit) {
                (CcPage::Main, None) => 0,
                (CcPage::Main, Some(e)) => 1 + u8::from(e.pick.is_some()),
                _ => 1 + spec.anim.screen.unwrap_or(0),
            });
        }
        spec
    }

    fn page_spec(&self) -> PanelSpec {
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
        let spec = self.classic_main_spec();
        if self.glass {
            self.glass_main_spec(spec)
        } else {
            spec
        }
    }

    /// Clear/Frosted Control Center layout built from the same Classic contents and the
    /// `cfg` arrangement: capsule grid + Now Playing + round buttons, sliders, then "Edit Controls".
    /// Edit mode and the picker list use the same widgets with edit markers.
    fn glass_main_spec(&self, spec: PanelSpec) -> PanelSpec {
        let mut media = None;
        let mut sliders = Vec::new();
        for w in spec.widgets {
            match w {
                Widget::CcMediaTile {
                    title,
                    artist,
                    playing,
                    play_id,
                    next_id,
                    tint,
                    art,
                } => {
                    media = Some(CcMedia {
                        title,
                        artist,
                        playing,
                        prev_id: if play_id != 0 { ID_CC_MEDIA_PREV } else { 0 },
                        play_id,
                        next_id,
                        tint,
                        art,
                    })
                }
                Widget::CcSliderTile { .. } => sliders.push(w),
                _ => {}
            }
        }
        let edit = self.edit.is_some();
        let base = PanelSpec {
            width: 310.0,
            widgets: Vec::new(),
            enter_id: None,
            anim: SpecAnim {
                esc_cancel: edit,
                ..Default::default()
            },
            ..spec
        };
        if let Some(Slot::Capsule(_) | Slot::Circle(_) | Slot::Slider(_)) =
            self.edit.and_then(|e| e.pick)
        {
            return self.pick_spec(base);
        }
        let mut widgets = Vec::new();
        if edit {
            widgets.push(Widget::CcEditHeader {
                title: "Edit Controls".into(),
                ok_label: "OK".into(),
                ok_id: ID_EDIT_OK,
                side_label: "Reset".into(),
                side_id: ID_EDIT_RESET,
            });
        }
        let caps = std::array::from_fn(|i| self.capsule_row(self.cfg.capsules[i], i, edit));
        let circles = std::array::from_fn(|i| self.circle_tile(self.cfg.circles[i], i, edit));
        let media = self.cfg.media.then(|| {
            media.unwrap_or(CcMedia {
                title: String::new(),
                artist: String::new(),
                playing: false,
                prev_id: 0,
                play_id: 0,
                next_id: 0,
                tint: None,
                art: None,
            })
        });
        let media = media.map(|m| {
            if edit {
                CcMedia {
                    prev_id: 0,
                    play_id: 0,
                    next_id: 0,
                    ..m
                }
            } else {
                m
            }
        });
        widgets.push(Widget::CcGrid {
            caps: Box::new(caps),
            media,
            circles: Box::new(circles),
            edit,
            media_remove: if edit { ID_EDIT_MEDIA_REMOVE } else { 0 },
        });
        for (i, id) in self.cfg.sliders.iter().enumerate() {
            let want = cc_layout::find(id).map_or("", |c| c.name);
            let Some(mut w) = sliders
                .iter()
                .find(|w| matches!(w, Widget::CcSliderTile { title, .. } if title == want))
                .cloned()
            else {
                continue;
            };
            if edit {
                if let Widget::CcSliderTile {
                    header_id,
                    slider_id,
                    mute_id,
                    action_id,
                    enabled,
                    remove_id,
                    ..
                } = &mut w
                {
                    *header_id = ID_EDIT_SLIDER_BASE + i as u32;
                    *slider_id = 0;
                    *mute_id = 0;
                    *action_id = 0;
                    *enabled = false;
                    *remove_id = ID_EDIT_SLIDER_REMOVE_BASE + i as u32;
                }
            }
            widgets.push(w);
        }
        if edit {
            let removed = self.cfg.removed();
            if !removed.is_empty() {
                widgets.push(Widget::Title {
                    label: "All Controls".into(),
                    right: String::new(),
                    toggle: None,
                });
                widgets.push(Widget::Subtitle {
                    text: "Click a control to add it back.".into(),
                });
                for (i, r) in removed.iter().enumerate() {
                    widgets.push(Widget::CcListRow {
                        id: ID_EDIT_ADD_BASE + i as u32,
                        icon: r.icon(),
                        name: r.name().into(),
                        desc: r.desc().into(),
                        mark: ListMark::Plus,
                    });
                }
            }
        } else {
            widgets.push(Widget::CcEditButton {
                id: ID_CC_EDIT,
                label: "Edit Controls".into(),
                side_id: ID_CC_WINDOWS,
                side_label: "Windows Controls".into(),
            });
        }
        PanelSpec {
            widgets,
            enter_id: edit.then_some(ID_EDIT_OK),
            ..base
        }
    }

    /// "Choose a control" list: controls of the selected slot's class, the current one checked.
    fn pick_spec(&self, base: PanelSpec) -> PanelSpec {
        let slot = self.edit.and_then(|e| e.pick);
        let mut widgets = vec![Widget::CcEditHeader {
            title: "Choose a control".into(),
            ok_label: "Cancel".into(),
            ok_id: ID_PICK_CANCEL,
            side_label: String::new(),
            side_id: 0,
        }];
        if let Some(slot) = slot {
            let current = self.cfg.at(slot);
            for (i, c) in self.cfg.choices(slot).iter().enumerate() {
                widgets.push(Widget::CcListRow {
                    id: ID_PICK_BASE + i as u32,
                    icon: c.icon,
                    name: c.name.into(),
                    desc: c.desc.into(),
                    mark: if Some(c.id) == current {
                        ListMark::Check
                    } else {
                        ListMark::None
                    },
                });
            }
        }
        PanelSpec {
            widgets,
            enter_id: Some(ID_PICK_CANCEL),
            ..base
        }
    }

    /// One grid capsule by catalog id. In edit mode every id becomes a slot id.
    fn capsule_row(&self, id: &str, slot: usize, edit: bool) -> CcConnRow {
        let info = cc_layout::find(id);
        let (icon, title) = info.map_or(("", String::new()), |i| {
            (i.icon, capsule_title(i.id, i.name).to_string())
        });
        let focus_on = self.focus != FocusMode::Off;
        let (circle_id, detail_id, subtitle, active, tint) = match id {
            "wifi" => (
                if self.wifi.radio != RadioPower::Unavailable {
                    ID_CC_WIFI_CIRCLE
                } else {
                    ID_CC_WIFI_DETAIL
                },
                ID_CC_WIFI_DETAIL,
                self.wifi_subtitle(),
                self.wifi.radio == RadioPower::On || self.wifi.ethernet,
                None,
            ),
            "bluetooth" => (
                if self.bt.radio != RadioPower::Unavailable {
                    ID_CC_BT_CIRCLE
                } else {
                    ID_CC_BT_DETAIL
                },
                ID_CC_BT_DETAIL,
                self.bt_subtitle(),
                self.bt.radio == RadioPower::On,
                None,
            ),
            "airplane" => (
                ID_CC_AIRPLANE,
                ID_CC_AIRPLANE,
                onoff(self.airplane == Some(true)).to_string(),
                self.airplane == Some(true),
                None,
            ),
            "hotspot" => {
                let n = ID_CC_ACT_BASE + action_index("hotspot");
                (
                    n,
                    n,
                    hotspot::subtitle(self.hotspot, self.hotspot_failed).to_string(),
                    self.hotspot == Hotspot::On && !self.hotspot_failed,
                    None,
                )
            }
            "night_light" => {
                let n = ID_CC_ACT_BASE + action_index("night_light");
                let on = self.night_light == Some(true);
                let sub = if self.night_light.is_some() {
                    onoff(on)
                } else {
                    "Open"
                };
                (n, n, sub.to_string(), on, None)
            }
            "focus" => (
                ID_CC_FOCUS,
                ID_CC_FOCUS,
                if focus_on {
                    self.focus.label().to_string()
                } else {
                    String::new()
                },
                focus_on,
                Some(FOCUS_TINT),
            ),
            other => {
                let n = ID_CC_ACT_BASE + action_index(other);
                (n, n, "Open".to_string(), false, None)
            }
        };
        let (circle_id, detail_id) = if edit {
            let e = ID_EDIT_CAP_BASE + slot as u32;
            (e, e)
        } else {
            (circle_id, detail_id)
        };
        CcConnRow {
            circle_id,
            detail_id,
            icon,
            title,
            subtitle,
            active,
            tint,
        }
    }

    fn circle_tile(&self, id: &str, slot: usize, edit: bool) -> CcSmallTile {
        let (icon, label) =
            cc_layout::find(id).map_or(("", String::new()), |i| (i.icon, i.name.to_string()));
        let tile_id = if edit {
            ID_EDIT_CIRCLE_BASE + slot as u32
        } else if id == "dark_mode" {
            ID_CC_DARK_MODE
        } else {
            ID_CC_ACT_BASE + action_index(id)
        };
        CcSmallTile {
            id: tile_id,
            icon,
            label,
            active: (id == "dark_mode" && self.dark_mode)
                || (id == "night_light" && self.night_light == Some(true)),
        }
    }

    fn toggle_airplane(&mut self) -> Outcome {
        let on = self.airplane != Some(true);
        self.airplane = Some(on);
        if on {
            // Shown right away: radios are about to turn off; the real state is re-read when Notify returns.
            self.wifi.radio = RadioPower::Off;
            self.bt.radio = RadioPower::Off;
        }
        airplane::set(on, self.notify, self.tag);
        Outcome::Update(self.spec())
    }

    /// Hotspot tile click: turn it on or off on a worker thread, or open Settings if unavailable.
    fn click_hotspot(&mut self) -> Outcome {
        match hotspot::click_plan(self.hotspot, self.hotspot_failed) {
            hotspot::Click::Set(on) => {
                self.hotspot = Hotspot::Busy;
                hotspot::set(on, self.notify, self.tag);
                Outcome::Update(self.spec())
            }
            hotspot::Click::OpenSettings => {
                self.hotspot_failed = false;
                system::open("ms-settings:network-mobilehotspot", None);
                Outcome::Close
            }
            hotspot::Click::Ignore => Outcome::Keep,
        }
    }

    /// Night Light tile click: write the blob if recognized, otherwise open Settings.
    fn click_night_light(&mut self) -> Outcome {
        let Some(now) = self.night_light else {
            system::open("ms-settings:nightlight", None);
            return Outcome::Close;
        };
        if nightlight::set(!now) {
            self.night_light = nightlight::read().or(Some(!now));
            Outcome::Update(self.spec())
        } else {
            system::open("ms-settings:nightlight", None);
            Outcome::Close
        }
    }

    /// Runs the action of a catalog control that only launches something.
    fn run_action(&mut self, id: &str) -> Outcome {
        match cc_layout::action(id) {
            Act::Open(target) => {
                system::open(target, None);
                Outcome::Close
            }
            Act::Lock => {
                system::session::lock();
                Outcome::Close
            }
            Act::ShowDesktop => {
                system::press_windows(u16::from(b'D'));
                Outcome::Close
            }
            Act::Internal => Outcome::Keep,
        }
    }

    /// Saves the arrangement to config.toml (atomic, via persist). Does not touch the disk in tests.
    fn persist(&self) {
        #[cfg(not(test))]
        {
            let path = crate::config::Config::path();
            let mut text = std::fs::read_to_string(&path).unwrap_or_default();
            for (key, val) in cc_toml_values(&self.cfg) {
                text = crate::settings::update_toml_key(&text, "control_center", key, &val);
            }
            if crate::persist::save_config(&text).is_ok() {
                if let Some(n) = self.saved {
                    n.post(0);
                }
            }
        }
    }

    fn handle_edit(&mut self, ev: Event) -> Outcome {
        let Some(state) = self.edit else {
            return Outcome::Keep;
        };
        let mut changed = false;
        match ev {
            Event::Cancel | Event::Click(ID_PICK_CANCEL) if state.pick.is_some() => {
                self.edit = Some(EditState { pick: None });
            }
            Event::Cancel | Event::Click(ID_EDIT_OK) => {
                self.edit = None;
            }
            Event::Click(ID_EDIT_RESET) => {
                self.cfg = CcConfig::default();
                changed = true;
            }
            Event::Click(ID_EDIT_MEDIA_REMOVE) => {
                self.cfg.media = false;
                changed = true;
            }
            Event::Click(id) if state.pick.is_some() && id >= ID_PICK_BASE => {
                if let Some(slot) = state.pick {
                    let choices = self.cfg.choices(slot);
                    if let Some(c) = choices.get((id - ID_PICK_BASE) as usize) {
                        changed = self.cfg.assign(slot, c.id);
                    }
                }
                self.edit = Some(EditState { pick: None });
            }
            Event::Click(id) if (ID_EDIT_CAP_BASE..ID_EDIT_CAP_BASE + 4).contains(&id) => {
                let slot = Slot::Capsule((id - ID_EDIT_CAP_BASE) as usize);
                self.edit = Some(EditState { pick: Some(slot) });
            }
            Event::Click(id) if (ID_EDIT_CIRCLE_BASE..ID_EDIT_CIRCLE_BASE + 4).contains(&id) => {
                let slot = Slot::Circle((id - ID_EDIT_CIRCLE_BASE) as usize);
                self.edit = Some(EditState { pick: Some(slot) });
            }
            Event::Click(id) if (ID_EDIT_SLIDER_BASE..ID_EDIT_SLIDER_BASE + 2).contains(&id) => {
                let slot = Slot::Slider((id - ID_EDIT_SLIDER_BASE) as usize);
                self.edit = Some(EditState { pick: Some(slot) });
            }
            Event::Click(id)
                if (ID_EDIT_SLIDER_REMOVE_BASE..ID_EDIT_SLIDER_REMOVE_BASE + 2).contains(&id) =>
            {
                changed = self
                    .cfg
                    .remove_slider((id - ID_EDIT_SLIDER_REMOVE_BASE) as usize);
            }
            Event::Click(id) if (ID_EDIT_ADD_BASE..ID_PICK_BASE).contains(&id) => {
                let removed: Vec<Removed> = self.cfg.removed();
                if let Some(r) = removed.get((id - ID_EDIT_ADD_BASE) as usize) {
                    changed = self.cfg.add(*r);
                }
            }
            _ => return Outcome::Keep,
        }
        if changed {
            self.persist();
        }
        Outcome::Update(self.spec())
    }

    fn classic_main_spec(&self) -> PanelSpec {
        let (bright_val, bright_status, bright_enabled) = self.primary_brightness();
        let (vol, muted) = self
            .volume
            .as_ref()
            .and_then(|v| v.read())
            .unwrap_or((0.0, true));
        let (media_title, media_artist, media_playing, media_tint, media_art) = match &self.media {
            Some(m) => (
                m.title.clone(),
                m.artist.clone(),
                m.playing,
                m.tint,
                m.art.clone().map(ArtPixels),
            ),
            None => (String::new(), String::new(), false, None, None),
        };
        let wifi_active = self.wifi.radio == RadioPower::On || self.wifi.ethernet;
        let bt_active = self.bt.radio == RadioPower::On;
        let focus_active = self.focus != FocusMode::Off;
        PanelSpec {
            width: 320.0,
            radius: crate::tokens::PANEL_XL_R,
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
                            tint: None,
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
                            tint: None,
                        },
                        CcConnRow {
                            circle_id: ID_CC_AIRPLANE,
                            detail_id: ID_CC_AIRPLANE,
                            icon: ICON_AIRPLANE,
                            title: "Airplane Mode".into(),
                            subtitle: onoff(self.airplane == Some(true)).into(),
                            active: self.airplane == Some(true),
                            tint: None,
                        },
                    ]),
                    focus_id: ID_CC_FOCUS,
                    focus_label: "Focus".into(),
                    focus_sub: self.focus.label().into(),
                    focus_active,
                    left_small: CcSmallTile {
                        id: ID_CC_STAGE,
                        icon: ICON_STAGE,
                        // A single word too wide for the small tile: split over two lines.
                        label: "Multi-\ntasking".into(),
                        active: false,
                    },
                    right_small: CcSmallTile {
                        id: ID_CC_MIRROR,
                        icon: ICON_MIRROR,
                        label: "Project".into(),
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
                    remove_id: 0,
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
                    remove_id: 0,
                },
                Widget::CcMediaTile {
                    title: media_title,
                    artist: media_artist,
                    playing: media_playing,
                    play_id: ID_CC_MEDIA_PLAY,
                    next_id: ID_CC_MEDIA_NEXT,
                    tint: media_tint,
                    art: media_art,
                },
                Widget::CcBottomRow {
                    edit_id: ID_CC_EDIT,
                    shot_id: ID_CC_SCREENSHOT,
                },
            ],
            enter_id: None,
            anim: Default::default(),
        }
    }

    fn wifi_detail_spec(&self) -> PanelSpec {
        let Some(m) = self.wifi_mgr.as_ref() else {
            return PanelSpec {
                width: 320.0,
                radius: crate::tokens::PANEL_XL_R,
                margin: 14.0,
                top_pad: 10.0,
                bottom_pad: 6.0,
                widgets: vec![Widget::BackHeader {
                    back_id: ID_CC_BACK,
                    label: "Wi-Fi".into(),
                    toggle: None,
                }],
                enter_id: None,
                anim: Default::default(),
            };
        };
        let mut base = m.spec();
        // List mode uses the back header; password, hidden, and forget modes keep their own title.
        if let Some(Widget::Title { toggle, .. }) = base.widgets.first().cloned() {
            if m.in_list_mode() {
                base.widgets[0] = Widget::BackHeader {
                    back_id: ID_CC_BACK,
                    label: "Wi-Fi".into(),
                    toggle,
                };
            }
        }
        base.width = 320.0;
        base.radius = crate::tokens::PANEL_XL_R;
        base
    }

    fn bt_detail_spec(&self) -> PanelSpec {
        let Some(m) = self.bt_mgr.as_ref() else {
            return PanelSpec {
                width: 320.0,
                radius: crate::tokens::PANEL_XL_R,
                margin: 14.0,
                top_pad: 10.0,
                bottom_pad: 6.0,
                widgets: vec![Widget::BackHeader {
                    back_id: ID_CC_BACK,
                    label: "Bluetooth".into(),
                    toggle: None,
                }],
                enter_id: None,
                anim: Default::default(),
            };
        };
        let mut base = m.spec();
        // List mode uses the back header; pairing and forget screens keep their own title.
        if let Some(Widget::Title { toggle, .. }) = base.widgets.first().cloned() {
            if m.in_list_mode() {
                base.widgets[0] = Widget::BackHeader {
                    back_id: ID_CC_BACK,
                    label: "Bluetooth".into(),
                    toggle,
                };
            }
        }
        base.width = 320.0;
        base.radius = crate::tokens::PANEL_XL_R;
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
            radius: crate::tokens::PANEL_XL_R,
            margin: 14.0,
            top_pad: 10.0,
            bottom_pad: 8.0,
            widgets,
            enter_id: None,
            anim: Default::default(),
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
                label: "Night Light".into(),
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
            radius: crate::tokens::PANEL_XL_R,
            margin: 14.0,
            top_pad: 10.0,
            bottom_pad: 8.0,
            widgets,
            enter_id: None,
            anim: Default::default(),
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
            radius: crate::tokens::PANEL_XL_R,
            margin: 14.0,
            top_pad: 10.0,
            bottom_pad: 8.0,
            widgets,
            enter_id: None,
            anim: Default::default(),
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
        if self.edit.is_some() && self.page == CcPage::Main {
            return self.handle_edit(ev);
        }
        // Wi-Fi page: the shared manager handles everything except the back button.
        if self.page == CcPage::Wifi && ev != Event::Click(ID_CC_BACK) {
            if let Some(m) = self.wifi_mgr.as_mut() {
                return match m.handle(ev) {
                    Outcome::Update(_) => Outcome::Update(self.spec()),
                    other => other,
                };
            }
        }
        if self.page == CcPage::Bluetooth && ev != Event::Click(ID_CC_BACK) {
            if let Some(m) = self.bt_mgr.as_mut() {
                return match m.handle(ev) {
                    Outcome::Update(_) => Outcome::Update(self.spec()),
                    other => other,
                };
            }
        }
        match ev {
            Event::Click(ID_CC_BACK) => {
                self.wifi_mgr = None;
                self.bt_mgr = None;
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
            Event::Click(ID_CC_WIFI_DETAIL) => {
                self.wifi = radios::read_wifi();
                self.wifi_mgr = Some(WifiPanel::with_limit(self.notify, self.tag, 6));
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
            Event::Click(ID_CC_BT_DETAIL) => {
                self.bt = radios::read_bluetooth();
                self.bt_mgr = Some(BtPanel::with_limit(self.notify, self.tag, 6));
                self.page = CcPage::Bluetooth;
                Outcome::Update(self.spec())
            }
            Event::Click(ID_CC_AIRPLANE) => self.toggle_airplane(),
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
            Event::Click(ID_CC_WINDOWS) => {
                system::open_quick_settings();
                Outcome::Close
            }
            Event::Click(ID_CC_EDIT) if self.glass => {
                self.edit = Some(EditState::default());
                Outcome::Update(self.spec())
            }
            Event::Click(ID_CC_EDIT) => {
                self.open_settings.post(0);
                Outcome::Close
            }
            Event::Click(id)
                if (ID_CC_ACT_BASE..ID_CC_ACT_BASE + cc_layout::CATALOG.len() as u32)
                    .contains(&id) =>
            {
                let key = cc_layout::CATALOG[(id - ID_CC_ACT_BASE) as usize].id;
                match key {
                    "hotspot" => self.click_hotspot(),
                    "night_light" => self.click_night_light(),
                    _ => self.run_action(key),
                }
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

/// Full Focus status including the automatic time limit (if one was picked).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct FocusState {
    pub mode: FocusMode,
    /// Local hour:minute when Focus ends (shown as "Until HH:MM").
    pub until_hm: Option<(u8, u8)>,
    /// Deadline in monotonic ms (`GetTickCount64`) for turning off automatically.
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

/// Computes `(hh, mm, duration_ms)` for a Focus duration: 1 hour, until 19:00, or until 07:00 tomorrow.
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

/// Focus panel from the bar icon (width 295, margin 13).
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
        radius: crate::tokens::PANEL_R,
        margin: 13.0,
        top_pad: 10.0,
        bottom_pad: 6.0,
        widgets,
        enter_id: None,
        anim: Default::default(),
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

/// Weather view (width 330, 34 pt temperature, 5 hourly columns; change location by city name).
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
                loc_id: ID_WEATHER_LOC,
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
            // The location can still be changed when loading fails or is slow.
            widgets.push(Widget::Separator);
            widgets.push(Widget::ActionRow {
                id: ID_WEATHER_LOC,
                label: "Change Location…".into(),
                height: 33.0,
            });
        }
    }
    PanelSpec {
        width: 330.0,
        radius: crate::tokens::PANEL_R,
        margin: 14.0,
        top_pad: 10.0,
        bottom_pad: 12.0,
        widgets,
        enter_id: None,
        anim: SpecAnim {
            screen: Some(0),
            ..Default::default()
        },
    }
}

/// Search state in Location mode.
#[derive(Clone, Debug, PartialEq)]
enum Search {
    /// Not searched yet (waiting for Enter).
    Idle,
    Searching,
    Found(Vec<Place>),
    NoResults,
    Failed,
}

/// Weather panel with "Location" mode: clicking the city name -> "Search city" field (searches only on
/// Enter), results, and saved locations. Picking a location writes `[weather]` to config.toml.
pub struct WeatherPanel {
    cfg: WeatherCfg,
    data: Option<WeatherData>,
    location: bool,
    search: Search,
    recent: Vec<Place>,
    seq: u64,
    geo: Notify,
    saved: Notify,
}

impl WeatherPanel {
    pub fn new(cfg: WeatherCfg, data: Option<WeatherData>, geo: Notify, saved: Notify) -> Self {
        let recent = geocode::parse_recent(&cfg.recent);
        Self {
            cfg,
            data,
            location: false,
            search: Search::Idle,
            recent,
            seq: 0,
            geo,
            saved,
        }
    }

    /// Latest weather data/config from Bar; an open Location mode is not disturbed.
    pub fn set_data(&mut self, data: Option<WeatherData>, cfg: &WeatherCfg) {
        self.data = data;
        self.cfg = cfg.clone();
        self.recent = geocode::parse_recent(&self.cfg.recent);
    }

    pub fn spec(&self) -> PanelSpec {
        if !self.location {
            return weather_spec(self.data.as_ref(), &self.cfg);
        }
        let mut widgets = vec![
            Widget::BackHeader {
                back_id: ID_LOC_BACK,
                label: "Location".into(),
                toggle: None,
            },
            Widget::TextField {
                id: ID_LOC_FIELD,
                placeholder: "Search city".into(),
                masked: false,
                eye_id: 0,
            },
        ];
        let current = Place {
            name: self.cfg.city.clone(),
            admin: String::new(),
            country: String::new(),
            lat: self.cfg.lat,
            lon: self.cfg.lon,
        };
        let row = |id: u32, p: &Place| Widget::ActionRow {
            id,
            label: if p.same_as(&current) {
                format!("{} ✓", p.label())
            } else {
                p.label()
            },
            height: 28.0,
        };
        match &self.search {
            Search::Idle => widgets.push(Widget::Subtitle {
                text: "Type a city and press Enter.".into(),
            }),
            Search::Searching => widgets.push(Widget::Subtitle {
                text: "Searching…".into(),
            }),
            Search::NoResults => widgets.push(Widget::Subtitle {
                text: "No results".into(),
            }),
            Search::Failed => widgets.push(Widget::Paragraph {
                text: "Can't reach the server".into(),
                error: true,
            }),
            Search::Found(places) => {
                widgets.push(Widget::SectionHeader {
                    label: "Results".into(),
                });
                for (i, p) in places.iter().enumerate() {
                    widgets.push(row(ID_LOC_RESULT_BASE + i as u32, p));
                }
            }
        }
        if !matches!(self.search, Search::Found(_)) && !self.recent.is_empty() {
            widgets.push(Widget::SectionHeader {
                label: "Saved Locations".into(),
            });
            for (i, p) in self.recent.iter().enumerate() {
                widgets.push(row(ID_LOC_RECENT_BASE + i as u32, p));
            }
        }
        PanelSpec {
            width: 330.0,
            radius: crate::tokens::PANEL_R,
            margin: 14.0,
            top_pad: 10.0,
            bottom_pad: 8.0,
            widgets,
            enter_id: None,
            anim: SpecAnim {
                screen: Some(1),
                esc_cancel: true,
                ..Default::default()
            },
        }
    }

    fn leave_location(&mut self) {
        self.location = false;
        self.search = Search::Idle;
        textedit::clear(ID_LOC_FIELD);
    }

    /// Results of search `seq` are ready (from WM_GEOCODE). True if the view changed.
    pub fn on_geo_done(&mut self, seq: u64) -> bool {
        if seq != self.seq || self.search != Search::Searching {
            return false;
        }
        match geocode::take_result(seq) {
            Some(geocode::Outcome::Found(p)) => self.search = Search::Found(p),
            Some(geocode::Outcome::NoResults) => self.search = Search::NoResults,
            Some(geocode::Outcome::Failed) => self.search = Search::Failed,
            None => return false,
        }
        true
    }

    fn pick(&mut self, place: Place) {
        self.recent = geocode::push_recent(&self.recent, &place);
        self.cfg.city = place.name.clone();
        self.cfg.lat = (place.lat * 1e4).round() / 1e4;
        self.cfg.lon = (place.lon * 1e4).round() / 1e4;
        self.cfg.recent = self.recent.iter().map(Place::to_recent).collect();
        self.data = None;
        self.leave_location();
        self.persist();
    }

    /// Saves the location to config.toml (atomic); on success Bar refreshes the weather section.
    fn persist(&self) {
        if save_weather(&self.cfg.city, self.cfg.lat, self.cfg.lon, &self.recent) {
            self.saved.post(0);
        }
    }

    pub fn handle(&mut self, ev: Event) -> Outcome {
        if !self.location {
            return match ev {
                Event::Click(ID_WEATHER_LOC) => {
                    self.location = true;
                    self.search = Search::Idle;
                    textedit::clear(ID_LOC_FIELD);
                    Outcome::Update(self.spec())
                }
                _ => Outcome::Keep,
            };
        }
        match ev {
            Event::Cancel | Event::Click(ID_LOC_BACK) => {
                self.leave_location();
                Outcome::Update(self.spec())
            }
            Event::Submit(ID_LOC_FIELD) => {
                let q = textedit::text(ID_LOC_FIELD);
                let q = q.trim();
                if q.chars().count() < 2 {
                    return Outcome::Keep;
                }
                self.seq += 1;
                self.search = Search::Searching;
                geocode::search_async(q.to_string(), self.seq, self.geo);
                Outcome::Update(self.spec())
            }
            Event::Click(id) if (ID_LOC_RESULT_BASE..ID_LOC_RECENT_BASE).contains(&id) => {
                let place = match &self.search {
                    Search::Found(p) => p.get((id - ID_LOC_RESULT_BASE) as usize).cloned(),
                    _ => None,
                };
                match place {
                    Some(p) => {
                        self.pick(p);
                        Outcome::Update(self.spec())
                    }
                    None => Outcome::Keep,
                }
            }
            Event::Click(id) if id >= ID_LOC_RECENT_BASE => {
                match self.recent.get((id - ID_LOC_RECENT_BASE) as usize).cloned() {
                    Some(p) => {
                        self.pick(p);
                        Outcome::Update(self.spec())
                    }
                    None => Outcome::Keep,
                }
            }
            _ => Outcome::Keep,
        }
    }
}

/// Writes `[weather]` to config.toml through the same atomic path as Control Center. Does not touch
/// the disk in tests.
fn save_weather(city: &str, lat: f64, lon: f64, recent: &[Place]) -> bool {
    #[cfg(not(test))]
    {
        let path = crate::config::Config::path();
        let mut text = std::fs::read_to_string(&path).unwrap_or_default();
        for (key, val) in weather_toml_values(city, lat, lon, recent) {
            text = crate::settings::update_toml_key(&text, "weather", key, &val);
        }
        crate::persist::save_config(&text).is_ok()
    }
    #[cfg(test)]
    {
        let _ = (city, lat, lon, recent);
        false
    }
}

/// `[weather]` key values written when the location changes (lat/lon with 4 decimals).
fn weather_toml_values(
    city: &str,
    lat: f64,
    lon: f64,
    recent: &[Place],
) -> Vec<(&'static str, String)> {
    vec![
        ("city", geocode::city_toml(city)),
        ("lat", format!("{lat:.4}")),
        ("lon", format!("{lon:.4}")),
        ("recent", geocode::recent_toml(recent)),
    ]
}

/// Notification Center panel (344 card + 10 margin = 364, per-app stacks, Calendar & Clock widget).
pub struct NotificationCenterPanel {
    snap: NoticeSnapshot,
    expanded_app: Option<String>,
    group_apps: Vec<String>,
    close_ids: Vec<u32>,
    /// Clear/Frosted: glass modules without a container (no title, "Clear" pill, Settings gear).
    glass: bool,
    /// Version of the notification snapshot the panel last saw, and when it was last fully refreshed:
    /// the panel timer ticks fast, but the contents are rebuilt only when the snapshot changes (e.g. a logo
    /// finished loading) or every `FULL_REFRESH_MS` (clock and calendar in the widget).
    seen_version: u64,
    last_full: std::time::Instant,
}

/// Full refresh interval for the clock widget; the panel timer itself is tighter (`NC_TICK_MS`).
const NC_FULL_REFRESH_MS: u128 = 2000;
/// Notification Center timer tick; cheap because it only compares the snapshot version.
pub const NC_TICK_MS: u32 = 300;

/// The Notification Center contents need rebuilding: the snapshot changed (new list or logo) or
/// `NC_FULL_REFRESH_MS` have passed since the last full refresh.
fn nc_refresh_due(seen: u64, current: u64, elapsed_ms: u128) -> bool {
    seen != current || elapsed_ms >= NC_FULL_REFRESH_MS
}

impl NotificationCenterPanel {
    pub fn set_glass(&mut self, glass: bool) {
        self.glass = glass;
    }

    pub fn new() -> Self {
        notices::want_logos();
        // The version is read BEFORE the snapshot: one published in between makes the panel refresh again.
        let seen_version = notices::snapshot_version();
        let mut s = Self {
            snap: notices::snapshot(),
            seen_version,
            last_full: std::time::Instant::now(),
            expanded_app: None,
            group_apps: Vec::new(),
            close_ids: Vec::new(),
            glass: false,
        };
        s.rebuild_index();
        s
    }

    pub fn refresh(&mut self) {
        self.seen_version = notices::snapshot_version();
        self.last_full = std::time::Instant::now();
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
        let mut widgets = if self.glass {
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
                widgets.push(Widget::Note {
                    text: format!("{} more notifications", self.group_apps.len() - 6),
                });
            }
            if self.glass {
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

        PanelSpec {
            width: 364.0,
            radius: crate::tokens::PANEL_LG_R,
            margin: 10.0,
            top_pad: 10.0,
            bottom_pad: 10.0,
            widgets,
            enter_id: None,
            anim: Default::default(),
        }
    }

    pub fn handle(&mut self, ev: Event) -> Outcome {
        match ev {
            Event::Refresh => {
                if !nc_refresh_due(
                    self.seen_version,
                    notices::snapshot_version(),
                    self.last_full.elapsed().as_millis(),
                ) {
                    return Outcome::Keep;
                }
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

/// Short notification time: "now", "5m ago", "3h ago", then "Yesterday" / number of days.
/// `ticks` = WinRT UniversalTime (100 ns since 1601), `now` = Unix seconds.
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

/// Tray icon overflow panel (`»` in the bar when `[items] tray_icons = "grouped"`).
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
                // UIA blocks for up to ~1 s and needs its own message loop: run it on a worker thread
                // after the dropdown closes (app context menus need focus).
                let _ = std::thread::Builder::new()
                    .name("wictop-tray-action".into())
                    .spawn(move || {
                        let out = trayui::perform(&app.hints(), action);
                        // Icon unreachable through the notification area: left-click still opens the
                        // app window or exe; right-click has no honest equivalent.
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
        radius: crate::tokens::PANEL_R,
        margin: 14.0,
        top_pad: 10.0,
        bottom_pad: 6.0,
        widgets,
        enter_id: None,
        anim: Default::default(),
    }
}

/// Capsule title: a short name so it fits the 138 px capsule without an ellipsis (the picker list uses
/// the full name).
fn capsule_title(id: &str, name: &'static str) -> &'static str {
    match id {
        "airplane" => "Airplane",
        "hotspot" => "Hotspot",
        "battery_saver" => "Battery",
        "night_light" => "Night",
        "nearby" => "Nearby",
        _ => name,
    }
}

/// Index of a control in the catalog (for action id `ID_CC_ACT_BASE + index`).
fn action_index(id: &str) -> u32 {
    cc_layout::CATALOG
        .iter()
        .position(|c| c.id == id)
        .unwrap_or(0) as u32
}

/// `[control_center]` key values for config.toml.
fn cc_toml_values(cfg: &CcConfig) -> Vec<(&'static str, String)> {
    let arr = |v: &[String]| {
        let items: Vec<String> = v.iter().map(|x| format!("\"{x}\"")).collect();
        format!("[{}]", items.join(", "))
    };
    let c = cfg.to_section();
    let (caps, focus, circles, sliders, media) =
        (c.capsules, c.focus_slot, c.circles, c.sliders, c.media);
    vec![
        ("capsules", arr(&caps)),
        ("focus_slot", format!("\"{focus}\"")),
        ("circles", arr(&circles)),
        ("sliders", arr(&sliders)),
        ("media", media.to_string()),
    ]
}

#[cfg(test)]
mod relative_time_tests {
    use super::relative_time;

    #[test]
    fn notification_ages_are_short() {
        let now = 1_766_300_000; // Unix seconds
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

    /// A logo that finishes loading right after the panel opens (snapshot version goes up) must show on
    /// the next tick, without waiting for the periodic refresh; without a change nothing is rebuilt.
    #[test]
    fn notification_center_refreshes_on_new_snapshot_or_after_two_seconds() {
        assert!(nc_refresh_due(3, 4, 0), "snapshot baru (logo/daftar)");
        assert!(!nc_refresh_due(4, 4, 0));
        assert!(!nc_refresh_due(4, 4, NC_FULL_REFRESH_MS - 1));
        assert!(nc_refresh_due(4, 4, NC_FULL_REFRESH_MS), "jam widget");
    }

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
        assert_eq!(
            spec.radius, 12.0,
            "radius dasar panel = 12 (sama dengan Baterai)"
        );
        let l = widgets::layout(&spec);
        assert_eq!(l.width, 320.0);
        // The main slider is at y=30..58 (center y=44, close to the y=46 in the spec).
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
        // With no apps the Apps section does not appear.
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
    fn wifi_and_bluetooth_panel_states() {}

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

    // Clear/Frosted Control Center: edit mode (in-memory config, no disk)

    fn glass_cc() -> ControlCenterPanel {
        let n = Notify::new(windows::Win32::Foundation::HWND::default(), 0);
        let mut p = ControlCenterPanel::new(None, Some(60), FocusMode::Off, n, n, 0);
        p.set_glass(true);
        p.airplane = Some(false);
        p
    }

    fn height(p: &ControlCenterPanel) -> f32 {
        widgets::layout(&p.spec()).height
    }

    fn grid_of(spec: &PanelSpec) -> (&[CcConnRow; 4], &[CcSmallTile; 4], bool) {
        spec.widgets
            .iter()
            .find_map(|w| match w {
                Widget::CcGrid {
                    caps,
                    circles,
                    media,
                    ..
                } => Some((&**caps, &**circles, media.is_some())),
                _ => None,
            })
            .expect("grid")
    }

    #[test]
    fn default_glass_panel_has_airplane_mode() {
        let mut p = glass_cc();
        let spec = p.spec();
        let (caps, circles, media) = grid_of(&spec);
        assert_eq!(
            caps.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(),
            ["Wi-Fi", "Bluetooth", "Airplane", "Focus"]
        );
        assert_eq!(caps[2].subtitle, "Off");
        assert!(!caps[2].active);
        assert_eq!(circles[2].label, "Dark Mode");
        assert!(media);
        p.airplane = Some(true);
        let spec = p.spec();
        let (caps, _, _) = grid_of(&spec);
        assert_eq!((caps[2].subtitle.as_str(), caps[2].active), ("On", true));
        assert_eq!(spec.anim.screen, Some(0));
        assert!(!spec.anim.esc_cancel);
    }

    #[test]
    fn edit_mode_enters_picks_swaps_and_exits_with_esc() {
        let mut p = glass_cc();
        let normal = height(&p);
        assert!(matches!(
            p.handle(Event::Click(ID_CC_EDIT)),
            Outcome::Update(_)
        ));
        let spec = p.spec();
        assert!(matches!(spec.widgets[0], Widget::CcEditHeader { .. }));
        assert_eq!((spec.anim.screen, spec.anim.esc_cancel), (Some(1), true));
        assert_eq!(spec.enter_id, Some(ID_EDIT_OK));
        // Clicking capsule slot 0 opens the same-class picker, the current one checked at the top.
        p.handle(Event::Click(ID_EDIT_CAP_BASE));
        let pick = p.spec();
        assert_eq!(pick.anim.screen, Some(2));
        let rows: Vec<(&str, ListMark)> = pick
            .widgets
            .iter()
            .filter_map(|w| match w {
                Widget::CcListRow { name, mark, .. } => Some((name.as_str(), *mark)),
                _ => None,
            })
            .collect();
        assert_eq!(rows[0], ("Wi-Fi", ListMark::Check));
        assert!(rows.iter().skip(1).all(|r| r.1 == ListMark::None));
        assert_eq!(rows.len(), p.cfg.choices(Slot::Capsule(0)).len());
        // Esc leaves only the list, then edit mode; the panel is not closed.
        assert!(matches!(p.handle(Event::Cancel), Outcome::Update(_)));
        assert!(p.edit.is_some() && p.edit.unwrap().pick.is_none());
        // Picking a control already used by another slot swaps the two.
        p.handle(Event::Click(ID_EDIT_CAP_BASE));
        let want = p
            .cfg
            .choices(Slot::Capsule(0))
            .iter()
            .position(|i| i.id == "bluetooth")
            .unwrap();
        p.handle(Event::Click(ID_PICK_BASE + want as u32));
        assert_eq!(p.cfg.capsules, ["bluetooth", "wifi", "airplane", "focus"]);
        assert!(p.edit.unwrap().pick.is_none());
        assert!(matches!(p.handle(Event::Cancel), Outcome::Update(_)));
        assert!(p.edit.is_none());
        assert_eq!(height(&p), normal);
    }

    #[test]
    fn removing_controls_shrinks_the_panel_and_all_controls_adds_them_back() {
        let mut p = glass_cc();
        p.handle(Event::Click(ID_CC_EDIT));
        let full = height(&p);
        p.handle(Event::Click(ID_EDIT_SLIDER_REMOVE_BASE));
        assert_eq!(p.cfg.sliders, vec!["sound"]);
        assert!(p.spec().widgets.iter().any(|w| matches!(
            w,
            Widget::CcListRow { name, mark: ListMark::Plus, .. } if name == "Display"
        )));
        // Edit mode adds the "All Controls" row; without edit mode the panel is clearly shorter.
        p.handle(Event::Click(ID_EDIT_OK));
        let one_slider = height(&p);
        p.handle(Event::Click(ID_CC_EDIT));
        p.handle(Event::Click(ID_EDIT_MEDIA_REMOVE));
        p.handle(Event::Click(ID_EDIT_OK));
        let no_media = height(&p);
        assert!(
            one_slider < full && no_media < one_slider,
            "{full} {one_slider} {no_media}"
        );
        assert!(!p.cfg.media);
        // Adding back from "All Controls" (Display first, then Now Playing).
        p.handle(Event::Click(ID_CC_EDIT));
        p.handle(Event::Click(ID_EDIT_ADD_BASE));
        assert_eq!(p.cfg.sliders, vec!["sound", "display"]);
        p.handle(Event::Click(ID_EDIT_ADD_BASE));
        assert!(p.cfg.media);
        p.handle(Event::Click(ID_EDIT_OK));
        assert_eq!(
            height(&p),
            widgets::layout(&{
                let mut q = glass_cc();
                q.cfg = p.cfg.clone();
                q.spec()
            })
            .height
        );
        // Reset goes back to the default.
        p.handle(Event::Click(ID_CC_EDIT));
        p.handle(Event::Click(ID_EDIT_SLIDER_REMOVE_BASE));
        p.handle(Event::Click(ID_EDIT_RESET));
        assert_eq!(p.cfg, CcConfig::default());
    }

    #[test]
    fn sliders_in_edit_mode_are_inert_and_removable() {
        let mut p = glass_cc();
        p.handle(Event::Click(ID_CC_EDIT));
        for w in p.spec().widgets {
            if let Widget::CcSliderTile {
                slider_id,
                mute_id,
                action_id,
                enabled,
                remove_id,
                header_id,
                ..
            } = w
            {
                assert_eq!((slider_id, mute_id, action_id, enabled), (0, 0, 0, false));
                assert!(
                    remove_id >= ID_EDIT_SLIDER_REMOVE_BASE && header_id >= ID_EDIT_SLIDER_BASE
                );
            }
        }
        // Slider events in edit mode are ignored.
        assert!(matches!(
            p.handle(Event::Slide(ID_CC_DISPLAY_SLIDER, 0.3)),
            Outcome::Keep
        ));
    }

    #[test]
    fn config_toml_values_round_trip_through_validation() {
        let mut cfg = CcConfig::default();
        cfg.assign(Slot::Capsule(0), "hotspot");
        cfg.remove_slider(0);
        cfg.media = false;
        let v = cc_toml_values(&cfg);
        assert_eq!(
            v[0],
            (
                "capsules",
                r#"["hotspot", "bluetooth", "airplane"]"#.to_string()
            )
        );
        assert_eq!(v[1], ("focus_slot", r#""focus""#.to_string()));
        assert_eq!(v[3], ("sliders", r#"["sound"]"#.to_string()));
        assert_eq!(v[4], ("media", "false".to_string()));
    }

    #[test]
    fn launcher_ids_map_to_catalog_actions() {
        for (i, c) in cc_layout::CATALOG.iter().enumerate() {
            assert_eq!(action_index(c.id), i as u32);
        }
        // Launcher ids do not collide with edit or picker ids.
        const { assert!(ID_CC_ACT_BASE > ID_PICK_BASE + 64) };
    }

    // Weather panel: Location mode (no network and no disk writes in tests)

    fn wx_panel() -> WeatherPanel {
        let n = Notify::new(windows::Win32::Foundation::HWND::default(), 0);
        let cfg = WeatherCfg {
            recent: vec!["Bandung|-6.9175|107.6191".into(), "bad entry".into()],
            ..Default::default()
        };
        WeatherPanel::new(cfg, None, n, n)
    }

    fn place(name: &str, admin: &str, lat: f64, lon: f64) -> Place {
        Place {
            name: name.into(),
            admin: admin.into(),
            country: "Country".into(),
            lat,
            lon,
        }
    }

    #[test]
    fn weather_view_offers_a_clickable_location_header() {
        let data = WeatherData {
            city: "Jakarta".into(),
            temp_c: 30.0,
            high_c: 32.0,
            low_c: 25.0,
            code: 2,
            hourly: Vec::new(),
        };
        let spec = weather_spec(Some(&data), &WeatherCfg::default());
        assert!(spec.widgets.iter().any(|w| matches!(
            w,
            Widget::WeatherHeader {
                loc_id: ID_WEATHER_LOC,
                ..
            }
        )));
        assert_eq!(spec.anim.screen, Some(0));
        // The location can still be changed while loading.
        let loading = weather_spec(None, &WeatherCfg::default());
        assert!(loading.widgets.iter().any(|w| matches!(
            w,
            Widget::ActionRow {
                id: ID_WEATHER_LOC,
                ..
            }
        )));
    }

    #[test]
    fn location_mode_flow_without_network() {
        let mut p = wx_panel();
        assert!(matches!(
            p.handle(Event::Click(ID_WEATHER_LOC)),
            Outcome::Update(_)
        ));
        let spec = p.spec();
        assert!(matches!(spec.widgets[0], Widget::BackHeader { .. }));
        assert!(matches!(
            &spec.widgets[1],
            Widget::TextField { placeholder, masked: false, .. } if placeholder == "Search city"
        ));
        assert_eq!((spec.anim.screen, spec.anim.esc_cancel), (Some(1), true));
        // Idle: hint + saved locations (broken entries ignored).
        let texts = |sp: &PanelSpec| -> Vec<String> {
            sp.widgets
                .iter()
                .filter_map(|w| match w {
                    Widget::Subtitle { text } | Widget::Paragraph { text, .. } => {
                        Some(text.clone())
                    }
                    Widget::SectionHeader { label } => Some(label.clone()),
                    Widget::ActionRow { label, .. } => Some(label.clone()),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(
            texts(&spec),
            ["Type a city and press Enter.", "Saved Locations", "Bandung"]
        );
        // Query too short: no search.
        assert!(matches!(
            p.handle(Event::Submit(ID_LOC_FIELD)),
            Outcome::Keep
        ));
        assert_eq!(p.search, Search::Idle);
        // Result states.
        for (state, want) in [
            (Search::Searching, "Searching…"),
            (Search::NoResults, "No results"),
            (Search::Failed, "Can't reach the server"),
        ] {
            p.search = state;
            assert_eq!(texts(&p.spec())[0], want);
        }
        p.search = Search::Found(vec![
            place("Surabaya", "East Java", -7.2492, 112.7508),
            place("Surabaya", "", -7.0, 112.0),
        ]);
        let t = texts(&p.spec());
        assert_eq!(
            t,
            ["Results", "Surabaya, East Java", "Surabaya, Country"],
            "hasil tanpa 'Saved Locations'"
        );
        // Picking a result: back to the weather view, new city, data cleared, recent grows.
        assert!(matches!(
            p.handle(Event::Click(ID_LOC_RESULT_BASE)),
            Outcome::Update(_)
        ));
        assert!(!p.location);
        assert_eq!(p.cfg.city, "Surabaya");
        assert_eq!((p.cfg.lat, p.cfg.lon), (-7.2492, 112.7508));
        assert_eq!(p.cfg.recent[0], "Surabaya|-7.2492|112.7508");
        assert_eq!(p.cfg.recent[1], "Bandung|-6.9175|107.6191");
        assert!(p.data.is_none());
        assert!(p.spec().widgets.iter().any(|w| matches!(
            w,
            Widget::Title { label, .. } if label == "Surabaya"
        )));
        // Quick switch through saved locations; Esc/Back returns to the weather.
        p.handle(Event::Click(ID_WEATHER_LOC));
        assert!(matches!(
            p.handle(Event::Click(ID_LOC_RECENT_BASE + 1)),
            Outcome::Update(_)
        ));
        assert_eq!(p.cfg.city, "Bandung");
        assert_eq!(p.cfg.recent[0], "Bandung|-6.9175|107.6191");
        p.handle(Event::Click(ID_WEATHER_LOC));
        assert!(matches!(p.handle(Event::Cancel), Outcome::Update(_)));
        assert!(!p.location);
        // Clicking a stale or out-of-range result does nothing.
        p.handle(Event::Click(ID_WEATHER_LOC));
        assert!(matches!(
            p.handle(Event::Click(ID_LOC_RESULT_BASE + 3)),
            Outcome::Keep
        ));
        assert!(p.location);
    }

    #[test]
    fn saved_weather_values_parse_back_through_config() {
        let places = vec![place("Jakarta", "", -6.2088, 106.8456)];
        let mut text = String::new();
        for (k, v) in weather_toml_values("Jakarta", -6.2088, 106.8456, &places) {
            text = crate::settings::update_toml_key(&text, "weather", k, &v);
        }
        let c = crate::config::Config::parse(&text).expect("valid config");
        assert_eq!(
            (c.weather.city.as_str(), c.weather.lat, c.weather.lon),
            ("Jakarta", -6.2088, 106.8456)
        );
        assert_eq!(geocode::parse_recent(&c.weather.recent).len(), 1);
        // The default config.toml is still valid and recent is empty.
        let d = crate::config::Config::parse(include_str!("../../config.toml")).unwrap();
        assert!(d.weather.recent.is_empty());
    }
}

#[cfg(test)]
mod preview;
