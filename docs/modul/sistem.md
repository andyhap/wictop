# Modul sistem (`src/system/`, `src/autostart.rs`, `src/persist.rs`, `src/single_instance.rs`)

Hal yang dipakai bar dan pill. Prinsip: sistem Windows dipanggil seminimal mungkin, tanpa polling, dan
operasi yang bisa memblokir berjalan di thread pekerja yang melapor lewat `Notify`.

| Berkas | Isi |
|---|---|
| `mod.rs` | `Notify` (pesan antarthread), membuka URI, tombol pintas Windows (`press_windows`), `error_box`, `from_wide` |
| `audio.rs` | volume perangkat output bawaan lewat Core Audio, digerakkan callback; satu objek dipakai bar dan pill; `outputs()` daftar perangkat, `peak()` level untuk equalizer, `rebind` saat perangkat berganti |
| `brightness.rs` | kecerahan: WMI untuk panel internal laptop, DDC/CI untuk monitor eksternal; sakelar Dark Mode Windows (`set_dark_mode`). Semua operasi di luar thread UI (`probe_async`, `set_async`), tanpa thread yang tetap hidup saat diam; `ddc_to_percent`/`percent_to_ddc` murni |
| `radios.rs` | radio Wi-Fi/Bluetooth (Windows.Devices.Radios), info Wi-Fi/Bluetooth tanpa izin lokasi, ikon menurut Class of Device; hanya dipanggil saat panel dibuka |
| `airplane.rs` | Mode Pesawat ([pusat-kontrol.md](pusat-kontrol.md)) |
| `wlan.rs`, `wifi_model.rs`, `btdev.rs`, `bt_model.rs` | [jaringan-bluetooth.md](jaringan-bluetooth.md) |
| `weather.rs`, `geocode.rs`, `http.rs` | [cuaca.md](cuaca.md); `http.rs` = klien HTTPS GET minimal di atas WinHTTP, hanya dipanggil dari thread pekerja saat fitur daring aktif |
| `session.rs` | kunci, tidur, keluar, mulai ulang, matikan (`LockWorkStation`, `SetSuspendState`, `ExitWindowsEx`); konfirmasi diurus pemanggil; `WICTOP_POWER_DRYRUN=1` hanya menulis ke `%TEMP%\wictop-power-dryrun.log` |
| `suppress.rs` | menyembunyikan OSD volume/kecerahan dan toast bawaan Windows (3 `SetWinEventHook` out-of-context; popup dipindah ke luar layar dan `SW_HIDE`); 0% CPU saat diam, tanpa mengubah registry, pulih saat wictop keluar (`restore_moved`, juga dari panic hook) |
| `tray.rs` | daftar aplikasi tray latar (read-only: `HKCU\Control Panel\NotifyIconSettings` + `CreateToolhelp32Snapshot`; proses di session 0 = service diabaikan lewat `ProcessIdToSessionId`), hanya saat menu tray dibuka |
| `trayui.rs` | aksi asli ikon tray (klik kiri = Invoke, kanan = menu konteks) lewat UI Automation; flyout overflow dibuka sesaat di luar layar, aksi dijalankan, ditutup lagi; posisi asli dipulihkan di semua jalur (`restore_overflow`) |
| `keys.rs` | kombinasi tombol ("Ctrl+Shift+T") untuk menu aplikasi palsu: parse, label, kirim lewat `SendInput` dalam satu batch (modifier tidak tertinggal) |
| `../autostart.rs` | satu nilai `wictop` di `HKCU\...\Run` (REG_SZ, path diapit tanda kutip) + `StartupApproved\Run` (hanya nilai `wictop`; byte pertama genap = aktif, ganjil = dimatikan pengguna di Task Manager); tanpa admin, tanpa scheduled task, tidak menyentuh HKLM; `refresh_path` memperbarui path bila exe dipindah |
| `../persist.rs` | lokasi config, penulisan atomik, `save_failed()` ([../config.md](../config.md)) |
| `../single_instance.rs` | named mutex per sesi login |

## Aturan

- Tidak ada yang menyentuh taskbar bawah. Pengecualian terkontrol: flyout overflow tray dipindah sesaat dan
  selalu dipulihkan.
- Tes tidak pernah memanggil `ExitWindowsEx`/`SetSuspendState`/`LockWorkStation`.
- Nama/SSID/PIN/password/teks pencarian tidak dicatat ke log.
