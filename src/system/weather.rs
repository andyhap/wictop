//! Data cuaca dari Open-Meteo (tanpa izin lokasi, tanpa kunci API).
//! Hanya berjalan saat `[items] weather = true`; hasil disimpan di cache memori.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::http;
use crate::config::{Rgb, TempUnit, Weather as WeatherCfg};

#[derive(Clone, Debug, PartialEq)]
pub struct HourForecast {
    pub label: String,
    pub code: u8,
    pub rain_pct: u8,
    pub temp_c: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WeatherData {
    pub city: String,
    pub temp_c: f32,
    pub high_c: f32,
    pub low_c: f32,
    pub code: u8,
    pub hourly: Vec<HourForecast>,
}

impl WeatherData {
    pub fn display_temp(&self, unit: TempUnit) -> i32 {
        convert_temp(self.temp_c, unit).round() as i32
    }

    pub fn display_high(&self, unit: TempUnit) -> i32 {
        convert_temp(self.high_c, unit).round() as i32
    }

    pub fn display_low(&self, unit: TempUnit) -> i32 {
        convert_temp(self.low_c, unit).round() as i32
    }

    pub fn storm_warning(&self) -> Option<&'static str> {
        if self.code >= 95 {
            Some("Thunderstorm warning in effect")
        } else {
            None
        }
    }
}

pub fn convert_temp(c: f32, unit: TempUnit) -> f32 {
    match unit {
        TempUnit::C => c,
        TempUnit::F => c * 9.0 / 5.0 + 32.0,
    }
}

/// Informasi tampilan untuk kode WMO Open-Meteo (semua glyph terverifikasi di Segoe Fluent Icons).
pub fn wmo_info(code: u8) -> (&'static str, &'static str, Rgb) {
    match code {
        0 => ("Clear", "\u{E706}", Rgb(255, 200, 60)),
        1..=2 => ("Partly Cloudy", "\u{E753}", Rgb(250, 210, 95)),
        3 => ("Cloudy", "\u{E753}", Rgb(175, 185, 200)),
        45 | 48 => ("Fog", "\u{E753}", Rgb(165, 175, 190)),
        51..=57 => ("Drizzle", "\u{EB42}", Rgb(105, 180, 255)),
        61..=67 | 80..=82 => ("Rain", "\u{EB42}", Rgb(70, 155, 255)),
        71..=77 | 85..=86 => ("Snow", "\u{E9CA}", Rgb(210, 235, 255)),
        95..=99 => ("Thunderstorm", "\u{E945}", Rgb(255, 170, 50)),
        _ => ("Fair", "\u{E753}", Rgb(180, 190, 205)),
    }
}

static CACHED: Mutex<Option<WeatherData>> = Mutex::new(None);

/// Naik tiap lokasi diganti: hasil unduhan lokasi lama yang datang terlambat dibuang.
static GENERATION: AtomicU64 = AtomicU64::new(0);

pub fn cached() -> Option<WeatherData> {
    CACHED.lock().ok().and_then(|g| g.clone())
}

/// Kosongkan cache (lokasi berganti) dan batalkan unduhan yang sedang berjalan.
pub fn clear() {
    GENERATION.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut g) = CACHED.lock() {
        *g = None;
    }
}

/// Ambil data cuaca terbaru di thread sekali pakai, simpan di cache, lalu kirim `msg` ke `notify`.
pub fn fetch_async(cfg: WeatherCfg, notify: HWND, msg: u32) {
    let target = notify.0 as usize;
    let generation = GENERATION.load(Ordering::SeqCst);
    let _ = std::thread::Builder::new()
        .name("wictop-weather".into())
        .spawn(move || {
            let path = format!(
                "/v1/forecast?latitude={:.4}&longitude={:.4}&current=temperature_2m,weather_code&hourly=temperature_2m,precipitation_probability,weather_code&daily=temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days=2",
                cfg.lat, cfg.lon
            );
            if let Some(body) = http::https_get("api.open-meteo.com", &path) {
                if let Some(data) = parse_open_meteo(&body, &cfg.city) {
                    if let Ok(mut g) = CACHED.lock() {
                        // Lokasi sudah berganti selama unduhan: jangan menimpa cache baru.
                        if GENERATION.load(Ordering::SeqCst) != generation {
                            return;
                        }
                        *g = Some(data);
                    }
                    // SAFETY: HWND valid untuk PostMessageW.
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(target as *mut core::ffi::c_void)),
                            msg,
                            WPARAM(1),
                            LPARAM(0),
                        );
                    }
                }
            }
        });
}

