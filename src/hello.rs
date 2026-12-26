//! The "hello" greeting on wictop's first run, which also covers loading: while it plays in the notch the
//! bar is hidden, then appears all at once (fade + short slide).
//!
//! The letters are drawn by us: glyph outlines of a system script font (Segoe Script) via DirectWrite,
//! always a solid white fill, "written by pen" by a left-to-right wipe with a soft edge (an opacity gradient
//! on the fill brush). No image assets. All resources are created when it starts and freed when it ends.
//! The pure timing logic (`Timeline`, `reveal`) is tested without graphics.

use windows::core::{Interface, Result, HSTRING};
use windows::Win32::Graphics::Direct2D::Common::{
    ID2D1SimplifiedGeometrySink, D2D1_GRADIENT_STOP, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1Factory, ID2D1PathGeometry, ID2D1RenderTarget, D2D1_EXTEND_MODE_CLAMP,
    D2D1_GAMMA_2_2, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_METRICS,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_GLYPH_METRICS,
};
use windows_numerics::{Matrix3x2, Vector2};

use crate::config::Rgb;
use crate::render::{color, font_family};

/// System script font; if missing, ordinary italic.
const SCRIPT_FONT: &str = "Segoe Script";
const FALLBACK_FONT: &str = "Segoe UI";
const WORD: &str = "hello";
/// Em size used to build the outline (geometry units; scaled when drawn).
const EM: f32 = 100.0;

/// Duration when Windows "Animation effects" is off: no writing motion, a short hold.
pub const REDUCED_MS: u32 = 700;
/// The notch is still expanding when the text starts; delay before the pen starts (ms).
const WRITE_DELAY_MS: f32 = 320.0;
/// Time the pen takes to write the word (ms), capped at 45% of the duration.
const WRITE_MS: f32 = 1300.0;
/// The text fades over this long (ms) just before the notch shrinks.
const FADE_MS: f32 = 450.0;
/// After `duration_ms` the notch shrinks back; the greeting counts as done after this (ms).
pub const SHRINK_TAIL_MS: u32 = 500;
/// Width of the pen tip's soft edge, as a fraction of the word width.
const SOFT_EDGE: f32 = 0.10;
/// Ink height of the letters in the notch (pt).
pub const INK_HEIGHT: f32 = 24.0;
/// Left/right margin between the text and the notch edge (pt).
pub const SIDE_PAD: f32 = 40.0;
/// Duration range accepted from config.
pub const MIN_MS: u32 = 1200;
pub const MAX_MS: u32 = 8000;
/// Length of the bar's fade-in (ms) and its initial slide distance (pt).
pub const REVEAL_MS: f32 = 420.0;
pub const REVEAL_REDUCED_MS: f32 = 120.0;
pub const REVEAL_SLIDE: f32 = 6.0;

/// Greeting phase at `elapsed_ms` since the start.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Phase {
    /// `write` 0..1 = pen progress (solid white text revealed left to right);
    /// `alpha` 0..1 = overall opacity (fades at the end).
    Drawing {
        write: f32,
        alpha: f32,
    },
    Done,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Timeline {
    /// How long the notch stays expanded; the text has fully faded by this point.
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

    /// Total until the notch has finished shrinking.
    pub fn total_ms(&self) -> u32 {
        self.duration_ms + SHRINK_TAIL_MS
    }

    pub fn phase(&self, elapsed_ms: f32) -> Phase {
        if elapsed_ms >= self.total_ms() as f32 {
            return Phase::Done;
        }
        let d = self.duration_ms as f32;
        let fade_ms = if self.reduced { 150.0 } else { FADE_MS };
        let alpha = 1.0 - smooth(((elapsed_ms - (d - fade_ms)) / fade_ms).clamp(0.0, 1.0));
        if self.reduced {
            // No writing motion: fully shown at once.
            return Phase::Drawing { write: 1.0, alpha };
        }
        let len = WRITE_MS.min(d * 0.45);
        let t = ((elapsed_ms - WRITE_DELAY_MS) / len).clamp(0.0, 1.0);
        // The pen moves fast, then slows at the end of the word (ease-out cubic).
        let write = 1.0 - (1.0 - t) * (1.0 - t) * (1.0 - t);
        Phase::Drawing { write, alpha }
    }
}

fn smooth(x: f32) -> f32 {
    x * x * (3.0 - 2.0 * x)
}

/// Bar items start slightly after the reveal begins (fraction of the total).
const ITEMS_DELAY: f32 = 0.15;

fn reveal_total(reduced: bool) -> f32 {
    if reduced {
        REVEAL_REDUCED_MS
    } else {
        REVEAL_MS
    }
}

/// Bar item progress 0..1 (ease-out cubic, start delayed 15%) at `elapsed_ms` since the reveal.
pub fn reveal(elapsed_ms: f32, reduced: bool) -> f32 {
    let total = reveal_total(reduced);
    let delay = if reduced { 0.0 } else { total * ITEMS_DELAY };
    let t = ((elapsed_ms - delay) / (total - delay)).clamp(0.0, 1.0);
    1.0 - (1.0 - t) * (1.0 - t) * (1.0 - t)
}

