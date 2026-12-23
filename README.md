# wictop

Menu bar + pill ringan untuk Windows 11 (Rust, Win32, Direct2D, DirectComposition). Pemakaian pribadi.

Status: menu bar lengkap dengan blur dan reservasi AppBar. Kiri: logo (menu sistem), nama aplikasi
aktif (tebal), lalu judul menu aplikasi itu (File, Edit, View, Window, Help, ...). Semua menu bar
adalah dropdown gaya Sequoia yang digambar sendiri. Tengah: pill ala Dynamic Island.
Kanan: bahasa input, volume (roda mouse mengubah volume, Shift = halus), baterai, Wi-Fi/kabel, cari,
Quick Settings, jam (klik = pusat notifikasi). Semua digerakkan event; timer hanya jalan selama ada
yang bergerak (animasi, equalizer saat musik tampil, cek klik di luar saat panel terbuka).

## Build

Di WSL/NixOS (hasil: `target/x86_64-pc-windows-gnu/release/wictop.exe`):

    ./build.sh                      # release
    ./build.sh clippy --all-targets -- -D warnings
    ./build.sh test --no-run        # exe tes ada di target/.../debug/build/wictop/*/out/

Di Windows dengan rustup: `cargo build --release`, `cargo test` (belum pernah dicoba dengan MSVC).

## Pemakaian

Salin `wictop.exe` ke folder tetap di Windows lalu jalankan. `config.toml` dibuat di sebelah exe; semua
ukuran, warna, huruf, format jam, item bar, dan menu diatur di sana. Config lama tetap terbaca (kunci
baru punya nilai bawaan). Klik logo (atau klik kanan bar) > submenu "wictop": tentang, buka/muat ulang
config, jalankan saat login; di bawahnya "Restart wictop" dan "Quit wictop".

    wictop --quit
    wictop --autostart on|off

Auto-start hanya menulis satu nilai `wictop` (REG_SZ, path exe diapit tanda kutip) di
`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`; tanpa admin, tanpa scheduled task, tidak
menyentuh HKLM atau entri aplikasi lain. Status "aktif" juga menghormati Task Manager > Startup
(`Explorer\StartupApproved\Run`, hanya nilai `wictop`). Pindahkan exe setelah auto-start aktif?
Path di Run diperbarui otomatis saat wictop berikutnya dijalankan. Saat start wictop menunggu
taskbar Explorer (maks 10 dtk) sebelum mendaftarkan AppBar, dan mendaftar ulang bila Explorer
restart (`TaskbarCreated`).

## Konfirmasi Restart / Shut Down / Log Out

Ketiga aksi itu menampilkan alert kaca di tengah monitor tempat kursor berada (scrim gelap ~30%
di monitor itu saja), mengikuti tema aktif. Cancel adalah tombol bawaan (Enter/Esc = Cancel, Tab
memindahkan fokus, Space/Enter pada tombol aksi = jalankan); klik di luar kartu tidak melakukan
apa-apa. Hitung mundur otomatis: habis = aksi dijalankan. Sleep dan Lock Screen tanpa konfirmasi.

    [power]
    confirm = true          # false = langsung jalankan tanpa alert (juga ada di Settings > General)
    confirm_timeout_s = 60  # 0 = tanpa hitung mundur

Untuk pengujian: `WICTOP_POWER_DRYRUN=1` membuat semua aksi daya (kunci, tidur, keluar, mulai ulang,
matikan) hanya ditulis ke `%TEMP%\wictop-power-dryrun.log`, tanpa dijalankan.

## Warna dan tema

Bar dan menu mengikuti mode terang/gelap Windows (`[appearance] theme = "auto"`; bisa dipaksa
`"dark"`/`"light"`). Warna bawaan: bar gelap #141414 25% + selubung tipis, bar terang
#F4F4F4 33% + selubung; teks putih 92% / hitam 85%. `transparency` (0..1) menggeser keburaman bar dan
menu, `reduce_transparency` membuatnya hampir pekat. Kalau transparansi Windows dimatikan atau
penghemat energi aktif, bar dan menu jadi warna polos; kontras tinggi memakai warna sistem.
`color`/`opacity` lama ("#RRGGBB") tetap berlaku dan menggantikan warna otomatis.

Gaya visual (`[appearance] look`) menentukan seluruh tampilan, tiga pilihan yang langsung berbeda:

