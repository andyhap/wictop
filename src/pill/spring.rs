//! Damped spring with a closed-form (analytic) solution. Each step computes position and velocity exactly at
//! time `dt`, so the result is the same at any frame rate, and the target may change mid-motion
//! (the current state becomes the new initial condition).
//!
//! Parameters: `period` = undamped oscillation period (seconds), `ratio` = damping ratio
//! (< 1 bounces, >= 1 is treated as critical damping: arrives without overshooting).

#[derive(Clone, Copy, Default)]
pub struct Spring {
    pub x: f32,
    v: f32,
    pub target: f32,
}

/// Distance and velocity considered at rest.
const REST_X: f32 = 0.05;
const REST_V: f32 = 0.5;

impl Spring {
    pub fn at(x: f32) -> Self {
        Self {
            x,
            v: 0.0,
            target: x,
        }
    }

    /// Advances by `dt_ms`; false once at rest (the position is then locked to the target).
    pub fn step(&mut self, dt_ms: f32, period: f32, ratio: f32) -> bool {
        let t = (dt_ms / 1000.0).max(0.0);
        let omega = std::f32::consts::TAU / period.max(1e-3);
        let (offset, v) = solve(self.x - self.target, self.v, omega, ratio.max(0.0), t);
        self.x = self.target + offset;
        self.v = v;
        if offset.abs() < REST_X && v.abs() < REST_V {
            (self.x, self.v) = (self.target, 0.0);
            return false;
        }
        true
    }
}

/// Displacement and velocity `t` seconds after displacement `y0` and velocity `v0`.
fn solve(y0: f32, v0: f32, omega: f32, ratio: f32, t: f32) -> (f32, f32) {
    let decay = (-ratio.min(1.0) * omega * t).exp();
    if ratio < 1.0 {
        // y = e^(-ζωt) (a cos ωd t + b sin ωd t)
        let wd = omega * (1.0 - ratio * ratio).sqrt();
        let k = ratio * omega;
        let (a, b) = (y0, (v0 + k * y0) / wd);
        let (sin, cos) = (wd * t).sin_cos();
        let y = decay * (a * cos + b * sin);
        let v = decay * ((b * wd - k * a) * cos - (a * wd + k * b) * sin);
        (y, v)
    } else {
        // y = (a + b t) e^(-ωt)
        let (a, b) = (y0, v0 + omega * y0);
        let y = (a + b * t) * decay;
        let v = (b - omega * (a + b * t)) * decay;
        (y, v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settles_on_target() {
        let mut s = Spring::at(112.0);
        s.target = 320.0;
        let mut frames = 0;
        while s.step(16.0, 0.5, 0.64) {
            frames += 1;
            assert!(frames < 200, "pegas tidak pernah diam");
        }
        assert_eq!(s.x, 320.0);
    }

    #[test]
    fn frame_rate_does_not_change_the_path() {
        let (mut coarse, mut fine) = (Spring::at(0.0), Spring::at(0.0));
        coarse.target = 100.0;
        fine.target = 100.0;
        for _ in 0..10 {
            coarse.step(32.0, 0.5, 0.64);
            for _ in 0..4 {
                fine.step(8.0, 0.5, 0.64);
            }
            assert!(
                (coarse.x - fine.x).abs() < 0.01,
                "{} vs {}",
                coarse.x,
                fine.x
            );
        }
    }

    #[test]
    fn underdamped_overshoots_critical_does_not() {
        let peak = |ratio: f32| {
            let mut s = Spring::at(0.0);
            s.target = 100.0;
            let mut max = 0.0f32;
            while s.step(4.0, 0.5, ratio) {
                max = max.max(s.x);
            }
            max
        };
        assert!(peak(0.5) > 101.0);
        assert!(peak(1.0) <= 100.0 + REST_X);
        assert!(peak(1.5) <= 100.0 + REST_X);
    }
}
