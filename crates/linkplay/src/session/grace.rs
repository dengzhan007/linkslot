//! Old-peer grace: a peer from this version pings and announces its game, so
//! the session waits for it instead of guessing. Only a *silent* peer (an
//! older build) gets the blind hand-over after a grace period measured from
//! the current game's start, not from when the socket opened.

use std::time::{Duration, Instant};

/// How long a silent peer gets before the session attaches without waiting for
/// an announcement.
pub const OLD_PEER_GRACE: Duration = Duration::from_millis(1500);

/// What the old-peer grace wants the session to do right now.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum GraceStep {
    /// Attached, no wire, the peer already spoke, or a peer game is known.
    Idle,
    /// A new game was seen: the grace timer (re)started — log "waiting for the
    /// peer to announce".
    WaitingForAnnounce,
    /// Still within the grace period.
    Waiting,
    /// The grace period elapsed with a silent peer: attach without announcing.
    Expired { waited: Duration },
}

/// Tracks whether the peer ever spoke, the last local game seen and the grace
/// timer (`wire_since` in the old session glue).
#[derive(Clone, Debug, Default)]
pub struct OldPeerGrace {
    peer_alive: bool,
    game_seen: Option<[u8; 32]>,
    since: Option<Instant>,
}

impl OldPeerGrace {
    pub fn new() -> Self {
        OldPeerGrace::default()
    }

    /// A fresh socket was opened at `now`: the peer has not spoken yet, no
    /// game is remembered and the timer starts from the socket open.
    pub fn socket_opened(now: Instant) -> Self {
        OldPeerGrace {
            peer_alive: false,
            game_seen: None,
            since: Some(now),
        }
    }

    /// The socket came back to the session (detach): the timer restarts, the
    /// "peer already spoke" and last-game marks stay as they were.
    pub fn wire_returned(&mut self, now: Instant) {
        self.since = Some(now);
    }

    /// The peer sent a session control frame (it is a session peer, not an
    /// old silent build). Returns `true` only the first time.
    pub fn peer_spoke(&mut self) -> bool {
        let first = !self.peer_alive;
        self.peer_alive = true;
        first
    }

    /// Advance the old-peer grace with the current state.
    pub fn poll(
        &mut self,
        now: Instant,
        attached: bool,
        wire_present: bool,
        own_rom: Option<[u8; 32]>,
        peer_game_present: bool,
    ) -> GraceStep {
        if attached || !wire_present || self.peer_alive {
            return GraceStep::Idle;
        }
        let Some(rom) = own_rom else {
            self.game_seen = None;
            return GraceStep::Idle;
        };
        if self.game_seen != Some(rom) {
            self.game_seen = Some(rom);
            self.since = Some(now);
            return GraceStep::WaitingForAnnounce;
        }
        if peer_game_present {
            return GraceStep::Idle;
        }
        let Some(since) = self.since else {
            self.since = Some(now);
            return GraceStep::Waiting;
        };
        let waited = now.saturating_duration_since(since);
        if waited < OLD_PEER_GRACE {
            return GraceStep::Waiting;
        }
        GraceStep::Expired { waited }
    }

    /// How long ago the grace timer was started (for the expiry log).
    pub fn since_elapsed(&self, now: Instant) -> Option<Duration> {
        self.since.map(|since| now.saturating_duration_since(since))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROM_A: [u8; 32] = [1; 32];
    const ROM_B: [u8; 32] = [2; 32];

    #[test]
    fn a_silent_peer_gets_the_grace_then_is_attached_anyway() {
        let t0 = Instant::now();
        let mut grace = OldPeerGrace::socket_opened(t0);
        // First poll for the new game (re)starts the timer and asks for the log.
        assert_eq!(
            grace.poll(t0, false, true, Some(ROM_A), false),
            GraceStep::WaitingForAnnounce
        );
        assert_eq!(
            grace.poll(
                t0 + Duration::from_millis(1499),
                false,
                true,
                Some(ROM_A),
                false
            ),
            GraceStep::Waiting
        );
        assert_eq!(
            grace.poll(t0 + OLD_PEER_GRACE, false, true, Some(ROM_A), false),
            GraceStep::Expired {
                waited: OLD_PEER_GRACE
            }
        );
        // Once the game is attached there is nothing to wait for.
        assert_eq!(
            grace.poll(t0 + Duration::from_secs(5), true, true, Some(ROM_A), false),
            GraceStep::Idle
        );
    }

    #[test]
    fn a_peer_that_spoke_or_announced_never_gets_a_blind_attach() {
        let t0 = Instant::now();
        let mut grace = OldPeerGrace::socket_opened(t0);
        assert!(grace.peer_spoke(), "first control frame is reported once");
        assert!(!grace.peer_spoke());
        assert_eq!(
            grace.poll(
                t0 + Duration::from_secs(10),
                false,
                true,
                Some(ROM_A),
                false
            ),
            GraceStep::Idle
        );

        // A peer that never sent a control frame but announced its game is safe too.
        let mut grace = OldPeerGrace::socket_opened(t0);
        assert_eq!(
            grace.poll(t0, false, true, Some(ROM_A), false),
            GraceStep::WaitingForAnnounce
        );
        assert_eq!(
            grace.poll(t0 + Duration::from_secs(10), false, true, Some(ROM_A), true),
            GraceStep::Idle
        );
        // No wire or no local game: nothing to do; removing the game clears the mark.
        assert_eq!(
            grace.poll(t0, false, false, Some(ROM_A), false),
            GraceStep::Idle
        );
        assert_eq!(grace.poll(t0, false, true, None, false), GraceStep::Idle);
    }

    #[test]
    fn changing_the_game_restarts_the_grace_and_returning_the_wire_restarts_the_clock() {
        let t0 = Instant::now();
        let mut grace = OldPeerGrace::socket_opened(t0);
        assert_eq!(
            grace.poll(t0, false, true, Some(ROM_A), false),
            GraceStep::WaitingForAnnounce
        );
        // Another cart is now in the slot: the grace is measured from its start.
        let switched = t0 + Duration::from_secs(3);
        assert_eq!(
            grace.poll(switched, false, true, Some(ROM_B), false),
            GraceStep::WaitingForAnnounce
        );
        assert_eq!(
            grace.poll(
                switched + Duration::from_millis(1499),
                false,
                true,
                Some(ROM_B),
                false
            ),
            GraceStep::Waiting
        );
        // The socket came back to the session: wait the grace again from then.
        let back = t0 + Duration::from_secs(10);
        grace.wire_returned(back);
        assert_eq!(
            grace.poll(
                back + Duration::from_millis(1000),
                false,
                true,
                Some(ROM_B),
                false
            ),
            GraceStep::Waiting
        );
        assert_eq!(
            grace.since_elapsed(back + Duration::from_millis(1000)),
            Some(Duration::from_millis(1000))
        );
        assert_eq!(
            grace.poll(back + OLD_PEER_GRACE, false, true, Some(ROM_B), false),
            GraceStep::Expired {
                waited: OLD_PEER_GRACE
            }
        );
        // Clearing the game lets the next one start a fresh grace.
        assert_eq!(
            grace.poll(back + Duration::from_secs(3), false, true, None, false),
            GraceStep::Idle
        );
        assert_eq!(
            grace.poll(
                back + Duration::from_secs(4),
                false,
                true,
                Some(ROM_B),
                false
            ),
            GraceStep::WaitingForAnnounce
        );
    }
}
