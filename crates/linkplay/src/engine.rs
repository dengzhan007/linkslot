//! The engine vocabulary shared by every LinkPlay backend.
//!
//! This is the host boundary described in `doc/linkplay-design.md` §5 and §8:
//! a frontend implements [`Host`] (frame counter, local pads, save-state
//! save/restore, optional event callback), and drives an [`Engine`] once per
//! frame. [`Step`] tells the host what happened this tick without blocking.
//!
//! `LockstepEngine` (the V1 protocol engine built on `proto::v1`, `room` and
//! `sync::lockstep`) is the existing implementation and plugs in here in P4;
//! a future `RetroArchEngine` would speak the same vocabulary without using
//! `proto::v1` or `room`. The types are plain data with no I/O and no
//! frontend dependency.

use crate::input::ButtonMask;
use crate::sync::trust::Verdict;

/// A ROM digest in wire order (SHA-256 bytes as carried by `HELLO`/`GAME_START`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct GameDigest(pub [u8; 32]);

/// Where a session currently is.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    /// The version / game / seat handshake is running.
    Handshake,
    /// Peers are known; some seats are still catching up before frame 0.
    Lobby,
    /// Frames are being exchanged.
    Playing,
    /// The session is over; no further frames will run.
    Ended,
}

/// Why the engine cannot run a frame right now (keep rendering / animating).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum WaitReason {
    /// Still dialling or waiting for an incoming connection.
    Connecting,
    /// Exchange of HELLO / LINK_MODE is not finished.
    Handshake,
    /// The peer's state hand-over is still arriving (or READY is pending).
    PeerState,
    /// Seats are being filled or a seat is still catching up.
    Seat,
    /// Waiting for the peer's pad input for the next frame.
    PeerInput,
}

/// Why the game loop must not advance the emulated console right now.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PauseReason {
    /// A re-arm / resynchronisation is in progress.
    Resync { from_frame: u64 },
    /// A joiner seat was lost and the room is deciding whether to continue.
    SeatLost { seat: u8 },
}

/// Why the session ended.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum EndReason {
    /// The local side called leave.
    Left,
    /// The peer sent its end-of-session marker / closed the wire.
    PeerLeft,
    /// A room host closed the room.
    RoomClosed,
    /// A heartbeat/silence timeout fired.
    Lost,
    /// An unrecoverable error ended the session.
    Error,
}

/// Why a seat or the local player left a session.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LeaveReason {
    /// The player asked to leave.
    User,
    /// The link failed with an error.
    Error,
    /// The host closed the room.
    HostClosed,
    /// The seat was dropped (silence, closed wire, late seat never armed).
    SeatLost,
    /// A handshake or arm timeout expired.
    Timeout,
}

/// What the engine wants the host to do for this tick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// Run exactly one frame with these inputs.
    RunFrame(FrameInput),
    /// Nothing to run; keep rendering and call `tick` again later.
    Waiting(WaitReason),
    /// Do not advance the console; the reason says what is being resolved.
    Paused(PauseReason),
    /// The session is finished; the host may close its resources.
    Ended(EndReason),
}

/// One frame's inputs for the host's console.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameInput {
    /// The shared frame number this input is for.
    pub frame: u64,
    /// The four seat masks in seat order (seat 0 = P1).
    pub pads: [ButtonMask; 4],
}

/// Notifications pushed to the host as the session progresses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The session moved to a new phase.
    Phase(Phase),
    /// A joiner seat completed its handshake.
    SeatJoined { seat: u8, name: String },
    /// A joiner seat left or was dropped.
    SeatLeft { seat: u8, reason: LeaveReason },
    /// The peer announced a different game.
    GameMismatch {
        local: GameDigest,
        remote: GameDigest,
    },
    /// The peer speaks a different protocol / wire revision.
    VersionMismatch { local: u8, remote: u8 },
    /// The two sides diverged at `frame`.
    Desync { frame: u64 },
    /// A resynchronisation completed and frames resume from `from_frame`.
    Resynced { from_frame: u64 },
    /// A cross-version trust verdict was reached (see `sync::trust`).
    Trust(Verdict),
}

/// Why a host operation failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostError {
    /// The host's save-state serialisation failed.
    SaveState(String),
    /// The host rejected a restored state.
    LoadState(String),
    /// The host has no core loaded / cannot run a frame.
    NotReady,
}

/// Top-level error categories of a link session (never fatal to single-player).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LinkPlayError {
    /// Port/mode/parameter invalid.
    Config,
    /// Connection failure, timeout or socket I/O.
    Network,
    /// Protocol version incompatible.
    Version,
    /// Game or BIOS identity mismatch.
    Content,
    /// Seat full or invalid.
    Seat,
    /// Serialisation failure / corrupt state.
    State,
    /// Unexpected internal failure.
    Internal,
}

/// The single interface a frontend must implement to drive a [`Engine`].
pub trait Host {
    /// Current frame number; the state machine aligns lockstep against it.
    fn frame(&self) -> u64;

    /// Local input masks for every seat (seat 0 is the host process itself).
    fn poll_input(&mut self) -> [ButtonMask; 4];

    /// Serialise the console state (SLK1 pair/state hand-over, resync).
    fn save_state(&mut self) -> Result<Vec<u8>, HostError>;

    /// Restore a serialised console state.
    fn load_state(&mut self, state: &[u8]) -> Result<(), HostError>;

