//! Small shared drawing helpers: Direct2D rectangles and rounded rectangles.
//!
//! The two `rounded` variants are deliberate because their semantics differ: `rounded` uses the radius as is
//! (Settings/About/alert cards), `rounded_clamped` clamps it to half the shortest side (bar, menus, panels,
//! pill) so small shapes don't break.

use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_LAYER_OPTIONS1_NONE, D2D1_LAYER_PARAMETERS1,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{IDWriteTextFormat, DWRITE_MEASURING_MODE_NATURAL};
use windows_numerics::Matrix3x2;

/// Rectangle from top-left corner and size.
pub fn rect(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

/// Rounded rectangle with the radius as given.
pub fn rounded(r: D2D_RECT_F, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: r,
        radiusX: radius,
        radiusY: radius,
    }
}

/// Rounded rectangle; radius clamped to [0, half the shortest side].
pub fn rounded_clamped(r: D2D_RECT_F, radius: f32) -> D2D1_ROUNDED_RECT {
    let radius = radius
        .min((r.bottom - r.top) / 2.0)
        .min((r.right - r.left) / 2.0)
        .max(0.0);
    rounded(r, radius)
}

/// Opacity layer limited to `bounds` (current drawing space): D2D allocates and composites only that area,
/// not the whole target. Pair with `PopLayer`.
///
/// # Safety
/// Must be called between BeginDraw and EndDraw.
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

/// Text (icon glyph) made bolder: drawn centered and offset by `d` in four directions (thickens the thin
/// lines of Segoe Fluent Icons evenly; the icon font has no bold weight). Brush opacity is respected: below
/// 1, all five are drawn fully inside one bounded layer so overlaps don't darken the result.
///
/// # Safety
/// Must be called between BeginDraw and EndDraw.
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