/// One letter: outline geometry and x offset within the word.
struct Glyph {
    geometry: ID2D1PathGeometry,
    x: f32,
}

/// The word "hello" as a row of letters ready to draw.
pub struct Script {
    glyphs: Vec<Glyph>,
    /// Ink box of the whole word (em units = `EM`, y down from the baseline).
    ink: D2D_RECT_F,
}

impl Script {
    pub fn build(factory: &ID2D1Factory) -> Result<Self> {
        // SAFETY: COM objects are created and used on one thread; all pointers refer to locals that live for
        // the duration of the calls.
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
            let mut ink = D2D_RECT_F {
                left: f32::MAX,
                top: f32::MAX,
                right: f32::MIN,
                bottom: f32::MIN,
            };
            for (id, m) in ids.iter().zip(&metrics) {
                let path = factory.CreatePathGeometry()?;
                let sink = path.Open()?;
                let simple: ID2D1SimplifiedGeometrySink = sink.cast()?;
                face.GetGlyphRunOutline(EM, id, None, None, 1, false, false, &simple)?;
                sink.Close()?;
                // The actual ink box (not the font metric box) so centering is exact.
                let b = path.GetBounds(None)?;
                if b.right > b.left {
                    ink.left = ink.left.min(x + b.left);
                    ink.right = ink.right.max(x + b.right);
                    ink.top = ink.top.min(b.top);
                    ink.bottom = ink.bottom.max(b.bottom);
                }
                glyphs.push(Glyph { geometry: path, x });
                x += m.advanceWidth as f32 * unit;
            }
            if ink.right <= ink.left || ink.bottom <= ink.top {
                return Err(windows::core::Error::empty());
            }
            Ok(Self { glyphs, ink })
        }
    }

    /// Ink width for ink height `INK_HEIGHT` (pt): the pill uses it to size the notch.
    pub fn ink_width(&self, ink_height: f32) -> f32 {
        let (w, h) = (
            self.ink.right - self.ink.left,
            self.ink.bottom - self.ink.top,
        );
        ink_height * w / h
    }

    /// Writes the word centered in `area` (ink centered both ways), ink height `ink_height` pt (shrunk if the
    /// width doesn't fit). `write` 0..1 = pen progress: solid white letters revealed left to right with a
    /// soft edge at the pen tip.
    pub fn draw(
        &self,
        dc: &ID2D1DeviceContext,
        area: D2D_RECT_F,
        write: f32,
        ink_height: f32,
        ink: Rgb,
        alpha: f32,
    ) -> Result<()> {
        if write <= 0.0 || alpha <= 0.0 {
            return Ok(());
        }
        let (aw, ah) = (area.right - area.left, area.bottom - area.top);
        let (iw, ih) = (
            self.ink.right - self.ink.left,
            self.ink.bottom - self.ink.top,
        );
        let s = (ink_height / ih).min(aw * 0.92 / iw).min(ah * 0.9 / ih);
        // Center of the ink box to the center of the area.
        let ox = area.left + aw / 2.0 - (self.ink.left + self.ink.right) / 2.0 * s;
        let oy = area.top + ah / 2.0 - (self.ink.top + self.ink.bottom) / 2.0 * s;
        let soft = iw * SOFT_EDGE;
        // Pen tip (word coordinates); 0 -> before the first letter, 1 -> past the last.
        let edge = self.ink.left + write.clamp(0.0, 1.0) * (iw + soft);

        // SAFETY: between BeginDraw and EndDraw; the transform is restored before returning.
        unsafe {
            let mut base = Matrix3x2::default();
            dc.GetTransform(&mut base);
            for g in &self.glyphs {
                let (from, to) = (edge - soft - g.x, edge - g.x);
                let stops = [
                    D2D1_GRADIENT_STOP {
                        position: 0.0,
                        color: color(ink, alpha),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 1.0,
                        color: color(ink, 0.0),
                    },
                ];
                let collection = ID2D1RenderTarget::CreateGradientStopCollection(
                    dc,
                    &stops,
                    D2D1_GAMMA_2_2,
                    D2D1_EXTEND_MODE_CLAMP,
                )?;
                let brush = dc.CreateLinearGradientBrush(
                    &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                        startPoint: Vector2 { X: from, Y: 0.0 },
                        endPoint: Vector2 { X: to, Y: 0.0 },
                    },
                    None,
                    &collection,
                )?;
                dc.SetTransform(&compose(s, ox + g.x * s, oy, &base));
                dc.FillGeometry(&g.geometry, &brush, None);
            }
            dc.SetTransform(&base);
        }
        Ok(())
    }
}

