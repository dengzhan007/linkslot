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
use crate::session::timing::RESTART_NOTE;
use crate::transport::channel::NETPACKET_RELIABLE;

/// What one inbound frame read off the session wire while no game is attached
/// means to the session pump.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SessionInbound {
    /// Session-window control traffic (`GAME_START`, `PING`, `PONG`, refusals,
    /// clock sync, `GAME_END`): classify it for the UI/policy layer.
    Control,
    /// A stale re-arm request from a cable that was just dropped: ignore it.
    StaleResync,
    /// A stale state signature from a cable that no longer exists: ignore it.
    StaleSignature,
    /// Cable traffic that beat the attach: spool it for the hand-over.
    Cable,
}

/// Classify one inbound session-wire frame in the pump's dispatch order.
pub fn classify_inbound(frame: &[u8]) -> SessionInbound {
    if is_control(frame) {
        SessionInbound::Control
    } else if is_resync(frame) {
        SessionInbound::StaleResync
    } else if is_sig(frame) {
        SessionInbound::StaleSignature
    } else {
        SessionInbound::Cable
    }
}

/// Frames drained from `link_wire` in one pump and whether the wire closed.
pub struct WireBatch {
    pub frames: Vec<Vec<u8>>,
    pub closed: bool,
}

impl Session {
    /// Drain every frame currently readable from `link_wire`; any frame
    /// refreshes the keepalive clock's "peer heard" time. `closed` reports the
    /// wire's closed flag after draining.
    pub fn drain_link_wire(&mut self, now: Instant) -> WireBatch {
        let mut frames = Vec::new();
        let mut closed = false;
        if let Some(wire) = self.link_wire.as_mut() {
            while let Some(frame) = wire.try_recv() {
                frames.push(frame);
            }
            closed = wire.is_closed();
        }
        if !frames.is_empty() {
            self.control.heard(now);
        }
        WireBatch { frames, closed }
    }

    /// The session wire closed: forget the wire and the last announcement.
    /// Returns `true` when a wire was present (the caller notifies the app).
    pub fn drop_closed_wire(&mut self) -> bool {
        if self.link_wire.take().is_some() {
            self.announcer.reset();
            true
        } else {
            false
        }
    }

    /// Hold a cable frame that arrived before the attach, within the pre-attach
    /// caps (512 frames / 4 MiB total). Returns `true` when the frame was stored.
    pub fn spool_cable_frame(&mut self, frame: &[u8]) -> bool {
        // A single-machine hand-over carries the host's whole save state, and an
        // arcade/NeoGeo state runs to several hundred KiB. The old 256 KiB
        // ceiling truncated exactly that transfer, so the joiner could never
        // prime (and the retry then glued two partial states together).
        const MAX_FRAMES: usize = 512;
        const MAX_BYTES: usize = 4 * 1024 * 1024;
        let bytes: usize = self.pending_wire.iter().map(Vec::len).sum();
        if self.pending_wire.len() >= MAX_FRAMES || bytes + frame.len() > MAX_BYTES {
            return false;
        }
        self.pending_wire.push(frame.to_vec());
        true
    }

