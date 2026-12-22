//! Sapaan "hello" saat wictop pertama kali jalan, sekaligus penutup loading: selama sapaan tampil
//! di notch, bar disembunyikan lalu muncul sekaligus (fade + geser pendek).
//!
//! Huruf digambar sendiri: outline glyph dari font skrip sistem (Segoe Script) lewat DirectWrite,
//! ditelusuri huruf demi huruf dengan garis putus-putus Direct2D (teknik "dash offset"), lalu
//! diisi. Tanpa aset gambar. Semua sumber daya dibuat saat sapaan mulai dan dilepas saat selesai.
//! Logika waktu murni (`Timeline`, `reveal`) diuji tanpa grafik.

use windows::core::{Interface, Result, HSTRING};
use windows::Win32::Graphics::Direct2D::Common::{ID2D1SimplifiedGeometrySink, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1Factory, ID2D1PathGeometry, D2D1_CAP_STYLE_ROUND,
    D2D1_DASH_STYLE_CUSTOM, D2D1_LINE_JOIN_ROUND, D2D1_STROKE_STYLE_PROPERTIES,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_METRICS,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_GLYPH_METRICS,
};
use windows_numerics::Matrix3x2;

use crate::config::Rgb;
use crate::render::{color, font_family};

/// Font skrip sistem; kalau tidak ada, huruf miring biasa.
const SCRIPT_FONT: &str = "Segoe Script";
const FALLBACK_FONT: &str = "Segoe UI";
const WORD: &str = "hello";
/// Ukuran em saat membangun outline (satuan geometri; diskalakan saat digambar).
const EM: f32 = 100.0;

/// Bagian durasi untuk menelusuri huruf; sisanya isi memudar masuk lalu tahan.
const TRACE_FRACTION: f32 = 0.62;
/// Durasi sapaan saat "Animation effects" Windows dimatikan: tanpa jejak, tahan singkat.
pub const REDUCED_MS: u32 = 700;
/// Lama fade bar muncul (ms) dan jarak geser awalnya (pt).
pub const REVEAL_MS: f32 = 300.0;
pub const REVEAL_REDUCED_MS: f32 = 120.0;
pub const REVEAL_SLIDE: f32 = 6.0;
/// Batas durasi yang diterima dari config.
pub const MIN_MS: u32 = 1200;
pub const MAX_MS: u32 = 8000;

/// Fase sapaan pada waktu `elapsed_ms` sejak mulai.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Phase {
    /// Menggambar: `trace` 0..1 (jejak huruf), `fill` 0..1 (isi huruf).
    Drawing {
        trace: f32,
        fill: f32,
    },
    Done,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Timeline {
    pub duration_ms: u32,
    pub reduced: bool,
}

impl Timeline {
    pub fn new(configured_ms: u32, reduced: bool) -> Self {
        Self {
            duration_ms: if reduced {
                REDUCED_MS
            } else {
                configured_ms.clamp(MIN_MS, MAX_MS)
            },
            reduced,
        }
    }

    pub fn phase(&self, elapsed_ms: f32) -> Phase {
        if elapsed_ms >= self.duration_ms as f32 {
            return Phase::Done;
        }
        if self.reduced {
            // Tanpa gerak menggambar: langsung tampil penuh.
            return Phase::Drawing {
                trace: 1.0,
                fill: 1.0,
            };
        }
        let t = (elapsed_ms / self.duration_ms as f32).clamp(0.0, 1.0);
        let trace = (t / TRACE_FRACTION).min(1.0);
        let fill = smooth(((t - TRACE_FRACTION * 0.85) / 0.2).clamp(0.0, 1.0));
        Phase::Drawing {
            trace: ease_in_out(trace),
            fill,
        }
    }
}

fn smooth(x: f32) -> f32 {
    x * x * (3.0 - 2.0 * x)
}

fn ease_in_out(x: f32) -> f32 {
    smooth(x)
}

/// Kemajuan munculnya bar 0..1 (ease-out) pada `elapsed_ms` sejak reveal dimulai.
pub fn reveal(elapsed_ms: f32, reduced: bool) -> f32 {
    let total = if reduced {
        REVEAL_REDUCED_MS
    } else {
        REVEAL_MS
    };
    let t = (elapsed_ms / total).clamp(0.0, 1.0);
    1.0 - (1.0 - t) * (1.0 - t) * (1.0 - t)
}

/// Satu huruf: geometri outline, geseran x, dan panjang kontur.
struct Glyph {
    geometry: ID2D1PathGeometry,
    x: f32,
    length: f32,
}

/// Kata "hello" sebagai deretan huruf siap digambar.
pub struct Script {
    glyphs: Vec<Glyph>,
    /// Lebar total dalam satuan em = `EM`.
    width: f32,
}

