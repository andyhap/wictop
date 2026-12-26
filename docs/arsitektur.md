# Arsitektur

Gambaran besar wictop. Rincian per modul ada di [modul/](modul/); referensi config di [config.md](config.md).
Isi dokumen ini dibaca dari kode (bukan rencana). Batas yang diketahui: [batasan.md](batasan.md).

## 1. Model thread

- **Satu thread UI** menjalankan semua jendela: bar (`WictopBar`), pill (`WictopPill`), strip tepi
  (`WictopEdge`), bar monitor sekunder (`WictopBarSecondary`), menu/panel (`src/menu/`), Settings, dan
  alert. Pill dimiliki bar secara logis tetapi jendelanya terpisah; keduanya memakai satu message loop.
  Hampir semua state ada di `Cell`/`RefCell` milik struct `Bar` atau di `thread_local!` (mis. `PILL`).
- **Reentrancy.** `SHAppBarMessage`/`SendMessage` memproses pesan kiriman (WM_APPBAR, WM_SETTINGCHANGE,
  WM_POWERBROADCAST) selama menunggu, jadi wndproc bisa masuk lagi saat fungsi luar masih memegang
  borrow. Aturannya: jangan pegang borrow `RefCell` melewati panggilan semacam itu. Perubahan `view`
  lewat `Bar::change` memakai `reentry::EditQueue`: bila `view` sedang dipinjam, edit diantre lalu
  diterapkan lewat `WM_VIEW_DEFERRED`, bukan panik.
- **Thread pekerja** dibuat sesuai kebutuhan, bukan permanen, kecuali yang digerakkan event: pembaca
  media SMTC (`pill/media.rs`), pemantau jaringan (`bar/network.rs`, tidur sampai event), WLAN/Bluetooth
  (`system/wlan.rs`, `system/btdev.rs`, hanya selama sesi panel), WMI/DDC kecerahan, wallpaper, cuaca,
  geocoding, daftar tray, pembaca menu Win32 asli (batas 400 ms), dan thread frame clock (`frame.rs`).
- **Hasil pekerja kembali lewat pesan.** Pola tunggal: `system::Notify::new(hwnd, WM_...)` (struct `Copy`
  + `Send`, berisi `hwnd` dan nomor pesan) lalu `Notify::post(nilai)` dari thread mana pun
  (`PostMessageW`). Data berat tidak dikirim lewat pesan; ia masuk antrean/`Mutex`/`Arc` bersama dan pesan
  hanya membangunkan thread UI.
- **COM**: thread pekerja memakai MTA (`CoInitializeEx(COINIT_MULTITHREADED)`).

### Pesan penting (WM_APP + n)

Bar (`src/bar/mod.rs`). Angka 9 = `WM_MOVED`.

| Pesan | n | Pengirim | Penangan |
|---|---|---|---|
| `WM_APPBAR` | 1 | shell (callback AppBar) | `ABN_POSCHANGED` → `place`; `ABN_FULLSCREENAPP` → `on_abn_fullscreen` |
| `WM_FOREGROUND` | 2 | hook WinEvent `bar/app.rs` (foreground, minimize end, move/size end, uncloak) | `reconcile_fullscreen`, timer clamp, `refresh_app` |
| `WM_VOLUME` / `WM_AUDIO_DEVICE` | 3 / 4 | callback Core Audio | segarkan ikon, `pill::volume_changed` |
| `WM_NETWORK` | 5 | thread `network.rs` | ikon Wi-Fi/kabel |
| `WM_WALLPAPER` | 6 | thread `wallpaper::measure` | warna teks saat `backdrop = "none"` |
| `WM_MENU_READY` | 7 | pembaca menu Win32 | buka dropdown aplikasi |
| `WM_PRIVACY` | 8 | `privacy.rs` (RegNotify) | titik kamera/mikrofon |
| `WM_MOVED` | 9 | hook lokasi (hanya bila `hide_on_maximized`) | timer `TIMER_MAXIMIZED` |
| `WM_RADIO_DONE` | 10 | operasi radio async | segarkan panel (wparam = tag panel) |
| `WM_BRIGHTNESS_READY` | 11 | probe WMI/DDC | slider kecerahan |
| `WM_WEATHER` | 12 | thread cuaca | `refresh_weather_view` |
| `WM_RELOAD_CONFIG` | 13 | Settings, menu "Reload Config" | `Bar::reload` (muat ulang penuh) |
| `WM_CC_SAVED` | 14 | Pusat Kontrol (simpan susunan) | salin hanya `control_center` ke config memori |
| `WM_GEOCODE` | 15 | thread geocoding | `WeatherPanel::on_geo_done` |
| `WM_WEATHER_SAVED` | 16 | panel Cuaca (simpan lokasi) | salin hanya `weather`, `weather::clear()`, ambil ulang |
| `WM_AI_USAGE` | 17 | thread `ai-usage` (snapshot berubah) | segarkan `View.ai_bar` |

