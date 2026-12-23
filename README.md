# wictop

Menu bar dan notch/pill ringan untuk Windows 11, gaya macOS, ditulis dengan Rust, Win32,
Direct2D, dan DirectComposition (tanpa WebView). Satu proses kecil: bar di tepi atas yang mereservasi ruang
sebagai AppBar, dengan notch ala Dynamic Island di tengahnya. Dipakai pribadi.

## Fitur utama

- Menu bar: logo, nama aplikasi aktif, judul menu aplikasi, bahasa input, volume, baterai, Wi-Fi, jam.
- Notch/island: musik (SMTC), HUD, notifikasi, panel dengan tab Timer, Clipboard, Shelf, System, lirik.
- Tiga gaya kaca: Sequoia, Tahoe (Liquid Glass), Golden Gate.
- Panel status: Wi-Fi, Bluetooth, Pusat Kontrol (bisa disunting), Cuaca, Pusat Notifikasi, Suara, Baterai, Focus.
- Settings bawaan (jendela Direct2D) dengan penerapan langsung.

## Persyaratan

Windows 11 (x64). Build dari WSL/Linux memakai nix (lihat `build.sh`); di Windows cukup rustup
(target `x86_64-pc-windows-gnu` sudah dicoba; MSVC belum).

## Build dan jalankan

    ./build.sh                                        # release; hasil: target/x86_64-pc-windows-gnu/release/wictop.exe
    ./build.sh clippy --release --all-targets -- -D warnings
    ./build.sh test --release
    cargo build --release                             # native di Windows (belum pernah dicoba dengan MSVC)

Salin `wictop.exe` ke folder tetap lalu jalankan. Perintah:

    wictop                    # mulai
    wictop --quit             # minta instance yang jalan menutup diri
    wictop --autostart on|off # jalankan saat login (HKCU\...\Run, tanpa admin)

## Config

`config.toml` dibuat di sebelah exe (atau di `%APPDATA%\wictop` bila folder exe tak bisa ditulis). Semua
kunci opsional; perubahan dari Settings berlaku langsung, perubahan manual lewat logo > wictop >
"Reload Config".

```toml
[bar]
height = 30

[appearance]
look = "tahoe"      # "sequoia" | "tahoe" | "golden_gate"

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
[docs/arsitektur.md](docs/arsitektur.md). Pengembangan: [docs/pengembangan.md](docs/pengembangan.md). Status dan batas:
[docs/status.md](docs/status.md) (banyak perilaku Win32 belum teruji langsung di desktop).

## Pemakaian pribadi dan asal kode

Repo ini untuk pemakaian pribadi: jangan dipublikasikan atau dibagikan, termasuk exe-nya. Kodenya
ditulis sendiri.
