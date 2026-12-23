//! Model murni tata letak Pusat Kontrol Tahoe/Golden Gate yang bisa disunting: katalog kontrol,
//! kelas ukuran slot, validasi konfigurasi (`[control_center]` di config.toml), dan operasi tukar.
//! Tanpa Win32 sehingga seluruhnya bisa diuji.

/// Kelas ukuran slot: kontrol hanya bisa ditaruh di slot sekelas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// Kapsul lebar 138 x 62 (tiga di kolom kiri + satu kapsul Focus).
    Capsule,
    /// Tombol bulat 62.
    Circle,
    /// Ubin slider selebar panel.
    Slider,
}

/// Satu kontrol di katalog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub id: &'static str,
    pub class: Class,
    pub name: &'static str,
    /// Keterangan satu baris di daftar pilih.
    pub desc: &'static str,
    pub icon: &'static str,
}

const fn info(
    id: &'static str,
    class: Class,
    name: &'static str,
    desc: &'static str,
    icon: &'static str,
) -> Info {
    Info {
        id,
        class,
        name,
        desc,
        icon,
    }
}

/// Katalog final: hanya kontrol yang benar-benar bisa dilakukan di Windows 11.
pub const CATALOG: &[Info] = &[
    info(
        "wifi",
        Class::Capsule,
        "Wi-Fi",
        "Networks and connection",
        "\u{E701}",
    ),
    info(
        "bluetooth",
        Class::Capsule,
        "Bluetooth",
        "Devices and pairing",
        "\u{E702}",
    ),
    info(
        "airplane",
        Class::Capsule,
        "Airplane Mode",
        "Turn all radios off",
        "\u{E709}",
    ),
    info(
        "focus",
        Class::Capsule,
        "Focus",
        "Silence notifications",
        "\u{E708}",
    ),
    info(
        "hotspot",
        Class::Capsule,
        "Mobile Hotspot",
        "Share your connection",
        "\u{E704}",
    ),
    info(
        "battery_saver",
        Class::Capsule,
        "Battery Saver",
        "Save power on battery",
        "\u{EBB5}",
    ),
    info(
        "night_light",
        Class::Capsule,
        "Night Light",
        "Warmer display colors",
        "\u{E793}",
    ),
    info(
        "nearby",
        Class::Capsule,
        "Nearby Sharing",
        "Share with nearby devices",
        "\u{E8AF}",
    ),
    info(
        "task_view",
        Class::Circle,
        "Stage Manager",
        "Multitasking settings",
        "\u{E737}",
    ),
    info(
        "mirror",
        Class::Circle,
        "Screen Mirroring",
        "Project to another screen",
        "\u{E7F4}",
    ),
    info(
        "dark_mode",
        Class::Circle,
        "Dark Mode",
        "Switch light and dark",
        "\u{E7A1}",
    ),
    info(
        "screenshot",
        Class::Circle,
        "Screenshot",
        "Capture part of the screen",
        "\u{E722}",
    ),
    info(
        "lock",
        Class::Circle,
        "Lock Screen",
        "Lock this PC",
        "\u{E72E}",
    ),
    info(
        "show_desktop",
        Class::Circle,
        "Show Desktop",
        "Minimize all windows",
        "\u{E7F8}",
    ),
    info(
        "calculator",
        Class::Circle,
        "Calculator",
        "Open Calculator",
        "\u{E8EF}",
    ),
    info(
        "keyboard",
        Class::Circle,
        "On-Screen Keyboard",
        "Type with the pointer",
        "\u{E765}",
    ),
    info(
        "magnifier",
        Class::Circle,
        "Magnifier",
        "Zoom into the screen",
        "\u{E71E}",
    ),
    info(
        "clock",
        Class::Circle,
        "Clock",
        "Timer and alarms",
        "\u{E823}",
    ),
    info(
        "settings",
        Class::Circle,
        "Settings",
        "Open Windows Settings",
        "\u{E713}",
    ),
    info(
        "display",
        Class::Slider,
        "Display",
        "Brightness",
        "\u{E706}",
    ),
    info(
        "sound",
        Class::Slider,
        "Sound",
        "Volume and output",
        "\u{E767}",
    ),
];