Dari pill ke bar: `WM_LYRICS_CHANGED` (+47), `WM_OPEN_SETTINGS` (+48), `WM_OPEN_NC` (+49),
`WM_HELLO_DONE` (+60). Dari bar ke pill (pesan lokal pill di `src/pill/mod.rs`): `WM_HELLO` (+21), `WM_MEDIA`
(+10), `WM_VOLUME` (+11), `WM_NOTICE` (+13), `WM_LAYOUT` (+14), `WM_FULLSCREEN` (+15), `WM_BATTERY`
(+16), `WM_BRIGHTNESS` (+17), `WM_PRIVACY` (+18), `WM_LYRICS_READY` (+19), `WM_FOCUS` (+20), `WM_PAUSED` (+22).
Pesan menu/panel (`WM_MENU_DONE`, `WM_MENU_ZONE`, `WM_PANEL_DONE`, ...) didefinisikan di `src/menu/`.
Pesan bar dan pill berada di jendela berbeda, jadi nomor yang sama (mis. +10, +15) tidak bertabrakan.

### Timer bar

Timer hanya hidup selama dibutuhkan: `TIMER_CLOCK`=1 (jam), `TIMER_INPUT`=2, `TIMER_DELIVER`=3 (kombinasi
tombol menunggu aplikasi di depan), `TIMER_STATS`=4, `TIMER_REVEAL`=5, `TIMER_HIDE_POLL`=6,
`TIMER_HIDE`=7, `TIMER_MAXIMIZED`=8, `TIMER_WEATHER`=9 (15 menit, hanya bila cuaca aktif),
`TIMER_STARTUP`=10 (jaring pengaman sapaan), `TIMER_FULLSCREEN`=11 (hanya saat flag fullscreen),
`TIMER_CLAMP`=12 (sekali pakai 100 ms), `TIMER_FS_PENDING`=13 (cek ulang ABN true, sekali pakai),
`TIMER_FS_ENTRY`=15 (polling 1 dtk saat flag fullscreen mati, jaring pengaman event foreground yang tidak datang).

## 2. Render dan kebijakan idle

- **Direct2D di atas DirectComposition** (`src/render.rs`): perangkat D3D11 **WARP** (software, hemat
  RAM). Gambar disimpan compositor, jadi **tidak ada loop render**; menggambar hanya saat isi berubah.
- **Kaca** menu/panel/Pusat Kontrol: Windows.UI.Composition dengan visual host backdrop (blur DWM dari
  yang ada di belakang jendela) dipotong persegi membulat, ditambah efek D2D sesuai gaya
  ([modul/tema.md](modul/tema.md)). Bila compositor tidak ada: DirectComposition biasa tanpa blur.
  Bar sendiri memakai acrylic/Mica (`backdrop.rs`) atau tanpa latar.
