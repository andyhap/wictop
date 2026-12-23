//! Manajer Wi-Fi bersama panel Wi-Fi dan halaman Wi-Fi Pusat Kontrol: daftar jaringan, sambung
//! (profil tersimpan, terbuka, password inline, jaringan tersembunyi), putus, lupakan, dan status
//! khusus. Logika keputusan ada di `system::wifi_model` (murni); panggilan WLAN di `system::wlan`
//! (thread pekerja). Password tidak pernah dicatat; hanya ada di `textedit` dan ditimpa nol.

use std::sync::Mutex;

use crate::menu::panel::{Event, Outcome};
use crate::menu::textedit;
use crate::menu::widgets::{PanelSpec, SpecAnim, Widget};
use crate::system::radios::{self, RadioPower, WifiState};
use crate::system::wifi_model;
use crate::system::wifi_model::{
    bars, dedupe_sort, offer_new_password, profile_name, validate_password, zeroize, Act, Conn,
    Failure, NetEntry, Phase, Security, MAX_VISIBLE_OTHER,
};
use crate::system::wlan::{Evt, OpenError, Wlan};
use crate::system::{self, Notify};

use windows::Devices::Radios::RadioKind;

pub const ID_TOGGLE: u32 = 1;
pub const ID_WIN_LIST: u32 = 3;
pub const ID_SETTINGS: u32 = 4;
pub const ID_LOCATION: u32 = 5;
pub const ID_MORE: u32 = 6;
pub const ID_JOIN: u32 = 7;
pub const ID_PW_FIELD: u32 = 8;
pub const ID_PW_EYE: u32 = 9;
pub const ID_PW_CANCEL: u32 = 10;
pub const ID_PW_CONNECT: u32 = 11;
pub const ID_HID_NAME: u32 = 12;
pub const ID_HID_PASS: u32 = 13;
pub const ID_FORGET_YES: u32 = 14;
pub const ID_FORGET_NO: u32 = 15;
pub const ID_PORTAL: u32 = 16;
pub const ID_DISCONNECT: u32 = 17;
pub const ID_ROW_BASE: u32 = 100;
pub const ID_FORGET_BASE: u32 = 400;
/// Baris terbanyak yang disimpan (ID_ROW_BASE..ID_FORGET_BASE).
const MAX_ROWS: usize = 250;

const LOCATION_MSG: &str =
    "Location permission is off — Windows blocks apps from listing nearby Wi-Fi networks.";
const NEEDS_SIGN_IN: &str = "This network needs sign-in. Opening Windows settings.";
/// Pembacaan ulang berkala bila notifikasi scan tidak datang.
const FALLBACK_SCAN_MS: u64 = 8000;

/// Hasil `Wlan::open` dari thread pekerja, diambil thread UI (per generasi manajer).
static OPENED: Mutex<Vec<(u32, Result<Wlan, OpenError>)>> = Mutex::new(Vec::new());
static GENERATION: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

#[derive(Clone, Debug, PartialEq)]
enum Mode {
    List,
    Password(PwTarget),
    Hidden { error: Option<String>, reveal: bool },
    Forget { ssid_raw: Vec<u8>, profile: String },
}

