# AI Usage (pemakaian alat AI dari log lokal)

Ikon robot AI di bar (slot `Item::Search`, kunci `items.search`) membuka panel "AI Usage" berisi pemakaian
alat AI lokal pengguna. **Hanya membaca log di disk**: tanpa jaringan, tanpa token/kredensial, tanpa memanggil
daemon. Mati bawaan (`[ai] enabled = false`). Kode: `src/ai/` (inti) dan `src/bar/ai_panel.rs` (panel).

## Berkas

| Berkas | Isi |
|---|---|
| `src/ai/json.rs` | pengurai JSON minimal satu baris (serde_json tidak tersedia offline); kedalaman dibatasi |
| `src/ai/model.rs` | **murni**: parser baris Claude/Codex, waktu ISO, dedupe key, `Usage` (agregasi 5 mnt/30 mnt/hari ini), blok 5 jam, aturan akar WSL, format teks |
| `src/ai/scan.rs` | `LineReader` (pemecah baris + batas panjang), `Scanner` (temukan berkas, baca byte baru, ringkasan) |
| `src/ai/mod.rs` | `Service` (thread pembaca, start/stop, `set_viewing`, `refresh`), `Reader`, pemeriksaan WSL pasif, jam lokal, baterai |
| `src/bar/ai_panel.rs` | `spec(enabled, snapshot, now)` murni + `AiPanel` (keadaan panel) |

## Sumber data (hanya nama kunci yang dipakai; teks percakapan tidak pernah disimpan)

- **Claude Code**: `<akar>\.claude\projects\**\*.jsonl`. Satu baris per blok pesan API; yang dihitung baris
  `type = "assistant"` dengan `message.usage`. Token = `input_tokens + cache_creation_input_tokens +
  output_tokens` (cache read **tidak** dihitung). Satu pesan muncul berkali-kali (satu baris per blok isi, usage
  identik): dihitung sekali per `message.id` + `requestId` (yang pertama terlihat).
- **Codex**: `<akar>\.codex\sessions\**\*.jsonl`, baris `payload.type = "token_count"`. Token =
  `last_token_usage.input - cached_input + output`; baris dengan `total_token_usage.total_tokens` yang tidak naik
  (pengulangan) dibuang per berkas. Satu-satunya sumber dengan **persen limit asli**: `rate_limits.primary/secondary`
  (`used_percent`, `window_minutes`, `resets_at` atau `resets_in_seconds`); limit yang waktu resetnya sudah lewat
  disembunyikan. **Format Codex belum diverifikasi pada data nyata** (tidak ada `.codex` di mesin pengembangan);
  parser diuji dengan baris sintetis berdasarkan format yang diketahui.
- **Antigravity: tidak didukung.** Datanya (`~/.gemini/antigravity-cli/conversations/*.db`) adalah SQLite dengan isi
  blob (kemungkinan protobuf) tanpa format terdokumentasi; `history.jsonl` dan `cli.log` tidak memuat jumlah token.
  Tidak ada sumber yang bisa dibaca dengan andal, jadi dilewati (tidak ditebak).

## Lokasi

