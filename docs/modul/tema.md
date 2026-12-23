# Tema, kaca, dan wallpaper (`src/theme.rs`, `src/backdrop.rs`, `src/wallpaper.rs`, `src/menu/liquid.rs`, `src/menu/host.rs`)

**Tujuan.** Warna bar dan menu serta bahan kaca, mengikuti mode terang/gelap Windows.

## Tema (`theme.rs`)

`theme::read` membaca keadaan Windows (registry + SPI; dipanggil saat `WM_SETTINGCHANGE`): gelap/terang,
transparansi, kontras tinggi, aksen, penghemat energi. Sisanya murni: `bar_look` → `BarLook { material, dark,
fill, text, border, highlight, capsule }`; `menu_look`; `panel_look` → `PanelLook`. Warna bawaan: bar gelap
#141414 25% + selubung tipis, bar terang #F4F4F4 33% + selubung, teks putih 92% / hitam 85%. `transparency`
menggeser keburaman; `reduce_transparency` membuat lapisan minimal 97%. Bila transparansi Windows mati atau
penghemat energi aktif → warna polos; kontras tinggi → warna sistem. `color`/`opacity` tetap menggantikan
warna otomatis.

## Tiga gaya (`[appearance] look`)

| Gaya | `GlassMaterial` | Bahan popup (`menu/liquid.rs::Recipe`) | Bar |
|---|---|---|---|
| `sequoia` | `Classic` | host backdrop DWM polos (tanpa resep tambahan), tepi ganda tipis, radius kecil | acrylic (`backdrop = auto`) |
| `tahoe` | `Liquid` | host backdrop + saturasi 1,65, tanpa blur tambahan (kaca bening); bevel, kilau atas, benang dispersi di tepi; radius besar | tanpa latar; item terbuka = kapsul kaca |
| `golden_gate` | `Frosted` | host backdrop + blur gaussian tambahan (deviasi 18) + saturasi 1,05; tint pekat/terang, bevel dan kilau lebih halus, tanpa dispersi warna; radius sedikit di bawah Tahoe | tanpa latar |

Nilai dibaca dari `liquid::Recipe::of`. Semua dikerjakan DWM/D2D di GPU tanpa tangkapan layar dan tanpa
loop render. **Yang tidak ada**: refraksi/pembiasan latar yang sebenarnya (lensa tepi tidak mungkin tanpa
tangkapan layar; prototipe ditolak Windows); tepi dan kilau adalah
tiruan visual. Bila driver menolak rantai efek, `host.rs` jatuh ke host backdrop polos.

## Latar bar (`backdrop.rs`)

Acrylic (accent policy + lapisan warna) atau Mica DWM; `backdrop = "auto"` memilih acrylic untuk Sequoia dan
tanpa latar untuk Tahoe/Golden Gate (`Appearance::effective_backdrop`).

## Wallpaper (`wallpaper.rs`)

Luminans wallpaper di bawah bar, hanya untuk warna teks pada `backdrop = "none"`. Diukur saat start dan saat
Windows mengumumkan wallpaper baru (`WM_SETTINGCHANGE` `SPI_SETDESKWALLPAPER`) di thread sekali pakai; bukan
dicek berkala, sehingga slideshow wallpaper bisa terlewat sampai pengumuman berikutnya.

## Tes

`theme.rs` (resep warna per keadaan), `liquid.rs`, pratinjau `bar/panels/preview.rs` (`render_theme_*`;
perhatikan bahwa render WIC tidak punya blur/saturasi backdrop DWM, jadi pratinjau hanya menyerupai).
