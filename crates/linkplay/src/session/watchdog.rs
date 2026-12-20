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

/// How long a room runtime may wait (for every seat to arm on the host, or for
/// the host's prime on a joiner) before the wait is declared lost.
pub const ROOM_WAIT_LIMIT: Duration = Duration::from_secs(30);

/// What the room-wait watchdog says at this tick.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum RoomWaitPoll {
    /// The room is waiting; the limit has not elapsed yet.
    Waiting,
    /// The wait has lasted at least `ROOM_WAIT_LIMIT`; the clock was cleared so
    /// the next wait starts fresh.
    TimedOut,
}

/// Watches a room runtime's stall (not the seat-loss wait): first waiting tick
/// starts the clock, any frame or handled seat loss clears it, and a stall
/// reaching `ROOM_WAIT_LIMIT` reports timeout once and restarts the next time.
#[derive(Clone, Debug, Default)]
pub struct RoomWaitWatchdog {
    began: Option<Instant>,
}

impl RoomWaitWatchdog {
    pub fn new() -> Self {
        RoomWaitWatchdog::default()
    }

    /// The room made progress or the wait ended (frame ran, seat handled,
    /// runtime restarted): forget the wait start.
    pub fn clear(&mut self) {
        self.began = None;
    }

    /// Whether a wait is currently being timed.
    pub fn is_waiting(&self) -> bool {
        self.began.is_some()
    }

    /// Advance the wait clock at `now`.
    pub fn poll(&mut self, now: Instant) -> RoomWaitPoll {
        match self.began {
            Some(began) if now.saturating_duration_since(began) < ROOM_WAIT_LIMIT => {
                RoomWaitPoll::Waiting
            }
            Some(_) => {
                self.began = None;
                RoomWaitPoll::TimedOut
            }
            None => {
                self.began = Some(now);
                RoomWaitPoll::Waiting
            }
        }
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

    #[test]
    fn room_stall_clock_starts_on_first_wait_and_reports_timeout_once() {
        let t0 = Instant::now();
        let mut watch = RoomWaitWatchdog::new();
        assert!(!watch.is_waiting());
        assert_eq!(watch.poll(t0), RoomWaitPoll::Waiting);
        assert!(watch.is_waiting());
        assert_eq!(
            watch.poll(t0 + ROOM_WAIT_LIMIT - Duration::from_millis(1)),
            RoomWaitPoll::Waiting
        );
        assert_eq!(watch.poll(t0 + ROOM_WAIT_LIMIT), RoomWaitPoll::TimedOut);
        assert!(!watch.is_waiting(), "timeout clears the clock");
        // The next waiting tick starts a fresh wait.
        let next = t0 + Duration::from_secs(100);
        assert_eq!(watch.poll(next), RoomWaitPoll::Waiting);
        assert_eq!(
            watch.poll(next + Duration::from_secs(1)),
            RoomWaitPoll::Waiting
        );
    }

    #[test]
    fn progress_or_a_handled_seat_restarts_the_room_wait_clock() {
        let t0 = Instant::now();
        let mut watch = RoomWaitWatchdog::new();
        assert_eq!(watch.poll(t0), RoomWaitPoll::Waiting);
        // A frame ran twenty seconds in: wait cleared.
        watch.clear();
        assert!(!watch.is_waiting());
        let t1 = t0 + Duration::from_secs(20);
        assert_eq!(watch.poll(t1), RoomWaitPoll::Waiting);
        // Ten seconds later still waiting (limit is measured from t1, not t0).
        assert_eq!(
            watch.poll(t1 + Duration::from_secs(10)),
            RoomWaitPoll::Waiting
        );
        assert_eq!(watch.poll(t1 + ROOM_WAIT_LIMIT), RoomWaitPoll::TimedOut);
    }
}
