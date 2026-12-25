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

## Aksen dan teks di atasnya

`[menu] highlight` menentukan aksen panel (`PanelLook.accent`: toggle, slider, ikon aktif) dan sorotan menu:
`"blue"` = `theme::BLUE_ACCENT` (10,133,255; menu: biru per mode), `"accent"` = warna aksen Windows
(`Theme.accent`, registri DWM `AccentColor`), `"#RRGGBB"` = warna sendiri. Dapat diubah di Settings
(Appearance > Accent Color; [settings.md](settings.md#warna-aksen-halaman-appearance-grup-accent)).

Warna teks/ikon di atas aksen (`PanelLook.accent_text`, `MenuLook.highlight_text`): **putih** untuk Blue dan
Custom (tidak berubah), dan untuk **Windows Accent** dipilih otomatis oleh `theme::text_on`: putih bila kontras
WCAG putih terhadap aksen >= 3.5:1 (`MIN_WHITE_CONTRAST`, ~luminans relatif <= 0.25), selain itu hitam. Condong
ke putih karena itu tampilan sekarang (aksen Windows klasik (0,120,215) = putih 4.5:1); abu (128,128,128) putih,
(150,150,150) hitam, emas (255,185,0) hitam. Sorotan menu dengan aksen Windows menilai warna efektif: aksen
dicampur ke warna kaca menu dengan opasitas sorotan (mode gelap 0.72). Kenop toggle panel yang aktif memakai
`accent_text` (putih bila Blue/Custom). Batas: kaca Tahoe/Golden Gate menggambar simbol aktif berwarna aksen di
atas lingkaran putih, jadi aksen sangat terang (emas) kontrasnya rendah di sana; tidak diubah.

## Tiga gaya (`[appearance] look`)

| Gaya | `GlassMaterial` | Bahan popup (`menu/liquid.rs::Recipe`) | Bar |
|---|---|---|---|
| `sequoia` | `Classic` | host backdrop DWM polos (tanpa resep tambahan), tepi ganda tipis, radius kecil | acrylic (`backdrop = auto`) |
| `tahoe` | `Liquid` | host backdrop + saturasi 1,65, tanpa blur tambahan (kaca bening); satu tepi spekular tipis (sama dengan panel; lapisan bevel/dispersi dihapus atas permintaan pemilik agar menu tidak terlalu berkilau dan lebih ringan); radius besar | tanpa latar; item terbuka = kapsul kaca |
| `golden_gate` | `Frosted` | host backdrop + blur gaussian tambahan (deviasi 18) + saturasi 1,05; tint pekat/terang, tepi spekular lebih lembut (0,55); radius sedikit di bawah Tahoe | tanpa latar |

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

`theme.rs` (resep warna per keadaan, tabel teks di atas aksen gelap/terang/tengah, `accent_text` per mode),
`liquid.rs`, pratinjau `bar/panels/preview.rs` (`render_theme_*`, `render_accent_choices`;
perhatikan bahwa render WIC tidak punya blur/saturasi backdrop DWM, jadi pratinjau hanya menyerupai).

## Teks sekunder panel (kontras)

`theme::secondary_alpha` menentukan opasitas teks sekunder `PanelLook.secondary`: gelap 0.62, terang 0.60, terang
Liquid 0.62 (sebelumnya 0.48/0.45/0.58). Perkiraan kontras WCAG terhadap kaca (tint 0.80) di atas latar blur gelap /
sedang / terang: gelap 6.8 / 5.4 / 4.1:1, terang 4.8 / 5.2 / 5.6:1 (sebelumnya gelap 4.7 / 3.9 / 3.1, terang
3.0 / 3.2 / 3.3). Lantai ukuran font sekunder di widget panel: `widgets::MIN_SECONDARY_PT` = 11.5 pt (subtitle, kepala
bagian, keterangan ubin Pusat Kontrol, tombol); tes menjaga keduanya. Panel AI Usage tetap memakai `soft_text` (teks
utama 74%) untuk label karena lebih kuat daripada sekunder baru.

## Radius kanonik

Radius kartu panel diminta oleh spec (`PanelSpec.radius`), lalu dijepit ke minimum gaya lewat
`menu::panel::effective_radius(requested, min_radius(look))` (dipakai `Session::new`, `emit`, `apply_spec`
dan render pratinjau). Jadi radius efektif = `max(radius spec, minimum gaya)`.

| Permukaan | Radius spec | Sequoia (min 0) | Tahoe (min 20) | Golden Gate (min 14) |
|---|---|---|---|---|
| Panel dasar (Baterai, Suara, Cuaca, Wi-Fi, Bluetooth, AI Usage, dll.) | 12 | 12 | 20 | 14 |
| Pusat Notifikasi | 16 | 16 | 20 | 16 |
| Pusat Kontrol | 18 | 18 | 20 | 18 |
| Dropdown/menu | per gaya (`menu::draw`) | - | - | - |
| Settings / About | kartu 10, kontrol 7 | sama di semua gaya | | |

Panel Suara semula 10 dan kini 12 agar sama dengan panel sejenis. Hover 6 vs 7 sengaja dibiarkan (paket B).
Tes: `effective_radius_never_below_style_minimum` (panel.rs) dan cek radius Suara = 12 (panels.rs). Tidak ada
daftar tunggal semua spec panel, jadi tidak ada tes yang menyapu seluruhnya; kepatuhan dijaga karena semua
jalur buka/ubah panel lewat `Session`.

## Reduce Motion

`motion::reduced()` adalah satu-satunya pembaca `SPI_GETCLIENTAREAANIMATION`. Hasilnya di-cache paling lama
1 detik (tanpa timer/polling; dibaca saat ada yang bertanya), jadi tidak ada panggilan API per frame.

## Token desain (`src/tokens.rs`)

Modul tingkat atas yang murni (tanpa Win32) berisi nilai desain bersama. Dipilih di luar `menu/` karena
dipakai juga oleh Settings, About, dan panel bar. Opasitas teks tetap di `theme.rs` (`secondary_alpha`,
`PanelLook`), token tidak menggandakannya.

| Token | Nilai | Dipakai |
|---|---|---|
| `CTRL_R` | 7 | kontrol Settings/About, tombol/kolom dialog di panel |
| `CARD_R` | 10 | kartu Settings/About |
| `PANEL_R` | 12 | spec panel dasar (Baterai, Suara, Cuaca, Wi-Fi, Bluetooth, AI) |
| `PANEL_LG_R` | 16 | Pusat Notifikasi |
| `PANEL_XL_R` | 18 | Pusat Kontrol |
| `HOVER_R` | 6 | sorotan baris panel (`widgets::HOVER_RADIUS`); sengaja tidak disamakan dengan `CTRL_R` |
| `DANGER` / `WARN` | (255,69,58) / (255,159,10) | meter, tombol bahaya alert, indikator Settings |
| `MIN_SECONDARY_PT` | 11.5 | lantai font sekunder |
| `body/title/secondary/caption/emphasis/heading/heading_large/stat(base)` | lihat kode | skala font panel dari ukuran dasar menu |

Helper gambar `rect`, `rounded`, `rounded_clamped` ada di `src/ui_util.rs`. `rounded` memakai radius apa
adanya (Settings, About, alert); `rounded_clamped` menjepit radius ke setengah sisi terpendek (bar, menu,
panel, pill, liquid). Dua varian itu berbeda semantik dan sengaja tidak digabung.

### Nonaktif dan ikon bar

- `tokens::DISABLED_ALPHA` (0,35) dan `tokens::disabled(ink)` adalah satu kebijakan teks/ikon nonaktif.
  `PanelLook.disabled` (panel) dan `MenuLook.disabled` (dropdown) berasal darinya; kontras tinggi memakai
  GrayText penuh. Nonaktif berarti tanpa hover/tekan/hit. Dipakai: item menu, tombol OK panel (memudar ke
  `disabled`), ikon kanan slider, dan baris "Reset Logo" di Settings saat belum ada logo kustom
  (`Control::Choice.enabled`).
- `tokens::ICON_STROKE` (1,5) adalah tebal garis ikon vektor bar (Control Center, AI, Wi-Fi). Garis tepi
  baterai (1,0, redup) dan tepi sorotan item (0,8) berbeda peran dan tidak memakainya.

### Panel dan About saat tema/gaya berubah

Look, skala, dan font panel/About ditetapkan saat dibuka. Karena itu bar menutupnya (tidak membangun ulang):
`reload()` menutup panel dan About bila `panel_style_changed` (gaya, tema, latar, transparansi, atau menu
berubah); perubahan tema/warna sistem menutup panel kecuali Pusat Kontrol (yang menyegarkan diri) dan About;
DPI/layar sudah menutup panel sebelumnya.