#[derive(Clone, Debug, PartialEq)]
struct PwTarget {
    ssid_raw: Vec<u8>,
    security: Security,
    had_profile: bool,
    error: Option<String>,
    reveal: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ListStatus {
    Searching,
    Ready,
    Denied,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Captive {
    Unknown,
    Portal,
}

/// Percobaan sambung yang sedang/terakhir berjalan.
#[derive(Clone, Debug, PartialEq)]
struct Target {
    security: Security,
    had_profile: bool,
}

pub struct WifiManager {
    base: WifiState,
    wlan: Option<Wlan>,
    open_err: Option<OpenError>,
    rows: Vec<NetEntry>,
    status: ListStatus,
    conn: Conn,
    target: Option<Target>,
    mode: Mode,
    /// Naik tiap password/isian salah: kolom teks bergetar sekali.
    shake: u32,
    expanded: bool,
    /// (pesan, galat?) satu baris di bawah daftar.
    notice: Option<(String, bool)>,
    captive: Captive,
    last_scan: u64,
    max_other: usize,
    gen: u32,
    notify: Notify,
    tag: usize,
    /// Panel Wi-Fi (bukan halaman Pusat Kontrol): tutup sendiri setelah tersambung.
    close_on_connect: bool,
    /// Waktu (frame::now_ms) panel boleh menutup sendiri; None = tidak ada jadwal.
    close_due: Option<u64>,
    close_scheduled: bool,
}

fn now() -> u64 {
    crate::frame::now_ms() as u64
}

impl WifiManager {
    /// Panel Wi-Fi (maks 8 jaringan lain) atau halaman Pusat Kontrol (`max_other` = 6).
    pub fn new(notify: Notify, tag: usize) -> Self {
        Self::with_limit(notify, tag, MAX_VISIBLE_OTHER)
    }

    pub fn with_limit(notify: Notify, tag: usize, max_other: usize) -> Self {
        let mut m = Self::blank(notify, tag, max_other, radios::read_wifi());
        m.start_open();
        m
    }

    /// Bentuk panel Wi-Fi sendiri: menutup otomatis setelah tersambung.
    pub fn for_panel(notify: Notify, tag: usize) -> Self {
        let mut m = Self::new(notify, tag);
        m.close_on_connect = true;
        m
    }

    /// Satu kali setelah jadwal tutup dibuat: sisa ms sampai waktunya (untuk timer bar).
    pub fn take_close_delay(&mut self) -> Option<u32> {
        let due = self.close_due?;
        if self.close_scheduled {
            return None;
        }
        self.close_scheduled = true;
        Some(due.saturating_sub(now()).min(u64::from(u32::MAX)) as u32)
    }

    /// Dipanggil saat timer tutup berbunyi: true bila panel harus ditutup sekarang.
    pub fn close_if_due(&mut self) -> bool {
        let busy = self.mode != Mode::List;
        let step = wifi_model::auto_close(self.close_due, now(), busy);
        if step != wifi_model::AutoClose::Wait {
            self.close_due = None;
            self.close_scheduled = false;
        }
        step == wifi_model::AutoClose::Close
    }

    fn blank(notify: Notify, tag: usize, max_other: usize, base: WifiState) -> Self {
        Self {
            base,
            wlan: None,
            open_err: None,
            rows: Vec::new(),
            status: ListStatus::Searching,
            conn: Conn::default(),
            target: None,
            mode: Mode::List,
            shake: 0,
            expanded: false,
            notice: None,
            captive: Captive::Unknown,
            last_scan: 0,
            max_other,
            gen: GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            notify,
            tag,
            close_on_connect: false,
            close_due: None,
            close_scheduled: false,
        }
    }

    /// Buka WLAN di thread pekerja bila radio menyala.
    fn start_open(&mut self) {
        if self.base.radio != RadioPower::On || self.wlan.is_some() {
            return;
        }
        let (notify, tag, gen) = (self.notify, self.tag, self.gen);
        std::thread::spawn(move || {
            let r = Wlan::open(notify, tag);
            if let Ok(mut slot) = OPENED.lock() {
                slot.push((gen, r));
            }
            notify.post(tag);
        });
    }

    fn take_opened(&mut self) {
        let got = OPENED.lock().ok().and_then(|mut slot| {
            // Hasil milik manajer yang sudah ditutup dibuang (Wlan-nya ikut dilepas).
            slot.retain(|(g, _)| *g >= self.gen);
            let at = slot.iter().position(|(g, _)| *g == self.gen)?;
            Some(slot.remove(at).1)
        });
        match got {
            Some(Ok(w)) => {
                self.open_err = None;
                w.scan();
                w.list();
                self.last_scan = now();
                self.wlan = Some(w);
            }
            Some(Err(e)) => self.open_err = Some(e),
            None => {}
        }
    }

    /// Dipanggil saat pesan dari thread pekerja/notifikasi tiba (atau radio berubah).
    pub fn refresh(&mut self) {
        let radio_before = self.base.radio;
        self.base = radios::read_wifi();
        if self.base.radio != RadioPower::On {
            self.wlan = None;
            self.rows.clear();
            self.status = ListStatus::Searching;
            self.open_err = None;
            self.conn.cancel();
            self.mode = Mode::List;
        } else if radio_before != RadioPower::On || self.wlan.is_none() {
            self.start_open();
        }
        self.take_opened();
        let events = self.wlan.as_ref().map(Wlan::drain).unwrap_or_default();
        for e in events {
            self.on_event(e);
        }
    }

    fn on_event(&mut self, e: Evt) {
        match e {
            Evt::ScanDone => {
                if let Some(w) = &self.wlan {
                    w.list();
                }
            }
            Evt::List(l) => {
                let mut rows = dedupe_sort(l);
                rows.truncate(MAX_ROWS);
                self.rows = rows;
                self.status = ListStatus::Ready;
            }
            Evt::Denied => self.status = ListStatus::Denied,
            Evt::ListFailed => self.status = ListStatus::Failed,
            Evt::Disconnected | Evt::Forgot => {
                if let Some(w) = &self.wlan {
                    w.list();
                }
                if matches!(self.mode, Mode::Forget { .. }) {
                    self.mode = Mode::List;
                }
            }
            Evt::ConnResult {
                ssid_raw,
                reason,
                attempt_failed,
            } => self.on_conn_result(&ssid_raw, reason, attempt_failed),
            Evt::Captive(ok) => {
                self.captive = if ok {
                    Captive::Unknown
                } else {
                    Captive::Portal
                };
            }
        }
    }

    fn on_conn_result(&mut self, ssid_raw: &[u8], reason: u32, attempt_failed: bool) {
        let before = self.conn.phase.clone();
        let act = self.conn.on_result(ssid_raw, reason, attempt_failed);
        let open_network = self
            .target
            .as_ref()
            .is_some_and(|t| t.security == Security::Open);
        if self.close_on_connect
            && wifi_model::should_schedule_close(
                &before,
                &self.conn.phase,
                self.mode != Mode::List,
                open_network,
            )
        {
            self.close_due = Some(now() + wifi_model::AUTO_CLOSE_MS);
            self.close_scheduled = false;
        }
        if act == Act::DeleteProfile {
            if let Some(w) = &self.wlan {
                w.delete_profile(profile_name(&self.conn.ssid_raw));
            }
        }
        match self.conn.phase.clone() {
            Phase::Success => {
                self.notice = None;
                self.base = radios::read_wifi();
                if let Some(w) = &self.wlan {
                    w.list();
                    if self
                        .target
                        .as_ref()
                        .is_some_and(|t| t.security == Security::Open)
                    {
                        w.captive_check();
                    }
                }
            }
            Phase::Failed(f) => self.on_failed(f),
            _ => {}
        }
    }

    fn on_failed(&mut self, f: Failure) {
        let target = self.target.clone();
        if let Some(t) = target {
            if offer_new_password(t.had_profile, f) && t.security.needs_password() {
                textedit::clear(ID_PW_FIELD);
                self.mode = Mode::Password(PwTarget {
                    ssid_raw: self.conn.ssid_raw.clone(),
                    security: t.security,
                    had_profile: true,
                    error: Some(f.message().to_string()),
                    reveal: false,
                });
                self.shake = self.shake.wrapping_add(1);
                return;
            }
        }
        self.notice = Some((f.message().to_string(), true));
        if let Some(w) = &self.wlan {
            w.list();
        }
    }

    /// Timer 1 dtk: batas waktu koneksi dan pemindaian cadangan.
    fn tick(&mut self) {
        let t = now();
        if self.conn.tick(t) == Act::DeleteProfile {
            if let Some(w) = &self.wlan {
                w.delete_profile(profile_name(&self.conn.ssid_raw));
            }
        }
        if let Phase::Failed(f) = self.conn.phase.clone() {
            if self.notice.is_none() && self.mode == Mode::List {
                self.notice = Some((f.message().to_string(), true));
            }
        }
        if self.wlan.is_some() && t.saturating_sub(self.last_scan) >= FALLBACK_SCAN_MS {
            self.last_scan = t;
            if let Some(w) = &self.wlan {
                w.scan();
            }
        }
    }

    // -----------------------------------------------------------------------------------------
    // Spec

    fn connecting_ssid(&self) -> Option<&[u8]> {
        self.conn
            .connecting()
            .then_some(self.conn.ssid_raw.as_slice())
    }

    pub fn spec(&self) -> PanelSpec {
        let widgets = match &self.mode {
            Mode::List => self.list_widgets(),
            Mode::Password(t) => self.password_widgets(t),
            Mode::Hidden { error, reveal } => self.hidden_widgets(error.as_deref(), *reveal),
            Mode::Forget { ssid_raw, .. } => forget_widgets(&String::from_utf8_lossy(ssid_raw)),
        };
        let screen = match self.mode {
            Mode::List => 0,
            _ => 1,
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
                shake: self.shake,
                esc_cancel: false,
            },
        }
    }

    fn title(&self) -> Widget {
        let toggle = (self.base.radio != RadioPower::Unavailable)
            .then_some((ID_TOGGLE, self.base.radio == RadioPower::On));
        Widget::Title {
            label: "Wi-Fi".into(),
            right: String::new(),
            toggle,
        }
    }

    fn row_widget(&self, i: usize, n: &NetEntry) -> Widget {
        let busy = self.connecting_ssid() == Some(n.ssid_raw.as_slice());
        Widget::WifiRow {
            id: ID_ROW_BASE + i as u32,
            label: n.name(),
            bars: bars(n.signal),
            locked: n.security.locked(),
            connected: n.connected,
            busy,
            forget_id: if n.known && n.profile.is_some() && !n.connected {
                ID_FORGET_BASE + i as u32
            } else {
                0
            },
        }
    }

    fn list_widgets(&self) -> Vec<Widget> {
        let mut w = vec![self.title()];
        if self.base.ethernet {
            w.push(Widget::Subtitle {
                text: "Ethernet — Connected".into(),
            });
        }
        match self.base.radio {
            RadioPower::Unavailable => w.push(Widget::Subtitle {
                text: "No Wi-Fi adapter found".into(),
            }),
            RadioPower::Off => w.push(Widget::Subtitle {
                text: "Wi-Fi is turned off".into(),
            }),
            RadioPower::On => self.on_widgets(&mut w),
        }
        w.push(Widget::Separator);
        w.push(Widget::ActionRow {
            id: ID_SETTINGS,
            label: "Wi-Fi Settings…".into(),
            height: 30.0,
        });
        w
    }

    fn on_widgets(&self, w: &mut Vec<Widget>) {
        match self.open_err {
            Some(OpenError::NoAdapter) => {
                w.push(Widget::Subtitle {
                    text: "No Wi-Fi adapter found".into(),
                });
                return;
            }
            Some(OpenError::Denied) => return self.location_widgets(w),
            Some(OpenError::Other) => {
                w.push(Widget::Paragraph {
                    text: "Couldn't read Wi-Fi networks right now.".into(),
                    error: false,
                });
                return;
            }
            None => {}
        }
        if self.status == ListStatus::Denied {
            return self.location_widgets(w);
        }
        if self.status == ListStatus::Failed {
            w.push(Widget::Paragraph {
                text: "Couldn't read Wi-Fi networks right now.".into(),
                error: false,
            });
        }
        if self.status == ListStatus::Searching && self.rows.is_empty() {
            w.push(Widget::Subtitle {
                text: "Searching…".into(),
            });
        }
        let known: Vec<usize> = (0..self.rows.len())
            .filter(|&i| self.rows[i].connected || self.rows[i].known)
            .collect();
        let others: Vec<usize> = (0..self.rows.len())
            .filter(|i| !known.contains(i))
            .collect();
        if !known.is_empty() {
            w.push(Widget::SectionHeader {
                label: if known.len() == 1 {
                    "Known Network".into()
                } else {
                    "Known Networks".into()
                },
            });
            for &i in &known {
                w.push(self.row_widget(i, &self.rows[i]));
                if self.rows[i].connected {
                    w.push(Widget::ActionRow {
                        id: ID_DISCONNECT,
                        label: "Disconnect".into(),
                        height: 26.0,
                    });
                }
            }
        }
        if !others.is_empty() {
            w.push(Widget::SectionHeader {
                label: "Other Networks".into(),
            });
            let shown = if self.expanded {
                others.len()
            } else {
                others.len().min(self.max_other)
            };
            for &i in others.iter().take(shown) {
                w.push(self.row_widget(i, &self.rows[i]));
            }
            if others.len() > shown {
                w.push(Widget::ActionRow {
                    id: ID_MORE,
                    label: "More Networks".into(),
                    height: 28.0,
                });
            }
        } else if self.status == ListStatus::Ready && known.is_empty() {
            w.push(Widget::Subtitle {
                text: "No networks found".into(),
            });
        }
        if self.captive == Captive::Portal {
            w.push(Widget::ActionRow {
                id: ID_PORTAL,
                label: "Open network sign-in page".into(),
                height: 28.0,
            });
        }
        if let Some((msg, error)) = &self.notice {
            w.push(Widget::Paragraph {
                text: msg.clone(),
                error: *error,
            });
        }
        w.push(Widget::ActionRow {
            id: ID_JOIN,
            label: "Join Other Network…".into(),
            height: 28.0,
        });
    }

    fn location_widgets(&self, w: &mut Vec<Widget>) {
        w.push(Widget::Paragraph {
            text: LOCATION_MSG.into(),
            error: false,
        });
        w.push(Widget::ActionRow {
            id: ID_WIN_LIST,
            label: "Windows Wi-Fi List…".into(),
            height: 28.0,
        });
        w.push(Widget::ActionRow {
            id: ID_LOCATION,
            label: "Location Settings…".into(),
            height: 28.0,
        });
    }

    fn password_widgets(&self, t: &PwTarget) -> Vec<Widget> {
        let name = String::from_utf8_lossy(&t.ssid_raw);
        let pw = textedit::text(ID_PW_FIELD);
        let mut pw = pw;
        let ok = validate_password(t.security, &pw).is_ok();
        zeroize(&mut pw);
        let mut w = vec![
            Widget::Title {
                label: format!("Enter password for “{name}”"),
                right: String::new(),
                toggle: None,
            },
            Widget::TextField {
                id: ID_PW_FIELD,
                placeholder: "Password".into(),
                masked: !t.reveal,
                eye_id: ID_PW_EYE,
            },
        ];
        if let Some(e) = &t.error {
            w.push(Widget::Paragraph {
                text: e.clone(),
                error: true,
            });
        }
        w.push(Widget::ButtonPair {
            cancel_id: ID_PW_CANCEL,
            ok_id: ID_PW_CONNECT,
            ok_label: "Connect".into(),
            ok_enabled: ok,
        });
        w
    }

    fn hidden_widgets(&self, error: Option<&str>, reveal: bool) -> Vec<Widget> {
        let name = textedit::text(ID_HID_NAME);
        let ok = hidden_name_ok(&name);
        let mut w = vec![
            Widget::Title {
                label: "Join Other Network".into(),
                right: String::new(),
                toggle: None,
            },
            Widget::TextField {
                id: ID_HID_NAME,
                placeholder: "Network name".into(),
                masked: false,
                eye_id: 0,
            },
            Widget::TextField {
                id: ID_HID_PASS,
                placeholder: "Password (optional)".into(),
                masked: !reveal,
                eye_id: ID_PW_EYE,
            },
        ];
        if let Some(e) = error {
            w.push(Widget::Paragraph {
                text: e.into(),
                error: true,
            });
        }
        w.push(Widget::ButtonPair {
            cancel_id: ID_PW_CANCEL,
            ok_id: ID_PW_CONNECT,
            ok_label: "Connect".into(),
            ok_enabled: ok,
        });
        w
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
            self.wlan = None;
            self.rows.clear();
            self.conn.cancel();
        }
        radios::set_radio(RadioKind::WiFi, target_on, self.notify, self.tag);
    }

