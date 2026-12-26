//! config.toml: dicari di sebelah exe, lalu %APPDATA%\wictop. Kalau tidak ada, dibuat di sebelah exe.

use std::{fs, path::PathBuf};

use serde::Deserialize;

const DEFAULT: &str = include_str!("../config.toml");

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub bar: Bar,
    pub appearance: Appearance,
    pub pill: Pill,
    pub text: Text,
    pub items: Items,
    pub clock: Clock,
    pub menu: Menu,
    pub weather: Weather,
    pub lyrics: Lyrics,
    pub startup: Startup,
    pub power: Power,
    pub control_center: ControlCenter,
    pub ai: Ai,
    pub corners: Corners,
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Bar {
    pub height: u32,
    pub margin_top: u32,
    pub margin_side: u32,
    pub rounded: bool,
    /// Jarak tepi kiri bar ke logo (piksel logis).
    pub inset_left: f32,
    /// Jarak tepi kanan bar ke jam.
    pub inset_right: f32,
    /// Sudut sorotan item saat menunya terbuka.
    pub highlight_radius: f32,
    /// Gambar logo di kiri bar.
    pub logo: Logo,
    /// Berkas gambar logo kustom (PNG/ICO/JPG/BMP); kosong = logo Windows bawaan.
    pub logo_path: String,
    /// Sembunyikan bar otomatis; muncul saat kursor di tepi atas 120 ms.
    pub auto_hide: bool,
    /// Sembunyikan bar saat ada jendela yang dimaksimalkan di monitor itu.
    pub hide_on_maximized: bool,
    /// Turunkan jendela biasa yang puncaknya tertinggal di balik bar.
    pub keep_windows_below: bool,
    /// Tampilkan bar di semua monitor (bawaan: monitor utama saja).
    pub all_monitors: bool,
    /// Nama monitor yang dilewati saat `all_monitors = true` (mis. "\\\\.\\DISPLAY2").
    pub exclude_monitors: Vec<String>,
}

impl Default for Bar {
    fn default() -> Self {
        Self {
            height: 24,
            margin_top: 0,
            margin_side: 0,
            rounded: false,
            inset_left: 6.0,
            inset_right: 10.0,
            highlight_radius: 3.0,
            logo: Logo::Windows,
            logo_path: String::new(),
            auto_hide: false,
            hide_on_maximized: false,
            keep_windows_below: true,
            all_monitors: false,
            exclude_monitors: Vec::new(),
        }
    }
}

#[derive(Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Backdrop {
    /// Ikut gaya: Classic = acrylic, Clear/Frosted = tanpa latar.
    Auto,
    Acrylic,
    Mica,
    None,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Logo {
    /// Jendela membulat dengan pulau kecil (logo wictop).
    Wictop,
    /// Logo Windows 11 (empat kotak), digambar dengan rect Direct2D; warna mengikuti teks bar.
    #[default]
    Windows,
}

/// Kunci lama `[appearance] glass`: tetap diterima agar config lama tidak gagal dimuat, tetapi
/// nilainya diabaikan (gaya kaca kini bagian dari `look`).
#[derive(Clone, Copy, Debug, Default)]
pub struct IgnoredGlass;

impl<'de> Deserialize<'de> for IgnoredGlass {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        serde::de::IgnoredAny::deserialize(d).map(|_| IgnoredGlass)
    }
}

/// Terang/gelap: ikut Windows atau dipaksa.
#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Auto,
    Dark,
    Light,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum LookStyle {
    // Alias: nilai lama tetap diterima.
    #[default]
    #[serde(alias = "sequoia")]
    Classic,
    #[serde(alias = "tahoe")]
    Clear,
    #[serde(alias = "golden_gate", alias = "golden")]
    Frosted,
}

#[derive(Deserialize, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct Appearance {
    /// Gaya visual: "classic" (bawaan, kaca klasik) | "clear" (kaca bening) | "frosted" (kaca susu buram).
    pub look: LookStyle,
    /// Kunci lama `glass`: diterima, diabaikan.
    #[serde(rename = "glass")]
    pub _glass: IgnoredGlass,
    pub theme: Theme,
    pub backdrop: Backdrop,
    /// "auto" = warna bawaan sesuai terang/gelap; "#RRGGBB" = warna tetap (dengan `opacity`).
    pub color: Paint,
    /// Hanya dipakai dengan `color` tetap; None = 0.38.
    pub opacity: Option<f32>,
    /// "Glass transparency": 0 = bening, 0.5 = bawaan, 1 = pekat. Berlaku untuk bar dan menu.
    pub transparency: f32,
    /// "Reduce transparency": lapisan warna minimal 97%.
    pub reduce_transparency: bool,
    pub border_color: Paint,
    /// Garis tipis di tepi bawah bar; 0 = tanpa garis (Classic).
    pub border_opacity: f32,
    /// 0 = otomatis: 20% di bar gelap, 10% di bar terang (warna = warna teks).
    pub highlight_opacity: f32,
    /// Warna teks bar tanpa latar (`backdrop` efektif "none"); latar lain tidak terpengaruh.
    pub clear_text: ClearText,
}

