# Animasi

Kurva dan nilai animasi tiap permukaan, jam frame, dan batas laju frame. Kurva bersama ada di `src/motion.rs`.

## Kurva

`ease` = cubic-bezier(0.25, 0.1, 0.25, 1); `ease-out` = (0, 0, 0.58, 1); `ease-in-out` = (0.42, 0, 0.58, 1);
out-expo ≈ (0.16, 1, 0.3, 1); pegas = osilator teredam (response, damping).

## Per permukaan

| Permukaan | Nilai | Jalur |
|---|---|---|
| Panel & menu Classic, buka | pudar `ease` 180 ms; skala 0.96 → 1 pegas (0.30, 0.78), selesai 520 ms | Composition (DWM, refresh rate layar) |
| Panel & menu Classic, tutup | 150 ms; opasitas (1−u)²; skala 0.96 + 0.04 × opasitas | Composition |
| Panel & menu Clear/Frosted, buka | pudar `ease-out` 80 ms; skala 0.98 → 1 out-expo 300 ms | Composition |
| Panel & menu Clear/Frosted, tutup | 120 ms; opasitas 1 − ease-out; skala → 0.98 `ease` | Composition |
| Pusat Kontrol Clear/Frosted, buka | wadah pudar 100 ms; tiap ubin naik 8 pt + pudar masuk berurutan (atas ke bawah, kiri ke kanan; langkah 28 ms, menyusut agar total ≤ 240 ms, 220 ms per ubin; `widgets::stagger_plan`). Classic per baris | Composition + CPU (jam frame, berhenti saat selesai) |
| Pusat Kontrol Clear/Frosted, tutup | 220 ms; opasitas 1 − ease; skala 1 − 0.12 × ease-in-out | Composition |
| Menu: item dipilih | kedip 50 ms mati / 50 ms nyala, lalu pudar 160 ms | Composition |
| Submenu | pudar + geser 5 px 120–160 ms | Composition |
| Bar sembunyi otomatis | tampil/sembunyi langsung, tampil ±120 ms setelah kursor di tepi, sembunyi ±400 ms setelah keluar | — |
| Pill / notch, HUD, banner | pegas bentuk (`state::motion`, lihat [modul/pill.md](modul/pill.md)) | CPU + jam frame |
| Pusat Notifikasi (isi) | masuk bertahap per baris, total ≤ 240 ms (`anim::stagger_step`) | CPU + jam frame |
| Settings (halaman, sakelar, gulir, pulse) | waktu nyata | CPU + jam frame |
| Equalizer pill | timer 33 ms (±30 fps): visual data, bukan transisi | timer |

Animasi Windows mati ("Animation effects"): panel muncul tanpa animasi, Settings langsung ke tujuan, pegas pill
memakai (0,2; 1,0), equalizer diam.

## Jam frame (`src/frame.rs`)

Satu thread menunggu `IDXGIOutput::WaitForVBlank` di monitor jendela pertama yang beranimasi (cadangan `DwmFlush`,
lalu 16 ms), mengirim satu pesan per jendela per vblank (tidak menumpuk), dan tidur di `Condvar` saat tidak ada
animasi. Kemajuan berbasis waktu nyata (`Instant`), jadi dua monitor dengan refresh berbeda tetap bergerak benar.

## Batas laju frame

Tiap pelanggan membawa batasnya sendiri (`start`, `start_at`, `start_uncapped`); jam frame melewati vblank per
pelanggan (`vblanks_per_frame` = bulat terdekat dari `1000 / (periode × batas)`, minimal 1).

| Pelanggan | Batas | 60 Hz | 144 Hz | 165 Hz | 180 Hz |
|---|---|---|---|---|---|
| Pill (`PILL_FPS`) | 90 | 60 | 72 | 82,5 | 90 |
| Panel, bar, alert (`MAX_FPS`) | 60 | 60 | 72 | 55 | 60 |
| Settings (`start_uncapped`) | tanpa batas | 60 | 144 | 165 | 180 |
| Composition (buka/tutup panel) | refresh layar | 60 | 144 | 165 | 180 |

Biaya: batas lebih tinggi hanya dibayar selama animasi berjalan; saat diam jam frame tidak berdetak.
