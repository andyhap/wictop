//! Pure animation logic for the Notification Center panel contents (no Win32): the staggered entrance
//! schedule, transitions when rows change (slide, exit, enter), and whether a refresh needs a redraw.
//! Time is always in frame-clock milliseconds (`frame::now_ms`); the painter only reads `RowFx`.

use std::collections::HashMap;

/// Start offset between rows when the panel opens.
pub const ENTER_STEP_MS: f64 = 28.0;
/// Maximum number of rows staggered in sequence (the rest follow the last staggered one).
const ENTER_MAX_STAGGER_ROWS: usize = 7;
pub const ENTER_MS: f64 = 220.0;
/// Entering rows rise from this far below (pt).
pub const ENTER_RISE: f32 = 8.0;
pub const MOVE_MS: f64 = 200.0;
pub const LEAVE_MS: f64 = 160.0;
/// A removed card slides this far to the right (pt) while fading.
pub const LEAVE_SLIDE: f32 = 36.0;
/// Delay between cards when several leave at once (Clear).
pub const LEAVE_STEP_MS: f64 = 30.0;
/// Total stagger (ms) allowed between the first and last row in a page transition; with many rows the
/// per-row step shrinks so the animation does not stretch.
pub const STAGGER_TOTAL_MS: f64 = 240.0;

/// Effective step between rows for `n` staggered rows: `step` if the total fits in `STAGGER_TOTAL_MS`,
/// otherwise smaller.
pub fn stagger_step(step: f64, n: usize) -> f64 {
    if n <= 1 {
        step
    } else {
        step.min(STAGGER_TOTAL_MS / (n - 1) as f64)
    }
}
/// Rows below a leaving card start moving up after this delay.
pub const CLOSE_GAP_MS: f64 = 80.0;
/// Press feedback: time to reach and to release a full press.
pub const PRESS_MS: f64 = 90.0;

/// Draw effect of one row: offset (pt) and opacity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowFx {
    pub dx: f32,
    pub dy: f32,
    pub alpha: f32,
    /// Scale 1.0 = normal (PIN code, connected checkmark).
    pub scale: f32,
}

impl RowFx {
    pub const NONE: RowFx = RowFx {
        dx: 0.0,
        dy: 0.0,
        alpha: 1.0,
        scale: 1.0,
    };

    pub fn is_none(&self) -> bool {
        self.dx == 0.0 && self.dy == 0.0 && self.alpha >= 1.0 && self.scale == 1.0
    }
}

/// Cubic ease-out, t in 0..=1.
pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Raw progress 0..=1 for a `delay` and a duration `dur`.
pub fn progress(elapsed: f64, delay: f64, dur: f64) -> f32 {
    (((elapsed - delay) / dur.max(1.0)).clamp(0.0, 1.0)) as f32
}

/// Schedule of one row in the current spec: starts at `dy0`/`alpha0` and settles to rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowAnim {
    pub delay: f64,
    pub dur: f64,
    pub dy0: f32,
    pub alpha0: f32,
    /// Initial horizontal offset (pt); goes to 0.
    pub dx0: f32,
    /// Initial scale; goes to 1.0.
    pub scale0: f32,
    /// Horizontal shake (amplitude in pt, 0 = none) that runs for SHAKE_MS from `delay_shake`.
    pub shake: f32,
    pub delay_shake: f64,
}

impl RowAnim {
    /// A row at rest (no effect).
    pub const STILL: RowAnim = RowAnim {
        delay: 0.0,
        dur: 1.0,
        dy0: 0.0,
        alpha0: 1.0,
        dx0: 0.0,
        scale0: 1.0,
        shake: 0.0,
        delay_shake: 0.0,
    };

    pub fn fx(&self, elapsed: f64) -> RowFx {
        let p = ease_out(progress(elapsed, self.delay, self.dur));
        let wiggle = if self.shake > 0.0 {
            self.shake * shake_wave(elapsed - self.delay_shake)
        } else {
            0.0
        };
        RowFx {
            dx: self.dx0 * (1.0 - p) + wiggle,
            dy: self.dy0 * (1.0 - p),
            alpha: self.alpha0 + (1.0 - self.alpha0) * p,
            scale: self.scale0 + (1.0 - self.scale0) * p,
        }
    }

