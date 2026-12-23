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

## Tombol "Windows Controls"

Di baris bawah panel Tahoe/Golden Gate, di samping "Edit Controls", ada kapsul "Windows Controls" (cadangan
bila Control Center buatan kita bermasalah). Klik menutup panel lalu membuka Quick Settings bawaan Windows
lewat `system::open_quick_settings()` (Win+A), fungsi yang sama dengan menu klik kanan Control Center.
Tata letak keduanya: `widgets::cc_edit_buttons` (murni, teruji: tak tumpang tindih, dalam panel, grup
terpusat). Tombol tidak ada di mode Edit. Belum teruji langsung di desktop.

## Mode Edit Controls

Judul "Edit Controls" dengan **OK** dan **Reset**. Klik slot membuka daftar "Choose a control" (kontrol
sekelas). Slider dan Now Playing punya badge "−" dan muncul di "All Controls" untuk ditambah lagi; tinggi
panel menyesuaikan. Esc mundur satu langkah (daftar → mode sunting); Enter memilih/OK.

**Keyboard di pemilih.** Daftar "Choose a control" adalah daftar satu kolom (`CcListRow`), bukan grid. Panah
Atas/Bawah memindahkan sorotan antar baris (tidak membungkus: di ujung tetap di tempat; tanpa sorotan, Bawah
memilih baris pertama dan Atas yang terakhir); Kiri/Kanan tidak berefek pada daftar satu kolom. Enter atau Spasi
memilih baris yang tersorot; Esc menutup pemilih tanpa mengubah. Sorotan memakai mekanisme hover panel
(`hover_id`), jadi tampil sama dengan sorotan mouse. Logika pindah sorotan adalah fungsi murni
`widgets::nav_step` (mendukung `cols` > 1 bila kelak dipakai grid) dan `widgets::nav_items`. Mekanisme ini
berlaku di panel mana pun yang memiliki baris `CcListRow` dan tidak sedang memfokuskan kolom teks. Teruji langsung oleh pemilik (23 Des 2026). Setiap perubahan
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

### Hotspot dan Night Light (toggle sungguhan)

- **Hotspot** (`src/system/hotspot.rs`): API resmi `NetworkOperatorTetheringManager` dari profil koneksi
  internet. Keadaan dibaca hanya saat panel dibuka dan saat menyegarkan (tanpa polling). Start/Stop jalan
  di thread sekali pakai; hasilnya kembali lewat `WM_RADIO_DONE`. Tanpa profil internet / perangkat tak
  mendukung: subtitle "Unavailable" dan klik membuka `ms-settings:network-mobilehotspot`. Operasi gagal:
  subtitle "Failed"; klik berikutnya membuka Settings.
- **Night Light** (`src/system/nightlight.rs`): tak ada API resmi, jadi blob biner `Data` di registry
  pengguna (`CloudStore`) dibaca dan dimodifikasi minimal. Bentuk blob (flag 0x13/0x15, sisipan `10 00`,
  panjang 41/43 byte) **terverifikasi dari dua sampel nyata** yang ditulis Windows. Ada **dua cap waktu**:
  detik Unix (varint 5 byte) dan FILETIME 100 ns (varint 9 byte); Windows memperbarui keduanya tiap
  toggle, jadi kita juga memperbarui keduanya dan membuatnya naik tegas (maks. waktu sekarang dan nilai
  lama + 1). Parser menolak apa pun yang tak persis cocok (termasuk blob awal 13 byte); dalam kasus itu
  tidak ada yang ditulis dan klik membuka `ms-settings:nightlight`. Tes memakai kedua sampel sebagai
  konstanta, tidak menyentuh registry.
- Kedua tile bekerja juga setelah disunting lewat Edit Controls (klik lewat id katalog).
- **Teruji langsung** di Windows nyata oleh pemilik (23 Des 2026): Hotspot nyala/mati dan Night Light mengikuti toggle dengan andal setelah kedua cap waktu diperbarui.

Battery Saver tetap membuka halaman Settings. Halaman detail Wi-Fi dan Bluetooth sudah ada (membuka panel
Wi-Fi/Bluetooth dari kapsulnya; lihat [jaringan-bluetooth.md](jaringan-bluetooth.md)).
Perilaku mode Edit di desktop **belum teruji langsung**.

## Tes

`cc_layout.rs`: tes murni validasi, tukar, hapus/tambah; config:
`[control_center]` parse; render pratinjau di `panels/preview.rs`.