/// Parser JSON minimalis untuk respons Open-Meteo (tanpa dependensi serde_json).
pub fn parse_open_meteo(json: &str, city: &str) -> Option<WeatherData> {
    let current = find_object(json, "\"current\"")?;
    let temp_c = find_number(current, "\"temperature_2m\"")?;
    let code = find_number(current, "\"weather_code\"")
        .unwrap_or(0.0)
        .round() as u8;
    let cur_time = find_string(current, "\"time\"").unwrap_or_default();

    let daily = find_object(json, "\"daily\"");
    let high_c = daily
        .and_then(|d| find_num_array(d, "\"temperature_2m_max\""))
        .and_then(|v| v.first().copied())
        .unwrap_or(temp_c);
    let low_c = daily
        .and_then(|d| find_num_array(d, "\"temperature_2m_min\""))
        .and_then(|v| v.first().copied())
        .unwrap_or(temp_c);

    let mut hourly = Vec::new();
    if let Some(h) = find_object(json, "\"hourly\"") {
        let times = find_str_array(h, "\"time\"").unwrap_or_default();
        let temps = find_num_array(h, "\"temperature_2m\"").unwrap_or_default();
        let rains = find_num_array(h, "\"precipitation_probability\"").unwrap_or_default();
        let codes = find_num_array(h, "\"weather_code\"").unwrap_or_default();

        // Mulai dari jam setelah waktu saat ini (`cur_time`, format "YYYY-MM-DDTHH:MM").
        let cur_prefix = cur_time.get(..13).unwrap_or("");
        let start = times
            .iter()
            .position(|t| t.get(..13).unwrap_or("") >= cur_prefix)
            .map(|i| i + 1)
            .unwrap_or(0);

        for (i, time_str) in times.iter().enumerate().skip(start) {
            if hourly.len() >= 5 {
                break;
            }
            let Some(&t) = temps.get(i) else { break };
            let label = time_str
                .split('T')
                .nth(1)
                .and_then(|hm| hm.get(..5))
                .unwrap_or("--:--")
                .to_string();
            let rain_pct = rains
                .get(i)
                .copied()
                .unwrap_or(0.0)
                .clamp(0.0, 100.0)
                .round() as u8;
            let hcode = codes.get(i).copied().unwrap_or(f32::from(code)).round() as u8;
            hourly.push(HourForecast {
                label,
                code: hcode,
                rain_pct,
                temp_c: t,
            });
        }
    }

    Some(WeatherData {
        city: city.to_string(),
        temp_c,
        high_c,
        low_c,
        code,
        hourly,
    })
}

fn find_object<'a>(s: &'a str, key: &str) -> Option<&'a str> {
    let mut rest = s;
    while let Some(pos) = rest.find(key) {
        let after = rest[pos + key.len()..].trim_start();
        if let Some(after_colon) = after.strip_prefix(':') {
            let trimmed = after_colon.trim_start();
            if trimmed.starts_with('{') {
                return extract_balanced(trimmed, b'{', b'}');
            }
        }
        rest = &rest[pos + key.len()..];
    }
    None
}

fn extract_balanced(s: &str, open: u8, close: u8) -> Option<&str> {
    let bytes = s.as_bytes();
    if bytes.first() != Some(&open) {
        return None;
    }
    let mut depth = 0usize;
    let mut in_str = false;
    let mut escape = false;
    for (i, &b) in bytes.iter().enumerate() {
        if in_str {
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        if b == b'"' {
            in_str = true;
        } else if b == open {
            depth += 1;
        } else if b == close {
            depth -= 1;
            if depth == 0 {
                return Some(&s[..=i]);
            }
        }
    }
    None
}

fn find_number(s: &str, key: &str) -> Option<f32> {
    let pos = s.find(key)?;
    let after = s[pos + key.len()..]
        .trim_start()
        .strip_prefix(':')?
        .trim_start();
    let end = after
        .find(|c: char| !matches!(c, '0'..='9' | '-' | '+' | '.' | 'e' | 'E'))
        .unwrap_or(after.len());
    after[..end].parse::<f32>().ok()
}

fn find_string<'a>(s: &'a str, key: &str) -> Option<&'a str> {
    let pos = s.find(key)?;
    let after = s[pos + key.len()..]
        .trim_start()
        .strip_prefix(':')?
        .trim_start();
    let inner = after.strip_prefix('"')?;
    let end = inner.find('"')?;
    Some(&inner[..end])
}

fn find_num_array(s: &str, key: &str) -> Option<Vec<f32>> {
    let pos = s.find(key)?;
    let after = s[pos + key.len()..]
        .trim_start()
        .strip_prefix(':')?
        .trim_start();
    let arr = extract_balanced(after, b'[', b']')?;
    let inner = &arr[1..arr.len() - 1];
    Some(
        inner
            .split(',')
            .filter_map(|p| p.trim().parse::<f32>().ok())
            .collect(),
    )
}

fn find_str_array(s: &str, key: &str) -> Option<Vec<String>> {
    let pos = s.find(key)?;
    let after = s[pos + key.len()..]
        .trim_start()
        .strip_prefix(':')?
        .trim_start();
    let arr = extract_balanced(after, b'[', b']')?;
    let inner = &arr[1..arr.len() - 1];
    Some(
        inner
            .split(',')
            .filter_map(|p| {
                let t = p.trim();
                t.strip_prefix('"')
                    .and_then(|x| x.strip_suffix('"'))
                    .map(str::to_string)
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_open_meteo_payload_and_units() {
        let sample = r#"{
            "current":{"time":"2026-12-19T14:15","temperature_2m":31.4,"weather_code":2},
            "hourly":{
                "time":["2026-12-19T13:00","2026-12-19T14:00","2026-12-19T15:00","2026-12-19T16:00","2026-12-19T17:00","2026-12-19T18:00","2026-12-19T19:00"],
                "temperature_2m":[30.0,31.0,32.0,31.5,30.2,29.1,28.0],
                "precipitation_probability":[10,20,45,60,30,15,5],
                "weather_code":[1,2,61,95,3,2,0]
            },
            "daily":{"temperature_2m_max":[33.2,32.0],"temperature_2m_min":[25.1,24.8]}
        }"#;
        let data = parse_open_meteo(sample, "Jakarta").expect("valid payload");
        assert_eq!(data.city, "Jakarta");
        assert_eq!(data.display_temp(TempUnit::C), 31);
        assert_eq!(data.display_temp(TempUnit::F), 89);
        assert_eq!(data.display_high(TempUnit::C), 33);
        assert_eq!(data.display_low(TempUnit::C), 25);
        assert_eq!(data.hourly.len(), 5);
        assert_eq!(data.hourly[0].label, "15:00");
        assert_eq!(data.hourly[0].rain_pct, 45);
        assert_eq!(data.hourly[1].code, 95);
        assert!(data.storm_warning().is_none());
    }
}
