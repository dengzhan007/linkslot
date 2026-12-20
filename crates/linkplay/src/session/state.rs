//! `Session` — the LinkPlay-owned session-window state.
//!
//! This is the growing part of the frontend's `Session` that is pure link
//! state: the control channel and keepalive clock (`LinkControl`), the game
//! `Announcer`, the old-peer `OldPeerGrace`, the host `ClockShare`, the room
//! `RoomBroadcasts` throttles and `RoomReplayBuffer`, the host preview seats
//! (`PreviewSeats`) and the pair hand-over `ArmClock`.
//!
//! The frontend's `slot::Session` keeps the wires, the emulator handle and the
//! App/UI orchestration; it owns one `linkplay::session::Session` and drives
//! these state machines with its events. Keeping them in one value gives the
//! session-window state a single owner and one constructor, and lets every
//! decision be tested without a frontend.

use std::time::Instant;

use crate::proto::v1::GameStart;
use crate::session::announce::Announcer;
use crate::session::clock::ClockShare;
use crate::session::cross::CrossAttempt;
use crate::session::grace::OldPeerGrace;
use crate::session::handshake::{PendingJoin, PendingMode, PendingSeat};
use crate::session::link_control::LinkControl;
use crate::session::preview::PreviewSeats;
use crate::session::room_buffer::RoomReplayBuffer;
use crate::session::room_state::RoomBook;
use crate::session::roster::RoomBroadcasts;
use crate::session::timing::ArmClock;
use crate::transport::Channel;

/// LinkPlay-owned session-window state machines, sockets and pre-attach frames.
///
/// Not Clone/Debug: the pending handshake holders and the session wires own
/// boxed channel connections.
pub struct Session {
    /// The open session socket between games (pair cable or netpacket); `None`
    /// while a running game holds it.
    pub link_wire: Option<Box<dyn Channel>>,
    /// Room wires while a four-pad room is being assembled. The pair-wise
    /// `link_wire` stays untouched, so the 2P path cannot see them.
    pub room_wires: Vec<(u8, Box<dyn Channel>)>,
    /// Cable frames that arrived before a game attached: the hand-over must
    /// replay them, or a hello sent a moment early is lost and a
    /// Famicom/SFC/MD pair never starts.
    pub pending_wire: Vec<Vec<u8>>,
    /// Incoming control-frame classification + 1 s ping / 5 s silence keepalive.
    pub control: LinkControl,
    /// Last announced `(rom, core)`; sends `GAME_START` only on change.
    pub announcer: Announcer,
    /// Old-peer grace: silent peers only, measured from game start.
    pub grace: OldPeerGrace,
    /// Host TIME_SYNC once per socket.
    pub clock: ClockShare,
    /// Room NAME/ROSTER throttles.
    pub broadcasts: RoomBroadcasts,
    /// Per-seat pre-attach cable frames held for the room runtime.
    pub replay: RoomReplayBuffer,
    /// Seats that already received the host preview still picture.
    pub preview: PreviewSeats,
    /// Pair hand-over stall clock (progress-reset) feeding `pair_arm_expired`.
    pub arm: ArmClock,
    /// A cable is attached to the game that is running.
    pub link_attached: bool,
    /// The room runtime owns the wires and both sides are stepping together.
    pub room_attached: bool,
    /// Waiting for both ends to be restored before the first locked frame: when
    /// the pair handshake started.
    pub link_handshake: Option<Instant>,
    /// When the cable was handed the socket (a hello that never arrives can
    /// time out and retry instead of freezing both ends).
    pub attached_at: Option<Instant>,
    /// The last game that could not link (the hint is said once per cart).
    pub solo_noted: Option<String>,
    /// The game this host is waiting for a peer to join (hint said once).
    pub waiting_noted: Option<[u8; 32]>,
    /// The pause reason last logged, so pacing logs only on change.
    pub speed_note: Option<&'static str>,
    /// Host-side request for a still picture to show joiners while they sit in
    /// the room page, before the live room runtime starts: the receiver half of
    /// the channel the emulator worker answers `request_state` on.
    pub room_preview_rx: Option<std::sync::mpsc::Receiver<Vec<u8>>>,
    /// A link-driven core reload dropped the old core and is waiting for the
    /// replacement to finish loading.
    pub reloading: bool,
    /// A just-connected joiner's socket waiting for the host's LINK_MODE.
    pub pending_mode: Option<PendingMode>,
    /// Host-side accepted sockets waiting for the joiner's LINK_JOIN before
    /// they become a pair cable or a room seat.
    pub pending_joins: Vec<PendingJoin>,
    /// A room-mode socket waiting for the host's SEAT assignment.
    pub pending_seat: Option<PendingSeat>,
    /// Room-assembly bookkeeping: host game announcement, joiner READY sent,
    /// ROOM_START / late-join frame / pending confirmation, first-peer time
    /// for the start grace, status-log time, per-seat seen name and ready.
    pub room: RoomBook,
    /// The game the peer announced (`GAME_START`).
    pub peer_game: Option<GameStart>,
    /// Last same-cart/different-core key already warned/offered.
    pub core_noted: Option<([u8; 32], u8, u8)>,
    /// A cart this side already said no to (or could not find).
    pub refused_rom: Option<[u8; 32]>,
    /// A cart the player agreed to switch to (stop asking until it lands).
    pub following: Option<[u8; 32]>,
    /// The ROM the peer last stopped and when: a quick same-cart re-attach
    /// means the host restarted it.
    pub ended_rom: Option<[u8; 32]>,
    pub ended_at: Option<Instant>,
    /// Cross-version pair refused/blocked this session; do not ask again.
    pub cross_refused: Option<[u8; 32]>,
    /// The cross-version pair was blocked and the hint was already said once.
    pub cross_noted: Option<[u8; 32]>,
    /// A cross-version pair admitted right now (gpSP only): pair identity,
    /// both names and the evidence clock for the end-of-session verdict.
    pub cross: Option<CrossAttempt>,
}