pub fn find(id: &str) -> Option<&'static Info> {
    CATALOG.iter().find(|i| i.id == id)
}

/// Satu slot yang bisa disunting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// 0..=2 kapsul kolom kiri, 3 = kapsul Focus.
    Capsule(usize),
    Circle(usize),
    Slider(usize),
}

impl Slot {
    pub fn class(self) -> Class {
        match self {
            Slot::Capsule(_) => Class::Capsule,
            Slot::Circle(_) => Class::Circle,
            Slot::Slider(_) => Class::Slider,
        }
    }
}

pub const CAPSULES: usize = 4;
pub const CIRCLES: usize = 4;
pub const MAX_SLIDERS: usize = 2;

/// Susunan Pusat Kontrol: id kontrol per slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CcConfig {
    /// Tiga kapsul kiri lalu kapsul Focus.
    pub capsules: [&'static str; CAPSULES],
    pub circles: [&'static str; CIRCLES],
    pub sliders: Vec<&'static str>,
    pub media: bool,
}

impl Default for CcConfig {
    fn default() -> Self {
        Self {
            capsules: ["wifi", "bluetooth", "airplane", "focus"],
            circles: ["task_view", "mirror", "dark_mode", "screenshot"],
            sliders: vec!["display", "sound"],
            media: true,
        }
    }
}

/// Semua id ada di katalog, sekelas `class`, dan tidak ada yang kembar.
fn valid_group(ids: &[String], class: Class, len: Option<usize>) -> Option<Vec<&'static str>> {
    if len.is_some_and(|n| n != ids.len()) {
        return None;
    }
    let mut out: Vec<&'static str> = Vec::new();
    for id in ids {
        let i = find(id.trim())?;
        if i.class != class || out.contains(&i.id) {
            return None;
        }
        out.push(i.id);
    }
    Some(out)
}

impl CcConfig {
    /// Dari nilai mentah config.toml. Setiap kelompok yang salah (id tak dikenal, kembar, kelas
    /// salah, jumlah salah) jatuh ke bawaan tanpa error.
    pub fn from_raw(
        capsules: &[String],
        focus_slot: &str,
        circles: &[String],
        sliders: &[String],
        media: bool,
    ) -> Self {
        let mut cfg = Self {
            media,
            ..Self::default()
        };
        let mut caps = capsules.to_vec();
        caps.push(focus_slot.to_string());
        if let Some(v) = valid_group(&caps, Class::Capsule, Some(CAPSULES)) {
            cfg.capsules.copy_from_slice(&v);
        }
        if let Some(v) = valid_group(circles, Class::Circle, Some(CIRCLES)) {
            cfg.circles.copy_from_slice(&v);
        }
        if sliders.len() <= MAX_SLIDERS {
            if let Some(v) = valid_group(sliders, Class::Slider, None) {
                cfg.sliders = v;
            }
        }
        cfg
    }

    /// Dari bagian `[control_center]` yang sudah dimuat (divalidasi seperti `from_raw`).
    pub fn from_section(c: &crate::config::ControlCenter) -> Self {
        Self::from_raw(&c.capsules, &c.focus_slot, &c.circles, &c.sliders, c.media)
    }

    /// Bagian `[control_center]` setara dengan susunan ini (yang ditulis ke config.toml).
    pub fn to_section(&self) -> crate::config::ControlCenter {
        let (capsules, focus_slot, circles, sliders, media) = self.to_raw();
        crate::config::ControlCenter {
            capsules,
            focus_slot,
            circles,
            sliders,
            media,
        }
    }

    /// Nilai untuk config.toml: (capsules, focus_slot, circles, sliders, media).
    pub fn to_raw(&self) -> (Vec<String>, String, Vec<String>, Vec<String>, bool) {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        (
            s(&self.capsules[..3]),
            self.capsules[3].to_string(),
            s(&self.circles),
            s(&self.sliders),
            self.media,
        )
    }

