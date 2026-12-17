//! Session timing policy shared with the frontend's session glue.

use std::time::{Duration, Instant};

/// Absolute cap for a pair that never arms (a corrupt transfer that keeps being
/// resent cannot hold the pair forever).
pub const PAIR_ARM_CAP: Duration = Duration::from_secs(30);

/// Whether a pair that has not armed yet should be given up: three seconds with
/// no state moving at all, or the absolute cap. A slow 60 KB/s link moving a
/// 1 MB GBA pair state stays alive here (~17 s); a fixed 3 s clock killed it
/// mid-transfer.
pub fn pair_arm_expired(total: Duration, stalled: Duration) -> bool {
    stalled >= Duration::from_secs(3) || total >= PAIR_ARM_CAP
}

/// Wait for a new peer to announce `LINK_MODE` / `LINK_JOIN` before refusing
/// it as an old protocol.
pub const LINK_MODE_WAIT: Duration = Duration::from_secs(3);
/// A re-attach of the same cart within this window is treated as a host restart
/// and the joiner is told its game was restarted.
pub const RESTART_NOTE: Duration = Duration::from_secs(20);
/// How long a single-machine / arcade pair waits for the peer's HELLO before
/// handing the socket back and retrying.
pub const HELLO_WAIT: Duration = Duration::from_secs(2);
/// How long a four-pad room joiner waits for its SEAT/HELLO: the host may still
/// be wiring seats, so two seconds made the fourth joiner re-attach repeatedly.
pub const ROOM_HELLO_WAIT: Duration = Duration::from_secs(8);
/// How long a pair-shaped attach waits to arm before dropping back to solo.
pub const ROOM_ARM_WAIT: Duration = Duration::from_secs(3);
/// How long a four-pad room joiner waits for the host to start the room (it
/// cannot start until every seat is ready).
pub const ROOM_ARM_WAIT_FOUR: Duration = Duration::from_secs(20);

/// Hello wait for a single-machine/arcade pair or a four-pad-capable game.
pub fn hello_wait(four_pad_capable: bool) -> Duration {
    if four_pad_capable {
        ROOM_HELLO_WAIT
    } else {
        HELLO_WAIT
    }
}

/// Wait-for-arm duration for a four-pad room joiner or a pair-shaped attach.
pub fn room_arm_wait(four_pad_capable: bool) -> Duration {
    if four_pad_capable {
        ROOM_ARM_WAIT_FOUR
    } else {
        ROOM_ARM_WAIT
    }
}

/// Watches how long a pair hand-over has had no state progress. The caller
/// feeds the emulator's progress counter; whenever it changes the stall clock
/// restarts. Combined with `pair_arm_expired` this lets a slow moving transfer
/// finish while a frozen one is dropped after three seconds.
#[derive(Clone, Debug)]
pub struct ArmClock {
    progress_seen: u64,
    progress_at: Instant,
}

impl ArmClock {
    pub fn new(now: Instant) -> Self {
        ArmClock {
            progress_seen: 0,
            progress_at: now,
        }
    }

    /// A new attach begins: remember the starting progress and restart the clock.
    pub fn restart(&mut self, now: Instant, progress: u64) {
        self.progress_seen = progress;
        self.progress_at = now;
    }

    /// Feed the current progress counter at `now`; returns how long it has been
    /// stalled (zero right after progress moved).
    pub fn stalled_for(&mut self, now: Instant, progress: u64) -> Duration {
        if progress != self.progress_seen {
            self.progress_seen = progress;
            self.progress_at = now;
        }
        now.saturating_duration_since(self.progress_at)
    }

    /// The last progress counter observed.
    pub fn progress_seen(&self) -> u64 {
        self.progress_seen
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moving_hand_over_survives_up_to_the_cap() {
        assert!(!pair_arm_expired(
            Duration::from_secs(17),
            Duration::from_millis(80)
        ));
        assert!(!pair_arm_expired(
            PAIR_ARM_CAP - Duration::from_millis(1),
            Duration::from_secs(2)
        ));
        assert!(pair_arm_expired(PAIR_ARM_CAP, Duration::from_millis(50)));
    }

    #[test]
    fn a_stalled_hand_over_expires_after_three_seconds() {
        assert!(!pair_arm_expired(
            Duration::from_secs(4),
            Duration::from_millis(2999)
        ));
        assert!(pair_arm_expired(
            Duration::from_secs(4),
            Duration::from_secs(3)
        ));
    }

    #[test]
    fn hello_and_arm_waits_follow_the_capability_width() {
        assert_eq!(hello_wait(false), Duration::from_secs(2));
        assert_eq!(hello_wait(true), Duration::from_secs(8));
        assert_eq!(room_arm_wait(false), Duration::from_secs(3));
        assert_eq!(room_arm_wait(true), Duration::from_secs(20));
    }

    #[test]
    fn window_waits_match_the_frontend_contract() {
        assert_eq!(LINK_MODE_WAIT, Duration::from_secs(3));
        assert_eq!(RESTART_NOTE, Duration::from_secs(20));
    }

    #[test]
    fn the_stall_clock_restarts_whenever_progress_moves() {
        let t0 = Instant::now();
        let mut clock = ArmClock::new(t0);
        assert_eq!(
            clock.stalled_for(t0 + Duration::from_millis(500), 0),
            Duration::from_millis(500)
        );
        // Progress moved: the stall clock restarts and the old counter is kept.
        assert_eq!(
            clock.stalled_for(t0 + Duration::from_millis(600), 1200),
            Duration::ZERO
        );
        assert_eq!(clock.progress_seen(), 1200);
        assert_eq!(
            clock.stalled_for(t0 + Duration::from_millis(900), 1200),
            Duration::from_millis(300)
        );
        // No change on a later poll keeps counting from the last movement.
        assert_eq!(
            clock.stalled_for(t0 + Duration::from_secs(2), 1200),
            Duration::from_millis(1400)
        );
        // Combined rule: a moving transfer stays alive, a frozen one expires.
        assert!(!pair_arm_expired(
            Duration::from_secs(10),
            clock.stalled_for(t0 + Duration::from_secs(3), 2400)
        ));
        assert!(!pair_arm_expired(
            Duration::from_secs(10),
            clock.stalled_for(t0 + Duration::from_millis(5900), 2400)
        ));
        assert!(pair_arm_expired(
            Duration::from_secs(10),
            clock.stalled_for(t0 + Duration::from_secs(6), 2400)
        ));
    }

    #[test]
    fn a_new_attach_restarts_the_clock_from_the_given_progress() {
        let t0 = Instant::now();
        let mut clock = ArmClock::new(t0);
        clock.stalled_for(t0 + Duration::from_secs(1), 50);
        let attach = t0 + Duration::from_secs(5);
        clock.restart(attach, 777);
        assert_eq!(clock.progress_seen(), 777);
        assert_eq!(
            clock.stalled_for(attach + Duration::from_millis(250), 777),
            Duration::from_millis(250)
        );
        assert_eq!(
            clock.stalled_for(attach + Duration::from_millis(400), 778),
            Duration::ZERO
        );
    }
}
