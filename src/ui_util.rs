//! Pembantu gambar kecil yang dipakai bersama: persegi dan persegi membulat Direct2D.
//!
//! Dua varian `rounded` sengaja dipertahankan karena semantiknya berbeda: `rounded` memakai radius
//! apa adanya (kartu Settings/About/alert), `rounded_clamped` menjepit radius ke setengah sisi
//! terpendek (bar, menu, panel, pill) supaya bentuk kecil tidak menjadi cacat.

use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::D2D1_ROUNDED_RECT;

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
