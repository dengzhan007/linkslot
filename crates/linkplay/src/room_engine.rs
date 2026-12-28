//! `RoomEngine` — the four-pad Famicom room runtime implementing [`Engine`]
//! over the existing [`RoomHost`]/[`RoomClient`] state machines.
//!
//! A room shares one host console (P1) with up to three joiners (P2–P4). The
//! room runtime owns the handshake, the state hand-over to every late joiner,
//! the per-frame four-pad `PADS` broadcast and the session-level name/roster
//! traffic. This adapter keeps that protocol untouched and exposes it through
//! the common engine vocabulary: the frontend implements [`Host`] for its
//! console and ticks the engine once per frame.
//!
//! The local player's mask lives in seat 0 of [`Host::poll_input`] for both the
//! host and a joiner, matching the legacy worker: the room itself places that
//! mask in its own seat on the wire. State save/restore goes through
//! [`Host::save_state`]/[`Host::load_state`] and [`Host::save_ram`]/
//! [`Host::load_save_ram`]; `run_frame_pads` called by the room only records
//! the frame, and the engine returns it in [`Step::RunFrame`] for the host to
//! execute.

use crate::engine::{
    EndReason, Engine, Event, FrameInput, Host, LeaveReason, Phase, SeatStatus, Status, Step,
    WaitReason,
};
use crate::input::ButtonMask;
use crate::room::{ClientStep, FrameCore, HostStep, RoomClient, RoomError, RoomHost};
use crate::sync::lockstep::Pairing;
use crate::transport::Channel;

/// A four-pad room driving a host console (P1) plus joiner seats.
pub enum RoomEngine {
    /// The room host owns one wire per joiner and is the frame clock.
    Host(RoomHost),
    /// A joiner sends its mask and runs the host's broadcast pads.
    Client(RoomClient),
}

impl RoomEngine {
    /// Open a host room over the joiner wires.
    ///
    /// `state_payload` is the wrapped state blob built by the caller (the
    /// single-machine `single_payload` of the core state and battery save);
    /// it is sent to every joiner at once.
    pub fn host(
        pairing: Pairing,
        joiners: Vec<(u8, Box<dyn Channel>)>,
        state_payload: &[u8],
    ) -> Result<Self, RoomError> {
        Ok(RoomEngine::Host(RoomHost::new(
            pairing,
            joiners,
            state_payload,
        )?))
    }

    /// Open a joiner room starting at `frame` (0 for a fresh room, the host's
    /// current frame for a late joiner).
    pub fn client_at(
        seat: u8,
        capacity: u8,
        pairing: Pairing,
        wire: Box<dyn Channel>,
        frame: u64,
    ) -> Result<Self, RoomError> {
        Ok(RoomEngine::Client(RoomClient::new_at_frame(
            seat, capacity, pairing, wire, frame,
        )?))
    }

    /// Whether this engine is the room host.
    pub fn is_host(&self) -> bool {
        matches!(self, RoomEngine::Host(_))
    }

    /// Both directions of every seat have reached "state restored".
    pub fn armed(&self) -> bool {
        match self {
            RoomEngine::Host(room) => room.armed(),
            RoomEngine::Client(room) => room.armed(),
        }
    }

    /// Joiner seats currently in the room (one for a client, its local seat).
    pub fn seat_count(&self) -> usize {
        match self {
            RoomEngine::Host(room) => room.seat_count(),
            RoomEngine::Client(_) => 1,
        }
    }

    /// The frame the room is about to run next (host clock / joiner cable).
    pub fn frame(&self) -> u64 {
        match self {
            RoomEngine::Host(room) => room.frame(),
            RoomEngine::Client(room) => room.frame(),
        }
    }

    /// Send one session-level packet (the room roster) to every live seat.
    /// The host broadcasts it; a client has no seats to send to.
    pub fn broadcast(&mut self, packet: &[u8]) {
        if let RoomEngine::Host(room) = self {
            room.broadcast(packet);
        }
    }

    /// Add a late seat to a host room, seeded at the host's current frame.
    ///
    /// Returns the frame the new seat starts at when this is a host room;
    /// `Ok(None)` for a client engine, which has no seats to add.
    pub fn add_seat(
        &mut self,
        seat: u8,
        wire: Box<dyn Channel>,
        state_payload: &[u8],
    ) -> Result<Option<u64>, String> {
        match self {
            RoomEngine::Host(room) => match room.add_seat(seat, wire, state_payload) {
                Ok(()) => Ok(Some(room.frame())),
                Err(error) => Err(format!("{error:?}")),
            },
            RoomEngine::Client(_) => Ok(None),
        }
    }

