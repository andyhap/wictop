# Settings (`src/settings.rs`, `src/settings_opts.rs`)

**Tujuan.** Jendela Pengaturan bawaan: Direct2D murni (tanpa WebView). Dibangun saat dibuka dan dihancurkan
penuh saat ditutup (0% CPU dan tanpa RAM tambahan saat tertutup).

## Struktur

- **Halaman** (`enum Page`, `PAGES`): Menu Bar, Dynamic Island, Appearance, Layout & Clock, General.
  `groups_for(config, page, startup_mode)` mengembalikan `Vec<SettingGroup { header, rows }>`; header
  grup (Title Case, huruf tebal 13,5 pt) mis. `Menu Bar Items`, `Behavior`, `System Stats`, `Style`, `Alerts`, `Lyrics`, `Island Tabs`,
  `Style & Glass`, `Accent`, `Menu Bar`, `Clock`, `Text`, `Weather`, `General`.
- **Tampilan**: sidebar memakai kotak ikon berwarna per halaman (`page_tint`: biru, ungu, merah muda, oranye,
  hijau; glyph putih) dengan penanda halaman aktif netral (bukan penuh aksen); judul halaman memakai kotak ikon
  yang sama. Kartu About: kotak ikon berwarna per baris (Build biru, Made by merah muda, Updates hijau/oranye
  bila galat), versi dalam kapsul, nilai berwarna redup.
- **Pratinjau gaya** (`LookPicker`): tiga gambar JPEG 480x300 (`assets/look-*.jpg`, tangkapan layar desktop asli,
  sekitar 18 KB per gambar) ditanam di exe lewat `include_bytes!`, didekode sekali per perangkat D2D oleh
  `look_art.rs` (WIC) lalu digambar lewat kuas bitmap (potong tengah, sudut membulat). Satu gambar untuk tema
  terang dan gelap. Bila dekode gagal, jatuh ke pratinjau buatan kode `draw_look_preview`. Folder `assets/`
  hanya dibutuhkan saat kompilasi; exe jadi tidak bergantung pada berkas lain.
- **Jenis kontrol** (`enum Control`): `Toggle { on, section, key }`, `Cycle { label, next_toml, section, key }`,
  `Choice { label, id, writes }` (pilihan bernilai dinamis; satu klik bisa menulis beberapa kunci sekaligus),
  `Autostart { on, high }` (dua baris: "Open at Login" dan "High Priority Startup"), `OpenConfig`, `LookPicker` (tiga kartu pratinjau gaya), `AccentMode` (tombol siklus warna
  aksen), `HexField` (kolom kode warna).
- `settings_opts.rs` (murni, tanpa Win32): tabel opsi bertipe (`INPUT_LABEL`, `TEXT_SIZE`, `TRANSPARENCY`,
  `POWER_TIMEOUT`, `GREETING_MS`, `BAR_HEIGHT`), pencocokan nilai (`index_of_num`, `index_of_str`), dan
  `ClockFmt` (compose/parse format jam, deteksi "Custom" bila tidak cocok preset), serta logika warna aksen:
  `hex_status`/`parse_hex`/`hex_string`, `AccentChoice`, `custom_seed`/`accent_toml`, `HexEdit` (ketikan kolom).

## Alur simpan dan terapkan

Klik baris → `write_and_reload(section, key, value)` / `write_many_and_reload` → baca `config.toml`, terapkan
`update_toml_key` (mengganti satu kunci, menjaga komentar dan format baris lain; menambah bagian/kunci
bila belum ada; `#` di dalam teks bertanda kutip tidak dianggap awal komentar — lihat `comment_start`) → `persist::save_config` (atomik) → `Config::load()` → refresh grup → kirim
`WM_RELOAD_CONFIG` ke bar (hot reload). Kegagalan tulis memunculkan indikator kecil (`persist::save_failed`).
Tes tidak menulis ke config sungguhan.

Baris "AI Assistant" (Menu Bar) mengatur ikon robot AI di bar; kuncinya tetap `items.search`. Grup "AI USAGE"
(Enable, Show in Menu Bar) menulis `[ai] enabled`/`show_in_bar`; kalimat privasi "Reads local logs only. Nothing is
sent anywhere." ada di subjudul Enable (tidak ada kontrol info terpisah). Anggaran tinggi halaman Menu Bar 1760.

## Warna aksen (halaman Appearance, grup `ACCENT`)

Baris "Accent Color" = tombol siklus **Blue → Windows Accent → Custom → Blue**, memetakan `[menu] highlight`
(`"blue"` / `"accent"` / `"#RRGGBB"`; `AccentChoice::of` menurunkan pilihan dari config, `Fixed(_)` = Custom).
Pindah ke Custom dimulai dari warna yang sedang tampil (`custom_seed`: biru bawaan atau aksen Windows dari
`theme::read`), jadi tampilan tidak berubah saat pindah, dan config selalu berisi kode sah. Baris "Custom Color"
(kolom `HexField` + kotak pratinjau warna) hanya ada saat Custom.

