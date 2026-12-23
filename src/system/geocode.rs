//! Pencarian kota lewat geocoding Open-Meteo (tanpa kunci API, tanpa izin lokasi Windows).
//! Jaringan hanya dipakai saat pengguna menekan Enter di kolom pencarian lokasi; yang dikirim
//! hanyalah teks kota yang diketik. Query tidak pernah dicatat ke log.

use std::sync::Mutex;

use super::http;
use super::Notify;

/// Banyaknya lokasi tersimpan (terbaru lebih dulu).
pub const MAX_RECENT: usize = 5;
/// Banyaknya hasil pencarian yang diminta.
pub const MAX_RESULTS: usize = 6;

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub name: String,
    /// Provinsi/wilayah bagian (boleh kosong).
    pub admin: String,
    pub country: String,
    pub lat: f64,
    pub lon: f64,
}

impl Place {
    /// "Nama, Wilayah" (atau "Nama, Negara" bila wilayah kosong atau sama dengan nama).
    pub fn label(&self) -> String {
        let extra = if !self.admin.is_empty() && self.admin != self.name {
            &self.admin
        } else {
            &self.country
        };
        if extra.is_empty() {
            self.name.clone()
        } else {
            format!("{}, {extra}", self.name)
        }
    }

    /// Dua lokasi dianggap sama bila namanya sama (tanpa membedakan huruf) dan koordinatnya
    /// berdekatan (< 0.05 derajat).
    pub fn same_as(&self, other: &Place) -> bool {
        self.name.to_lowercase() == other.name.to_lowercase()
            && (self.lat - other.lat).abs() < 0.05
            && (self.lon - other.lon).abs() < 0.05
    }

    /// Bentuk tersimpan di `[weather] recent`: "Nama|lat|lon" (4 desimal).
    pub fn to_recent(&self) -> String {
        format!(
            "{}|{:.4}|{:.4}",
            self.name.replace('|', " "),
            self.lat,
            self.lon
        )
    }
}

fn valid_coords(lat: f64, lon: f64) -> bool {
    lat.is_finite()
        && lon.is_finite()
        && (-90.0..=90.0).contains(&lat)
        && (-180.0..=180.0).contains(&lon)
}

/// Baca daftar `recent` dari config: entri rusak dilewati, duplikat dibuang, maksimal 5.
pub fn parse_recent(list: &[String]) -> Vec<Place> {
    let mut out: Vec<Place> = Vec::new();
    for entry in list {
        let mut parts = entry.rsplitn(3, '|');
        let (Some(lon), Some(lat), Some(name)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let (Ok(lat), Ok(lon)) = (lat.trim().parse::<f64>(), lon.trim().parse::<f64>()) else {
            continue;
        };
        let name = name.trim();
        if name.is_empty() || !valid_coords(lat, lon) {
            continue;
        }
        let p = Place {
            name: name.to_string(),
            admin: String::new(),
            country: String::new(),
            lat,
            lon,
        };
        if out.iter().any(|q| q.same_as(&p)) {
            continue;
        }
        out.push(p);
        if out.len() == MAX_RECENT {
            break;
        }
    }
    out
}

/// Daftar baru setelah `place` dipakai: di depan, tanpa duplikat, maksimal 5.
pub fn push_recent(list: &[Place], place: &Place) -> Vec<Place> {
    let mut out = vec![Place {
        admin: String::new(),
        country: String::new(),
        ..place.clone()
    }];
    out.extend(list.iter().filter(|p| !p.same_as(place)).cloned());
    out.truncate(MAX_RECENT);
    out
}

/// Nilai TOML (array string) untuk `[weather] recent`.
pub fn recent_toml(list: &[Place]) -> String {
    let items: Vec<String> = list
        .iter()
        .map(|p| format!("\"{}\"", toml_escape(&p.to_recent())))
        .collect();
    format!("[{}]", items.join(", "))
}

/// Nilai TOML string untuk `[weather] city`.
pub fn city_toml(name: &str) -> String {
    format!("\"{}\"", toml_escape(name))
}

fn toml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

// ---- Parser JSON minimalis (tanpa serde_json) ----

enum Val {
    Str(String),
    Num(f64),
    Other,
}

struct Cur<'a> {
    b: &'a [u8],
    s: &'a str,
    i: usize,
}

impl<'a> Cur<'a> {
    fn new(s: &'a str) -> Self {
        Self {
            b: s.as_bytes(),
            s,
            i: 0,
        }
    }

