//! Shared motion curves: durations, easing and springs per look (see docs/animasi.md). Composition
//! animations use `Motion` as keyframes (run by DWM at the display refresh rate); CPU animations use the
//! same functions with real time from `frame`.

use crate::theme::GlassMaterial;

/// Time curve 0..1 -> 0..1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    /// CSS cubic-bezier (x1, y1, x2, y2).
    Bezier(f32, f32, f32, f32),
    /// Damped spring (response in seconds, damping ratio); sampled per keyframe.
    Spring(f32, f32),
}

/// CSS "ease".
pub const EASE: Curve = Curve::Bezier(0.25, 0.1, 0.25, 1.0);
pub const EASE_OUT: Curve = Curve::Bezier(0.0, 0.0, 0.58, 1.0);
pub const EASE_IN_OUT: Curve = Curve::Bezier(0.42, 0.0, 0.58, 1.0);
/// 1 - (1 - u)^2 exactly, as a cubic-bezier.
pub const OUT_QUAD: Curve = Curve::Bezier(1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0, 1.0);
/// Out-expo (1 - 2^(-10u)) approximated as a cubic-bezier.
pub const OUT_EXPO: Curve = Curve::Bezier(0.16, 1.0, 0.3, 1.0);

/// One stage: from `from` to 1 (enter) or from 1 to `to` (exit), over `ms`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Track {
    pub ms: u32,
    pub curve: Curve,
}

/// Open/close motion of one surface (menu, panel, Control Center).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
    pub fade_in: Track,
    /// Initial scale on open.
    pub scale_from: f32,
    pub scale_in: Track,
    /// Closing opacity = 1 - curve(u).
    pub fade_out: Track,
    /// Final scale on close; scale = 1 - (1 - scale_to) * curve(u), over `fade_out.ms`.
    pub scale_to: f32,
    pub scale_out: Curve,
}

impl Motion {
    /// Panels and menus: Classic (spring 96% -> 100%) or the glass looks Clear/Frosted
    /// (80 ms fade, 98% -> 100% out-expo).
    pub fn panel(glass: GlassMaterial) -> Self {
        match glass {
            GlassMaterial::Classic => Self {
                fade_in: Track {
                    ms: 180,
                    curve: EASE,
                },
                scale_from: 0.96,
                scale_in: Track {
                    ms: 520,
                    curve: Curve::Spring(0.30, 0.78),
                },
                fade_out: Track {
                    ms: 150,
                    curve: OUT_QUAD,
                },
                scale_to: 0.96,
                scale_out: OUT_QUAD,
            },
            _ => Self {
                fade_in: Track {
                    ms: 80,
                    curve: EASE_OUT,
                },
                scale_from: 0.98,
                scale_in: Track {
                    ms: 300,
                    curve: OUT_EXPO,
                },
                fade_out: Track {
                    ms: 120,
                    curve: EASE_OUT,
                },
                scale_to: 0.98,
                scale_out: EASE,
            },
        }
    }

    /// Clear/Frosted Control Center: starts at 95% and grows in ~100 ms; the container fades quickly (100 ms)
    /// because its tiles appear one after another themselves (`widgets::stagger_plan`); closes in 220 ms,
    /// shrinking to 88%.
    pub fn control_center() -> Self {
        Self {
            fade_in: Track {
                ms: 100,
                curve: EASE_OUT,
            },
            scale_from: 0.95,
            scale_in: Track {
                ms: 100,
                curve: Curve::Bezier(0.2, 0.9, 0.3, 1.0),
            },
            fade_out: Track {
                ms: 220,
                curve: EASE,
            },
            scale_to: 0.88,
            scale_out: EASE_IN_OUT,
        }
    }
}

/// Standard damped spring from 0 to 1 (harmonic oscillator, `response` = undamped period).
pub fn spring(t: f32, response: f32, damping: f32) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    let w = std::f32::consts::TAU / response.max(1e-3);
    if damping >= 1.0 {
        return 1.0 - (1.0 + w * t) * (-w * t).exp();
    }
    let wd = w * (1.0 - damping * damping).sqrt();
    1.0 - (-damping * w * t).exp() * ((wd * t).cos() + damping * w / wd * (wd * t).sin())
}

/// cubic-bezier at time `u` (0..1): solves the parameter from x (Newton, bisection fallback).
pub fn bezier(u: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    let coord = |s: f32, a: f32, b: f32| {
        let m = 1.0 - s;
        3.0 * m * m * s * a + 3.0 * m * s * s * b + s * s * s
    };
    let slope = |s: f32, a: f32, b: f32| {
        let m = 1.0 - s;
        3.0 * m * m * a + 6.0 * m * s * (b - a) + 3.0 * s * s * (1.0 - b)
    };
    let mut s = u;
    for _ in 0..8 {
        let err = coord(s, x1, x2) - u;
        if err.abs() < 1e-5 {
            return coord(s, y1, y2);
        }
        let d = slope(s, x1, x2);
        if d.abs() < 1e-6 {
            break;
        }
        s = (s - err / d).clamp(0.0, 1.0);
    }
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..30 {
        s = (lo + hi) * 0.5;
        if coord(s, x1, x2) < u {
            lo = s;
        } else {
            hi = s;
        }
    }
    coord(s, y1, y2)
}