- **Frame clock** (`src/frame.rs`): satu thread menunggu vblank (DXGI `WaitForVBlank`, cadangan
  `DwmFlush`) dan mengirim satu pesan ke tiap jendela yang beranimasi. Tanpa pelanggan thread tidur di
  `Condvar` (CPU 0%). Satu pesan menunggu per jendela (`pending`). Kemajuan animasi berbasis waktu nyata
  (dt), jadi dua monitor berbeda refresh tetap benar.
- **Animasi** memakai kurva bersama `src/motion.rs`; animasi Composition dijalankan DWM, animasi CPU
  memakai waktu nyata dari `frame`.
- **Idle**: `src/activity.rs` menjeda timer stats, equalizer, animasi pill, dan frame clock saat sesi
  terkunci/terputus atau layar mati; saat kembali digambar ulang penuh sekali.
- Aturan umum: event-driven (WinEvent, registry notify, `NotifyIpInterfaceChange`, `WM_POWERBROADCAST`,
  callback audio), bukan polling. Polling berkala yang disengaja (selain jam dan cuaca 15 menit): penghitung perubahan SQLite
  notifikasi (1 dtk, `pill/notices.rs`) dan sampel stats/sysmon (1 Hz hanya saat terlihat).

## 3. AppBar, z-order, dan pelajaran halo

- `src/appbar.rs` mendaftarkan AppBar `ABE_TOP` per monitor lewat `SHAppBarMessage` dan mencatat semua
  HWND terdaftar di tabel atomik tetap (maks 16) supaya **panic hook dan setiap jalur keluar selalu
  melepas reservasi** (`appbar::release`). Taskbar/dock bawah tidak pernah disentuh. Saat start,
  `main.rs` menunggu `Shell_TrayWnd` (maks 10 dtk); bila Explorer restart, bar mendaftar ulang lewat
  pesan `TaskbarCreated`. Panic hook juga memulihkan OSD/tray yang dipindah (`suppress::restore_moved`,
  `trayui::restore_overflow`).
- **Instance tunggal**: named mutex (`single_instance.rs`). `wictop --quit` mengirim `WM_CLOSE` ke jendela
  kelas `WictopBar`. Restart wictop melepas mutex dulu lalu menjalankan salinan baru.
