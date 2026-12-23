//! Model Bluetooth murni (tanpa Windows): perangkat, penyatuan duplikat klasik+LE, urutan, ikon
//! menurut Class of Device, mesin keadaan sambung/putus dan pairing, validasi PIN. Diuji tanpa desktop.
//! Nama, alamat, dan PIN tidak pernah dicatat.

pub const UNKNOWN: &str = "Unknown Device";

/// Satu perangkat (klasik atau LE). `key` dipakai menyatukan entri klasik dan LE perangkat yang sama.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dev {
    /// Id DeviceInformation utama (untuk sambung/pairing/lupakan).
    pub id: String,
    /// Kunci penyatuan: alamat Bluetooth bila ada, selain itu id.
    pub key: String,
    pub name: String,
    pub paired: bool,
    pub connected: bool,
    /// Entri LE (sambung lewat GATT); klasik bila false.
    pub le: bool,
    pub icon: &'static str,
    pub battery: Option<u8>,
    pub signal: Option<i32>,
    /// Alamat 48-bit bila diketahui.
    pub address: Option<u64>,
}

impl Dev {
    pub fn display_name(&self) -> &str {
        let n = self.name.trim();
        if n.is_empty() {
            UNKNOWN
        } else {
            n
        }
    }

    pub fn named(&self) -> bool {
        !self.name.trim().is_empty()
    }
}

/// Alamat "AA:BB:CC:DD:EE:FF" atau "AABBCCDDEEFF" -> u64.
pub fn parse_address(s: &str) -> Option<u64> {
    let hex: String = s.chars().filter(|c| *c != ':' && *c != '-').collect();
    if hex.len() != 12 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u64::from_str_radix(&hex, 16).ok()
}

/// Ikon Segoe Fluent dari Major Device Class (nilai 0..=31).
pub fn icon_for_major(major: u32) -> &'static str {
    match major {
        1 => "\u{E7F8}", // Computer
        2 => "\u{E8EA}", // Phone
        4 => "\u{E7F6}", // Audio / Video
        5 => "\u{E962}", // Peripheral (mouse, keyboard)
        6 => "\u{E749}", // Imaging (printer)
        7 => "\u{E706}", // Wearable
        _ => "\u{E702}", // Generic Bluetooth
    }
}

/// Satukan entri dengan `key` sama: tersambung/terpasang di-OR, nama yang ada menang, sinyal terkuat,
/// baterai yang ada menang; id klasik (non-LE) menjadi id utama.
pub fn merge(list: Vec<Dev>) -> Vec<Dev> {
    let mut out: Vec<Dev> = Vec::new();
    for d in list {
        if let Some(x) = out.iter_mut().find(|x| x.key == d.key) {
            x.connected |= d.connected;
            x.paired |= d.paired;
            if !x.named() && d.named() {
                x.name = d.name.clone();
            }
            x.signal = match (x.signal, d.signal) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            };
            x.battery = x.battery.or(d.battery);
            x.address = x.address.or(d.address);
            if x.le && !d.le {
                x.id = d.id.clone();
                x.le = false;
            }
            if x.icon == icon_for_major(0) {
                x.icon = d.icon;
            }
        } else {
            out.push(d);
        }
    }
    out
}

/// Urut: tersambung, terpasang, bernama sebelum tak bernama, sinyal kuat, nama.
pub fn sort(list: &mut [Dev]) {
    list.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then(b.paired.cmp(&a.paired))
            .then(b.named().cmp(&a.named()))
            .then(
                b.signal
                    .unwrap_or(i32::MIN)
                    .cmp(&a.signal.unwrap_or(i32::MIN)),
            )
            .then_with(|| a.display_name().cmp(b.display_name()))
    });
}

/// Gabung + urut.
pub fn normalize(list: Vec<Dev>) -> Vec<Dev> {
    let mut v = merge(list);
    sort(&mut v);
    v
}

/// "Connected" / "Not Connected" dengan persen baterai bila ada.
pub fn status_text(d: &Dev) -> String {
    let base = if d.connected {
        "Connected"
    } else {
        "Not Connected"
    };
    match d.battery {
        Some(b) => format!("{base} · {}%", b.min(100)),
        None => base.to_string(),
    }
}

// ---------------------------------------------------------------------------------------------
// Sambung / putus

pub const LINK_TIMEOUT_MS: u64 = 15_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkPhase {
    Idle,
    Connecting,
    Done,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub phase: LinkPhase,
    pub id: String,
    /// true = menyambung, false = memutus.
    pub connect: bool,
    pub started: u64,
}

impl Default for Link {
    fn default() -> Self {
        Self {
            phase: LinkPhase::Idle,
            id: String::new(),
            connect: true,
            started: 0,
        }
    }
}

