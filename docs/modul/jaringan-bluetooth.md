# Wi-Fi dan Bluetooth

**Tujuan.** Panel dan halaman Pusat Kontrol untuk Wi-Fi dan Bluetooth sungguhan: daftar, sambung/putus,
password/pairing inline, lupakan. Pola yang sama di keduanya: **model murni** (tanpa Windows, diuji di
mana saja) + **pekerja Win32/WinRT** di thread pekerja + **manajer UI** di `bar/`.

## Wi-Fi

| Lapisan | Berkas | Isi |
|---|---|---|
| Model | `system/wifi_model.rs` | keamanan jaringan, daftar (dedupe + urutan), sinyal ke bar, pembuat profil XML, validasi password, pemetaan reason code, mesin keadaan koneksi |
| Pekerja | `system/wlan.rs` | WLAN API (`wlanapi`): satu handle per sesi panel; panggilan yang bisa menunggu di thread pekerja; hasil dan notifikasi ACM masuk antrean lalu `Notify` membangunkan UI; daftar dibaca saat `ACM_SCAN_COMPLETE` (tanpa polling rapat) |
| Manajer | `bar/wifi.rs` | daftar jaringan, sambung (profil tersimpan, terbuka, password inline, jaringan tersembunyi), putus, lupakan, status khusus |
| Ikon bar | `bar/network.rs`, `system/radios.rs` | sinyal dari profil koneksi WinRT (tanpa izin lokasi); radio via Windows.Devices.Radios |

Alur: panel dibuka → sesi WLAN → `scan` → daftar diperbarui di UI → sambung via profil tersimpan
(`connect_profile`) atau profil baru dari model (`connect_new`) → fase koneksi di model → hasil ke panel.
**Tutup otomatis** (hanya panel Wi-Fi, `WifiManager::for_panel`; halaman Pusat Kontrol tidak): saat fase koneksi
berpindah `Connecting → Success` untuk SSID yang sama (`Conn::on_result` mengabaikan SSID lain), manajer menjadwalkan
penutupan 700 ms kemudian (`wifi_model::AUTO_CLOSE_MS`) lewat timer sekali pakai bar (`TIMER_WIFI_CLOSE`);
ketika berbunyi, `close_if_due` menutup panel. Tidak menutup bila: sudah tersambung sebelum panel dibuka (tak ada
transisi), gagal/timeout, perlu password (mode Password), pengguna sedang di form lain (mode bukan List), jaringan
terbuka (cek captive portal mungkin perlu dibaca), atau pengguna berinteraksi sebelum waktunya (event apa pun selain
Refresh membatalkan jadwal). Keputusan murni: `should_schedule_close`, `auto_close` (`AutoClose`). Teruji langsung oleh pemilik (23 Des 2026).

SSID dan password **tidak pernah dicatat**; password hanya di `textedit` dan ditimpa nol.

## Bluetooth

| Lapisan | Berkas | Isi |
|---|---|---|
| Model | `system/bt_model.rs` | perangkat, penyatuan duplikat klasik+LE, urutan, ikon menurut Class of Device, mesin sambung/putus (`LinkPhase`) dan pairing (`PairKind`: ConfirmOnly, ConfirmPinMatch, DisplayPin, ProvidePin; `PairPhase`; `PairFail`), validasi PIN |
| Pekerja | `system/btdev.rs` | WinRT: `DeviceWatcher` (klasik + LE, terpasang + belum), sambung/putus, pairing kustom, lupakan; MTA; hasil lewat antrean + `Notify`; watcher hanya hidup selama sesi panel (Drop mencabut handler) |
| Manajer | `bar/bluetooth.rs` | daftar dua bagian (My Devices / Other Devices), pairing dengan upacara PIN inline |

Nama, alamat, dan PIN perangkat tidak pernah dicatat; PIN hanya di `textedit`.

## Invarian

- Semua panggilan yang bisa memblokir berjalan di luar thread UI.
- Watcher/handle dilepas saat panel ditutup (0% CPU saat tertutup).
- Tes model tidak membutuhkan desktop; tidak ada tes yang memindai, memasangkan, menyambung, atau mematikan radio.

## Batas yang diketahui

Jaringan tersembunyi WPA3-only tidak didukung; Bluetooth LE: "putus" hanya melepas handle; ikon baterai
Bluetooth bergantung data yang diberikan Windows. Pemindaian, pairing, dan koneksi sudah dicoba pemilik di
perangkat nyata; pairing ulang setelah "forget" bisa macet karena stack Windows (lihat [../status.md](../status.md)).
