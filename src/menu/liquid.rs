//! Kaca Tahoe dan Golden Gate untuk menu, panel, Pusat Kontrol, Pusat Notifikasi, dan alert. Tiruan
//! TAMPILAN dari komponen yang tidak butuh sampel backdrop (clean-room: tidak ada kode, shader, atau
//! aset pihak lain yang disalin). Kesamaan konsep saja: kilau tepi dari jarak-ke-tepi, bevel membulat
//! dengan cahaya/bayangan berarah, dispersi warna di tepi, dan gradasi wajah.
//!
//! Yang TIDAK ada: refraksi backdrop sebenarnya. Penggantinya visual: pita bevel (cahaya di sisi jauh
//! dari sumber cahaya, bayangan tipis di sisi dekat), benang dispersi merah/biru di tepi, dan gradasi
//! wajah atas-terang. Permukaan selalu mulus, tanpa tekstur, di tema mana pun.
//!
//! Semuanya digambar sekali per paint kartu (menu digambar saat ada perubahan, bukan tiap frame)
//! dengan beberapa kuas gradien: tanpa bitmap, tanpa cache permanen, tanpa dependensi baru.

use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D1_GRADIENT_STOP, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1LinearGradientBrush, ID2D1RenderTarget,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT,
};
use windows_numerics::Vector2;

use crate::theme::GlassMaterial;

/// Kekuatan lapisan kaca per gaya.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strength {
    /// Cahaya/bayangan pita bevel.
    pub bevel: f32,
    /// Benang dispersi merah/biru di tepi (0 = tanpa).
    pub fringe: f32,
    /// Gradasi wajah (atas lebih terang, bawah sedikit gelap).
    pub sheen: f32,
    /// Kekuatan tepi spekular (`draw_glass_rim`) pada kartu dan modul.
    pub rim: f32,
}

impl Strength {
    /// Tahoe: kaca jernih dengan kilau penuh.
    pub const TAHOE: Strength = Strength {
        bevel: 1.0,
        fringe: 1.0,
        sheen: 1.0,
        rim: 1.0,
    };
    /// Golden Gate: kaca susu, tepi lembut, tanpa dispersi warna.
    pub const GOLDEN_GATE: Strength = Strength {
        bevel: 0.30,
        fringe: 0.0,
        sheen: 0.30,
        rim: 0.55,
    };
}

/// Resep kaca per material: blur tambahan di atas blur DWM, saturasi, dan kekuatan lapisan.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Recipe {
    /// Deviasi blur gaussian tambahan (0 = hanya blur DWM, kaca jernih).
    pub blur: f32,
    /// Saturasi latar di belakang kaca (1 = apa adanya).
    pub saturation: f32,
    pub strength: Strength,
}

impl Recipe {
    /// `None` untuk Classic (acrylic DWM polos, tanpa lapisan kaca).
    pub fn of(material: GlassMaterial) -> Option<Recipe> {
        match material {
            GlassMaterial::Classic => None,
            // Tahoe: bening dan hidup (saturasi tinggi), tanpa blur tambahan.
            GlassMaterial::Liquid => Some(Recipe {
                blur: 0.0,
                saturation: 1.65,
                strength: Strength::TAHOE,
            }),
            // Golden Gate: susu; blur dalam, warna latar diredam.
            GlassMaterial::Frosted => Some(Recipe {
                blur: 18.0,
                saturation: 1.05,
                strength: Strength::GOLDEN_GATE,
            }),
        }
    }
}

/// Lebar pita bevel (pt) dan jumlah cincinnya.
const BEVEL_WIDTH: f32 = 9.0;
const BEVEL_RINGS: usize = 9;

fn rr(r: D2D_RECT_F, radius: f32) -> D2D1_ROUNDED_RECT {
    let radius = radius
        .min((r.bottom - r.top) / 2.0)
        .min((r.right - r.left) / 2.0)
        .max(0.0);
    D2D1_ROUNDED_RECT {
        rect: r,
        radiusX: radius,
        radiusY: radius,
    }
}