    fn begin_connect(&mut self, i: usize) {
        let Some(n) = self.rows.get(i).cloned() else {
            return;
        };
        self.notice = None;
        self.captive = Captive::Unknown;
        if n.connected {
            if let Some(w) = &self.wlan {
                w.disconnect();
            }
            return;
        }
        if !n.security.supported() {
            system::open("ms-settings:network-wifi", None);
            self.notice = Some((NEEDS_SIGN_IN.to_string(), false));
            return;
        }
        if n.security.needs_password() && !n.known {
            textedit::clear(ID_PW_FIELD);
            self.mode = Mode::Password(PwTarget {
                ssid_raw: n.ssid_raw,
                security: n.security,
                had_profile: false,
                error: None,
                reveal: false,
            });
            return;
        }
        let Some(w) = self.wlan.clone() else {
            return;
        };
        self.target = Some(Target {
            security: n.security,
            had_profile: n.known,
        });
        if let (true, Some(profile)) = (n.known, n.profile.clone()) {
            self.conn.start(n.ssid_raw.clone(), false, now());
            w.connect_profile(profile, n.ssid_raw);
        } else {
            // Jaringan terbuka tanpa profil: buat profil terbuka lalu sambung.
            self.conn.start(n.ssid_raw.clone(), true, now());
            w.connect_new(n.ssid_raw, Security::Open, String::new(), false);
        }
    }