/// Warna teks bar tanpa latar: ikut yang tampil di belakang bar, atau tetap putih/hitam.
#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum ClearText {
    #[default]
    Auto,
    White,
    Black,
}

impl Appearance {
    /// Latar bar setelah "auto" diterjemahkan sesuai gaya.
    pub fn effective_backdrop(&self) -> Backdrop {
        match (self.backdrop, self.look) {
            (Backdrop::Auto, LookStyle::Classic) => Backdrop::Acrylic,
            (Backdrop::Auto, _) => Backdrop::None,
            (b, _) => b,
        }
    }
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            look: LookStyle::Classic,
            _glass: IgnoredGlass,
            theme: Theme::Auto,
            backdrop: Backdrop::Auto,
            color: Paint::Auto,
            opacity: None,
            transparency: 0.5,
            reduce_transparency: false,
            border_color: Paint::Auto,
            border_opacity: 0.0,
            highlight_opacity: 0.0,
            clear_text: ClearText::Auto,
        }
    }
}

/// Bentuk pill; tiap gaya memakai bentuknya sendiri di semua keadaan.
#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum PillStyle {
    /// Menempel di tepi atas layar dengan "telinga" cekung.
    #[default]
    Notch,
    /// Pulau mengambang di tengah bar.
    Island,
    /// Seperti pulau, tapi tersembunyi saat diam: muncul hanya untuk musik, HUD, notifikasi, panel.
    Notification,
}

/// Tempat jam: di notch (bawaan) atau di bar kanan seperti biasa.
#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum ClockPlace {
    #[default]
    Notch,
    Bar,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(default, deny_unknown_fields)]
pub struct Pill {
    pub enabled: bool,
    pub media: bool,
    /// HUD volume di notch/pulau (bawaan mati; OSD Windows disembunyikan, bar tetap menampilkan ikon).
    pub volume: bool,
    pub notifications: bool,
    /// HUD saat charger dicolok/dicabut dan saat baterai melewati 20/10/5%.
    pub battery: bool,
    /// HUD saat kecerahan layar berubah.
    pub brightness: bool,
    /// HUD saat Caps Lock dinyalakan/dimatikan.
    pub caps_lock: bool,
    /// HUD "Copied" saat menyalin ke clipboard (tanpa membaca isi clipboard).
    pub copied: bool,
    /// Tab Timer di panel pill.
    pub timer: bool,
    /// Tab Clipboard (riwayat di RAM saja, hormati format pengecualian).
    pub clipboard: bool,
    /// Tab Shelf (rak referensi file sementara).
    pub shelf: bool,
    /// Tab System (CPU, memori, jaringan — hanya diukur saat tab terlihat).
    pub system: bool,
    /// Tab Calendar (kalender bulan penuh; hanya tanggal, tanpa acara dan tanpa jaringan).
    pub calendar: bool,
    /// Lirik tersinkron di pemutar pill (bawaan mati; bisa dinyalakan dari tombol pemutar).
    pub lyrics: bool,
    /// Sembunyikan OSD volume/kecerahan bawaan Windows selama wictop berjalan.
    pub hide_windows_osd: bool,
    /// Sembunyikan popup banner toast bawaan Windows selama wictop berjalan (notifikasi tetap masuk ke wictop).
    pub hide_windows_toasts: bool,
    pub style: PillStyle,
    /// Jam di notch: hanya berlaku untuk gaya "notch" yang aktif; selain itu jam tetap di bar.
    pub clock: ClockPlace,
    /// Buka panel dengan menyorot 200 ms; false = sorotan hanya membesarkan sedikit, klik membuka.
    pub open_on_hover: bool,
    pub color: Rgb,
    pub opacity: f32,
    pub rim_opacity: f32,
    pub island: Island,
    pub notch: Notch,
}

impl Pill {
    /// Jam benar-benar tampil di notch (bar utama menyembunyikan jamnya).
    pub fn clock_in_notch(&self) -> bool {
        self.enabled && self.style == PillStyle::Notch && self.clock == ClockPlace::Notch
    }
}