- `"sequoia"` (bawaan): acrylic DWM polos, tepi ganda tipis, radius kecil.
- `"tahoe"`: Liquid Glass bening. Tint tipis sehingga latar tembus, saturasi latar tinggi, tepi berlekuk
  (bevel), kilau atas, dan benang warna di tepi; radius besar. Bar tanpa latar, item terbuka disorot
  kapsul kaca, Pusat Kontrol dan Pusat Notifikasi berupa modul kaca terpisah.
- `"golden_gate"`: kaca susu buram. Blur lebih dalam, tint pekat dan lebih terang, tanpa benang warna,
  bevel dan kilau jauh lebih halus; radius sedikit lebih kecil dari Tahoe.

Kaca dibuat DWM di GPU (host backdrop + saturasi, Golden Gate + blur gaussian) tanpa tangkapan layar;
tepi dan kilau adalah tiruan visual (tidak ada refraksi latar yang sebenarnya; permukaan selalu mulus). `backdrop = "auto"` (bawaan) memilih acrylic untuk Sequoia dan tanpa latar untuk Tahoe/Golden Gate.
Kunci lama `[appearance] glass` masih diterima agar config lama tetap termuat, tetapi diabaikan.

Dengan `backdrop = "none"` warna teks ikut terang wallpaper di bawah bar. Wallpaper diukur saat mulai
dan saat Windows mengumumkan wallpaper baru (bukan dicek berkala), jadi slideshow
wallpaper bisa terlewat sampai pergantian berikutnya diumumkan.

## Menu

Satu mesin dropdown (`src/menu/`) dipakai semua menu: kartu membulat (radius 6) dengan blur DWM di
belakangnya, lapisan warna, tepi 1 px, bayangan, baris 22, pemisah, baris nonaktif, centang, pintasan
di kanan, submenu (buka 140 ms, tutup 260 ms), gulir saat lebih tinggi dari layar, sorotan biru
(atau aksen/warna sendiri, `[menu] highlight`), pilihan berkedip lalu memudar. Keyboard: panah,
Home/End, Enter/Spasi, huruf awal, Esc (tutup satu tingkat), panah kiri/kanan di menu utama pindah
ke judul sebelah, Alt/F10 menutup. Klik di luar menutup tanpa meneruskan klik. Saat sebuah menu
terbuka, menyorot logo/nama aplikasi/judul lain langsung berganti menu. Jendela menu selalu di atas
bar dan pill; jendela dan permukaannya dilepas saat menu tertutup. Tanpa blur (`blur = false`, tanpa
compositor) kartu tetap tampil dengan lapisan warna saja.

- **Logo**: About This PC, System Settings…, Microsoft Store…, Recent Items (10 item terbaru folder
  Recent Windows, dibaca saat menu dibuka), Force Quit… (Task Manager), Sleep, Restart…, Shut Down…,
  Lock Screen, Log Out <nama>…, submenu wictop, Restart wictop, Quit wictop. Restart, Shut Down, dan
  Log Out minta konfirmasi (OK/Cancel).
- **Nama aplikasi**: About <App> (nama, versi, path), Settings… (Ctrl+,), Hide <App> / Hide Others
  (meminimalkan), Show All (memulihkan yang diminimalkan Hide), Quit <App> (WM_CLOSE ke jendelanya;
  desktop/taskbar tidak pernah ditutup).
- **Judul menu aplikasi** (`[items] app_menus`): kalau jendela punya menu bar Win32 asli, isinya dibaca
  dari situ (aplikasi diberi WM_INITMENU/WM_INITMENUPOPUP lebih dulu di thread lain dengan batas
  400 ms, lalu pilihan dikirim sebagai WM_COMMAND). Selain itu tabel per aplikasi (browser Chromium,
  Discord, WhatsApp, Claude, Spotify, VS Code/Cursor, Explorer) atau tabel umum; barisnya mengirim
  kombinasi tombol ke aplikasi itu. Kombinasi tombol hanya dikirim setelah aplikasi itu kembali di
  depan dan semua tombol fisik (Enter, pengubah, mouse) dilepas; kalau tidak terjadi dalam ~1 detik
  dibatalkan, jadi tidak pernah jatuh ke wictop atau jendela lain. Menu Window selalu dari wictop:
  Minimize, Zoom, Bring All to Front, daftar jendela aplikasi. Judul yang tidak muat sebelum pill
  disembunyikan mulai dari belakang.