    pub fn end(&self) -> f64 {
        let e = self.delay + self.dur;
        if self.shake > 0.0 {
            e.max(self.delay_shake + SHAKE_MS)
        } else {
            e
        }
    }

    /// No effect at all (no redraw needed).
    pub fn is_still(&self) -> bool {
        self.dy0 == 0.0
            && self.dx0 == 0.0
            && self.alpha0 >= 1.0
            && self.scale0 == 1.0
            && self.shake == 0.0
    }
}

/// Shake: 2 decaying sine cycles with amplitude 1 (multiply by `SHAKE_AMP`).
pub fn shake_wave(t_ms: f64) -> f32 {
    if !(0.0..SHAKE_MS).contains(&t_ms) {
        return 0.0;
    }
    let t = (t_ms / SHAKE_MS) as f32;
    (t * std::f32::consts::TAU * SHAKE_CYCLES).sin() * (1.0 - t)
}

/// Panel screen (mode) change: old content leaves, new content enters from the opposite side.
pub const SCREEN_OUT_MS: f64 = 110.0;
pub const SCREEN_IN_MS: f64 = 170.0;
/// New content starts slightly before the old one is gone (total <= 250 ms).
pub const SCREEN_IN_DELAY: f64 = 80.0;
pub const SCREEN_OUT_SLIDE: f32 = 6.0;
pub const SCREEN_IN_SLIDE: f32 = 8.0;
pub const SHAKE_AMP: f32 = 4.0;
pub const SHAKE_MS: f64 = 220.0;
pub const SHAKE_CYCLES: f32 = 2.0;
/// Shake start when it coincides with a screen change (keeps the total <= 250 ms).
pub const SHAKE_DELAY_WITH_SCREEN: f64 = 30.0;
pub const FOCUS_FADE_MS: f64 = 120.0;
pub const BTN_FADE_MS: f64 = 100.0;
pub const POP_MS: f64 = 160.0;
pub const POP_FROM: f32 = 0.8;
pub const CODE_FROM: f32 = 0.96;
/// The card height changes smoothly over this time (same as the whole screen transition).
pub const CARD_MS: f64 = 250.0;

/// Visible card height `elapsed` ms after a change from `from` to `to` (pixels): cubic ease-out,
/// monotonic, exactly `from` at the start and `to` at the end.
pub fn card_height(from: f32, to: f32, elapsed: f64) -> f32 {
    from + (to - from) * ease_out(progress(elapsed, 0.0, CARD_MS))
}

/// An incoming error message drops in from this far above (pt).
pub const ERROR_DROP: f32 = 6.0;

/// Direction of a screen change: forward (deeper) or back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Forward,
    Back,
}

impl Dir {
    /// Forward: old content slides left, new content comes in from the right (+1 = right).
    pub fn sign(self) -> f32 {
        match self {
            Dir::Forward => 1.0,
            Dir::Back => -1.0,
        }
    }
}

/// A screen with a higher number counts as deeper.
pub fn screen_dir(old: u8, new: u8) -> Dir {
    if new >= old {
        Dir::Forward
    } else {
        Dir::Back
    }
}

/// Screen transition: all old rows fade while sliding, all new rows enter.
pub fn screen_transition(old_rows: usize, new_rows: usize, dir: Dir) -> Transition {
    let sg = dir.sign();
    Transition {
        rows: (0..new_rows)
            .map(|_| RowAnim {
                delay: SCREEN_IN_DELAY,
                dur: SCREEN_IN_MS,
                alpha0: 0.0,
                dx0: SCREEN_IN_SLIDE * sg,
                ..RowAnim::STILL
            })
            .collect(),
        leaving: (0..old_rows)
            .map(|i| LeaveAnim {
                old_index: i,
                delay: 0.0,
                dur: SCREEN_OUT_MS,
                slide: -SCREEN_OUT_SLIDE * sg,
            })
            .collect(),
        matched: vec![None; new_rows],
    }
}

/// Fade value 0..=1 (ease-out) for a change that began at `since`.
pub fn fade_amount(since: f64, now: f64, dur: f64) -> f32 {
    ease_out(progress(now - since, 0.0, dur))
}

/// From `from` towards `to` for a change at `since` (reversing midway stays smooth).
pub fn lerp_fade(from: f32, to: f32, since: f64, now: f64, dur: f64) -> f32 {
    from + (to - from) * fade_amount(since, now, dur)
}

