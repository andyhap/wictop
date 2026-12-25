//! Pembantu gambar kecil yang dipakai bersama: persegi dan persegi membulat Direct2D.
//!
//! Dua varian `rounded` sengaja dipertahankan karena semantiknya berbeda: `rounded` memakai radius
//! apa adanya (kartu Settings/About/alert), `rounded_clamped` menjepit radius ke setengah sisi
//! terpendek (bar, menu, panel, pill) supaya bentuk kecil tidak menjadi cacat.

use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_LAYER_OPTIONS1_NONE, D2D1_LAYER_PARAMETERS1,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{IDWriteTextFormat, DWRITE_MEASURING_MODE_NATURAL};
use windows_numerics::Matrix3x2;

/// Persegi dari pojok kiri-atas dan ukuran.
pub fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

/// Persegi membulat dengan radius apa adanya.
pub fn rounded(r: D2D_RECT_F, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: r,
        radiusX: radius,
        radiusY: radius,
    }
}

/// Persegi membulat; radius dijepit ke [0, setengah sisi terpendek].
pub fn rounded_clamped(r: D2D_RECT_F, radius: f32) -> D2D1_ROUNDED_RECT {
    let radius = radius
        .min((r.bottom - r.top) / 2.0)
        .min((r.right - r.left) / 2.0)
        .max(0.0);
    rounded(r, radius)
}

/// Lapisan opasitas yang dibatasi ke `bounds` (ruang gambar saat ini): D2D hanya mengalokasikan dan
/// menggabungkan area itu, bukan seluruh target. Dipasangkan dengan `PopLayer`.
///
/// # Safety
/// Harus dipanggil di antara BeginDraw dan EndDraw.
pub unsafe fn push_opacity_in(dc: &ID2D1DeviceContext, alpha: f32, bounds: D2D_RECT_F) {
    dc.PushLayer(
        &D2D1_LAYER_PARAMETERS1 {
            contentBounds: bounds,
            geometricMask: std::mem::ManuallyDrop::new(None),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: Matrix3x2::identity(),
            opacity: alpha.clamp(0.0, 1.0),
            opacityBrush: std::mem::ManuallyDrop::new(None),
            layerOptions: D2D1_LAYER_OPTIONS1_NONE,
        },
        None,
    );
}

/// Teks (glyph ikon) dipertebal: digambar di pusat dan digeser `d` ke empat arah (garis ikon tipis
/// Segoe Fluent Icons jadi lebih tebal secara merata; font ikon tidak punya bobot tebal). Opasitas
/// kuas dihormati: bila < 1, kelimanya digambar penuh di dalam satu lapisan berbatas supaya
/// tumpang-tindih tidak menggelapkan hasil.
///
/// # Safety
/// Harus dipanggil di antara BeginDraw dan EndDraw.
pub unsafe fn draw_text_bold(
    dc: &ID2D1DeviceContext,
    wide: &[u16],
    format: &IDWriteTextFormat,
    r: D2D_RECT_F,
    brush: &ID2D1SolidColorBrush,
    d: f32,
) {
    let mut c = brush.GetColor();
    let alpha = c.a;
    let layered = alpha < 0.995;
    if layered {
        c.a = 1.0;
        brush.SetColor(&c);
        push_opacity_in(
            dc,
            alpha,
            D2D_RECT_F {
                left: r.left - 3.0,
                top: r.top - 3.0,
                right: r.right + 3.0,
                bottom: r.bottom + 3.0,
            },
        );
    }
    for (dx, dy) in [(0.0, 0.0), (d, 0.0), (-d, 0.0), (0.0, d), (0.0, -d)] {
        let shifted = D2D_RECT_F {
            left: r.left + dx,
            top: r.top + dy,
            right: r.right + dx,
            bottom: r.bottom + dy,
        };
        dc.DrawText(
            wide,
            format,
            &shifted,
            brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            DWRITE_MEASURING_MODE_NATURAL,
        );
    }
    if layered {
        dc.PopLayer();
        c.a = alpha;
        brush.SetColor(&c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_is_origin_plus_size() {
        let r = rect(1.0, 2.0, 10.0, 20.0);
        assert_eq!((r.left, r.top, r.right, r.bottom), (1.0, 2.0, 11.0, 22.0));
    }

    #[test]
    fn rounded_keeps_radius_but_clamped_limits_it() {
        let r = rect(0.0, 0.0, 40.0, 10.0);
        assert_eq!(rounded(r, 30.0).radiusX, 30.0);
        assert_eq!(rounded_clamped(r, 30.0).radiusX, 5.0);
        assert_eq!(rounded_clamped(r, -3.0).radiusY, 0.0);
        assert_eq!(rounded_clamped(r, 3.0).radiusY, 3.0);
    }
}