- **Bug halo** (pill hitam tertangkap blur acrylic bar sehingga muncul lingkaran gelap):
  1. `SetWindowPos(HWND_TOPMOST)` pada jendela yang *sudah* topmost memindahkannya ke puncak band, di atas
     pill. Karena itu `place()` memakai `place_flags`: bar yang sudah tampak dan topmost **tidak** diberi
     z-order lagi (`SWP_NOZORDER`), kecuali pada **transisi nyata**: `show`, `reveal`, `resume`,
     `taskbar_created` (`place_is_transition`). Pill mengikuti lewat `pill::follow`/`ensure_above`.
  2. Bar, strip tepi, dan bar sekunder menjawab `WM_MOUSEACTIVATE` dengan `MA_NOACTIVATE` (dan
     `WS_EX_NOACTIVATE`), karena `DefWindowProc` tetap mengaktifkan jendela saat diklik dan itu mengubah
     urutan z.
  3. Panel/menu memanggil `pill::ensure_above` setelah selesai.
  Cara membuktikan akar masalah ada di [pengembangan.md](pengembangan.md#halo).

## 4. Deteksi fullscreen (`src/fullscreen.rs`, `Bar::set_fullscreen`)

Tujuan: notch/bar mundur (bar `HWND_BOTTOM`, pill `Mode::Hidden`, strip tepi disembunyikan) hanya selama
ada aplikasi yang benar-benar fullscreen di **monitor utama**, dan kembali saat selesai.

- **Satu jalur** `Bar::set_fullscreen(on)`: simpan flag, atur `TIMER_FULLSCREEN`, `pill::fullscreen`, edge,
  dan z-order bar. ABN dan rekonsiliasi memakai jalur yang sama.
- **ABN(true) tidak dipercaya mentah.** Shell kadang melapor BUSY/fullscreen untuk jendela biasa (terbukti
  untuk jendela Tauri di monitor kedua). `fullscreen::probe` membaca `SHQueryUserNotificationState` dan
  jendela foreground; keputusan murni `decide`: Presentation = benar; Busy/D3D = benar **hanya bila foreground
  menutup penuh monitor utama** (BUSY bisa tertinggal setelah aplikasi kehilangan fokus); Accepts/Quiet/App/
  NotPresent = salah; query gagal = ikuti geometri. Bila belum terkonfirmasi, `Gate` mengecek ulang pada
  250/500/1000 ms (`TIMER_FS_PENDING`, sekali pakai) lalu membuang. `Gate` tidak pernah menghasilkan `Apply`
  tanpa konfirmasi.
- **Jendela fullscreen dilacak** (`Bar.fs_window`, diisi saat konfirmasi). `still_fullscreen`: jendela ada,
  terlihat, tidak iconic, tidak DWM-cloaked, masih menutup monitor utama, dan tidak tertutup jendela lain
  (non-overlay) yang menutup ≥ 90% monitor (z-order via `GW_HWNDPREV`). Tidak bergantung pada foreground,
  jadi fokus pindah ke monitor kedua tidak melepas flag.
- **Bar monitor kedua** memakai bacaan yang sama per monitor (`fullscreen::fullscreen_window_on`,
  `still_fullscreen_on`): `Bar::sync_secondary_fullscreen` (event foreground, polling 1 dtk, `WM_SEC_FULLSCREEN`
  dari ABN di bar itu) menurunkan bar sekunder ke `HWND_BOTTOM` selama jendela yang dilacak masih menutup monitornya
  dan menaikkannya lagi sesudahnya. Flag utama dan notch tidak ikut berubah.
- **Sudut layar** (`src/corners.rs`) memakai bacaan per monitor yang sama untuk semua monitor (termasuk
  utama, tanpa butuh bar sekunder): `Bar::sync_corner_fullscreen` (event foreground + polling 1 dtk yang sudah
  ada) menyembunyikan sudut monitor yang menampilkan aplikasi fullscreen bila `fullscreen = "hide"`.
  `fullscreen_window_on` juga menerima jendela tanpa `WS_CAPTION` yang persis seukuran monitor
  (`exact_borderless`), apa pun status shell. Selama sudut tersembunyi, `app::watch_window` memasang WinEvent
  `LOCATIONCHANGE` yang dibatasi ke proses + thread jendela fullscreen itu (`WM_CORNER_WINDOW`), jadi keluar
  fullscreen tanpa pindah fokus (Esc di browser) langsung memunculkan sudut; tanpa fullscreen tidak ada langganan.
- **ABN(false)** diabaikan bila jendela yang dilacak masih `still_fullscreen`; selain itu diterima (jendela
  tertutup, minimize, alt-tab ke jendela maximize di monitor yang sama, keluar fullscreen).
- **Rekonsiliasi** (setiap `WM_FOREGROUND` + `TIMER_FULLSCREEN` 2 dtk, hanya saat flag aktif): bacaan nyata
  (jendela yang dilacak, atau `decide` bila tak ada) lewat hysteresis `Votes`: flag dilepas setelah 2
  bacaan negatif berturut-turut. Ini memulihkan ABN(false) yang hilang (mis. setelah overlay screenshot).
- **Jalur foreground (flag mati)**: game yang menampilkan jendelanya lebih dulu dan baru mengambil fokus
  belasan detik kemudian (mis. game Unreal tertentu) sudah melewati gerbang (cek ulang hanya sampai
  1,75 dtk), padahal ABN-nya satu-satunya pintu masuk. Karena itu, setiap `WM_FOREGROUND` saat flag mati dan
  jendela depan bukan milik wictop menjalankan `fullscreen::probe` sekali (`enter_on_foreground`, tanpa timer
  polling); bila `decide` benar, `set_fullscreen(true)` + `fs_window` dipasang lewat jalur yang sama dengan
  gerbang, dan gerbang yang menunggu dibatalkan. Syarat tidak dilonggarkan: jendela maximize biasa (Accepts),
  jendela di monitor kedua, dan overlay tetap tidak memicu. Pelepasan tetap lewat ABN(false) +
  `still_fullscreen` + hysteresis `Votes`.
- **Dua celah masuk** (dibuktikan lewat jejak keputusan di dalam wictop + pemantau pasif):
  1. Status shell (`SHQueryUserNotificationState`) berubah menjadi BUSY ±80 ms *setelah* fokus pindah ke
     game, jadi satu bacaan saat event membaca "Other". `enter_on_foreground` kini mengembalikan
     `Enter::Settle` bila jendela depan menutup monitor tetapi `decide` belum benar, dan `Gate` (100/250/500/
     1000 ms) mengecek ulang. `Gate` tetap tidak pernah menerapkan tanpa konfirmasi.
  2. Fokus kadang pindah ke game **tanpa event `EVENT_SYSTEM_FOREGROUND` sama sekali** (tidak ada
     `WM_FOREGROUND` selama puluhan detik). `TIMER_FS_ENTRY` (1 dtk, hanya saat flag mati) menjalankan
     syarat yang sama; bacaan murah dulu (jendela depan menutup monitor), query shell hanya bila benar.
- **Tombol Windows saat fullscreen (`Bar::sync_start_peek`)**: bila jendela depan adalah Start/Search
  (`Windows.UI.Core.CoreWindow` milik `StartMenuExperienceHost.exe`/`SearchHost.exe`, murni di
  `is_start_ui_parts`), bar naik ke `HWND_TOPMOST` dan `pill::fullscreen(false)` memasukkan notch; saat fokus
  kembali ke jendela lain keduanya turun lagi. Flag fullscreen, `fs_window`, dan rekonsiliasi tidak disentuh
  (rekonsiliasi tetap membaca fullscreen selama menu terbuka). Task switcher (Alt+Tab/Win+Tab,
  `XamlExplorerHostIslandWindow`) sengaja tidak memunculkan bar. Tidak aktif di mode `auto_hide`.
  Bar tanpa latar (`backdrop = "none"`) memakai acrylic sementara selama itu (`restyle` saat `peek`), karena
  yang di belakangnya adalah game, bukan wallpaper; bar sekunder tetap memakai tampilan biasa.
- Batas dan risiko: [batasan.md](batasan.md#bar-dan-fullscreen).

## 5. Penahan jendela (`src/bar/clamp.rs`)

`[bar] keep_windows_below` (bawaan aktif). `WM_FOREGROUND` (yang juga dikirim hook untuk `MOVESIZEEND` dan
`MINIMIZEEND`) menyetel ulang timer sekali pakai 100 ms; saat berbunyi, `clamp_foreground` memeriksa hanya
jendela foreground dan, bila puncaknya di balik bar, menurunkannya ke `work.top` (`SWP_NOSIZE | NOZORDER |
NOACTIVATE`). Keputusan murni `clamp_top(rect, monitor, work, flags)`: dikecualikan tak terlihat, iconic,
maximized, fullscreen (menutup monitor), tanpa `WS_CAPTION`, tool window, proses wictop, shell, sedang
di-drag (`GUI_INMOVESIZE`), monitor tanpa bar (`work.top == mon.top`), dan jendela yang pusatnya di luar
monitor. Dilewati bila bar tersembunyi atau flag fullscreen aktif. Satu jendela tidak dipindah lebih sering
dari 500 ms.

## 6. Pemuatan ulang config

- Settings menulis satu/lebih kunci lewat `settings::update_toml_key` (menjaga komentar) + `persist::save_config`
  (atomik), lalu mengirim `WM_RELOAD_CONFIG` ke bar. `Bar::reload` memuat ulang penuh (`apply`: gaya, item,
  hook, timer, tata letak) dan memberi tahu pill.
- Penyimpanan dari dalam panel yang terbuka tidak boleh mengganggunya, sehingga memakai pesan ringan:
  `WM_CC_SAVED` (hanya `control_center`) dan `WM_WEATHER_SAVED` (hanya `weather`, tanpa `apply()/place()`).
- Tes tidak pernah menulis ke config sungguhan: penyimpanan di panel adalah no-op di bawah `#[cfg(test)]`.

## 7. Peta berkas

Tabel berikut dipindahkan dari README lama dan dilengkapi. Rincian ada di [modul/](modul/).

| File | Isi |
|---|---|
| `src/main.rs` | argumen, single instance, panic hook |
| `src/crashlog.rs` | log crash: hook panic menambah entri ke `%LOCALAPPDATA%\wictop\crash.log` |
| `src/appbar.rs` | `SHAppBarMessage` (ABE_TOP), dilepas di setiap jalur keluar |
| `src/backdrop.rs` | acrylic / Mica dari warna `theme` |
| `src/theme.rs` | tema Windows (gelap/terang, transparansi, kontras tinggi, aksen) → warna bar dan menu |
| `src/wallpaper.rs` | terang layar di belakang bar: potongan layar per kejadian (cadangan: file wallpaper lewat WIC), thread sekali pakai |
| `src/menu/` | mesin dropdown & panel: `model.rs` tata letak/keyboard menu (murni), `draw.rs` gambar menu, `host.rs` blur (Windows.UI.Composition) + animasi buka, `widgets.rs` widget panel bersama (slider, sakelar, header, baris lingkaran), `panel.rs` jendela panel status |
| `src/render.rs` | Direct2D + DirectComposition (WARP, hemat RAM) |
| `src/about.rs` | dialog About (Direct2D, satu instance, tanpa timer) |
| `src/update.rs`, `src/secret.rs`, `src/system/cred.rs` | cek versi GitHub (murni + thread latar), penampung token, Credential Manager |
| `src/settings.rs` | jendela Pengaturan bawaan (Direct2D murni, simpan `config.toml` + terapkan langsung) |
| `src/config.rs` | `config.toml` (termasuk gaya `sequoia` / `tahoe` / `golden_gate`) |
| `src/menu/alert.rs` | alert konfirmasi kaca daya (logika murni + jendela kartu/scrim di atas mesin `host`) |
| `src/autostart.rs` | registry `HKCU\...\Run` + `StartupApproved\Run` (hanya nilai `wictop`), atau task startup High priority |
| `src/startup_task.rs` | scheduled task per pengguna (trigger logon sendiri, tanpa admin) |
| `src/single_instance.rs` | named mutex |
| `src/system/` | volume Core Audio (dipakai bar dan pill), kecerahan WMI+DDC/CI & Dark Mode (`brightness.rs`), radio & perangkat Wi-Fi/Bluetooth (`radios.rs`), WinHTTP, Cuaca & pencarian kota Open-Meteo (`http.rs`, `weather.rs`, `geocode.rs`), daftar aplikasi tray (`tray.rs`), peredam OSD/toast bawaan Windows (`suppress.rs`), kunci/tidur/matikan, URI, kombinasi tombol (`keys.rs`) |
| `src/bar/mod.rs` | jendela bar, pesan, klik, menu terbuka |
| `src/bar/layout.rs` | tata letak dan hit test (murni) |
| `src/bar/paint.rs` | gambar bar dan ikon |
| `src/bar/menus.rs` | isi menu bar dan aksinya |
| `src/bar/panels.rs` | panel status Baterai, Suara, Wi-Fi, Bluetooth, Pusat Kontrol, Focus, Cuaca, Notification Center, dan Tray |
| `src/bar/appmenu.rs` | judul menu aplikasi: menu Win32 asli, tabel per aplikasi, daftar jendela |
| `src/bar/app.rs` | nama aplikasi aktif (WinEvent) |
| `src/bar/keyboard.rs` | bahasa input |
| `src/bar/volume.rs` | ikon volume, roda mouse |
| `src/bar/battery.rs` | baterai (WM_POWERBROADCAST) |
| `src/bar/network.rs` | Wi-Fi / kabel (thread yang dibangunkan event) |
| `src/bar/privacy.rs` | titik privasi kamera/mikrofon (notifikasi registry CapabilityAccessManager) |
| `src/bar/secondary.rs` | strip pemicu tepi atas (`WictopEdge` untuk auto-hide) dan bar monitor sekunder (`all_monitors`) |
| `src/bar/stats.rs` | sel statistik opsional CPU/MEM/SSD/jaringan (1 Hz hanya saat aktif & bar terlihat) |
| `src/hello.rs` | sapaan "hello" (garis waktu murni + gambar huruf) dan animasi muncul bar |
| `src/bar/clock.rs` | format jam ala strftime; `split` memecah format jadi tanggal + jam untuk notch |
| `src/pill/mod.rs` | jendela pill: timer, region klik, input |
| `src/pill/state.rs` | mesin keadaan (event → keadaan + timer), masa tahan musik, peralihan isi (murni) |
| `src/pill/shape.rs` | geometri pulau/notch, penjepitan config, ukuran jendela, pegas bentuk (murni) |
| `src/pill/draw.rs` | gambar bentuk dan isi tiap keadaan |
| `src/pill/spring.rs` | pegas analitik |
| `src/pill/media.rs`, `notices.rs`, `lyrics.rs` | musik (+ warna sampul, seek, acak/ulang), notifikasi, lirik `.lrc`/LRCLIB |
| `src/pill/timer.rs`, `sysmon.rs` | tab Timer (hitungan mundur) dan System (CPU/RAM/jaringan 1 Hz saat terlihat) |
| `src/pill/clipboard.rs`, `shelf.rs` | tab Clipboard (RAM saja, hormati pengecualian) dan Shelf (referensi file) |
| `src/activity.rs` | status sesi (terkunci/terputus/layar mati) untuk menjeda animasi dan timer |
| `src/frame.rs` | frame clock bersama (vblank) |
| `src/motion.rs` | kurva gerak, durasi, pegas per tema |
| `src/persist.rs` | lokasi dan penulisan atomik `config.toml`/`order.txt` |
| `src/corners.rs` | sudut layar: 4 jendela berlapis per monitor, mask anti-alias sekali gambar (`UpdateLayeredWindow`), naik ke puncak topmost saat foreground berganti/bar dipasang |
| `src/fullscreen.rs` | keputusan fullscreen murni, gerbang ABN(true), pelacak jendela fullscreen, probe Win32 |
| `src/bar/clamp.rs` | penahan jendela di bawah bar (keputusan murni) |
| `src/bar/cc_layout.rs` | model murni susunan Pusat Kontrol yang bisa disunting |
| `src/bar/wifi.rs`, `src/bar/bluetooth.rs` | manajer Wi-Fi/Bluetooth untuk panel dan Pusat Kontrol |
| `src/bar/panels/preview.rs` | pratinjau offscreen (tes manual) |
| `src/system/wlan.rs`, `wifi_model.rs` | WLAN API di thread pekerja; model Wi-Fi murni |
| `src/system/btdev.rs`, `bt_model.rs` | WinRT Bluetooth di thread pekerja; model Bluetooth murni |
| `src/system/airplane.rs` | Mode Pesawat (matikan/pulihkan radio) |
| `src/system/trayui.rs` | aksi asli ikon tray lewat UI Automation |
| `src/settings_opts.rs` | tabel opsi Settings dan format jam (murni) |
| `src/menu/anim.rs`, `liquid.rs`, `textedit.rs` | animasi isi Pusat Notifikasi, kaca Tahoe/Golden Gate, kolom teks |
| `src/testutil.rs` | pembantu tes render offscreen |
