# Panduan pengembangan

## Build dan cek

Target: `x86_64-pc-windows-gnu`, dilintas-kompilasi dari WSL/NixOS lewat `build.sh` (toolchain nix dibuat
sekali di `.toolchain/`; `build.sh` mengatur `PATH`, target, dan linker mingw). Tanpa argumen = `build --release`
(hasil `target/x86_64-pc-windows-gnu/release/wictop.exe`).

```sh
./build.sh fmt --check
./build.sh clippy --release --all-targets -- -D warnings
./build.sh test --release
./build.sh build --release
```

Tes dijalankan lewat interop WSL (exe tes Windows dipanggil dari WSL). Perintah panjang melebihi batas
waktu foreground? Arahkan keluaran ke berkas lalu baca. Di Windows dengan rustup: `cargo build --release`,
`cargo test` (belum pernah dicoba dengan MSVC). Peringatan clippy diperlakukan sebagai galat; jangan
menambah `#[allow(dead_code)]` atau impor yang tak terpakai.

## Tes render offscreen

Tes bertanda `#[ignore]` dengan awalan `render_*` menggambar ke bitmap WIC (`src/testutil.rs`) dan menulis PNG
ke `%TEMP%` Windows (dari WSL: `/mnt/c/Users/<pengguna>/AppData/Local/Temp/`). Jalankan satu per satu:

```sh
./build.sh test --release render_settings_pages -- --ignored
```

Contoh: `render_settings_pages`, `render_accent_rows`, `render_look_previews`, `render_scroll_cached` (Settings);
`render_theme_menus`, `render_theme_notifications`, `render_theme_control_center`, `render_accent_choices`, `render_wifi_states`,
`render_bt_states`, `render_cc1_*`, `render_anim2_filmstrips` (`bar/panels/preview.rs`); `render_hello_frames`
(`hello.rs`); tes pill di `pill/draw.rs`. Variabel: `WICTOP_PREVIEW_TAG` (awalan nama berkas) dan
`WICTOP_PREVIEW_W` (lebar) di `settings.rs`. Catatan: variabel lingkungan dari WSL **tidak diteruskan** ke
proses Windows lewat interop, jadi tag tetap "x". Render WIC tidak memiliki blur/saturasi backdrop DWM,
jadi pratinjau kaca hanya perkiraan.

## Variabel lingkungan

- `WICTOP_POWER_DRYRUN=1`: semua aksi daya hanya ditulis ke `%TEMP%\wictop-power-dryrun.log`, tidak dijalankan.
  Tes tidak boleh memanggil `ExitWindowsEx`/`SetSuspendState`/`LockWorkStation` apa pun alasannya.
- `WICTOP_PREVIEW_TAG`, `WICTOP_PREVIEW_W`: lihat di atas.

## Konvensi

- **Clean-room.** Semua kode ditulis sendiri; tidak ada kode, shader, atau aset pihak lain yang disalin.
  Repo ini pribadi dan tidak untuk dipublikasikan.
- **Tulis berkas hanya lewat jalur atomik** (`persist::write_atomic` / `save_config`). Tes **tidak menulis ke
  disk milik pengguna**: penyimpanan di panel adalah no-op di bawah `#[cfg(test)]`.
- Logika murni dipisah dari Win32 agar bisa diuji (`layout`, `state`, `shape`, `cc_layout`, `*_model`,
  `fullscreen`, `clamp`, `Settle`). Win32 yang tidak bisa diuji ditandai di [status.md](status.md).
- Tanpa thread atau timer permanen baru; timer hanya selama dibutuhkan. Idle CPU tidak boleh naik.
- Jangan mencatat nama perangkat, alamat, PIN, password, SSID, atau teks pencarian.
- Jangan menyentuh taskbar/dock bawah; AppBar dilepas di setiap jalur keluar.
- Komentar kode berbahasa Indonesia; teks UI Settings berbahasa Inggris tanpa istilah teknis.
- Radius, warna status (bahaya/peringatan), dan ukuran font panel diambil dari `src/tokens.rs`; jangan menulis
  literal baru di tempat lain. Helper `rect`/`rounded` ada di `src/ui_util.rs`, jangan disalin per berkas.

## Performa animasi

- **Batas frame** (`frame.rs`): animasi konten (panel, bar, alert) dibatasi 60 fps, **pill 90 fps**
  (`PILL_FPS`: 180 Hz = tiap 2 vblank = 90, 165 Hz = 82,5, 144 Hz = 72, 60 Hz = 60). Jam frame mengukur
  periode vblank dan melewati vblank per pelanggan (`vblanks_per_frame`: 180 Hz = tiap 3, 144 Hz = tiap 2,
  60 Hz = tiap 1). Settings tidak dibatasi (`start_uncapped`, gulir bitmap cache). Semua animasi memakai
  waktu nyata, jadi gerak tidak melompat. Animasi buka/tutup panel memakai Composition (DWM), tidak terpengaruh.
  Batas = konstanta `MAX_FPS` (60) dan `PILL_FPS` (90) di `frame.rs`; tiap pelanggan membawa batasnya sendiri
  (`start`, `start_at`, `start_uncapped`).
- **Notch**: `SetWindowRgn` hanya dipanggil bila region piksel berubah (`RegionKey`), bukan tiap frame.
- **Notification Center**: bitmap ikon di-cache per perangkat (FIFO 24, dilepas saat panel ditutup); lapisan
  opasitas dilewati bila alpha penuh; jeda bertahap antar baris dikecilkan agar total ≤ 240 ms
  (`anim::stagger_step`).
- Mengukur: tidak ada logger bawaan. Pakai counter GPU per-pid (Task Manager atau counter performa
  "GPU Engine" per proses wictop) sambil membuka panel/notch, lalu bandingkan sebelum dan sesudah.

