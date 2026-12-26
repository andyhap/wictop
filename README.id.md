<p align="center">
  <img src="assets/logo.png" width="128" alt="Ikon wictop">
</p>

<h1 align="center">wictop</h1>

<p align="center">
  <a href="https://github.com/andyhap/wictop/releases/latest"><img src="https://img.shields.io/github/v/release/andyhap/wictop?label=version" alt="Versi terbaru"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="Lisensi MIT"></a>
  <img src="https://img.shields.io/badge/built%20with-Rust-orange?logo=rust" alt="Dibangun dengan Rust">
  <img src="https://img.shields.io/badge/UI-Win32%20%2B%20Direct2D-555" alt="Win32 dan Direct2D">
  <img src="https://img.shields.io/badge/platform-Windows%2011%20x64-0078D4" alt="Windows 11 x64">
</p>

<p align="center"><a href="README.md">English</a> · Bahasa Indonesia</p>

Menu bar dan notch/island ringan untuk Windows 11, terinspirasi tampilan macOS. Ditulis dengan Rust, Win32,
Direct2D, dan DirectComposition (tanpa WebView). Satu proses kecil: bar di tepi atas yang mereservasi ruang
sebagai AppBar, dengan notch/island di tengahnya.

## Fitur utama

- Menu bar: logo, nama aplikasi aktif, judul menu aplikasi, bahasa input, volume, baterai, Wi-Fi, jam.
- Notch/island: musik (SMTC), HUD, notifikasi, panel dengan tab Timer, Clipboard, Shelf, System, lirik.
- Tiga gaya kaca: Classic, Clear, Frosted.
- Panel status: Wi-Fi, Bluetooth, Pusat Kontrol (bisa disunting), Cuaca, Pusat Notifikasi, Suara, Baterai, Focus.
- Settings bawaan (jendela Direct2D) dengan penerapan langsung.

## Pasang

Unduh `wictop-setup.exe` dari [GitHub Releases](https://github.com/andyhap/wictop/releases) lalu jalankan.
Pemasang tidak ditandatangani, jadi SmartScreen bisa memperingatkan: pilih **More info** > **Run anyway**.
Pemasangan hanya untuk pengguna saat ini, tanpa hak admin ([docs/installer.md](docs/installer.md)).

## Persyaratan

Windows 11 (x64). Untuk membangun sendiri: dari WSL/Linux memakai nix (lihat `build.sh`); di Windows cukup rustup
(target `x86_64-pc-windows-gnu`; MSVC belum didukung).

## Build dan jalankan

    ./build.sh                                        # release; hasil: target/x86_64-pc-windows-gnu/release/wictop.exe
    ./build.sh clippy --release --all-targets -- -D warnings
    ./build.sh test --release
    cargo build --release                             # native di Windows (target gnu)

Tanpa pemasang: salin `wictop.exe` ke folder tetap lalu jalankan. Perintah:

    wictop                    # mulai
    wictop --quit             # minta instance yang jalan menutup diri
    wictop --autostart on|off # jalankan saat login (HKCU\...\Run, tanpa admin)
    wictop --autostart high   # startup prioritas tinggi (scheduled task saat login, tanpa admin)

## Config

`config.toml` dibuat di sebelah exe (atau di `%APPDATA%\wictop` bila folder exe tak bisa ditulis). Semua
kunci opsional; perubahan dari Settings berlaku langsung, perubahan manual lewat logo > wictop >
"Reload Config".

```toml
[bar]
height = 30

[appearance]
look = "clear"      # "classic" | "clear" | "frosted"

[pill]
style = "island"    # "notch" | "island" | "notification"
```

Referensi lengkap: [docs/config.md](docs/config.md).

## Perilaku penting

- Bar mendaftar sebagai AppBar `ABE_TOP` per monitor dan dilepas di setiap jalur keluar; taskbar bawah tidak disentuh.
- Instance tunggal (named mutex).
- Hemat idle: digerakkan event, tanpa loop render; timer hanya hidup selama ada yang bergerak.
- Fullscreen: notch dan bar mundur hanya untuk aplikasi fullscreen sungguhan di monitor utama.
- Jendela yang puncaknya tertinggal di balik bar diturunkan (`[bar] keep_windows_below`, bisa dimatikan).

## Dokumentasi

Indeks: [docs/README.md](docs/README.md). Panduan fitur: [docs/fitur.md](docs/fitur.md). Arsitektur:
[docs/arsitektur.md](docs/arsitektur.md). Pengembangan: [docs/pengembangan.md](docs/pengembangan.md). Batas yang diketahui:
[docs/batasan.md](docs/batasan.md).

## Lisensi

MIT, lihat [LICENSE](LICENSE).

wictop adalah proyek independen dan tidak berafiliasi dengan atau didukung oleh Apple maupun Microsoft. macOS dan Windows adalah merek dagang milik pemiliknya masing-masing.
