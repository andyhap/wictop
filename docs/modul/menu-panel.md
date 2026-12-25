# Mesin menu dan panel (`src/menu/`)

**Tujuan.** Satu mesin dropdown (pengganti menu popup Win32) untuk semua menu bar, dan jendela panel
status untuk Baterai, Suara, Wi-Fi, Bluetooth, Pusat Kontrol, Focus, Cuaca, Pusat Notifikasi, dan Tray.

## Berkas

| Berkas | Isi |
|---|---|
| `model.rs` | isi menu, ukuran baris, tata letak, hit test, navigasi keyboard, penempatan layar (murni) |
| `draw.rs` | gambar menu: bayangan (permukaan sendiri, sekali per ukuran) dan kartu |
| `host.rs` | permukaan jendela: Windows.UI.Composition dengan visual host backdrop (blur DWM) dipotong persegi membulat + permukaan D2D; cadangan DirectComposition tanpa blur. Material per gaya: Sequoia = backdrop polos; Tahoe = + saturasi; Golden Gate = + blur gaussian + saturasi; bila rantai efek ditolak driver, jatuh ke backdrop polos |
| `mod.rs` | mesin menu: tiap tingkat = jendela popup topmost; menu utama menjadi jendela depan dan memegang capture mouse; klik di luar menutup tanpa diteruskan; pesan `WM_MENU_*` ke bar |
| `panel.rs` | jendela panel: `Session`, `Event{Click, RightClick, Toggle, Slide, WheelSlider, Refresh, Changed, Submit, Cancel}`, `Outcome{Keep, Update, Close}`; menutup saat kehilangan fokus, Esc, atau klik ulang di bar (penjaga 300 ms); `WM_PANEL_DONE` |
| `widgets.rs` | `Widget` (enum), `PanelSpec`, `SpecAnim`, tata letak (`layout`), `hit`, gambar D2D (`PanelFonts`) |
| `anim.rs` | logika murni animasi isi Pusat Notifikasi (jadwal masuk bertahap, geser/keluar/masuk per baris) dengan waktu dari `frame::now_ms`; `unit_enter` dipakai Pusat Kontrol: ubin muncul berurutan saat panel dibuka (`widgets::stagger_plan`) |
| `liquid.rs` | resep kaca Tahoe/Golden Gate (blur/saturasi host backdrop) dan kekuatan tepi spekular `Strength.rim`; tepi digambar `draw::draw_glass_rim` yang sama untuk menu dan panel |
| `alert.rs` | alert konfirmasi daya (logika murni + kartu kaca dan scrim di tengah monitor kursor) |
| `textedit.rs` | model kolom teks satu baris (penyisipan, caret, seleksi, topeng, tempel); password ditimpa nol saat dihapus |

## Sistem PanelSpec / Widget

Pemilik panel (di `bar/panels.rs`) membangun `PanelSpec { width, radius, margin, top_pad, bottom_pad,
widgets, enter_id, anim }` dari daftar `Widget`; `widgets::layout` menghitung tinggi tiap baris, `hit`
menerjemahkan klik/seret menjadi `Hit::{Click(id), Toggle(id), Slider{..}}`, dan panel meneruskannya sebagai
`Event` ke pemilik, yang mengembalikan `Outcome`. `Outcome::Update` membangun ulang spec dan menggambar ulang
(`menu::panel::update`). `SpecAnim.screen` memberi nomor layar (lebih dalam = lebih besar) agar panel
beranimasi saat berpindah halaman; `shake` menggetarkan kolom teks (password salah); `esc_cancel` membuat Esc
tanpa kolom berfokus mengirim `Event::Cancel` (mundur satu langkah) alih-alih menutup panel. Tinggi kartu
dianimasikan saat spec berubah.

## Gaya kaca per Look

`theme::GlassMaterial::from_look`: `Classic` (Sequoia), `Liquid` (Tahoe), `Frosted` (Golden Gate);
`theme::panel_look`/`menu_look` memberi warna, radius, dan parameter tepi. Detail di [tema.md](tema.md).

## Invarian dan jebakan

- Tanpa timer saat menu/panel tertutup; selama terbuka hanya timer sekali pakai (tunda submenu, kedip
  pilihan, pudar, gulir tepi) dan timer segarkan opsional per panel.
- Jendela dan permukaan dilepas saat tertutup.
- Menu/panel memanggil `pill::ensure_above` setelah selesai (z-order).
- Password/PIN hanya ada di `textedit` dan ditimpa nol; tidak pernah dicatat.
- Alert: Cancel = tombol bawaan (Enter/Esc), klik scrim tidak menutup, tidak ada modal loop.

## Tes

`model.rs`, `widgets.rs`, `anim.rs`, `textedit.rs`, `alert.rs` memuat tes murni. Pratinjau render:
`bar/panels/preview.rs` (tes `--ignored`, lihat [../pengembangan.md](../pengembangan.md)).