- **Bahasa input**: satu baris per layout ("A   English (United States)"), Open Windows Touch
  Keyboard, Open Keyboard Settings…. Badge: kode negara ("A" untuk US) atau bahasa (`input_label`).
- **Volume**: panel Suara (slider volume dengan ikon speaker kiri untuk bisu, daftar perangkat output untuk ganti bawaan, volume per aplikasi sampai 8 aplikasi, Sound Settings…). Roda mouse di ikon volume bar tetap mengubah volume (Shift = halus); klik kanan ikon volume membuka menu cepat (Mute, Sound Settings…, Volume Mixer…).
- **Baterai**: panel Baterai (persentase, sumber daya Power Adapter / Battery, Battery Settings…, diperbarui tiap 1 dtk selama terbuka; Enter = buka Battery Settings). Klik kanan ikon baterai langsung membuka pengaturan daya.
- **Wi-Fi**: panel Wi-Fi (sakelar radio Wi-Fi, status Ethernet, jaringan tersambung dari profil koneksi tanpa izin lokasi, daftar jaringan / profil tersimpan bila diizinkan atau tombol `"Windows Wi-Fi List…"` saat izin lokasi dimatikan, Wi-Fi Settings…). Klik kanan langsung membuka Wi-Fi Settings.
- **Bluetooth** (`[items] bluetooth = false` bawaan): panel Bluetooth (sakelar radio Bluetooth, daftar perangkat yang dipasangkan, Bluetooth Settings…). Klik kanan langsung membuka Bluetooth Settings.
- **Control Center**: panel Pusat Kontrol Sequoia (lebar 320, ubin konektivitas Wi-Fi/Bluetooth/Airplane Mode, Focus, Stage/Mirror, slider kecerahan Display WMI+DDC/CI asinkron, slider Sound + tombol output, Now Playing, tombol Edit & Screenshot, serta halaman detail Wi-Fi, Bluetooth, Focus, Display dengan sakelar Dark Mode, dan Sound). Klik kanan membuka Quick Settings Windows.
- **Focus** (`[items] focus = "when_active"` bawaan): ikon bulan muncul saat Focus aktif (atau selalu bila `"always"`), membuka panel Focus (Do Not Disturb, durasi 1 jam / sampai 19:00 / sampai 07:00 besok dengan mati otomatis, Focus Settings…). Saat aktif, notifikasi pill diredam.
- **Cuaca** (`[items] weather = false` bawaan): ikon + suhu di bar dan panel Cuaca (suhu 34 pt, H/L, 5 kolom per jam), mengambil data Open-Meteo tiap 15 menit dari koordinat `[weather]` tanpa izin lokasi. **Ganti lokasi langsung di panel**: klik nama kota (ikon pin) → kolom "Search city"; pencarian (geocoding Open-Meteo) hanya berjalan saat menekan Enter dan hanya mengirim teks yang diketik; pilih hasil atau salah satu dari 5 "Saved Locations" terakhir. Pilihan ditulis ke `[weather] city/lat/lon/recent` di config.toml (`recent` = array "Nama|lat|lon", maks 5, dikelola otomatis). Esc/‹ kembali ke cuaca.
- **Lirik** (`[pill] lyrics = false`, `[items] lyrics = false`, `[lyrics] online = false` bawaan): membaca `.lrc` lokal dari `%APPDATA%\wictop\lyrics` (dan opsional LRCLIB bila `online = true`), tampil lewat tombol lirik di pemutar pill dan/atau baris lirik di bar.
- **Notification Center** (klik kiri jam): panel blur di kanan atas (`364 pt`), menampilkan tumpukan notifikasi per aplikasi (bisa diperluas, hapus per kartu, `Clear All`, atau tombol izin jika dimatikan) serta widget **Calendar** dan **Clock**. Klik kanan jam membuka menu tanggal + Date & Time Settings + Windows Notification Center.
- **Ikon Tray** (`[items] tray_icons = "hidden"` bawaan): daftar aplikasi tray latar belakang dibaca secara aman (read-only dari `HKCU\Control Panel\NotifyIconSettings` + proses berjalan, tanpa menyentuh taskbar bawah). Saat `"hidden"`, dapat diakses lewat klik kanan Control Center (submenu `Tray Apps` dengan `Open`/`Quit`); saat `"grouped"`, tampil sebagai tombol `»` di bar.


### Pusat Kontrol Tahoe/Golden Gate yang bisa disunting