    /// Take all frames spooled before the attach, in arrival order, clearing the
    /// spool (the hand-over puts them back in front of the live socket).
    pub fn take_pending_wire(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.pending_wire)
    }

    /// The cable detached from the game, session kept: forget handshake/attach
    /// times and pre-attach frames, restart the old-peer grace, clear the peer
    /// game and the last announcement. Returns nothing; the caller handles the
    /// emulator hand-back, `link_attached`, App notifications and goodbye packet.
    pub fn reset_after_detach(&mut self, now: Instant) {
        self.link_attached = false;
        self.link_handshake = None;
        self.attached_at = None;
        self.pending_wire.clear();
        self.grace.wire_returned(now);
        self.peer_game = None;
        self.announcer.reset();
    }

    /// Record a new cable attach at `now`. For a lockstep cable (`cable == true`)
    /// the pair hand-over clock restarts at `progress` and the handshake wait
    /// starts (both ends hold still until the pair is armed); for netpacket the
    /// handshake wait is cleared (gpSP's own handshake owns the timing).
    ///
    /// Marks the cable attached and clears the follow switch, the host-waiting
    /// hint and the previous ended cart. Returns whether this attach is the
    /// joiner receiving a quick restart of the cart the host just ended
    /// (`client_id != 0` within `RESTART_NOTE`) — the caller tells the player.
    pub fn begin_attach(
        &mut self,
        now: Instant,
        cable: bool,
        progress: u64,
        client_id: u16,
        rom: [u8; 32],
    ) -> bool {
        if cable {
            self.arm.restart(now, progress);
            self.link_handshake = Some(now);
        } else {
            self.link_handshake = None;
        }
        self.link_attached = true;
        self.attached_at = Some(now);
        self.following = None;
        let restarted = client_id != 0
            && self.ended_rom == Some(rom)
            && self
                .ended_at
                .is_some_and(|at| now.saturating_duration_since(at) < RESTART_NOTE);
        self.ended_rom = None;
        self.ended_at = None;
        self.waiting_noted = None;
        restarted
    }

    /// Send `GAME_END` on the session wire when `tell_peer` is set and a wire
    /// exists. Returns `true` when the packet went out.
    pub fn say_goodbye(&mut self, tell_peer: bool) -> bool {
        if !tell_peer {
            return false;
        }
        let Some(wire) = self.link_wire.as_mut() else {
            return false;
        };
        wire.send(NETPACKET_RELIABLE, &game_end_packet());
        true
    }
}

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
    use crate::transport::channel::Channel;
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
    fn inbound_frames_are_classified_for_the_session_pump() {
        // Control frames, stale cable requests and plain cable traffic.
        assert_eq!(
            classify_inbound(&game_start_packet(&game())),
            SessionInbound::Control
        );
        assert_eq!(classify_inbound(&ping_packet()), SessionInbound::Control);
        assert_eq!(
            classify_inbound(&resync_packet()),
            SessionInbound::StaleResync
        );
        assert_eq!(
            classify_inbound(&sig_packet(5, 77)),
            SessionInbound::StaleSignature
        );
        let hello = Hello {
            version: HELLO_VERSION,
            platform: 3,
            core: 2,
            rom: [7; 32],
            device: [0; HELLO_DEVICE],
        };
        assert_eq!(
            classify_inbound(&hello_packet(hello)),
            SessionInbound::Cable
        );
        assert_eq!(classify_inbound(&encode(1, 2)), SessionInbound::Cable);
    }

    #[test]
    fn draining_the_wire_returns_frames_in_order_and_refreshes_the_keepalive() {
        let t0 = Instant::now();
        let mut session = Session::new(t0);
        // No wire: an empty batch, nothing heard.
        let empty = session.drain_link_wire(t0);
        assert!(empty.frames.is_empty() && !empty.closed);
        assert_eq!(session.control.quiet_for(t0), Duration::ZERO);

        let mut wire = LoopbackLink::default();
        wire.send(0, b"one");
        wire.send(0, b"two");
        session.link_wire = Some(Box::new(wire));
        let later = t0 + Duration::from_secs(4);
        assert_eq!(session.control.quiet_for(later), Duration::from_secs(4));
        let batch = session.drain_link_wire(later);
        assert_eq!(batch.frames, vec![b"one".to_vec(), b"two".to_vec()]);
        assert!(!batch.closed);
        // Any drained frame refreshed the keepalive clock.
        assert_eq!(session.control.quiet_for(later), Duration::ZERO);
        assert!(session.drain_link_wire(later).frames.is_empty());
    }

    #[test]
    fn a_closed_wire_is_dropped_with_its_announcement() {
        let now = Instant::now();
        let mut session = Session::new(now);
        assert!(
            !session.drop_closed_wire(),
            "nothing to drop without a wire"
        );
        session.link_wire = Some(Box::new(LoopbackLink::default()));
        assert!(session.announce_game(&game()));
        assert!(session.drop_closed_wire());
        assert!(session.link_wire.is_none());
        assert!(!session.announcer.is_announced(&game()));
        // The next game announces again.
        session.link_wire = Some(Box::new(LoopbackLink::default()));
        assert!(session.announce_game(&game()));
    }

    #[test]
    fn pre_attach_frames_are_spooled_under_the_caps_and_taken_in_order() {
        let now = Instant::now();
        let mut session = Session::new(now);
        assert!(session.spool_cable_frame(b"a"));
        assert!(session.spool_cable_frame(b"bc"));
        assert_eq!(
            session.take_pending_wire(),
            vec![b"a".to_vec(), b"bc".to_vec()]
        );
        assert!(session.pending_wire.is_empty(), "take clears the spool");
        // Frame-count cap: 512 stored, the 513th is refused.
        for _ in 0..512 {
            assert!(session.spool_cable_frame(b"x"));
        }
        assert!(!session.spool_cable_frame(b"overflow"));
        assert_eq!(session.pending_wire.len(), 512);
        session.pending_wire.clear();
        // Byte cap: a 4 MiB frame fits exactly, the next byte is refused.
        let big = vec![0u8; 4 * 1024 * 1024];
        assert!(session.spool_cable_frame(&big));
        assert!(!session.spool_cable_frame(b"z"));
        assert_eq!(session.pending_wire.len(), 1);
    }

    #[test]
    fn detach_resets_the_session_bookkeeping_and_can_say_goodbye() {
        let old = Instant::now();
        let now = old + Duration::from_secs(10);
        let mut session = Session::new(old);
        session.grace = crate::session::grace::OldPeerGrace::socket_opened(old);
        session.link_attached = true;
        session.link_handshake = Some(old);
        session.attached_at = Some(old);
        assert!(session.spool_cable_frame(b"early"));
        session.peer_game = Some(game());
        assert!(session.announcer.packet_for(&game()).is_some());
        session.link_wire = Some(Box::new(LoopbackLink::default()));

        session.reset_after_detach(now);
        assert!(!session.link_attached, "the detach clears link_attached");
        assert!(session.link_handshake.is_none() && session.attached_at.is_none());
        assert!(session.pending_wire.is_empty());
        assert!(session.peer_game.is_none());
        assert!(!session.announcer.is_announced(&game()));
        assert_eq!(session.grace.since_elapsed(now), Some(Duration::ZERO));
        // The socket itself survives the detach.
        assert!(session.link_wire.is_some());

        // GAME_END only goes out when asked and when a wire exists.
        assert!(!session.say_goodbye(false));
        assert!(session.link_wire.as_mut().unwrap().try_recv().is_none());
        assert!(session.say_goodbye(true));
        let sent = session.link_wire.as_mut().unwrap().try_recv().unwrap();
        assert_eq!(sent, game_end_packet());
        assert!(session.link_wire.as_mut().unwrap().try_recv().is_none());
        session.link_wire = None;
        assert!(!session.say_goodbye(true));
    }

    #[test]
    fn attaching_starts_the_handshake_clock_and_clears_hints() {
        let now = Instant::now();
        let mut session = Session::new(now);
        session.following = Some([7; 32]);
        session.waiting_noted = Some([7; 32]);
        session.ended_rom = Some([7; 32]);
        session.ended_at = Some(now);
        // Host attach on a lockstep cable: never a "host restarted" hint.
        assert!(!session.begin_attach(now, true, 123, 0, [7; 32]));
        assert!(session.link_attached);
        assert_eq!(session.attached_at, Some(now));
        assert_eq!(session.link_handshake, Some(now));
        // The arm clock restarted at progress 123: no stall until it moves.
        assert_eq!(
            session
                .arm
                .stalled_for(now + Duration::from_millis(250), 123),
            Duration::from_millis(250)
        );
        assert!(session.following.is_none());
        assert!(session.waiting_noted.is_none());
        assert!(session.ended_rom.is_none() && session.ended_at.is_none());
        // A netpacket attach clears the pair handshake wait.
        session.link_handshake = Some(now);
        assert!(!session.begin_attach(now, false, 0, 0, [7; 32]));
        assert!(session.link_handshake.is_none());
        assert!(session.link_attached);
    }

    #[test]
    fn a_quick_reattach_of_the_same_cart_is_a_restart_for_the_joiner_only() {
        let t0 = Instant::now();
        let now = t0 + Duration::from_secs(5);
        let mut session = Session::new(t0);
        // Host (client 0) on the same cart is not a joiner restart.
        session.ended_rom = Some([7; 32]);
        session.ended_at = Some(t0);
        assert!(!session.begin_attach(now, false, 0, 0, [7; 32]));
        // Joiner within RESTART_NOTE on the same cart: restart hint.
        session.ended_rom = Some([7; 32]);
        session.ended_at = Some(t0);
        assert!(session.begin_attach(now, false, 0, 1, [7; 32]));
        // Another cart or an old end is not a restart.
        session.ended_rom = Some([8; 32]);
        session.ended_at = Some(t0);
        assert!(!session.begin_attach(now, false, 0, 1, [7; 32]));
        session.ended_rom = Some([7; 32]);
        session.ended_at = Some(t0);
        let late = t0 + Duration::from_secs(21);
        assert!(!session.begin_attach(late, true, 55, 1, [7; 32]));
        assert!(session.link_handshake.is_some());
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
