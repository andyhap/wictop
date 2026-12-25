# Modul bar (`src/bar/`)

**Tujuan.** Jendela bar `WictopBar`: AppBar, latar, gambar, input, menu, dan semua sumber data bar.
Satu thread UI; semuanya digerakkan pesan/event (lihat [../arsitektur.md](../arsitektur.md)).

## Berkas

| Berkas | Isi |
|---|---|
| `mod.rs` | struct `Bar`, window proc, `place()` (AppBar + z-order), `apply`/`reload`, auto-hide, fullscreen, penahan jendela, klik, menu terbuka, tag zona |
| `layout.rs` | tata letak dan hit test, **murni**. Kiri: logo, nama aplikasi, judul menu; tengah: ruang pill; kanan: bahasa input, volume, baterai, Wi-Fi, ikon robot AI (slot `Item::Search`, kunci config `search`; bawaan tepat di kanan ikon Background Apps), pusat kontrol, jam. Nama dipotong, judul menu disembunyikan dari belakang, item kanan dari paling kiri bila tak muat |
| `paint.rs` | gambar bar, sorotan, teks, ikon (`Fonts`, `Frame`, `View`). Ikon robot AI (`ai_robot`) vektor D2D: kepala kotak membulat bergaris 1.3 pt, dua mata, antena; warna ikut teks bar. Klik membuka panel AI Usage ([ai-usage.md](ai-usage.md)); `View.ai_bar` menambah angka kecil di slot saat `[ai] show_in_bar` |
| `menus.rs` | isi menu bar (label Inggris) dan aksinya (`Action`, `Builder`); menu dibangun saat dibuka, aksi dijalankan setelah menu tertutup |
| `appmenu.rs` | judul menu aplikasi: (1) menu Win32 asli (`GetMenu`, `WM_INITMENU` di thread lain dengan batas 400 ms, pilihan = `WM_COMMAND`); (2) tabel per aplikasi dengan kombinasi tombol; (3) menu Window selalu dari wictop |
| `app.rs` | nama aplikasi aktif dan hook WinEvent (`hook`, `watch_moves`); urutan nama: AppUserModelID → FileDescription → nama exe; kelas shell dikenali |
| `clock.rs` | format jam ala strftime (nama hari/bulan dari bahasa Windows); `split` memecah format jadi tanggal + jam untuk notch |
| `keyboard.rs`, `volume.rs`, `battery.rs`, `network.rs`, `privacy.rs`, `stats.rs` | item status: bahasa input, volume (roda mouse), baterai (`WM_POWERBROADCAST`), Wi-Fi/kabel (thread tidur sampai event; sinyal dari profil koneksi WinRT, bukan WLAN, karena 24H2 menolak WLAN tanpa izin lokasi), titik privasi (registry notify), sel CPU/MEM/SSD/jaringan (1 Hz hanya saat aktif dan bar terlihat) |
| `secondary.rs` | `EdgeTrigger` (`WictopEdge`, strip 1 px tak terlihat saat bar tersembunyi) dan `SecondaryBar` (`WictopBarSecondary`, satu per monitor non-utama bila `all_monitors`; AppBar, DPI, backdrop sendiri) |
| `logo.rs` | logo kustom `[bar] logo_path`: decode WIC sekali saat path berubah (`sync`, dari `run`/`reload`), skala ke kotak 64 px dengan aspek terjaga, simpan piksel PBGRA. Murni: `extension_ok`, `size_ok`, `fit_size`, `fit_rect`. Gagal apa pun = logo bawaan, tanpa log (path tidak dicatat). `paint.rs::custom_logo` menggambar warna asli aspect-fit di kotak 15 pt dan membuat bitmap D2D kecil per gambar (tak terikat satu perangkat) |
| `clamp.rs` | penahan jendela (keputusan murni `clamp_top`, `rate_ok`) |
| `panels.rs`, `panels/preview.rs` | panel status (lihat [menu-panel.md](menu-panel.md), [pusat-kontrol.md](pusat-kontrol.md)) dan pratinjau offscreen |
| `cc_layout.rs`, `wifi.rs`, `bluetooth.rs` | lihat [pusat-kontrol.md](pusat-kontrol.md) dan [jaringan-bluetooth.md](jaringan-bluetooth.md) |

## Aliran data

Sumber data (thread/event) → `Notify.post` → window proc bar → mutasi `Cell/RefCell` → `paint`/`place`.
Config disimpan di `Bar.config: RefCell<Config>`; muat ulang penuh lewat `Bar::reload` (`apply`).
Klik bar → `menu_bar_click` → menu atau panel; saat menu terbuka, menyorot judul lain meminta bar berganti
menu (`WM_MENU_ZONE`/`WM_MENU_BAR`/`WM_MENU_TRAVEL`). Kombinasi tombol untuk aplikasi lain hanya dikirim
setelah aplikasi itu di depan dan semua tombol fisik dilepas (maks 40 × 25 ms, `TIMER_DELIVER`).

## Invarian dan jebakan

- **z-order**: jangan panggil `SetWindowPos(HWND_TOPMOST)` pada bar yang sudah topmost di luar transisi
  nyata (`place_flags`); itu penyebab halo. Bar/edge/sekunder harus `MA_NOACTIVATE`.
- AppBar dilepas di semua jalur keluar (`appbar::release`), termasuk panic hook.
- Aksi menu tidak pernah menutup desktop/taskbar (`is_shell`, `SHELL_CLASSES`).
- Item kanan/kiri tidak boleh masuk ruang tengah pill.
- Fullscreen: satu jalur `set_fullscreen`; jangan menyetel flag di tempat lain
  ([../arsitektur.md](../arsitektur.md#4-deteksi-fullscreen-srcfullscreenrs-barset_fullscreen)).
- Penyimpanan dari panel terbuka memakai pesan ringan, bukan `reload`, supaya panel tidak terganggu.

## Tes

Tes murni berada di berkas yang sama (`layout`, `clock`, `cc_layout`, `clamp`, `appmenu`, `place_tests` di
`mod.rs`). Tes render offscreen: [../pengembangan.md](../pengembangan.md).

## Batas yang diketahui

Bar monitor sekunder turun di bawah aplikasi fullscreen di monitornya sendiri (`Bar::sync_secondary_fullscreen`,
[../arsitektur.md](../arsitektur.md#4-deteksi-fullscreen-srcfullscreenrs-barset_fullscreen)); batas lain:
[../batasan.md](../batasan.md#bar-dan-fullscreen).
