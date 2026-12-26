# Referensi config.toml

Sumber kebenaran: `src/config.rs` (tipe dan nilai bawaan) dan `config.toml` di akar repo (berkas bawaan,
ditanam ke exe lewat `include_str!`). Semua bagian memakai `#[serde(default, deny_unknown_fields)]`:
**kunci yang tidak dikenal membuat config gagal dimuat** (pesan galat ditampilkan, wictop jalan dengan
bawaan), sedangkan kunci yang hilang memakai bawaan. Satuan ukuran = piksel logis (ikut DPI monitor).

## Lokasi dan aturan memilih (`src/persist.rs`)

Urutan: (1) `config.toml` di sebelah exe bila ada **dan** folder bisa ditulis; (2) `%APPDATA%\wictop\config.toml`
bila ada; (3) di sebelah exe bila ada (hanya baca); (4) pasang baru: di sebelah exe bila bisa ditulis,
selain itu `%APPDATA%\wictop`. Bila tidak ada sama sekali, berkas bawaan ditulis. Penulisan selalu atomik
(`.tmp` + rename); kegagalan tulis ditandai indikator kecil di Settings. `order.txt` (urutan item status)
berada di folder yang sama. Lirik lokal dibaca dari `%APPDATA%\wictop\lyrics`.

Perubahan dari Settings berlaku langsung. Menyunting berkas lalu klik logo > wictop > "Reload Config"
memuat ulang tanpa restart.

Contoh minimal (kunci yang tidak ditulis memakai bawaan):

```toml
[bar]
height = 30

[appearance]
look = "tahoe"

[pill]
style = "island"
```

Kolom **Settings**: ya = ada barisnya di jendela Settings; tidak = hanya lewat berkas (atau dikelola
bagian lain, dicatat di keterangan). Tanda "?" pada tipe berarti opsional (tak ada di `config.toml`
bawaan atau berupa komentar).

## [bar]