impl Default for Pill {
    fn default() -> Self {
        Self {
            enabled: true,
            media: true,
            volume: false,
            notifications: true,
            battery: true,
            brightness: false,
            caps_lock: true,
            copied: true,
            timer: true,
            clipboard: true,
            shelf: true,
            system: true,
            calendar: true,
            lyrics: false,
            hide_windows_osd: true,
            hide_windows_toasts: true,
            style: PillStyle::Notch,
            clock: ClockPlace::Notch,
            open_on_hover: true,
            color: Rgb(0, 0, 0),
            opacity: 1.0,
            rim_opacity: 0.13,
            island: Island::default(),
            notch: Notch::default(),
        }
    }
}

/// Ukuran satu keadaan pulau: semua sudut cembung.
#[derive(Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Rounded {
    pub width: f32,
    pub height: f32,
    pub radius: f32,
}

/// Ukuran satu keadaan notch. `width` termasuk kedua "telinga"; `below` = tinggi di bawah bar.
#[derive(Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Eared {
    pub width: f32,
    pub below: f32,
    pub ear: f32,
    pub bottom: f32,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct Island {
    pub idle: Rounded,
    pub media: Rounded,
    pub hud: Rounded,
    pub notice: Rounded,
    pub open: Rounded,
    /// Tambahan ukuran saat disorot.
    pub hover_width: f32,
    pub hover_height: f32,
}

impl Default for Island {
    fn default() -> Self {
        let r = |width, height, radius| Rounded {
            width,
            height,
            radius,
        };
        Self {
            idle: r(112.0, 22.0, 11.0),
            media: r(150.0, 22.0, 11.0),
            hud: r(176.0, 22.0, 11.0),
            notice: r(320.0, 54.0, 20.0),
            open: r(300.0, 150.0, 24.0),
            hover_width: 6.0,
            hover_height: 2.0,
        }
    }
}

#[derive(Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct Notch {
    pub idle: Eared,
    pub media: Eared,
    pub hud: Eared,
    pub notice: Eared,
    pub open: Eared,
    pub hover_width: f32,
    pub hover_height: f32,
}

impl Default for Notch {
    fn default() -> Self {
        let e = |width, below, ear, bottom| Eared {
            width,
            below,
            ear,
            bottom,
        };
        Self {
            idle: e(184.0, 0.0, 6.0, 9.0),
            media: e(208.0, 0.0, 6.0, 9.0),
            hud: e(220.0, 0.0, 6.0, 9.0),
            notice: e(344.0, 50.0, 12.0, 20.0),
            open: e(338.0, 122.0, 19.0, 24.0),
            hover_width: 6.0,
            hover_height: 2.0,
        }
    }
}

#[derive(Deserialize, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct Text {
    pub font: String,
    pub size: f32,
    /// "auto" (ikut latar bar), "white", "black", atau "#RRGGBB".
    pub color: Paint,
    /// None = 0.92 untuk teks putih, 0.85 untuk teks hitam.
    pub opacity: Option<f32>,
}

impl Default for Text {
    fn default() -> Self {
        Self {
            font: "Segoe UI Variable Text".into(),
            size: 13.5,
            color: Paint::Auto,
            opacity: None,
        }
    }
}

