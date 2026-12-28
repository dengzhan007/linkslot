//! Keepalive state machine for the session window (before a game attaches).
//!
//! While no game holds the socket the host keeps asking "are you still there?"
//! once a second; five seconds of silence means the peer is gone even though
//! no frame was ever owed. Once a game is attached the lockstep masks are the
//! keepalive and this clock is idle. The frontend's session glue owns the
//! wire and the UI reaction; this module owns the timing decisions.

use std::time::{Duration, Instant};

/// How often a PING is sent while idle in the session window.
pub const PING_EVERY: Duration = Duration::from_secs(1);
/// How long the peer may stay silent before it is considered gone.
pub const QUIET: Duration = Duration::from_secs(5);

/// What the session should do with its keepalive right now.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Keepalive {
    /// Nothing to keep alive: a game holds the socket, or there is no wire.
    Idle,
    /// The peer is alive and the next PING is not due yet.
    Wait,
    /// Send a PING and call [`KeepaliveClock::ping_sent`] with the same `now`.
    Ping,
    /// The peer has been silent for [`QUIET`]; drop the session and tell the UI.
    Quiet,
}

/// `(last heard, last pinged)` timestamps of the session window.
#[derive(Clone, Debug)]
pub struct KeepaliveClock {
    last_heard: Instant,
    pinged: Instant,
}

impl KeepaliveClock {
    pub fn new(now: Instant) -> Self {
        KeepaliveClock {
            last_heard: now,
            pinged: now,
        }
    }

    /// Any frame arrived from the peer: refresh the silence timer.
    pub fn heard(&mut self, now: Instant) {
        self.last_heard = now;
    }

    /// A PING was just sent: schedule the next one a second from now.
    pub fn ping_sent(&mut self, now: Instant) {
        self.pinged = now;
    }

    /// Start both clocks over (a fresh socket, or a reset session window).
    pub fn restart(&mut self, now: Instant) {
        self.last_heard = now;
        self.pinged = now;
    }

    /// How long the peer has been silent.
    pub fn quiet_for(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.last_heard)
    }

    /// How long since the last PING.
    pub fn since_ping(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.pinged)
    }

    /// Decide what the session window should do at `now`. The silence check
    /// runs before the ping check: a dead peer is dropped instead of pinged.
    pub fn tick(&mut self, now: Instant, attached: bool, wire_present: bool) -> Keepalive {
        if attached || !wire_present {
            return Keepalive::Idle;
        }
        if self.quiet_for(now) >= QUIET {
            return Keepalive::Quiet;
        }
        if self.since_ping(now) < PING_EVERY {
            return Keepalive::Wait;
        }
        Keepalive::Ping
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_when_attached_or_without_a_wire() {
        let base = Instant::now();
        let mut clock = KeepaliveClock::new(base);
        let later = base + Duration::from_secs(30);
        assert_eq!(clock.tick(later, true, true), Keepalive::Idle);
        assert_eq!(clock.tick(later, false, false), Keepalive::Idle);
        assert_eq!(clock.tick(later, true, false), Keepalive::Idle);
    }

    #[test]
    fn pings_once_a_second_while_the_peer_is_alive() {
        let base = Instant::now();
        let mut clock = KeepaliveClock::new(base);
        assert_eq!(
            clock.tick(base + Duration::from_millis(999), false, true),
            Keepalive::Wait
        );
        let at = base + Duration::from_secs(1);
        assert_eq!(clock.tick(at, false, true), Keepalive::Ping);
        clock.ping_sent(at);
        assert_eq!(
            clock.tick(at + Duration::from_millis(500), false, true),
            Keepalive::Wait
        );
        assert_eq!(
            clock.tick(at + Duration::from_secs(1), false, true),
            Keepalive::Ping
        );
    }

    #[test]
    fn five_seconds_of_silence_quietens_the_session() {
        let base = Instant::now();
        let mut clock = KeepaliveClock::new(base);
        let at = base + Duration::from_millis(4999);
        assert_eq!(clock.tick(at, false, true), Keepalive::Ping);
        clock.ping_sent(at);
        let quiet = base + Duration::from_secs(5);
        assert_eq!(clock.tick(quiet, false, true), Keepalive::Quiet);
        assert_eq!(clock.quiet_for(quiet), Duration::from_secs(5));
        // A frame before the deadline resets the silence clock and the ping clock.
        clock.heard(base + Duration::from_secs(4));
        assert_eq!(
            clock.quiet_for(base + Duration::from_secs(5)),
            Duration::from_secs(1)
        );
        assert_eq!(
            clock.tick(base + Duration::from_secs(5), false, true),
            Keepalive::Wait
        );
    }

    #[test]
    fn restart_starts_a_fresh_session_window() {
        let base = Instant::now();
        let mut clock = KeepaliveClock::new(base);
        clock.heard(base + Duration::from_secs(2));
        let fresh = base + Duration::from_secs(20);
        clock.restart(fresh);
        assert_eq!(clock.quiet_for(fresh), Duration::ZERO);
        assert_eq!(
            clock.tick(fresh + Duration::from_millis(999), false, true),
            Keepalive::Wait
        );
        assert_eq!(
            clock.tick(fresh + Duration::from_secs(1), false, true),
            Keepalive::Ping
        );
    }
}