| Kunci | Tipe | Bawaan | Nilai sah | Settings | Keterangan |
|---|---|---|---|---|---|
| `height` | angka | 24 | dijepit 16..200 | ya (Compact 24 / Tall 30) | tinggi bar |
| `margin_top` | angka | 0 | ≤ 200 | tidak | > 0 membuat bar mengambang |
| `margin_side` | angka | 0 | | tidak | margin kiri/kanan |
| `rounded` | bool | false | | tidak | sudut membulat Windows 11 |
| `inset_left` | angka | 6.0 | | tidak | jarak tepi kiri ke logo |
| `inset_right` | angka | 10.0 | | tidak | jarak tepi kanan ke jam |
| `highlight_radius` | angka | 3.0 | | tidak | sudut sorotan item terbuka |
| `logo` | teks | `"windows"` | `"windows"`, `"wictop"` | ya | gambar logo kiri |
| `logo_path` | teks | `""` | path gambar PNG/ICO/JPG/BMP/GIF | ya | logo kustom; kosong = logo bawaan. Dibaca sekali saat dimuat; gambar > 8 MB atau > 4 MP, hilang, atau rusak = logo bawaan |
| `auto_hide` | bool | false | | ya | sembunyi, muncul saat kursor di tepi atas (120 ms) |
| `hide_on_maximized` | bool | false | | ya | sembunyi saat ada jendela maximize di monitor itu |
| `keep_windows_below` | bool | true | | ya | turunkan jendela yang puncaknya di balik bar ([arsitektur](arsitektur.md#5-penahan-jendela-srcbarclamprs)) |
| `all_monitors` | bool | false | | ya | bar di semua monitor |
| `exclude_monitors` | daftar teks | `[]` | nama perangkat, mis. `"\\\\.\\DISPLAY2"` | tidak | dilewati bila `all_monitors` |

## [appearance]

| Kunci | Tipe | Bawaan | Nilai sah | Settings | Keterangan |
|---|---|---|---|---|---|
| `look` | teks | `"sequoia"` | `"sequoia"`, `"tahoe"`, `"golden_gate"` (alias `"golden"`) | ya (tiga kartu) | gaya visual seluruhnya |
| `theme` | teks | `"auto"` | `"auto"`, `"dark"`, `"light"` | ya | ikut Windows atau dipaksa |
| `backdrop` | teks | `"auto"` | `"auto"`, `"acrylic"`, `"mica"`, `"none"` | ya | auto: Sequoia = acrylic, Tahoe/Golden Gate = tanpa latar |
| `color` | teks | `"auto"` | `"auto"`, `"white"`, `"black"`, `"#RRGGBB"` | tidak | warna lapisan bar; auto = warna bawaan |
| `opacity` | angka? | tidak ada (0.38) | 0..1 | tidak | hanya dipakai bila `color` tetap |
| `transparency` | angka | 0.5 | 0..1 | ya (Clear/Default/Frosted/Solid) | keburaman bar dan menu |
| `reduce_transparency` | bool | false | | ya | lapisan minimal 97% |
| `border_color` | teks | `"auto"` | seperti `color` | tidak | garis tepi bawah bar |
| `border_opacity` | angka | 0.0 | 0..1 | tidak | 0 = tanpa garis |
| `highlight_opacity` | angka | 0.0 | 0..1 | tidak | 0 = otomatis (20% gelap, 10% terang) |
| `clear_text` | teks | `"auto"` | `"auto"`, `"white"`, `"black"` | ya ("Bar Text", redup bila bar berlatar) | warna teks bar tanpa latar; auto = ikut yang tampil di belakang bar (dibaca per kejadian), putih/hitam = tetap tanpa pembacaan layar. Latar lain dan menu tidak terpengaruh |
| `glass` | (apa saja) | — | — | tidak | **kunci lama**: diterima dan diabaikan agar config lama tetap termuat |

Bila transparansi Windows mati atau penghemat energi aktif, bar dan menu memakai warna polos; kontras
tinggi memakai warna sistem ([modul/tema.md](modul/tema.md)).

## [pill]

| Kunci | Tipe | Bawaan | Nilai sah | Settings | Keterangan |
|---|---|---|---|---|---|
| `enabled` | bool | true | | ya | nonaktif juga melewati sapaan "hello" |
| `media` | bool | true | | ya | musik yang sedang diputar |
| `volume` | bool | false | | ya | HUD volume di pill |
| `notifications` | bool | true | | ya | notifikasi Windows di pill |
| `battery` | bool | true | | ya | HUD charger dan 20/10/5% |
| `brightness` | bool | false | | ya | HUD kecerahan |
| `caps_lock` | bool | true | | ya | HUD Caps Lock |
| `copied` | bool | true | | ya | HUD "Copied" (tanpa membaca isi clipboard) |
| `timer` | bool | true | | ya | tab Timer |
| `clipboard` | bool | true | | ya | tab Clipboard; false = clipboard tidak pernah dibaca |
| `shelf` | bool | true | | ya | tab Shelf |
| `system` | bool | true | | ya | tab System |
| `calendar` | bool | true | | ya | tab Calendar (kalender bulan penuh, hanya tanggal); awal pekan mengikuti Windows |
| `lyrics` | bool | false | | ya | lirik di pemutar pill; juga diubah tombol lirik di notch (menyalakan = ikut menyalakan `[lyrics] online`) |
| `hide_windows_osd` | bool | true | | ya | sembunyikan OSD volume/kecerahan Windows |
| `hide_windows_toasts` | bool | true | | ya | sembunyikan toast Windows |
| `style` | teks | `"notch"` | `"notch"`, `"island"`, `"notification"` | ya | bentuk pill |
| `clock` | teks | `"notch"` | `"notch"`, `"bar"` | ya | jam di notch (hanya gaya notch); selain itu jam di bar |
| `open_on_hover` | bool | true | | ya | buka panel setelah disorot 200 ms |
| `color` | teks | `"#000000"` | `"#RRGGBB"` | tidak | warna pill |
| `opacity` | angka | 1.0 | 0..1 | tidak | |
| `rim_opacity` | angka | 0.13 | 0..1 | tidak | garis tepi putih tipis |

## [pill.island]

Gaya `island` dan `notification`. Tiap keadaan berupa tabel inline `{ width, height, radius }`.

| Kunci | Tipe | Bawaan | Nilai sah | Settings | Keterangan |
|---|---|---|---|---|---|
| `idle` | tabel | `{ width = 112, height = 22, radius = 11 }` | | tidak | diam |
| `media` | tabel | `{ width = 150, height = 22, radius = 11 }` | | tidak | musik |
| `hud` | tabel | `{ width = 176, height = 22, radius = 11 }` | | tidak | volume/baterai |
| `notice` | tabel | `{ width = 320, height = 54, radius = 20 }` | | tidak | notifikasi |
| `open` | tabel | `{ width = 300, height = 150, radius = 24 }` | | tidak | panel terbuka |
| `hover_width` | angka | 6 | | tidak | tambahan lebar saat disorot |
| `hover_height` | angka | 2 | | tidak | tambahan tinggi saat disorot |

## [pill.notch]

Gaya `notch`. Tiap keadaan `{ width, below, ear, bottom }`: `width` termasuk kedua telinga, `below` = tinggi
di bawah bar, `ear` = lebar lengkung cekung di sudut atas, `bottom` = radius sudut bawah.

| Kunci | Tipe | Bawaan | Nilai sah | Settings | Keterangan |
|---|---|---|---|---|---|
| `idle` | tabel | `{ width = 184, below = 0, ear = 6, bottom = 9 }` | | tidak | diam |
| `media` | tabel | `{ width = 208, below = 0, ear = 6, bottom = 9 }` | | tidak | musik |
| `hud` | tabel | `{ width = 220, below = 0, ear = 6, bottom = 9 }` | | tidak | HUD |
| `notice` | tabel | `{ width = 344, below = 50, ear = 12, bottom = 20 }` | | tidak | notifikasi |
| `open` | tabel | `{ width = 338, below = 122, ear = 19, bottom = 24 }` | | tidak | panel terbuka |
| `hover_width` | angka | 6 | | tidak | |
| `hover_height` | angka | 2 | | tidak | |

## [text]

| Kunci | Tipe | Bawaan | Nilai sah | Settings | Keterangan |
|---|---|---|---|---|---|
| `font` | teks | `"Segoe UI Variable Text"` | nama font | tidak | cadangan Segoe UI bila tak terpasang |
| `size` | angka | 13.5 | | ya (Small 12.5 / Default 13.5 / Large 15) | |
| `color` | teks | `"auto"` | `"auto"`, `"white"`, `"black"`, `"#RRGGBB"` | tidak | auto: putih di bar gelap, hitam di bar terang |
| `opacity` | angka? | tidak ada (0.92 putih / 0.85 hitam) | 0..1 | tidak | |

## [startup]

| Kunci | Tipe | Bawaan | Nilai sah | Settings | Keterangan |
|---|---|---|---|---|---|
| `hello` | bool | true | | ya | sapaan "hello" di notch (butuh `[pill] enabled`) |
| `hello_duration_ms` | angka | 3200 | dijepit 1200..8000 | ya (Short 2000 / Default 3200 / Long 5000) | animasi dimatikan Windows: 700 ms tanpa animasi menulis |

## [power]

| Kunci | Tipe | Bawaan | Nilai sah | Settings | Keterangan |
|---|---|---|---|---|---|
| `confirm` | bool | true | | ya | alert kaca untuk Restart/Shut Down/Log Out; false = langsung |
| `confirm_timeout_s` | angka | 60 | 0 = tanpa hitung mundur | ya (Off/30/60/120 s) | habis = aksi dijalankan |

## [corners]

| Kunci | Tipe | Bawaan | Nilai sah | Settings | Keterangan |
|---|---|---|---|---|---|
| `enabled` | bool | false | | ya (Appearance > Screen Corners) | keempat sudut tiap monitor dibulatkan (overlay hitam tembus klik) |
| `radius` | angka | 12 | dijepit 2..48 (piksel logis) | ya (kolom angka px) | diskalakan DPI tiap monitor; maksimum separuh sisi pendek monitor |
| `fullscreen` | teks | `"hide"` | `"hide"`, `"keep"` | ya | per monitor: `hide` = sudut monitor yang menampilkan aplikasi/game fullscreen disembunyikan; `keep` = tetap tampil (game di monitor itu bisa kehilangan VRR/independent flip, +1 frame latensi) |

## [control_center]

Dikelola mode "Edit Controls" di panel (Tahoe/Golden Gate); setiap perubahan disimpan atomik. Id yang
salah (tak dikenal, kembar, kelas salah, jumlah salah) membuat kelompok itu kembali ke bawaan tanpa galat.
Katalog 21 id: kapsul `wifi bluetooth airplane focus hotspot battery_saver night_light nearby`; bulat
`task_view mirror dark_mode screenshot lock show_desktop calculator keyboard magnifier clock settings`;
slider `display sound` ([modul/pusat-kontrol.md](modul/pusat-kontrol.md)).

| Kunci | Tipe | Bawaan | Nilai sah | Settings | Keterangan |
|---|---|---|---|---|---|
| `capsules` | daftar teks | `["wifi","bluetooth","airplane"]` | 3 id kapsul | tidak (Edit Controls) | kolom kiri |
| `focus_slot` | teks | `"focus"` | id kapsul | tidak (Edit Controls) | kapsul keempat |
| `circles` | daftar teks | `["task_view","mirror","dark_mode","screenshot"]` | 4 id bulat | tidak (Edit Controls) | tombol bulat |
| `sliders` | daftar teks | `["display","sound"]` | 0..2 id slider | tidak (Edit Controls) | |
| `media` | bool | true | | tidak (Edit Controls) | Now Playing |

## [ai]

Pemakaian alat AI dari log lokal ([modul/ai-usage.md](modul/ai-usage.md)); hanya baca, tanpa jaringan.

| Kunci | Tipe | Bawaan | Nilai sah | Settings | Keterangan |
|---|---|---|---|---|---|
| `enabled` | bool | false | | ya (Menu Bar > AI Usage > Enable) | menyalakan thread pembaca; ikon robot membuka panel |
| `show_in_bar` | bool | false | | ya (Show in Menu Bar) | angka token blok 5 jam aktif di sebelah ikon |
| `extra_roots` | daftar teks | `[]` | jalur profil, mis. `'\\wsl.localhost\Ubuntu\home\nama'` | tidak | akar tambahan; akar WSL hanya dibaca bila WSL sedang berjalan |

## [items]

| Kunci | Tipe | Bawaan | Nilai sah | Settings | Keterangan |
|---|---|---|---|---|---|
| `brand` | bool | true | | ya | logo |
| `app_name` | bool | true | | ya | nama aplikasi aktif |
| `input` | bool | true | | ya | bahasa input |
| `volume` | bool | true | | ya | |
| `battery` | bool | true | | ya | hilang otomatis bila tak ada baterai |
| `battery_percent` | bool | false | | ya | |
| `wifi` | bool | true | | ya | |
| `bluetooth` | bool | false | | ya | |
| `focus` | teks | `"when_active"` | `"always"`, `"when_active"`, `"off"` | ya | |
| `weather` | bool | false | | ya | memakai internet (Open-Meteo) |
| `lyrics` | bool | false | | ya | baris lirik di bar |
| `tray_icons` | teks | `"grouped"` | `"grouped"`, `"hidden"` | ya | grouped = tombol di bar; hidden = klik kanan Pusat Kontrol |
| `search` | bool | true | | ya | ikon robot AI (nama kunci `search` dipertahankan demi kompatibilitas); klik sementara masih membuka Search Windows |
| `control_center` | bool | true | | ya | |
| `privacy` | bool | true | | ya | titik kamera/mikrofon |
| `clock` | bool | true | | ya | |
| `app_menus` | bool | true | | ya | judul menu aplikasi |
| `input_label` | teks | `"country"` | `"country"`, `"language"` | ya | |
| `order` | daftar teks | `[]` | `input volume battery wifi search` | tidak (Ctrl+drag di bar) | hasil drag disimpan di `order.txt`; hapus berkas itu lalu Restart wictop untuk reset |
| `stats_cpu` | bool | false | | ya | sel CPU (1 Hz hanya saat aktif dan bar terlihat) |
| `stats_mem` | bool | false | | ya | |
| `stats_disk` | bool | false | | ya | |
| `stats_net` | bool | false | | ya | |

## [clock]

| Kunci | Tipe | Bawaan | Nilai sah | Settings | Keterangan |
|---|---|---|---|---|---|
| `format` | teks | `"%a %d %b  %H:%M"` | kode di bawah | ya (preset/komponen) | format ala strftime |

Kode: `%a %A` hari (singkat/panjang), `%d %e` tanggal (01 / 1), `%b %B` bulan, `%m` bulan angka, `%Y` tahun,
`%H %M %S` jam:menit:detik, `%I` jam 12, `%p` AM/PM, `%%` tanda persen; nama hari/bulan mengikuti bahasa
Windows. Dengan `[pill] clock = "notch"` format dipecah tanpa diubah: bagian dari kode jam pertama sampai
yang terakhir menjadi jam di notch, sisanya tanggal di bar (tanpa kode jam: jam `%H:%M`; tanpa kode
tanggal: `%a %d %b`). Dengan `clock = "bar"` seluruh format dipakai apa adanya.

## [menu]

| Kunci | Tipe | Bawaan | Nilai sah | Settings | Keterangan |
|---|---|---|---|---|---|
| `highlight` | teks | `"blue"` | `"blue"`, `"accent"`, `"#RRGGBB"` | ya | warna aksen: sorotan menu dan panel (toggle, slider, ikon aktif). Settings > Appearance > Accent Color: Blue / Windows Accent / Custom (kolom kode heksa; hanya kode sah disimpan). `"accent"` memilih teks/ikon di atas aksen putih atau hitam otomatis |
| `blur` | bool | true | | ya | false = lapisan warna saja |
| `shadow` | bool | true | | ya | |
| `radius` | angka | 6.0 | | tidak | radius kartu |
| `row_height` | angka | 22.0 | | tidak | |
| `font_size` | angka | 13.0 | | tidak | |

## [weather]

Aktif hanya bila `[items] weather = true`. Lokasi diganti dari panel Cuaca (klik nama kota), yang menulis
`city`, `lat`, `lon`, dan `recent`.

| Kunci | Tipe | Bawaan | Nilai sah | Settings | Keterangan |
|---|---|---|---|---|---|
| `city` | teks | `"Jakarta"` | | tidak (panel Cuaca) | nama tampilan |
| `lat` | angka | -6.2088 | | tidak (panel Cuaca) | |
| `lon` | angka | 106.8456 | | tidak (panel Cuaca) | |
| `unit` | teks | `"c"` | `"c"`, `"f"` | ya | |
| `colored_icons` | bool | true | | ya | |
| `recent` | daftar teks | `[]` | `"Nama\|lat\|lon"`, maks 5, terbaru dulu | tidak (panel Cuaca) | entri rusak diabaikan; aman dikosongkan |

## [lyrics]

| Kunci | Tipe | Bawaan | Nilai sah | Settings | Keterangan |
|---|---|---|---|---|---|
| `online` | bool | false | | ya | cari lirik di LRCLIB (satu-satunya layanan) bila `.lrc` lokal tidak ada; dinyalakan juga oleh tombol lirik di notch, tidak dimatikan olehnya |

## Catatan

- Warna: `"#RRGGBB"` (6 digit heksa) atau, di tempat yang menerimanya, `"auto"`/`"white"`/`"black"`.
- Pemeriksaan konsistensi dengan `config.toml` dilakukan dengan skrip sekali pakai (lihat laporan tugas docs1);
  tes `default_file_parses` memastikan `config.toml` bawaan selalu bisa dimuat.
