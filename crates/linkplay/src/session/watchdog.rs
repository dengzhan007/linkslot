//! Watchdog for an unarmed pair.
//!
//! The lockstep engine only counts stalls after arming. Before that, the pair
//! worker watches the cable epoch and an engine progress signature: whenever
//! either changes the idle clock restarts. A runnable (matching pairing /
//! hello), non-paused pair that makes no progress for `QUIET_FRAMES` presents
//! is reported lost by the worker.

use std::time::{Duration, Instant};

/// Tracks how long a pair has gone without observable progress.
#[derive(Clone, Debug)]
pub struct PairWatchdog {
    epoch: u64,
    progress: u64,
    idle_since: Instant,
}

impl PairWatchdog {
    pub fn new(now: Instant) -> Self {
        PairWatchdog {
            epoch: 0,
            progress: u64::MAX,
            idle_since: now,
        }
    }

    /// Feed the current cable epoch and progress signature at `now`. Any change
    /// restarts the idle clock.
    pub fn observe(&mut self, now: Instant, epoch: u64, progress: u64) {
        if epoch != self.epoch || progress != self.progress {
            self.epoch = epoch;
            self.progress = progress;
            self.idle_since = now;
        }
    }

    /// How long the pair has been idle (no epoch/progress change).
    pub fn idle_for(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.idle_since)
    }

    /// Whether a runnable, non-paused pair that has been idle for at least
    /// `budget` should be declared lost. `may_run` is the pairing/hello gate
    /// (PairedGba, or SingleMachine with an agreeing peer HELLO); `paused` is
    /// the emulator's current Speed::Paused.
    pub fn lost(&self, now: Instant, may_run: bool, paused: bool, budget: Duration) -> bool {
        may_run && !paused && self.idle_for(now) >= budget
    }

    /// Whether the progress signature was ever observed (debugging/tests).
    pub fn has_progress(&self) -> bool {
        self.progress != u64::MAX
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUDGET: Duration = Duration::from_secs(3);

    #[test]
    fn silence_counts_as_lost_once_the_budget_elapses_when_runnable() {
        let t0 = Instant::now();
        let watch = PairWatchdog::new(t0);
        assert!(!watch.lost(t0 + Duration::from_millis(2999), true, false, BUDGET));
        assert!(watch.lost(t0 + BUDGET, true, false, BUDGET));
        assert!(
            !watch.lost(t0 + BUDGET, false, false, BUDGET),
            "pairing/hello does not agree"
        );
        assert!(
            !watch.lost(t0 + BUDGET, true, true, BUDGET),
            "speed pause is not a lost pair"
        );
    }

    #[test]
    fn a_change_of_epoch_or_progress_restarts_the_idle_clock() {
        let t0 = Instant::now();
        let mut watch = PairWatchdog::new(t0);
        assert!(!watch.has_progress());
        let t1 = t0 + Duration::from_millis(1500);
        watch.observe(t1, 0, 7);
        assert!(watch.has_progress());
        assert_eq!(
            watch.idle_for(t1 + Duration::from_secs(1)),
            Duration::from_secs(1)
        );
        // Same epoch and progress: the clock keeps running.
        watch.observe(t1 + Duration::from_secs(1), 0, 7);
        assert_eq!(
            watch.idle_for(t1 + Duration::from_secs(1)),
            Duration::from_secs(1)
        );
        // Progress moved: restart.
        let t2 = t1 + Duration::from_secs(2);
        watch.observe(t2, 0, 8);
        assert_eq!(watch.idle_for(t2), Duration::ZERO);
        assert!(!watch.lost(t2 + BUDGET - Duration::from_millis(1), true, false, BUDGET));
        assert!(watch.lost(t2 + BUDGET, true, false, BUDGET));
        // A new cable epoch restarts even with the same progress value.
        let t3 = t2 + Duration::from_millis(500);
        watch.observe(t3, 1, 8);
        assert_eq!(
            watch.idle_for(t3 + Duration::from_millis(100)),
            Duration::from_millis(100)
        );
        assert!(!watch.lost(t3 + Duration::from_millis(500), true, false, BUDGET));
    }
}
