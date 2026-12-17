//! Session-window wire operations: protocol actions the session performs on
//! its own sockets (the frontend supplies the App/UI reactions and logging).
//!
//! These are the pieces of the old frontend `Session` glue that both build a
//! packet and decide whether/when to put it on `link_wire`: announcing the
//! current game, sharing the host clock, refusing a follow invitation, and
//! advancing the keepalive (send PING, or drop a silent peer's wire).

use std::time::Instant;

use crate::proto::v1::*;
use crate::session::keepalive::Keepalive;
use crate::session::state::Session;
use crate::transport::channel::NETPACKET_RELIABLE;

impl Session {
    /// Tell the peer which cart this side is running: sends `GAME_START` on
    /// `link_wire` once per `(rom, core)` and only while a wire exists.
    /// Returns `true` when a packet went out (the caller logs it).
    pub fn announce_game(&mut self, game: &GameStart) -> bool {
        if self.link_wire.is_none() {
            return false;
        }
        let Some(packet) = self.announcer.packet_for(game) else {
            return false;
        };
        if let Some(wire) = self.link_wire.as_mut() {
            wire.send(NETPACKET_RELIABLE, &packet);
        }
        true
    }

    /// Share the host's wall clock: only the host and only once per socket,
    /// and only when a wire exists. Returns `true` when `TIME_SYNC` went out.
    pub fn share_clock(&mut self, is_host: bool, utc: i64, offset_min: i16) -> bool {
        if !self.clock.due(is_host) {
            return false;
        }
        let Some(wire) = self.link_wire.as_mut() else {
            return false;
        };
        let packet = self.clock.packet(utc, offset_min);
        wire.send(NETPACKET_RELIABLE, &packet);
        true
    }

    /// Answer the peer's follow invitation with a refusal on the session wire
    /// (when one exists). Returns `true` when the packet went out.
    pub fn refuse_follow(&mut self, reason: FollowRefusal) -> bool {
        let Some(wire) = self.link_wire.as_mut() else {
            return false;
        };
        wire.send(NETPACKET_RELIABLE, &refuse_packet(reason));
        true
    }

    /// Advance the session keepalive at `now`:
    /// - `Ping`: sends `PING` on the open wire and records the ping time;
    /// - `Quiet`: the peer has been silent too long — drops `link_wire`, the
    ///   peer's game and the last announcement so the next socket starts clean;
    /// - `Idle`/`Wait`: nothing to send.
    ///
    /// Returns the tick so the caller can log/notify the app (e.g. peer lost).
    pub fn tick_keepalive(&mut self, now: Instant) -> Keepalive {
        let wire_present = self.link_wire.is_some();
        let tick = self
            .control
            .keepalive(now, self.link_attached, wire_present);
        match tick {
            Keepalive::Ping => {
                if let Some(wire) = self.link_wire.as_mut() {
                    wire.send(NETPACKET_RELIABLE, &ping_packet());
                    self.control.ping_sent(now);
                }
            }
            Keepalive::Quiet => {
                self.link_wire = None;
                self.peer_game = None;
                self.announcer.reset();
            }
            Keepalive::Idle | Keepalive::Wait => {}
        }
        tick
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::state::Session;
    use crate::transport::loopback::LoopbackLink;
    use std::time::{Duration, Instant};

    fn game() -> GameStart {
        GameStart {
            platform: 3,
            core: 2,
            rom: [7; 32],
            name: "Contra".into(),
        }
    }

    #[test]
    fn announcing_needs_a_wire_and_sends_once_per_game_identity() {
        let now = Instant::now();
        let mut session = Session::new(now);
        // No wire: nothing sent and nothing marked as announced.
        assert!(!session.announce_game(&game()));
        session.link_wire = Some(Box::new(LoopbackLink::default()));
        assert!(session.announce_game(&game()));
        let frame = session.link_wire.as_mut().unwrap().try_recv().unwrap();
        assert_eq!(decode_game_start(&frame), Some(game()));
        // Same identity again: silent, nothing on the wire.
        assert!(!session.announce_game(&game()));
        assert!(session.link_wire.as_mut().unwrap().try_recv().is_none());
    }

    #[test]
    fn clock_sharing_is_host_only_once_per_socket_and_needs_a_wire() {
        let now = Instant::now();
        let mut session = Session::new(now);
        // No wire: the host clock stays owed.
        assert!(!session.share_clock(true, 1_700_000_000, 480));
        session.link_wire = Some(Box::new(LoopbackLink::default()));
        // The joiner never shares.
        assert!(!session.share_clock(false, 1_700_000_000, 480));
        assert!(session.share_clock(true, 1_700_000_000, 480));
        let frame = session.link_wire.as_mut().unwrap().try_recv().unwrap();
        assert_eq!(decode_time_sync(&frame), Some((1_700_000_000, 480)));
        assert!(!session.share_clock(true, 1_700_000_000, 480));
        assert!(session.link_wire.as_mut().unwrap().try_recv().is_none());
    }

    #[test]
    fn a_follow_refusal_goes_out_only_when_a_wire_exists() {
        let now = Instant::now();
        let mut session = Session::new(now);
        assert!(!session.refuse_follow(FollowRefusal::MissingRom));
        session.link_wire = Some(Box::new(LoopbackLink::default()));
        assert!(session.refuse_follow(FollowRefusal::MissingRom));
        let frame = session.link_wire.as_mut().unwrap().try_recv().unwrap();
        assert_eq!(decode_refuse(&frame), Some(FollowRefusal::MissingRom));
        assert!(session.refuse_follow(FollowRefusal::Declined));
    }

    #[test]
    fn keepalive_pings_once_a_second_and_quiet_drops_the_session() {
        let t0 = Instant::now();
        let mut session = Session::new(t0);
        session.peer_game = Some(game());
        session.announcer.packet_for(&game());
        session.link_wire = Some(Box::new(LoopbackLink::default()));
        // Before the first second: waiting, no ping yet.
        assert_eq!(session.tick_keepalive(t0), Keepalive::Wait);
        // One second: the ping goes out and is recorded.
        assert_eq!(
            session.tick_keepalive(t0 + Duration::from_secs(1)),
            Keepalive::Ping
        );
        let frame = session.link_wire.as_mut().unwrap().try_recv().unwrap();
        assert!(is_ping(&frame));
        assert_eq!(
            session.tick_keepalive(t0 + Duration::from_millis(1500)),
            Keepalive::Wait
        );
        // Five seconds of silence: Quiet drops wire, peer game and announcement.
        assert_eq!(
            session.tick_keepalive(t0 + Duration::from_secs(5)),
            Keepalive::Quiet
        );
        assert!(session.link_wire.is_none());
        assert!(session.peer_game.is_none());
        assert!(!session.announcer.is_announced(&game()));
    }

    #[test]
    fn an_attached_pair_is_never_pinged_by_the_window_keepalive() {
        let t0 = Instant::now();
        let mut session = Session::new(t0);
        session.link_attached = true;
        session.link_wire = Some(Box::new(LoopbackLink::default()));
        assert_eq!(
            session.tick_keepalive(t0 + Duration::from_secs(10)),
            Keepalive::Idle
        );
        assert!(session.link_wire.is_some());
        assert!(session.link_wire.as_mut().unwrap().try_recv().is_none());
    }
}