/// Item bar yang ditampilkan.
#[derive(Deserialize, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct Items {
    pub brand: bool,
    pub app_name: bool,
    pub input: bool,
    pub volume: bool,
    pub battery: bool,
    pub battery_percent: bool,
    pub wifi: bool,
    /// Ikon & panel Bluetooth di bar (bawaan mati).
    pub bluetooth: bool,
    /// Visibilitas ikon Focus di bar: "always" | "when_active" (bawaan) | "off".
    pub focus: FocusVisibility,
    /// Ikon & panel Cuaca di bar (memakai internet Open-Meteo; bawaan mati).
    pub weather: bool,
    /// Baris lirik di bar saat lagu diputar (bawaan mati).
    pub lyrics: bool,
    /// Ikon tray aplikasi latar belakang: "hidden" (bawaan, lewat klik kanan Control Center) | "grouped" (tombol » di bar).
    pub tray_icons: TrayMode,
    pub search: bool,
    pub control_center: bool,
    /// Titik privasi saat kamera (hijau) atau mikrofon (oranye) dipakai.
    pub privacy: bool,
    pub clock: bool,
    /// Judul menu aplikasi (File, Edit, View, ...) setelah nama aplikasi.
    pub app_menus: bool,
    /// Isi badge bahasa input: kode negara ("A" untuk US) atau kode bahasa.
    pub input_label: InputLabel,
    /// Urutan item status yang bisa dipindah (Ctrl+drag): input, volume, battery, wifi, search.
    pub order: Vec<String>,
    /// Sel statistik sistem di bar (bawaan mati; hanya diukur 1 Hz saat aktif & bar terlihat).
    pub stats_cpu: bool,
    pub stats_mem: bool,
    pub stats_disk: bool,
    pub stats_net: bool,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum TrayMode {
    Hidden,
    #[default]
    Grouped,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum FocusVisibility {
    Always,
    #[default]
    WhenActive,
    Off,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum InputLabel {
    #[default]
    Country,
    Language,
}

impl Default for Items {
    fn default() -> Self {
        Self {
            brand: true,
            app_name: true,
            input: true,
            volume: true,
            battery: true,
            battery_percent: false,
            wifi: true,
            bluetooth: false,
            focus: FocusVisibility::WhenActive,
            weather: false,
            lyrics: false,
            tray_icons: TrayMode::Grouped,
            search: true,
            control_center: true,
            privacy: true,
            clock: true,
            app_menus: true,
            input_label: InputLabel::Country,
            order: Vec::new(),
            stats_cpu: false,
            stats_mem: false,
            stats_disk: false,
            stats_net: false,
        }
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Clock {
    pub format: String,
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            format: "%a %d %b  %H:%M".into(),
        }
    }
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum TempUnit {
    #[default]
    C,
    F,
}

/// Konfirmasi Restart / Shut Down / Log Out (alert kaca di tengah layar).
#[derive(Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct Power {
    /// false = langsung jalankan tanpa alert.
    pub confirm: bool,
    /// Hitung mundur otomatis (detik); habis = aksi dijalankan. 0 = tanpa hitung mundur.
    pub confirm_timeout_s: u32,
}

impl Default for Power {
    fn default() -> Self {
        Self {
            confirm: true,
            confirm_timeout_s: 60,
        }
    }
}

/// Pemakaian alat AI dari log lokal (`[ai]`). Mati bawaan; tanpa jaringan dan tanpa kredensial.
#[derive(Deserialize, Clone, PartialEq, Eq, Debug, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Ai {
    /// Nyalakan pembaca log (ikon robot membuka panel "AI Usage").
    pub enabled: bool,
    /// Tampilkan angka kecil (token blok 5 jam yang aktif) di sebelah ikon.
    pub show_in_bar: bool,
    /// Akar profil tambahan (mis. `\\wsl.localhost\<distro>\home\<user>`); akar WSL hanya dibaca bila WSL
    /// sedang berjalan (tidak pernah dibangunkan).
    pub extra_roots: Vec<String>,
}

/// Susunan Pusat Kontrol Clear/Frosted (diubah lewat "Edit Controls"). Nilai yang salah
/// (id tak dikenal, kembar, jumlah salah) jatuh ke bawaan; lihat `bar::cc_layout`.
#[derive(Deserialize, Clone, PartialEq, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct ControlCenter {
    /// Tiga kapsul kolom kiri.
    pub capsules: Vec<String>,
    /// Kapsul keempat (di bawah Now Playing).
    pub focus_slot: String,
    /// Empat tombol bulat.
    pub circles: Vec<String>,
    /// Slider yang tampil (0..2): "display", "sound".
    pub sliders: Vec<String>,
    /// Tampilkan Now Playing.
    pub media: bool,
}

impl Default for ControlCenter {
    fn default() -> Self {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect();
        Self {
            capsules: s(&["wifi", "bluetooth", "airplane"]),
            focus_slot: "focus".into(),
            circles: s(&["task_view", "mirror", "dark_mode", "screenshot"]),
            sliders: s(&["display", "sound"]),
            media: true,
        }
    }
}

/// Sudut layar membulat: overlay hitam kecil di keempat sudut tiap monitor (tembus klik).
#[derive(Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct Corners {
    pub enabled: bool,
    /// Radius dalam piksel logis (diskalakan DPI tiap monitor), dibatasi `CORNER_RADIUS_RANGE`.
    pub radius: u32,
    /// Perilaku di monitor yang sedang menampilkan aplikasi/game fullscreen.
    pub fullscreen: CornerFullscreen,
}

pub const CORNER_RADIUS_RANGE: (u32, u32) = (2, 48);

impl Corners {
    /// Radius yang dipakai (piksel logis, sudah dibatasi).
    pub fn radius_logical(&self) -> u32 {
        self.radius
            .clamp(CORNER_RADIUS_RANGE.0, CORNER_RADIUS_RANGE.1)
    }
}

