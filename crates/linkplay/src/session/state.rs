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

use crate::session::announce::Announcer;
use crate::session::clock::ClockShare;
use crate::session::grace::OldPeerGrace;
use crate::session::link_control::LinkControl;
use crate::session::preview::PreviewSeats;
use crate::session::room_buffer::RoomReplayBuffer;
use crate::session::roster::RoomBroadcasts;
use crate::session::timing::ArmClock;

/// LinkPlay-owned session-window state machines.
#[derive(Clone, Debug)]
pub struct Session {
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
