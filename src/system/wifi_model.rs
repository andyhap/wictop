//! Pure Wi-Fi model (no Windows): network security, the list (dedupe + order), signal to bars, profile
//! XML builder, password validation, reason code mapping and the connection state machine.
//! All testable without a desktop. Passwords and SSIDs are never logged.

/// Security types the UI recognizes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Security {
    Open,
    /// WPA2-Personal (RSNA-PSK).
    Wpa2Psk,
    /// WPA3-Personal (SAE).
    Wpa3Sae,
    /// 802.1X (WPA/WPA2/WPA3-Enterprise): handed off to Windows Settings.
    Enterprise,
    /// WEP, legacy WPA-PSK, OWE, etc.: handed off to Windows Settings.
    Unsupported,
}

impl Security {
    /// Shows a lock.
    pub fn locked(self) -> bool {
        self != Security::Open
    }

    /// This app can connect to it itself (the profile is created here).
    pub fn supported(self) -> bool {
        matches!(self, Security::Open | Security::Wpa2Psk | Security::Wpa3Sae)
    }

    /// Needs a password.
    pub fn needs_password(self) -> bool {
        matches!(self, Security::Wpa2Psk | Security::Wpa3Sae)
    }
}

/// From the network's default DOT11_AUTH_ALGORITHM and DOT11_CIPHER_ALGORITHM values.
pub fn security_of(auth: i32, cipher: i32) -> Security {
    const WEP: [i32; 3] = [0x01, 0x05, 0x101];
    match auth {
        1 if cipher == 0 => Security::Open,
        1 if WEP.contains(&cipher) => Security::Unsupported,
        1 => Security::Unsupported,
        7 => Security::Wpa2Psk,
        9 => Security::Wpa3Sae,
        3 | 6 | 8 | 11 => Security::Enterprise,
        _ => Security::Unsupported,
    }
}

/// One network from WlanGetAvailableNetworkList (before merging by SSID).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetEntry {
    /// Raw SSID bytes (max 32).
    pub ssid_raw: Vec<u8>,
    pub signal: u32,
    pub security: Security,
    /// Has a saved profile.
    pub known: bool,
    pub connected: bool,
    /// Saved profile name (if any).
    pub profile: Option<String>,
}

impl NetEntry {
    /// Display name (UTF-8, invalid bytes replaced).
    pub fn name(&self) -> String {
        String::from_utf8_lossy(&self.ssid_raw).trim().to_string()
    }
}

/// Signal bars 1..=4 from quality 0..=100.
pub fn bars(signal: u32) -> u8 {
    match signal {
        0..=25 => 1,
        26..=50 => 2,
        51..=75 => 3,
        _ => 4,
    }
}

/// Preference when one SSID has several security entries: WPA2/WPA3 transition networks use
/// WPA2-PSK; SAE only when it is the sole one advertised.
fn security_rank(s: Security) -> u8 {
    match s {
        Security::Wpa2Psk => 5,
        Security::Wpa3Sae => 4,
        Security::Open => 3,
        Security::Enterprise => 2,
        Security::Unsupported => 1,
    }
}

/// Merges by SSID (strongest signal), drops empty SSIDs, then sorts: connected, known, others
/// by signal (then name).
pub fn dedupe_sort(list: Vec<NetEntry>) -> Vec<NetEntry> {
    let mut out: Vec<NetEntry> = Vec::new();
    for e in list {
        if e.ssid_raw.is_empty() || e.name().is_empty() {
            continue;
        }
        if let Some(x) = out.iter_mut().find(|x| x.ssid_raw == e.ssid_raw) {
            x.signal = x.signal.max(e.signal);
            if security_rank(e.security) > security_rank(x.security) {
                x.security = e.security;
            }
            x.connected |= e.connected;
            x.known |= e.known;
            if x.profile.is_none() {
                x.profile = e.profile;
            }
        } else {
            out.push(e);
        }
    }
    out.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then(b.known.cmp(&a.known))
            .then(b.signal.cmp(&a.signal))
            .then_with(|| a.name().cmp(&b.name()))
    });
    out
}

