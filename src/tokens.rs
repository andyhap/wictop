//! Token desain bersama: radius, warna status, dan skala font panel. Nilai di sini adalah nilai
//! yang dipakai tampilan; ganti angkanya di sini, jangan menulis literal di tempat lain.
//!
//! Lokasi: modul tingkat atas (bukan di `menu/`) karena dipakai juga oleh Settings, About, dan
//! panel bar. Opasitas teks tetap di `theme.rs` (`secondary_alpha`, `PanelLook`), tidak digandakan.

use crate::config::Rgb;

// ---- Radius (dp) ----

/// Kontrol di Settings/About (tombol, kolom, segmen).
pub const CTRL_R: f32 = 7.0;
/// Kartu di Settings/About.
pub const CARD_R: f32 = 10.0;
/// Panel dasar (Baterai, Suara, Cuaca, Wi-Fi, Bluetooth, AI Usage, ...). Dijepit ke minimum gaya
/// lewat `menu::panel::effective_radius`.
pub const PANEL_R: f32 = 12.0;
/// Pusat Notifikasi.
pub const PANEL_LG_R: f32 = 16.0;
/// Pusat Kontrol.
pub const PANEL_XL_R: f32 = 18.0;
/// Sorotan hover baris panel. (Kontrol dialog memakai `CTRL_R` = 7; selisih 1 dp sengaja dibiarkan.)
pub const HOVER_R: f32 = 6.0;

// ---- Warna status ----

/// Bahaya/kritis (merah sistem).
pub const DANGER: Rgb = Rgb(255, 69, 58);
/// Peringatan (oranye sistem).
pub const WARN: Rgb = Rgb(255, 159, 10);

// ---- Ikon bar ----

/// Tebal garis ikon vektor bar (Control Center, AI, Wi-Fi). Baterai (garis tepi 1.0 redup, bentuk
/// wadah) dan tepi sorotan item (0.8) berperan lain dan tidak memakainya.
pub const ICON_STROKE: f32 = 1.5;

// ---- Disabled ----

/// Opasitas teks/ikon/kontrol yang nonaktif (semua permukaan). Nonaktif juga berarti tanpa
/// hover/tekan dan tanpa hit (kursor tetap panah).
pub const DISABLED_ALPHA: f32 = 0.35;

/// Warna (ink, alpha) untuk teks/ikon nonaktif.
pub fn disabled(ink: Rgb) -> (Rgb, f32) {
    (ink, DISABLED_ALPHA)
}

// ---- Skala font panel (pt, dihitung dari ukuran dasar menu) ----

/// Lantai ukuran font teks sekunder di panel (pt); tidak ada teks sekunder yang lebih kecil.
pub const MIN_SECONDARY_PT: f32 = 11.5;

/// Ukuran dasar (isi baris) dari ukuran font yang dikonfigurasi.
pub fn body(font_size: f32) -> f32 {
    font_size.clamp(9.0, 20.0)
}
/// Judul panel.
pub fn title(base: f32) -> f32 {
    (base + 0.5).clamp(11.0, 20.0)
}
/// Teks sekunder (subjudul, tombol, judul tile).
pub fn secondary(base: f32) -> f32 {
    (base - 1.0).max(MIN_SECONDARY_PT)
}
/// Teks keterangan terkecil (header grup, sub-tile).
pub fn caption(base: f32) -> f32 {
    (base - 1.5).max(MIN_SECONDARY_PT)
}
/// Teks tebal di tile tengah.
pub fn emphasis(base: f32) -> f32 {
    (base + 3.0).clamp(14.0, 22.0)
}
/// Judul bagian.
pub fn heading(base: f32) -> f32 {
    (base + 1.0).clamp(12.0, 22.0)
}
/// Judul bagian besar.
pub fn heading_large(base: f32) -> f32 {
    (base + 3.0).clamp(13.0, 24.0)
}
/// Angka statistik besar.
pub fn stat(base: f32) -> f32 {
    (base + 7.0).clamp(16.0, 28.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secondary_sizes_never_below_floor() {
        for font in [0.0_f32, 9.0, 11.0, 13.0, 16.0, 30.0] {
            let b = body(font);
            assert!((9.0..=20.0).contains(&b));
            assert!(secondary(b) >= MIN_SECONDARY_PT);
            assert!(caption(b) >= MIN_SECONDARY_PT);
        }
    }

    #[test]
    fn font_scale_keeps_current_values_at_default_13() {
        let b = body(13.0);
        assert_eq!(title(b), 13.5);
        assert_eq!(secondary(b), 12.0);
        assert_eq!(caption(b), 11.5);
        assert_eq!(emphasis(b), 16.0);
        assert_eq!(heading(b), 14.0);
        assert_eq!(heading_large(b), 16.0);
        assert_eq!(stat(b), 20.0);
    }

    #[test]
    fn disabled_policy_is_dimmer_than_secondary_text() {
        let (c, a) = disabled(Rgb(10, 20, 30));
        assert_eq!((c.0, c.1, c.2), (10, 20, 30));
        assert_eq!(a, DISABLED_ALPHA);
        assert!((0.3..=0.4).contains(&a));
    }

    #[test]
    fn radii_are_ordered_and_status_colors_fixed() {
        const { assert!(HOVER_R < CTRL_R && CTRL_R < CARD_R && CARD_R < PANEL_R) };
        const { assert!(PANEL_R < PANEL_LG_R && PANEL_LG_R < PANEL_XL_R) };
        assert_eq!((DANGER.0, DANGER.1, DANGER.2), (255, 69, 58));
        assert_eq!((WARN.0, WARN.1, WARN.2), (255, 159, 10));
    }
}
