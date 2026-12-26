# About: pembuat, cek versi, dan pasang pembaruan

Berkas: `src/about.rs` (jendela), `src/update.rs` (logika murni + thread latar), `src/update_install.rs` (unduh,
periksa, jalankan pemasang), `src/secret.rs` (penampung token), `src/system/cred.rs` (Credential Manager),
`src/system/http.rs` (`https_get_with_headers`, `https_download`).

## Cara kerja

- Kartu About punya tiga baris: Build, **Made by** `@andyhap` (konstanta `update::AUTHOR`; bukan dari git config atau
  nama komputer), dan **Updates** (status).
- Status: `Not checked` -> `Checking…` -> `Up to date` / `Version X.Y.Z available` / galat singkat. Tombol kiri:
  `Check for Updates`; bila ada versi baru: **`Install Update`** (lihat "Pasang pembaruan") atau, bila tidak bisa
  dipasang dari sini, `Open Release Page` (membuka `html_url` rilis; hanya `https://github.com/…`). Setelah
  galat 401, 404, atau batas laju (403/429) muncul tombol sampingan `Set Token`. Tombol nonaktif (redup, `tokens::disabled`) selama `Checking…`,
  `Downloading…` dan `Installing…`.
- Cek hanya saat tombol diklik. Tidak ada polling latar dan wictop tidak pernah menulis ke exe-nya sendiri.

## Pasang pembaruan (`Install Update`)

Hanya muncul bila (1) rilis membawa aset `wictop-setup.exe` yang sudah terunggah dan (2) wictop ini berjalan dari
folder yang dicatat pemasang (`HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\wictop`, nilai
`InstallLocation`). Salinan portabel atau build dev tidak memenuhi syarat 2, jadi tombolnya tetap `Open Release
Page` dan tidak bisa menimpa pemasangan lain.

Alur (thread `wictop-update-install`): `Downloading…` -> unduh -> periksa -> tulis ke `%TEMP%\wictop-update\
wictop-setup.exe` (berkas `.tmp` lalu rename) -> jalankan `wictop-setup.exe /S --run` (+ `--no-autostart` /
`--no-shortcut` bila pengguna memang mematikannya, juga `--no-autostart` saat mode High priority karena task-nya
tetap dipakai; pembaruan tidak menyalakan ulang pilihan itu) -> `Installing…`.
Pemasang menutup wictop (`wictop.exe --quit`), menimpa exe (yang lama disimpan sebagai `wictop-prev.exe`), lalu
`--run` menjalankan wictop lagi; bila pemasangan gagal, wictop yang ada tetap dijalankan lagi. Bila pemasang keluar
dengan kode bukan 0 dan wictop masih hidup, status menjadi `Couldn't run the installer` (log pemasang:
`%TEMP%\wictop-setup.log`). Saat start wictop menghapus `%TEMP%\wictop-update`.

Unduhan: `GET /repos/andyhap/wictop/releases/assets/{id}` ke `api.github.com` dengan `Accept:
application/octet-stream` (token ikut hanya bila tersimpan). GitHub menjawab 302 ke CDN bertanda tangan; redirect TIDAK diikuti otomatis. `Location`
dibaca, harus `https://<sub>.githubusercontent.com/...` (tanpa port/userinfo/fragmen/spasi, maksimal 4096 karakter), lalu
diminta lagi TANPA token. Isi dibatasi sebesar ukuran aset (maksimal 64 MB).

Pemeriksaan sebelum dijalankan: ukuran persis sama dengan `size` rilis, berawalan `MZ`, dan SHA-256 sama dengan
`digest` rilis bila ada (aset lama tanpa `digest` hanya diperiksa ukuran dan `MZ`; `digest` yang cacat membuat aset
ditolak). SHA-256 diimplementasi sendiri (teruji dengan vektor standar). Galat: `Download failed`,
`Download didn't verify`, `Couldn't run the installer`, plus galat jaringan/HTTP di bawah.

Batas yang disengaja: pemasang tidak ditandatangani (kepercayaan = HTTPS ke GitHub); tidak ada
rollback otomatis selain `wictop-prev.exe`; tidak ada pembaruan otomatis di latar.
- Jaringan di thread sementara (`wictop-update-check`); hasil dititipkan di `RESULT` lalu `PostMessage`
  (`WM_UPDATE_DONE`) ke jendela About. Tiap cek punya nomor generasi: hasil generasi lama, atau hasil yang datang
  setelah About ditutup/dibuka ulang, dibuang. Semua akses state memakai `try_borrow_mut` (pelajaran crash-1).

