//! Clear and Frosted glass material (blur/saturation recipe for the host backdrop in `host.rs`) and the
//! specular edge strength (`draw::draw_glass_rim`) shared by menus, panels, Control Center, and alerts.
//! Clean-room: appearance only, no third-party code, shaders, or assets.
//!
//! Extra menu layers (bevel band, color dispersion, face gradient) are left out on purpose: they made
//! the left, right, and bottom edges too shiny and unlike the panels. Menus and panels share one
//! language (clear or milky glass with one thin specular edge), and each menu paint costs less.

use crate::theme::GlassMaterial;

/// Glass layer strength per look.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strength {
    /// Specular edge strength (`draw_glass_rim`) on cards and modules.
    pub rim: f32,
}

impl Strength {
    /// Clear: clear glass with full shine.
    pub const CLEAR: Strength = Strength { rim: 1.0 };
    /// Frosted: milky glass, softer edge.
    pub const FROSTED: Strength = Strength { rim: 0.55 };
}

/// Glass recipe per material: extra blur on top of the DWM blur, saturation, and layer strength.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Recipe {
    /// Extra Gaussian blur deviation (0 = DWM blur only, clear glass).
    pub blur: f32,
    /// Saturation of the backdrop behind the glass (1 = unchanged).
    pub saturation: f32,
    pub strength: Strength,
}

impl Recipe {
    /// `None` for Classic (plain DWM acrylic, no glass layer).
    pub fn of(material: GlassMaterial) -> Option<Recipe> {
        match material {
            GlassMaterial::Classic => None,
            // Clear: transparent and vivid (high saturation), no extra blur.
            GlassMaterial::Clear => Some(Recipe {
                blur: 0.0,
                saturation: 1.65,
                strength: Strength::CLEAR,
            }),
            // Frosted: milky; deep blur, muted backdrop colors.
            GlassMaterial::Frosted => Some(Recipe {
                blur: 18.0,
                saturation: 1.05,
                strength: Strength::FROSTED,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_looks_have_distinct_glass_recipes() {
        use crate::theme::GlassMaterial::*;
        assert_eq!(Recipe::of(Classic), None);
        let t = Recipe::of(Clear).unwrap();
        let g = Recipe::of(Frosted).unwrap();
        assert_ne!(t, g);
        // Clear: no extra blur, high saturation, full shine.
        assert_eq!(t.blur, 0.0);
        assert!(t.saturation > g.saturation + 0.4);
        // Frosted: deep blur, softer edge.
        assert!(g.blur >= 12.0);
        assert!(g.strength.rim < t.strength.rim);
    }
}
