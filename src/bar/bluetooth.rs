//! Manajer Bluetooth bersama panel Bluetooth dan halaman Bluetooth Pusat Kontrol: daftar dua bagian
//! (My Devices / Other Devices), sambung/putus, pairing dengan upacara PIN inline, dan lupakan.
//! Keputusan ada di `system::bt_model` (murni); WinRT di `system::btdev` (thread pekerja).
//! Nama, alamat, dan PIN tidak pernah dicatat; PIN hanya di `textedit` dan ditimpa nol.

use std::collections::HashMap;

use windows::Devices::Radios::RadioKind;

use crate::menu::panel::{Event, Outcome};
use crate::menu::textedit;
use crate::menu::widgets::{PanelSpec, SpecAnim, Widget};
use crate::system::bt_model::{
    format_code, normalize, status_text, validate_pin, Dev, Link, PairKind, PairPhase, Pairing,
};
use crate::system::btdev::{BtSession, Evt};
use crate::system::radios::{self, BtState, RadioPower};
use crate::system::wifi_model::zeroize;
use crate::system::{self, Notify};

pub const ID_TOGGLE: u32 = 1;
pub const ID_SETTINGS: u32 = 2;
pub const ID_PAIR_CANCEL: u32 = 3;
pub const ID_PAIR_OK: u32 = 4;
pub const ID_PIN_FIELD: u32 = 5;
pub const ID_FORGET_YES: u32 = 6;
pub const ID_FORGET_NO: u32 = 7;
pub const ID_MORE: u32 = 8;
pub const ID_ROW_BASE: u32 = 100;
pub const ID_FORGET_BASE: u32 = 400;
const MAX_ROWS: usize = 250;
/// Jumlah watcher (klasik/LE x terpasang/belum) yang harus selesai enumerasi awal.
const WATCHERS: u8 = 4;

#[derive(Clone, Debug, PartialEq)]
enum Mode {
    List,
    Pair,
    Forget { id: String, name: String },
}

pub struct BtManager {
    base: BtState,
    session: Option<BtSession>,
    by_id: HashMap<String, Dev>,
    rows: Vec<Dev>,
    enumerated: u8,
    search_failed: bool,
    /// Pencarian aktif (sesi hidup dan belum semua watcher selesai enumerasi awal).
    scanning: bool,
    link: Link,
    pairing: Pairing,
    pair_dev: Option<Dev>,
    pin_error: Option<String>,
    mode: Mode,
    expanded: bool,
    notice: Option<(String, bool)>,
    max_other: usize,
    notify: Notify,
    tag: usize,
}

fn now() -> u64 {
    crate::frame::now_ms() as u64
}

impl BtManager {
    pub fn new(notify: Notify, tag: usize) -> Self {
        Self::with_limit(notify, tag, 8)
    }

    pub fn with_limit(notify: Notify, tag: usize, max_other: usize) -> Self {
        let mut m = Self::blank(notify, tag, max_other, radios::read_bluetooth());
        m.start_search();
        m
    }

    fn blank(notify: Notify, tag: usize, max_other: usize, base: BtState) -> Self {
        Self {
            base,
            session: None,
            by_id: HashMap::new(),
            rows: Vec::new(),
            enumerated: 0,
            search_failed: false,
            scanning: false,
            link: Link::default(),
            pairing: Pairing::default(),
            pair_dev: None,
            pin_error: None,
            mode: Mode::List,
            expanded: false,
            notice: None,
            max_other,
            notify,
            tag,
        }
    }

    /// Pencarian hanya berjalan selama manajer hidup dan radio menyala.
    fn start_search(&mut self) {
        if self.base.radio == RadioPower::On && self.session.is_none() {
            self.enumerated = 0;
            self.search_failed = false;
            self.scanning = true;
            self.session = Some(BtSession::open(self.notify, self.tag));
        }
    }

    fn stop_search(&mut self) {
        self.session = None;
        self.scanning = false;
        self.by_id.clear();
        self.rows.clear();
        self.enumerated = 0;
        self.link.cancel();
        self.pairing.cancel();
        self.mode = Mode::List;
    }

    fn rebuild(&mut self) {
        let mut all: Vec<Dev> = self.by_id.values().cloned().collect();
        // Urutan tetap bagi entri sama-kunci: id klasik dulu agar id utama stabil.
        all.sort_by(|a, b| a.le.cmp(&b.le).then_with(|| a.id.cmp(&b.id)));
        let mut rows = normalize(all);
        rows.truncate(MAX_ROWS);
        self.rows = rows;
    }

