//! Kaca gaya "liquid" (mode `[appearance] glass = "liquid"`): meniru TAMPILAN kaca ala rust-glass
//! (https://github.com/MasterKPG/rust-glass, MIT atau Apache-2.0) dari komponen yang tidak butuh
//! sampel backdrop. Ini implementasi sendiri dari konsepnya (clean-room): tidak ada kode, shader,
//! atau aset rust-glass yang disalin. Kesamaan hanya pada ide: kilau tepi dari jarak-ke-tepi,
//! bevel membulat dengan cahaya/bayangan berarah, dispersi warna di tepi, dan gradasi wajah.
//!
//! Yang TIDAK ada: refraksi backdrop sebenarnya (butuh sampel layar di belakang jendela). Penggantinya
//! visual: pita bevel (cahaya di sisi jauh dari sumber cahaya, bayangan tipis di sisi dekat), benang
//! dispersi merah/biru di tepi, gradasi wajah atas-terang, dan grain halus.
//!
//! Semuanya digambar sekali per paint kartu (menu digambar saat ada perubahan, bukan tiap frame)
//! dengan beberapa kuas gradien dan satu bitmap grain 64x64 (16 KB) yang dibuat dan dilepas pada
//! paint yang sama: tanpa cache permanen, tanpa wgpu, tanpa dependensi baru.

use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT, D2D_RECT_F,
    D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1LinearGradientBrush, ID2D1RenderTarget,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_BRUSH_PROPERTIES,
    D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_BITMAP_PROPERTIES,
    D2D1_EXTEND_MODE_CLAMP, D2D1_EXTEND_MODE_WRAP, D2D1_GAMMA_2_2,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows_numerics::Vector2;

/// Kekuatan per gaya kaca (Tahoe lebih bening dan berkilau, Golden Gate lebih buram dan berbutir).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strength {
    /// Cahaya/bayangan pita bevel.
    pub bevel: f32,
    /// Benang dispersi merah/biru di tepi.
    pub fringe: f32,
    /// Gradasi wajah (atas lebih terang, bawah sedikit gelap).
    pub sheen: f32,
    /// Grain halus.
    pub grain: f32,
}

impl Strength {
    pub const TAHOE: Strength = Strength {
        bevel: 1.0,
        fringe: 1.0,
        sheen: 1.0,
        grain: 0.8,
    };
    pub const GOLDEN_GATE: Strength = Strength {
        bevel: 0.7,
        fringe: 0.55,
        sheen: 0.7,
        grain: 1.2,
    };
}

/// Lebar pita bevel (pt) dan jumlah cincinnya.
const BEVEL_WIDTH: f32 = 9.0;
const BEVEL_RINGS: usize = 9;
const GRAIN_TILE: u32 = 64;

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

