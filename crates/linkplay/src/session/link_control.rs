//! `LinkControl` — the session-window control channel state machine.
//!
//! While a socket is open but no game is attached, the session window needs to:
//! - decode every incoming session control frame (`GAME_START`, `PING`, `PONG`,
//!   refusals, clock sync, peer-ended);
//! - remember when the peer was last heard and when we last pinged, so it can
//!   send one `PING` a second and declare the peer gone after five seconds of
//!   silence.
//!
//! `LinkControl` bundles those two concerns of `linkplay::session::control` and
//! `linkplay::session::keepalive`. The frontend's session glue keeps the wire
//! and all UI/policy reactions; it asks `LinkControl` what a frame means and
//! what the keepalive clock wants to do.

use std::time::{Duration, Instant};

use crate::session::control::{classify, ControlFrame};
use crate::session::keepalive::{Keepalive, KeepaliveClock};

/// Session-window control state: frame classification plus the keepalive clock.
#[derive(Clone, Debug)]
pub struct LinkControl {
    keepalive: KeepaliveClock,
}

impl LinkControl {
    pub fn new(now: Instant) -> Self {
        LinkControl {
            keepalive: KeepaliveClock::new(now),
        }
    }

    /// A fresh socket / session window opened: restart both clocks.
    pub fn restart(&mut self, now: Instant) {
        self.keepalive.restart(now);
    }

    /// A frame arrived from the peer: refresh the silence timer.
    pub fn heard(&mut self, now: Instant) {
        self.keepalive.heard(now);
    }

    /// Feed one incoming frame. Refreshes the silence timer (any frame counts
    /// as "the peer is alive") and classifies it as session control traffic.
    pub fn on_frame(&mut self, frame: &[u8], now: Instant) -> Option<ControlFrame> {
        self.keepalive.heard(now);
        classify(frame)
    }

    /// What the keepalive wants right now (`Idle`/`Wait`/`Ping`/`Quiet`).
    pub fn keepalive(&mut self, now: Instant, attached: bool, wire_present: bool) -> Keepalive {
        self.keepalive.tick(now, attached, wire_present)
    }

    /// A `PING` was just sent: the next one is due a second later.
    pub fn ping_sent(&mut self, now: Instant) {
        self.keepalive.ping_sent(now);
    }

    /// How long the peer has been silent.
    pub fn quiet_for(&self, now: Instant) -> Duration {
        self.keepalive.quiet_for(now)
    }

    /// How long since the last `PING`.
    pub fn since_ping(&self, now: Instant) -> Duration {
        self.keepalive.since_ping(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::v1::*;
    use std::time::Duration;

    #[test]
    fn a_frame_both_refreshes_the_clock_and_is_classified() {
        let base = Instant::now();
        let mut control = LinkControl::new(base);
        let later = base + Duration::from_secs(4);
        assert_eq!(control.quiet_for(later), Duration::from_secs(4));
        let start = GameStart {
            platform: 3,
            core: 2,
            rom: [7; 32],
            name: "Contra".into(),
        };
        let classified = control.on_frame(&game_start_packet(&start), later);
        assert_eq!(classified, Some(ControlFrame::GameStart(start)));
        assert_eq!(control.quiet_for(later), Duration::ZERO);
        // Non-control traffic still proves the peer is alive, but is not classified.
        let mask = encode(1, 2);
        assert_eq!(
            control.on_frame(&mask, later + Duration::from_secs(1)),
            None
        );
        assert_eq!(
            control.quiet_for(later + Duration::from_secs(1)),
            Duration::ZERO
        );
        assert_eq!(
            control.on_frame(&peer_ended_frame(), later + Duration::from_secs(2)),
            Some(ControlFrame::PeerEnded)
        );
        assert_eq!(
            control.on_frame(&ping_packet(), later + Duration::from_secs(3)),
            Some(ControlFrame::Ping)
        );
    }

    fn peer_ended_frame() -> Vec<u8> {
        game_end_packet().to_vec()
    }

    #[test]
    fn keepalive_flows_through_link_control() {
        let base = Instant::now();
        let mut control = LinkControl::new(base);
        assert_eq!(
            control.keepalive(base + Duration::from_millis(999), false, true),
            Keepalive::Wait
        );
        let ping_at = base + Duration::from_secs(1);
        assert_eq!(control.keepalive(ping_at, false, true), Keepalive::Ping);
        control.ping_sent(ping_at);
        assert_eq!(
            control.keepalive(ping_at + Duration::from_millis(500), false, true),
            Keepalive::Wait
        );
        // Attached (game running) or no wire: idle even long after the last frame.
        assert_eq!(
            control.keepalive(base + Duration::from_secs(60), true, true),
            Keepalive::Idle
        );
        assert_eq!(
            control.keepalive(base + Duration::from_secs(60), false, false),
            Keepalive::Idle
        );
        // Quiet after five seconds of silence, and a heard frame resets it.
        let late = base + Duration::from_secs(5);
        assert_eq!(control.keepalive(late, false, true), Keepalive::Quiet);
        control.heard(late);
        assert_eq!(control.quiet_for(late), Duration::ZERO);
        control.restart(late);
        assert_eq!(control.since_ping(late), Duration::ZERO);
    }
}