    /// Pesan dari pekerja/notifikasi atau perubahan radio.
    pub fn refresh(&mut self) {
        let before = self.base.radio;
        // Hanya status radio dibaca ulang (daftar perangkat datang dari watcher, bukan polling).
        self.base.radio = radios::bluetooth_radio();
        if self.base.radio != RadioPower::On {
            if self.session.is_some() || before == RadioPower::On {
                self.stop_search();
            }
        } else if self.session.is_none() {
            self.start_search();
        }
        let events = self
            .session
            .as_ref()
            .map(BtSession::drain)
            .unwrap_or_default();
        let changed = !events.is_empty();
        for e in events {
            self.on_event(e);
        }
        if changed {
            self.rebuild();
        }
    }

    fn on_event(&mut self, e: Evt) {
        match e {
            Evt::Upsert(d) => {
                let keep_battery = self.by_id.get(&d.id).and_then(|o| o.battery);
                let mut d = d;
                d.battery = d.battery.or(keep_battery);
                self.by_id.insert(d.id.clone(), d);
            }
            Evt::Patch {
                id,
                connected,
                paired,
                signal,
                battery,
            } => {
                if let Some(d) = self.by_id.get_mut(&id) {
                    if let Some(c) = connected {
                        d.connected = c;
                    }
                    if let Some(p) = paired {
                        d.paired = p;
                    }
                    d.signal = signal.or(d.signal);
                    d.battery = battery.or(d.battery);
                }
            }
            Evt::Remove { id, paired_watcher } => {
                // Saat perangkat berpindah dari "belum" ke "terpasang", watcher lama melaporkan Removed
                // setelah yang baru Added: hanya buang bila entri memang berasal dari watcher itu.
                if self
                    .by_id
                    .get(&id)
                    .is_some_and(|d| d.paired == paired_watcher)
                {
                    self.by_id.remove(&id);
                }
            }
            Evt::Enumerated => self.enumerated = (self.enumerated + 1).min(WATCHERS),
            Evt::SearchFailed => self.search_failed = true,
            Evt::PairRequest { kind, pin } => {
                let mut pin = pin;
                self.pairing
                    .on_request(kind, std::mem::take(&mut pin), now());
                textedit::clear(ID_PIN_FIELD);
                self.pin_error = None;
            }
            Evt::PairResult(r) => {
                let was_active = self.pairing.active();
                self.pairing.on_result(r);
                if was_active {
                    self.after_pairing();
                }
            }
            Evt::LinkResult { id, ok } => {
                self.link.on_result(&id, ok);
                if let Some(m) = self.link.message() {
                    self.notice = Some((m.to_string(), true));
                }
            }
            Evt::Unpaired(ok) => {
                if !ok {
                    self.notice = Some(("Couldn't forget the device.".into(), true));
                }
            }
        }
    }

    fn after_pairing(&mut self) {
        match self.pairing.phase.clone() {
            PairPhase::Done => {
                self.mode = Mode::List;
                self.notice = None;
                if let (Some(d), Some(s)) = (self.pair_dev.clone(), self.session.clone()) {
                    // Coba sambung otomatis setelah berhasil dipasangkan.
                    self.link.start(d.id.clone(), true, now());
                    s.link(&d, true);
                }
            }
            PairPhase::Failed(f) => {
                self.mode = Mode::List;
                self.notice = Some((f.message().to_string(), true));
            }
            _ => {}
        }
        textedit::clear(ID_PIN_FIELD);
    }

    fn tick(&mut self) {
        let t = now();
        self.link.tick(t);
        if let Some(m) = self.link.message() {
            if self.notice.is_none() {
                self.notice = Some((m.to_string(), true));
            }
        }
        let was = self.pairing.active();
        self.pairing.tick(t);
        if was && !self.pairing.active() {
            if let Some(s) = &self.session {
                s.cancel_pair();
            }
            self.after_pairing();
        }
    }

    // -----------------------------------------------------------------------------------------
    // Spec

    pub fn spec(&self) -> PanelSpec {
        let widgets = match &self.mode {
            Mode::List => self.list_widgets(),
            Mode::Pair => self.pair_widgets(),
            Mode::Forget { name, .. } => vec![
                Widget::Title {
                    label: format!("Forget “{name}”?"),
                    right: String::new(),
                    toggle: None,
                },
                Widget::Paragraph {
                    text: "You will need to pair this device again to use it.".into(),
                    error: false,
                },
                Widget::ButtonPair {
                    cancel_id: ID_FORGET_NO,
                    ok_id: ID_FORGET_YES,
                    ok_label: "Forget".into(),
                    ok_enabled: true,
                },
            ],
        };
        let screen = match &self.mode {
            Mode::List => 0,
            Mode::Forget { .. } => 1,
            // Menunggu perangkat (1) lalu layar upacara (2): maju selagi pairing berlangsung.
            Mode::Pair => match self.pairing.phase {
                PairPhase::Prompt { .. } => 2,
                _ => 1,
            },
        };
        PanelSpec {
            width: 298.0,
            radius: crate::tokens::PANEL_R,
            margin: 14.0,
            top_pad: 10.0,
            bottom_pad: 6.0,
            widgets,
            enter_id: None,
            anim: SpecAnim {
                screen: Some(screen),
                shake: 0,
                esc_cancel: false,
            },
        }
    }