fn inset(r: D2D_RECT_F, d: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.left + d,
        top: r.top + d,
        right: r.right - d,
        bottom: r.bottom - d,
    }
}

fn col(rgb: (u8, u8, u8), a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: rgb.0 as f32 / 255.0,
        g: rgb.1 as f32 / 255.0,
        b: rgb.2 as f32 / 255.0,
        a,
    }
}

/// Profil alpha cincin ke-`i` (0 = di tepi): 1 di tepi, turun ke 0 di ujung pita bevel.
pub fn ring_alpha(i: usize) -> f32 {
    let t = i as f32 / (BEVEL_RINGS as f32 - 1.0);
    (1.0 - t).powf(1.6)
}

unsafe fn gradient(
    dc: &ID2D1DeviceContext,
    from: Vector2,
    to: Vector2,
    stops: &[(f32, D2D1_COLOR_F)],
) -> Result<ID2D1LinearGradientBrush> {
    let list: Vec<D2D1_GRADIENT_STOP> = stops
        .iter()
        .map(|&(position, color)| D2D1_GRADIENT_STOP { position, color })
        .collect();
    let collection = ID2D1RenderTarget::CreateGradientStopCollection(
        dc,
        &list,
        D2D1_GAMMA_2_2,
        D2D1_EXTEND_MODE_CLAMP,
    )?;
    dc.CreateLinearGradientBrush(
        &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: from,
            endPoint: to,
        },
        None,
        &collection,
    )
}