Pada gaya Tahoe dan Golden Gate, **Edit Controls** masuk ke mode sunting di dalam panel (Sequoia
tidak berubah). Judul "Edit Controls" dengan tombol **OK** (keluar) dan **Reset** (susunan bawaan).
Klik slot (garis putus, ikon ⇄) membuka daftar "Choose a control" berisi kontrol sekelas (kapsul,
tombol bulat, atau slider); kontrol yang sudah dipakai slot lain bertukar tempat. Slider Display/Sound
dan Now Playing punya badge "−" untuk dihapus dan muncul di "All Controls" untuk ditambahkan lagi;
tinggi panel menyesuaikan. Esc mundur satu langkah (daftar, lalu mode sunting); Enter memilih/OK.
Setiap perubahan langsung disimpan (atomik) ke `config.toml`:

```toml
[control_center]
capsules   = ["wifi", "bluetooth", "airplane"]   # tiga kapsul kolom kiri
focus_slot = "focus"                             # kapsul keempat (kanan)
circles    = ["task_view", "mirror", "dark_mode", "screenshot"]
sliders    = ["display", "sound"]                # 0..2 slider
media      = true                                # Now Playing
```

Id yang salah (tak dikenal, kembar, kelas salah, jumlah salah) membuat kelompok itu kembali ke
bawaan tanpa error. Katalog: kapsul `wifi bluetooth airplane focus hotspot battery_saver night_light
nearby`; bulat `task_view mirror dark_mode screenshot lock show_desktop calculator keyboard magnifier
clock settings`; slider `display sound`. **Airplane Mode** mematikan semua radio lewat
Windows.Devices.Radios dan, saat dimatikan, menyalakan kembali radio yang tadinya menyala (bawaan
Wi-Fi + Bluetooth).

## Pill

Gaya (`[pill] style`, berlaku langsung lewat "Muat ulang config"):

- `notch` (bawaan): menempel di tepi atas layar dengan "telinga" cekung, setinggi bar saat tertutup.
- `island`: pulau hitam mengambang di tengah bar, garis tepi putih tipis.
- `notification`: seperti `island`, tapi tersembunyi saat diam; muncul hanya untuk musik, HUD,
  notifikasi, dan panel.

Keadaan, dari prioritas tertinggi: fullscreen (naik dan memudar) > notifikasi (4,5 dtk, bertahan
selama disorot, klik = tutup) > panel terbuka > HUD volume (1,5 dtk) / kecerahan (1,5 dtk) /
Caps Lock (1,3 dtk) / Copied (1,3 dtk, abaikan burst < 700 ms, tanpa membaca isi clipboard) /
baterai (2,5 dtk; charger dicolok/dicabut, melewati 20/10/5%) > musik (tetap 5 dtk setelah
dijeda) > diam. Antarkeadaan ukurannya dianimasikan dengan pegas; isinya bersilang-pudar. Titik
privasi (hijau kamera, oranye mikrofon) tampil di bar dan di tepi kanan pill (+16 lebar; pada gaya
`notification` pill tetap muncul saat diam selama titik privasi aktif).

Sorotan membesarkan pill sedikit. `open_on_hover = true` (bawaan): panel terbuka setelah 200 ms dan
menutup 250 ms setelah kursor pergi; klik membuatnya "lengket" (menutup 3,5 dtk setelah kursor pergi).
Klik di luar, klik kanan, atau klik kedua di area kosong menutup panel. Di header panel terdapat
tab **Home** (pemutar musik dengan sampul, judul/artis, seek bar, tombol acak/ulang bila didukung,
navigasi lagu, dan tombol output ke panel Suara; atau jam/tanggal/baterai/volume bila tanpa musik),
**Timer** (preset 1–30 mnt, cincin progres oranye, -1m/jeda/henti/+1m, tetap berjalan saat pill
tertutup dan selesai dengan peek 6 dtk + bunyi), **Clipboard** (riwayat hingga 20 entri teks/file
hanya di RAM, tidak pernah ditulis ke disk, menghormati format pengecualian password manager,
`Clear`, bisa dimatikan lewat `[pill] clipboard = false`), **Shelf** (rak referensi file lewat
drag-and-drop, seret keluar hanya salin/tautan, tidak pernah memindah/menghapus file), **System**
(kartu CPU, Memory, Network dengan sparkline 40 sampel, hanya disampel 1 Hz saat tab terbuka),
serta tombol gear untuk membuka `config.toml`. Equalizer mengikuti level keluaran sebenarnya,
diwarnai dari sampul album. Ukuran tiap keadaan, warna, keburaman, dan garis tepi ada di `[pill]`,
`[pill.island]`, `[pill.notch]`.