    fn row_widget(&self, i: usize) -> Widget {
        let d = &self.rows[i];
        let busy = self.link.busy() && self.link.id == d.id;
        Widget::DeviceRow {
            id: ID_ROW_BASE + i as u32,
            label: d.display_name().to_string(),
            icon: d.icon,
            status: if d.paired {
                status_text(d)
            } else {
                String::new()
            },
            active: d.connected,
            busy,
            forget_id: if d.paired {
                ID_FORGET_BASE + i as u32
            } else {
                0
            },
        }
    }

    fn list_widgets(&self) -> Vec<Widget> {
        let toggle = (self.base.radio != RadioPower::Unavailable)
            .then_some((ID_TOGGLE, self.base.radio == RadioPower::On));
        let mut w = vec![Widget::Title {
            label: "Bluetooth".into(),
            right: String::new(),
            toggle,
        }];
        match self.base.radio {
            RadioPower::Unavailable => w.push(Widget::Subtitle {
                text: "No Bluetooth adapter found".into(),
            }),
            RadioPower::Off => w.push(Widget::Subtitle {
                text: "Bluetooth is turned off".into(),
            }),
            RadioPower::On => self.on_widgets(&mut w),
        }
        w.push(Widget::Separator);
        w.push(Widget::ActionRow {
            id: ID_SETTINGS,
            label: "Bluetooth Settings…".into(),
            height: 30.0,
        });
        w
    }

    fn searching(&self) -> bool {
        self.scanning && self.enumerated < WATCHERS && !self.search_failed
    }

    fn on_widgets(&self, w: &mut Vec<Widget>) {
        let mine: Vec<usize> = (0..self.rows.len())
            .filter(|&i| self.rows[i].paired)
            .collect();
        let others: Vec<usize> = (0..self.rows.len())
            .filter(|&i| !self.rows[i].paired)
            .collect();
        w.push(Widget::SectionHeader {
            label: "My Devices".into(),
        });
        if mine.is_empty() {
            w.push(Widget::Subtitle {
                text: if self.searching() {
                    "Searching…".into()
                } else {
                    "No Paired Devices".into()
                },
            });
        }
        for &i in &mine {
            w.push(self.row_widget(i));
        }
        w.push(Widget::SectionHeader {
            label: "Other Devices".into(),
        });
        let shown = if self.expanded {
            others.len()
        } else {
            others.len().min(self.max_other)
        };
        for &i in others.iter().take(shown) {
            w.push(self.row_widget(i));
        }
        if others.len() > shown {
            w.push(Widget::ActionRow {
                id: ID_MORE,
                label: "More Devices".into(),
                height: 28.0,
            });
        }
        if self.search_failed {
            w.push(Widget::Paragraph {
                text: "Couldn't search for Bluetooth devices right now.".into(),
                error: false,
            });
        } else if self.searching() {
            w.push(Widget::Subtitle {
                text: "Searching…".into(),
            });
        } else if others.is_empty() {
            w.push(Widget::Subtitle {
                text: "No Other Devices Found".into(),
            });
        }
        if let Some((msg, error)) = &self.notice {
            w.push(Widget::Paragraph {
                text: msg.clone(),
                error: *error,
            });
        }
    }

    fn pair_widgets(&self) -> Vec<Widget> {
        let name = self
            .pair_dev
            .as_ref()
            .map_or("device".to_string(), |d| d.display_name().to_string());
        let title = |t: String| Widget::Title {
            label: t,
            right: String::new(),
            toggle: None,
        };
        let buttons = |ok_label: &str, ok_enabled: bool| Widget::ButtonPair {
            cancel_id: ID_PAIR_CANCEL,
            ok_id: ID_PAIR_OK,
            ok_label: ok_label.into(),
            ok_enabled,
        };
        match &self.pairing.phase {
            PairPhase::Prompt { kind, pin } => match kind {
                PairKind::ConfirmOnly => {
                    vec![title(format!("Pair with “{name}”?")), buttons("Pair", true)]
                }
                PairKind::ConfirmPinMatch => vec![
                    title(format!("Confirm this code matches “{name}”")),
                    Widget::BigCode {
                        text: format_code(pin),
                    },
                    buttons("Pair", true),
                ],
                PairKind::DisplayPin => vec![
                    title(format!("Enter this code on “{name}”")),
                    Widget::BigCode {
                        text: format_code(pin),
                    },
                    buttons("Pairing…", false),
                ],
                PairKind::ProvidePin => {
                    let mut pin = textedit::text(ID_PIN_FIELD);
                    let ok = validate_pin(&pin).is_ok();
                    zeroize(&mut pin);
                    let mut v = vec![
                        title(format!("Enter the PIN for “{name}”")),
                        Widget::TextField {
                            id: ID_PIN_FIELD,
                            placeholder: "PIN".into(),
                            masked: false,
                            eye_id: 0,
                        },
                    ];
                    if let Some(e) = &self.pin_error {
                        v.push(Widget::Paragraph {
                            text: e.clone(),
                            error: true,
                        });
                    }
                    v.push(buttons("Pair", ok));
                    v
                }
            },
            // Menunggu perangkat/Windows (Starting) atau hasil (Working).
            _ => vec![
                title(format!("Pairing with “{name}”")),
                Widget::Subtitle {
                    text: "Waiting for the device…".into(),
                },
                buttons("Pairing…", false),
            ],
        }
    }