Mengedit kolom: klik baris (atau Tab lalu Enter/Spasi) mulai mengedit dengan isi terpilih semua; ketikan pertama
menggantinya. Terima `#RRGGBB`, tanpa `#`, huruf besar/kecil, spasi tepi dibuang (`hex_status`). **Kode sah
disimpan langsung** lewat `write_and_reload` yang sama dengan sakelar lain begitu lengkap (6 digit); kode belum
lengkap tidak diberi galat sambil diketik, kode tak sah (karakter bukan heksa, kelebihan digit) atau Enter pada
kode belum lengkap menyalakan indikator galat (tepi dan teks merah `tokens::DANGER`) dan **tidak menulis apa
pun**. Ctrl+V menempel (baris pertama), Backspace/Delete menghapus, Ctrl+A memilih semua, Enter selesai (bila
sah), Esc membatalkan edit (tidak menutup jendela), klik di tempat lain/Tab mengakhiri edit dan membuang
ketikan yang belum sah. Kursor statis (tanpa timer kedip). Status ketikan (`HexEdit`) murni dan diuji;
`WM_CHAR` hanya meneruskan karakter ke sana.

Nilai config yang tak dikenali (`"purple"`, `"#12345"`) membuat `Config::load` gagal dengan pesan galat seperti
biasa; baris Settings tidak pernah menerima nilai itu, jadi tidak ada jalur crash baru. Teks di atas aksen:
lihat [tema.md](tema.md#aksen-dan-teks-di-atasnya).

## Dialog About (`src/about.rs`)

Menu logo > "About wictop" membuka jendela kecil bergaya Settings (kartu, `settings::pal` terang/gelap, DPI-aware),
bukan MessageBox. Jendela biasa di thread bar (tidak memblokir), satu instance (membuka lagi mengangkat yang ada),
dipusatkan di area kerja monitor tempat bar berada, tombol taskbar seperti Settings. Esc/Enter/tombol Close
menutup (saat memasukkan token: Enter = Save, Esc = Cancel). Isi: ikon aplikasi (sumber daya exe),
"wictop", versi (`CARGO_PKG_VERSION`), deskripsi, kartu tiga baris: Build (hash git 7 digit · tanggal build UTC),
Made by (`@andyhap`, konstanta `update::AUTHOR`, bukan dari komputer), dan Updates (status cek versi), lalu
"Made for personal use · Built with Rust". Tombol: "Check for Updates" (berubah menjadi "Open Release Page" atau
"Set Token" sesuai status) dan "Close". Jaringan hanya saat tombol cek diklik: lihat [about-update.md](about-update.md).
`build.rs` mengisi `WICTOP_GIT` (`git rev-parse --short=7 HEAD`) dan `WICTOP_BUILD_DATE`; bila git tak ada, variabel
tidak diset dan kartu menampilkan "Built with Rust" (build tidak pernah gagal karenanya). `build.rs` dijalankan ulang
saat `src/` atau `.git/HEAD` berubah, jadi tanggal = build terakhir yang menyentuh sumber. Dibangun saat dibuka, dibuang
penuh di `WM_DESTROY` (tanpa timer/thread/animasi). Teks murni (`Texts`, `build_text`, `config_file_name`) dan tata letak
tombol diuji; render: `./build.sh test --release -- --ignored render_about` (PNG `about*.png` di %TEMP%).

## Logo kustom

Halaman Menu Bar punya baris "Custom Logo" (`Control::PickLogo`; tombol selalu pendek "Choose…";
nama berkas, bukan path penuh, tampil di subjudul baris saat logo terpasang, dipotong di tengah dengan "…"
dan ekstensi dipertahankan bila tak muat: `middle_ellipsis` murni + `fit_middle` yang memakai ukuran teks
DirectWrite (`text_width`, `Fonts.factory`), jadi mengikuti lebar jendela) dan "Reset Logo" (menulis `logo_path = ""`). "Choose…" membuka dialog berkas
(`system/imagepick.rs`, `IFileOpenDialog`) di thread sendiri, jadi bar tidak terblokir; hasilnya kembali lewat
`WM_LOGO_PICKED` lalu ditulis dengan `write_and_reload` (path di-escape lewat `toml_string`). Path hanya
disimpan di config lokal dan tidak dicatat di log.

## Menambah satu baris

1. Pastikan kuncinya ada di `src/config.rs` (struct + `Default`), `config.toml`, dan [../config.md](../config.md).
2. Tambahkan `toggle_row(label, subjudul, nilai, "section", "key")` (atau `opt_row`/`Choice`) pada grup yang
   tepat di `groups_for`. Teks UI berbahasa Inggris dan **tanpa istilah teknis** (tes
   `ui_text_has_no_technical_terms` melarang mis. ".toml", "config", "dwm", "osd", "hud", "toast", "\\").
3. Jalankan tes halaman: `every_page_stays_within_the_height_budget` (tinggi ≤ 1500),
   `page_keys_are_not_duplicated_between_rows` (kunci tidak ganda), `content_height_covers_all_rows`.
4. Bila kunci memengaruhi perilaku yang perlu pemasangan ulang (hook, timer), pastikan `Bar::apply` menanganinya.

## Tes

`update_toml_key` (kunci/bagian ada/tidak ada, komentar terjaga), tabel opsi dan `ClockFmt`, teks UI,
anggaran tinggi, warna aksen (parse heksa toleran, `AccentChoice` config<->pilihan, `HexEdit`, baris menurut
config). Render halaman: `render_settings_pages`, `render_accent_rows`, `render_look_previews`, `render_scroll_cached`
(`--ignored`; lihat [../pengembangan.md](../pengembangan.md)).