/// Number of "Other Networks" rows shown before "More Networks".
pub const MAX_VISIBLE_OTHER: usize = 8;

// Password

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PwError {
    Empty,
    TooShort,
    TooLong,
    BadChars,
}

impl PwError {
    pub fn message(self) -> &'static str {
        match self {
            PwError::Empty => "Enter a password.",
            PwError::TooShort => "Password is too short.",
            PwError::TooLong => "Password is too long.",
            PwError::BadChars => "Password has unsupported characters.",
        }
    }
}

/// WPA2: 8-63 printable ASCII characters, or exactly 64 hex digits. SAE: 1-128 characters.
pub fn validate_password(security: Security, pw: &str) -> Result<(), PwError> {
    if pw.is_empty() {
        return Err(PwError::Empty);
    }
    match security {
        Security::Wpa3Sae => {
            if pw.chars().count() > 128 {
                Err(PwError::TooLong)
            } else {
                Ok(())
            }
        }
        _ => {
            let n = pw.chars().count();
            if n == 64 {
                return if pw.chars().all(|c| c.is_ascii_hexdigit()) {
                    Ok(())
                } else {
                    Err(PwError::BadChars)
                };
            }
            if !pw.chars().all(|c| (' '..='~').contains(&c)) {
                return Err(PwError::BadChars);
            }
            if n < 8 {
                Err(PwError::TooShort)
            } else if n > 63 {
                Err(PwError::TooLong)
            } else {
                Ok(())
            }
        }
    }
}

// Profile XML

fn escape_xml(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            // Control characters are not legal in XML 1.0.
            c if (c as u32) < 0x20 => {}
            c => o.push(c),
        }
    }
    o
}

fn hex_upper(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect()
}

/// Profile name: the SSID as is if printable ASCII, otherwise hex.
pub fn profile_name(ssid_raw: &[u8]) -> String {
    if ssid_raw.iter().all(|&b| (0x20..=0x7E).contains(&b)) {
        String::from_utf8_lossy(ssid_raw).into_owned()
    } else {
        hex_upper(ssid_raw)
    }
}

/// Per-user WLAN profile. `None` for security types not built here. The result contains the
/// passphrase: overwrite it with `zeroize` after use.
pub fn profile_xml(
    ssid_raw: &[u8],
    security: Security,
    passphrase: &str,
    hidden: bool,
) -> Option<String> {
    let (auth, shared) = match security {
        Security::Open => ("open", false),
        Security::Wpa2Psk => ("WPA2PSK", true),
        Security::Wpa3Sae => ("WPA3SAE", true),
        _ => return None,
    };
    if ssid_raw.is_empty() || ssid_raw.len() > 32 {
        return None;
    }
    let name = escape_xml(&profile_name(ssid_raw));
    let shown = escape_xml(&String::from_utf8_lossy(ssid_raw));
    let enc = if shared { "AES" } else { "none" };
    let mut x = String::with_capacity(768);
    x.push_str("<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\">");
    x.push_str(&format!("<name>{name}</name>"));
    x.push_str(&format!(
        "<SSIDConfig><SSID><hex>{}</hex><name>{shown}</name></SSID><nonBroadcast>{hidden}</nonBroadcast></SSIDConfig>",
        hex_upper(ssid_raw)
    ));
    x.push_str("<connectionType>ESS</connectionType><connectionMode>auto</connectionMode>");
    x.push_str(&format!(
        "<MSM><security><authEncryption><authentication>{auth}</authentication><encryption>{enc}</encryption><useOneX>false</useOneX></authEncryption>"
    ));
    if shared {
        x.push_str(&format!(
            "<sharedKey><keyType>passPhrase</keyType><protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey>",
            escape_xml(passphrase)
        ));
    }
    x.push_str("</security></MSM></WLANProfile>");
    Some(x)
}