impl Script {
    pub fn build(factory: &ID2D1Factory) -> Result<Self> {
        // SAFETY: objek COM dibuat dan dipakai di satu thread; semua penunjuk menunjuk ke
        // variabel lokal yang hidup selama pemanggilan.
        unsafe {
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let family = font_family(&dwrite, SCRIPT_FONT, FALLBACK_FONT);
            let mut collection = None;
            dwrite.GetSystemFontCollection(&mut collection, false)?;
            let collection = collection.ok_or_else(windows::core::Error::empty)?;
            let (mut index, mut exists) = (0u32, false.into());
            collection.FindFamilyName(
                &HSTRING::from(family.to_string()),
                &mut index,
                &mut exists,
            )?;
            let font = collection.GetFontFamily(index)?.GetFirstMatchingFont(
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
            )?;
            let face = font.CreateFontFace()?;

            let mut fm = DWRITE_FONT_METRICS::default();
            face.GetMetrics(&mut fm);
            let unit = EM / fm.designUnitsPerEm as f32;

            let codes: Vec<u32> = WORD.chars().map(|c| c as u32).collect();
            let mut ids = vec![0u16; codes.len()];
            face.GetGlyphIndices(codes.as_ptr(), codes.len() as u32, ids.as_mut_ptr())?;
            let mut metrics = vec![DWRITE_GLYPH_METRICS::default(); ids.len()];
            face.GetDesignGlyphMetrics(
                ids.as_ptr(),
                ids.len() as u32,
                metrics.as_mut_ptr(),
                false,
            )?;

            let mut glyphs = Vec::new();
            let mut x = 0.0f32;
            for (id, m) in ids.iter().zip(&metrics) {
                let path = factory.CreatePathGeometry()?;
                let sink = path.Open()?;
                let simple: ID2D1SimplifiedGeometrySink = sink.cast()?;
                face.GetGlyphRunOutline(EM, id, None, None, 1, false, false, &simple)?;
                sink.Close()?;
                let length = path.ComputeLength(None, 0.25)?;
                glyphs.push(Glyph {
                    geometry: path,
                    x,
                    length,
                });
                x += m.advanceWidth as f32 * unit;
            }
            Ok(Self {
                glyphs,
                width: x.max(1.0),
            })
        }
    }

    /// Gambar di tengah `area`. `trace`/`fill` dari `Timeline::phase`; `ink` = warna huruf.
    pub fn draw(
        &self,
        dc: &ID2D1DeviceContext,
        area: D2D_RECT_F,
        trace: f32,
        fill: f32,
        ink: Rgb,
        alpha: f32,
    ) -> Result<()> {
        let (aw, ah) = (area.right - area.left, area.bottom - area.top);
        // Huruf "hello" setinggi ±0,75 em di atas garis dasar (tanpa turunan): pusatkan bagian
        // yang terlihat itu, bukan kotak ascent+descent font skrip yang jauh lebih tinggi.
        let visible = EM * 0.75;
        let s = (aw * 0.62 / self.width).min(ah * 0.72 / visible);
        let ox = area.left + (aw - self.width * s) / 2.0;
        let oy = area.top + ah / 2.0 + visible * s / 2.0;
        let stroke_w = (1.5 / s).max(0.4);

        // SAFETY: di antara BeginDraw dan EndDraw; transform dikembalikan sebelum keluar.
        unsafe {
            let brush = dc.CreateSolidColorBrush(&color(ink, alpha), None)?;
            let factory = dc.GetFactory()?;
            let mut base = Matrix3x2::default();
            dc.GetTransform(&mut base);
            let n = self.glyphs.len() as f32;
            for (i, g) in self.glyphs.iter().enumerate() {
                // Huruf ke-i mulai ditelusuri pada i/n dari total jejak.
                let local = (trace * n - i as f32).clamp(0.0, 1.0);
                if local <= 0.0 && fill <= 0.0 {
                    continue;
                }
                dc.SetTransform(&compose(s, ox + g.x * s, oy, &base));
                if fill > 0.0 {
                    brush.SetColor(&color(ink, alpha * fill));
                    dc.FillGeometry(&g.geometry, &brush, None);
                    brush.SetColor(&color(ink, alpha));
                }
                if local > 0.0 && fill < 1.0 {
                    // Dash selebar panjang kontur: yang terlihat = local * panjang (dalam lebar garis).
                    let unit = g.length.max(1.0) / stroke_w;
                    let style = factory.CreateStrokeStyle(
                        &D2D1_STROKE_STYLE_PROPERTIES {
                            startCap: D2D1_CAP_STYLE_ROUND,
                            endCap: D2D1_CAP_STYLE_ROUND,
                            dashCap: D2D1_CAP_STYLE_ROUND,
                            lineJoin: D2D1_LINE_JOIN_ROUND,
                            miterLimit: 10.0,
                            dashStyle: D2D1_DASH_STYLE_CUSTOM,
                            dashOffset: unit * (1.0 - local),
                        },
                        Some(&[unit, unit]),
                    )?;
                    dc.DrawGeometry(&g.geometry, &brush, stroke_w, &style);
                }
            }
            dc.SetTransform(&base);
        }
        Ok(())
    }
}