/// Gambar lapisan kaca "liquid" di atas kartu `r` (pt) berradius `radius`. Dipanggil sesudah
/// isi dan tepi spekular biasa (`draw_glass_rim`).
pub fn draw(
    dc: &ID2D1DeviceContext,
    r: D2D_RECT_F,
    radius: f32,
    scale: f32,
    dark: bool,
    s: Strength,
) -> Result<()> {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if w < 24.0 || h < 24.0 {
        return Ok(());
    }
    let px = 1.0 / scale.max(1.0);
    let tl = Vector2 {
        X: r.left,
        Y: r.top,
    };
    let br = Vector2 {
        X: r.right,
        Y: r.bottom,
    };
    let white = (255, 255, 255);
    let black = (0, 0, 0);
    // SAFETY: di antara BeginDraw dan EndDraw; Push dipasangkan dengan Pop.
    unsafe {
        // Semua lapisan terpotong di dalam kartu.
        let clip = dc
            .GetFactory()?
            .CreateRoundedRectangleGeometry(&rr(r, radius))?;
        dc.PushLayer(
            &windows::Win32::Graphics::Direct2D::D2D1_LAYER_PARAMETERS1 {
                contentBounds: D2D_RECT_F {
                    left: r.left - 2.0,
                    top: r.top - 2.0,
                    right: r.right + 2.0,
                    bottom: r.bottom + 2.0,
                },
                geometricMask: std::mem::ManuallyDrop::new(Some(clip.cast()?)),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: windows_numerics::Matrix3x2::identity(),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: windows::Win32::Graphics::Direct2D::D2D1_LAYER_OPTIONS1_NONE,
            },
            None,
        );

        // 1. Gradasi wajah: atas lebih terang, bawah sedikit gelap (light_range rust-glass).
        let (top_a, bottom_a) = if dark { (0.075, 0.07) } else { (0.16, 0.035) };
        let face = gradient(
            dc,
            tl,
            Vector2 {
                X: r.left,
                Y: r.bottom,
            },
            &[
                (0.0, col(white, top_a * s.sheen)),
                (0.42, col(white, 0.0)),
                (0.68, col(black, 0.0)),
                (1.0, col(black, bottom_a * s.sheen)),
            ],
        )?;
        dc.FillRoundedRectangle(&rr(r, radius), &face);

        // 2. Pita bevel: cincin tipis ke dalam. Sisi jauh dari cahaya (kanan bawah) bersinar putih,
        // sisi dekat (kiri atas) diberi bayangan tipis; alpha tiap cincin mengikuti profil bevel.
        let glow = gradient(
            dc,
            tl,
            br,
            &[
                (0.0, col(white, 0.18)),
                (0.5, col(white, 0.45)),
                (1.0, col(white, 1.0)),
            ],
        )?;
        let shade = gradient(
            dc,
            tl,
            br,
            &[
                (0.0, col(black, 1.0)),
                (0.45, col(black, 0.12)),
                (1.0, col(black, 0.0)),
            ],
        )?;
        let step = BEVEL_WIDTH / BEVEL_RINGS as f32;
        let (glow_gain, shade_gain) = if dark { (0.30, 0.10) } else { (0.55, 0.05) };
        for i in 0..BEVEL_RINGS {
            let a = ring_alpha(i);
            let d = (i as f32 + 0.5) * step + 0.5 * px;
            let ring = rr(inset(r, d), (radius - d).max(0.0));
            glow.SetOpacity(a * glow_gain * s.bevel);
            dc.DrawRoundedRectangle(&ring, &glow, step * 1.15, None);
            shade.SetOpacity(a * shade_gain * s.bevel);
            dc.DrawRoundedRectangle(&ring, &shade, step * 1.15, None);
        }

        // 3. Dispersi palsu (dilewati bila fringe = 0): benang merah di luar dan biru di dalam tepi, kuat di sudut
        // (corner_dispersion), hampir hilang di tengah sisi.
        let fringe_stops = |c: (u8, u8, u8)| {
            [
                (0.0, col(c, 0.55)),
                (0.22, col(c, 0.05)),
                (0.78, col(c, 0.05)),
                (1.0, col(c, 0.55)),
            ]
        };
        let red = gradient(dc, tl, br, &fringe_stops((255, 70, 90)))?;
        let blue = gradient(dc, tl, br, &fringe_stops((70, 140, 255)))?;
        let k = (if dark { 0.30 } else { 0.22 }) * s.fringe;
        red.SetOpacity(k);
        blue.SetOpacity(k);
        if s.fringe > 0.0 {
            let e0 = 0.5 * px;
            dc.DrawRoundedRectangle(&rr(inset(r, e0), radius - e0), &red, px, None);
            let e1 = 1.5 * px;
            dc.DrawRoundedRectangle(&rr(inset(r, e1), radius - e1), &blue, px, None);
        }

        dc.PopLayer();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bevel_profile_is_strong_at_the_edge_and_fades_inward() {
        let a: Vec<f32> = (0..BEVEL_RINGS).map(ring_alpha).collect();
        assert!(a[0] > 0.9, "tepi kuat: {}", a[0]);
        assert!(
            a.windows(2).all(|w| w[0] >= w[1]),
            "menurun ke dalam: {a:?}"
        );
        assert!(
            a[BEVEL_RINGS - 1] < 0.05,
            "hilang di dalam: {}",
            a[BEVEL_RINGS - 1]
        );
    }

    #[test]
    fn three_looks_have_distinct_glass_recipes() {
        use crate::theme::GlassMaterial::*;
        assert_eq!(Recipe::of(Classic), None);
        let t = Recipe::of(Liquid).unwrap();
        let g = Recipe::of(Frosted).unwrap();
        assert_ne!(t, g);
        // Tahoe jernih: tanpa blur tambahan, saturasi tinggi, kilau penuh, dispersi ada.
        assert_eq!(t.blur, 0.0);
        assert!(t.saturation > g.saturation + 0.4);
        assert!(t.strength.fringe > 0.0);
        // Golden Gate susu: blur dalam, tanpa dispersi, bevel/sheen/rim jauh lebih halus.
        assert!(g.blur >= 12.0);
        assert_eq!(g.strength.fringe, 0.0);
        assert!(g.strength.bevel <= t.strength.bevel * 0.4);
        assert!(g.strength.sheen <= t.strength.sheen * 0.4);
        assert!(g.strength.rim < t.strength.rim);
    }
}