/// Overwrites the string with zeros (volatile, not optimized away), then clears it.
pub fn zeroize(s: &mut String) {
    // SAFETY: writes 0 bytes (valid UTF-8) into our own buffer.
    unsafe {
        for b in s.as_bytes_mut() {
            std::ptr::write_volatile(b, 0);
        }
    }
    s.clear();
}

pub fn zeroize_wide(v: &mut [u16]) {
    for w in v {
        // SAFETY: valid reference.
        unsafe { std::ptr::write_volatile(w, 0) };
    }
}

// Reason codes and connecting

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// Wrong password / authentication failed.
    Auth,
    OutOfRange,
    Other,
    Timeout,
}

impl Failure {
    pub fn message(self) -> &'static str {
        match self {
            Failure::Auth => "Could not connect. Check the password.",
            Failure::OutOfRange => "Network is out of range.",
            Failure::Other | Failure::Timeout => "Couldn't connect.",
        }
    }
}

/// Maps WLAN reason codes (WLAN_REASON_CODE_*).
pub fn failure_of(reason: u32) -> Failure {
    // Values from wlanapi.h (same as the windows crate constants).
    const PSK_MISMATCH: u32 = 294_932;
    const NETWORK_NOT_AVAILABLE: u32 = 163_851;
    const NO_AUTO_CONNECTION: u32 = 163_841;
    const AUTH_START_TIMEOUT: u32 = 294_914;
    const AUTH_SUCCESS_TIMEOUT: u32 = 294_915;
    const KEY_START_TIMEOUT: u32 = 294_916;
    const KEY_SUCCESS_TIMEOUT: u32 = 294_917;
    const MSMSEC_MIN: u32 = 262_144;
    const MSMSEC_MAX: u32 = 327_679;
    match reason {
        PSK_MISMATCH | AUTH_START_TIMEOUT | AUTH_SUCCESS_TIMEOUT | KEY_START_TIMEOUT
        | KEY_SUCCESS_TIMEOUT => Failure::Auth,
        NETWORK_NOT_AVAILABLE | NO_AUTO_CONNECTION => Failure::OutOfRange,
        r if (MSMSEC_MIN..=MSMSEC_MAX).contains(&r) => Failure::Auth,
        _ => Failure::Other,
    }
}

/// Delete the profile if the connection failed on authentication AND this attempt created it,
/// so a wrong password does not stick.
pub fn delete_profile_after(fresh_profile: bool, failure: Failure) -> bool {
    fresh_profile && failure == Failure::Auth
}

/// Connection timeout.
pub const CONNECT_TIMEOUT_MS: u64 = 20_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Connecting,
    Success,
    Failed(Failure),
    Cancelled,
}

/// Action the state machine asks for after an input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    None,
    /// Delete the profile this attempt just created.
    DeleteProfile,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conn {
    pub phase: Phase,
    pub ssid_raw: Vec<u8>,
    pub fresh_profile: bool,
    pub started: u64,
}

impl Default for Conn {
    fn default() -> Self {
        Self {
            phase: Phase::Idle,
            ssid_raw: Vec::new(),
            fresh_profile: false,
            started: 0,
        }
    }
}

impl Conn {
    pub fn start(&mut self, ssid_raw: Vec<u8>, fresh_profile: bool, now: u64) {
        *self = Conn {
            phase: Phase::Connecting,
            ssid_raw,
            fresh_profile,
            started: now,
        };
    }

    pub fn connecting(&self) -> bool {
        self.phase == Phase::Connecting
    }

    /// connection_complete (reason 0 = success) or connection_attempt_fail notification.
    /// Ignored when not connecting or when the SSID differs.
    pub fn on_result(&mut self, ssid_raw: &[u8], reason: u32, attempt_failed: bool) -> Act {
        if !self.connecting() || (!ssid_raw.is_empty() && ssid_raw != self.ssid_raw.as_slice()) {
            return Act::None;
        }
        if reason == 0 && !attempt_failed {
            self.phase = Phase::Success;
            return Act::None;
        }
        let f = failure_of(reason);
        self.fail(f)
    }

