//! Shared design tokens: radii, status colors and the panel font scale. The values here are the ones the UI
//! uses; change numbers here, don't write literals elsewhere.
//!
//! Top-level module (not under `menu/`) because Settings, About and the bar panels use it too. Text opacity
//! stays in `theme.rs` (`secondary_alpha`, `PanelLook`), not duplicated.

use crate::config::Rgb;

// Radii (dp)

/// Controls in Settings/About (buttons, fields, segments).
pub const CTRL_R: f32 = 7.0;
/// Cards in Settings/About.
pub const CARD_R: f32 = 10.0;
/// Base panel (Battery, Sound, Weather, Wi-Fi, Bluetooth, AI Usage, ...). Clamped to the look's minimum by
/// `menu::panel::effective_radius`.
pub const PANEL_R: f32 = 12.0;
/// Notification Center.
pub const PANEL_LG_R: f32 = 16.0;
/// Control Center.
pub const PANEL_XL_R: f32 = 18.0;
/// Panel row hover highlight. (Dialog controls use `CTRL_R` = 7; the 1 dp difference is intentional.)
pub const HOVER_R: f32 = 6.0;

// Status colors

/// Danger/critical (system red).
pub const DANGER: Rgb = Rgb(255, 69, 58);
/// Warning (system orange).
pub const WARN: Rgb = Rgb(255, 159, 10);

// Bar icons

/// Stroke width of the bar's vector icons (Control Center, AI, Wi-Fi). Battery (dim 1.0 outline, shape of
/// the casing) and item highlight edges (0.8) play other roles and don't use it.
pub const ICON_STROKE: f32 = 1.5;

// Disabled

/// Opacity of disabled text/icons/controls (all surfaces). Disabled also means no hover/press and no hit
/// (the cursor stays an arrow).
pub const DISABLED_ALPHA: f32 = 0.35;

/// (ink, alpha) color for disabled text/icons.
pub fn disabled(ink: Rgb) -> (Rgb, f32) {
    (ink, DISABLED_ALPHA)
}

// Panel font scale (pt, derived from the base menu size)

/// Floor for secondary text size in panels (pt); no secondary text is smaller.
pub const MIN_SECONDARY_PT: f32 = 11.5;

/// Base size (row content) from the configured font size.
pub fn body(font_size: f32) -> f32 {
    font_size.clamp(9.0, 20.0)
}
/// Panel title.
pub fn title(base: f32) -> f32 {
    (base + 0.5).clamp(11.0, 20.0)
}
/// Secondary text (subtitles, buttons, tile titles).
pub fn secondary(base: f32) -> f32 {
    (base - 1.0).max(MIN_SECONDARY_PT)
}
/// Smallest caption text (group headers, sub-tiles).
pub fn caption(base: f32) -> f32 {
    (base - 1.5).max(MIN_SECONDARY_PT)
}
/// Bold text in the center tile.
pub fn emphasis(base: f32) -> f32 {
    (base + 3.0).clamp(14.0, 22.0)
}
/// Section title.
pub fn heading(base: f32) -> f32 {
    (base + 1.0).clamp(12.0, 22.0)
}
/// Large section title.
pub fn heading_large(base: f32) -> f32 {
    (base + 3.0).clamp(13.0, 24.0)
}
/// Large statistic number.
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