/// `local` (skala `s`, geser `tx`,`ty`) dikalikan `base` (konvensi vektor-baris Direct2D).
fn compose(s: f32, tx: f32, ty: f32, base: &Matrix3x2) -> Matrix3x2 {
    Matrix3x2 {
        M11: s * base.M11,
        M12: s * base.M12,
        M21: s * base.M21,
        M22: s * base.M22,
        M31: tx * base.M11 + ty * base.M21 + base.M31,
        M32: tx * base.M12 + ty * base.M22 + base.M32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_is_clamped_and_reduced_motion_is_short() {
        assert_eq!(Timeline::new(10, false).duration_ms, MIN_MS);
        assert_eq!(Timeline::new(99_000, false).duration_ms, MAX_MS);
        assert_eq!(Timeline::new(3200, false).duration_ms, 3200);
        assert_eq!(Timeline::new(3200, true).duration_ms, REDUCED_MS);
    }

    #[test]
    fn phases_progress_then_finish() {
        let t = Timeline::new(3200, false);
        let Phase::Drawing { trace, fill } = t.phase(0.0) else {
            panic!("harus menggambar");
        };
        assert_eq!((trace, fill), (0.0, 0.0));
        // Pertengahan: jejak jalan, isi belum.
        let Phase::Drawing { trace, fill } = t.phase(1000.0) else {
            panic!()
        };
        assert!(trace > 0.1 && trace < 1.0, "trace {trace}");
        assert!(fill < 0.2, "fill {fill}");
        // Menjelang akhir: jejak penuh dan isi penuh.
        let Phase::Drawing { trace, fill } = t.phase(3100.0) else {
            panic!()
        };
        assert_eq!((trace, fill), (1.0, 1.0));
        assert_eq!(t.phase(3200.0), Phase::Done);
        assert_eq!(t.phase(99_999.0), Phase::Done);
    }

    #[test]
    fn progress_never_goes_backwards() {
        let t = Timeline::new(3200, false);
        let mut last = (0.0, 0.0);
        for ms in (0..3200).step_by(20) {
            let Phase::Drawing { trace, fill } = t.phase(ms as f32) else {
                panic!()
            };
            assert!(trace >= last.0 && fill >= last.1);
            last = (trace, fill);
        }
    }

    #[test]
    fn reduced_motion_shows_everything_at_once() {
        let t = Timeline::new(3200, true);
        assert_eq!(
            t.phase(0.0),
            Phase::Drawing {
                trace: 1.0,
                fill: 1.0
            }
        );
        assert_eq!(t.phase(REDUCED_MS as f32), Phase::Done);
    }

    #[test]
    fn reveal_is_monotonic_and_reduced_is_faster() {
        assert_eq!(reveal(0.0, false), 0.0);
        assert_eq!(reveal(REVEAL_MS, false), 1.0);
        assert!(reveal(60.0, false) < reveal(120.0, false));
        assert_eq!(reveal(REVEAL_REDUCED_MS, true), 1.0);
        assert!(reveal(60.0, true) > reveal(60.0, false));
    }

    /// Render beberapa frame sapaan ke PNG: `./build.sh test --release -- --ignored render_ --nocapture`
    #[test]
    #[ignore]
    fn render_hello_frames() {
        let timeline = Timeline::new(3200, false);
        let (w, h) = (344u32, 56u32);
        let frames = [
            0.0f32, 500.0, 1000.0, 1500.0, 2000.0, 2400.0, 2800.0, 3100.0,
        ];
        crate::testutil::render_png(
            "wictop-hello-frames.png",
            w,
            h * frames.len() as u32,
            |dc| unsafe {
                let factory = dc.GetFactory().unwrap();
                let script = Script::build(&factory).expect("font skrip");
                let bg = dc
                    .CreateSolidColorBrush(&color(Rgb(0, 0, 0), 1.0), None)
                    .unwrap();
                for (i, ms) in frames.iter().enumerate() {
                    let top = i as f32 * h as f32;
                    dc.FillRectangle(
                        &D2D_RECT_F {
                            left: 0.0,
                            top,
                            right: w as f32,
                            bottom: top + h as f32,
                        },
                        &bg,
                    );
                    if let Phase::Drawing { trace, fill } = timeline.phase(*ms) {
                        script
                            .draw(
                                dc,
                                D2D_RECT_F {
                                    left: 0.0,
                                    top,
                                    right: w as f32,
                                    bottom: top + h as f32,
                                },
                                trace,
                                fill,
                                Rgb(255, 255, 255),
                                1.0,
                            )
                            .unwrap();
                    }
                }
            },
        );
    }
}