/// Satu tile grain deterministik (BGRA premultiplied): bintik terang/gelap beralpha kecil.
pub fn grain_tile(alpha_max: f32) -> Vec<u8> {
    let mut seed = 0x9E37_79B9u32;
    let mut out = Vec::with_capacity((GRAIN_TILE * GRAIN_TILE * 4) as usize);
    for _ in 0..GRAIN_TILE * GRAIN_TILE {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let v = (seed >> 24) as u8;
        let light = v >= 128;
        let a = ((v as f32 % 128.0) / 127.0 * alpha_max.clamp(0.0, 1.0) * 255.0).round() as u8;
        let c = if light { a } else { 0 }; // premultiplied: putih = a, hitam = 0
        out.extend_from_slice(&[c, c, c, a]);
    }
    out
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

        // 3. Dispersi palsu: benang merah di luar dan biru di dalam tepi, kuat di sudut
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
        let e0 = 0.5 * px;
        dc.DrawRoundedRectangle(&rr(inset(r, e0), radius - e0), &red, px, None);
        let e1 = 1.5 * px;
        dc.DrawRoundedRectangle(&rr(inset(r, e1), radius - e1), &blue, px, None);

        // 4. Grain halus (bitmap kecil yang dibuat dan dilepas pada paint ini).
        if s.grain > 0.0 {
            let data = grain_tile(0.045 * s.grain);
            let bmp = ID2D1RenderTarget::CreateBitmap(
                dc,
                D2D_SIZE_U {
                    width: GRAIN_TILE,
                    height: GRAIN_TILE,
                },
                Some(data.as_ptr().cast()),
                GRAIN_TILE * 4,
                &D2D1_BITMAP_PROPERTIES {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.0 * scale,
                    dpiY: 96.0 * scale,
                },
            )?;
            let brush = ID2D1RenderTarget::CreateBitmapBrush(
                dc,
                Some(&bmp),
                Some(&D2D1_BITMAP_BRUSH_PROPERTIES {
                    extendModeX: D2D1_EXTEND_MODE_WRAP,
                    extendModeY: D2D1_EXTEND_MODE_WRAP,
                    interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                }),
                None,
            )?;
            dc.FillRoundedRectangle(&rr(r, radius), &brush);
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
    fn grain_tile_is_deterministic_small_and_premultiplied() {
        let t = grain_tile(0.045);
        assert_eq!(t.len(), (GRAIN_TILE * GRAIN_TILE * 4) as usize);
        assert_eq!(t, grain_tile(0.045));
        assert!(t.chunks(4).all(|p| p[0] <= p[3] && p[3] <= 12));
        assert!(grain_tile(0.0).chunks(4).all(|p| p[3] == 0));
    }

    /// Perbandingan classic vs liquid (Tahoe/Golden Gate x terang/gelap x 2 ukuran) + ukur waktu:
    /// `./build.sh test --release -- --ignored render_liquid --nocapture`
    #[test]
    #[ignore]
    fn render_liquid_compare() {
        use crate::config::{Appearance, LookStyle, Menu, Rgb};
        use crate::theme::{menu_look, Theme};
        use windows::Win32::Graphics::Direct2D::{
            D2D1_ELLIPSE, D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES,
        };
        let (cw, ch) = (350.0f32, 280.0f32);
        let rows = [
            (LookStyle::Tahoe, true),
            (LookStyle::Tahoe, false),
            (LookStyle::GoldenGate, true),
            (LookStyle::GoldenGate, false),
        ];
        let sizes = [(190.0f32, 120.0f32), (300.0, 230.0)];
        let mut timing = String::new();
        crate::testutil::render_png(
            "wictop-liquid-compare.png",
            (cw * 4.0) as u32,
            (ch * 4.0) as u32,
            |dc| unsafe {
                for (row, (style, dark)) in rows.iter().enumerate() {
                    let look = menu_look(
                        &Theme {
                            dark: *dark,
                            transparency: true,
                            contrast: None,
                            accent: Rgb(0, 120, 215),
                        },
                        &Appearance {
                            look: *style,
                            glass: crate::config::GlassStyle::Liquid,
                            ..Default::default()
                        },
                        &Menu::default(),
                        false,
                    );
                    let strength = if *style == LookStyle::Tahoe {
                        Strength::TAHOE
                    } else {
                        Strength::GOLDEN_GATE
                    };
                    for (si, (w, h)) in sizes.iter().enumerate() {
                        for (mode, liquid) in [false, true].iter().enumerate() {
                            let col_i = si * 2 + mode;
                            let (x, y) = (col_i as f32 * cw, row as f32 * ch);
                            let cell = D2D_RECT_F {
                                left: x,
                                top: y,
                                right: x + cw,
                                bottom: y + ch,
                            };
                            dc.PushAxisAlignedClip(&cell, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                            // Latar: gradasi + bola warna lembut (pengganti backdrop yang sudah di-blur).
                            let base = if *dark { (28, 30, 44) } else { (222, 226, 236) };
                            let bg = dc.CreateSolidColorBrush(&col(base, 1.0), None).unwrap();
                            dc.FillRectangle(&cell, &bg);
                            for (bx, by, br, c) in [
                                (0.2, 0.25, 110.0, (255, 140, 90)),
                                (0.85, 0.3, 120.0, (90, 150, 255)),
                                (0.5, 0.9, 140.0, (180, 90, 240)),
                            ] {
                                let stops = [
                                    D2D1_GRADIENT_STOP {
                                        position: 0.0,
                                        color: col(c, if *dark { 0.75 } else { 0.85 }),
                                    },
                                    D2D1_GRADIENT_STOP {
                                        position: 1.0,
                                        color: col(c, 0.0),
                                    },
                                ];
                                let coll = ID2D1RenderTarget::CreateGradientStopCollection(
                                    dc,
                                    &stops,
                                    D2D1_GAMMA_2_2,
                                    D2D1_EXTEND_MODE_CLAMP,
                                )
                                .unwrap();
                                let (px, py) = (x + bx * cw, y + by * ch);
                                let rb = dc
                                    .CreateRadialGradientBrush(
                                        &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                                            center: Vector2 { X: px, Y: py },
                                            gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 },
                                            radiusX: br,
                                            radiusY: br,
                                        },
                                        None,
                                        &coll,
                                    )
                                    .unwrap();
                                dc.FillEllipse(
                                    &D2D1_ELLIPSE {
                                        point: Vector2 { X: px, Y: py },
                                        radiusX: br,
                                        radiusY: br,
                                    },
                                    &rb,
                                );
                            }
                            // Kartu.
                            let card = D2D_RECT_F {
                                left: x + (cw - w) / 2.0,
                                top: y + (ch - h) / 2.0,
                                right: x + (cw + w) / 2.0,
                                bottom: y + (ch + h) / 2.0,
                            };
                            let radius = 14.0;

                            let tint = dc
                                .CreateSolidColorBrush(
                                    &col(
                                        (look.tint.0 .0, look.tint.0 .1, look.tint.0 .2),
                                        look.tint.1,
                                    ),
                                    None,
                                )
                                .unwrap();
                            dc.FillRoundedRectangle(&rr(card, radius), &tint);
                            // Baris isi tiruan.
                            let ink = if *dark { (255, 255, 255) } else { (0, 0, 0) };
                            let line = dc.CreateSolidColorBrush(&col(ink, 0.5), None).unwrap();
                            let rows_n = ((h - 24.0) / 28.0).floor() as i32;
                            for k in 0..rows_n {
                                let ty = card.top + 14.0 + k as f32 * 28.0;
                                dc.FillRoundedRectangle(
                                    &rr(
                                        D2D_RECT_F {
                                            left: card.left + 16.0,
                                            top: ty + 6.0,
                                            right: card.left
                                                + 16.0
                                                + (w - 60.0) * (0.45 + 0.1 * (k % 3) as f32),
                                            bottom: ty + 16.0,
                                        },
                                        4.0,
                                    ),
                                    &line,
                                );
                            }
                            let _ = crate::menu::draw::draw_glass_rim(
                                dc, card, radius, 1.0, *dark, 1.0, false, 1.0,
                            );
                            if *liquid {
                                let _ = draw(dc, card, radius, 1.0, *dark, strength);
                            }
                            dc.PopAxisAlignedClip();
                        }
                    }
                }
            },
        );
        crate::testutil::render_png("wictop-liquid-timing.png", 340, 270, |dc| {
            // Waktu: rekam perintah gambar (CPU) 200x di target WIC; EndDraw/raster tak termasuk.
            let card = D2D_RECT_F {
                left: 20.0,
                top: 20.0,
                right: 320.0,
                bottom: 250.0,
            };
            for (name, liquid) in [("rim saja", false), ("rim + liquid", true)] {
                let t = std::time::Instant::now();
                for _ in 0..200 {
                    let _ = crate::menu::draw::draw_glass_rim(
                        dc, card, 14.0, 1.0, true, 1.0, false, 1.0,
                    );
                    if liquid {
                        let _ = draw(dc, card, 14.0, 1.0, true, Strength::TAHOE);
                    }
                }
                timing += &format!(
                    "{name}: {:.3} ms/paint (perekaman perintah, 300x230)\n",
                    t.elapsed().as_secs_f64() * 1000.0 / 200.0
                );
            }
        });
        println!("{timing}grain tile = {} byte", GRAIN_TILE * GRAIN_TILE * 4);
    }
}