/// A leaving row (no longer in the new spec), drawn at its old position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LeaveAnim {
    /// Row index in the old spec.
    pub old_index: usize,
    pub delay: f64,
    pub dur: f64,
    /// Final horizontal travel (pt).
    pub slide: f32,
}

impl LeaveAnim {
    pub fn fx(&self, elapsed: f64) -> RowFx {
        let p = ease_out(progress(elapsed, self.delay, self.dur));
        RowFx {
            dx: self.slide * p,
            dy: 0.0,
            alpha: 1.0 - p,
            scale: 1.0,
        }
    }

    pub fn end(&self) -> f64 {
        self.delay + self.dur
    }

    pub fn finished(&self, elapsed: f64) -> bool {
        elapsed >= self.end()
    }
}

/// Panel entrance schedule: rows rise and fade in one after another.
pub fn enter_plan(rows: usize) -> Vec<RowAnim> {
    (0..rows)
        .map(|i| RowAnim {
            delay: i.min(ENTER_MAX_STAGGER_ROWS) as f64 * ENTER_STEP_MS,
            dur: ENTER_MS,
            dy0: ENTER_RISE,
            alpha0: 0.0,
            ..RowAnim::STILL
        })
        .collect()
}

/// Entrance schedule of unit `k` of `n` sequential units (Control Center tiles): rise and fade in; the
/// step between units shrinks when `n` is large (`stagger_step`), so the total stays short.
pub fn unit_enter(k: usize, n: usize) -> RowAnim {
    RowAnim {
        delay: k as f64 * stagger_step(ENTER_STEP_MS, n),
        dur: ENTER_MS,
        dy0: ENTER_RISE,
        alpha0: 0.0,
        ..RowAnim::STILL
    }
}

/// Result of comparing the old and new row layouts.
#[derive(Clone, Debug, PartialEq)]
pub struct Transition {
    /// Parallel to the new spec's rows.
    pub rows: Vec<RowAnim>,
    pub leaving: Vec<LeaveAnim>,
    /// For each new row: index of the matching old row (None = new row entering).
    pub matched: Vec<Option<usize>>,
}

impl Transition {
    /// When the whole transition is done (ms from start).
    pub fn end(&self) -> f64 {
        let r = self.rows.iter().map(RowAnim::end).fold(0.0, f64::max);
        let l = self.leaving.iter().map(LeaveAnim::end).fold(0.0, f64::max);
        r.max(l)
    }

    pub fn is_empty(&self) -> bool {
        self.rows.iter().all(RowAnim::is_still) && self.leaving.is_empty()
    }
}

/// One row for comparison: identity key and (top, bottom) within the card.
pub type KeyedRow = (u64, (f32, f32));

/// Match old and new rows by key (occurrence order is respected for duplicate keys).
/// Rows in both move from the old position to the new one; rows only in the new one enter; rows only in
/// the old one leave (sliding right while fading).
pub fn plan_transition(old: &[KeyedRow], new: &[KeyedRow]) -> Transition {
    let mut by_key: HashMap<u64, Vec<usize>> = HashMap::new();
    for (i, (k, _)) in old.iter().enumerate().rev() {
        by_key.entry(*k).or_default().push(i);
    }
    let mut matched = vec![false; old.len()];
    let mut found: Vec<Option<usize>> = Vec::with_capacity(new.len());
    for (k, _) in new {
        let m = by_key.get_mut(k).and_then(|v| v.pop());
        if let Some(i) = m {
            matched[i] = true;
        }
        found.push(m);
    }
    let leave_n = matched.iter().filter(|m| !**m).count();
    let enter_n = found.iter().filter(|m| m.is_none()).count();
    let (leave_step, enter_step) = (
        stagger_step(LEAVE_STEP_MS, leave_n),
        stagger_step(ENTER_STEP_MS, enter_n),
    );
    let leaving: Vec<LeaveAnim> = matched
        .iter()
        .enumerate()
        .filter(|(_, m)| !**m)
        .enumerate()
        .map(|(n, (i, _))| LeaveAnim {
            old_index: i,
            delay: n as f64 * leave_step,
            dur: LEAVE_MS,
            slide: LEAVE_SLIDE,
        })
        .collect();
    let rise_after = if leaving.is_empty() {
        0.0
    } else {
        CLOSE_GAP_MS
    };
    let mut entering = 0usize;
    let rows = found
        .iter()
        .zip(new)
        .map(|(m, (_, (top, _)))| match m {
            Some(i) => RowAnim {
                delay: rise_after,
                dur: MOVE_MS,
                dy0: old[*i].1 .0 - top,
                alpha0: 1.0,
                ..RowAnim::STILL
            },
            None => {
                let a = RowAnim {
                    delay: rise_after + entering as f64 * enter_step,
                    dur: MOVE_MS,
                    dy0: ENTER_RISE,
                    alpha0: 0.0,
                    ..RowAnim::STILL
                };
                entering += 1;
                a
            }
        })
        .collect();
    Transition {
        rows,
        leaving,
        matched: found,
    }
}