impl Curve {
    /// Curve value at `ms` milliseconds out of `total_ms`.
    pub fn at(self, ms: f32, total_ms: u32) -> f32 {
        let u = (ms / total_ms.max(1) as f32).clamp(0.0, 1.0);
        match self {
            Curve::Bezier(x1, y1, x2, y2) => bezier(u, x1, y1, x2, y2),
            Curve::Spring(response, damping) => {
                if u >= 1.0 {
                    1.0
                } else {
                    spring(ms / 1000.0, response, damping)
                }
            }
        }
    }
}

/// Cache lifetime of the Windows "Show animations" reading (ms). The SPI query is re-read at most once a
/// second; no timer or polling: it is read only when someone asks.
const REDUCED_TTL_MS: u64 = 1000;

/// Pure cache policy: is the value stored at `at` still valid at `now`?
fn cache_fresh(at: Option<u64>, now: u64, ttl: u64) -> bool {
    at.is_some_and(|t| now.saturating_sub(t) < ttl)
}

/// Does Windows ask for animations to be off ("Show animations in Windows" off)? The only reader of
/// SPI_GETCLIENTAREAANIMATION; every animation (bar, pill, panel, menu, Settings, Hello) uses it.
pub fn reduced() -> bool {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    // 0 = never read (GetTickCount64 is always > 0 after boot).
    static READ_AT: AtomicU64 = AtomicU64::new(0);
    static VALUE: AtomicBool = AtomicBool::new(false);
    // SAFETY: no preconditions.
    let now = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() };
    let at = READ_AT.load(Ordering::Relaxed);
    if cache_fresh((at != 0).then_some(at), now, REDUCED_TTL_MS) {
        return VALUE.load(Ordering::Relaxed);
    }
    let value = read_reduced();
    VALUE.store(value, Ordering::Relaxed);
    READ_AT.store(now.max(1), Ordering::Relaxed);
    value
}

fn read_reduced() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };
    let mut on: i32 = 1;
    // SAFETY: SPI_GETCLIENTAREAANIMATION writes one BOOL (4 bytes).
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut on as *mut i32 as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    read.is_ok() && on == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reduced_cache_policy() {
        assert!(!cache_fresh(None, 5000, 1000));
        assert!(cache_fresh(Some(5000), 5000, 1000));
        assert!(cache_fresh(Some(5000), 5999, 1000));
        assert!(!cache_fresh(Some(5000), 6000, 1000));
        // A clock going backwards doesn't expire the cache: it counts as fresh.
        assert!(cache_fresh(Some(5000), 4000, 1000));
    }

    #[test]
    fn bezier_ends_and_linear() {
        assert!(bezier(0.0, 0.25, 0.1, 0.25, 1.0).abs() < 1e-4);
        assert!((bezier(1.0, 0.25, 0.1, 0.25, 1.0) - 1.0).abs() < 1e-4);
        assert!((bezier(0.3, 1.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0) - 0.3).abs() < 1e-3);
    }

    #[test]
    fn out_quad_is_exact() {
        for i in 0..=10 {
            let u = i as f32 / 10.0;
            let want = 1.0 - (1.0 - u) * (1.0 - u);
            assert!((OUT_QUAD.at(u * 100.0, 100) - want).abs() < 1e-3, "u={u}");
        }
    }

    #[test]
    fn spring_settles() {
        assert_eq!(spring(0.0, 0.3, 0.78), 0.0);
        assert!((spring(0.52, 0.30, 0.78) - 1.0).abs() < 0.01);
        // Underdamped: overshoots 1.
        assert!((0..50).any(|i| spring(i as f32 * 0.01, 0.30, 0.78) > 1.0));
        assert_eq!(Curve::Spring(0.30, 0.78).at(520.0, 520), 1.0);
    }

    #[test]
    fn panel_motion_per_look() {
        let s = Motion::panel(GlassMaterial::Classic);
        assert_eq!(s.scale_in.ms, 520);
        assert_eq!(s.fade_out.ms, 150);
        let t = Motion::panel(GlassMaterial::Clear);
        assert_eq!(t, Motion::panel(GlassMaterial::Frosted));
        assert_eq!(t.scale_in.ms, 300);
        assert_eq!(t.fade_out.ms, 120);
        assert_eq!(Motion::control_center().scale_to, 0.88);
    }
}