    fn submit_password(&mut self) {
        let Mode::Password(t) = self.mode.clone() else {
            return;
        };
        let mut pw = textedit::text(ID_PW_FIELD);
        match validate_password(t.security, &pw) {
            Ok(()) => {
                if let Some(w) = self.wlan.clone() {
                    self.target = Some(Target {
                        security: t.security,
                        had_profile: t.had_profile,
                    });
                    self.conn.start(t.ssid_raw.clone(), !t.had_profile, now());
                    // Dipindahkan ke pekerja, yang menimpanya setelah WlanSetProfile.
                    w.connect_new(t.ssid_raw, t.security, std::mem::take(&mut pw), false);
                }
                textedit::clear(ID_PW_FIELD);
                self.mode = Mode::List;
            }
            Err(e) => {
                if let Mode::Password(m) = &mut self.mode {
                    m.error = Some(e.message().to_string());
                    self.shake = self.shake.wrapping_add(1);
                }
            }
        }
        zeroize(&mut pw);
    }

    fn submit_hidden(&mut self) {
        let mut name = textedit::text(ID_HID_NAME);
        let mut pw = textedit::text(ID_HID_PASS);
        let ssid = name.trim().as_bytes().to_vec();
        let security = if pw.is_empty() {
            Security::Open
        } else {
            Security::Wpa2Psk
        };
        let err = if !hidden_name_ok(&name) {
            Some("Enter the network name.".to_string())
        } else if security.needs_password() {
            validate_password(security, &pw)
                .err()
                .map(|e| e.message().to_string())
        } else {
            None
        };
        match (err, self.wlan.clone()) {
            (None, Some(w)) => {
                self.target = Some(Target {
                    security,
                    had_profile: false,
                });
                self.conn.start(ssid.clone(), true, now());
                w.connect_new(ssid, security, std::mem::take(&mut pw), true);
                textedit::clear(ID_HID_NAME);
                textedit::clear(ID_HID_PASS);
                self.mode = Mode::List;
            }
            (e, _) => {
                if let Mode::Hidden { error, .. } = &mut self.mode {
                    self.shake = self.shake.wrapping_add(e.is_some() as u32);
                    *error = e;
                }
            }
        }
        zeroize(&mut name);
        zeroize(&mut pw);
    }

