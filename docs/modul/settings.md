# Settings (`src/settings.rs`, `src/settings_opts.rs`)

**Tujuan.** Jendela Pengaturan bawaan: Direct2D murni (tanpa WebView). Dibangun saat dibuka dan dihancurkan
penuh saat ditutup (0% CPU dan tanpa RAM tambahan saat tertutup).

## Struktur

- **Halaman** (`enum Page`, `PAGES`): Menu Bar, Dynamic Island, Appearance, Layout & Clock, General.
  `groups_for(config, page, autostart_on)` mengembalikan `Vec<SettingGroup { header, rows }>`; header
  grup mis. `MENU BAR ITEMS`, `BEHAVIOR`, `SYSTEM STATS`, `STYLE`, `ALERTS`, `LYRICS`, `ISLAND TABS`,
  `STYLE & GLASS`, `MENU BAR`, `CLOCK`, `TEXT`, `WEATHER`, `GENERAL`.
- **Jenis kontrol** (`enum Control`): `Toggle { on, section, key }`, `Cycle { label, next_toml, section, key }`,
  `Choice { label, id, writes }` (pilihan bernilai dinamis; satu klik bisa menulis beberapa kunci sekaligus),
  `Autostart`, `OpenConfig`, `LookPicker` (tiga kartu pratinjau gaya).
- `settings_opts.rs` (murni, tanpa Win32): tabel opsi bertipe (`INPUT_LABEL`, `TEXT_SIZE`, `TRANSPARENCY`,
  `POWER_TIMEOUT`, `GREETING_MS`, `BAR_HEIGHT`), pencocokan nilai (`index_of_num`, `index_of_str`), dan
  `ClockFmt` (compose/parse format jam, deteksi "Custom" bila tidak cocok preset).

## Alur simpan dan terapkan

Klik baris → `write_and_reload(section, key, value)` / `write_many_and_reload` → baca `config.toml`, terapkan
`update_toml_key` (mengganti satu kunci, menjaga komentar dan format baris lain; menambah bagian/kunci
bila belum ada) → `persist::save_config` (atomik) → `Config::load()` → refresh grup → kirim
`WM_RELOAD_CONFIG` ke bar (hot reload). Kegagalan tulis memunculkan indikator kecil (`persist::save_failed`).
Tes tidak menulis ke config sungguhan.

Baris "AI Assistant" (Menu Bar) mengatur ikon robot AI di bar; kuncinya tetap `items.search`.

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
anggaran tinggi. Render halaman: `render_settings_pages`, `render_look_previews`, `render_scroll_cached`
(`--ignored`; lihat [../pengembangan.md](../pengembangan.md)).
