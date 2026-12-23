# Pusat Kontrol (`src/bar/cc_layout.rs`, `src/bar/panels.rs`, `src/system/airplane.rs`)

**Tujuan.** Panel Pusat Kontrol dengan dua rupa: Sequoia (tata letak tetap) dan Tahoe/Golden Gate (tata
letak yang bisa disunting lewat **Edit Controls**).

## Model (`cc_layout.rs`, murni)

- Katalog `CATALOG` berisi **21 kontrol** dalam tiga kelas ukuran: kapsul (8): `wifi bluetooth airplane focus
  hotspot battery_saver night_light nearby`; bulat (11): `task_view mirror dark_mode screenshot lock
  show_desktop calculator keyboard magnifier clock settings`; slider (2): `display sound`.
- Slot: 3 kapsul kolom kiri + 1 `focus_slot` (`CAPSULES = 4`), 4 bulat (`CIRCLES`), 0..2 slider
  (`MAX_SLIDERS`), dan Now Playing (`media`).
- `CcConfig::from_raw/from_section` memvalidasi: id tak dikenal, kembar, kelas salah, atau jumlah salah →
  **kelompok itu** jatuh ke bawaan tanpa galat. `assign(slot, id)` menukar bila id sudah dipakai slot lain;
  `remove_slider`, `removed`, `add` mengelola slider/Now Playing yang dihapus ("All Controls").
- `action(id)` memetakan id ke `Act` (aksi yang dijalankan panel).

## Mode Edit Controls

Judul "Edit Controls" dengan **OK** dan **Reset**. Klik slot membuka daftar "Choose a control" (kontrol
sekelas). Slider dan Now Playing punya badge "−" dan muncul di "All Controls" untuk ditambah lagi; tinggi
panel menyesuaikan. Esc mundur satu langkah (daftar → mode sunting); Enter memilih/OK. Setiap perubahan
disimpan atomik ke `[control_center]` ([../config.md](../config.md#control_center)) dan memberi tahu bar lewat
`WM_CC_SAVED` (hanya `control_center` disalin ke config memori; panel terbuka tidak terganggu).
Penyimpanan adalah no-op di bawah `#[cfg(test)]`.

## Airplane Mode (`system/airplane.rs`)

Mematikan semua radio lewat Windows.Devices.Radios dan, saat dimatikan, menyalakan kembali radio yang tadinya
menyala (bawaan Wi-Fi + Bluetooth). Keputusan murni di `plan`/`is_on`; pekerja WinRT berjalan di thread sendiri.

## Isi panel

Ubin konektivitas (Wi-Fi/Bluetooth/Airplane), Focus, slider Display (WMI + DDC/CI asinkron, lihat
[sistem.md](sistem.md)) dan Sound, Now Playing (termasuk sampul album; cache brush bitmap per `Arc`
dan perangkat D2D), tombol Edit dan Screenshot, serta halaman detail Wi-Fi, Bluetooth, Focus, Display
(sakelar Dark Mode), dan Sound. Klik kanan membuka Quick Settings Windows.

## Batas yang diketahui

Toggle sungguhan Hotspot, Battery Saver, dan Night Light, serta halaman detail Wi-Fi/Bluetooth khusus di
Pusat Kontrol dan navigasi panah di pemilih kontrol, masih roadmap ([../status.md](../status.md)).
Perilaku mode Edit di desktop **belum teruji langsung**.

## Tes

`cc_layout.rs`: tes murni validasi, tukar, hapus/tambah; config:
`[control_center]` parse; render pratinjau di `panels/preview.rs`.