Kuat sinyal Wi-Fi dibaca dari profil koneksi Windows (tidak butuh izin lokasi).

## Perilaku bar

Semuanya mati secara bawaan.

- `[bar] auto_hide`: bar tersembunyi, muncul saat kursor menyentuh tepi atas.
- `[bar] hide_on_maximized`: bar tersembunyi selama ada jendela dimaksimalkan di monitor itu.
- `[bar] keep_windows_below` (bawaan `true`): jendela biasa yang puncaknya tertinggal di balik bar diturunkan ke bawah bar (hanya ukuran tetap, tanpa polling; dicek saat fokus berganti atau selesai dipindah/dipulihkan).
- `[bar] all_monitors` (kecualikan lewat `exclude_monitors`): bar di setiap monitor.
- Ctrl+drag item status (bahasa, volume, baterai, Wi-Fi, cari) untuk mengubah urutan; seret ke bawah
  keluar bar untuk menyembunyikannya. Hasilnya disimpan di `order.txt` di samping `config.toml`;
  hapus file itu lalu Restart wictop untuk mengembalikan.
- `[items] stats_cpu`, `stats_mem`, `stats_disk`, `stats_net`: sel statistik di bar (klik = Task Manager).

## Sapaan awal ("hello")

Saat wictop mulai, notch menulis "hello" (outline font skrip sistem, Segoe Script, ditelusuri huruf demi
huruf lalu diisi; tanpa aset gambar) selagi seluruh isi bar tersembunyi. Setelah sapaan selesai (3,2 dtk,
atau lebih lama bila pill belum melapor; paling lambat durasi + 2,5 dtk) bar muncul sekaligus dengan fade dan
geser pendek 6 pt mengikuti refresh rate layar. AppBar tetap terdaftar seperti biasa, jadi area kerja tidak
melompat. Latar bar (acrylic/Mica pada Sequoia) dipasang saat bar muncul. Config:
`[startup] hello = true` dan `hello_duration_ms = 3200` (1200..8000); toggle "Hello on Startup" ada di
Settings → General. Dengan "Animation effects" Windows mati: sapaan tampil penuh 700 ms tanpa animasi
menulis, bar muncul dengan fade 120 ms tanpa geser. Dilewati bila `[pill] enabled = false` atau bar
auto-hide / hide_on_maximized. Semua sumber daya sapaan dilepas begitu selesai dan frame clock kembali tidur.

## Struktur

| File | Isi |
|---|---|
| `src/main.rs` | argumen, single instance, panic hook |
| `src/appbar.rs` | `SHAppBarMessage` (ABE_TOP), dilepas di setiap jalur keluar |
| `src/backdrop.rs` | acrylic / Mica dari warna `theme` |
| `src/theme.rs` | tema Windows (gelap/terang, transparansi, kontras tinggi, aksen) → warna bar dan menu |
| `src/wallpaper.rs` | terang wallpaper di bawah bar (WIC, thread sekali pakai) |
| `src/menu/` | mesin dropdown & panel: `model.rs` tata letak/keyboard menu (murni), `draw.rs` gambar menu, `host.rs` blur (Windows.UI.Composition) + animasi buka, `widgets.rs` widget panel bersama (slider, sakelar, header, baris lingkaran), `panel.rs` jendela panel status |
| `src/render.rs` | Direct2D + DirectComposition (WARP, hemat RAM) |
| `src/settings.rs` | jendela Pengaturan bawaan (Direct2D murni, simpan `config.toml` + terapkan langsung) |
| `src/config.rs` | `config.toml` (termasuk gaya `sequoia` / `tahoe` / `golden_gate`) |
| `src/menu/alert.rs` | alert konfirmasi kaca daya (logika murni + jendela kartu/scrim di atas mesin `host`) |
| `src/autostart.rs` | registry `HKCU\...\Run` + `StartupApproved\Run` (hanya nilai `wictop`) |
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

## Asal kode

Kodenya ditulis sendiri. Repo ini untuk pemakaian pribadi: jangan dipublikasikan atau dibagikan,
termasuk exe-nya.
