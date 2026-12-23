# Status

Keadaan saat ini.

## Selesai (ada di kode dan lulus tes otomatis)

- Menu bar: logo, nama aplikasi, judul menu aplikasi (Win32 asli, tabel per aplikasi, Window),
  item status, AppBar `ABE_TOP`, auto-hide, hide-on-maximized, banyak monitor, urutan item (Ctrl+drag).
- Pill: notch/island/notification, pegas, Home (musik), Timer, Clipboard, Shelf, System, HUD, notifikasi, lirik.
- Tiga gaya kaca (Sequoia, Tahoe, Golden Gate), tema terang/gelap, menu dan panel gaya masing-masing.
- Panel: Baterai, Suara, Wi-Fi, Bluetooth, Pusat Kontrol (dengan mode Edit Controls, Airplane Mode), Focus,
  Cuaca (dengan pencarian kota dan lokasi tersimpan), Pusat Notifikasi, Tray.
- Settings bawaan (5 halaman), konfirmasi daya, sapaan "hello", autostart per pengguna, instance tunggal.
- AI Usage (`[ai]`): panel dan angka bar dari log lokal Claude Code dan Codex; mati bawaan ([modul/ai-usage.md](modul/ai-usage.md)).
- Panel Wi-Fi menutup sendiri 700 ms setelah tersambung; pemilih kontrol bisa dinavigasi dengan panah/Enter/Spasi/Esc.
- Stabilisasi: deteksi fullscreen tervalidasi dan dilacak, penahan jendela di bawah bar, `Settle` untuk media.

Tes otomatis (`./build.sh test --release`) mencakup logika murni; lihat tiap berkas di [modul/](modul/).

- Log crash di `%LOCALAPPDATA%\wictop\crash.log` (lokasi, pesan, versi tiap panic); Settings melewati frame saat diminimalkan (belum teruji langsung).

## Batas yang diketahui

- Wi-Fi: jaringan tersembunyi WPA3-only tidak didukung.
- Bluetooth LE: "putus" hanya melepas handle; ikon baterai Bluetooth bergantung pada data yang diberikan Windows.
- Limusic dalam mode remote melapor status tidak stabil dan tidak selalu meneruskan perintah ke HP; wictop
  hanya menstabilkan tampilan (`Settle`), tidak bisa memperbaikinya.
- Game borderless yang sedikit lebih kecil dari monitor utama, atau yang dilaporkan shell sebagai
  Accepts/App, ditolak gerbang ABN(true) dan tidak menyembunyikan notch; `ABN(true)` yang datang saat fokus di
  monitor lain ditolak/pending. Cek ulang hanya sampai 1,75 dtk setelah ABN.
- Bar monitor kedua belum punya penanganan fullscreen sendiri (mengikuti flag yang sama; game fullscreen di
  monitor kedua tidak menyembunyikan apa pun di monitor utama, yang memang benar untuk notch).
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
  terbaca (tidak pernah dibangunkan); angka bukan tagihan resmi. Belum teruji langsung di desktop.
- Kaca: tidak ada refraksi latar yang sebenarnya; tepi dan kilau adalah tiruan visual.
- Wallpaper slideshow bisa terlewat sampai Windows mengumumkan pergantian berikutnya.

## Pengujian

Semua logika murni punya tes otomatis dan tampilan punya pratinjau offscreen. Pemilik memakai dan menguji
secara manual di desktop nyata (tanpa catatan otomatis): Wi-Fi dan Bluetooth (daftar, sambung, kata sandi,
pairing), Pusat Kontrol (Edit Controls, Airplane Mode, sampul musik), Settings, notch, kontrol media, dan
perilaku fullscreen/penahan jendela dalam pemakaian harian. Bug yang ditemukan dari pemakaian itu (halo,
notch hilang, fullscreen palsu, jendela terpotong, bar menimpa video) diperbaiki dari bukti log.

Belum diamati atau diukur secara sistematis: reduce motion, tampilan bar monitor kedua, pemakaian CPU idle
dan kebocoran handle dalam sesi panjang yang bersih (uji buka-tutup panel sudah dilakukan: 180 buka-tutup panel
dan 40 buka-tutup Settings tidak menumpuk; sumber daya sementara turun sekitar 90 detik setelah panel ditutup),
dan perilaku game borderless tertentu (lihat batas di atas).

## Roadmap sisa

- Toggle sungguhan Battery Saver (Hotspot dan Night Light sudah ada dan teruji langsung).
- Uji CPU idle dan kebocoran handle yang bersih.
- Installer (terakhir).