    fn fail(&mut self, f: Failure) -> Act {
        self.phase = Phase::Failed(f);
        if delete_profile_after(self.fresh_profile, f) {
            self.fresh_profile = false;
            Act::DeleteProfile
        } else {
            Act::None
        }
    }

    /// Checks the timeout.
    pub fn tick(&mut self, now: u64) -> Act {
        if self.connecting() && now.saturating_sub(self.started) >= CONNECT_TIMEOUT_MS {
            // Timeout with no clear cause: delete a new profile so it does not stick.
            self.phase = Phase::Failed(Failure::Timeout);
            if self.fresh_profile {
                self.fresh_profile = false;
                return Act::DeleteProfile;
            }
        }
        Act::None
    }

    /// Cancelled by the user (panel or mode closed): later results are ignored.
    pub fn cancel(&mut self) {
        if self.connecting() {
            self.phase = Phase::Cancelled;
        }
    }
}

/// Delay before the Wi-Fi panel closes itself after connecting (so "Connected" is visible).
pub const AUTO_CLOSE_MS: u64 = 700;

/// Schedule the auto-close? Only on the connecting -> connected transition (the same SSID is already
/// guaranteed by `Conn::on_result`), not when the user is filling another form (`busy`) or the network is
/// open (the captive portal check result may need reading).
pub fn should_schedule_close(
    before: &Phase,
    after: &Phase,
    busy: bool,
    open_network: bool,
) -> bool {
    *before == Phase::Connecting && *after == Phase::Success && !busy && !open_network
}

/// Outcome of checking the close schedule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoClose {
    /// Not yet time (or nothing scheduled).
    Wait,
    Close,
    /// The user started interacting: cancel.
    Cancel,
}

pub fn auto_close(due: Option<u64>, now: u64, busy: bool) -> AutoClose {
    match due {
        None => AutoClose::Wait,
        Some(_) if busy => AutoClose::Cancel,
        Some(d) if now >= d => AutoClose::Close,
        Some(_) => AutoClose::Wait,
    }
}

/// A profile's first stage failed on the password: offer to enter a new one.
pub fn offer_new_password(had_profile: bool, failure: Failure) -> bool {
    had_profile && failure == Failure::Auth
}