## Permintaan

`GET https://api.github.com/repos/andyhap/wictop/releases/latest` dengan
`Accept: application/vnd.github+json`, `X-GitHub-Api-Version: 2022-11-28`, `User-Agent: wictop/<versi>` (tanpa nama,
email, path, atau mesin). Timeout 5/5/10/10 dtk (resolve/connect/kirim/terima), isi maksimal 256 KB.
`Authorization: Bearer <token>` ditambahkan hanya bila ada token tersimpan; tanpa token permintaan tetap jalan.
`tag_name` (awalan `v` dibuang, `major.minor.patch`, bagian yang hilang dianggap 0) dibandingkan dengan
`CARGO_PKG_VERSION`; "available" hanya bila remote **lebih baru**. Endpoint `latest` sudah mengabaikan draft dan
pra-rilis. JSON dibaca dengan pemindai kecil yang hanya menghitung kunci tingkat-atas (`author.html_url` tidak
tertukar dengan `html_url` rilis).

## Galat

| Kondisi | Teks |
|---|---|
| HTTP 401 | `Token rejected or expired` |
| HTTP 403 / 429 | `Access denied or rate limited` |
| HTTP 404 | `No release found (or no access)` |
| jaringan/TLS/timeout | `Couldn't reach GitHub` |
| JSON/tag/URL tak terduga, status lain | `Unexpected response` |
| gagal simpan token | `Couldn't save the token` |

Token, header, dan isi respons mentah tidak pernah ditampilkan atau dicatat.

## Token (opsional) dan keamanan

- Token tidak wajib. Bila ada, disimpan di Windows Credential Manager: `CRED_TYPE_GENERIC`, target `wictop/github-token`,
  `CRED_PERSIST_LOCAL_MACHINE`. Tidak pernah ke `config.toml`, log, atau `crash.log`.
- Isian token ada di About: baris Updates berubah menjadi kolom tersamar (hanya titik). Ctrl+V menempel dari
  clipboard (hanya karakter ASCII tercetak; spasi dan baris baru dibuang). Tombol `Save` (Enter) menyimpan lalu
  langsung mengecek, `Remove` menghapus token tersimpan, `Cancel` (Esc) kembali. Setelah disimpan token tidak
  pernah ditampilkan lagi. Settings tidak punya kontrol teks, jadi isian ini dibuat khusus di About.
- `Secret`: kapasitas tetap (tidak ada realokasi yang meninggalkan salinan), dinolkan saat dibuang, `Debug`
  tersamar (`Secret(<redacted>)`), sengaja tanpa `Clone`/`Display`. Buffer dari `CredReadW` dinolkan sebelum
  `CredFree`; header HTTP (UTF-16) dinolkan setelah permintaan.
- HTTP: WinHTTP dengan `WINHTTP_FLAG_SECURE`; validasi sertifikat bawaan tidak pernah dilonggarkan. Permintaan
  ber-header tidak mengikuti redirect (header tidak bisa terkirim ke host lain). Hanya host `api.github.com`.
- Catatan: bila fitur riwayat Clipboard pill menyala, token yang disalin ke clipboard bisa tercatat di riwayat RAM
  pill dan di riwayat clipboard Windows; hapus entrinya setelah menempel.

## Tes

Murni: parser versi, perbandingan, JSON rilis (termasuk payload tak terduga), pemetaan status HTTP, status/tombol,
generasi hasil, header, redaksi `Debug`. Tes Credential Manager asli ada tetapi `#[ignore]` dan memakai target
terpisah `wictop/test-token`. Render offscreen (ignored): `render_about` menulis PNG tiap keadaan ke `%TEMP%`.
`update_install`: SHA-256 (vektor standar, 1 juta byte), pemeriksaan unduhan (ukuran/MZ/digest), validasi redirect
CDN, argumen pemasang, perbandingan folder, slot kemajuan per generasi; `update`: parsing aset, tombol Install vs
Open Release Page. Belum teruji: unduhan/pemasangan sungguhan (butuh rilis nyata dan pemasang yang berjalan).