/// Adjust entering rows: `enter_dy[i]` = Some(initial dy) replaces the 8 pt rise (e.g. an error dropping
/// from above); `pops[i]` = an existing row whose checkmark just appeared (scale 0.8 -> 1);
/// `scales[i]` = initial scale of an entering row (e.g. PIN code 0.96).
pub fn style_rows(
    t: &mut Transition,
    enter_dy: &[Option<f32>],
    pops: &[bool],
    scales: &[Option<f32>],
) {
    for (i, r) in t.rows.iter_mut().enumerate() {
        let entering = t.matched.get(i).is_some_and(Option::is_none) && r.alpha0 < 1.0;
        if entering {
            if let Some(Some(dy)) = enter_dy.get(i) {
                r.dy0 = *dy;
            }
            if let Some(Some(sc)) = scales.get(i) {
                r.scale0 = *sc;
            }
        } else if pops.get(i).copied().unwrap_or(false) {
            r.scale0 = POP_FROM;
            r.dur = POP_MS;
        }
    }
}

/// Add a shake to `rows` (indices in the new spec); `with_screen` = together with a screen change.
/// Returns the longest pending end time (ms).
pub fn add_shake(rows: &mut [RowAnim], targets: &[usize], with_screen: bool) {
    let delay = if with_screen {
        SHAKE_DELAY_WITH_SCREEN
    } else {
        0.0
    };
    for &i in targets {
        if let Some(r) = rows.get_mut(i) {
            r.shake = SHAKE_AMP;
            r.delay_shake = delay;
        }
    }
}

/// Move `amount` (0..=1) towards `target` at 1/PRESS_MS per ms.
pub fn press_step(amount: f32, target: f32, dt_ms: f64) -> f32 {
    let d = (dt_ms / PRESS_MS) as f32;
    if amount < target {
        (amount + d).min(target)
    } else {
        (amount - d).max(target)
    }
}