    fn ws(&mut self) {
        while self.i < self.b.len() && self.b[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }

    fn eat(&mut self, c: u8) -> bool {
        self.ws();
        if self.b.get(self.i) == Some(&c) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.ws();
        self.b.get(self.i).copied()
    }

    /// String JSON (kursor di tanda kutip pembuka) dengan escape \n \" \\ \/ \uXXXX (+ surrogate).
    fn string(&mut self) -> Option<String> {
        if !self.eat(b'"') {
            return None;
        }
        let mut out = String::new();
        loop {
            let rest = self.s.get(self.i..)?;
            let c = rest.chars().next()?;
            self.i += c.len_utf8();
            match c {
                '"' => return Some(out),
                '\\' => {
                    let e = self.s.get(self.i..)?.chars().next()?;
                    self.i += e.len_utf8();
                    match e {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        '/' => out.push('/'),
                        'n' | 'r' | 't' => out.push(' '),
                        'b' | 'f' => {}
                        'u' => {
                            let hi = self.hex4()?;
                            if (0xD800..0xDC00).contains(&hi) {
                                // Pasangan surrogate: harus disusul \uDC00..DFFF.
                                if self.s.get(self.i..self.i + 2) == Some("\\u") {
                                    self.i += 2;
                                    let lo = self.hex4()?;
                                    if (0xDC00..0xE000).contains(&lo) {
                                        let cp = 0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00);
                                        out.push(char::from_u32(cp).unwrap_or('\u{FFFD}'));
                                    } else {
                                        out.push('\u{FFFD}');
                                    }
                                } else {
                                    out.push('\u{FFFD}');
                                }
                            } else {
                                out.push(char::from_u32(hi).unwrap_or('\u{FFFD}'));
                            }
                        }
                        _ => return None,
                    }
                }
                c => out.push(c),
            }
        }
    }

    fn hex4(&mut self) -> Option<u32> {
        let h = self.s.get(self.i..self.i + 4)?;
        let v = u32::from_str_radix(h, 16).ok()?;
        self.i += 4;
        Some(v)
    }

    /// Lewati satu nilai (objek/array bersarang, string, angka, literal).
    fn value(&mut self) -> Option<Val> {
        match self.peek()? {
            b'"' => self.string().map(Val::Str),
            b'{' | b'[' => {
                self.skip_balanced()?;
                Some(Val::Other)
            }
            _ => {
                let start = self.i;
                while self.i < self.b.len()
                    && !matches!(self.b[self.i], b',' | b'}' | b']')
                    && !self.b[self.i].is_ascii_whitespace()
                {
                    self.i += 1;
                }
                let tok = &self.s[start..self.i];
                Some(tok.parse::<f64>().map_or(Val::Other, Val::Num))
            }
        }
    }

    /// Lewati {..} atau [..] lengkap, sadar string.
    fn skip_balanced(&mut self) -> Option<()> {
        let mut depth = 0i32;
        loop {
            match self.peek()? {
                b'"' => {
                    self.string()?;
                    continue;
                }
                b'{' | b'[' => depth += 1,
                b'}' | b']' => depth -= 1,
                _ => {}
            }
            self.i += 1;
            if depth == 0 {
                return Some(());
            }
        }
    }

    /// Objek datar -> pasangan kunci/nilai.
    fn object(&mut self) -> Option<Vec<(String, Val)>> {
        if !self.eat(b'{') {
            return None;
        }
        let mut out = Vec::new();
        if self.eat(b'}') {
            return Some(out);
        }
        loop {
            let k = self.string()?;
            if !self.eat(b':') {
                return None;
            }
            let v = self.value()?;
            out.push((k, v));
            if self.eat(b',') {
                continue;
            }
            return self.eat(b'}').then_some(out);
        }
    }
}

/// Hasil geocoding: daftar lokasi (kosong bila "results" tidak ada). None = respons tak terbaca.
pub fn parse_geocoding(json: &str) -> Option<Vec<Place>> {
    let mut top = Cur::new(json);
    if !top.eat(b'{') {
        return None;
    }
    let mut places = Vec::new();
    if top.eat(b'}') {
        return Some(places);
    }
    loop {
        let key = top.string()?;
        if !top.eat(b':') {
            return None;
        }
        if key == "results" && top.peek() == Some(b'[') {
            top.i += 1;
            if !top.eat(b']') {
                loop {
                    let fields = top.object()?;
                    if let Some(p) = place_from(&fields) {
                        places.push(p);
                    }
                    if top.eat(b',') {
                        continue;
                    }
                    if !top.eat(b']') {
                        return None;
                    }
                    break;
                }
            }
        } else {
            top.value()?;
        }
        if top.eat(b',') {
            continue;
        }
        return top.eat(b'}').then_some(places);
    }
}

