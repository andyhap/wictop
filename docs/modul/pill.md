# Modul pill (`src/pill/`)

**Tujuan.** Pill ala Dynamic Island: jendela `WictopPill` sendiri (dimiliki bar, selalu di atasnya),
animasi pegas antarkeadaan dalam satu gaya (`notch`/`island`/`notification`), panel dengan tab, dan input.
Logika dipisah dari Win32: `state.rs` dan `shape.rs` murni.

## Berkas

| Berkas | Isi |
|---|---|
| `mod.rs` | jendela, timer, region klik, input, penghubung ke `state`/`shape`/`draw`; pesan lokal `WM_*` ([../arsitektur.md](../arsitektur.md)); API untuk bar (`media_play_pause`, `media_previous`, `media_next`, `fullscreen`, `follow`, `ensure_above`) |
| `state.rs` | `Machine`: event masuk → `Mode` + efek timer. Prioritas mode: fullscreen (`Hidden`) > notifikasi > panel terbuka > HUD (volume/baterai/kecerahan/Caps Lock/Copied) > musik > timer > diam. Juga `MediaHold` (musik tetap 5 dtk setelah dijeda; sesi hilang baru dipercaya setelah 1,5 dtk), `Fade`, `motion` |
| `shape.rs` | geometri pulau/notch dan `Morph` (pegas bentuk), penjepitan nilai config; `Mode::Hidden` = naik keluar layar dan memudar |
| `spring.rs` | pegas teredam analitik (hasil sama pada laju frame berapa pun; target boleh berganti di tengah gerak) |
| `draw.rs` | gambar bentuk dan isi tiap keadaan |
| `media.rs` | pembaca SMTC di thread sendiri, `Command`, `Settle` (di bawah) |
| `notices.rs` | notifikasi Windows lewat `UserNotificationListener`; yang dicek tiap detik hanya penghitung perubahan SQLite database notifikasi (48 byte), daftar diambil bila penghitung berubah. Clear/Remove diteruskan ke Windows, tetapi hasilnya bisa gagal diam-diam; karena itu kunci notifikasi yang dibersihkan pengguna (Id + waktu pembuatan + hash identitas aplikasi) disimpan di RAM (`Dismissed`, maks 2000, dibuang setelah 3 bacaan tanpa kunci itu) dan disaring dari setiap bacaan, supaya yang lama tidak muncul lagi saat ada notifikasi baru. Bila `ClearNotifications` mengembalikan galat (terukur: 0x80070490 sementara Windows tetap menyimpan semuanya), thread pekerja yang sama lanjut `RemoveNotification(id)` berurutan untuk setiap id snapshot saat Clear ditekan (`clear_fallback_plan`, murni dan teruji); bila Clear berhasil, cadangan tidak jalan. |
| `lyrics.rs` | lirik `.lrc` lokal (`%APPDATA%\wictop\lyrics`), opsional LRCLIB bila `[lyrics] online`; cache RAM maks 32 lagu |
| `clipboard.rs`, `shelf.rs`, `timer.rs`, `sysmon.rs` | tab Clipboard (RAM saja, maks 20, hormati format pengecualian password manager), Shelf (hanya path, tidak memindah/mengubah/menghapus file), Timer (logika murni, tanpa timer Win32 saat berhenti), System (CPU/RAM/jaringan 1 Hz hanya saat tab terlihat) |

## Alur keadaan

Input/data → `Machine::handle(Event)` → `Vec<Effect>` (`Start/Stop(Timer, ms)`) → `Pill::send` memasang
timer Win32 (id mulai `TIMER_MACHINE` = 10) → `refresh()` menghitung ulang `mode()`, target bentuk, dan
`morph.retarget` setiap kali. Karena `refresh` dijalankan di setiap `send`, target tidak tersangkut di `Hidden`
setelah `Fullscreen(false)` (dibuktikan tes `leaving_hidden_reaches_visible_target`). Event yang datang saat
fullscreen (media, volume, notifikasi) hanya mengubah state; mode dihitung ulang setelah fullscreen selesai.

## Media dan `Settle`

- Perintah: `Command::{Previous, SetPlaying(bool), Next, Seek(ms), ToggleShuffle, CycleRepeat}`. Putar/jeda
  **eksplisit** (`TryPlayAsync`/`TryPauseAsync`); toggle hanya cadangan bila perintah eksplisit gagal dan
  status sesi masih berlawanan.
- Pemutar remote (mis. Limusic mengontrol HP) melapor status/posisi bolak-balik. `Settle` (murni) membuka
  **jendela 1500 ms** setelah putar/jeda atau seek pengguna: laporan yang bertentangan dengan niat
  diabaikan (tampilan tetap niat); jendela menutup saat laporan cocok (seek: dalam 2,5 dtk dari
  target + waktu berlalu bila playing), saat waktu habis, atau saat judul lagu berubah. Next/Previous tidak
  membuka jendela. Tampilan berubah langsung (optimistis) saat diklik (`Pill::begin_play_pause`).
- Di luar jendela, tampilan mengikuti SMTC apa adanya; flapping tidak ditambal. Perilaku nyata dengan
  Limusic **belum teruji langsung** ([../status.md](../status.md)).

## Invarian dan jebakan

- Pill tidak boleh membuat bar menaikkan z-order (`follow` hanya memanggil `SetWindowPos` bila perlu, karena
  tiap panggilan memicu `WM_WINDOWPOSCHANGED` di kedua jendela).
- Timer hanya hidup selama ada yang bergerak atau berubah (`schedule()`); diam = nol kerja.
- Clipboard tidak pernah ditulis ke disk atau dicatat; `[pill] clipboard = false` = tidak membaca sama sekali.
- `Machine` harus tetap benar bila `Fullscreen(false)` datang dua kali atau tanpa `true` sebelumnya.

## Tes

`state.rs` (urutan event, prioritas mode, fullscreen idempoten, event saat fullscreen), `shape.rs` (notch
tidak pernah meninggalkan tepi layar, pulau tidak menembus layar, hidden naik dan memudar), `media.rs`
(`Settle`), `timer.rs`, `clipboard.rs`, `lyrics.rs`, `sysmon.rs`.