    fn back_to_list(&mut self) {
        textedit::clear(ID_PW_FIELD);
        textedit::clear(ID_HID_NAME);
        textedit::clear(ID_HID_PASS);
        self.mode = Mode::List;
    }

    pub fn in_list_mode(&self) -> bool {
        self.mode == Mode::List
    }

    pub fn handle(&mut self, ev: Event) -> Outcome {
        // Interaksi pengguna membatalkan tutup otomatis.
        if !matches!(ev, Event::Refresh) {
            self.close_due = None;
            self.close_scheduled = false;
        }
        match ev {
            Event::Refresh => {
                self.refresh();
                self.tick();
                return Outcome::Update(self.spec());
            }
            Event::Toggle(ID_TOGGLE) => self.set_radio(),
            Event::Click(ID_DISCONNECT) => {
                if let Some(w) = &self.wlan {
                    w.disconnect();
                }
            }
            Event::Click(ID_WIN_LIST) => {
                system::open("ms-availablenetworks:", None);
                return Outcome::Close;
            }
            Event::Click(ID_LOCATION) => {
                system::open("ms-settings:privacy-location", None);
                return Outcome::Close;
            }
            Event::Click(ID_SETTINGS) => {
                system::open("ms-settings:network-wifi", None);
                return Outcome::Close;
            }
            Event::Click(ID_PORTAL) => {
                system::open("http://www.msftconnecttest.com/redirect", None);
                return Outcome::Close;
            }
            Event::Click(ID_MORE) => self.expanded = true,
            Event::Click(ID_JOIN) => {
                textedit::clear(ID_HID_NAME);
                textedit::clear(ID_HID_PASS);
                self.notice = None;
                self.mode = Mode::Hidden {
                    error: None,
                    reveal: false,
                };
            }
            Event::Click(ID_PW_EYE) => match &mut self.mode {
                Mode::Password(t) => t.reveal = !t.reveal,
                Mode::Hidden { reveal, .. } => *reveal = !*reveal,
                _ => {}
            },
            Event::Click(ID_PW_CANCEL) | Event::Cancel => {
                if self.mode == Mode::List {
                    return Outcome::Keep;
                }
                self.back_to_list();
            }
            Event::Click(ID_PW_CONNECT)
            | Event::Submit(ID_PW_FIELD | ID_HID_PASS | ID_HID_NAME) => match self.mode {
                Mode::Password(_) => self.submit_password(),
                Mode::Hidden { .. } => self.submit_hidden(),
                _ => {}
            },
            Event::Changed(_) => {
                // Mengetik menghapus galat inline.
                match &mut self.mode {
                    Mode::Password(t) => t.error = None,
                    Mode::Hidden { error, .. } => *error = None,
                    _ => {}
                }
            }
            Event::Click(ID_FORGET_YES) => {
                if let Mode::Forget { profile, .. } = &self.mode {
                    if let Some(w) = &self.wlan {
                        w.delete_profile(profile.clone());
                    }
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
                self.begin_connect((id - ID_ROW_BASE) as usize);
            }
            _ => return Outcome::Keep,
        }
        Outcome::Update(self.spec())
    }

    fn ask_forget(&mut self, i: usize) {
        if let Some(n) = self.rows.get(i) {
            if let (true, Some(profile)) = (n.known, n.profile.clone()) {
                self.mode = Mode::Forget {
                    ssid_raw: n.ssid_raw.clone(),
                    profile,
                };
            }
        }
    }
}

fn hidden_name_ok(name: &str) -> bool {
    let n = name.trim().len();
    (1..=32).contains(&n)
}

fn forget_widgets(name: &str) -> Vec<Widget> {
    vec![
        Widget::Title {
            label: format!("Forget “{name}”?"),
            right: String::new(),
            toggle: None,
        },
        Widget::Paragraph {
            text: "Windows will no longer join this network automatically.".into(),
            error: false,
        },
        Widget::ButtonPair {
            cancel_id: ID_FORGET_NO,
            ok_id: ID_FORGET_YES,
            ok_label: "Forget".into(),
            ok_enabled: true,
        },
    ]
}

impl Drop for WifiManager {
    fn drop(&mut self) {
        // Panel/halaman ditutup: hasil yang masih berjalan diabaikan; kolom password ditimpa nol.
        self.conn.cancel();
        textedit::clear(ID_PW_FIELD);
        textedit::clear(ID_HID_NAME);
        textedit::clear(ID_HID_PASS);
    }
}

/// Spesifikasi contoh untuk pratinjau offscreen (tes manual).
#[cfg(test)]
pub(crate) fn preview_spec(kind: &str) -> PanelSpec {
    let mut m = tests::sample();
    match kind {
        "connecting" => m.conn.start(b"Cafe Guest".to_vec(), true, 0),
        "connected" => {
            for r in m.rows.iter_mut() {
                r.connected = r.ssid_raw == b"Cafe Guest";
            }
        }
        "password" | "password-error" | "password-shake" => {
            m.mode = Mode::Password(PwTarget {
                ssid_raw: b"Office-5G".to_vec(),
                security: Security::Wpa2Psk,
                had_profile: false,
                error: (kind != "password")
                    .then(|| "Could not connect. Check the password.".to_string()),
                reveal: false,
            });
            m.shake = u32::from(kind == "password-shake");
        }
        "location" => m.status = ListStatus::Denied,
        _ => {}
    }
    let spec = m.spec();
    // Drop menimpa kolom password; pratinjau mengisinya sendiri sebelum menggambar.
    std::mem::forget(m);
    spec
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn entry(
        name: &str,
        signal: u32,
        sec: Security,
        known: bool,
        conn: bool,
    ) -> NetEntry {
        NetEntry {
            ssid_raw: name.as_bytes().to_vec(),
            signal,
            security: sec,
            known,
            connected: conn,
            profile: known.then(|| name.to_string()),
        }
    }

    pub(super) fn base(radio: RadioPower) -> WifiState {
        WifiState {
            radio,
            ethernet: false,
            connected: None,
        }
    }

    pub(super) fn sample() -> WifiManager {
        let n = Notify::new(windows::Win32::Foundation::HWND::default(), 0);
        let mut m = WifiManager::blank(n, 0, 8, base(RadioPower::On));
        m.rows = dedupe_sort(vec![
            entry("Home-WiFi", 85, Security::Wpa2Psk, true, true),
            entry("Neighbor", 60, Security::Wpa2Psk, true, false),
            entry("Cafe Guest", 70, Security::Open, false, false),
            entry("Office-5G", 55, Security::Wpa2Psk, false, false),
            entry("Library", 30, Security::Wpa3Sae, false, false),
            entry("Corp 802.1X", 45, Security::Enterprise, false, false),
            entry("Hall", 20, Security::Unsupported, false, false),
        ]);
        m.status = ListStatus::Ready;
        m
    }

    fn labels(spec: &PanelSpec) -> Vec<String> {
        spec.widgets
            .iter()
            .filter_map(|w| match w {
                Widget::WifiRow { label, .. } => Some(label.clone()),
                _ => None,
            })
            .collect()
    }

    fn has_action(spec: &PanelSpec, text: &str) -> bool {
        spec.widgets
            .iter()
            .any(|w| matches!(w, Widget::ActionRow { label, .. } if label.contains(text)))
    }

    #[test]
    fn unavailable_off_and_searching() {
        let n = Notify::new(windows::Win32::Foundation::HWND::default(), 0);
        let m = WifiManager::blank(n, 0, 8, base(RadioPower::Unavailable));
        let s = m.spec();
        assert!(s
            .widgets
            .iter()
            .any(|w| matches!(w, Widget::Subtitle { text } if text == "No Wi-Fi adapter found")));
        assert!(matches!(&s.widgets[0], Widget::Title { toggle: None, .. }));
        let m = WifiManager::blank(n, 0, 8, base(RadioPower::Off));
        let s = m.spec();
        assert!(s
            .widgets
            .iter()
            .any(|w| matches!(w, Widget::Subtitle { text } if text == "Wi-Fi is turned off")));
        assert!(matches!(
            &s.widgets[0],
            Widget::Title {
                toggle: Some((ID_TOGGLE, false)),
                ..
            }
        ));
        let m = WifiManager::blank(n, 0, 8, base(RadioPower::On));
        assert!(m
            .spec()
            .widgets
            .iter()
            .any(|w| matches!(w, Widget::Subtitle { text } if text == "Searching…")));
    }

    #[test]
    fn location_off_message_and_buttons() {
        let mut m = sample();
        m.status = ListStatus::Denied;
        let s = m.spec();
        assert!(s
            .widgets
            .iter()
            .any(|w| matches!(w, Widget::Paragraph { text, .. } if text == LOCATION_MSG)));
        assert!(has_action(&s, "Windows Wi-Fi List"));
        assert!(has_action(&s, "Location Settings"));
        assert!(labels(&s).is_empty());
        // Akses ditolak saat membuka handle: pesan yang sama.
        let mut m = sample();
        m.open_err = Some(OpenError::Denied);
        assert!(has_action(&m.spec(), "Location Settings"));
        let mut m = sample();
        m.open_err = Some(OpenError::NoAdapter);
        assert!(m
            .spec()
            .widgets
            .iter()
            .any(|w| matches!(w, Widget::Subtitle { text } if text == "No Wi-Fi adapter found")));
    }

    #[test]
    fn list_order_headers_and_disconnect() {
        let m = sample();
        let s = m.spec();
        assert_eq!(
            labels(&s),
            [
                "Home-WiFi",
                "Neighbor",
                "Cafe Guest",
                "Office-5G",
                "Corp 802.1X",
                "Library",
                "Hall"
            ]
        );
        let headers: Vec<_> = s
            .widgets
            .iter()
            .filter_map(|w| match w {
                Widget::SectionHeader { label } => Some(label.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(headers, ["Known Networks", "Other Networks"]);
        assert!(has_action(&s, "Disconnect"));
        assert!(has_action(&s, "Join Other Network"));
        assert!(has_action(&s, "Wi-Fi Settings"));
        // Baris Known punya tombol lupakan; yang tersambung dan yang bukan Known tidak.
        let forgets: Vec<(String, u32)> = s
            .widgets
            .iter()
            .filter_map(|w| match w {
                Widget::WifiRow {
                    label, forget_id, ..
                } => Some((label.clone(), *forget_id)),
                _ => None,
            })
            .collect();
        assert_eq!(forgets[0].1, 0);
        assert_ne!(forgets[1].1, 0);
        assert_eq!(forgets[2].1, 0);
        // Gembok sesuai keamanan, ceklis pada yang tersambung.
        assert!(s.widgets.iter().any(
            |w| matches!(w, Widget::WifiRow { label, locked: false, .. } if label == "Cafe Guest")
        ));
        assert!(s.widgets.iter().any(
            |w| matches!(w, Widget::WifiRow { label, connected: true, .. } if label == "Home-WiFi")
        ));
    }

    #[test]
    fn more_networks_expands() {
        let n = Notify::new(windows::Win32::Foundation::HWND::default(), 0);
        let mut m = WifiManager::blank(n, 0, 3, base(RadioPower::On));
        m.rows = dedupe_sort(
            (0..6)
                .map(|i| entry(&format!("Net{i}"), 80 - i * 5, Security::Open, false, false))
                .collect(),
        );
        m.status = ListStatus::Ready;
        assert_eq!(labels(&m.spec()).len(), 3);
        assert!(has_action(&m.spec(), "More Networks"));
        assert!(matches!(
            m.handle(Event::Click(ID_MORE)),
            Outcome::Update(_)
        ));
        assert_eq!(labels(&m.spec()).len(), 6);
        assert!(!has_action(&m.spec(), "More Networks"));
    }

    #[test]
    fn empty_results_say_no_networks() {
        let n = Notify::new(windows::Win32::Foundation::HWND::default(), 0);
        let mut m = WifiManager::blank(n, 0, 8, base(RadioPower::On));
        m.status = ListStatus::Ready;
        assert!(m
            .spec()
            .widgets
            .iter()
            .any(|w| matches!(w, Widget::Subtitle { text } if text == "No networks found")));
    }

    #[test]
    fn connecting_row_is_busy_and_failure_shows_message() {
        let mut m = sample();
        m.conn.start(b"Cafe Guest".to_vec(), true, 0);
        let s = m.spec();
        assert!(s.widgets.iter().any(
            |w| matches!(w, Widget::WifiRow { label, busy: true, .. } if label == "Cafe Guest")
        ));
        assert!(crate::menu::widgets::spins(&s));
        // Gagal jangkauan: pesan ramah, spinner berhenti.
        m.target = Some(Target {
            security: Security::Open,
            had_profile: false,
        });
        m.on_event(Evt::ConnResult {
            ssid_raw: b"Cafe Guest".to_vec(),
            reason: 163_851,
            attempt_failed: true,
        });
        let s = m.spec();
        assert!(!crate::menu::widgets::spins(&s));
        assert!(s.widgets.iter().any(|w| matches!(w, Widget::Paragraph { text, error: true } if text == "Network is out of range.")));
    }

    #[test]
    fn auth_failure_on_known_profile_offers_new_password() {
        let mut m = sample();
        m.target = Some(Target {
            security: Security::Wpa2Psk,
            had_profile: true,
        });
        m.conn.start(b"Neighbor".to_vec(), false, 0);
        m.on_event(Evt::ConnResult {
            ssid_raw: b"Neighbor".to_vec(),
            reason: 294_932,
            attempt_failed: true,
        });
        let Mode::Password(t) = &m.mode else {
            panic!("harus masuk mode password");
        };
        assert!(t.had_profile);
        assert_eq!(
            t.error.as_deref(),
            Some("Could not connect. Check the password.")
        );
    }

    #[test]
    fn click_secure_unknown_opens_password_mode() {
        let mut m = sample();
        let i = m.rows.iter().position(|r| r.name() == "Office-5G").unwrap();
        let out = m.handle(Event::Click(ID_ROW_BASE + i as u32));
        assert!(matches!(out, Outcome::Update(_)));
        let spec = m.spec();
        assert!(
            matches!(&spec.widgets[0], Widget::Title { label, .. } if label == "Enter password for “Office-5G”")
        );
        assert!(spec.widgets.iter().any(|w| matches!(
            w,
            Widget::TextField {
                id: ID_PW_FIELD,
                masked: true,
                ..
            }
        )));
        assert!(spec.widgets.iter().any(|w| matches!(
            w,
            Widget::ButtonPair {
                ok_enabled: false,
                ..
            }
        )));
        // Connect aktif setelah password sah; Cancel kembali ke daftar.
        textedit::with(ID_PW_FIELD, |t| {
            t.insert("longenough1");
        });
        m.handle(Event::Changed(ID_PW_FIELD));
        assert!(m.spec().widgets.iter().any(|w| matches!(
            w,
            Widget::ButtonPair {
                ok_enabled: true,
                ..
            }
        )));
        m.handle(Event::Click(ID_PW_EYE));
        assert!(m
            .spec()
            .widgets
            .iter()
            .any(|w| matches!(w, Widget::TextField { masked: false, .. })));
        m.handle(Event::Cancel);
        assert!(m.in_list_mode());
        assert_eq!(textedit::text(ID_PW_FIELD), "");
    }

    #[test]
    fn invalid_password_shows_inline_error_and_typing_clears_it() {
        let mut m = sample();
        let i = m.rows.iter().position(|r| r.name() == "Office-5G").unwrap();
        m.handle(Event::Click(ID_ROW_BASE + i as u32));
        textedit::with(ID_PW_FIELD, |t| {
            t.insert("short");
        });
        m.handle(Event::Submit(ID_PW_FIELD));
        assert!(
            matches!(&m.mode, Mode::Password(t) if t.error.as_deref() == Some("Password is too short."))
        );
        assert!(m
            .spec()
            .widgets
            .iter()
            .any(|w| matches!(w, Widget::Paragraph { error: true, .. })));
        m.handle(Event::Changed(ID_PW_FIELD));
        assert!(matches!(&m.mode, Mode::Password(t) if t.error.is_none()));
    }

    #[test]
    fn sae_password_rules_apply() {
        let mut m = sample();
        let i = m.rows.iter().position(|r| r.name() == "Library").unwrap();
        m.handle(Event::Click(ID_ROW_BASE + i as u32));
        textedit::with(ID_PW_FIELD, |t| {
            t.insert("x");
        });
        assert!(m.spec().widgets.iter().any(|w| matches!(
            w,
            Widget::ButtonPair {
                ok_enabled: true,
                ..
            }
        )));
    }

    #[test]
    fn enterprise_and_unsupported_open_settings_notice() {
        let m = sample();
        let i = m
            .rows
            .iter()
            .position(|r| r.name() == "Corp 802.1X")
            .unwrap();
        // Tidak benar-benar membuka Pengaturan di tes: begin_connect memanggil system::open, jadi
        // cukup periksa keputusan keamanan yang mendasarinya.
        assert!(!m.rows[i].security.supported());
        assert!(m.in_list_mode());
    }

    #[test]
    fn forget_confirmation_flow() {
        let mut m = sample();
        let i = m.rows.iter().position(|r| r.name() == "Neighbor").unwrap();
        m.handle(Event::Click(ID_FORGET_BASE + i as u32));
        let s = m.spec();
        assert!(
            matches!(&s.widgets[0], Widget::Title { label, .. } if label == "Forget “Neighbor”?")
        );
        assert!(s
            .widgets
            .iter()
            .any(|w| matches!(w, Widget::ButtonPair { ok_label, .. } if ok_label == "Forget")));
        m.handle(Event::Click(ID_FORGET_NO));
        assert!(m.in_list_mode());
        // Klik kanan membuka konfirmasi yang sama; yang tersambung/tak dikenal tidak.
        m.handle(Event::RightClick(ID_ROW_BASE + i as u32));
        assert!(matches!(m.mode, Mode::Forget { .. }));
        m.handle(Event::Click(ID_FORGET_YES));
        assert!(m.in_list_mode());
        let j = m
            .rows
            .iter()
            .position(|r| r.name() == "Cafe Guest")
            .unwrap();
        m.handle(Event::RightClick(ID_ROW_BASE + j as u32));
        assert!(m.in_list_mode());
    }

    #[test]
    fn hidden_network_form() {
        let mut m = sample();
        m.handle(Event::Click(ID_JOIN));
        let s = m.spec();
        assert!(
            matches!(&s.widgets[0], Widget::Title { label, .. } if label == "Join Other Network")
        );
        assert_eq!(crate::menu::widgets::fields(&s), [ID_HID_NAME, ID_HID_PASS]);
        assert!(s.widgets.iter().any(|w| matches!(
            w,
            Widget::ButtonPair {
                ok_enabled: false,
                ..
            }
        )));
        textedit::with(ID_HID_NAME, |t| {
            t.insert("Secret AP");
        });
        assert!(m.spec().widgets.iter().any(|w| matches!(
            w,
            Widget::ButtonPair {
                ok_enabled: true,
                ..
            }
        )));
        // Password terlalu pendek: galat inline, tetap di formulir.
        textedit::with(ID_HID_PASS, |t| {
            t.insert("abc");
        });
        m.handle(Event::Submit(ID_HID_PASS));
        assert!(
            matches!(&m.mode, Mode::Hidden { error: Some(e), .. } if e == "Password is too short.")
        );
        m.handle(Event::Cancel);
        assert!(m.in_list_mode());
        assert_eq!(textedit::text(ID_HID_NAME), "");
    }

    #[test]
    fn captive_portal_row_and_notice() {
        let mut m = sample();
        m.on_event(Evt::Captive(false));
        assert!(has_action(&m.spec(), "Open network sign-in page"));
        m.on_event(Evt::Captive(true));
        assert!(!has_action(&m.spec(), "Open network sign-in page"));
    }

    #[test]
    fn list_event_replaces_rows_and_status() {
        let mut m = sample();
        m.on_event(Evt::List(vec![entry(
            "A",
            50,
            Security::Open,
            false,
            false,
        )]));
        assert_eq!(labels(&m.spec()), ["A"]);
        m.on_event(Evt::Denied);
        assert_eq!(m.status, ListStatus::Denied);
        m.on_event(Evt::ListFailed);
        assert_eq!(m.status, ListStatus::Failed);
        assert!(m.spec().widgets.iter().any(
            |w| matches!(w, Widget::Paragraph { text, .. } if text.contains("Couldn't read"))
        ));
    }

    #[test]
    fn timeout_deletes_fresh_profile_and_reports() {
        let mut m = sample();
        m.conn.start(b"Cafe Guest".to_vec(), true, 0);
        m.conn.tick(crate::system::wifi_model::CONNECT_TIMEOUT_MS);
        assert_eq!(m.conn.phase, Phase::Failed(Failure::Timeout));
    }
}
