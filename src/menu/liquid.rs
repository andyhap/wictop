//! Bahan kaca Tahoe dan Golden Gate (resep blur/saturasi untuk host backdrop di `host.rs`) dan kekuatan
//! tepi spekular (`draw::draw_glass_rim`) yang dipakai bersama menu, panel, Pusat Kontrol, dan alert.
//! Clean-room: tampilan saja, tanpa kode, shader, atau aset pihak lain.
//!
//! Dulu menu memakai lapisan tambahan (pita bevel, dispersi warna, gradasi wajah) yang membuat tepi kiri,
//! kanan, dan bawah terlalu berkilau dan berbeda dari panel; lapisan itu dihapus (atas permintaan pemilik)
//! supaya menu dan panel satu bahasa: kaca bening/susu dengan satu tepi spekular tipis. Lebih ringan juga:
//! tidak ada lapisan potong dan gradien tambahan pada tiap paint menu.

use crate::theme::GlassMaterial;

/// Kekuatan lapisan kaca per gaya.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strength {
    /// Kekuatan tepi spekular (`draw_glass_rim`) pada kartu dan modul.
    pub rim: f32,
}

impl Strength {
    /// Tahoe: kaca jernih dengan kilau penuh.
    pub const TAHOE: Strength = Strength { rim: 1.0 };
    /// Golden Gate: kaca susu, tepi lebih lembut.
    pub const GOLDEN_GATE: Strength = Strength { rim: 0.55 };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_looks_have_distinct_glass_recipes() {
        use crate::theme::GlassMaterial::*;
        assert_eq!(Recipe::of(Classic), None);
        let t = Recipe::of(Liquid).unwrap();
        let g = Recipe::of(Frosted).unwrap();
        assert_ne!(t, g);
        // Tahoe jernih: tanpa blur tambahan, saturasi tinggi, kilau penuh.
        assert_eq!(t.blur, 0.0);
        assert!(t.saturation > g.saturation + 0.4);
        // Golden Gate susu: blur dalam, tepi lebih halus.
        assert!(g.blur >= 12.0);
        assert!(g.strength.rim < t.strength.rim);
    }
}