    // -----------------------------------------------------------------------------------------
    // Aksi

    fn set_radio(&mut self) {
        let target_on = self.base.radio != RadioPower::On;
        self.base.radio = if target_on {
            RadioPower::On
        } else {
            RadioPower::Off
        };
        if !target_on {
            self.stop_search();
        }
        radios::set_radio(RadioKind::Bluetooth, target_on, self.notify, self.tag);
    }

    fn click_row(&mut self, i: usize) {
        let Some(d) = self.rows.get(i).cloned() else {
            return;
        };
        let Some(s) = self.session.clone() else {
            return;
        };
        self.notice = None;
        if d.paired {
            if self.link.busy() {
                return;
            }
            let connect = !d.connected;
            self.link.start(d.id.clone(), connect, now());
            s.link(&d, connect);
        } else {
            if self.pairing.active() {
                return;
            }
            textedit::clear(ID_PIN_FIELD);
            self.pin_error = None;
            self.pairing.begin(d.id.clone(), now());
            self.pair_dev = Some(d.clone());
            self.mode = Mode::Pair;
            s.pair(d.id);
        }
    }

    fn accept(&mut self) {
        let kind = match &self.pairing.phase {
            PairPhase::Prompt { kind, .. } => *kind,
            _ => return,
        };
        let mut pin = None;
        if kind == PairKind::ProvidePin {
            let p = textedit::text(ID_PIN_FIELD);
            if let Err(e) = validate_pin(&p) {
                self.pin_error = Some(
                    match e {
                        crate::system::bt_model::PinError::Empty => "Enter the PIN.",
                        crate::system::bt_model::PinError::NotDigits => "The PIN is digits only.",
                        crate::system::bt_model::PinError::TooLong => "The PIN is too long.",
                    }
                    .to_string(),
                );
                return;
            }
            pin = Some(p);
        }
        if self.pairing.accept(now()) {
            if let Some(s) = &self.session {
                s.accept_pair(pin);
            }
        } else if let Some(mut p) = pin {
            zeroize(&mut p);
        }
        textedit::clear(ID_PIN_FIELD);
    }

    fn cancel_pairing(&mut self) {
        self.pairing.cancel();
        if let Some(s) = &self.session {
            s.cancel_pair();
        }
        textedit::clear(ID_PIN_FIELD);
        self.mode = Mode::List;
        self.notice = None;
    }

    fn ask_forget(&mut self, i: usize) {
        if let Some(d) = self.rows.get(i) {
            if d.paired {
                self.mode = Mode::Forget {
                    id: d.id.clone(),
                    name: d.display_name().to_string(),
                };
            }
        }
    }

    pub fn in_list_mode(&self) -> bool {
        self.mode == Mode::List
    }

    pub fn handle(&mut self, ev: Event) -> Outcome {
        match ev {
            Event::Refresh => {
                self.refresh();
                self.tick();
            }
            Event::Toggle(ID_TOGGLE) => self.set_radio(),
            Event::Click(ID_SETTINGS) => {
                system::open("ms-settings:bluetooth", None);
                return Outcome::Close;
            }
            Event::Click(ID_MORE) => self.expanded = true,
            Event::Click(ID_PAIR_OK) | Event::Submit(ID_PIN_FIELD) => self.accept(),
            Event::Click(ID_PAIR_CANCEL) | Event::Cancel => {
                if self.mode == Mode::List {
                    return Outcome::Keep;
                }
                self.cancel_pairing();
            }
            Event::Changed(ID_PIN_FIELD) => {
                self.pin_error = None;
                // Hanya angka.
                let mut t = textedit::text(ID_PIN_FIELD);
                if !t.chars().all(|c| c.is_ascii_digit()) {
                    let digits: String = t.chars().filter(char::is_ascii_digit).collect();
                    textedit::with(ID_PIN_FIELD, |f| {
                        f.wipe();
                        f.insert(&digits);
                    });
                }
                zeroize(&mut t);
            }
            Event::Click(ID_FORGET_YES) => {
                if let (Mode::Forget { id, .. }, Some(s)) = (&self.mode, &self.session) {
                    s.unpair(id.clone());
                }
                self.mode = Mode::List;
            }
            Event::Click(ID_FORGET_NO) => self.mode = Mode::List,
            Event::Click(id)
                if (ID_FORGET_BASE..ID_FORGET_BASE + MAX_ROWS as u32).contains(&id) =>
            {
                self.ask_forget((id - ID_FORGET_BASE) as usize);
            }
            Event::RightClick(id) if (ID_ROW_BASE..ID_FORGET_BASE).contains(&id) => {
                self.ask_forget((id - ID_ROW_BASE) as usize);
            }
            Event::Click(id) if (ID_ROW_BASE..ID_FORGET_BASE).contains(&id) => {
                self.click_row((id - ID_ROW_BASE) as usize);
            }
            _ => return Outcome::Keep,
        }
        Outcome::Update(self.spec())
    }