impl Default for Corners {
    fn default() -> Self {
        Self {
            enabled: false,
            radius: 12,
            fullscreen: CornerFullscreen::Hide,
        }
    }
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum CornerFullscreen {
    /// Sembunyikan sudut di monitor itu (game tetap bisa memakai independent flip/VRR).
    Hide,
    /// Tetap tampil di atas aplikasi fullscreen.
    Keep,
}

/// Sapaan "hello" saat wictop mulai; sekaligus penutup loading (bar muncul setelahnya).
#[derive(Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct Startup {
    /// Tampilkan sapaan di notch lalu munculkan bar sekaligus. Hanya jika `[pill] enabled = true`.
    pub hello: bool,
    /// Lama sapaan (ms), dibatasi 1200..8000. Dengan "Animation effects" Windows mati: 700 ms tanpa jejak.
    pub hello_duration_ms: u32,
}

impl Default for Startup {
    fn default() -> Self {
        Self {
            hello: true,
            hello_duration_ms: 3200,
        }
    }
}

#[derive(Deserialize, Clone)]
#[serde(default, deny_unknown_fields)]
pub struct Weather {
    /// Nama kota yang ditampilkan di panel Cuaca (tanpa izin lokasi Windows).
    pub city: String,
    pub lat: f64,
    pub lon: f64,
    /// Satuan suhu: "c" | "f".
    pub unit: TempUnit,
    /// Ikon berwarna di panel Cuaca (bawaan true).
    pub colored_icons: bool,
    /// Lokasi yang baru dipakai (maks 5, terbaru dulu), dikelola panel Cuaca: "Nama|lat|lon".
    /// Entri rusak diabaikan saat dibaca.
    pub recent: Vec<String>,
}

impl Default for Weather {
    fn default() -> Self {
        Self {
            city: "Jakarta".into(),
            lat: -6.2088,
            lon: 106.8456,
            unit: TempUnit::C,
            colored_icons: true,
            recent: Vec::new(),
        }
    }
}

#[derive(Deserialize, Clone, Copy, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Lyrics {
    /// Ambil lirik daring dari LRCLIB saat file .lrc lokal tidak ada (bawaan mati).
    pub online: bool,
}

/// Warna "#RRGGBB".
#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(try_from = "String")]
pub struct Rgb(pub u8, pub u8, pub u8);

impl TryFrom<String> for Rgb {
    type Error = String;

    fn try_from(s: String) -> Result<Self, String> {
        let bad = || format!("warna harus \"#RRGGBB\", bukan \"{s}\"");
        let hex = s
            .strip_prefix('#')
            .filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()));
        let n = u32::from_str_radix(hex.ok_or_else(bad)?, 16).map_err(|_| bad())?;
        Ok(Rgb((n >> 16) as u8, (n >> 8) as u8, n as u8))
    }
}

/// "auto" atau warna tetap ("#RRGGBB", "white", "black").
#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(try_from = "String")]
pub enum Paint {
    #[default]
    Auto,
    Fixed(Rgb),
}

impl TryFrom<String> for Paint {
    type Error = String;

    fn try_from(s: String) -> Result<Self, String> {
        Ok(match s.to_ascii_lowercase().as_str() {
            "auto" => Paint::Auto,
            "white" => Paint::Fixed(Rgb(255, 255, 255)),
            "black" => Paint::Fixed(Rgb(0, 0, 0)),
            _ => Paint::Fixed(Rgb::try_from(s).map_err(|e| format!("{e} atau \"auto\""))?),
        })
    }
}

/// Warna sorotan baris menu.
#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(try_from = "String")]
pub enum Highlight {
    /// Biru bawaan.
    #[default]
    Blue,
    /// Warna aksen Windows.
    Accent,
    Fixed(Rgb),
}

impl TryFrom<String> for Highlight {
    type Error = String;

    fn try_from(s: String) -> Result<Self, String> {
        Ok(match s.to_ascii_lowercase().as_str() {
            "blue" => Highlight::Blue,
            "accent" => Highlight::Accent,
            _ => Highlight::Fixed(
                Rgb::try_from(s).map_err(|e| format!("{e}, \"blue\", atau \"accent\""))?,
            ),
        })
    }
}

/// Menu dropdown (logo, nama aplikasi, File/Edit/..., bahasa input, volume). Angka bawaan = Classic.
#[derive(Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct Menu {
    pub highlight: Highlight,
    /// Blur latar belakang (DWM). false = lapisan warna saja.
    pub blur: bool,
    pub shadow: bool,
    pub radius: f32,
    pub row_height: f32,
    pub font_size: f32,
}

impl Default for Menu {
    fn default() -> Self {
        Self {
            highlight: Highlight::Blue,
            blur: true,
            shadow: true,
            radius: 6.0,
            row_height: 22.0,
            font_size: 13.0,
        }
    }
}

impl Config {
    pub(crate) fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    pub fn path() -> PathBuf {
        crate::persist::config_path()
    }