fn place_from(fields: &[(String, Val)]) -> Option<Place> {
    let text = |k: &str| {
        fields.iter().find_map(|(key, v)| match v {
            Val::Str(s) if key == k => Some(s.trim().to_string()),
            _ => None,
        })
    };
    let num = |k: &str| {
        fields.iter().find_map(|(key, v)| match v {
            Val::Num(n) if key == k => Some(*n),
            _ => None,
        })
    };
    let name = text("name").filter(|n| !n.is_empty())?;
    let (lat, lon) = (num("latitude")?, num("longitude")?);
    if !valid_coords(lat, lon) {
        return None;
    }
    Some(Place {
        name,
        admin: text("admin1").unwrap_or_default(),
        country: text("country").unwrap_or_default(),
        lat,
        lon,
    })
}

/// Hasil satu pencarian.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Found(Vec<Place>),
    NoResults,
    /// Jaringan/server tak terjangkau atau respons rusak.
    Failed,
}

static RESULT: Mutex<Option<(u64, Outcome)>> = Mutex::new(None);

/// Ambil hasil pencarian `seq` (hasil basi dari pencarian lama diabaikan).
pub fn take_result(seq: u64) -> Option<Outcome> {
    let mut g = RESULT.lock().ok()?;
    match g.take() {
        Some((s, o)) if s == seq => Some(o),
        other => {
            *g = other.filter(|(s, _)| *s > seq);
            None
        }
    }
}

/// Jalur geocoding untuk `query` (sudah dipangkas).
pub fn search_path(query: &str) -> String {
    format!(
        "/v1/search?name={}&count={MAX_RESULTS}&language=en&format=json",
        http::url_encode(query)
    )
}