impl Session {
    /// A fresh session window whose clocks start at `now`.
    pub fn new(now: Instant) -> Self {
        Session {
            control: LinkControl::new(now),
            announcer: Announcer::new(),
            grace: OldPeerGrace::new(),
            clock: ClockShare::new(),
            broadcasts: RoomBroadcasts::new(),
            replay: RoomReplayBuffer::new(),
            preview: PreviewSeats::new(),
            arm: ArmClock::new(now),
            link_wire: None,
            room_wires: Vec::new(),
            pending_wire: Vec::new(),
            link_attached: false,
            room_attached: false,
            link_handshake: None,
            attached_at: None,
            solo_noted: None,
            waiting_noted: None,
            speed_note: None,
            room_preview_rx: None,
            reloading: false,
            pending_mode: None,
            pending_joins: Vec::new(),
            pending_seat: None,
            room: RoomBook::new(),
            peer_game: None,
            core_noted: None,
            refused_rom: None,
            following: None,
            ended_rom: None,
            ended_at: None,
            cross_refused: None,
            cross_noted: None,
            cross: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::v1::*;
    use crate::session::keepalive::Keepalive;
    use std::time::Duration;

    fn game() -> GameStart {
        GameStart {
            platform: 3,
            core: 2,
            rom: [7; 32],
            name: "Contra".into(),
        }
    }

    #[test]
    fn a_new_session_window_starts_from_a_clean_state() {
        let now = Instant::now();
        let mut session = Session::new(now);
        // Keepalive clock and control classification are fresh.
        assert_eq!(session.control.keepalive(now, false, true), Keepalive::Wait);
        assert_eq!(session.control.quiet_for(now), Duration::ZERO);
        // Nothing announced yet: the first announce produces a packet.
        assert!(session.announcer.packet_for(&game()).is_some());
        // Host clock still owed; room broadcasts fresh; previews unsent.
        assert!(session.clock.due(true));
        assert!(session.broadcasts.name_packet("LivingRoom").is_some());
        assert!(session.preview.any_unsent([1, 2]));
        // Replay buffer empty, arm clock at zero stall.
        assert!(session.replay.is_empty());
        assert_eq!(session.arm.stalled_for(now, 0), Duration::ZERO);
        // Silent old peer: first poll just starts the grace for its game.
        assert_eq!(
            session.grace.poll(now, false, true, Some([7; 32]), false),
            crate::session::grace::GraceStep::WaitingForAnnounce
        );
        // No socket, room wire or pre-attach frame yet.
        assert!(session.link_wire.is_none());
        assert!(session.room_wires.is_empty());
        assert!(session.pending_wire.is_empty());
        // No runtime attached, no handshake pending, no hint logged yet.
        assert!(!session.link_attached && !session.room_attached);
        assert!(session.link_handshake.is_none() && session.attached_at.is_none());
        assert!(session.solo_noted.is_none() && session.waiting_noted.is_none());
        assert!(session.speed_note.is_none());
        // No preview request in flight and no core reload under way.
        assert!(session.room_preview_rx.is_none());
        assert!(!session.reloading);
        // No socket is waiting for a handshake announcement yet.
        assert!(session.pending_mode.is_none());
        assert!(session.pending_joins.is_empty());
        assert!(session.pending_seat.is_none());
        // Room bookkeeping starts empty with fresh per-seat slots.
        assert!(session.room.announced.is_none());
        assert!(!session.room.ready_sent && !session.room.remote_start);
        assert!(session.room.join_frame.is_none() && !session.room.join_pending);
        assert!(session.room.join_at.is_none() && session.room.status_at.is_none());
        assert!(session.room.seen_name.iter().all(Option::is_none));
        assert!(session.room.seen_ready.iter().all(|ready| !*ready));
        // No peer game, cross-version attempt, refusal or follow bookkeeping yet.
        assert!(session.peer_game.is_none());
        assert!(session.cross.is_none());
        assert!(session.cross_refused.is_none() && session.cross_noted.is_none());
        assert!(session.refused_rom.is_none() && session.following.is_none());
        assert!(session.core_noted.is_none());
        assert!(session.ended_rom.is_none() && session.ended_at.is_none());
    }

    #[test]
    fn the_session_owns_its_channel_wires_and_pre_attach_frames() {
        use crate::transport::loopback::LoopbackLink;
        let now = Instant::now();
        let mut session = Session::new(now);
        let mut pair = LoopbackLink::default();
        pair.send(0, b"hi");
        session.link_wire = Some(Box::new(pair));
        assert_eq!(
            session.link_wire.as_mut().and_then(|wire| wire.try_recv()),
            Some(b"hi".to_vec())
        );
        let mut room = LoopbackLink::default();
        room.send(0, b"room");
        session.room_wires.push((2, Box::new(room)));
        assert_eq!(session.room_wires.len(), 1);
        assert_eq!(session.room_wires[0].0, 2);
        session.pending_wire.push(b"early".to_vec());
        assert_eq!(session.pending_wire.len(), 1);
        session.pending_wire.clear();
        session.room_wires.clear();
        session.link_wire = None;
        assert!(session.link_wire.is_none() && session.room_wires.is_empty());
    }

    #[test]
    fn a_session_holds_the_preview_request_receiver_and_reload_flag() {
        let now = Instant::now();
        let mut session = Session::new(now);
        let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
        tx.send(vec![1, 2, 3]).unwrap();
        session.room_preview_rx = Some(rx);
        let state = session.room_preview_rx.take().unwrap().try_recv().unwrap();
        assert_eq!(state, vec![1, 2, 3]);
        assert!(session.room_preview_rx.is_none());
        session.reloading = true;
        assert!(session.reloading);
        session.reloading = false;
        assert!(!session.reloading);
    }

    #[test]
    fn the_bundled_state_machines_keep_their_own_epochs() {
        let now = Instant::now();
        let mut session = Session::new(now);
        let contra = game();
        session.announcer.packet_for(&contra);
        session.announcer.reset();
        assert!(session.announcer.packet_for(&contra).is_some());
        session.clock.packet(1_700_000_000, 480);
        assert!(!session.clock.due(true));
        session.clock.reset();
        assert!(session.clock.due(true));
        session.preview.mark_sent(1);
        session.preview.reset();
        assert!(session.preview.any_unsent([1]));
        assert!(session.replay.push(2, b"x".to_vec()));
        assert_eq!(session.replay.take(2), vec![b"x".to_vec()]);
        // Replaying any frame refreshes the keepalive clock on control input.
        let later = now + Duration::from_secs(4);
        assert_eq!(session.control.on_frame(b"whatever", later), None);
        assert_eq!(session.control.quiet_for(later), Duration::ZERO);
    }
}