impl Link {
    pub fn start(&mut self, id: String, connect: bool, now: u64) {
        *self = Link {
            phase: LinkPhase::Connecting,
            id,
            connect,
            started: now,
        };
    }

    pub fn busy(&self) -> bool {
        self.phase == LinkPhase::Connecting
    }

    /// Hasil pekerja; hasil untuk perangkat lain atau yang sudah selesai diabaikan.
    pub fn on_result(&mut self, id: &str, ok: bool) {
        if self.busy() && self.id == id {
            self.phase = if ok {
                LinkPhase::Done
            } else {
                LinkPhase::Failed
            };
        }
    }

    pub fn tick(&mut self, now: u64) {
        if self.busy() && now.saturating_sub(self.started) >= LINK_TIMEOUT_MS {
            self.phase = LinkPhase::Failed;
        }
    }

    pub fn cancel(&mut self) {
        if self.busy() {
            self.phase = LinkPhase::Idle;
        }
    }

    /// Pesan galat bila gagal.
    pub fn message(&self) -> Option<&'static str> {
        (self.phase == LinkPhase::Failed).then_some(if self.connect {
            "Couldn't connect. Make sure the device is on and nearby."
        } else {
            "Couldn't disconnect."
        })
    }
}

// ---------------------------------------------------------------------------------------------
// Pairing

