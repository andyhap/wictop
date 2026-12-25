# Modul pill (`src/pill/`)

**Tujuan.** Pill ala Dynamic Island: jendela `WictopPill` sendiri (dimiliki bar, selalu di atasnya),
animasi pegas antarkeadaan dalam satu gaya (`notch`/`island`/`notification`), panel dengan tab, dan input.
Logika dipisah dari Win32: `state.rs` dan `shape.rs` murni.

## Berkas

| Berkas | Isi |
|---|---|
| `mod.rs` | jendela, timer, region klik, input, penghubung ke `state`/`shape`/`draw`; pesan lokal `WM_*` ([../arsitektur.md](../arsitektur.md)); API untuk bar (`media_play_pause`, `media_previous`, `media_next`, `fullscreen`, `follow`, `ensure_above`) |
| `state.rs` | `Machine`: event masuk → `Mode` + efek timer. Prioritas mode: fullscreen (`Hidden`) > notifikasi > panel terbuka > HUD (volume/baterai/kecerahan/Caps Lock/Copied) > musik > timer > diam. Juga `MediaHold` (musik tetap 5 dtk setelah dijeda; sesi hilang baru dipercaya setelah 1,5 dtk), `Fade`, `motion` |
| `shape.rs` | geometri pulau/notch dan `Morph` (pegas bentuk), penjepitan nilai config; `Mode::Hidden` = naik keluar layar dan memudar |
| `spring.rs` | pegas teredam analitik (hasil sama pada laju frame berapa pun; target boleh berganti di tengah gerak). Parameter pegas bentuk ada di `state::motion` (response, redaman): buka 0,48/0,82, tutup 0,42/0,90, antar-aktivitas 0,36/0,82 (25 Des 2026: redaman dinaikkan dari 0,64/0,86/0,72 supaya tidak terlalu memantul; Animasi Windows mati = 0,2/1,0) |
| `draw.rs` | gambar bentuk dan isi tiap keadaan |
| `media.rs` | pembaca SMTC di thread sendiri, `Command`, `Settle` (di bawah) |
| `notices.rs` | notifikasi Windows lewat `UserNotificationListener`; yang dicek tiap detik hanya penghitung perubahan SQLite database notifikasi (48 byte), daftar diambil bila penghitung berubah. Clear/Remove diteruskan ke Windows, tetapi hasilnya bisa gagal diam-diam; karena itu kunci notifikasi yang dibersihkan pengguna (Id + waktu pembuatan + hash identitas aplikasi) disimpan di RAM (`Dismissed`, maks 2000, dibuang setelah 3 bacaan tanpa kunci itu) dan disaring dari setiap bacaan, supaya yang lama tidak muncul lagi saat ada notifikasi baru. Bila `ClearNotifications` mengembalikan galat (terukur: 0x80070490 sementara Windows tetap menyimpan semuanya), thread pekerja yang sama lanjut `RemoveNotification(id)` berurutan untuk setiap id snapshot saat Clear ditekan (`clear_fallback_plan`, murni dan teruji); bila Clear berhasil, cadangan tidak jalan. Logo aplikasi dimuat lazy (setelah Notification Center dibuka atau kursor mendekati jam); `SNAPSHOT_VERSION` naik tiap snapshot berubah dan panel Notification Center berdetak 300 ms (`NC_TICK_MS`), membangun ulang isi hanya bila versi berubah atau tiap 2 dtk (`nc_refresh_due`), jadi logo yang baru selesai dimuat tampil sekitar 0,3 dtk setelah pembukaan pertama (dulu menunggu refresh 2 dtk). Cache ikon di disk (agar langsung ada sejak awal tanpa memuat pustaka gambar) belum dibuat. |
| `lyrics.rs` | lirik `.lrc` lokal (`%APPDATA%\wictop\lyrics`), opsional LRCLIB (satu-satunya layanan daring) bila `[lyrics] online`; cache RAM maks 32 lagu; logika murni `row` (isi baris lirik notch) dan `needs_load` (cari ulang) serta `switch_toml` (hasil tombol lirik ke config); logika murni tampilan split (`split_active`, `active_index`, `scroll_target`, `visible_range`, `emphasis`, `line_alpha`, `edge_fade`, `display`); lihat [Lirik](#lirik) |
| `clipboard.rs`, `shelf.rs`, `timer.rs`, `sysmon.rs` | tab Clipboard (RAM saja, maks 20, hormati format pengecualian password manager), Shelf (hanya path, tidak memindah/mengubah/menghapus file), Timer (logika murni, tanpa timer Win32 saat berhenti), System (CPU/RAM/jaringan 1 Hz hanya saat tab terlihat) |
| `calendar.rs` | tab Calendar: logika tanggal murni dan teruji (tahun kabisat, hari dalam bulan, hari dalam pekan lewat algoritma tanggal sipil, grid 6x7 dengan penanda bulan lain, geser bulan dengan batas Jan 1601..Des 9999, `until_midnight`) dan `Calendar` (hari ini, bulan yang dilihat, awal pekan); hanya `today`, `ms_until_midnight`, `system_week_start`, dan `Labels::load` menyentuh Win32 (nama bulan/hari lewat `bar/clock.rs`) |

## Tab Calendar

Tab ke-6 (ikon U+E787), hanya tanggal, tanpa acara dan tanpa jaringan; klik jam di bar/notch tetap membuka
Pusat Notifikasi. Isi: judul "Bulan Tahun" (bahasa Windows), tombol `<` `>`, tombol `Today` (muncul hanya saat
melihat bulan lain), nama hari, grid 6x7. Tanggal bulan lain redup, akhir pekan bersemu merah muda, hari ini =
lingkaran biru. Roda mouse di atas panel = ganti bulan (atas = mundur). Klik pada grid tidak menutup panel
(`Hit::CalGrid`).

- **Awal pekan** mengikuti Windows (`GetLocaleInfoEx(LOCALE_IFIRSTDAYOFWEEK)`, dibaca tiap tab muncul); bila
  gagal atau nilainya tak wajar, Senin (bawaan ISO 8601). Penomoran internal 0 = Minggu.
- **Batas**: bulan yang dilihat dijepit ke Januari 1601 .. Desember 9999 (rentang `SYSTEMTIME` yang aman untuk
  nama bulan); tombol di batas diredupkan tanpa area klik. Sel redup bisa berupa tanggal 1600/10000, hanya angka.
- **Ukuran**: panel terbuka untuk tab ini lebih tinggi (`calendar::BODY_H` = 196 pt di bawah header; notch =
  strip bar + 196, pulau = 28 + 196), diterapkan lewat `Sizes::tall_open` yang diset `refresh()` menurut tab;
  nilai config yang lebih besar tetap dipakai. Lebar tidak berubah. `Sizes::window` menyiapkan tinggi itu selama
  `[pill] calendar = true` (jendela dipotong region, jadi ruang kosong tidak terlihat). Transisi antar-tab memakai
  pegas bentuk yang sama.
- **Hari berganti**: `TIMER_CALENDAR` (id 40) satu kali menuju tengah malam (`until_midnight`), dipasang saat
  tab terlihat dan dilepas saat tab/panel tertutup; tak ada timer lain, tak ada kerja saat tab tak terlihat.
  Tiap tab muncul, kalender dibuat ulang (bulan sekarang, hari ini, awal pekan, nama). Saat tengah malam,
  tampilan ikut pindah bulan hanya bila sedang melihat bulan hari lama (`Calendar::roll`).
- Tes: logika di `calendar.rs`, ukuran di `shape.rs`; pratinjau `./build.sh test --release render_calendar_tab -- --ignored`
  (PNG `wictop-cal-*.png` di `%TEMP%`).

## Alur keadaan

Input/data → `Machine::handle(Event)` → `Vec<Effect>` (`Start/Stop(Timer, ms)`) → `Pill::send` memasang
timer Win32 (id mulai `TIMER_MACHINE` = 10) → `refresh()` menghitung ulang `mode()`, target bentuk, dan
`morph.retarget` setiap kali. Karena `refresh` dijalankan di setiap `send`, target tidak tersangkut di `Hidden`
setelah `Fullscreen(false)` (dibuktikan tes `leaving_hidden_reaches_visible_target`). Event yang datang saat
fullscreen (media, volume, notifikasi) hanya mengubah state; mode dihitung ulang setelah fullscreen selesai.

## Media dan `Settle`

- Perintah: `Command::{Previous, SetPlaying(bool), Next, Seek(ms), ToggleShuffle, CycleRepeat}`. Putar/jeda
  **eksplisit** (`TryPlayAsync`/`TryPauseAsync`); toggle hanya cadangan bila perintah eksplisit gagal dan
  status sesi masih berlawanan.
- Pemutar remote (mis. Limusic mengontrol HP) melapor status/posisi bolak-balik. `Settle` (murni) membuka
  **jendela 1500 ms** setelah putar/jeda atau seek pengguna: laporan yang bertentangan dengan niat
  diabaikan (tampilan tetap niat); jendela menutup saat laporan cocok (seek: dalam 2,5 dtk dari
  target + waktu berlalu bila playing), saat waktu habis, atau saat judul lagu berubah. Next/Previous tidak
  membuka jendela. Tampilan berubah langsung (optimistis) saat diklik (`Pill::begin_play_pause`).
- Di luar jendela, tampilan mengikuti SMTC apa adanya; flapping tidak ditambal. Perilaku nyata dengan
  Limusic **belum teruji langsung** ([../status.md](../status.md)).

## Lirik

- **Tombol lirik** (ikon gelembung, kiri bawah baris transport) dan klik baris lirik di bar memanggil
  `Pill::switch_lyrics`. Menyalakan = `[pill] lyrics = true` **dan** `[lyrics] online = true`; mematikan =
  `[pill] lyrics = false` saja (`online` tidak disentuh). Disimpan atomik lewat `persist::save_config`
  (`lyrics::switch_toml` murni dan teruji; tidak menyentuh disk di bawah `#[cfg(test)]`), lalu pill
  mengirim `bar::WM_RELOAD_CONFIG` ke bar: `reload()` memanggil `pill::reconfigure` dan `settings::sync_config`,
  sehingga sakelar "Lyrics in Music Player" / "Find Lyrics Online" di Settings ikut berubah.
- **Config sumber kebenaran**: `reconfigure` (Settings, Reload Config, tombol) selalu mengisi `lyrics_on`
  dari `[pill] lyrics` dan `lyrics_online` dari `[lyrics] online`. Bila simpan gagal, perubahan hanya berlaku
  di RAM sampai config dimuat ulang.
- **Baris lirik notch** (`lyrics::row`): baris aktif; bila lirik ada tapi belum ada baris aktif = nama artis;
  bila tidak ada lirik: "Searching lyrics…" (`online` nyala dan pencarian berjalan), "No lyrics found"
  (`online` nyala dan selesai tanpa hasil), "Turn on Find Lyrics Online in Settings" (`online` mati dan tak
  ada `.lrc` lokal).
- **Cache**: hasil kosong ikut disimpan untuk sesi, bertanda apakah pencarian daring ikut jalan.
  `needs_load`: hasil kosong yang dicari **tanpa** daring dicari ulang begitu `online` menyala (lewat
  `reconfigure` → `sync_lyrics`); hasil kosong **dengan** daring final untuk sesi. Permintaan jaringan hanya
  terjadi saat lirik diinginkan (notch atau bar) dan `online` nyala; mematikan `online` menghentikan
  pencarian berikutnya (permintaan yang sudah berjalan selesai sendiri).
- Baris lirik di bar memakai sumber yang sama (`lyric_lines`); tidak ada perubahan perilakunya.
- **Tampilan split** (tab Home di panel terbuka): kiri pemutar (sampul, judul, artis, seek, transport, tata letak
  sama dengan panel normal, lebar 300 pt), garis pemisah tipis, kanan kolom lirik. Aktif **hanya** bila tab Home,
  `lyrics_on`, ada lagu, **dan** lirik termuat (`lyrics::split_active`); mencari, "No lyrics found", petunjuk Find
  Lyrics Online, dan lirik mati tetap pemutar biasa dengan baris status di bawah judul. Latar tetap hitam.
- **Ukuran**: `Sizes::wide_open` (diset `refresh()` dari `Pill::split_on`, seperti `tall_open` untuk Calendar)
  melebarkan badan panel menjadi `shape::SPLIT_W` = 560 pt (notch: + dua telinga = 598 pt; pulau 560) dan tinggi
  isinya minimal `SPLIT_H` = 118 pt (normal 122). Nilai config yang lebih besar tetap dipakai; keadaan lain tidak
  berubah. Jendela (`Sizes::window`) selalu disiapkan selebar itu (dipotong region, tidak terlihat) supaya tombol
  lirik tidak perlu mengubah ukuran jendela. `sync_split` memanggil `refresh()` hanya saat keputusan berubah
  (lagu ganti, lirik selesai dimuat, tombol lirik, pindah tab).
- **Kolom lirik** (`draw_lyric_column`): jendela `visible_range` (3 baris di tiap sisi posisi gulir). Satu font
  semi-tebal 15 pt diskalakan (transform Direct2D) dari 0,82 (baris lain) ke 1,0 (baris aktif) menurut
  `emphasis` jarak ke posisi gulir; tinggi, skala, keburaman (`line_alpha`: 1,0 / 0,5 / turun ke 0,35) dan posisi
  kontinu. Baris aktif putih, maks. 2 baris (`Cache::fit` memotong dengan elipsis; hasil ukur DirectWrite
  di-cache), baris lain 1 baris berelipsis; tepi atas/bawah memudar 26 pt (`edge_fade`, hanya alpha). Baris
  kosong (jeda instrumental) tampil "• • •" redup.
- **Gulir**: satu `Spring` (`lyric_scroll`, periode 0,34 dtk, redaman kritis = tanpa pantulan) menuju indeks baris
  aktif (`scroll_target`; intro = -1 sehingga baris pertama muncul sebagai "berikutnya"). Target dihitung di
  `paint_with` (`sync_scroll`) dari posisi putar, jadi benar juga saat jeda atau seek; frame (`frame()`, dibatasi
  `MAX_FPS`) hanya berjalan selama pegas bergerak. Lompatan jauh (seek) dipotong `MAX_SCROLL_JUMP` (5 baris) supaya
  tidak melesat; saat split baru aktif atau efek gerak Windows dimatikan, posisi langsung benar tanpa gulir.
  Tidak ada timer baru: pergantian baris terdeteksi lewat repaint equalizer yang sudah ada (33 ms saat lagu
  diputar dan panel terbuka di Home).
- **Klik**: kolom lirik menyerap klik (`Hit::LyricCol`, pola `Hit::CalGrid`) dan tidak menutup panel. Klik
  sebuah baris (`Hit::LyricLine`) melompat ke waktunya lewat `Pill::seek_to` (SMTC `Seek` + `Settle`, sama dengan
  melepas seret seek bar) bila sumber mendukung seek.
- Tes: logika di `lyrics.rs` (tabel keputusan split, jendela, gulir, alpha, pudar tepi) dan `shape.rs` (lebar/tinggi
  semua gaya, config lebih besar menang, jendela cukup); pratinjau
  `./build.sh test --release render_lyric_split -- --ignored` (PNG `wictop-lyr-*.png` di `%TEMP%`).

## Invarian dan jebakan

- Pill tidak boleh membuat bar menaikkan z-order (`follow` hanya memanggil `SetWindowPos` bila perlu, karena
  tiap panggilan memicu `WM_WINDOWPOSCHANGED` di kedua jendela).
- Timer hanya hidup selama ada yang bergerak atau berubah (`schedule()`); diam = nol kerja.
- Clipboard tidak pernah ditulis ke disk atau dicatat; `[pill] clipboard = false` = tidak membaca sama sekali.
- `Machine` harus tetap benar bila `Fullscreen(false)` datang dua kali atau tanpa `true` sebelumnya.

## Tes

`state.rs` (urutan event, prioritas mode, fullscreen idempoten, event saat fullscreen), `shape.rs` (notch
tidak pernah meninggalkan tepi layar, pulau tidak menembus layar, hidden naik dan memudar), `media.rs`
(`Settle`), `timer.rs`, `clipboard.rs`, `lyrics.rs`, `sysmon.rs`.

## Ikon

- Ikon header (tab Home/Timer/Clipboard/Shelf/System/Calendar dan gear) serta tombol pemutar (play, pause,
  sebelumnya, berikutnya, acak, ulang, ulang satu, lirik) digambar sebagai vektor di `pill/icons.rs`
  (kotak 24, garis seragam 2,1 dengan ujung/sambungan membulat; bentuk terisi untuk play/pause/rumah) agar
  tebal dan rapi di ukuran kecil. Desain sendiri, bukan aset pihak lain. Tab Home berikon rumah.
- Ikon font yang tersisa (panah kalender, ikon bar) ditebalkan sedikit lewat `ui_util::draw_text_bold`
  (gambar ulang bergeser 0,2-0,4 pt) karena Segoe Fluent Icons hanya punya satu bobot. Teks judul/kecil bar
  memakai bobot Medium.
- Tombol output/volume di pemutar dihapus (slider volume HUD tetap); panel Suara tetap bisa dibuka dari ikon
  volume bar. Progress bar pemutar 6 pt (8 pt saat disorot).
- Panel terbuka punya tinggi isi minimum `shape::OPEN_BODY_MIN` = 122 pt (nilai config lebih kecil dinaikkan).