    pub fn at(&self, slot: Slot) -> Option<&'static str> {
        match slot {
            Slot::Capsule(i) => self.capsules.get(i).copied(),
            Slot::Circle(i) => self.circles.get(i).copied(),
            Slot::Slider(i) => self.sliders.get(i).copied(),
        }
    }

    fn cells(&mut self, class: Class) -> Vec<&mut &'static str> {
        match class {
            Class::Capsule => self.capsules.iter_mut().collect(),
            Class::Circle => self.circles.iter_mut().collect(),
            Class::Slider => self.sliders.iter_mut().collect(),
        }
    }

    /// Kontrol yang cocok untuk `slot` (sekelas), kontrol saat ini lebih dulu.
    pub fn choices(&self, slot: Slot) -> Vec<&'static Info> {
        let current = self.at(slot);
        let mut v: Vec<&'static Info> =
            CATALOG.iter().filter(|i| i.class == slot.class()).collect();
        v.sort_by_key(|i| Some(i.id) != current);
        v
    }

    /// Pasang `id` ke `slot`. Bila kontrol itu sudah dipakai slot lain, kedua slot bertukar.
    /// False bila id tak dikenal, kelasnya salah, atau slot tak ada.
    pub fn assign(&mut self, slot: Slot, id: &str) -> bool {
        let Some(new) = find(id).filter(|i| i.class == slot.class()) else {
            return false;
        };
        let Some(old) = self.at(slot) else {
            return false;
        };
        if old == new.id {
            return true;
        }
        let index = match slot {
            Slot::Capsule(i) | Slot::Circle(i) | Slot::Slider(i) => i,
        };
        let mut cells = self.cells(slot.class());
        match cells.iter().position(|c| **c == new.id) {
            Some(other) => {
                // Menukar isi sel, bukan referensinya.
                let (a, b) = (*cells[index], *cells[other]);
                *cells[index] = b;
                *cells[other] = a;
            }
            None => *cells[index] = new.id,
        }
        true
    }

    pub fn remove_slider(&mut self, index: usize) -> bool {
        if index < self.sliders.len() {
            self.sliders.remove(index);
            true
        } else {
            false
        }
    }

    /// Kontrol yang sedang tidak tampil dan bisa ditambahkan kembali (slider dan Now Playing).
    pub fn removed(&self) -> Vec<Removed> {
        let mut v: Vec<Removed> = CATALOG
            .iter()
            .filter(|i| i.class == Class::Slider && !self.sliders.contains(&i.id))
            .map(Removed::Slider)
            .collect();
        if !self.media {
            v.push(Removed::Media);
        }
        v
    }

    pub fn add(&mut self, item: Removed) -> bool {
        match item {
            Removed::Slider(i)
                if self.sliders.len() < MAX_SLIDERS && !self.sliders.contains(&i.id) =>
            {
                self.sliders.push(i.id);
                true
            }
            Removed::Media if !self.media => {
                self.media = true;
                true
            }
            _ => false,
        }
    }
}

/// Kontrol yang bisa ditambahkan kembali dari "All Controls".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Removed {
    Slider(&'static Info),
    Media,
}

impl Removed {
    pub fn name(self) -> &'static str {
        match self {
            Removed::Slider(i) => i.name,
            Removed::Media => "Now Playing",
        }
    }

    pub fn desc(self) -> &'static str {
        match self {
            Removed::Slider(i) => i.desc,
            Removed::Media => "Media playback",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Removed::Slider(i) => i.icon,
            Removed::Media => "\u{E768}",
        }
    }
}

/// Apa yang terjadi saat kontrol diklik.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// Ditangani panel sendiri (Wi-Fi, Bluetooth, Airplane, Focus, Dark Mode, slider).
    Internal,
    /// Buka URI/aplikasi lewat ShellExecute lalu tutup panel.
    Open(&'static str),
    Lock,
    ShowDesktop,
}