/// `local` (scale `s`, offset `tx`,`ty`) multiplied by `base` (Direct2D row-vector convention).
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
        assert_eq!(
            t.phase(0.0),
            Phase::Drawing {
                write: 0.0,
                alpha: 1.0
            }
        );
        let Phase::Drawing { write, alpha } = t.phase(900.0) else {
            panic!()
        };
        assert!(
            write > 0.1 && write < 1.0 && alpha == 1.0,
            "{write} {alpha}"
        );
        // After writing: full and still opaque, then fades just before the notch shrinks.
        let Phase::Drawing { write, alpha } = t.phase(2000.0) else {
            panic!()
        };
        assert_eq!((write, alpha), (1.0, 1.0));
        let Phase::Drawing { alpha, .. } = t.phase(3200.0) else {
            panic!()
        };
        assert!(alpha < 0.01);
        assert_eq!(t.phase(t.total_ms() as f32), Phase::Done);
    }

    #[test]
    fn progress_never_goes_backwards() {
        let t = Timeline::new(3200, false);
        let (mut w, mut a) = (0.0, 1.0);
        for ms in (0..3200).step_by(20) {
            let Phase::Drawing { write, alpha } = t.phase(ms as f32) else {
                panic!()
            };
            assert!(write >= w && alpha <= a);
            (w, a) = (write, alpha);
        }
    }

    #[test]
    fn reduced_motion_shows_everything_at_once() {
        let t = Timeline::new(3200, true);
        assert_eq!(
            t.phase(0.0),
            Phase::Drawing {
                write: 1.0,
                alpha: 1.0
            }
        );
        assert_eq!(t.phase(t.total_ms() as f32), Phase::Done);
    }

    #[test]
    fn reveal_is_monotonic_and_reduced_is_faster() {
        assert_eq!(reveal(0.0, false), 0.0);
        assert_eq!(reveal(REVEAL_MS, false), 1.0);
        assert!(reveal(150.0, false) < reveal(250.0, false));
        assert_eq!(reveal(REVEAL_REDUCED_MS, true), 1.0);
        assert!(reveal(60.0, true) > reveal(60.0, false));
    }

    #[test]
    fn reveal_has_small_delay_and_ends_at_one() {
        assert_eq!(reveal(ITEMS_DELAY * REVEAL_MS * 0.9, false), 0.0);
        assert_eq!(reveal(REVEAL_MS, false), 1.0);
        let mut last = 0.0;
        for ms in (0..=420).step_by(10) {
            let v = reveal(ms as f32, false);
            assert!(v >= last);
            last = v;
        }
        // Reduced motion: no delay, 120 ms.
        assert!(reveal(1.0, true) > 0.0);
        assert_eq!(reveal(REVEAL_REDUCED_MS, true), 1.0);
    }

    /// Renders the full notch (red line = screen top edge) at 100/125/150% scale and several bar heights:
    /// `./build.sh test --release -- --ignored render_ --nocapture`
    #[test]
    #[ignore]
    fn render_hello_frames() {
        let cases = [(1.0f32, 24.0f32), (1.25, 30.0), (1.5, 36.0), (1.0, 32.0)];
        let (w, h) = (300u32, 90u32);
        crate::testutil::render_png("wictop-hello-frames.png", w * 2, h * 2, |dc| unsafe {
            let factory = dc.GetFactory().unwrap();
            let script = Script::build(&factory).expect("script font");
            let brush = |c: Rgb| dc.CreateSolidColorBrush(&color(c, 1.0), None).unwrap();
            let (sky, black, red) = (
                brush(Rgb(120, 175, 225)),
                brush(Rgb(0, 0, 0)),
                brush(Rgb(255, 0, 0)),
            );
            for (i, (scale, strip)) in cases.iter().enumerate() {
                let (ox, oy) = ((i % 2) as f32 * w as f32, (i / 2) as f32 * h as f32);
                let r = |l: f32, t: f32, rt: f32, b: f32| D2D_RECT_F {
                    left: ox + l,
                    top: oy + t,
                    right: ox + rt,
                    bottom: oy + b,
                };
                dc.FillRectangle(&r(0.0, 0.0, w as f32, h as f32), &sky);
                // Same notch size as Pill::start_hello (in pt, then scaled).
                let nw = (script.ink_width(INK_HEIGHT) + SIDE_PAD * 2.0).clamp(200.0, 330.0);
                let below = (INK_HEIGHT + 28.0 - strip).max(14.0);
                let nh = strip + below;
                let (pw, ph) = (nw * scale, nh * scale);
                let left = (w as f32 - pw) / 2.0;
                dc.FillRectangle(&r(left, 0.0, left + pw, ph), &black);
                dc.FillRectangle(&r(0.0, 0.0, w as f32, 1.0), &red);
                let area = r(left, 0.0, left + pw, ph);
                script
                    .draw(dc, area, 1.0, INK_HEIGHT * scale, Rgb(255, 255, 255), 1.0)
                    .unwrap();
            }
        });
    }
}