/// Captive portal check body that means the internet is open.
pub fn captive_ok(body: &str) -> bool {
    body.trim() == "Microsoft Connect Test"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_close_only_after_confirmed_connect() {
        let (c, s) = (Phase::Connecting, Phase::Success);
        assert!(should_schedule_close(&c, &s, false, false));
        assert!(
            !should_schedule_close(&Phase::Idle, &s, false, false),
            "sudah tersambung sebelum dibuka"
        );
        assert!(!should_schedule_close(&c, &Phase::Connecting, false, false));
        assert!(!should_schedule_close(
            &c,
            &Phase::Failed(Failure::Timeout),
            false,
            false
        ));
        assert!(
            !should_schedule_close(&c, &s, true, false),
            "sedang mengisi form"
        );
        assert!(
            !should_schedule_close(&c, &s, false, true),
            "jaringan terbuka (captive)"
        );
    }

    #[test]
    fn auto_close_waits_then_closes_or_cancels() {
        assert_eq!(auto_close(None, 1000, false), AutoClose::Wait);
        assert_eq!(auto_close(Some(1700), 1000, false), AutoClose::Wait);
        assert_eq!(auto_close(Some(1700), 1700, false), AutoClose::Close);
        assert_eq!(auto_close(Some(1700), 1800, true), AutoClose::Cancel);
    }

    #[test]
    fn auto_close_needs_same_ssid_via_conn() {
        let mut c = Conn::default();
        c.start(b"home".to_vec(), false, 0);
        let before = c.phase.clone();
        c.on_result(b"other", 0, false);
        assert!(!should_schedule_close(&before, &c.phase, false, false));
        c.on_result(b"home", 0, false);
        assert!(should_schedule_close(&before, &c.phase, false, false));
    }

    fn net(ssid: &str, signal: u32, sec: Security, known: bool, conn: bool) -> NetEntry {
        NetEntry {
            ssid_raw: ssid.as_bytes().to_vec(),
            signal,
            security: sec,
            known,
            connected: conn,
            profile: known.then(|| ssid.to_string()),
        }
    }

    #[test]
    fn security_mapping() {
        assert_eq!(security_of(1, 0), Security::Open);
        assert_eq!(security_of(1, 0x101), Security::Unsupported);
        assert_eq!(security_of(1, 5), Security::Unsupported);
        assert_eq!(security_of(2, 0x101), Security::Unsupported);
        assert_eq!(security_of(7, 4), Security::Wpa2Psk);
        assert_eq!(security_of(9, 4), Security::Wpa3Sae);
        assert_eq!(security_of(6, 4), Security::Enterprise);
        assert_eq!(security_of(11, 4), Security::Enterprise);
        assert_eq!(security_of(10, 0), Security::Unsupported);
        assert!(Security::Wpa2Psk.needs_password() && !Security::Open.needs_password());
        assert!(Security::Wpa3Sae.locked() && !Security::Open.locked());
        assert!(!Security::Enterprise.supported());
    }

    #[test]
    fn signal_bars() {
        assert_eq!(bars(0), 1);
        assert_eq!(bars(25), 1);
        assert_eq!(bars(26), 2);
        assert_eq!(bars(50), 2);
        assert_eq!(bars(51), 3);
        assert_eq!(bars(75), 3);
        assert_eq!(bars(76), 4);
        assert_eq!(bars(100), 4);
    }

    #[test]
    fn dedupe_orders_and_merges() {
        let list = vec![
            net("Cafe", 40, Security::Open, false, false),
            net("Home", 60, Security::Wpa3Sae, true, false),
            net("Home", 80, Security::Wpa2Psk, true, false),
            net("", 99, Security::Open, false, false),
            net("Office", 90, Security::Enterprise, false, false),
            net("Mine", 30, Security::Wpa2Psk, true, true),
            net("Cafe", 70, Security::Open, false, false),
        ];
        let out = dedupe_sort(list);
        let names: Vec<_> = out.iter().map(NetEntry::name).collect();
        assert_eq!(names, ["Mine", "Home", "Office", "Cafe"]);
        let home = &out[1];
        assert_eq!(home.signal, 80);
        // WPA2/WPA3 transition: use WPA2-PSK.
        assert_eq!(home.security, Security::Wpa2Psk);
        assert_eq!(out[3].signal, 70);
    }

    #[test]
    fn dedupe_sae_only_stays_sae_and_ties_by_name() {
        let out = dedupe_sort(vec![
            net("B", 50, Security::Open, false, false),
            net("A", 50, Security::Open, false, false),
            net("S", 10, Security::Wpa3Sae, false, false),
        ]);
        let names: Vec<_> = out.iter().map(NetEntry::name).collect();
        assert_eq!(names, ["A", "B", "S"]);
        assert_eq!(out[2].security, Security::Wpa3Sae);
    }

    #[test]
    fn password_rules() {
        let w2 = Security::Wpa2Psk;
        assert_eq!(validate_password(w2, ""), Err(PwError::Empty));
        assert_eq!(validate_password(w2, "1234567"), Err(PwError::TooShort));
        assert_eq!(validate_password(w2, "12345678"), Ok(()));
        assert_eq!(validate_password(w2, &"a".repeat(63)), Ok(()));
        assert_eq!(
            validate_password(w2, &"a".repeat(65)),
            Err(PwError::TooLong)
        );
        assert_eq!(validate_password(w2, &"a".repeat(64)), Ok(()));
        assert_eq!(
            validate_password(w2, &"g".repeat(64)),
            Err(PwError::BadChars)
        );
        assert_eq!(validate_password(w2, "pässwörd1"), Err(PwError::BadChars));
        assert_eq!(validate_password(w2, "with space ok"), Ok(()));
        let s = Security::Wpa3Sae;
        assert_eq!(validate_password(s, "x"), Ok(()));
        assert_eq!(validate_password(s, "päss"), Ok(()));
        assert_eq!(validate_password(s, &"x".repeat(128)), Ok(()));
        assert_eq!(
            validate_password(s, &"x".repeat(129)),
            Err(PwError::TooLong)
        );
        assert_eq!(validate_password(s, ""), Err(PwError::Empty));
    }

    #[test]
    fn profile_wpa2_and_sae_and_open() {
        let x = profile_xml(b"Home", Security::Wpa2Psk, "secret123", false).unwrap();
        assert!(x.contains("<name>Home</name>"));
        assert!(x.contains("<hex>486F6D65</hex>"));
        assert!(x.contains("<authentication>WPA2PSK</authentication>"));
        assert!(x.contains("<encryption>AES</encryption>"));
        assert!(x.contains("<keyType>passPhrase</keyType><protected>false</protected>"));
        assert!(x.contains("<keyMaterial>secret123</keyMaterial>"));
        assert!(x.contains("<connectionMode>auto</connectionMode>"));
        assert!(x.contains("<nonBroadcast>false</nonBroadcast>"));
        let s = profile_xml(b"Home", Security::Wpa3Sae, "pw", true).unwrap();
        assert!(s.contains("<authentication>WPA3SAE</authentication>"));
        assert!(s.contains("<nonBroadcast>true</nonBroadcast>"));
        let o = profile_xml(b"Cafe", Security::Open, "ignored", false).unwrap();
        assert!(o.contains("<authentication>open</authentication>"));
        assert!(o.contains("<encryption>none</encryption>"));
        assert!(!o.contains("sharedKey") && !o.contains("ignored"));
        assert!(profile_xml(b"x", Security::Enterprise, "", false).is_none());
        assert!(profile_xml(b"", Security::Open, "", false).is_none());
        assert!(profile_xml(&[b'a'; 33], Security::Open, "", false).is_none());
    }

    #[test]
    fn profile_escapes_ssid_and_passphrase() {
        let x = profile_xml(b"A&B <\"it's\">", Security::Wpa2Psk, "p&<>\"'w1", false).unwrap();
        assert!(x.contains("<name>A&amp;B &lt;&quot;it&apos;s&quot;&gt;</name>"));
        assert!(x.contains("<keyMaterial>p&amp;&lt;&gt;&quot;&apos;w1</keyMaterial>"));
        assert!(!x.contains("A&B"));
    }

    #[test]
    fn profile_unicode_ssid_uses_hex_name() {
        let ssid = "Café ☕".as_bytes();
        let x = profile_xml(ssid, Security::Open, "", false).unwrap();
        let hex = hex_upper(ssid);
        assert!(x.contains(&format!("<name>{hex}</name><SSIDConfig>")));
        assert!(x.contains(&format!("<hex>{hex}</hex><name>Café ☕</name>")));
        assert_eq!(profile_name(b"Plain"), "Plain");
        assert_eq!(profile_name(&[0xFF, 0x41]), "FF41");
    }

    #[test]
    fn zeroize_clears() {
        let mut s = String::from("hunter2hunter2");
        let ptr = s.as_ptr();
        let cap = s.capacity();
        zeroize(&mut s);
        assert!(s.is_empty());
        // SAFETY: the buffer is not freed yet (the string is alive); only reads the overwritten bytes.
        let bytes = unsafe { std::slice::from_raw_parts(ptr, cap.min(14)) };
        assert!(bytes.iter().all(|&b| b == 0));
        let mut w = [1u16, 2, 3];
        zeroize_wide(&mut w);
        assert_eq!(w, [0, 0, 0]);
    }

    #[test]
    fn reason_codes() {
        assert_eq!(failure_of(294_932), Failure::Auth);
        assert_eq!(failure_of(294_914), Failure::Auth);
        assert_eq!(failure_of(262_150), Failure::Auth);
        assert_eq!(failure_of(163_851), Failure::OutOfRange);
        assert_eq!(failure_of(65_537), Failure::Other);
        assert_eq!(failure_of(1), Failure::Other);
        assert_eq!(
            Failure::Auth.message(),
            "Could not connect. Check the password."
        );
        assert_eq!(Failure::OutOfRange.message(), "Network is out of range.");
        assert_eq!(Failure::Other.message(), "Couldn't connect.");
        assert_eq!(Failure::Timeout.message(), "Couldn't connect.");
    }

    #[test]
    fn delete_decision() {
        assert!(delete_profile_after(true, Failure::Auth));
        assert!(!delete_profile_after(false, Failure::Auth));
        assert!(!delete_profile_after(true, Failure::OutOfRange));
        assert!(!delete_profile_after(true, Failure::Other));
        assert!(offer_new_password(true, Failure::Auth));
        assert!(!offer_new_password(false, Failure::Auth));
        assert!(!offer_new_password(true, Failure::Other));
    }

    #[test]
    fn conn_success_and_failure() {
        let mut c = Conn::default();
        assert_eq!(c.phase, Phase::Idle);
        c.start(b"Home".to_vec(), true, 100);
        assert!(c.connecting());
        // Another SSID is ignored.
        assert_eq!(c.on_result(b"Other", 0, false), Act::None);
        assert!(c.connecting());
        assert_eq!(c.on_result(b"Home", 0, false), Act::None);
        assert_eq!(c.phase, Phase::Success);
        // Results after completion are ignored.
        assert_eq!(c.on_result(b"Home", 294_932, true), Act::None);
        assert_eq!(c.phase, Phase::Success);

        c.start(b"Home".to_vec(), true, 0);
        assert_eq!(c.on_result(b"Home", 294_932, true), Act::DeleteProfile);
        assert_eq!(c.phase, Phase::Failed(Failure::Auth));
        // Only once.
        assert!(!c.fresh_profile);

        c.start(b"Home".to_vec(), false, 0);
        assert_eq!(c.on_result(b"Home", 294_932, true), Act::None);
        assert_eq!(c.phase, Phase::Failed(Failure::Auth));

        c.start(b"Home".to_vec(), true, 0);
        assert_eq!(c.on_result(b"Home", 163_851, true), Act::None);
        assert_eq!(c.phase, Phase::Failed(Failure::OutOfRange));
    }

    #[test]
    fn conn_timeout_and_cancel() {
        let mut c = Conn::default();
        c.start(b"Home".to_vec(), true, 1000);
        assert_eq!(c.tick(1000 + CONNECT_TIMEOUT_MS - 1), Act::None);
        assert!(c.connecting());
        assert_eq!(c.tick(1000 + CONNECT_TIMEOUT_MS), Act::DeleteProfile);
        assert_eq!(c.phase, Phase::Failed(Failure::Timeout));
        assert_eq!(c.tick(99_999), Act::None);

        c.start(b"Home".to_vec(), false, 0);
        assert_eq!(c.tick(CONNECT_TIMEOUT_MS), Act::None);
        assert_eq!(c.phase, Phase::Failed(Failure::Timeout));

        c.start(b"Home".to_vec(), true, 0);
        c.cancel();
        assert_eq!(c.phase, Phase::Cancelled);
        assert_eq!(c.on_result(b"Home", 0, false), Act::None);
        assert_eq!(c.phase, Phase::Cancelled);
        // Idle is unaffected by cancel.
        let mut i = Conn::default();
        i.cancel();
        assert_eq!(i.phase, Phase::Idle);
    }

    #[test]
    fn captive_body() {
        assert!(captive_ok("Microsoft Connect Test"));
        assert!(captive_ok("Microsoft Connect Test\r\n"));
        assert!(!captive_ok("<html>login</html>"));
    }
}