- Profil Windows (`%USERPROFILE%`) **selalu** diperiksa bila ada.
- Akar tambahan lewat `[ai] extra_roots` (jalur Windows biasa atau UNC), mis. `\\wsl.localhost\Ubuntu\home\nama`.
- **WSL tidak dibangunkan.** Mengakses `\\wsl.localhost\<distro>` memulai distro, padahal wictop tidak boleh
  membangunkan WSL yang sengaja dimatikan. Aturan: untuk akar UNC WSL (`\\wsl.localhost\`, `\\wsl$\`),
  sebelum ada panggilan berkas apa pun `model::root_allowed(path, wsl_awake)` harus benar. `wsl_awake` dibaca pasif
  dari daftar proses (`CreateToolhelp32Snapshot`) mencari proses `vmmemWSL` (VM WSL2 hidup). `vmmem` polos tidak
  dipercaya (bisa milik VM lain). Tidak memanggil `wsl.exe`. Bila tidak berjalan atau tidak bisa ditentukan, akar
  dilewati dan panel menampilkan "WSL not running". Batas: `vmmemWSL` hidup berarti VM menyala, tetapi satu distro
  tertentu bisa saja belum dimulai di dalamnya; mengakses UNC-nya lalu memulai distro itu (VM sudah hidup, jadi
  tidak "membangunkan WSL" dari mati).

## Pembacaan dan performa

- Satu thread `ai-usage` hidup **hanya selama `[ai] enabled = true`**; dimatikan = thread berhenti di titik cek
  berikutnya dan seluruh memori (event, dedupe, posisi berkas) dilepas. Menyalakan lagi membuat thread baru.
- Memindai **hanya saat panel terbuka atau angka di bar aktif** (`show_in_bar`); selain itu thread tidur di
  `Condvar` tanpa timer (CPU idle ~0). Interval 10 dtk (30 dtk di baterai); `Refresh` di menu klik kanan memindai
  segera.
- Inkremental: posisi byte per berkas; hanya byte yang ditambahkan dibaca, hanya baris utuh yang diurai (sisa baris
  ditahan). Berkas lebih kecil dari posisi tersimpan = dipotong/diganti, dibaca ulang dari awal (dedupe mencegah
  hitung ganda). Hanya berkas yang diubah dalam 48 jam terakhir; baris >8 MB dibuang; baris diperiksa dengan
  pencarian substring sebelum diurai. Baris rusak, berkas terkunci, atau galat buka dilewati diam-diam (tanpa log).
- Yang disimpan hanya agregat: daftar `(waktu, jumlah token)` 48 jam terakhir + kunci dedupe berupa hash 64 bit.
- "Hari ini" = sejak 00:00 waktu lokal. Blok 5 jam: dimulai pada jam penuh (UTC) pesan pertama, berlangsung 5 jam;
  pesan sesudah akhir blok atau >5 jam setelah pesan terakhir memulai blok baru.
- Hasil dikirim ke bar lewat `WM_AI_USAGE` hanya bila snapshot berubah; panel membaca snapshot sendiri tiap 1 dtk.

## Tampilan

- Klik ikon = panel (menggantikan Win+S), lebar 328, margin 16. Judul besar "AI Usage"; tiap alat: kepala semibold
  dengan titik aksen (Claude oranye, Codex hijau), dua angka besar (token blok 5 jam dan hari ini) dengan label di
  bawahnya, kapsul progres sisa waktu blok, pasangan label-nilai rata kanan (5 menit, 30 menit), dan untuk Codex
  kapsul persen limit + waktu reset (aksen; kuning >= 75%, merah >= 90%). Teks sekunder memakai
  `soft_text` (teks utama 74% opak) supaya tetap terbaca di atas kaca. Pesan: fitur mati "Turn on AI Usage in
  Settings"; tanpa alat "No AI tools found" (+ keterangan); akar WSL dilewati "WSL not running" (+ keterangan).
- Widget baru di `menu/widgets.rs`: `Heading`, `StatPair`, `KeyValue`, `Meter` (+ font `heading_large`, `heading`,
  `stat`; tinggi tetap, diuji). Ukuran font mengikuti `[menu] font_size` dan DPI seperti panel lain.
- Radius sudut: spec memakai 12 seperti panel Baterai/Background Apps; radius efektif = `max(spec, minimum gaya)`
  (Sequoia 0, Tahoe 20, Golden Gate 14) lewat `menu::panel::effective_radius`, dipakai untuk spec awal **dan** setiap
  `Outcome::Update`/`update()`. Sebelumnya minimum hanya diterapkan saat membuka panel, sehingga pembaruan berkala
  (1 dtk) mengembalikan radius ke 12 dan sudut kartu + wilayah blur berubah di tengah jalan.
- `[ai] show_in_bar`: angka kecil (jumlah token blok 5 jam aktif semua alat) di sebelah ikon; mati bawaan.
- Klik kanan ikon: Refresh, Settings…
- Settings > Menu Bar > grup "AI Usage": Enable, Show in Menu Bar. Baris "AI Assistant" tetap mengatur ikonnya.

## Urutan ikon

`DEFAULT_ORDER` kini diawali `Search`, sehingga ikon AI berada tepat di kanan ikon Background Apps (tray grid)
untuk pengguna tanpa `order.txt`. `order.txt` tersimpan (hasil Ctrl+drag) tidak ditimpa: `resolve_order` menaruh
nama dari berkas itu lebih dulu dan hanya menambahkan yang belum tercatat. Pengguna dengan `order.txt` lama
memindahkan ikon dengan Ctrl+drag atau menghapus berkas itu lalu Restart wictop.

## Tes

Pure: parser tiap format, dedupe, blok 5 jam, agregasi jendela, posisi berkas inkremental dan pemotongan,
baris rusak, aturan "WSL mati = lewati" (tanpa menyentuh berkas), spesifikasi panel. Render offscreen:
`./build.sh test --release -- --ignored render_ai_panel` (data sintetis; PNG `ai2-*.png` di %TEMP%, tiga gaya, terang/gelap, plus DPI 150%).
Belum teruji langsung di desktop nyata: klik/klik kanan ikon, panel hidup, angka di bar, pembacaan log sungguhan
selama dipakai, perilaku WSL hidup/mati.
