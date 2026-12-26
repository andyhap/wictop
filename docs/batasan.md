# Batas yang diketahui

Perilaku yang disengaja atau keterbatasan dari Windows/aplikasi lain. Fitur dan cara kerjanya ada di
[fitur.md](fitur.md) dan [modul/](modul/).

## Bar dan fullscreen

- Game borderless yang sedikit lebih kecil dari monitor utama, atau yang dilaporkan shell sebagai Accepts/App,
  ditolak (gerbang ABN(true) dan jalur foreground memakai syarat `decide` yang sama) dan tidak menyembunyikan notch.
  Gerbang ABN(true) mengecek ulang sampai 1,75 dtk; game yang mengambil fokus lebih lama ditangkap jalur foreground
  saat ia menjadi jendela depan. Game yang tak pernah menjadi jendela depan dan tak mengirim ABN tidak terdeteksi;
  `ABN(true)` saat fokus di monitor lain ditolak sampai jendelanya menjadi jendela depan.
- Tombol Windows saat fullscreen memunculkan bar dan notch selama Start/Search terbuka (tidak di mode `auto_hide`;
  Alt+Tab/Win+Tab tidak memunculkan bar). Bar tanpa latar memakai kaca selama itu. Masuk fullscreen bisa tertunda sampai 1 dtk bila event foreground tidak
  datang (polling 1 dtk).
- Bar monitor kedua (`all_monitors`) turun di bawah aplikasi fullscreen di monitornya sendiri; fullscreen di monitor
  utama tidak menyembunyikan bar kedua. Bila shell tidak melaporkan "busy" untuk monitor kedua, bar tetap terlihat
  (gagal ke arah aman).
- Jendela fullscreen yang berganti HWND tanpa ABN(true) baru melepas flag; overlay besar tanpa
  `WS_EX_TRANSPARENT`/`WS_EX_TOOLWINDOW` dianggap penutup.
- Penahan jendela: aplikasi yang memaksa posisinya sendiri bisa bergeser berulang saat fokus berganti (dibatasi sekali
  per 500 ms per jendela); hanya jendela foreground yang dikoreksi; jendela tanpa `WS_CAPTION` tidak disentuh.
- Popup Background Apps: klik kanan sebuah ikon menutup popup lalu menu asli aplikasi tampil (popup tidak bisa
  ditahan tetap terbuka).

## Pill

- Lirik split (tab Home): pergantian baris hanya terdeteksi lewat repaint equalizer (33 ms saat lagu diputar dan panel
  terbuka), jadi bila efek gerak Windows dimatikan atau layar terkunci, kolom tidak maju sampai ada repaint lain.
  Lebar notch 598 pt / pulau 560 pt tidak dijepit ke lebar layar. Transisi lebar saat split menyala di tengah panel
  terbuka berupa "buka dari tengah".
- Tab Calendar: hanya tanggal (tanpa acara Google/Outlook); hari berganti lewat satu timer tengah malam, jadi mengubah
  jam sistem saat tab terbuka baru terbaca di tengah malam berikutnya atau saat tab dibuka lagi.
- Pemutar yang mengontrol perangkat lain (mis. mode remote) bisa melapor status SMTC tidak stabil dan tidak selalu
  meneruskan perintah; wictop hanya menstabilkan tampilan (`Settle`).
- Equalizer notch memakai timer 33 ms (±30 gambar ulang per detik) dan memanggil `SetWindowRgn` pada sebagian besar
  frame. Sengaja dibiarkan; jangan dioptimalkan tanpa uji tampilan bar menyeluruh.
- Animasi konten dibatasi 60 fps, pill 90 fps ([animasi.md](animasi.md)): di layar ≥144 Hz sedikit kurang halus
  dibanding tanpa batas (pilihan sadar demi GPU); animasi buka/tutup panel (Composition) tidak terpengaruh.

## Panel dan sistem

- Wi-Fi: jaringan tersembunyi WPA3-only tidak didukung.
- Bluetooth LE: "putus" hanya melepas handle; ikon baterai Bluetooth bergantung pada data yang diberikan Windows.
  Pairing ulang setelah "forget" dalam sesi boot yang sama bisa gagal di sebagian driver (juga lewat Pengaturan Windows).
- Pusat Notifikasi: bila `ClearNotifications` gagal, Clear memakai penghapusan per-notifikasi; notifikasi yang datang
  tepat di antara dua bacaan tidak ikut ditandai. Tombol tutup pada kartu tumpukan (grup) hanya menghapus notifikasi
  teratas grup.
- Aksi tray lewat UI Automation bisa lambat (beberapa detik) bila Invoke taskbar Windows sendiri lambat.
- AI Usage: Claude Code dan Antigravity tidak punya persen limit (hanya Codex menyediakan `rate_limits`); Antigravity
  tidak didukung (SQLite+blob tanpa format terdokumentasi); format log semua alat bisa berubah tanpa pemberitahuan;
  WSL harus sedang berjalan agar log di dalamnya terbaca (tidak pernah dibangunkan); angka bukan tagihan resmi.
- Battery Saver: tile membuka halaman Settings Windows (tidak ada API toggle langsung tanpa admin).
- Wallpaper slideshow bisa terlewat sampai Windows mengumumkan pergantian berikutnya.

## Tampilan

- Kaca: tidak ada refraksi latar yang sebenarnya; tepi dan kilau adalah tiruan visual ([modul/tema.md](modul/tema.md)).
- Warna aksen: aksen sangat terang (mis. emas) kurang kontras pada simbol aktif Clear/Frosted; "Custom" dan "Blue"
  selalu memakai teks putih di atas aksen. Kolom kode warna memakai kursor statis dan hanya mendukung mengetik di ujung.

## Update dan installer

- Cek versi memerlukan rilis bertag. Tanpa token, GitHub membatasi jumlah permintaan per alamat IP. "Set Token"
  hanya muncul setelah galat 401, 404, atau batas laju. Riwayat clipboard Windows bisa merekam token yang ditempel.
- Install Update hanya untuk pemasangan lewat `wictop-setup.exe`; pemasang tidak ditandatangani (SmartScreen).
- Penyebab crash yang terjadi sebelum `crash.log` ada tidak bisa diketahui; sejak itu tiap panic tercatat.

## Pengujian

Logika murni punya tes otomatis (`./build.sh test --release`) dan tampilan punya pratinjau offscreen
([pengembangan.md](pengembangan.md#tes-render-offscreen)). Perilaku Win32 yang tidak bisa diuji otomatis (AppBar,
fullscreen, penahan jendela, radio, installer) diuji manual di desktop. Pengukuran performa memakai CPU, GPU, dan RAM
proses wictop ([pengembangan.md](pengembangan.md#performa-animasi)).
