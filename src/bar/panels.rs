//! Isi dan logika panel status Baterai (spesifikasi 3.8) dan Suara (spesifikasi 3.9).
//! Dibangun di atas widget bersama di `crate::menu::widgets` dan host `crate::menu::panel`.

use std::rc::Rc;

use super::{app, battery, volume};
use crate::menu::panel::{Event, Outcome};
use crate::menu::widgets::{PanelSpec, Widget};
use crate::system;
use crate::system::audio::{AppSession, OutputDevice, Volume};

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
}
