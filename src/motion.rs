//! Kurva gerak bersama: durasi, easing, dan pegas per tema (lihat
//! docs/animasi.md). Animasi Composition memakai `Motion` sebagai keyframe (dijalankan DWM pada
//! refresh rate layar); animasi CPU memakai fungsi yang sama dengan waktu nyata dari `frame`.

use crate::theme::GlassMaterial;

/// Kurva waktu 0..1 -> 0..1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    /// cubic-bezier CSS (x1, y1, x2, y2).
    Bezier(f32, f32, f32, f32),
    /// Pegas teredam (response detik, damping ratio); nilai dicuplik per keyframe.
    Spring(f32, f32),
}

/// "ease" CSS.
pub const EASE: Curve = Curve::Bezier(0.25, 0.1, 0.25, 1.0);
pub const EASE_OUT: Curve = Curve::Bezier(0.0, 0.0, 0.58, 1.0);
pub const EASE_IN_OUT: Curve = Curve::Bezier(0.42, 0.0, 0.58, 1.0);
/// 1 - (1 - u)^2 tepat sebagai cubic-bezier.
pub const OUT_QUAD: Curve = Curve::Bezier(1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0, 1.0);
/// Hampiran out-expo (1 - 2^(-10u)) sebagai cubic-bezier.
pub const OUT_EXPO: Curve = Curve::Bezier(0.16, 1.0, 0.3, 1.0);

/// Satu tahap: dari `from` ke 1 (masuk) atau dari 1 ke `to` (keluar), selama `ms`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Track {
    pub ms: u32,
    pub curve: Curve,
}

/// Gerak buka/tutup satu permukaan (menu, panel, Pusat Kontrol).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
    pub fade_in: Track,
    /// Skala awal saat buka.
    pub scale_from: f32,
    pub scale_in: Track,
    /// Opasitas tutup = 1 - curve(u).
    pub fade_out: Track,
    /// Skala akhir saat tutup; skala = 1 - (1 - scale_to) * curve(u), selama `fade_out.ms`.
    pub scale_to: f32,
    pub scale_out: Curve,
}

impl Motion {
    /// Panel dan menu: Sequoia (pegas 96% -> 100%) atau Liquid Glass Tahoe/Golden Gate
    /// (fade 80 ms, 98% -> 100% out-expo).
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

    /// Pusat Kontrol Tahoe/Golden Gate: lahir 95% dan tumbuh ~100 ms; wadah memudar cepat (100 ms) karena
    /// ubinnya sendiri muncul berurutan (`widgets::stagger_plan`);
    /// tutup 220 ms menyusut ke 88%.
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

/// Pegas teredam standar dari 0 ke 1 (osilator harmonik, `response` = periode tak teredam).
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

/// cubic-bezier pada waktu `u` (0..1): cari parameter dari x (Newton, cadangan bisection).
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
    /// Nilai kurva pada `ms` milidetik dari total `total_ms`.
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

/// Umur cache pembacaan "Tampilkan animasi di Windows" (ms). Query SPI dibaca ulang paling sering
/// sekali per detik; tanpa timer atau polling: hanya dibaca saat ada yang bertanya.
const REDUCED_TTL_MS: u64 = 1000;

/// Kebijakan cache murni: apakah nilai tersimpan (dibaca di `at`) masih berlaku pada `now`?
fn cache_fresh(at: Option<u64>, now: u64, ttl: u64) -> bool {
    at.is_some_and(|t| now.saturating_sub(t) < ttl)
}

/// Windows meminta animasi dimatikan ("Tampilkan animasi di Windows" off)? Satu-satunya pembaca
/// SPI_GETCLIENTAREAANIMATION; semua animasi (bar, pill, panel, menu, Settings, Hello) memakainya.
pub fn reduced() -> bool {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    // 0 = belum pernah dibaca (GetTickCount64 selalu > 0 setelah boot).
    static READ_AT: AtomicU64 = AtomicU64::new(0);
    static VALUE: AtomicBool = AtomicBool::new(false);
    // SAFETY: tanpa prasyarat.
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
    // SAFETY: SPI_GETCLIENTAREAANIMATION menulis satu BOOL (4 byte).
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
        // Jam mundur tidak membuat cache basi selamanya valid-salah: dianggap segar.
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
        // Teredam kurang: sempat melewati 1.
        assert!((0..50).any(|i| spring(i as f32 * 0.01, 0.30, 0.78) > 1.0));
        assert_eq!(Curve::Spring(0.30, 0.78).at(520.0, 520), 1.0);
    }

    #[test]
    fn panel_motion_per_look() {
        let s = Motion::panel(GlassMaterial::Classic);
        assert_eq!(s.scale_in.ms, 520);
        assert_eq!(s.fade_out.ms, 150);
        let t = Motion::panel(GlassMaterial::Liquid);
        assert_eq!(t, Motion::panel(GlassMaterial::Frosted));
        assert_eq!(t.scale_in.ms, 300);
        assert_eq!(t.fade_out.ms, 120);
        assert_eq!(Motion::control_center().scale_to, 0.88);
    }
}