## Cara menambah

- **Kunci config**: `src/config.rs` (field + `Default`) → `config.toml` (nilai bawaan + komentar) →
  [config.md](config.md) → bila perlu baris Settings → tes (`default_file_parses` otomatis memuat `config.toml`).
  Semua bagian memakai `deny_unknown_fields`, jadi kunci baru wajib didaftarkan di struct.
- **Baris Settings**: [modul/settings.md](modul/settings.md#menambah-satu-baris).
- **Panel status**: buat pemilik panel di `bar/panels.rs` yang menghasilkan `PanelSpec` dari `Widget` dan
  menangani `Event` → `Outcome` ([modul/menu-panel.md](modul/menu-panel.md)); daftarkan tag zona di `bar/mod.rs`;
  pakai `Notify` + pesan ringan bila ada penyimpanan dari dalam panel.
- **Kontrol Pusat Kontrol**: tambah `Info` di `CATALOG` (`cc_layout.rs`, kelas ukuran yang benar), petakan aksinya di
  `action(id)`, dan perbarui katalog di [config.md](config.md) dan [modul/pusat-kontrol.md](modul/pusat-kontrol.md).

## Log crash

Build memakai `panic = "abort"` dan binari di-strip, jadi crash hanya terlihat di Event Viewer sebagai
`0xc0000409` tanpa pesan. Hook panic (`src/main.rs`) melepas AppBar dan memulihkan jendela lebih dulu,
lalu menambah satu entri ke `%LOCALAPPDATA%\wictop\crash.log` (`src/crashlog.rs`):

```
[2026-12-23 23:20:08] wictop 0.1.0 (abc1234)
  lokasi : src/settings.rs:2053:14
  pesan  : min > max, or either was NaN. min = 28.0, max = -5.0
  thread : main
```

Isinya waktu lokal, versi (+ hash git), lokasi panic, pesan (maks 300 karakter, satu baris), nama thread.
Folder profil diganti `%USERPROFILE%`. Tanpa dump memori dan tanpa backtrace. File dibatasi 64 KB: bagian
lama dibuang. Semua galat tulis diabaikan supaya hook tidak panic lagi. Bila wictop mati mendadak, lihat
file ini dulu.

## Pelajaran debugging

### Halo
Gejala: lingkaran gelap di sekitar pill. Akar masalah: urutan z bar berubah naik di atas pill (panggilan
`SetWindowPos(HWND_TOPMOST)` pada bar yang sudah topmost, atau aktivasi oleh klik) sehingga blur acrylic bar
menangkap pill hitam. Pembuktian yang berhasil: **log bertimestamp** pada setiap `place()` dan perubahan
z-order, dipadukan dengan **pemantau piksel eksternal** (tangkap piksel di sekitar pill dari luar proses) untuk
mengaitkan kemunculan halo dengan kejadian z-order tertentu. Perbaikan: [arsitektur.md](arsitektur.md#3-appbar-z-order-dan-pelajaran-halo).

### Fullscreen palsu
Gejala: notch hilang dan bar turun padahal tidak ada game. Pembuktian: **pemantau pasif bertimestamp** yang
mencatat `SHQueryUserNotificationState` (quns), jendela foreground (kelas/geometri), dan z-order saat
gejala muncul. Hasil: shell melaporkan BUSY untuk jendela Tauri (maximize atau biasa) di **monitor kedua**,
dan ABN_FULLSCREENAPP(true) mentah diterima. Perbaikan: validasi ABN(true), pelacak jendela fullscreen,
rekonsiliasi ([arsitektur.md](arsitektur.md#4-deteksi-fullscreen-srcfullscreenrs-barset_fullscreen)).

### Notch tidak langsung hilang saat game dibuka
Pembuktian: build uji dengan jejak keputusan (env `WICTOP_TRACE`, dihapus lagi setelah dipakai) + pemantau
pasif. Dua sebab terukur: status shell menyusul ±80 ms setelah fokus pindah, dan fokus kadang pindah tanpa
event foreground sama sekali. Perbaikan: `Enter::Settle` lewat `Gate` dan polling 1 dtk
([arsitektur.md](arsitektur.md#4-deteksi-fullscreen-srcfullscreenrs-barset_fullscreen)).

### SMTC dan Limusic
Pembuktian: pencatat pasif status sesi SMTC (status, posisi, `LastUpdatedTime` per sesi) memperlihatkan
sesi Limusic melapor Playing/Paused bolak-balik dalam sub-detik dan posisi melompat antara nilai lama dan
baru setelah seek; wictop hanya mengirim satu perintah per klik, jadi flapping berasal dari aplikasinya.
Limusic dalam mode remote (mengontrol pemutaran di HP) tidak selalu meneruskan perintah ke HP. Tindakan sisi
wictop: putar/jeda eksplisit + jendela penyelesaian `Settle` ([modul/pill.md](modul/pill.md#media-dan-settle)).

### Kebocoran handle
Saat mengukur handle proses, lonjakan sementara setelah membuka panel yang **turun kembali sekitar 90 detik
setelah panel ditutup** itu normal (objek WinRT/COM dilepas bertahap); yang patut dicurigai hanya kenaikan
yang tidak pernah turun setelah banyak siklus buka-tutup.

### Minimize jendela Settings

`thumb_geom` memanggil `f32::clamp(28.0, track)`; saat jendela diminimalkan klien menjadi 0x0, `track`
negatif, dan `clamp` panic (min > max) lalu seluruh wictop abort. Jendela Canvas harus melewati frame bila
diminimalkan atau terlalu kecil (`settings::paintable`), dan `clamp` dengan batas dari ukuran jendela harus
diperiksa dulu.