    /// Device names joiners sent to the host since the last poll. A client has
    /// no names to surface.
    pub fn take_names(&mut self) -> Vec<(u8, String)> {
        match self {
            RoomEngine::Host(room) => room.take_names(),
            RoomEngine::Client(_) => Vec::new(),
        }
    }

    /// The newest roster packet a joiner received from the host, if any.
    pub fn take_roster(&mut self) -> Option<Vec<u8>> {
        match self {
            RoomEngine::Host(_) => None,
            RoomEngine::Client(room) => room.take_roster(),
        }
    }

    /// Say goodbye on every room wire (`ROOM_END` for a host, `ROOM_LEAVE` for
    /// a joiner) and wait for each wire to take it. The engine is meant to be
    /// dropped right after, so this may be called before dropping it.
    pub fn goodbye(&mut self) {
        match self {
            RoomEngine::Host(room) => room.say_goodbye(),
            RoomEngine::Client(room) => room.say_goodbye(),
        }
    }

    /// Alias for [`RoomEngine::goodbye`] matching the worker's shutdown path.
    pub fn shutdown_goodbye(&mut self) {
        self.goodbye();
    }
}

/// The room runtime calls `run_frame_pads` when it is ready to run a frame.
/// The frontend executes the returned [`FrameInput`] itself, so this adapter
/// only forwards the state/ram restore the joiner hand-over performs.
struct CaptureCore<'a> {
    host: &'a mut dyn Host,
}

impl FrameCore for CaptureCore<'_> {
    fn run_frame_pads(&mut self, _pads: [ButtonMask; 4]) {}

    fn restore_state(&mut self, state: &[u8]) -> bool {
        self.host.load_state(state).is_ok()
    }

    fn restore_save_ram(&mut self, save: &[u8]) -> bool {
        self.host.load_save_ram(save).is_ok()
    }
}

impl Engine for RoomEngine {
    fn tick(&mut self, host: &mut dyn Host) -> Step {
        // The room's local mask has always been poll_input()[0], for both the
        // host and a joiner; the room places it in its own seat on the wire.
        let local = host.poll_input()[0];
        match self {
            RoomEngine::Host(room) => {
                let step = {
                    let mut core = CaptureCore { host: &mut *host };
                    room.step(&mut core, local)
                };
                match step {
                    HostStep::Ran { frame, pads } => Step::RunFrame(FrameInput { frame, pads }),
                    HostStep::Waiting => Step::Waiting(WaitReason::PeerInput),
                    HostStep::SeatLost(seat) => {
                        host.on_event(&Event::SeatLeft {
                            seat,
                            reason: LeaveReason::SeatLost,
                        });
                        Step::Waiting(WaitReason::Seat)
                    }
                }
            }
            RoomEngine::Client(room) => {
                let step = {
                    let mut core = CaptureCore { host: &mut *host };
                    room.step(&mut core, local)
                };
                match step {
                    ClientStep::Ran { frame, pads } => Step::RunFrame(FrameInput { frame, pads }),
                    ClientStep::Waiting => Step::Waiting(WaitReason::PeerInput),
                    ClientStep::Ended => Step::Ended(EndReason::RoomClosed),
                    ClientStep::Failed => Step::Ended(EndReason::Error),
                }
            }
        }
    }

    fn status(&self) -> Status {
        let ended = match self {
            RoomEngine::Host(_) => false,
            RoomEngine::Client(room) => room.is_ended(),
        };
        let phase = if ended {
            Phase::Ended
        } else if self.armed() {
            Phase::Playing
        } else {
            Phase::Lobby
        };
        let seats = match self {
            RoomEngine::Host(room) => room
                .seats()
                .map(|seat| SeatStatus {
                    seat,
                    name: String::new(),
                    rtt_ms: None,
                })
                .collect(),
            RoomEngine::Client(room) => vec![SeatStatus {
                seat: room.seat(),
                name: String::new(),
                rtt_ms: None,
            }],
        };
        Status {
            phase,
            frame: self.frame(),
            seats,
            resyncs: 0,
        }
    }

    fn leave(mut self, _reason: LeaveReason) {
        self.goodbye();
    }
}
