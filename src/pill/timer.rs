//! The pill's standalone Timer tab.
//! Pure logic (the caller supplies the time); no Win32 timer runs while stopped or paused.

use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::UI::WindowsAndMessaging::MB_OK;

use crate::bar::clock;

/// Quick minute choices (3x2 grid).
pub const PRESETS: [u32; 6] = [1, 3, 5, 10, 15, 30];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Phase {
    #[default]
    Stopped,
    Running {
        total_ms: u64,
        end_ms: u64,
    },
    Paused {
        total_ms: u64,
        remaining_ms: u64,
    },
}

#[derive(Clone, Copy, Default)]
pub struct Timer {
    pub phase: Phase,
}

impl Timer {
    pub fn is_running(&self) -> bool {
        matches!(self.phase, Phase::Running { .. })
    }

    pub fn is_active(&self) -> bool {
        !matches!(self.phase, Phase::Stopped)
    }

    pub fn start(&mut self, minutes: u32, now_ms: u64) {
        let total_ms = (minutes.max(1) as u64) * 60_000;
        self.phase = Phase::Running {
            total_ms,
            end_ms: now_ms.saturating_add(total_ms),
        };
    }

    pub fn toggle_pause(&mut self, now_ms: u64) {
        match self.phase {
            Phase::Running { total_ms, end_ms } => {
                let remaining_ms = end_ms.saturating_sub(now_ms).max(1000);
                self.phase = Phase::Paused {
                    total_ms,
                    remaining_ms,
                };
            }
            Phase::Paused {
                total_ms,
                remaining_ms,
            } => {
                self.phase = Phase::Running {
                    total_ms,
                    end_ms: now_ms.saturating_add(remaining_ms),
                };
            }
            Phase::Stopped => {}
        }
    }

    pub fn stop(&mut self) {
        self.phase = Phase::Stopped;
    }

    pub fn remaining_ms(&self, now_ms: u64) -> u64 {
        match self.phase {
            Phase::Stopped => 0,
            Phase::Running { end_ms, .. } => end_ms.saturating_sub(now_ms),
            Phase::Paused { remaining_ms, .. } => remaining_ms,
        }
    }

    pub fn total_ms(&self) -> u64 {
        match self.phase {
            Phase::Stopped => 0,
            Phase::Running { total_ms, .. } | Phase::Paused { total_ms, .. } => total_ms,
        }
    }

    /// Remaining fraction 0..1 for the progress ring.
    pub fn progress(&self, now_ms: u64) -> f32 {
        let total = self.total_ms();
        if total == 0 {
            return 0.0;
        }
        (self.remaining_ms(now_ms) as f32 / total as f32).clamp(0.0, 1.0)
    }

    /// The "-1 min" button is disabled when less than 61 seconds remain.
    pub fn can_sub_minute(&self, now_ms: u64) -> bool {
        self.remaining_ms(now_ms) >= 61_000
    }

    pub fn add_minute(&mut self, now_ms: u64) {
        match self.phase {
            Phase::Running { total_ms, end_ms } => {
                let rem = end_ms.saturating_sub(now_ms).saturating_add(60_000);
                self.phase = Phase::Running {
                    total_ms: total_ms.max(rem),
                    end_ms: now_ms.saturating_add(rem),
                };
            }
            Phase::Paused {
                total_ms,
                remaining_ms,
            } => {
                let rem = remaining_ms.saturating_add(60_000);
                self.phase = Phase::Paused {
                    total_ms: total_ms.max(rem),
                    remaining_ms: rem,
                };
            }
            Phase::Stopped => {}
        }
    }

    pub fn sub_minute(&mut self, now_ms: u64) {
        if !self.can_sub_minute(now_ms) {
            return;
        }
        match self.phase {
            Phase::Running { total_ms, end_ms } => {
                self.phase = Phase::Running {
                    total_ms,
                    end_ms: end_ms.saturating_sub(60_000),
                };
            }
            Phase::Paused {
                total_ms,
                remaining_ms,
            } => {
                self.phase = Phase::Paused {
                    total_ms,
                    remaining_ms: remaining_ms.saturating_sub(60_000),
                };
            }
            Phase::Stopped => {}
        }
    }

    /// Checks whether the countdown finished; true exactly once on completion (and moves to Stopped).
    pub fn tick(&mut self, now_ms: u64) -> bool {
        if let Phase::Running { end_ms, .. } = self.phase {
            if now_ms >= end_ms {
                self.phase = Phase::Stopped;
                return true;
            }
        }
        false
    }
}

/// Formats the remaining time as "MM:SS" (or "H:MM:SS"), rounded up to a whole second.
pub fn format_remaining(ms: u64) -> String {
    let secs = ms.div_ceil(1000);
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// "Ends at HH:MM" from the current local time plus the remaining milliseconds.
pub fn ends_at_label(remaining_ms: u64) -> String {
    let (now, _) = clock::now();
    let total_mins = (now.hour as u64) * 60
        + (now.minute as u64)
        + ((now.second as u64) + remaining_ms.div_ceil(1000)) / 60;
    let h = (total_mins / 60) % 24;
    let m = total_mins % 60;
    format!("Ends at {h:02}:{m:02}")
}

/// Short sound when the timer finishes.
pub fn chime() {
    // SAFETY: standard Win32 call with no pointers.
    unsafe {
        let _ = MessageBeep(MB_OK);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn countdown_pause_adjust_and_finish() {
        let mut t = Timer::default();
        assert!(!t.is_active());
        t.start(2, 1000);
        assert!(t.is_running());
        assert_eq!(t.remaining_ms(1000), 120_000);
        assert!(t.can_sub_minute(1000));
        assert_eq!(format_remaining(120_000), "02:00");
        assert_eq!(format_remaining(59_100), "01:00");
        assert_eq!(format_remaining(59_000), "00:59");
        assert_eq!(format_remaining(3_661_000), "1:01:01");

        t.sub_minute(1000);
        assert_eq!(t.remaining_ms(1000), 60_000);
        assert!(!t.can_sub_minute(1000), "di bawah 61 dtk nonaktif");

        t.add_minute(1000);
        assert_eq!(t.remaining_ms(1000), 120_000);

        t.toggle_pause(11_000);
        assert!(!t.is_running() && t.is_active());
        assert_eq!(t.remaining_ms(50_000), 110_000);

        t.toggle_pause(50_000);
        assert!(t.is_running());
        assert!(!t.tick(159_999));
        assert!(t.tick(160_000));
        assert!(!t.is_active());
    }
}
