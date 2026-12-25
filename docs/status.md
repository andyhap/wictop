# Status

Keadaan saat ini.

## Selesai (ada di kode dan lulus tes otomatis)

- Menu bar: logo, nama aplikasi, judul menu aplikasi (Win32 asli, tabel per aplikasi, Window),
  item status, AppBar `ABE_TOP`, auto-hide, hide-on-maximized, banyak monitor, urutan item (Ctrl+drag).
- Pill: notch/island/notification, pegas, Home (musik), Timer, Clipboard, Shelf, System, Calendar (hanya tanggal; [modul/pill.md](modul/pill.md#tab-calendar)), HUD, notifikasi, lirik.
- Tiga gaya kaca (Sequoia, Tahoe, Golden Gate), tema terang/gelap, menu dan panel gaya masing-masing.
- Warna aksen di Settings (Appearance > Accent Color: Blue / Windows Accent / Custom `#RRGGBB`, `[menu] highlight`); teks di atas aksen Windows otomatis putih/hitam ([modul/tema.md](modul/tema.md#aksen-dan-teks-di-atasnya)). Logika murni dan pratinjau offscreen teruji; mengetik di kolom kode, tempel (Ctrl+V), dan hot reload panel terbuka belum teruji langsung di desktop pemilik.
- Panel: Baterai, Suara, Wi-Fi, Bluetooth, Pusat Kontrol (dengan mode Edit Controls, Airplane Mode), Focus,
  Cuaca (dengan pencarian kota dan lokasi tersimpan), Pusat Notifikasi, Tray.
- Settings bawaan (5 halaman), konfirmasi daya, sapaan "hello", autostart per pengguna, instance tunggal.
- AI Usage (`[ai]`): panel dan angka bar dari log lokal Claude Code dan Codex; mati bawaan ([modul/ai-usage.md](modul/ai-usage.md)).
- Panel Wi-Fi menutup sendiri 700 ms setelah tersambung; pemilih kontrol bisa dinavigasi dengan panah/Enter/Spasi/Esc.
- Stabilisasi: deteksi fullscreen tervalidasi dan dilacak, penahan jendela di bawah bar, `Settle` untuk media.
- About: baris "Made by" dan cek versi GitHub saat tombol diklik (token di Credential Manager; [modul/about-update.md](modul/about-update.md), [rilis.md](rilis.md)); sudah dicoba pemilik dengan token nyata terhadap GitHub.
- About **Install Update** (26 Des 2026): bila terpasang lewat pemasang dan rilis punya `wictop-setup.exe`, unduh (token ke `api.github.com`, CDN tanpa token), periksa ukuran/SHA-256, jalankan `/S --run`; bagian murni teruji, **unduhan/pemasangan sungguhan belum diuji** (butuh rilis nyata; pemasang sendiri belum pernah dijalankan di Windows).
- Installer `wictop-setup.exe` (`installer/`, [installer.md](installer.md)): pasang/perbarui/copot per pengguna, mode senyap; dibangun dan lulus tes murni, belum dijalankan di Windows (belum teruji langsung); tidak ditandatangani (SmartScreen).
- Log crash di `%LOCALAPPDATA%\wictop\crash.log` (lokasi, pesan, versi tiap panic); Settings melewati frame saat diminimalkan (belum teruji langsung).
- Pusat Notifikasi: Clear/tutup diingat di RAM dan disaring dari bacaan berikutnya; bila `ClearNotifications` gagal, tiap notifikasi dihapus satu per satu.
- Pusat Kontrol: ubin muncul berurutan saat dibuka (Tahoe/Golden Gate per ubin, Sequoia per baris); menu dropdown tetap fade. Biaya terukur ±250 ms CPU (satu core) per buka, 0 saat idle. Menu dan panel kartu memakai tepi kaca yang sama.
- Poles tampilan (26 Des 2026): ikon header pill dan tombol pemutar berupa vektor (`pill/icons.rs`, tab Home berikon rumah), teks bar Medium, tab Calendar lebih besar dan lega, pemutar lebih lega (tinggi isi panel minimum 122 pt) tanpa tombol output, progress bar 6 pt; Settings dan About berikon kotak berwarna; pratinjau tiga gaya di Appearance memakai gambar asli (`assets/look-*.jpg`, [modul/settings.md](modul/settings.md)). Tampilan nyata sudah dilihat pemilik di build dev.
- Animasi konten dibatasi 60 fps (`MAX_FPS` di `frame.rs`), pill 90 fps (`PILL_FPS`); lihat [pengembangan.md](pengembangan.md).

Tes otomatis (`./build.sh test --release`) mencakup logika murni; lihat tiap berkas di [modul/](modul/).

## Batas yang diketahui

- Wi-Fi: jaringan tersembunyi WPA3-only tidak didukung.
- Lirik split (tab Home): pergantian baris hanya terdeteksi lewat repaint equalizer (33 ms saat lagu diputar dan panel terbuka), jadi bila efek gerak Windows dimatikan atau layar terkunci, kolom tidak maju sampai ada repaint lain; lebar notch 598 pt / pulau 560 pt tidak dijepit ke lebar layar (layar sangat sempit dengan skala tinggi tidak ditangani); transisi lebar saat split menyala di tengah panel terbuka berupa "buka dari tengah" (isi langsung tertata lebar, terungkap selagi bentuk melebar); tampilan nyata, kehalusan gulir, dan klik-lompat sudah diuji pemilik di desktop (26 Des 2026).
- Tab Calendar: hanya tanggal (tanpa acara Google/Outlook); hari berganti lewat satu timer tengah malam, jadi mengubah jam sistem saat tab terbuka baru terbaca di tengah malam berikutnya atau saat tab dibuka lagi; nama bulan/hari, awal pekan Windows, dan tampilan nyata sudah diuji pemilik di desktop (26 Des 2026).
- Bluetooth LE: "putus" hanya melepas handle; ikon baterai Bluetooth bergantung pada data yang diberikan Windows.
- Limusic dalam mode remote melapor status tidak stabil dan tidak selalu meneruskan perintah ke HP; wictop
  hanya menstabilkan tampilan (`Settle`), tidak bisa memperbaikinya.
- Game borderless yang sedikit lebih kecil dari monitor utama, atau yang dilaporkan shell sebagai
  Accepts/App, ditolak (gerbang ABN(true) dan jalur foreground memakai syarat `decide` yang sama) dan tidak
  menyembunyikan notch. Gerbang ABN(true) hanya mengecek ulang sampai 1,75 dtk; game yang baru mengambil fokus
  lebih lama (mis. Silver Palace) ditangkap jalur foreground saat ia menjadi jendela depan (belum teruji
  langsung di game itu). Game yang tak pernah menjadi jendela depan dan tak mengirim ABN tidak terdeteksi;
  `ABN(true)` saat fokus di monitor lain ditolak sampai jendelanya menjadi jendela depan.
- Tombol Windows saat fullscreen memunculkan bar dan notch selama Start/Search terbuka (tidak di mode
  `auto_hide`; Alt+Tab/Win+Tab tidak memunculkan bar). Masuk fullscreen bisa tertunda sampai 1 dtk bila event
  foreground tidak datang (polling 1 dtk).
- Bar monitor kedua (`all_monitors`) turun di bawah aplikasi fullscreen di monitornya sendiri (`Bar::sync_secondary_fullscreen`: jendela depan menutup monitor itu + status shell, dilacak sampai jendelanya selesai; dipicu event foreground, polling 1 dtk, dan ABN di bar itu). Tidak menyentuh bar/notch utama; fullscreen di monitor utama tidak menyembunyikan bar kedua. Belum teruji langsung di game/video di monitor kedua; bila shell tidak melaporkan "busy" untuk monitor kedua, bar tetap terlihat (gagal ke arah aman).
- Fullscreen: jendela fullscreen yang berganti HWND tanpa ABN(true) baru melepas flag; overlay besar tanpa
  `WS_EX_TRANSPARENT`/`WS_EX_TOOLWINDOW` dianggap penutup.
- Penahan jendela: aplikasi yang memaksa posisinya sendiri bisa bergeser berulang saat fokus berganti
  (dibatasi sekali per 500 ms per jendela); hanya jendela foreground yang dikoreksi; jendela tanpa `WS_CAPTION`
  tidak disentuh.
- Popup Background Apps: klik kanan sebuah ikon menutup popup lalu menu asli aplikasi tampil. Menahan popup tetap
  terbuka sudah dicoba (23 Des 2026) dan dihapus karena tidak berfungsi di mesin pemilik; menerima batas ini.
- AI Usage: Claude Code dan Antigravity tidak punya persen limit (hanya Codex menyediakan `rate_limits`); Antigravity
  tidak didukung sama sekali (SQLite+blob tanpa format terdokumentasi); format log Codex belum diverifikasi pada data
  nyata; format log semua alat bisa berubah tanpa pemberitahuan; WSL harus sedang berjalan agar log di dalamnya
  terbaca (tidak pernah dibangunkan); angka bukan tagihan resmi. Sudah diuji pemilik di desktop (26 Des 2026).
- Bluetooth: setelah "forget" lalu pairing ulang dalam sesi boot yang sama, pairing bisa gagal (juga lewat Pengaturan
  Windows) sampai laptop di-restart; bukti (BTHUSB 16/18) menunjuk driver/stack Windows, bukan wictop.
- Pusat Notifikasi: `ClearNotifications` mengembalikan 0x80070490 di mesin pemilik, jadi Clear memakai fallback
  per-notifikasi; notifikasi yang datang tepat di antara dua bacaan tidak ikut ditandai. Tombol tutup pada kartu
  tumpukan (grup) hanya menghapus notifikasi teratas grup.
- Batas 60 fps (pill 90 fps) membuat animasi di layar 165-180 Hz sedikit kurang halus dibanding tanpa batas (pilihan sadar
  demi GPU); animasi buka/tutup panel (Composition) tidak terpengaruh. Biaya CPU/GPU pill pada 90 fps belum diukur.
- Equalizer notch (saat musik diputar) memakai timer 33 ms (sekitar 30 gambar ulang per detik) dan memanggil
  `SetWindowRgn` pada sebagian besar frame walau bentuknya tetap; GPU sekitar 3%. **Sengaja tidak diubah** (keputusan
  pemilik: berisiko merusak tampilan menu bar). Jangan dioptimalkan tanpa permintaan.
- Cek versi GitHub memerlukan token fine-grained (repo privat) dan rilis dengan tag; tidak ada jalan ke "Set Token"
  saat status "Up to date" (muncul setelah galat). Riwayat clipboard Windows bisa merekam token yang ditempel.
- Penyebab crash 22:47 pada 22 Des 2026 tidak diketahui (tak ada log saat itu); `crash.log` akan mencatat berikutnya.
- Kaca: tidak ada refraksi latar yang sebenarnya; tepi dan kilau adalah tiruan visual.
- Warna aksen: aksen sangat terang (mis. emas) tetap kurang kontras pada simbol aktif Tahoe/Golden Gate (simbol berwarna aksen di atas lingkaran putih); "Custom" dan "Blue" selalu memakai teks putih di atas aksen, tanpa penyesuaian kecerahan. Kolom kode warna memakai kursor statis dan hanya mendukung mengetik di ujung (tanpa memindah kursor di tengah isi).
- Wallpaper slideshow bisa terlewat sampai Windows mengumumkan pergantian berikutnya.

## Pengujian

Semua logika murni punya tes otomatis dan tampilan punya pratinjau offscreen. Pemilik memakai dan menguji
secara manual di desktop nyata (tanpa catatan otomatis): Wi-Fi dan Bluetooth (daftar, sambung, kata sandi,
pairing), Pusat Kontrol (Edit Controls, Airplane Mode, sampul musik), Settings, notch, kontrol media, dan
perilaku fullscreen/penahan jendela dalam pemakaian harian. Bug yang ditemukan dari pemakaian itu (halo,
notch hilang, fullscreen palsu, jendela terpotong, bar menimpa video) diperbaiki dari bukti log.

Belum diamati atau diukur secara sistematis: reduce motion, pemakaian CPU idle
dan kebocoran handle dalam sesi panjang yang bersih (uji buka-tutup panel sudah dilakukan: 180 buka-tutup panel
dan 40 buka-tutup Settings tidak menumpuk; sumber daya sementara turun sekitar 90 detik setelah panel ditutup),
dan perilaku game borderless tertentu (lihat batas di atas).

## Roadmap sisa

- Battery Saver sungguhan: tile tetap membuka Settings. Diuji langsung (26 Des 2026, laptop pemilik di baterai): menulis ambang Energy Saver (`ESBATTTHRESHOLD` DC = 100 + `PowerSetActiveScheme`) berhasil tanpa admin dan bisa dipulihkan, tetapi Energy Saver TIDAK menyala dalam 12 detik (Windows baru menilai ulang saat persen baterai/sumber daya berubah), jadi bukan toggle langsung dan tidak dipakai. Mode daya pabrikan laptop (WMI vendor) ditolak tanpa administrator (Access denied). Jalan lain hanya otomasi UI halaman Settings (rapuh).
- Uji CPU idle dan kebocoran handle yang bersih.
- Installer (terakhir).
