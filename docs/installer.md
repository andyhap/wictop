# Installer (`wictop-setup.exe`)

Satu berkas native Rust (tanpa dependensi runtime, tanpa WebView, tanpa hak admin) yang memasang,
memperbarui, dan mencopot wictop untuk **pengguna saat ini saja**. Kode di `installer/` (crate terpisah:
`Cargo.toml` dan `Cargo.lock` sendiri; build wictop utama tidak berubah). Pemakaian pribadi; exe **tidak
ditandatangani**, jadi SmartScreen/Windows bisa memperingatkan ("Windows protected your PC" > More info > Run anyway).

## Membangun

```
installer/build.sh          # build wictop (release) lalu wictop-setup.exe dengan exe itu tersemat
installer/build.sh test --release          # perintah cargo lain berjalan di crate installer
installer/build.sh clippy --release --all-targets -- -D warnings
```

Keluaran: `installer/target/x86_64-pc-windows-gnu/release/wictop-setup.exe`. Exe wictop disematkan lewat
`include_bytes!` dari env `WICTOP_EXE` (diisi skrip; `build.rs` menyalinnya ke OUT_DIR). Tanpa `WICTOP_EXE`
(clippy/test) muatan kosong dan installer menolak memasang. Versi installer = versi `Cargo.toml` utama
(dibaca `build.rs`). Config bawaan disematkan dari `config.toml` repo (`include_str!`).

## Yang dipasang

Bawaan: `%LOCALAPPDATA%\Programs\wictop` (bisa diganti lewat Change… atau `--dir`; pembaruan memakai folder
terpasang yang tercatat di registry).

| Item | Detail |
|---|---|
| `wictop.exe` | ditulis lewat berkas sementara lalu rename; pada pembaruan exe lama disimpan sebagai `wictop-prev.exe` |
| `config.toml` | ditulis HANYA bila belum ada config yang akan dibaca wictop (lihat di bawah) |
| `uninstall.exe` | salinan installer |
| `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\wictop` | DisplayName, DisplayVersion, Publisher `andyhap`, InstallLocation, DisplayIcon, UninstallString `"<dir>\uninstall.exe" --uninstall`, QuietUninstallString (`... --silent`), NoModify, NoRepair, EstimatedSize |
| `HKCU\...\Run\wictop` (bila "Run wictop at login") | `"<dir>\wictop.exe"` (dikutip), identik dengan `wictop.exe --autostart on`; `StartupApproved\Run\wictop` dibersihkan seperti wictop |
| `%APPDATA%\Microsoft\Windows\Start Menu\Programs\wictop.lnk` (bila dicentang) | IShellLink ke exe terpasang |

Tidak menulis HKLM, tidak meminta elevasi (manifest `asInvoker`), tidak mengunduh apa pun, tidak menyentuh
taskbar bawah, tidak mengubah berkas atau registry aplikasi lain. Nilai Run hanya `wictop`.

### Lokasi config

wictop membaca config dengan urutan `persist::pick`: (1) sebelah exe bila ada, (2) `%APPDATA%\wictop\config.toml` bila
ada, (3) pasang baru: dibuat sebelah exe. Installer mencerminkannya: config bawaan ditulis sebelah exe **hanya bila
keduanya belum ada**; tidak pernah menimpa dan tidak pernah membuat config kedua.

### Autostart

Dicentang: nilai Run ditulis ke exe terpasang (menimpa nilai lama, termasuk yang menunjuk salinan lain).
Tidak dicentang: nilai Run dihapus hanya bila menunjuk exe terpasang atau lokasi pemasangan sebelumnya; nilai yang
menunjuk tempat lain (mis. salinan portabel) dibiarkan. Installer tidak mengurus mode High priority (scheduled
task); pembaruan dari About meneruskan `--no-autostart` bila mode itu aktif sehingga Run tidak ditulis, dan task tetap
menunjuk exe di path yang sama. Bila Run tetap ditulis untuk exe yang sama (pasang manual dengan centang), wictop
menghapusnya saat start. Saat copot, `uninstall.exe` menjalankan `wictop.exe --remove-startup-task` (maks 5 dtk)
sebelum menghapus berkas: task dihapus hanya bila menunjuk exe itu.

## Memasang dan memperbarui