/// A periodic refresh only needs a redraw when the spec changed.
pub fn needs_repaint<T: PartialEq>(current: &T, next: &T) -> bool {
    current != next
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stagger_step_shrinks_so_total_stays_bounded() {
        assert_eq!(stagger_step(28.0, 0), 28.0);
        assert_eq!(stagger_step(28.0, 1), 28.0);
        assert_eq!(stagger_step(28.0, 5), 28.0);
        for n in [9usize, 13, 20, 50] {
            let step = stagger_step(28.0, n);
            assert!(step * (n - 1) as f64 <= STAGGER_TOTAL_MS + 1e-9);
            assert!(step <= 28.0);
        }
        assert!(stagger_step(30.0, 20) < 30.0);
    }

    #[test]
    fn many_new_rows_enter_within_the_stagger_budget() {
        let old: Vec<KeyedRow> = Vec::new();
        let new: Vec<KeyedRow> = (0..20u64)
            .map(|i| (i, (i as f32 * 60.0, i as f32 * 60.0 + 55.0)))
            .collect();
        let t = plan_transition(&old, &new);
        let last = t.rows.iter().map(|r| r.delay).fold(0.0, f64::max);
        assert!(last <= STAGGER_TOTAL_MS + 1e-6, "{last}");
        assert_eq!(t.rows[0].delay, 0.0);
    }

    #[test]
    fn enter_is_staggered_rises_and_fades_in() {
        let plan = enter_plan(4);
        assert_eq!(plan[0].delay, 0.0);
        assert_eq!(plan[1].delay - plan[0].delay, ENTER_STEP_MS);
        assert_eq!(plan[3].delay, 3.0 * ENTER_STEP_MS);
        // Before the schedule: hidden and low; after it: fully at rest.
        let before = plan[2].fx(0.0);
        assert_eq!((before.alpha, before.dy), (0.0, ENTER_RISE));
        assert!(plan[2].fx(plan[2].end()).dy.abs() < 1e-4);
        assert_eq!(plan[2].fx(plan[2].end() + 1.0), RowFx::NONE);
        // Monotonic: clearer over time.
        let a: Vec<f32> = (0..=10)
            .map(|k| plan[1].fx(plan[1].delay + 22.0 * k as f64).alpha)
            .collect();
        assert!(a.windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn enter_stagger_is_capped_for_long_lists() {
        let plan = enter_plan(40);
        let last = plan.last().unwrap();
        assert!(last.delay <= ENTER_MAX_STAGGER_ROWS as f64 * ENTER_STEP_MS);
        assert!(last.end() < 500.0);
    }

    #[test]
    fn removing_a_card_slides_it_out_then_rows_below_rise() {
        // Three 63 pt cards; the middle one is removed.
        let old = [(1, (0.0, 63.0)), (2, (63.0, 126.0)), (3, (126.0, 189.0))];
        let new = [(1, (0.0, 63.0)), (3, (63.0, 126.0))];
        let t = plan_transition(&old, &new);
        assert_eq!(t.leaving.len(), 1);
        assert_eq!(t.leaving[0].old_index, 1);
        // The first card stays; the third starts 63 pt lower and moves up after the delay.
        assert_eq!(t.rows[0].dy0, 0.0);
        assert_eq!(t.rows[1].dy0, 63.0);
        assert_eq!(t.rows[1].delay, CLOSE_GAP_MS);
        let leave = t.leaving[0];
        assert_eq!(leave.fx(0.0), RowFx::NONE);
        let end = leave.fx(LEAVE_MS);
        assert_eq!((end.alpha, end.dx), (0.0, LEAVE_SLIDE));
        assert!(leave.finished(LEAVE_MS));
        assert!(t.end() >= CLOSE_GAP_MS + MOVE_MS);
    }

    #[test]
    fn clear_fades_cards_one_after_another() {
        let old = [(1, (0.0, 60.0)), (2, (60.0, 120.0)), (3, (120.0, 160.0))];
        let new = [(3, (0.0, 40.0))];
        let t = plan_transition(&old, &new);
        let delays: Vec<f64> = t.leaving.iter().map(|l| l.delay).collect();
        assert_eq!(delays, vec![0.0, LEAVE_STEP_MS]);
    }

    #[test]
    fn expanding_adds_new_rows_with_stagger_and_unchanged_rows_stay() {
        let old = [(7, (0.0, 60.0)), (9, (60.0, 120.0))];
        let new = [(7, (0.0, 60.0)), (8, (60.0, 120.0)), (9, (120.0, 180.0))];
        let t = plan_transition(&old, &new);
        assert!(t.leaving.is_empty());
        assert_eq!(t.rows[0].dy0, 0.0);
        assert_eq!(t.rows[1].alpha0, 0.0);
        assert_eq!(t.rows[2].dy0, -60.0 + 0.0);
        assert_eq!(t.rows[2].alpha0, 1.0);
    }

    #[test]
    fn identical_layouts_need_no_animation() {
        let rows = [(1, (0.0, 10.0)), (2, (10.0, 20.0))];
        assert!(plan_transition(&rows, &rows).is_empty());
    }

    #[test]
    fn duplicate_keys_match_in_order() {
        let old = [(5, (0.0, 10.0)), (5, (10.0, 20.0))];
        let new = [(5, (0.0, 10.0))];
        let t = plan_transition(&old, &new);
        assert_eq!(t.leaving.len(), 1);
        assert_eq!(t.leaving[0].old_index, 1);
    }

    #[test]
    fn press_moves_toward_target_in_about_90_ms() {
        let mut a = 0.0;
        for _ in 0..5 {
            a = press_step(a, 1.0, PRESS_MS / 5.0);
        }
        assert!((a - 1.0).abs() < 1e-4);
        assert_eq!(press_step(1.0, 0.0, 1000.0), 0.0);
        assert_eq!(press_step(0.5, 0.5, 16.0), 0.5);
    }

    #[test]
    fn refresh_repaints_only_when_the_spec_changed() {
        assert!(!needs_repaint(&vec![1, 2], &vec![1, 2]));
        assert!(needs_repaint(&vec![1, 2], &vec![1, 3]));
    }
}
