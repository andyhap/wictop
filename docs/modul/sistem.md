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
| `session.rs` | kunci, tidur, keluar, mulai ulang, matikan (`LockWorkStation`, `SetSuspendState`, `ExitWindowsEx`); mulai ulang/matikan meminta `EWX_ARSO` seperti menu Start (bila ditolak, diulang tanpa ARSO), matikan memakai `EWX_HYBRID_SHUTDOWN` mengikuti `HiberbootEnabled` (Fast Startup, hanya dibaca), alasan "Other (Planned)"; konfirmasi diurus pemanggil; `WICTOP_POWER_DRYRUN=1` hanya menulis flag ke `%TEMP%\wictop-power-dryrun.log` |
| `suppress.rs` | menyembunyikan OSD volume/kecerahan dan toast bawaan Windows (3 `SetWinEventHook` out-of-context; popup dipindah ke luar layar dan `SW_HIDE`); 0% CPU saat diam, tanpa mengubah registry, pulih saat wictop keluar (`restore_moved`, juga dari panic hook) |
| `tray.rs` | daftar aplikasi tray latar (read-only: `HKCU\Control Panel\NotifyIconSettings` + `CreateToolhelp32Snapshot`; proses di session 0 = service diabaikan lewat `ProcessIdToSessionId`), hanya saat menu tray dibuka |
| `trayui.rs` | aksi asli ikon tray (klik kiri = Invoke, kanan = menu konteks) lewat UI Automation; flyout overflow dibuka sesaat di luar layar, aksi dijalankan, ditutup lagi; posisi asli dipulihkan di semua jalur (`restore_overflow`) |
| `keys.rs` | kombinasi tombol ("Ctrl+Shift+T") untuk menu aplikasi palsu: parse, label, kirim lewat `SendInput` dalam satu batch (modifier tidak tertinggal) |
| `../autostart.rs` | `Mode` Off/Normal/High. Normal: satu nilai `wictop` di `HKCU\...\Run` (REG_SZ, path diapit tanda kutip) + `StartupApproved\Run` (hanya nilai `wictop`; byte pertama genap = aktif, ganjil = dimatikan pengguna di Task Manager). High: task dari `startup_task.rs`, Run dihapus setelah task terdaftar. Tanpa admin, tidak menyentuh HKLM; `refresh_path` memperbarui path usang dan menghapus Run ganda saat High aktif |
| `../startup_task.rs` | Task Scheduler COM (`ITaskService`, thread MTA sendiri; thread UI hanya `join`). Task `wictop (<user>)` di folder akar: `LogonTrigger` + principal = akun sendiri (`DOMAIN\user`), `InteractiveToken`, `LeastPrivilege`, `Priority` 5, `ExecutionTimeLimit` PT0S, tidak dicegah baterai, `IgnoreNew` |
| `../persist.rs` | lokasi config, penulisan atomik, `save_failed()` ([../config.md](../config.md)) |
| `../single_instance.rs` | named mutex per sesi login |

## Aturan

- Tidak ada yang menyentuh taskbar bawah. Pengecualian terkontrol: flyout overflow tray dipindah sesaat dan
  selalu dipulihkan.
- Tes tidak pernah memanggil `ExitWindowsEx`/`SetSuspendState`/`LockWorkStation`.
- Nama/SSID/PIN/password/teks pencarian tidak dicatat ke log.

## Menyembunyikan OSD/toast Windows (`suppress.rs`)

- Hook WinEvent out-of-context di thread khusus berprioritas tinggi (bukan thread UI yang bisa sibuk
  menganimasikan HUD pill).
- Jendela yang dipindah ke luar layar dicatat beserta posisi aslinya dan dikembalikan saat quit, logoff, panic,
  dan saat opsi dimatikan. Bila proses dimatikan paksa, jendela tertinggal di -32000 dan Windows memosisikannya
  ulang sendiri pada tampil berikutnya.
- Celah: explorer memindahkan OSD ke layar lalu menampilkannya pada setiap perubahan, dan hook out-of-context selalu
  datang sesudahnya, jadi satu frame bisa lolos pada perubahan beruntun. Aturan OSD `XamlExplorerHostIslandWindow`
  hanya cocok untuk jendela di separuh bawah layar; OSD milik driver/OEM (kelas jendela lain) tidak dikenali.
- `[pill] volume` dan `brightness` bawaan `false`; OSD Windows tetap disembunyikan bila `hide_windows_osd` aktif.

## Dropdown Background Apps (`tray.rs`, `trayui.rs`)

- Tombol bar (`[items] tray_icons = "grouped"`, bawaan) membuka dropdown aplikasi tray yang berjalan; ikon dari
  `IconSnapshot` di `HKCU\Control Panel\NotifyIconSettings` (hanya dibaca).
- Klik kiri = aksi klik-kiri asli ikon (UI Automation Invoke); klik kanan = menu konteks asli aplikasi
  (`ShowContextMenu`). Ikon di overflow hanya terjangkau saat flyout "Show hidden icons" terbuka, jadi flyout dibuka
  sesaat saat pengguna memilih item, langsung dipindah ke luar layar, lalu ditutup (klik kiri) atau dibiarkan
  tertutup sendiri setelah menu konteks selesai (klik kanan, maks 15 dtk). Posisi asli dikembalikan di semua jalur.
- Nama: tooltip tanpa akhiran (" - …", ": …", nomor versi), lalu ProductName, lalu FileDescription info versi exe
  (akhiran " Tray" dibuang), lalu nama exe. `ExecutablePath` berawalan GUID known folder diperluas lewat
  `SHGetKnownFolderPath` atau diambil dari citra proses yang berjalan.
- Pencocokan item registry ↔ tombol tray memakai nama/tooltip/info versi/nama exe, tanpa membedakan huruf besar,
  simbol merek (®, ™, ©), dan akhiran " Tray" (juga kebalikannya: nama tombol ≥5 huruf yang termuat dalam petunjuk).
  Bila beberapa tombol cocok (ikon hantu dari proses mati), yang terakhir dipakai. Ikon yang tidak cocok: klik kiri
  membuka jendela/exe aplikasi, klik kanan tidak melakukan apa-apa.
- Fokus: Invoke lewat UI Automation menjadikan taskbar foreground; sesudah aksi, bila taskbar masih foreground,
  fokus dikembalikan ke jendela sebelumnya (klik kiri diberi 500 ms agar jendela yang dibuka tetap di depan).
  Sebelum aksi, hak foreground wictop diteruskan ke explorer (`AllowSetForegroundWindow`).
- Akhir menu klik kanan: menu Win32 lewat event menu; menu lain (WinForms, XAML) lewat jendela popup aplikasi atau
  foreground yang kembali ke taskbar. Menu konteks Win32 yang muncul jauh dari kursor dipindah ke dekat kursor.
- Penjaga: bila wictop dimatikan paksa selagi flyout tersembunyi, proses `wictop --tray-guard <pid> <hwnd>`
  (dijalankan hanya saat wictop membuka flyout) menutup flyout lewat chevron dan mengembalikan fokus (maks 30 dtk).
- Entri registry yang basi bisa ikut tampil.
- Diagnosis tanpa instance: `wictop --tray-probe <nama> left|right` dan `wictop --tray-probe apps` →
  `%TEMP%\wictop-tray-probe.log`.