/// Cari kota di thread sekali pakai; hasil disimpan di slot lalu `done.post(seq)` dikirim.
pub fn search_async(query: String, seq: u64, done: Notify) {
    let _ = std::thread::Builder::new()
        .name("wictop-geocode".into())
        .spawn(move || {
            let outcome =
                match http::https_get("geocoding-api.open-meteo.com", &search_path(&query))
                    .as_deref()
                    .map(parse_geocoding)
                {
                    Some(Some(p)) if p.is_empty() => Outcome::NoResults,
                    Some(Some(mut p)) => {
                        p.truncate(MAX_RESULTS);
                        Outcome::Found(p)
                    }
                    _ => Outcome::Failed,
                };
            if let Ok(mut g) = RESULT.lock() {
                *g = Some((seq, outcome));
            }
            done.post(seq as usize);
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{"results":[
        {"id":1642911,"name":"Jakarta","latitude":-6.21462,"longitude":106.84513,"elevation":8.0,"feature_code":"PPLC","country_code":"ID","admin1_id":1642911,"timezone":"Asia/Jakarta","population":8540121,"country_id":1643084,"country":"Indonesia","admin1":"Jakarta"},
        {"id":4005539,"name":"Z\u00fcrich","latitude":47.36667,"longitude":8.55,"country":"Switzerland","admin1":"Zurich","postcodes":["8001","8002"]},
        {"id":2,"name":"S\u00e3o Paulo","latitude":-23.5475,"longitude":-46.63611,"country":"Brazil","admin1":"S\u00e3o Paulo"},
        {"id":3,"name":"Tokyo \"Old\" \\ Town","latitude":35.6895,"longitude":139.69171,"country":"Japan"},
        {"id":4,"name":"\ud83d\ude00 Emoji","latitude":1.0,"longitude":2.0,"country":"X"},
        {"id":5,"name":"Nowhere","latitude":123.0,"longitude":2.0}
    ],"generationtime_ms":0.8}"#;

    #[test]
    fn parses_real_shaped_response() {
        let p = parse_geocoding(SAMPLE).expect("valid");
        // Entri dengan latitude di luar rentang dibuang.
        assert_eq!(p.len(), 5);
        assert_eq!(p[0].name, "Jakarta");
        assert_eq!((p[0].lat, p[0].lon), (-6.21462, 106.84513));
        assert_eq!(
            (p[0].admin.as_str(), p[0].country.as_str()),
            ("Jakarta", "Indonesia")
        );
        assert_eq!(
            p[0].label(),
            "Jakarta, Indonesia",
            "admin sama dengan nama -> negara"
        );
        assert_eq!(p[1].name, "Zürich");
        assert_eq!(p[1].label(), "Zürich, Zurich");
        assert_eq!(p[2].name, "São Paulo");
        assert_eq!(p[3].name, "Tokyo \"Old\" \\ Town");
        assert_eq!(p[3].label(), "Tokyo \"Old\" \\ Town, Japan");
        assert_eq!(p[4].name, "😀 Emoji");
    }

    #[test]
    fn empty_and_broken_responses() {
        // Tanpa pencocokan, Open-Meteo mengirim objek tanpa "results".
        assert_eq!(
            parse_geocoding(r#"{"generationtime_ms":0.5}"#),
            Some(Vec::new())
        );
        assert_eq!(parse_geocoding(r#"{"results":[]}"#), Some(Vec::new()));
        assert_eq!(parse_geocoding("{}"), Some(Vec::new()));
        assert!(parse_geocoding("").is_none());
        assert!(parse_geocoding("<html>").is_none());
        assert!(parse_geocoding(r#"{"results":[{"name":"A","latitude":1"#).is_none());
        // Surrogate tunggal tidak membuat panik.
        let p = parse_geocoding(r#"{"results":[{"name":"A\ud800B","latitude":1,"longitude":2}]}"#)
            .unwrap();
        assert_eq!(p[0].name, "A\u{FFFD}B");
    }

    #[test]
    fn query_is_url_encoded_in_the_path() {
        let p = search_path("São Paulo & co");
        assert!(p.starts_with("/v1/search?name=S%C3%A3o%20Paulo%20%26%20co&count=6"));
        assert!(p.ends_with("&language=en&format=json"));
    }

    fn place(name: &str, lat: f64, lon: f64) -> Place {
        Place {
            name: name.into(),
            admin: "A".into(),
            country: "C".into(),
            lat,
            lon,
        }
    }

    #[test]
    fn recent_list_is_newest_first_deduped_and_capped() {
        let mut list: Vec<Place> = Vec::new();
        for (i, n) in ["A", "B", "C", "D", "E", "F"].into_iter().enumerate() {
            list = push_recent(&list, &place(n, i as f64, 10.0));
        }
        let names: Vec<&str> = list.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["F", "E", "D", "C", "B"]);
        // Memakai lagi "C" memindahkannya ke depan tanpa duplikat.
        list = push_recent(&list, &place("c", 2.0, 10.01));
        let names: Vec<&str> = list.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["c", "F", "E", "D", "B"]);
        // Nama sama di tempat lain adalah lokasi berbeda.
        list = push_recent(&list, &place("D", 50.0, 50.0));
        assert_eq!(list.len(), 5);
        assert_eq!(list.iter().filter(|p| p.name == "D").count(), 2);
    }

    #[test]
    fn recent_round_trips_and_ignores_garbage() {
        let list = vec![
            place("Jakarta", -6.2088, 106.8456),
            place("Zürich", 47.3667, 8.55),
        ];
        let toml = recent_toml(&list);
        assert_eq!(
            toml,
            r#"["Jakarta|-6.2088|106.8456", "Zürich|47.3667|8.5500"]"#
        );
        let raw: Vec<String> = list.iter().map(Place::to_recent).collect();
        let back = parse_recent(&raw);
        assert_eq!(back.len(), 2);
        assert_eq!((back[0].name.as_str(), back[0].lat), ("Jakarta", -6.2088));
        let junk: Vec<String> = [
            "",
            "NoCoords",
            "A|x|y",
            "A|91|0",
            "A|0|181",
            "|1|2",
            "Ok|1.5|2.5",
            "ok|1.5001|2.5",
            "Pipe|Name|3|4",
            "X|1|2",
            "Y|2|3",
            "Z|3|4",
            "W|4|5",
        ]
        .map(String::from)
        .to_vec();
        let p = parse_recent(&junk);
        // "ok" duplikat "Ok"; "Pipe|Name" memakai nama "Pipe|Name"; maksimal 5.
        assert_eq!(p.len(), 5);
        assert_eq!(p[0].name, "Ok");
        assert_eq!(p[1].name, "Pipe|Name");
        assert_eq!(p[2].name, "X");
    }

    #[test]
    fn toml_strings_are_escaped() {
        assert_eq!(city_toml("Saint \"X\" \\ Y"), r#""Saint \"X\" \\ Y""#);
        let p = Place {
            name: "A|B".into(),
            ..place("x", 1.0, 2.0)
        };
        assert_eq!(p.to_recent(), "A B|1.0000|2.0000");
        let src = format!(
            "[weather]\ncity = {}\nrecent = {}\n",
            city_toml("Q\"R"),
            recent_toml(&[p])
        );
        let c = crate::config::Config::parse(&src).unwrap();
        assert_eq!(c.weather.city, "Q\"R");
        assert_eq!(c.weather.recent, vec!["A B|1.0000|2.0000".to_string()]);
    }

    #[test]
    fn stale_results_are_ignored() {
        *RESULT.lock().unwrap() = Some((5, Outcome::NoResults));
        assert_eq!(take_result(4), None);
        assert_eq!(take_result(5), Some(Outcome::NoResults));
        assert_eq!(take_result(5), None);
    }
}
