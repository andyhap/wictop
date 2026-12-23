# About: pembuat dan cek versi

Berkas: `src/about.rs` (jendela), `src/update.rs` (logika murni + thread latar), `src/secret.rs` (penampung token),
`src/system/cred.rs` (Credential Manager), `src/system/http.rs` (`https_get_with_headers`).

## Cara kerja

- Kartu About punya tiga baris: Build, **Made by** `@andyhap` (konstanta `update::AUTHOR`; bukan dari git config atau
  nama komputer), dan **Updates** (status).
- Status: `Not checked` -> `Checking…` -> `Up to date` / `Version X.Y.Z available` / galat singkat. Tombol kiri:
  `Check for Updates`; bila ada versi baru menjadi `Open Release Page` (membuka `html_url` rilis; hanya
  `https://github.com/…`); bila token ditolak/belum ada menjadi `Set Token`. Tombol nonaktif (redup,
  `tokens::disabled`) selama `Checking…`.
- Cek hanya saat tombol diklik. Tidak ada polling latar dan wictop tidak mengganti exe-nya sendiri.
- Jaringan di thread sementara (`wictop-update-check`); hasil dititipkan di `RESULT` lalu `PostMessage`
  (`WM_UPDATE_DONE`) ke jendela About. Tiap cek punya nomor generasi: hasil generasi lama, atau hasil yang datang
  setelah About ditutup/dibuka ulang, dibuang. Semua akses state memakai `try_borrow_mut` (pelajaran crash-1).

## Permintaan

`GET https://api.github.com/repos/andyhap/wictop/releases/latest` dengan `Authorization: Bearer <token>`,
`Accept: application/vnd.github+json`, `X-GitHub-Api-Version: 2022-11-28`, `User-Agent: wictop/<versi>` (tanpa nama,
email, path, atau mesin). Timeout 5/5/10/10 dtk (resolve/connect/kirim/terima), isi maksimal 256 KB.
`tag_name` (awalan `v` dibuang, `major.minor.patch`, bagian yang hilang dianggap 0) dibandingkan dengan
`CARGO_PKG_VERSION`; "available" hanya bila remote **lebih baru**. Endpoint `latest` sudah mengabaikan draft dan
pra-rilis. JSON dibaca dengan pemindai kecil yang hanya menghitung kunci tingkat-atas (`author.html_url` tidak
tertukar dengan `html_url` rilis).

## Galat

| Kondisi | Teks |
|---|---|
| tanpa token | `Add a GitHub token` (langsung membuka isian token) |
| HTTP 401 | `Token rejected or expired` |
| HTTP 403 / 429 | `Access denied` |
| HTTP 404 | `No release found (or no access)` |
| jaringan/TLS/timeout | `Couldn't reach GitHub` |
| JSON/tag/URL tak terduga, status lain | `Unexpected response` |
| gagal simpan token | `Couldn't save the token` |

Token, header, dan isi respons mentah tidak pernah ditampilkan atau dicatat.

## Token dan keamanan

- Disimpan di Windows Credential Manager: `CRED_TYPE_GENERIC`, target `wictop/github-token`,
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
terpisah `wictop/test-token`. Render offscreen (ignored): `render_about` menulis PNG tujuh keadaan ke `%TEMP%`.