    /// Pairing berjalan: layar upacara terbuka.
    #[cfg(test)]
    fn link_phase(&self) -> &crate::system::bt_model::LinkPhase {
        &self.link.phase
    }
}

impl Drop for BtManager {
    fn drop(&mut self) {
        // Panel/halaman ditutup: batalkan pairing dan hentikan pencarian (sesi di-drop); PIN ditimpa.
        if let Some(s) = &self.session {
            if self.pairing.active() {
                s.cancel_pair();
            }
        }
        textedit::clear(ID_PIN_FIELD);
    }
}

/// Spesifikasi contoh untuk pratinjau offscreen (tes manual).
#[cfg(test)]
pub(crate) fn preview_spec(kind: &str) -> PanelSpec {
    let mut m = tests::sample();
    let target = m.rows.iter().find(|d| !d.paired).cloned();
    match kind {
        "searching" => {
            m.rows.retain(|d| d.paired);
            m.scanning = true;
            m.enumerated = 1;
            m.notice = None;
        }
        "connecting" => {
            let id = m
                .rows
                .iter()
                .find(|d| d.paired && !d.connected)
                .map(|d| d.id.clone());
            if let Some(id) = id {
                m.link.start(id, true, 0);
            }
        }
        "pair-confirm" | "pair-match" | "pair-display" | "pair-pin" | "pair-waiting" => {
            m.pair_dev = target;
            m.pairing.begin("x".into(), 0);
            let (k, pin) = match kind {
                "pair-confirm" => (Some(PairKind::ConfirmOnly), ""),
                "pair-match" => (Some(PairKind::ConfirmPinMatch), "482916"),
                "pair-display" => (Some(PairKind::DisplayPin), "073519"),
                "pair-pin" => (Some(PairKind::ProvidePin), ""),
                _ => (None, ""),
            };
            if let Some(k) = k {
                m.pairing.on_request(k, pin.into(), 0);
            }
            m.mode = Mode::Pair;
        }
        "forget" => {
            m.mode = Mode::Forget {
                id: "x".into(),
                name: "AirPods Pro".into(),
            }
        }
        "off" => {
            m.base.radio = RadioPower::Off;
            m.rows.clear();
        }
        _ => {}
    }
    let spec = m.spec();
    // Drop menimpa kolom PIN; pratinjau mengisinya sendiri sebelum menggambar.
    std::mem::forget(m);
    spec
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::bt_model::{LinkPhase, PairFail, UNKNOWN};

    fn dev(id: &str, name: &str, paired: bool, conn: bool) -> Dev {
        Dev {
            id: id.into(),
            key: id.into(),
            name: name.into(),
            paired,
            connected: conn,
            le: false,
            icon: "\u{E702}",
            battery: None,
            signal: None,
            address: None,
        }
    }

    pub(super) fn sample() -> BtManager {
        let n = Notify::new(windows::Win32::Foundation::HWND::default(), 0);
        let mut m = BtManager::blank(
            n,
            0,
            8,
            BtState {
                radio: RadioPower::On,
                devices: Vec::new(),
            },
        );
        let mut buds = dev("buds", "AirPods Pro", true, true);
        buds.icon = "\u{E7F6}";
        buds.battery = Some(82);
        let mut kb = dev("kb", "Keyboard K380", true, false);
        kb.icon = "\u{E962}";
        kb.le = true;
        let mut sp = dev("sp", "Soundbar", false, false);
        sp.signal = Some(-50);
        sp.icon = "\u{E7F6}";
        let mut ph = dev("ph", "Pixel 8", false, false);
        ph.signal = Some(-70);
        ph.icon = "\u{E8EA}";
        for d in [buds, kb, sp, ph, dev("u", "", false, false)] {
            m.by_id.insert(d.id.clone(), d);
        }
        m.enumerated = WATCHERS;
        m.rebuild();
        m
    }

    fn rows(spec: &PanelSpec) -> Vec<String> {
        spec.widgets
            .iter()
            .filter_map(|w| match w {
                Widget::DeviceRow { label, .. } => Some(label.clone()),
                _ => None,
            })
            .collect()
    }

    fn headers(spec: &PanelSpec) -> Vec<String> {
        spec.widgets
            .iter()
            .filter_map(|w| match w {
                Widget::SectionHeader { label } => Some(label.clone()),
                _ => None,
            })
            .collect()
    }

    fn has_sub(spec: &PanelSpec, t: &str) -> bool {
        spec.widgets
            .iter()
            .any(|w| matches!(w, Widget::Subtitle { text } if text == t))
    }

    #[test]
    fn two_section_list() {
        let m = sample();
        let s = m.spec();
        assert_eq!(headers(&s), ["My Devices", "Other Devices"]);
        assert_eq!(
            rows(&s),
            [
                "AirPods Pro",
                "Keyboard K380",
                "Soundbar",
                "Pixel 8",
                UNKNOWN
            ]
        );
        assert!(s.widgets.iter().any(|w| matches!(w, Widget::DeviceRow { label, status, active: true, forget_id, .. } if label == "AirPods Pro" && status == "Connected · 82%" && *forget_id != 0)));
        assert!(s.widgets.iter().any(|w| matches!(w, Widget::DeviceRow { label, status, active: false, .. } if label == "Keyboard K380" && status == "Not Connected")));
        // Perangkat belum terpasang: tanpa status dan tanpa tombol lupakan.
        assert!(s.widgets.iter().any(|w| matches!(w, Widget::DeviceRow { label, status, forget_id: 0, .. } if label == "Soundbar" && status.is_empty())));
        assert!(!has_sub(&s, "Searching…"));
    }

    #[test]
    fn searching_and_empty_states() {
        let n = Notify::new(windows::Win32::Foundation::HWND::default(), 0);
        let mut m = BtManager::blank(
            n,
            0,
            8,
            BtState {
                radio: RadioPower::On,
                devices: Vec::new(),
            },
        );
        // Tanpa sesi: bukan "mencari".
        assert!(has_sub(&m.spec(), "No Paired Devices"));
        assert!(has_sub(&m.spec(), "No Other Devices Found"));
        m.search_failed = true;
        assert!(m.spec().widgets.iter().any(
            |w| matches!(w, Widget::Paragraph { text, .. } if text.contains("Couldn't search"))
        ));
    }

    #[test]
    fn radio_states() {
        let n = Notify::new(windows::Win32::Foundation::HWND::default(), 0);
        let m = BtManager::blank(
            n,
            0,
            8,
            BtState {
                radio: RadioPower::Unavailable,
                devices: Vec::new(),
            },
        );
        let s = m.spec();
        assert!(has_sub(&s, "No Bluetooth adapter found"));
        assert!(matches!(&s.widgets[0], Widget::Title { toggle: None, .. }));
        let mut m = m;
        m.base.radio = RadioPower::Off;
        let s = m.spec();
        assert!(has_sub(&s, "Bluetooth is turned off"));
        assert!(matches!(
            &s.widgets[0],
            Widget::Title {
                toggle: Some((ID_TOGGLE, false)),
                ..
            }
        ));
        assert!(s.widgets.iter().any(
            |w| matches!(w, Widget::ActionRow { label, .. } if label == "Bluetooth Settings…")
        ));
    }

    #[test]
    fn more_devices_expands() {
        let n = Notify::new(windows::Win32::Foundation::HWND::default(), 0);
        let mut m = BtManager::blank(
            n,
            0,
            2,
            BtState {
                radio: RadioPower::On,
                devices: Vec::new(),
            },
        );
        for i in 0..5 {
            let mut d = dev(&format!("d{i}"), &format!("Dev{i}"), false, false);
            d.signal = Some(-40 - i);
            m.by_id.insert(d.id.clone(), d);
        }
        m.rebuild();
        assert_eq!(rows(&m.spec()).len(), 2);
        assert!(m
            .spec()
            .widgets
            .iter()
            .any(|w| matches!(w, Widget::ActionRow { label, .. } if label == "More Devices")));
        m.handle(Event::Click(ID_MORE));
        assert_eq!(rows(&m.spec()).len(), 5);
    }

    #[test]
    fn events_upsert_patch_remove() {
        let mut m = sample();
        m.on_event(Evt::Patch {
            id: "kb".into(),
            connected: Some(true),
            paired: None,
            signal: None,
            battery: Some(40),
        });
        m.rebuild();
        assert!(m.spec().widgets.iter().any(|w| matches!(w, Widget::DeviceRow { label, status, .. } if label == "Keyboard K380" && status == "Connected · 40%")));
        // Removed dari watcher "belum terpasang" untuk perangkat yang sudah terpasang diabaikan.
        m.on_event(Evt::Remove {
            id: "kb".into(),
            paired_watcher: false,
        });
        assert!(m.by_id.contains_key("kb"));
        m.on_event(Evt::Remove {
            id: "sp".into(),
            paired_watcher: false,
        });
        assert!(!m.by_id.contains_key("sp"));
        // Unpair: watcher terpasang melepas perangkat.
        m.on_event(Evt::Remove {
            id: "kb".into(),
            paired_watcher: true,
        });
        assert!(!m.by_id.contains_key("kb"));
    }

    #[test]
    fn classic_and_le_duplicates_merge_in_rebuild() {
        let n = Notify::new(windows::Win32::Foundation::HWND::default(), 0);
        let mut m = BtManager::blank(
            n,
            0,
            8,
            BtState {
                radio: RadioPower::On,
                devices: Vec::new(),
            },
        );
        let mut a = dev("classic", "Headset", true, false);
        a.key = "k".into();
        let mut b = dev("le", "", true, true);
        b.key = "k".into();
        b.le = true;
        for d in [a, b] {
            m.by_id.insert(d.id.clone(), d);
        }
        m.rebuild();
        assert_eq!(m.rows.len(), 1);
        assert!(m.rows[0].connected && m.rows[0].name == "Headset" && !m.rows[0].le);
    }

    #[test]
    fn click_paired_without_session_is_safe_and_with_pair_modes() {
        // Tanpa sesi (panel tidak punya WinRT di tes) klik tidak berbuat apa-apa dan tidak crash.
        let mut m = sample();
        assert!(matches!(
            m.handle(Event::Click(ID_ROW_BASE)),
            Outcome::Update(_)
        ));
        assert!(m.in_list_mode());
        assert_eq!(m.link_phase(), &LinkPhase::Idle);
    }

    fn pairing_screen(m: &mut BtManager, kind: PairKind, pin: &str) -> PanelSpec {
        m.pair_dev = m.rows.iter().find(|d| !d.paired && d.named()).cloned();
        m.pairing.begin("x".into(), 0);
        m.pairing.on_request(kind, pin.into(), 0);
        m.mode = Mode::Pair;
        m.spec()
    }

    fn title(s: &PanelSpec) -> String {
        match &s.widgets[0] {
            Widget::Title { label, .. } => label.clone(),
            _ => String::new(),
        }
    }

    #[test]
    fn pairing_screens() {
        let mut m = sample();
        let s = pairing_screen(&mut m, PairKind::ConfirmOnly, "");
        assert_eq!(title(&s), "Pair with “Soundbar”?");
        assert!(
            matches!(s.widgets.last(), Some(Widget::ButtonPair { ok_label, ok_enabled: true, .. }) if ok_label == "Pair")
        );

        let s = pairing_screen(&mut m, PairKind::ConfirmPinMatch, "123456");
        assert_eq!(title(&s), "Confirm this code matches “Soundbar”");
        assert!(s
            .widgets
            .iter()
            .any(|w| matches!(w, Widget::BigCode { text } if text == "123 456")));
        assert!(matches!(
            s.widgets.last(),
            Some(Widget::ButtonPair {
                ok_enabled: true,
                ..
            })
        ));

        let s = pairing_screen(&mut m, PairKind::DisplayPin, "654321");
        assert_eq!(title(&s), "Enter this code on “Soundbar”");
        assert!(s
            .widgets
            .iter()
            .any(|w| matches!(w, Widget::BigCode { text } if text == "654 321")));
        assert!(matches!(
            s.widgets.last(),
            Some(Widget::ButtonPair {
                ok_enabled: false,
                ..
            })
        ));

        let s = pairing_screen(&mut m, PairKind::ProvidePin, "");
        assert_eq!(title(&s), "Enter the PIN for “Soundbar”");
        assert!(s.widgets.iter().any(|w| matches!(
            w,
            Widget::TextField {
                id: ID_PIN_FIELD,
                masked: false,
                ..
            }
        )));
        assert!(matches!(
            s.widgets.last(),
            Some(Widget::ButtonPair {
                ok_enabled: false,
                ..
            })
        ));
        textedit::with(ID_PIN_FIELD, |t| {
            t.insert("0000");
        });
        assert!(matches!(
            m.spec().widgets.last(),
            Some(Widget::ButtonPair {
                ok_enabled: true,
                ..
            })
        ));
    }

    #[test]
    fn waiting_screen_and_results() {
        let mut m = sample();
        m.pair_dev = m.rows.iter().find(|d| d.name == "Pixel 8").cloned();
        m.pairing.begin("ph".into(), 0);
        m.mode = Mode::Pair;
        let s = m.spec();
        assert_eq!(title(&s), "Pairing with “Pixel 8”");
        assert!(has_sub(&s, "Waiting for the device…"));
        // Gagal: kembali ke daftar dengan pesan.
        m.on_event(Evt::PairResult(Err(PairFail::Failed)));
        assert!(m.in_list_mode());
        assert!(m.spec().widgets.iter().any(
            |w| matches!(w, Widget::Paragraph { text, error: true } if text == "Pairing failed.")
        ));
        // Berhasil: daftar tanpa galat.
        m.notice = None;
        m.pairing.begin("ph".into(), 0);
        m.mode = Mode::Pair;
        m.on_event(Evt::PairResult(Ok(())));
        assert!(m.in_list_mode());
        assert!(m.notice.is_none());
    }

    #[test]
    fn cancel_and_late_result_ignored() {
        let mut m = sample();
        m.pair_dev = m.rows.iter().find(|d| !d.paired).cloned();
        m.pairing.begin("sp".into(), 0);
        m.pairing
            .on_request(PairKind::ConfirmOnly, String::new(), 0);
        m.mode = Mode::Pair;
        m.handle(Event::Click(ID_PAIR_CANCEL));
        assert!(m.in_list_mode());
        assert!(m.notice.is_none());
        // Hasil susulan dari pekerja tidak memunculkan galat.
        m.on_event(Evt::PairResult(Err(PairFail::Cancelled)));
        assert!(m.notice.is_none());
        assert!(!m.pairing.active());
    }

    #[test]
    fn pin_entry_validation_and_digit_filter() {
        let mut m = sample();
        pairing_screen(&mut m, PairKind::ProvidePin, "");
        textedit::with(ID_PIN_FIELD, |t| {
            t.insert("12ab34");
        });
        m.handle(Event::Changed(ID_PIN_FIELD));
        assert_eq!(textedit::text(ID_PIN_FIELD), "1234");
        // Pair tanpa PIN: galat inline, tetap di layar.
        textedit::clear(ID_PIN_FIELD);
        m.handle(Event::Click(ID_PAIR_OK));
        assert!(matches!(m.pairing.phase, PairPhase::Prompt { .. }));
        assert!(m.spec().widgets.iter().any(
            |w| matches!(w, Widget::Paragraph { text, error: true } if text == "Enter the PIN.")
        ));
    }

    #[test]
    fn forget_flow() {
        let mut m = sample();
        let i = m.rows.iter().position(|d| d.name == "AirPods Pro").unwrap();
        m.handle(Event::Click(ID_FORGET_BASE + i as u32));
        let s = m.spec();
        assert_eq!(title(&s), "Forget “AirPods Pro”?");
        m.handle(Event::Click(ID_FORGET_NO));
        assert!(m.in_list_mode());
        m.handle(Event::RightClick(ID_ROW_BASE + i as u32));
        assert!(matches!(m.mode, Mode::Forget { .. }));
        m.handle(Event::Click(ID_FORGET_YES));
        assert!(m.in_list_mode());
        // Perangkat belum terpasang tidak bisa dilupakan.
        let j = m.rows.iter().position(|d| d.name == "Soundbar").unwrap();
        m.handle(Event::RightClick(ID_ROW_BASE + j as u32));
        assert!(m.in_list_mode());
    }

    #[test]
    fn link_busy_and_failure_message() {
        let mut m = sample();
        m.link.start("kb".into(), true, 0);
        let s = m.spec();
        assert!(s.widgets.iter().any(
            |w| matches!(w, Widget::DeviceRow { label, busy: true, .. } if label == "Keyboard K380")
        ));
        assert!(crate::menu::widgets::spins(&s));
        m.on_event(Evt::LinkResult {
            id: "kb".into(),
            ok: false,
        });
        let s = m.spec();
        assert!(!crate::menu::widgets::spins(&s));
        assert!(s.widgets.iter().any(|w| matches!(w, Widget::Paragraph { text, .. } if text == "Couldn't connect. Make sure the device is on and nearby.")));
        // Putus yang gagal punya pesan sendiri.
        m.notice = None;
        m.link.start("buds".into(), false, 0);
        m.on_event(Evt::LinkResult {
            id: "buds".into(),
            ok: false,
        });
        assert!(m
            .notice
            .as_ref()
            .is_some_and(|(t, _)| t == "Couldn't disconnect."));
    }

    #[test]
    fn unpair_failure_notice() {
        let mut m = sample();
        m.on_event(Evt::Unpaired(false));
        assert!(m
            .notice
            .as_ref()
            .is_some_and(|(t, e)| t == "Couldn't forget the device." && *e));
        m.notice = None;
        m.on_event(Evt::Unpaired(true));
        assert!(m.notice.is_none());
    }

    #[test]
    fn pairing_timeout_returns_to_list() {
        let mut m = sample();
        pairing_screen(&mut m, PairKind::ConfirmOnly, "");
        m.pairing.since = 0;
        m.pairing.tick(crate::system::bt_model::PAIR_TIMEOUT_MS);
        m.after_pairing();
        assert!(m.in_list_mode());
        assert!(m
            .notice
            .as_ref()
            .is_some_and(|(t, _)| t == "Pairing timed out."));
    }
}