Jalankan `wictop-setup.exe`: jendela kecil dengan lokasi pasang (Change…), "Run wictop at login" dan "Create Start
Menu shortcut" (keduanya bawaan aktif), Install / Cancel; selesai: Open wictop / Close. Bila wictop berjalan DARI
folder pasang, installer menjalankan `<dir>\wictop.exe --quit` dan menunggu sampai ~10 dtk (tidak pernah membunuh
proses); bila tetap hidup, muncul galat dan berhenti. Pasang ulang di atas pemasangan lama aman (idempoten).
Bila folder pasang berisi berkas yang bukan milik wictop (selain wictop.exe, wictop-prev.exe, uninstall.exe, config.toml,
order.txt), muncul peringatan; tidak ada yang dihapus.

## Mode senyap

```
wictop-setup.exe /S                      # atau --silent
wictop-setup.exe /S --dir "D:\Apps\wictop" --no-autostart --no-shortcut
wictop-setup.exe /S --allow-existing     # izinkan folder berisi berkas lain
wictop-setup.exe /S --run                # jalankan wictop lagi sesudahnya (dipakai Install Update di About)
"<dir>\uninstall.exe" --uninstall --silent [--purge]
```

`--run` (hanya pemasangan senyap): setelah selesai, berhasil atau gagal, `<dir>\wictop.exe` dijalankan lagi terlepas dari
pemasang (bila wictop lama masih hidup, salinan baru keluar sendiri lewat kunci instance). Pembaruan dari About
memakai `/S --run` dan meneruskan `--no-autostart`/`--no-shortcut` bila pengguna mematikannya; lihat
[modul/about-update.md](modul/about-update.md).

Kode keluar: 0 sukses; 1 galat umum; 2 argumen/jalur salah; 3 folder berisi berkas asing (tanpa `--allow-existing`);
4 wictop tidak mau berhenti; 5 installer dibangun tanpa muatan. Galat mode senyap dicatat (pesan saja) di
`%TEMP%\wictop-setup.log`. Jalur pasang ditolak bila memuat `" % & ^ < > | ? *`, ".." atau akar drive.

## Mencopot

Apps & features > wictop > Uninstall, atau `<dir>\uninstall.exe --uninstall`. Dialog "Remove wictop?" dengan kotak
"Also delete my settings" (bawaan TIDAK dicentang = pengaturan disimpan). Langkah: hentikan wictop (`--quit`, tunggu),
hapus `wictop.exe`, `wictop-prev.exe`, pintasan, nilai Run (hanya bila menunjuk exe ini), kunci Uninstall. Bila
pengaturan dihapus: `config.toml` dan `order.txt` (folder pasang dan `%APPDATA%\wictop`) serta `crash.log` di
`%LOCALAPPDATA%\wictop`. Berkas lain di folder pasang tidak disentuh; folder dihapus hanya bila kosong.
`uninstall.exe` menghapus dirinya setelah keluar (`cmd /c` tersembunyi dengan jeda, tanpa konsol berkedip).

## Pindah dari wictop portabel

Installer tidak menyentuh folder portabel. Untuk pindah: tutup wictop portabel (menu atau `wictop.exe --quit` dari
folder itu; hanya satu instance yang bisa berjalan), jalankan `wictop-setup.exe`, lalu bila mau salin
`config.toml` (dan `order.txt`) lama ke folder pasang SEBELUM atau sesudah memasang (installer tidak menimpa config
yang sudah ada; wictop perlu dimulai ulang untuk membacanya). Setelah yakin, hapus folder portabel dan entri
autostart lamanya secara manual (centang "Run wictop at login" menimpa nilai Run dengan exe terpasang).

## Tes

`installer/build.sh test --release`: argumen, validasi jalur, nilai registry (kutip, Uninstall), keputusan Run, aturan
"jangan timpa config / jangan buat config kedua", deteksi berkas asing, perintah pembersihan. Tiga tes yang menyentuh
registry/berkas sungguhan ada tetapi `#[ignore]` dan hanya memakai subkunci `Software\wictop-installer-test\...` dan
folder temp: JANGAN dijalankan sembarangan. Alur jendela, TaskDialog, registry nyata, pintasan, dan hapus-diri
tidak tercakup tes otomatis.
