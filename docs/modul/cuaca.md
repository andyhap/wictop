# Cuaca (`src/system/weather.rs`, `src/system/geocode.rs`, `WeatherPanel` di `bar/panels.rs`)

**Tujuan.** Ikon + suhu di bar dan panel Cuaca (suhu besar, H/L, 5 kolom per jam), tanpa izin lokasi
Windows dan tanpa kunci API. Aktif hanya bila `[items] weather = true`.

## Data

- **Ambil data** (`weather::fetch_async`): satu thread pendek per pengambilan, `GET api.open-meteo.com
  /v1/forecast?latitude=..&longitude=..&current=temperature_2m,weather_code&hourly=temperature_2m,
  precipitation_probability,weather_code&daily=temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days=2`
  lewat `system/http.rs` (WinHTTP). **Yang dikirim ke jaringan hanya koordinat** `[weather] lat/lon`.
  Diulang tiap 15 menit (`TIMER_WEATHER`) dan saat lokasi diganti. Hasil di cache memori (`cached()`); selesai →
  `WM_WEATHER`.
- **GENERATION**: penghitung naik tiap `weather::clear()`; hasil unduhan yang selesai setelah lokasi berganti
  dibuang supaya tidak menimpa cache baru.
- **Pencarian kota** (`geocode`): `GET /v1/search?name=<teks>&count=..&language=en&format=json` (Open-Meteo
  geocoding). Berjalan **hanya saat pengguna menekan Enter** di kolom "Search city"; yang dikirim hanya teks
  yang diketik; query tidak pernah dicatat. Pengurai JSON minimal sendiri (`parse_geocoding`).
  `search_async` + `take_result(seq)` mengembalikan `Outcome`; selesai → `WM_GEOCODE` (wparam = nomor pencarian).

## Lokasi tersimpan

Klik nama kota (ikon pin) → mode lokasi: kolom "Search city", daftar Results atau "Saved Locations"
(maks 5 terakhir, `recent`). Memilih hasil menulis `city`, `lat`, `lon`, `recent` ke `[weather]` (atomik),
lalu `WM_WEATHER_SAVED`: bar hanya menyalin bagian `weather`, memanggil `weather::clear()`, mengambil ulang,
dan menyegarkan tampilan, tanpa menutup panel. `recent` berformat `"Nama|lat|lon"`; entri rusak diabaikan
(`parse_recent`); `push_recent` mengatur urutan dan batas. Esc/‹ kembali ke cuaca.

Id elemen panel: `ID_WEATHER_LOC`=2, `ID_LOC_BACK`=3, `ID_LOC_FIELD`=20, `ID_LOC_RESULT_BASE`=100,
`ID_LOC_RECENT_BASE`=200. Settings menyediakan `unit` dan `colored_icons`; lokasi hanya dari panel.

## Invarian

- Tidak ada polling selain timer 15 menit saat fitur aktif.
- Teks pencarian tidak dicatat; tes tidak menulis ke config sungguhan (penyimpanan panel no-op di tes).
- Ikon dari kode cuaca WMO (`wmo_info`); peringatan badai (`storm_warning`) dari data.

## Tes

`weather.rs` (konversi suhu, parse Open-Meteo), `geocode.rs` (parse geocoding, recent, escape TOML).
Panel diuji lewat spec murni dan pratinjau offscreen. Jaringan nyata **belum diuji langsung** di sesi ini.