    /// Err berisi pesan untuk ditampilkan; pemanggil memutuskan konfigurasi cadangan.
    pub fn load() -> Result<Self, String> {
        let path = Self::path();
        match fs::read_to_string(&path) {
            Ok(text) => Self::parse(&text).map_err(|e| format!("{}\n\n{e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // Folder tak bisa ditulis: dicoba di %APPDATA%\wictop; gagal pun tetap jalan dengan bawaan.
                let _ = crate::persist::save_config(DEFAULT);
                Ok(Self::default())
            }
            Err(e) => Err(format!("{}\n\n{e}", path.display())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_windows_below_defaults_on_and_parses_off() {
        assert!(Config::default().bar.keep_windows_below);
        assert!(Config::parse(DEFAULT).unwrap().bar.keep_windows_below);
        let off = DEFAULT.replace("keep_windows_below = true", "keep_windows_below = false");
        assert!(!Config::parse(&off).unwrap().bar.keep_windows_below);
    }

    #[test]
    fn default_file_parses() {
        let c = Config::parse(DEFAULT).unwrap();
        let d = Config::default();
        assert_eq!(c.bar.height, d.bar.height);
        assert_eq!(c.bar.inset_right, d.bar.inset_right);
        assert_eq!(c.bar.logo, d.bar.logo);
        assert_eq!(c.bar.logo_path, d.bar.logo_path);
        assert_eq!(c.appearance.backdrop, Backdrop::Auto);
        assert_eq!(c.appearance.effective_backdrop(), Backdrop::Acrylic);
        assert_eq!(c.appearance.theme, Theme::Auto);
        assert_eq!(c.appearance.color, Paint::Auto);
        assert_eq!(c.appearance.opacity, None);
        assert_eq!(c.appearance.transparency, d.appearance.transparency);
        assert_eq!(c.appearance.border_opacity, d.appearance.border_opacity);
        assert_eq!((c.text.size, c.text.opacity), (d.text.size, d.text.opacity));
        assert_eq!(c.text.color, Paint::Auto);
        assert_eq!(c.clock.format, d.clock.format);
        assert!(c.items.clock && !c.items.battery_percent && c.items.app_menus);
        assert_eq!(c.items.input_label, InputLabel::Country);
        assert_eq!(c.menu, d.menu);
    }

    #[test]
    fn looks_and_auto_backdrop() {
        for (txt, look, bd) in [
            ("classic", LookStyle::Classic, Backdrop::Acrylic),
            ("clear", LookStyle::Clear, Backdrop::None),
            ("frosted", LookStyle::Frosted, Backdrop::None),
        ] {
            let c = Config::parse(&format!("[appearance]\nlook = \"{txt}\"\n")).unwrap();
            assert_eq!(c.appearance.look, look);
            assert_eq!(c.appearance.effective_backdrop(), bd);
        }
        let forced = "[appearance]\nlook = \"clear\"\nbackdrop = \"acrylic\"\n";
        let c = Config::parse(forced).unwrap();
        assert_eq!(c.appearance.effective_backdrop(), Backdrop::Acrylic);
    }

    #[test]
    fn old_look_values_still_parse() {
        for (old, look) in [
            ("sequoia", LookStyle::Classic),
            ("tahoe", LookStyle::Clear),
            ("golden_gate", LookStyle::Frosted),
            ("golden", LookStyle::Frosted),
        ] {
            let c = Config::parse(&format!("[appearance]\nlook = \"{old}\"\n")).unwrap();
            assert_eq!(c.appearance.look, look, "{old}");
        }
    }

    #[test]
    fn old_file_still_loads() {
        let old = "[bar]\nheight = 28\nmargin_top = 0\nmargin_side = 0\nrounded = false\n\
                   [appearance]\nbackdrop = \"acrylic\"\ncolor = \"#141418\"\nopacity = 0.55\n\
                   border_color = \"#FFFFFF\"\nborder_opacity = 0.10\n\
                   [pill]\nenabled = true\nmedia = true\nvolume = true\nnotifications = true\n\
                   [text]\nfont = \"Segoe UI Variable Text\"\nsize = 13.0\ncolor = \"#F5F5F7\"\n\
                   [clock]\nformat = \"%a %d %b  %H:%M\"\n";
        let c = Config::parse(old).unwrap();
        assert_eq!((c.bar.height, c.text.opacity), (28, None));
        assert_eq!(c.appearance.color, Paint::Fixed(Rgb(0x14, 0x14, 0x18)));
        assert_eq!(c.appearance.opacity, Some(0.55));
        assert_eq!(c.text.color, Paint::Fixed(Rgb(0xF5, 0xF5, 0xF7)));
        assert!(c.items.wifi && c.items.app_menus);
        // config.toml bawaan versi sebelumnya (dengan [items] dan highlight_*) juga tetap terbaca.
        let previous = "[bar]\ninset_left = 6.0\ninset_right = 10.0\nhighlight_radius = 3.0\n\
                        [appearance]\nbackdrop = \"acrylic\"\ncolor = \"#141414\"\nopacity = 0.38\n\
                        border_color = \"#FFFFFF\"\nborder_opacity = 0.10\nhighlight_opacity = 0.0\n\
                        [text]\ncolor = \"#FFFFFF\"\nopacity = 0.92\n\
                        [items]\nbrand = true\nbattery_percent = false\n";
        let c = Config::parse(previous).unwrap();
        assert_eq!(c.text.opacity, Some(0.92));
        assert_eq!(c.appearance.border_opacity, 0.10);
    }

    #[test]
    fn paints_and_highlights() {
        let p = |s: &str| Paint::try_from(s.to_string());
        assert_eq!(p("auto"), Ok(Paint::Auto));
        assert_eq!(p("White"), Ok(Paint::Fixed(Rgb(255, 255, 255))));
        assert_eq!(p("black"), Ok(Paint::Fixed(Rgb(0, 0, 0))));
        assert_eq!(p("#102030"), Ok(Paint::Fixed(Rgb(0x10, 0x20, 0x30))));
        assert!(p("grey").is_err());
        let h = |s: &str| Highlight::try_from(s.to_string());
        assert_eq!(h("blue"), Ok(Highlight::Blue));
        assert_eq!(h("accent"), Ok(Highlight::Accent));
        assert_eq!(h("#FF0000"), Ok(Highlight::Fixed(Rgb(255, 0, 0))));
        assert!(h("red").is_err());
        let c = Config::parse("[menu]\nhighlight = \"accent\"\nrow_height = 24").unwrap();
        assert_eq!(
            (c.menu.highlight, c.menu.row_height),
            (Highlight::Accent, 24.0)
        );
        assert!(c.menu.blur && c.menu.radius == 6.0);
        assert!(Config::parse("[appearance]\ntheme = \"sepia\"").is_err());
        assert!(Config::parse("[menu]\nrows = 3").is_err());
    }

    #[test]
    fn default_file_matches_pill_defaults() {
        let c = Config::parse(DEFAULT).unwrap();
        let d = Pill::default();
        assert_eq!(c.pill.style, PillStyle::Notch);
        assert!(c.pill.open_on_hover && c.pill.battery);
        assert_eq!((c.pill.color, c.pill.opacity), (d.color, d.opacity));
        assert_eq!(c.pill.rim_opacity, d.rim_opacity);
        assert_eq!(c.pill.island, d.island);
        assert_eq!(c.pill.notch, d.notch);
    }

    #[test]
    fn clock_goes_to_notch_only_for_visible_notch() {
        // Config lama tanpa kunci `clock` tetap terbaca: bawaan notch.
        let c = Config::parse("[pill]\nstyle = \"notch\"").unwrap();
        assert_eq!(c.pill.clock, ClockPlace::Notch);
        assert!(c.pill.clock_in_notch());
        assert!(!Config::parse("[pill]\nclock = \"bar\"")
            .unwrap()
            .pill
            .clock_in_notch());
        assert!(!Config::parse("[pill]\nstyle = \"island\"")
            .unwrap()
            .pill
            .clock_in_notch());
        assert!(!Config::parse("[pill]\nstyle = \"notification\"")
            .unwrap()
            .pill
            .clock_in_notch());
        assert!(!Config::parse("[pill]\nenabled = false")
            .unwrap()
            .pill
            .clock_in_notch());
        assert!(Config::parse("[pill]\nclock = \"wall\"").is_err());
        assert_eq!(
            Config::parse(DEFAULT).unwrap().pill.clock,
            ClockPlace::Notch
        );
    }

    #[test]
    fn pill_tables_are_partial() {
        let c = Config::parse(
            "[pill]\nstyle = \"notification\"\n[pill.island]\nidle = { width = 120, height = 24, radius = 12 }",
        )
        .unwrap();
        assert_eq!(c.pill.style, PillStyle::Notification);
        assert_eq!(c.pill.island.idle.width, 120.0);
        assert_eq!(c.pill.island.open, Island::default().open);
        assert!(Config::parse("[pill]\nstyle = \"auto\"").is_err());
        // Ukuran satu keadaan harus lengkap supaya tidak diam-diam memakai angka keadaan lain.
        assert!(Config::parse("[pill.notch]\nidle = { width = 200 }").is_err());
    }

    #[test]
    fn startup_hello_defaults_and_overrides() {
        let d = Config::parse("").unwrap().startup;
        assert!(d.hello && d.hello_duration_ms == 3200);
        let c = Config::parse("[startup]\nhello = false\nhello_duration_ms = 2000").unwrap();
        assert!(!c.startup.hello && c.startup.hello_duration_ms == 2000);
        assert!(Config::parse("[startup]\nhelo = true").is_err());
    }

    #[test]
    fn custom_logo_path_defaults_empty_and_parses() {
        assert_eq!(Config::default().bar.logo_path, "");
        let c = Config::parse("[bar]\nlogo_path = 'C:\\Pics\\a.png'").unwrap();
        assert_eq!(c.bar.logo_path, "C:\\Pics\\a.png");
    }

    #[test]
    fn windows_logo_is_the_default_and_wictop_still_selectable() {
        assert_eq!(Config::default().bar.logo, Logo::Windows);
        let c = Config::parse("[bar]\nlogo = \"wictop\"").unwrap();
        assert_eq!(c.bar.logo, Logo::Wictop);
    }

    #[test]
    fn ai_section_is_off_by_default_and_parses() {
        let d = Config::default().ai;
        assert!(!d.enabled && !d.show_in_bar && d.extra_roots.is_empty());
        assert_eq!(Config::parse(DEFAULT).unwrap().ai, d);
        let c = Config::parse(
            "[ai]\nenabled = true\nshow_in_bar = true\nextra_roots = ['\\\\wsl.localhost\\Ubuntu\\home\\u']",
        )
        .unwrap();
        assert!(c.ai.enabled && c.ai.show_in_bar);
        assert_eq!(
            c.ai.extra_roots,
            vec![r"\\wsl.localhost\Ubuntu\home\u".to_string()]
        );
        assert!(Config::parse("[ai]\nenable = true").is_err());
    }

    #[test]
    fn control_center_section_defaults_and_rejects_unknown_keys() {
        let d = Config::parse("").unwrap().control_center;
        assert_eq!(d, ControlCenter::default());
        assert_eq!(Config::parse(DEFAULT).unwrap().control_center, d);
        let c = Config::parse("[control_center]\nmedia = false\nsliders = [\"sound\"]").unwrap();
        assert!(!c.control_center.media);
        assert_eq!(c.control_center.sliders, vec!["sound".to_string()]);
        assert!(Config::parse("[control_center]\nmediaa = true").is_err());
    }

    #[test]
    fn power_confirm_defaults_and_overrides() {
        let d = Config::parse("").unwrap().power;
        assert!(d.confirm && d.confirm_timeout_s == 60);
        let c = Config::parse("[power]\nconfirm = false\nconfirm_timeout_s = 0").unwrap();
        assert!(!c.power.confirm && c.power.confirm_timeout_s == 0);
        assert!(Config::parse("[power]\nconfirmm = true").is_err());
    }

    #[test]
    fn hud_volume_and_brightness_are_off_by_default() {
        let c = Config::parse("").unwrap();
        assert!(!c.pill.volume && !c.pill.brightness);
        assert!(c.pill.notifications && c.pill.battery);
    }

    #[test]
    fn partial_file_keeps_defaults() {
        let c = Config::parse("[bar]\nheight = 40").unwrap();
        assert_eq!((c.bar.height, c.bar.margin_top), (40, 0));
    }

    #[test]
    fn bad_color_and_unknown_key_are_errors() {
        assert!(Config::parse("[appearance]\ncolor = \"red\"").is_err());
        assert!(Config::parse("[appearance]\ncolor = \"#+12345\"").is_err());
        assert!(Config::parse("[bar]\nheigth = 40").is_err());
    }

    #[test]
    fn old_glass_key_is_accepted_and_ignored() {
        for v in ["\"classic\"", "\"glass\"", "\"anything\""] {
            let c = Config::parse(&format!("[appearance]\nglass = {v}\nlook = \"clear\"")).unwrap();
            assert_eq!(c.appearance.look, LookStyle::Clear);
        }
    }

    #[test]
    fn empty_or_broken_text_never_panics() {
        // Kosong = semua bawaan.
        assert!(Config::parse("").is_ok());
        // Terpotong / rusak = Err (pemanggil memakai bawaan), bukan panic.
        for bad in [
            "[bar\nheight =",
            "[bar]\nheight = \"x\"",
            "\u{0}\u{1}",
            "[appearance]\ncolor = ",
        ] {
            assert!(Config::parse(bad).is_err(), "{bad:?}");
            let _ = Config::parse(bad).unwrap_or_default();
        }
    }
}