/// Aksi per kontrol katalog. Pemetaan URI yang dipakai (belum teruji langsung di desktop).
pub fn action(id: &str) -> Act {
    match id {
        "screenshot" => Act::Open("ms-screenclip:"),
        "task_view" => Act::Open("ms-settings:multitasking"),
        "mirror" => Act::Open("ms-settings:project"),
        "lock" => Act::Lock,
        "show_desktop" => Act::ShowDesktop,
        "calculator" => Act::Open("calc.exe"),
        "keyboard" => Act::Open("osk.exe"),
        "magnifier" => Act::Open("magnify.exe"),
        "clock" => Act::Open("ms-clock:"),
        "settings" => Act::Open("ms-settings:"),
        "hotspot" => Act::Open("ms-settings:network-mobilehotspot"),
        "battery_saver" => Act::Open("ms-settings:batterysaver"),
        "night_light" => Act::Open("ms-settings:nightlight"),
        "nearby" => Act::Open("ms-settings:crossdevice"),
        _ => Act::Internal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn class_of(id: &str) -> Option<Class> {
        find(id).map(|i| i.class)
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn catalog_ids_are_unique_and_classes_cover_default_slots() {
        for (n, a) in CATALOG.iter().enumerate() {
            assert!(CATALOG[n + 1..].iter().all(|b| b.id != a.id), "{}", a.id);
            assert!(!a.name.is_empty() && !a.desc.is_empty() && !a.icon.is_empty());
        }
        let d = CcConfig::default();
        for id in d.capsules {
            assert_eq!(class_of(id), Some(Class::Capsule));
        }
        for id in d.circles {
            assert_eq!(class_of(id), Some(Class::Circle));
        }
        for id in &d.sliders {
            assert_eq!(class_of(id), Some(Class::Slider));
        }
        assert_eq!(Slot::Capsule(3).class(), Class::Capsule);
        assert_eq!(Slot::Slider(1).class(), Class::Slider);
    }

    #[test]
    fn edited_layout_round_trips_through_the_config_section() {
        // Susunan hasil edit -> bagian config -> panel baru: harus persis sama (termasuk Reset).
        let mut c = CcConfig::default();
        c.assign(Slot::Capsule(1), "hotspot");
        c.assign(Slot::Capsule(3), "wifi");
        c.assign(Slot::Circle(0), "lock");
        c.remove_slider(0);
        c.media = false;
        assert_eq!(CcConfig::from_section(&c.to_section()), c);
        let d = CcConfig::default();
        assert_eq!(CcConfig::from_section(&d.to_section()), d);
        assert_eq!(d.to_section(), crate::config::ControlCenter::default());
        assert_ne!(CcConfig::from_section(&c.to_section()), d);
    }

    #[test]
    fn every_catalog_control_has_an_action() {
        let internal = [
            "wifi",
            "bluetooth",
            "airplane",
            "focus",
            "dark_mode",
            "display",
            "sound",
        ];
        for i in CATALOG {
            let a = action(i.id);
            assert_eq!(a == Act::Internal, internal.contains(&i.id), "{}", i.id);
            if let Act::Open(t) = a {
                assert!(!t.is_empty());
            }
        }
    }

    #[test]
    fn valid_config_round_trips() {
        let c = CcConfig::from_raw(
            &s(&["airplane", "wifi", "hotspot"]),
            "focus",
            &s(&["lock", "mirror", "dark_mode", "calculator"]),
            &s(&["sound"]),
            false,
        );
        assert_eq!(c.capsules, ["airplane", "wifi", "hotspot", "focus"]);
        assert_eq!(c.circles[0], "lock");
        assert_eq!(c.sliders, vec!["sound"]);
        assert!(!c.media);
        let (a, b, cc, d, m) = c.to_raw();
        assert_eq!(CcConfig::from_raw(&a, &b, &cc, &d, m), c);
    }

    #[test]
    fn invalid_groups_fall_back_to_defaults_independently() {
        let d = CcConfig::default();
        // Tak dikenal.
        let c = CcConfig::from_raw(
            &s(&["nope", "wifi", "airplane"]),
            "focus",
            &s(&["lock", "mirror", "dark_mode", "screenshot"]),
            &s(&["display"]),
            true,
        );
        assert_eq!(c.capsules, d.capsules);
        assert_eq!(c.circles[0], "lock");
        assert_eq!(c.sliders, vec!["display"]);
        // Kembar antara kapsul dan slot Focus.
        let c = CcConfig::from_raw(
            &s(&["wifi", "bluetooth", "focus"]),
            "focus",
            &s(&[]),
            &s(&[]),
            true,
        );
        assert_eq!(c.capsules, d.capsules);
        assert_eq!(c.circles, d.circles);
        assert!(c.sliders.is_empty(), "daftar slider kosong sah");
        // Jumlah salah, kelas salah.
        let c = CcConfig::from_raw(
            &s(&["wifi", "bluetooth"]),
            "focus",
            &s(&["lock", "mirror", "dark_mode", "wifi"]),
            &s(&["display", "sound", "display"]),
            true,
        );
        assert_eq!(c.capsules, d.capsules);
        assert_eq!(c.circles, d.circles);
        assert_eq!(c.sliders, d.sliders);
        // Kembar di slider.
        let c = CcConfig::from_raw(
            &d.capsules[..3]
                .iter()
                .map(|x| x.to_string())
                .collect::<Vec<_>>(),
            "focus",
            &s(&[]),
            &s(&["sound", "sound"]),
            true,
        );
        assert_eq!(c.sliders, d.sliders);
    }

    #[test]
    fn assign_replaces_or_swaps() {
        let mut c = CcConfig::default();
        // Kontrol baru: mengganti, yang lama keluar.
        assert!(c.assign(Slot::Capsule(0), "hotspot"));
        assert_eq!(c.capsules, ["hotspot", "bluetooth", "airplane", "focus"]);
        // Kontrol yang dipakai slot lain: bertukar (juga dengan slot Focus).
        assert!(c.assign(Slot::Capsule(1), "focus"));
        assert_eq!(c.capsules, ["hotspot", "focus", "airplane", "bluetooth"]);
        // Sama dengan sekarang: tidak berubah.
        assert!(c.assign(Slot::Capsule(0), "hotspot"));
        // Kelas salah / tak dikenal: ditolak, tak berubah.
        let before = c.clone();
        assert!(!c.assign(Slot::Capsule(0), "dark_mode"));
        assert!(!c.assign(Slot::Circle(0), "wifi"));
        assert!(!c.assign(Slot::Circle(0), "zzz"));
        assert!(!c.assign(Slot::Slider(5), "display"));
        assert_eq!(c, before);
        // Slider bertukar.
        assert!(c.assign(Slot::Slider(0), "sound"));
        assert_eq!(c.sliders, vec!["sound", "display"]);
        // Tidak pernah ada duplikat setelah operasi apa pun.
        for ids in [&c.capsules[..], &c.circles[..]] {
            for (n, a) in ids.iter().enumerate() {
                assert!(ids[n + 1..].iter().all(|b| b != a));
            }
        }
    }

    #[test]
    fn choices_are_same_class_with_current_first() {
        let c = CcConfig::default();
        let ch = c.choices(Slot::Capsule(2));
        assert_eq!(ch[0].id, "airplane");
        assert!(ch.iter().all(|i| i.class == Class::Capsule));
        assert!(ch.len() >= 8);
        let ch = c.choices(Slot::Circle(3));
        assert_eq!(ch[0].id, "screenshot");
        assert!(ch.iter().all(|i| i.class == Class::Circle));
        assert_eq!(c.choices(Slot::Slider(0)).len(), 2);
    }

    #[test]
    fn remove_and_add_back_controls() {
        let mut c = CcConfig::default();
        assert!(c.removed().is_empty());
        assert!(c.remove_slider(0));
        assert_eq!(c.sliders, vec!["sound"]);
        assert!(!c.remove_slider(3));
        c.media = false;
        let r = c.removed();
        assert_eq!(r.len(), 2);
        assert!(r.contains(&Removed::Media));
        assert!(c.add(Removed::Media));
        assert!(!c.add(Removed::Media));
        let display = find("display").unwrap();
        assert!(c.add(Removed::Slider(display)));
        assert_eq!(c.sliders, vec!["sound", "display"]);
        // Penuh: tidak menambah lagi.
        assert!(!c.add(Removed::Slider(display)));
    }
}