pub const PAIR_TIMEOUT_MS: u64 = 30_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairKind {
    ConfirmOnly,
    ConfirmPinMatch,
    DisplayPin,
    ProvidePin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairFail {
    Failed,
    Cancelled,
    Timeout,
}

impl PairFail {
    pub fn message(self) -> &'static str {
        match self {
            PairFail::Failed => "Pairing failed.",
            PairFail::Cancelled => "Pairing was cancelled.",
            PairFail::Timeout => "Pairing timed out.",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PairPhase {
    Idle,
    /// Menunggu perangkat/Windows mengirim permintaan.
    Starting,
    /// Upacara menunggu pengguna. `pin` = kode untuk dicocokkan/ditampilkan (kosong bila tidak ada).
    Prompt {
        kind: PairKind,
        pin: String,
    },
    /// Pengguna menerima; menunggu hasil.
    Working,
    Done,
    Failed(PairFail),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pairing {
    pub phase: PairPhase,
    pub id: String,
    pub since: u64,
}

impl Default for Pairing {
    fn default() -> Self {
        Self {
            phase: PairPhase::Idle,
            id: String::new(),
            since: 0,
        }
    }
}

impl Pairing {
    pub fn begin(&mut self, id: String, now: u64) {
        *self = Pairing {
            phase: PairPhase::Starting,
            id,
            since: now,
        };
    }

    /// Sedang berjalan (belum selesai/gagal)?
    pub fn active(&self) -> bool {
        matches!(
            self.phase,
            PairPhase::Starting | PairPhase::Prompt { .. } | PairPhase::Working
        )
    }

    pub fn on_request(&mut self, kind: PairKind, pin: String, now: u64) {
        if self.active() {
            self.phase = PairPhase::Prompt { kind, pin };
            self.since = now;
        }
    }

    /// Tombol "Pair" ditekan. true bila ada yang harus diterima di sisi Windows (tidak untuk DisplayPin).
    /// Untuk ProvidePin PIN sudah divalidasi pemanggil.
    pub fn accept(&mut self, now: u64) -> bool {
        match &self.phase {
            PairPhase::Prompt { kind, .. } if *kind != PairKind::DisplayPin => {
                self.phase = PairPhase::Working;
                self.since = now;
                true
            }
            _ => false,
        }
    }

    /// Batal oleh pengguna (atau panel ditutup).
    pub fn cancel(&mut self) {
        if self.active() {
            self.phase = PairPhase::Failed(PairFail::Cancelled);
        }
    }

    /// Hasil akhir dari pekerja.
    pub fn on_result(&mut self, r: Result<(), PairFail>) {
        if self.active() {
            self.phase = match r {
                Ok(()) => PairPhase::Done,
                Err(f) => PairPhase::Failed(f),
            };
        }
    }

    pub fn tick(&mut self, now: u64) {
        if self.active() && now.saturating_sub(self.since) >= PAIR_TIMEOUT_MS {
            self.phase = PairPhase::Failed(PairFail::Timeout);
        }
    }
}

/// DevicePairingResultStatus -> hasil.
pub fn pair_result(status: i32) -> Result<(), PairFail> {
    match status {
        0 | 3 => Ok(()),
        14 | 17 => Err(PairFail::Cancelled),
        7 => Err(PairFail::Timeout),
        _ => Err(PairFail::Failed),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinError {
    Empty,
    NotDigits,
    TooLong,
}

/// PIN angka 1..=16 digit.
pub fn validate_pin(pin: &str) -> Result<(), PinError> {
    if pin.is_empty() {
        Err(PinError::Empty)
    } else if !pin.chars().all(|c| c.is_ascii_digit()) {
        Err(PinError::NotDigits)
    } else if pin.len() > 16 {
        Err(PinError::TooLong)
    } else {
        Ok(())
    }
}

/// Kode 6 digit dipisah spasi untuk tampilan besar ("123 456").
pub fn format_code(pin: &str) -> String {
    if pin.len() == 6 {
        format!("{} {}", &pin[..3], &pin[3..])
    } else {
        pin.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(id: &str, key: &str, name: &str, paired: bool, conn: bool, le: bool) -> Dev {
        Dev {
            id: id.into(),
            key: key.into(),
            name: name.into(),
            paired,
            connected: conn,
            le,
            icon: icon_for_major(0),
            battery: None,
            signal: None,
            address: None,
        }
    }

    #[test]
    fn address_parsing() {
        assert_eq!(parse_address("aa:bb:cc:dd:ee:ff"), Some(0xAABBCCDDEEFF));
        assert_eq!(parse_address("AABBCCDDEEFF"), Some(0xAABBCCDDEEFF));
        assert_eq!(parse_address("aa:bb:cc"), None);
        assert_eq!(parse_address("zz:bb:cc:dd:ee:ff"), None);
    }

    #[test]
    fn class_icons() {
        assert_eq!(icon_for_major(4), "\u{E7F6}");
        assert_eq!(icon_for_major(2), "\u{E8EA}");
        assert_eq!(icon_for_major(5), "\u{E962}");
        assert_eq!(icon_for_major(1), "\u{E7F8}");
        assert_eq!(icon_for_major(99), "\u{E702}");
        // Konsisten dengan pemetaan lama berbasis Class of Device.
        assert_eq!(icon_for_major(4), crate::system::radios::bt_icon(4 << 8));
    }

    #[test]
    fn merge_classic_and_le() {
        let mut a = dev("le-id", "k1", "", true, false, true);
        a.signal = Some(-70);
        let mut b = dev("classic-id", "k1", "Headset", true, true, false);
        b.signal = Some(-50);
        b.battery = Some(80);
        b.icon = icon_for_major(4);
        let m = merge(vec![a, b, dev("x", "k2", "Mouse", true, false, true)]);
        assert_eq!(m.len(), 2);
        let h = &m[0];
        assert_eq!(h.id, "classic-id");
        assert!(!h.le && h.connected && h.paired);
        assert_eq!(h.name, "Headset");
        assert_eq!(h.signal, Some(-50));
        assert_eq!(h.battery, Some(80));
        assert_eq!(h.icon, "\u{E7F6}");
    }

    #[test]
    fn sort_order() {
        let mut near = dev("1", "1", "Beta", false, false, false);
        near.signal = Some(-40);
        let mut far = dev("2", "2", "Alpha", false, false, false);
        far.signal = Some(-80);
        let list = normalize(vec![
            dev("3", "3", "", false, false, false),
            far,
            near,
            dev("4", "4", "Zed", true, false, false),
            dev("5", "5", "Mid", true, true, false),
            dev("6", "6", "Amy", true, false, false),
        ]);
        let names: Vec<_> = list.iter().map(|d| d.display_name()).collect();
        assert_eq!(names, ["Mid", "Amy", "Zed", "Beta", "Alpha", UNKNOWN]);
    }

    #[test]
    fn status_texts() {
        let mut d = dev("1", "1", "X", true, true, false);
        assert_eq!(status_text(&d), "Connected");
        d.battery = Some(64);
        assert_eq!(status_text(&d), "Connected · 64%");
        d.connected = false;
        d.battery = Some(200);
        assert_eq!(status_text(&d), "Not Connected · 100%");
        assert_eq!(
            dev("1", "1", "  ", false, false, false).display_name(),
            UNKNOWN
        );
    }

    #[test]
    fn link_machine() {
        let mut l = Link::default();
        assert!(!l.busy());
        l.start("a".into(), true, 100);
        assert!(l.busy());
        l.on_result("other", true);
        assert!(l.busy());
        l.on_result("a", true);
        assert_eq!(l.phase, LinkPhase::Done);
        assert_eq!(l.message(), None);
        l.on_result("a", false);
        assert_eq!(l.phase, LinkPhase::Done);

        l.start("a".into(), true, 0);
        l.on_result("a", false);
        assert_eq!(
            l.message(),
            Some("Couldn't connect. Make sure the device is on and nearby.")
        );
        l.start("a".into(), false, 0);
        l.on_result("a", false);
        assert_eq!(l.message(), Some("Couldn't disconnect."));

        l.start("a".into(), true, 1000);
        l.tick(1000 + LINK_TIMEOUT_MS - 1);
        assert!(l.busy());
        l.tick(1000 + LINK_TIMEOUT_MS);
        assert_eq!(l.phase, LinkPhase::Failed);
        l.start("a".into(), true, 0);
        l.cancel();
        assert_eq!(l.phase, LinkPhase::Idle);
        l.on_result("a", true);
        assert_eq!(l.phase, LinkPhase::Idle);
    }

    #[test]
    fn pairing_confirm_only() {
        let mut p = Pairing::default();
        p.begin("d".into(), 0);
        assert!(p.active());
        p.on_request(PairKind::ConfirmOnly, String::new(), 10);
        assert!(matches!(
            p.phase,
            PairPhase::Prompt {
                kind: PairKind::ConfirmOnly,
                ..
            }
        ));
        assert!(p.accept(20));
        assert_eq!(p.phase, PairPhase::Working);
        p.on_result(Ok(()));
        assert_eq!(p.phase, PairPhase::Done);
        assert!(!p.active());
    }

    #[test]
    fn pairing_pin_match_and_display_and_provide() {
        let mut p = Pairing::default();
        p.begin("d".into(), 0);
        p.on_request(PairKind::ConfirmPinMatch, "123456".into(), 1);
        assert!(p.accept(2));
        p.on_result(Err(PairFail::Failed));
        assert_eq!(p.phase, PairPhase::Failed(PairFail::Failed));

        // DisplayPin: tidak ada yang diterima pengguna; hanya menunggu hasil.
        p.begin("d".into(), 0);
        p.on_request(PairKind::DisplayPin, "654321".into(), 1);
        assert!(!p.accept(2));
        assert!(matches!(
            p.phase,
            PairPhase::Prompt {
                kind: PairKind::DisplayPin,
                ..
            }
        ));
        p.on_result(Ok(()));
        assert_eq!(p.phase, PairPhase::Done);

        p.begin("d".into(), 0);
        p.on_request(PairKind::ProvidePin, String::new(), 1);
        assert!(p.accept(2));
        assert_eq!(p.phase, PairPhase::Working);
    }

    #[test]
    fn pairing_cancel_timeout_and_ignored_inputs() {
        let mut p = Pairing::default();
        // Tanpa begin: permintaan dan hasil diabaikan.
        p.on_request(PairKind::ConfirmOnly, String::new(), 0);
        p.on_result(Ok(()));
        assert_eq!(p.phase, PairPhase::Idle);
        p.cancel();
        assert_eq!(p.phase, PairPhase::Idle);

        p.begin("d".into(), 0);
        p.cancel();
        assert_eq!(p.phase, PairPhase::Failed(PairFail::Cancelled));
        // Hasil susulan setelah batal diabaikan.
        p.on_result(Ok(()));
        assert_eq!(p.phase, PairPhase::Failed(PairFail::Cancelled));

        p.begin("d".into(), 1000);
        p.tick(1000 + PAIR_TIMEOUT_MS - 1);
        assert!(p.active());
        // Permintaan baru mereset batas waktu.
        p.on_request(PairKind::ConfirmOnly, String::new(), 20_000);
        p.tick(20_000 + PAIR_TIMEOUT_MS - 1);
        assert!(p.active());
        p.tick(20_000 + PAIR_TIMEOUT_MS);
        assert_eq!(p.phase, PairPhase::Failed(PairFail::Timeout));
        assert_eq!(PairFail::Failed.message(), "Pairing failed.");
        assert_eq!(PairFail::Cancelled.message(), "Pairing was cancelled.");
    }

    #[test]
    fn pairing_status_mapping() {
        assert_eq!(pair_result(0), Ok(()));
        assert_eq!(pair_result(3), Ok(()));
        assert_eq!(pair_result(14), Err(PairFail::Cancelled));
        assert_eq!(pair_result(17), Err(PairFail::Cancelled));
        assert_eq!(pair_result(7), Err(PairFail::Timeout));
        assert_eq!(pair_result(19), Err(PairFail::Failed));
        assert_eq!(pair_result(9), Err(PairFail::Failed));
    }

    #[test]
    fn pin_validation_and_format() {
        assert_eq!(validate_pin(""), Err(PinError::Empty));
        assert_eq!(validate_pin("12a4"), Err(PinError::NotDigits));
        assert_eq!(validate_pin("0000"), Ok(()));
        assert_eq!(validate_pin(&"1".repeat(16)), Ok(()));
        assert_eq!(validate_pin(&"1".repeat(17)), Err(PinError::TooLong));
        assert_eq!(format_code("123456"), "123 456");
        assert_eq!(format_code("1234"), "1234");
    }
}
