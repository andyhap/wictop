//! Volume icon and mouse wheel. Pure logic; data from `system::audio`.

/// Speaker icon in the bar.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Speaker {
    #[default]
    Muted,
    /// Number of waves, 0..=3.
    Waves(u8),
}

pub fn speaker(level: f32, muted: bool) -> Speaker {
    if muted {
        return Speaker::Muted;
    }
    Speaker::Waves(match level * 100.0 {
        l if l < 1.0 => 0,
        l if l < 34.0 => 1,
        l if l < 67.0 => 2,
        _ => 3,
    })
}

/// Segoe Fluent Icons glyph.
pub fn glyph(s: Speaker) -> &'static str {
    match s {
        Speaker::Muted => "\u{E74F}",
        Speaker::Waves(0) => "\u{E992}",
        Speaker::Waves(1) => "\u{E993}",
        Speaker::Waves(2) => "\u{E994}",
        Speaker::Waves(_) => "\u{E995}",
    }
}

/// One wheel notch = 120. Touchpads send small fractions, so they are accumulated first.
#[derive(Default)]
pub struct Wheel(i32);

impl Wheel {
    /// Signed number of full notches accumulated.
    pub fn add(&mut self, delta: i32) -> i32 {
        self.0 += delta;
        let notches = self.0 / 120;
        self.0 -= notches * 120;
        notches
    }
}

/// Volume step per notch.
pub fn step(fine: bool) -> f32 {
    if fine {
        0.01
    } else {
        0.04
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thresholds() {
        assert_eq!(speaker(0.5, true), Speaker::Muted);
        assert_eq!(speaker(0.0, false), Speaker::Waves(0));
        assert_eq!(speaker(0.009, false), Speaker::Waves(0));
        assert_eq!(speaker(0.01, false), Speaker::Waves(1));
        assert_eq!(speaker(0.339, false), Speaker::Waves(1));
        assert_eq!(speaker(0.34, false), Speaker::Waves(2));
        assert_eq!(speaker(0.669, false), Speaker::Waves(2));
        assert_eq!(speaker(0.67, false), Speaker::Waves(3));
        assert_eq!(speaker(1.0, false), Speaker::Waves(3));
    }

    #[test]
    fn wheel_accumulates() {
        let mut w = Wheel::default();
        assert_eq!(w.add(40), 0);
        assert_eq!(w.add(40), 0);
        assert_eq!(w.add(40), 1);
        assert_eq!(w.add(-240), -2);
        assert_eq!(w.add(-100), 0);
        assert_eq!(w.add(100), 0);
        assert_eq!(w.add(360), 3);
    }
}