    /// Battery save (SRAM) to travel with the state, when the console has one.
    /// Default: none, so a host that only implements the required methods is
    /// still a valid [`Host`].
    fn save_ram(&mut self) -> Option<Vec<u8>> {
        None
    }

    /// Restore the battery save that came with a peer's state hand-over.
    /// Default: accepted as a no-op for hosts that have no battery save.
    fn load_save_ram(&mut self, _save: &[u8]) -> Result<(), HostError> {
        Ok(())
    }

    /// Event callback (phase, seats, desync, errors). Default: ignored.
    fn on_event(&mut self, _event: &Event) {}
}

/// Snapshot of a seat for status displays and logs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeatStatus {
    pub seat: u8,
    pub name: String,
    /// Smoothed round-trip time in milliseconds, when measured.
    pub rtt_ms: Option<u32>,
}

/// Read-only view of a running session. Cheap to poll from the UI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub phase: Phase,
    /// Current shared frame number.
    pub frame: u64,
    /// Seats known to the session in seat order (including the local seat).
    pub seats: Vec<SeatStatus>,
    /// How many resynchronisations have completed.
    pub resyncs: u32,
}

impl Default for Status {
    fn default() -> Self {
        Status {
            phase: Phase::Handshake,
            frame: 0,
            seats: Vec::new(),
            resyncs: 0,
        }
    }
}

/// A link engine: something that can be ticked once per frame.
///
/// `LockstepEngine` is the V1 implementation; other engines (for example a
/// RetroArch netplay backend) share [`Host`], [`Event`], [`Step`] and
/// [`Status`] so the host code does not change when the backend does.
pub trait Engine {
    /// Non-blocking: tell the caller what to do next. Call once per frame.
    fn tick(&mut self, host: &mut dyn Host) -> Step;

    /// Current session status.
    fn status(&self) -> Status;

    /// End the session, sending a farewell to peers where the transport allows.
    fn leave(self, reason: LeaveReason);
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NullHost {
        frame: u64,
        polls: u32,
    }

    impl Host for NullHost {
        fn frame(&self) -> u64 {
            self.frame
        }
        fn poll_input(&mut self) -> [ButtonMask; 4] {
            self.polls += 1;
            [ButtonMask(ButtonMask::A); 4]
        }
        fn save_state(&mut self) -> Result<Vec<u8>, HostError> {
            Ok(vec![1, 2, 3])
        }
        fn load_state(&mut self, state: &[u8]) -> Result<(), HostError> {
            if state.is_empty() {
                Err(HostError::LoadState("empty".into()))
            } else {
                Ok(())
            }
        }
    }

    /// A fake engine that only exercises the shared vocabulary.
    struct OneFrameEngine {
        ticked: bool,
    }

    impl Engine for OneFrameEngine {
        fn tick(&mut self, host: &mut dyn Host) -> Step {
            if self.ticked {
                return Step::Ended(EndReason::Left);
            }
            self.ticked = true;
            let pads = host.poll_input();
            host.on_event(&Event::Phase(Phase::Playing));
            Step::RunFrame(FrameInput {
                frame: host.frame(),
                pads,
            })
        }
        fn status(&self) -> Status {
            Status::default()
        }
        fn leave(self, _reason: LeaveReason) {}
    }

    #[test]
    fn a_host_can_be_driven_through_the_engine_boundary() {
        let mut host = NullHost { frame: 7, polls: 0 };
        let mut engine = OneFrameEngine { ticked: false };
        match engine.tick(&mut host) {
            Step::RunFrame(input) => {
                assert_eq!(input.frame, 7);
                assert_eq!(input.pads, [ButtonMask(ButtonMask::A); 4]);
            }
            other => panic!("expected RunFrame, got {other:?}"),
        }
        assert_eq!(host.polls, 1);
        assert_eq!(engine.tick(&mut host), Step::Ended(EndReason::Left));
        assert_eq!(engine.status().phase, Phase::Handshake);
        engine.leave(LeaveReason::User);
    }

    #[test]
    fn host_save_and_load_report_errors_without_panicking() {
        let mut host = NullHost { frame: 0, polls: 0 };
        assert_eq!(host.save_state(), Ok(vec![1, 2, 3]));
        assert!(host.load_state(&[9]).is_ok());
        assert!(matches!(host.load_state(&[]), Err(HostError::LoadState(_))));
        // Default on_event is a no-op and callable.
        host.on_event(&Event::VersionMismatch {
            local: 4,
            remote: 3,
        });
    }

    #[test]
    fn steps_and_events_are_plain_comparable_values() {
        let step = Step::Paused(PauseReason::Resync { from_frame: 118 });
        assert_eq!(
            step.clone(),
            Step::Paused(PauseReason::Resync { from_frame: 118 })
        );
        assert_ne!(step, Step::Waiting(WaitReason::PeerInput));
        let digest = GameDigest([7; 32]);
        let event = Event::SeatJoined {
            seat: 2,
            name: "P2".into(),
        };
        assert_eq!(
            event.clone(),
            Event::SeatJoined {
                seat: 2,
                name: "P2".into()
            }
        );
        let mismatch = Event::GameMismatch {
            local: digest,
            remote: GameDigest([8; 32]),
        };
        assert_ne!(mismatch, Event::Phase(Phase::Handshake));
        let status = Status::default();
        assert_eq!(status.phase, Phase::Handshake);
        assert_eq!(status.frame, 0);
        assert!(status.seats.is_empty());
        assert_eq!(status.resyncs, 0);
    }
}
