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
/// Whether a single-machine / arcade pair that is already attached should retry
/// the attach: its peer HELLO never arrived within `hello_wait(four_pad_capable)`.
/// `attached_for` is how long ago the attach happened (`None` if not attached),
/// `peer_hello_missing` says the emulator still has no peer HELLO.
pub fn hello_overdue(
    single_machine_pair: bool,
    attached_for: Option<Duration>,
    peer_hello_missing: bool,
    four_pad_capable: bool,
) -> bool {
    if !single_machine_pair {
        return false;
    }
    let Some(elapsed) = attached_for else {
        return false;
    };
    peer_hello_missing && elapsed >= hello_wait(four_pad_capable)
}

/// Wait for the host's SEAT after it said room mode (before confirmation).
pub const ROOM_SEAT_WAIT: Duration = Duration::from_secs(3);
/// Wait for the host's SEAT while the join is held for host confirmation
/// (ROOM_PENDING): the host is waiting for a human, not stalled.
pub const ROOM_SEAT_WAIT_PENDING: Duration = Duration::from_secs(25);

/// How long a joiner waiting for SEAT tolerates before refusing the room.
pub fn seat_wait(pending: bool) -> Duration {
    if pending {
        ROOM_SEAT_WAIT_PENDING
    } else {
        ROOM_SEAT_WAIT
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

    #[test]
    fn hello_overdue_only_for_an_attached_single_machine_pair_missing_the_hello() {
        // A paired GBA link never uses HELLO, so it is never overdue.
        assert!(!hello_overdue(
            false,
            Some(Duration::from_secs(60)),
            true,
            true
        ));
        // No attach yet.
        assert!(!hello_overdue(true, None, true, false));
        // Peer HELLO already arrived.
        assert!(!hello_overdue(
            true,
            Some(Duration::from_secs(60)),
            false,
            false
        ));
        // Standard pair waits 2 s; a four-pad-capable game waits 8 s.
        assert!(!hello_overdue(
            true,
            Some(Duration::from_millis(1999)),
            true,
            false
        ));
        assert!(hello_overdue(
            true,
            Some(Duration::from_secs(2)),
            true,
            false
        ));
        assert!(!hello_overdue(
            true,
            Some(Duration::from_millis(7999)),
            true,
            true
        ));
        assert!(hello_overdue(
            true,
            Some(Duration::from_secs(8)),
            true,
            true
        ));
    }

    #[test]
    fn a_held_join_gets_a_longer_seat_wait() {
        assert_eq!(seat_wait(false), Duration::from_secs(3));
        assert_eq!(seat_wait(true), Duration::from_secs(25));
        assert_eq!(ROOM_SEAT_WAIT, Duration::from_secs(3));
        assert_eq!(ROOM_SEAT_WAIT_PENDING, Duration::from_secs(25));
    }
}
