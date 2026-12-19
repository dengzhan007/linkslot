//! Session-window wire operations: protocol actions the session performs on
//! its own sockets (the frontend supplies the App/UI reactions and logging).
//!
//! These are the pieces of the old frontend `Session` glue that both build a
//! packet and decide whether/when to put it on `link_wire`: announcing the
//! current game, sharing the host clock, refusing a follow invitation, and
//! advancing the keepalive (send PING, or drop a silent peer's wire).

use std::sync::mpsc::TryRecvError;
use std::time::{Duration, Instant};

use crate::proto::v1::*;
use crate::session::cross::cross_candidate;
use crate::session::grace::GraceStep;
use crate::session::handshake::{PendingJoin, PendingMode, PendingSeat};
use crate::session::keepalive::Keepalive;
use crate::session::state::Session;
use crate::session::timing::{hello_overdue, pair_arm_expired, room_arm_wait, RESTART_NOTE};
use crate::sync::trust::PairId;
use crate::transport::channel::{Channel, NETPACKET_RELIABLE};
use crate::types::LinkKind;

/// Result of handing the emulator-released transport back after a detach.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum DetachWire {
    /// The worker handed the session wire back; it is kept as `link_wire`.
    Kept,
    /// The worker owns the wires inside a started room runtime: `None` is normal
    /// and the session wire is left untouched.
    RoomOwns,
    /// The worker lost the socket: the session has no wire any more.
    Lost,
}

/// Outcome of feeding one raw frame to the session's control classifier.
#[derive(Debug)]
pub struct ControlInbound {
    /// The classified control frame (`None` for a non-control frame).
    pub frame: Option<crate::session::ControlFrame>,
    /// This was the first frame proving the peer is a session too (for the
    /// caller's one-time log).
    pub first_from_session_peer: bool,
}

/// What the frontend still has to do after `Session::handle_room_assembly_frame`
/// consumed one room-assembly frame's session-window bookkeeping.
#[derive(Debug)]
pub enum RoomFrameAction {
    /// Nothing for the frontend to do.
    None,
    /// A SEAT packet arrived after the room (locally or remotely) started: the
    /// seat is settled and the packet was ignored.
    IgnoreSeat { assigned: u8 },
    /// A SEAT assignment for a not-yet-started room.
    Seat { assigned: u8, capacity: u8 },
    /// The seat's NAME changed (the host roster throttle was already reset).
    NameChanged { seat: u8, name: String },
    /// The seat's READY changed (the host roster throttle was reset when the
    /// host saw READY true).
    ReadyChanged { seat: u8, ready: bool },
    /// A host preview picture for a joiner to load.
    Preview(Vec<u8>),
    /// A host removed a leaving seat's wire (`drop_room_seat` already done).
    Left { seat: u8 },
    /// A peer announced ROOM_START (`room.remote_start` already set).
    RemoteStart,
    /// A peer announced which cart it plays.
    PeerGame { seat: u8, game: GameStart },
    /// A roster update for a joiner.
    Roster(Vec<RoomRosterEntry>),
    /// A peer left/closed its side of the room.
    End { seat: u8 },
    /// A pre-attach cable frame was spooled for the runtime.
    Cable,
    /// The pre-attach cable frame buffer is full; the frame was dropped.
    BufferOverflow,
}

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

/// Outcome of advancing the pair/room handshake wait at a poll tick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HandshakeOutcome {
    /// No handshake wait is active.
    Idle,
    /// The pair hand-over is still in progress (or still within its cap).
    Waiting { elapsed: Duration },
    /// Both ends are restored: the wait was cleared; the caller logs the time.
    Armed { elapsed: Duration },
    /// A room attach is waiting for the host to start the room, still in time.
    RoomWaiting { elapsed: Duration, wait: Duration },
    /// The room attach did not arm within `room_arm_wait(four_pad_capable)`.
    RoomExpired { elapsed: Duration },
    /// The pair did not arm: stalled state progress or the absolute cap.
    PairExpired { total: Duration, stalled: Duration },
}

/// Greet a late-joining room seat on its wire: the host's current game
/// (`GAME_START`), `ROOM_START`, and the host device name (`NAME`) so the late
/// joiner's page names the host instead of falling back to a generic label
/// (the normal NAME packet only goes out while the room is still assembling,
/// and this wire skipped that window).
pub fn greet_late_room_joiner(wire: &mut dyn Channel, game: &GameStart, device: &str) {
    wire.send(NETPACKET_RELIABLE, &game_start_packet(game));
    wire.send(NETPACKET_RELIABLE, &room_start_packet());
    wire.send(NETPACKET_RELIABLE, &name_packet(device));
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

    /// Put the frames that arrived before the attach back in front of the live
    /// session wire (via `ReplayLink`), returning the (possibly wrapped) wire
    /// and how many frames were replayed (0 = returned unchanged).
    pub fn take_replay_wire(&mut self, wire: Box<dyn Channel>) -> (Box<dyn Channel>, usize) {
        let pending = self.take_pending_wire();
        let frames = pending.len();
        if pending.is_empty() {
            (wire, 0)
        } else {
            (
                Box::new(crate::transport::replay::ReplayLink::new(pending, wire)),
                frames,
            )
        }
    }

    /// Put the frames a seat sent before its attach back in front of the room
    /// wire (mirroring `take_replay_wire` for the pair path), returning the
    /// wire and the number of frames replayed (0 = returned unchanged).
    pub fn take_room_replay_wire(
        &mut self,
        seat: u8,
        wire: Box<dyn Channel>,
    ) -> (Box<dyn Channel>, usize) {
        let frames = self.replay.take(seat);
        let count = frames.len();
        if frames.is_empty() {
            (wire, 0)
        } else {
            (
                Box::new(crate::transport::replay::ReplayLink::new(frames, wire)),
                count,
            )
        }
    }

    /// The cable detached from the game, session kept: forget handshake/attach
    /// times and pre-attach frames, restart the old-peer grace, clear the peer
    /// game and the last announcement. Returns nothing; the caller handles the
    /// emulator hand-back, `link_attached`, App notifications and goodbye packet.
    /// The emulator released its transport on a detach: `released` is the
    /// session wire the worker handed back, if any. `Some(wire)` keeps it as
    /// `link_wire` for the next game (`Kept`); `None` is normal while a room
    /// runtime holds the wires (`RoomOwns`, wire unchanged); otherwise the
    /// persistent socket is gone (`Lost`, `link_wire` cleared). The caller
    /// warns/tells its app only on `Lost`.
    pub fn release_detach_wire(&mut self, released: Option<Box<dyn Channel>>) -> DetachWire {
        match released {
            Some(wire) => {
                self.link_wire = Some(wire);
                DetachWire::Kept
            }
            None if self.room_attached => DetachWire::RoomOwns,
            None => {
                self.link_wire = None;
                DetachWire::Lost
            }
        }
    }

    pub fn reset_after_detach(&mut self, now: Instant) {
        self.link_attached = false;
        self.link_handshake = None;
        self.attached_at = None;
        self.pending_wire.clear();
        self.grace.wire_returned(now);
        self.peer_game = None;
        self.announcer.reset();
    }

    /// Handle one complete room-assembly frame: classify it with
    /// `classify_room_frame`, perform the session bookkeeping (name/readiness
    /// notes, roster throttle resets, host seat drop, remote start, preview
    /// filtering, cable spooling) and return what the frontend should do next.
    /// `host` is whether this machine owns the room; `app_room_started` is the
    /// frontend's own room-runtime state (used only to ignore a late SEAT).
    pub fn handle_room_assembly_frame(
        &mut self,
        seat: u8,
        frame: Vec<u8>,
        host: bool,
        app_room_started: bool,
    ) -> RoomFrameAction {
        use crate::session::room_wire::{classify_room_frame, RoomWireFrame};
        match classify_room_frame(&frame) {
            RoomWireFrame::Seat { assigned, capacity } => {
                if self.room.remote_start || app_room_started {
                    RoomFrameAction::IgnoreSeat { assigned }
                } else {
                    RoomFrameAction::Seat { assigned, capacity }
                }
            }
            RoomWireFrame::Name(name) => {
                if self.room.note_name(seat, &name) {
                    if host {
                        self.broadcasts.reset_roster();
                    }
                    RoomFrameAction::NameChanged { seat, name }
                } else {
                    RoomFrameAction::None
                }
            }
            RoomWireFrame::Ready(ready) => {
                if self.room.note_ready(seat, ready) {
                    if host && ready {
                        self.broadcasts.reset_roster();
                    }
                    RoomFrameAction::ReadyChanged { seat, ready }
                } else {
                    RoomFrameAction::None
                }
            }
            RoomWireFrame::Preview(state) => {
                if host {
                    RoomFrameAction::None
                } else {
                    RoomFrameAction::Preview(state)
                }
            }
            RoomWireFrame::Leave => {
                if host {
                    let _ = self.drop_room_seat(seat);
                    RoomFrameAction::Left { seat }
                } else {
                    RoomFrameAction::None
                }
            }
            RoomWireFrame::Start => {
                self.room.remote_start = true;
                RoomFrameAction::RemoteStart
            }
            RoomWireFrame::GameStart(game) => RoomFrameAction::PeerGame { seat, game },
            RoomWireFrame::Roster(entries) => RoomFrameAction::Roster(entries),
            RoomWireFrame::End => RoomFrameAction::End { seat },
            RoomWireFrame::Cable => {
                if self.spool_room_frame(seat, frame) {
                    RoomFrameAction::Cable
                } else {
                    RoomFrameAction::BufferOverflow
                }
            }
        }
    }

    /// Announce the host's cart into the room on every assembly wire. Sent on
    /// every pass, not only on change: a joiner that joins after the host
    /// started the room must still hear which cart it is on. Records
    /// `room.announced` as `(rom, core)`.
    pub fn announce_room_game(&mut self, game: &GameStart) {
        let packet = game_start_packet(game);
        for (_, wire) in &mut self.room_wires {
            wire.send(NETPACKET_RELIABLE, &packet);
        }
        self.room.announced = Some((game.rom, game.core));
    }

    /// Send NAME to every assembly wire when the device name packet changed
    /// since the last send. Returns `true` when a packet was produced (it is
    /// recorded even if no wire is connected yet, matching the throttle).
    pub fn send_device_name_to_wires(&mut self, device: &str) -> bool {
        let Some(packet) = self.broadcasts.name_packet(device) else {
            return false;
        };
        for (_, wire) in &mut self.room_wires {
            wire.send(NETPACKET_RELIABLE, &packet);
        }
        true
    }

    /// A ready joiner sends its one-shot READY on the assembly wires, once a
    /// wire exists. Returns `true` when it went out now (`false` if it was
    /// already sent or there is no wire yet). The caller decides whether the
    /// local player is ready.
    pub fn send_room_ready(&mut self) -> bool {
        if self.room.ready_sent || self.room_wires.is_empty() {
            return false;
        }
        let ready = room_ready_packet(true);
        for (_, wire) in &mut self.room_wires {
            wire.send(NETPACKET_RELIABLE, &ready);
        }
        self.room.ready_sent = true;
        true
    }

    /// Decide whether the host room can start at `now`:
    ///
    /// - stamp `room.join_at` on the first pass with assembly wires (cleared
    ///   while there are none) so the start grace is measured from the first
    ///   connected peer;
    /// - split `room_wires` by `agrees` (`partition_room_wires`): ready seats
    ///   are those whose peer is ready on the host's cart;
    /// - consult `room_start_gate(ready, waiting, waited)`.
    ///
    /// Before `Start` the wires are put back and `None` is returned
    /// (`WaitForReady` keeps only the non-ready wires; `WaitForSeats` keeps all
    /// of them until the grace runs out). On `Start` the kept wires stay in
    /// `room_wires`, `room.join_at` is cleared and the ready wires are returned
    /// for hand-over to the runtime. With no wires the gate waits and the wait
    /// marker stays cleared.
    pub fn take_ready_room_wires(
        &mut self,
        now: Instant,
        agrees: impl FnMut(u8) -> bool,
    ) -> Option<Vec<(u8, Box<dyn Channel>)>> {
        use crate::session::room_wire::{partition_room_wires, room_start_gate, RoomStartGate};
        if self.room_wires.is_empty() {
            self.room.join_at = None;
        } else if self.room.join_at.is_none() {
            self.room.join_at = Some(now);
        }
        let wires = std::mem::take(&mut self.room_wires);
        let (ready, keep) = partition_room_wires(wires, agrees);
        let waited = self
            .room
            .join_at
            .map(|at| now.saturating_duration_since(at));
        match room_start_gate(ready.len(), keep.len(), waited) {
            RoomStartGate::WaitForReady => {
                self.room_wires = keep;
                None
            }
            RoomStartGate::WaitForSeats => {
                self.room_wires = keep;
                self.room_wires.extend(ready);
                None
            }
            RoomStartGate::Start => {
                self.room_wires = keep;
                self.room.join_at = None;
                Some(ready)
            }
        }
    }

    /// A peer's `ROOM_START` frame was classified on an assembly wire: the
    /// room has been remotely started (the frontend then closes the room page
    /// and follows the host's start).
    pub fn note_remote_start(&mut self) {
        self.room.remote_start = true;
    }

    /// Whether an assembly wire for `seat` is currently held.
    pub fn has_room_seat(&self, seat: u8) -> bool {
        self.room_wires.iter().any(|(s, _)| *s == seat)
    }

    /// There is no local session game right now: forget the cart the room last
    /// announced (the next game announces itself again).
    pub fn clear_room_announcement(&mut self) {
        self.room.announced = None;
    }

    /// Whether the periodic room status log is due at `now`: true when no
    /// status was noted yet or the last one is at least `every` old. Marks
    /// `now` as the status time when it returns true.
    pub fn room_status_due(&mut self, now: Instant, every: Duration) -> bool {
        if self
            .room
            .status_at
            .is_some_and(|at| now.saturating_duration_since(at) < every)
        {
            return false;
        }
        self.room.status_at = Some(now);
        true
    }

    /// Seats whose room assembly wire has already been closed by the peer
    /// (only meaningful before the room runtime started). The caller drops
    /// each seat (host) or reconnects the joiner.
    pub fn closed_room_seats(&self) -> Vec<u8> {
        self.room_wires
            .iter()
            .filter_map(|(seat, wire)| wire.is_closed().then_some(*seat))
            .collect()
    }

    /// Drain every queued frame from all room assembly wires as `(seat, frame)`
    /// pairs for the caller's `classify_room_frame` loop.
    pub fn drain_room_frames(&mut self) -> Vec<(u8, Vec<u8>)> {
        let mut frames = Vec::new();
        for (seat, wire) in &mut self.room_wires {
            while let Some(frame) = wire.try_recv() {
                frames.push((*seat, frame));
            }
        }
        frames
    }

    /// The room roster packet to broadcast through a running room runtime:
    /// returns `(entries, packet)` when the roster changed since the last
    /// packet, or `None` when it was unchanged. The caller sends the packet on
    /// the runtime's wires and logs.
    pub fn roster_packet_for(&mut self, roster: Vec<RoomRosterEntry>) -> Option<(usize, Vec<u8>)> {
        let entries = roster.len();
        let packet = self.broadcasts.roster_packet(roster)?;
        Some((entries, packet))
    }

    /// A fresh `SEAT` was assigned on a new room wire: NAME and READY are
    /// one-shot on the session, so forget that they were sent. Otherwise the
    /// fresh host looks at a seat with no name or that is never ready.
    pub fn note_fresh_room_seat(&mut self) {
        self.broadcasts.reset_name();
        self.room.ready_sent = false;
    }

    /// Send the room roster to every assembly wire when it changed since the
    /// last send (the per-room ROSTER throttle). Returns the number of entries
    /// sent, or `None` when the roster was unchanged (the caller logs).
    pub fn send_room_roster_to_wires(&mut self, roster: Vec<RoomRosterEntry>) -> Option<usize> {
        let (entries, packet) = self.roster_packet_for(roster)?;
        for (_, wire) in &mut self.room_wires {
            wire.send(NETPACKET_RELIABLE, &packet);
        }
        Some(entries)
    }

    /// An existing room runtime accepted a late seat: the roster broadcast
    /// throttle is reset so the next roster pass goes out.
    pub fn note_late_seat_added(&mut self) {
        self.broadcasts.reset_roster();
    }

    /// A host-only late seat started a fresh room from the host's solo game
    /// (`begin_room_host` was just issued with this seat): the room is attached
    /// and both sides are stepping together, and the roster throttle is reset.
    /// Unlike `room_runtime_started` this is a solo-to-room hand-off and does
    /// not touch any 2P handshake wait; the caller notifies the app.
    pub fn late_seat_started_room(&mut self) {
        self.room_attached = true;
        self.link_attached = true;
        self.broadcasts.reset_roster();
    }

    /// Tell the ready seats the room is starting (`ROOM_START`) and tell every
    /// leftover assembly wire (a joiner that never agreed on the cart) that
    /// the room started without it: `ROOM_END` plus `send_end`, then drop
    /// those kept wires. Wires that never agreed must not get START — the
    /// joiner would close its room page for a room it cannot enter and then
    /// hang, because after the attach nobody reads that socket again.
    ///
    /// `ready` are the wires that will be handed to the room runtime; they are
    /// only sent to and kept in the caller's list.
    pub fn start_room_host(&mut self, ready: &mut [(u8, Box<dyn Channel>)]) {
        let start_packet = room_start_packet();
        for (_, wire) in ready.iter_mut() {
            wire.send(NETPACKET_RELIABLE, &start_packet);
        }
        if !self.room_wires.is_empty() {
            let end_packet = room_end_packet();
            for (_, wire) in &mut self.room_wires {
                wire.send(NETPACKET_RELIABLE, &end_packet);
                wire.send_end();
            }
            self.room_wires.clear();
        }
    }

    /// Remove `seat` from the room assembly wires and tell the remaining seats
    /// with `SEAT_LOST`: drop the seat's wire when present, send
    /// `seat_lost_packet(seat)` on every remaining room wire, reset the roster
    /// throttle and clear `room.join_at` when no wires remain.
    ///
    /// Returns whether the seat's wire was found and removed. The caller tells
    /// the app (peer lost / release seat) and logs.
    pub fn drop_room_seat(&mut self, seat: u8) -> bool {
        let at = self.room_wires.iter().position(|(s, _)| *s == seat);
        let removed = at.is_some();
        if let Some(at) = at {
            self.room_wires.remove(at);
        }
        let lost = seat_lost_packet(seat);
        for (_, wire) in &mut self.room_wires {
            wire.send(NETPACKET_RELIABLE, &lost);
        }
        self.broadcasts.reset_roster();
        if self.room_wires.is_empty() {
            self.room.join_at = None;
        }
        removed
    }

    /// Whether the host should ask the emulator for a preview still picture:
    /// no request is in flight and at least one connected seat has not received
    /// the preview yet.
    pub fn wants_room_preview(&self, seats: impl Iterator<Item = u8>) -> bool {
        self.room_preview_rx.is_none() && self.preview.any_unsent(seats)
    }

    /// Store the receiver of a preview-state request started with the emulator
    /// (`emu.request_state()`).
    pub fn set_preview_request(&mut self, rx: std::sync::mpsc::Receiver<Vec<u8>>) {
        self.room_preview_rx = Some(rx);
    }

    /// Poll the pending preview request: `Some(state)` when the emulator
    /// answered (the request is consumed), keeping the receiver while the
    /// answer is not ready yet, and dropping it when the worker disconnected.
    pub fn poll_preview_state(&mut self) -> Option<Vec<u8>> {
        let rx = self.room_preview_rx.take()?;
        match rx.try_recv() {
            Ok(state) => Some(state),
            Err(TryRecvError::Empty) => {
                self.room_preview_rx = Some(rx);
                None
            }
            Err(TryRecvError::Disconnected) => None,
        }
    }

    /// Send the host preview still picture `state` to every connected seat
    /// that has not received it yet, marking each as sent. Returns how many
    /// seats received it in this call (0 when every seat already had it).
    pub fn send_room_preview(&mut self, state: Vec<u8>) -> usize {
        let packet = room_preview_packet(&state);
        let mut sent = 0;
        for (seat, wire) in &mut self.room_wires {
            if !self.preview.contains(*seat) {
                wire.send(NETPACKET_RELIABLE, &packet);
                self.preview.mark_sent(*seat);
                sent += 1;
            }
        }
        sent
    }

    /// The room runtime was just handed its wire(s) (host `begin_room_host` or
    /// joiner `begin_room_client_at`): the room is attached and both sides are
    /// stepping together. A room does not need the 2P handshake pause (it
    /// refuses to step until every cable is armed itself, and the pause would
    /// stop the state/READY exchange it is waiting for).
    pub fn room_runtime_started(&mut self) {
        self.room_attached = true;
        self.link_attached = true;
        self.link_handshake = None;
    }

    /// Hold a cable-level frame read off a room wire during assembly so the
    /// room runtime can still read it after the handover. Returns `false` when
    /// the replay buffer overflowed and dropped the stale window.
    pub fn spool_room_frame(&mut self, seat: u8, frame: Vec<u8>) -> bool {
        self.replay.push(seat, frame)
    }

    /// Stop the room runtime and clear its assembly state: say `ROOM_END`
    /// (host) or `ROOM_LEAVE` (joiner) on every assembly wire with the
    /// write-waiting `send_sync`, then drop the room wires and replay buffer,
    /// attached flags, handshake wait, announced game, join time, broadcast
    /// throttles, ready flag, seen name/ready, status time, start/join markers
    /// and preview request/seats.
    ///
    /// The caller ends the emulator link first (it owns the wires of a started
    /// room), and tells the app afterwards.
    pub fn stop_room_runtime(&mut self, host: bool) {
        let goodbye = if host {
            room_end_packet()
        } else {
            room_leave_packet()
        };
        for (_, wire) in &mut self.room_wires {
            wire.send_sync(NETPACKET_RELIABLE, &goodbye);
        }
        self.room_attached = false;
        self.link_attached = false;
        self.link_handshake = None;
        self.room_wires.clear();
        self.replay.clear();
        self.room.announced = None;
        self.room.join_at = None;
        self.broadcasts.reset_roster();
        self.broadcasts.reset_name();
        self.room.ready_sent = false;
        self.room.reset_seen();
        self.room.status_at = None;
        self.room.remote_start = false;
        self.room.join_frame = None;
        self.room.join_pending = false;
        self.room_preview_rx = None;
        self.preview.reset();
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

    /// Advance the handshake wait at `now`: `armed` is the emulator's
    /// `link_armed`, `four_pad_capable` selects the room wait width, and
    /// `progress` is the emulator's state-hand-over progress counter. Returns
    /// what the caller should do; on `Armed` the handshake wait is cleared.
    ///
    /// A pair's hand-over is not fixed-size in time: the GBA pair state is
    /// ~1 MB and a 60 KB/s hotspot needs ~17 s for it. The clock that matters
    /// is "state is no longer moving" (`arm.stalled_for`), with a hard cap
    /// (`pair_arm_expired`). A room joiner instead waits for the host to start
    /// the room, which cannot happen until every seat has readied up.
    pub fn poll_handshake(
        &mut self,
        now: Instant,
        armed: bool,
        four_pad_capable: bool,
        progress: u64,
    ) -> HandshakeOutcome {
        let Some(since) = self.link_handshake else {
            return HandshakeOutcome::Idle;
        };
        let elapsed = now.saturating_duration_since(since);
        if armed {
            self.link_handshake = None;
            return HandshakeOutcome::Armed { elapsed };
        }
        if self.room_attached {
            let wait = room_arm_wait(four_pad_capable);
            if elapsed >= wait {
                return HandshakeOutcome::RoomExpired { elapsed };
            }
            return HandshakeOutcome::RoomWaiting { elapsed, wait };
        }
        let stalled = self.arm.stalled_for(now, progress);
        if pair_arm_expired(elapsed, stalled) {
            HandshakeOutcome::PairExpired {
                total: elapsed,
                stalled,
            }
        } else {
            HandshakeOutcome::Waiting { elapsed }
        }
    }

    /// Take the session wire to hand it over to the emulator runtime at attach.
    pub fn take_link_wire(&mut self) -> Option<Box<dyn Channel>> {
        self.link_wire.take()
    }

    /// There is no emulator to hand the wire to: put the session wire back
    /// unchanged.
    pub fn restore_link_wire(&mut self, wire: Box<dyn Channel>) {
        self.link_wire = Some(wire);
    }

    /// The game detached from its shared transport: the session is no longer
    /// attached to a running game.
    pub fn mark_detached(&mut self) {
        self.link_attached = false;
    }

    /// The wires (with their replay bytes now wrapped into the runtime) were
    /// handed over: clear the window's replay buffer.
    pub fn clear_replay(&mut self) {
        self.replay.clear();
    }

    /// Take the host frame a late joiner starts at (`0` when none was reported).
    pub fn take_room_join_frame(&mut self) -> u64 {
        self.room.join_frame.take().unwrap_or(0)
    }

    /// The core-mismatch key already noted to the player, if any.
    pub fn core_noted_key(&self) -> Option<([u8; 32], u8, u8)> {
        self.core_noted
    }

    /// Remember the core-mismatch key just noted to the player.
    pub fn remember_core_noted(&mut self, key: ([u8; 32], u8, u8)) {
        self.core_noted = Some(key);
    }

    /// Take the joiner's pending-mode socket for a handshake scan pass.
    pub fn take_pending_mode(&mut self) -> Option<PendingMode> {
        self.pending_mode.take()
    }

    /// Put the joiner's pending-mode socket back after a pass that did not
    /// decide its mode yet.
    pub fn restore_pending_mode(&mut self, pending: PendingMode) {
        self.pending_mode = Some(pending);
    }

    /// Take all accepted joiner transports for validation this pass.
    pub fn take_pending_joins(&mut self) -> Vec<PendingJoin> {
        std::mem::take(&mut self.pending_joins)
    }

    /// Put the still-waiting joiner transports back.
    pub fn restore_pending_joins(&mut self, joins: Vec<PendingJoin>) {
        self.pending_joins = joins;
    }

    /// Take the room-mode socket waiting for the host's SEAT assignment.
    pub fn take_pending_seat(&mut self) -> Option<PendingSeat> {
        self.pending_seat.take()
    }

    /// Put the room-mode socket back while waiting for SEAT.
    pub fn restore_pending_seat(&mut self, pending: PendingSeat) {
        self.pending_seat = Some(pending);
    }

    /// The app's link is no longer active: forget every held handshake socket
    /// (pending mode, pending joins and the socket waiting for SEAT).
    pub fn clear_pending_handshakes(&mut self) {
        self.pending_mode = None;
        self.pending_joins.clear();
        self.pending_seat = None;
    }

    /// The host is holding the join for confirmation: mark the room join
    /// pending (`room.join_pending`).
    pub fn note_room_join_pending(&mut self) {
        self.room.join_pending = true;
    }

    /// The host reported the frame a late joiner starts at: remember it in
    /// `room.join_frame`.
    pub fn note_room_join_frame(&mut self, frame: u64) {
        self.room.join_frame = Some(frame);
    }

    /// Remember a peer cart as refused for the follow / cross-version question.
    pub fn note_refused_cart(&mut self, rom: [u8; 32]) {
        self.refused_rom = Some(rom);
    }

    /// Hold a freshly accepted joiner transport while waiting for its
    /// `LINK_JOIN` (host side): `seat` is `Some` when it belongs to a four-pad
    /// room offer, `None` for a pair joiner.
    pub fn queue_pending_join(
        &mut self,
        seat: Option<u8>,
        client_id: u16,
        transport: Box<dyn Channel>,
        now: Instant,
    ) {
        self.pending_joins
            .push(crate::session::handshake::PendingJoin::new(
                seat, client_id, transport, now,
            ));
    }

    /// Hold a room-mode socket waiting for the host's SEAT assignment, keeping
    /// the frames that arrived before the mode announcement for replay.
    pub fn queue_pending_seat(
        &mut self,
        transport: Box<dyn Channel>,
        first: Vec<Vec<u8>>,
        now: Instant,
    ) {
        self.pending_seat = Some(crate::session::handshake::PendingSeat::new(
            transport, first, now,
        ));
    }

    /// Begin this joiner's handshake on a freshly accepted transport for
    /// `client_id`: announce our wire version and capability (`LINK_JOIN`), with
    /// our current cart as the optional tail so a pair host can refuse a
    /// different game before its cable opens. Then hold the wire in
    /// `pending_mode` waiting for the host's `LINK_MODE` — never guess pair vs
    /// room from a timeout: the host sends `LINK_MODE` as the first frame on
    /// every accepted socket.
    pub fn begin_joiner_handshake(
        &mut self,
        client_id: u16,
        mut transport: Box<dyn Channel>,
        four_pad_capable: bool,
        game: Option<&GameStart>,
        now: Instant,
    ) {
        let join = match game {
            Some(game) => link_join_packet_with_game(four_pad_capable, game),
            None => link_join_packet(four_pad_capable).to_vec(),
        };
        transport.send(NETPACKET_RELIABLE, &join);
        self.pending_mode = Some(crate::session::handshake::PendingMode::new(
            client_id, transport, now,
        ));
    }

    /// Start the ordinary pair session on a freshly accepted socket at `now`:
    /// wrap the frames that came before the mode decision in a `ReplayLink`,
    /// install it as `link_wire`, and reset every per-socket session state:
    /// not attached, no handshake wait, no peer game, no announcement, host
    /// clock reset, follow/ended/refused cleared, pre-attach frames cleared,
    /// old-peer grace restarted for a fresh socket and the keepalive control
    /// clock restarted (it starts when there is a socket to keep alive, not
    /// when the app booted).
    pub fn install_pair_wire(
        &mut self,
        first: Vec<Vec<u8>>,
        transport: Box<dyn Channel>,
        now: Instant,
    ) {
        self.link_wire = Some(Box::new(crate::transport::replay::ReplayLink::new(
            first, transport,
        )));
        self.link_attached = false;
        self.link_handshake = None;
        self.peer_game = None;
        self.announcer.reset();
        self.clock.reset();
        self.following = None;
        self.ended_rom = None;
        self.ended_at = None;
        self.pending_wire.clear();
        self.attached_at = None;
        self.grace = crate::session::grace::OldPeerGrace::socket_opened(now);
        self.control.restart(now);
        self.refused_rom = None;
    }

    /// Add a verified room seat wire to the assembly, putting the frames that
    /// preceded its `LINK_JOIN`/`SEAT` back in front via `ReplayLink`.
    pub fn push_room_wire_replay(
        &mut self,
        seat: u8,
        first: Vec<Vec<u8>>,
        transport: Box<dyn Channel>,
    ) {
        self.room_wires.push((
            seat,
            Box::new(crate::transport::replay::ReplayLink::new(first, transport)),
        ));
    }

    /// Tell the peer on the session wire the link is over (`send_end`), before
    /// the socket and the radio under it go: a close can be lost with the
    /// access point, so this is sent explicitly.
    pub fn send_end(&mut self) {
        if let Some(wire) = self.link_wire.as_mut() {
            wire.send_end();
        }
    }

    /// The frontend ended the link session through one of its own exits
    /// (menu, peer timeout, BIOS mismatch, cancel, shutdown): say `GAME_END`
    /// on the pair wire (when one exists) and reset the whole session window,
    /// including room assembly wires, replay buffer, peer game and markers.
    /// A started room runtime is stopped separately by the caller first; the
    /// caller also notifies its app (`link_closed`).
    pub fn close_inactive_session(&mut self) {
        self.send_end();
        self.reset_session();
    }

    /// The app ended the session (or no session remains): forget everything
    /// the session window was holding — wire, room assembly wires, replay
    /// buffer, peer game, announcement, core note, attached flags and the
    /// room's start/join markers. The caller has already stopped the room
    /// runtime, returned the emulator transport and said goodbye on the wires.
    pub fn reset_session(&mut self) {
        self.link_attached = false;
        self.link_handshake = None;
        self.peer_game = None;
        self.announcer.reset();
        self.core_noted = None;
        self.link_wire = None;
        self.room_wires.clear();
        self.replay.clear();
        self.room.remote_start = false;
        self.room.join_frame = None;
        self.room.join_pending = false;
    }

    /// Start measuring a cross-version attempt after the cable attached:
    /// records the pair identity (`PairId::new(own.rom, peer.rom)`), both game
    /// names and the evidence clock in `cross`. Returns the pair id for the
    /// trust store.
    pub fn begin_cross_attempt(
        &mut self,
        own: &GameStart,
        peer: &GameStart,
        now: Instant,
    ) -> PairId {
        let pair = PairId::new(&own.rom, &peer.rom);
        self.cross = Some(crate::session::cross::CrossAttempt::start(
            pair.clone(),
            own.name.clone(),
            peer.name.clone(),
            now,
        ));
        pair
    }

    /// Feed the emulator's newest `(rx, tx)` link byte counters to the active
    /// cross-version attempt at `now`: returns the time-to-first-game-data in
    /// milliseconds the one time data starts flowing, or `None` when there is
    /// no cross-version attempt or data had already flowed.
    pub fn observe_cross_data(&mut self, now: Instant, rx: u64, tx: u64) -> Option<u64> {
        self.cross.as_mut()?.evidence.observe(now, rx, tx)
    }

    /// A playing cart cannot link and runs solo: returns `true` the first time
    /// this cart is noted (the player is told once), recording `solo_noted`.
    /// A `None` stem never notes anything; the same cart repeatedly returns
    /// `false`; a different cart is noted again.
    pub fn note_solo_game(&mut self, stem: Option<&str>) -> bool {
        let Some(stem) = stem else {
            return false;
        };
        if self.solo_noted.as_deref() == Some(stem) {
            return false;
        }
        self.solo_noted = Some(stem.to_string());
        true
    }

    /// The player accepted following the host into its cart: record the
    /// peer's announced cart as the one being followed (`None` when no peer
    /// game is known).
    pub fn accept_follow(&mut self) {
        self.following = self.peer_game.as_ref().map(|peer| peer.rom);
    }

    /// The player refused to follow the host: remember the peer's cart (when
    /// one is known) as refused. Returns that cart; the caller sends the
    /// refusal reason on the wire.
    pub fn refuse_follow_peer(&mut self) -> Option<[u8; 32]> {
        let rom = self.peer_game.as_ref().map(|peer| peer.rom);
        if rom.is_some() {
            self.refused_rom = rom;
        }
        rom
    }

    /// Whether the peer's announced cart forms a currently open cross-version
    /// flow with `own` (a cross-version candidate that was not refused).
    pub fn has_open_cross(
        &self,
        own: &GameStart,
        platform_is_gba: bool,
        core_is_gpsp: bool,
        kind: LinkKind,
    ) -> bool {
        self.peer_game.as_ref().is_some_and(|peer| {
            self.cross_flow_open(own, peer, platform_is_gba, core_is_gpsp, kind)
        })
    }

    /// Whether the cross-version flow may still act for `peer`: the peer's cart
    /// was not already refused and `own`/`peer` are a valid cross-version
    /// candidate on this platform/core/link kind (see `cross_candidate`).
    pub fn cross_flow_open(
        &self,
        own: &GameStart,
        peer: &GameStart,
        platform_is_gba: bool,
        core_is_gpsp: bool,
        kind: LinkKind,
    ) -> bool {
        self.cross_refused != Some(peer.rom)
            && cross_candidate(platform_is_gba, core_is_gpsp, kind, own, peer)
    }

    /// A cross-version pair is blocked silently (policy/trust): returns `true`
    /// the first time this peer cart is noted for the diagnostic log, then
    /// `false`. Records `cross_noted`.
    pub fn note_cross_blocked(&mut self, peer_rom: [u8; 32]) -> bool {
        if self.cross_noted == Some(peer_rom) {
            false
        } else {
            self.cross_noted = Some(peer_rom);
            true
        }
    }

    /// The cross-version invitation for `peer_rom` was declined or refused:
    /// remember that cart as refused for both the follow and cross-version
    /// flows. The caller sends the Declined refusal packet and logs.
    pub fn decline_cross(&mut self, peer_rom: [u8; 32]) {
        self.refused_rom = Some(peer_rom);
        self.cross_refused = Some(peer_rom);
    }

    /// The peer announced `start` on the session wire. A refusal or a blocked
    /// note sticks to the cart it was about: a different cart reopens the
    /// follow and cross-version questions, the same one does not nag again.
    /// Records `peer_game = Some(start)` and returns whether `start` agrees
    /// with `own` (same platform, ROM and core; for the caller's log).
    pub fn peer_announced_game(&mut self, start: &GameStart, own: Option<&GameStart>) -> bool {
        if self.refused_rom != Some(start.rom) {
            self.refused_rom = None;
        }
        if self.cross_refused != Some(start.rom) {
            self.cross_refused = None;
        }
        if self.cross_noted != Some(start.rom) {
            self.cross_noted = None;
        }
        let agrees = own.is_some_and(|own| own.agrees(start));
        self.peer_game = Some(start.clone());
        agrees
    }

    /// The peer ended its game on the session wire (`GAME_END`): remember
    /// which cart ended and when, stop following it and forget the peer game.
    /// The caller notifies its app and detaches when attached.
    pub fn note_peer_ended(&mut self, now: Instant) {
        self.ended_rom = self.peer_game.as_ref().map(|peer| peer.rom);
        self.ended_at = Some(now);
        self.following = None;
        self.peer_game = None;
    }

    /// Classify one raw control frame at `now` with `LinkControl::on_frame`.
    /// A classified `PING` is answered with `PONG` on the pair wire right here
    /// (when a wire exists); the caller only logs and reacts to the returned
    /// classification (the control layer never repeats the reply).
    pub fn handle_control_frame(&mut self, frame: &[u8], now: Instant) -> ControlInbound {
        let classified = self.control.on_frame(frame, now);
        let first = self.grace.peer_spoke();
        if matches!(classified, Some(crate::session::ControlFrame::Ping)) {
            self.send_pong();
        }
        ControlInbound {
            frame: classified,
            first_from_session_peer: first,
        }
    }

    /// Answer a session-window `PING` on the pair wire with `PONG` (when a
    /// session wire exists). Returns `true` when the reply was sent.
    pub fn send_pong(&mut self) -> bool {
        let Some(wire) = self.link_wire.as_mut() else {
            return false;
        };
        wire.send(NETPACKET_RELIABLE, &crate::session::pong_reply());
        true
    }

    /// Whether the peer's announced game agrees with `game` (same platform,
    /// ROM and core). False while the peer has not announced a game yet.
    pub fn peer_agrees(&self, game: &GameStart) -> bool {
        self.peer_game
            .as_ref()
            .is_some_and(|peer| game.agrees(peer))
    }

    /// The host noticed it is waiting for a peer to join `game`: returns true
    /// the first time this ROM is noted (the hint is said once per cart).
    pub fn note_waiting_peer(&mut self, game: &GameStart) -> bool {
        if self.waiting_noted == Some(game.rom) {
            false
        } else {
            self.waiting_noted = Some(game.rom);
            true
        }
    }

    /// Whether a host needs its listener re-armed: it is the host, has no
    /// session wire or attached cable, and holds no accepted socket still in a
    /// handshake grace. `pending_joins` holds freshly accepted pair/room wires
    /// waiting for `LINK_JOIN`; `pending_seat` holds a room wire waiting for
    /// `SEAT`. Re-arming either would run `link host` again and reset the
    /// hotspot AP under a connected peer before its handshake or first state
    /// transfer completes.
    pub fn host_needs_waiting(&self, is_host: bool) -> bool {
        is_host
            && self.link_wire.is_none()
            && !self.link_attached
            && self.pending_joins.is_empty()
            && self.pending_seat.is_none()
    }

    /// Advance the old-peer grace for the current session wire: attached and
    /// wire presence come from the session state; the caller supplies its
    /// current game's ROM (if any) and whether a peer game is known.
    pub fn poll_old_peer_grace(
        &mut self,
        now: Instant,
        own_rom: Option<[u8; 32]>,
        peer_game_present: bool,
    ) -> GraceStep {
        let attached = self.link_attached;
        let wire_present = self.link_wire.is_some();
        self.grace
            .poll(now, attached, wire_present, own_rom, peer_game_present)
    }

    /// Whether a single-machine/arcade pair attached at `attached_at` should
    /// retry its attach: the peer HELLO is still missing after
    /// `hello_wait(four_pad_capable)`.
    pub fn peer_hello_overdue(
        &self,
        now: Instant,
        single_machine_pair: bool,
        four_pad_capable: bool,
        peer_hello_missing: bool,
    ) -> bool {
        hello_overdue(
            single_machine_pair,
            self.attached_at.map(|at| now.saturating_duration_since(at)),
            peer_hello_missing,
            four_pad_capable,
        )
    }

    /// No emulator holds the pair handshake: forget the wait.
    pub fn cancel_handshake(&mut self) {
        self.link_handshake = None;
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
    fn replay_wrappers_put_buffered_frames_before_the_live_wire() {
        let now = Instant::now();
        let mut session = Session::new(now);
        // Pair path: buffered frames are replayed first, then the live frame.
        assert!(session.spool_cable_frame(b"early"));
        let mut live = LoopbackLink::default();
        live.send(0, b"live");
        let (mut wire, frames) = session.take_replay_wire(Box::new(live));
        assert_eq!(frames, 1);
        assert_eq!(wire.try_recv().as_deref(), Some(&b"early"[..]));
        assert_eq!(wire.try_recv().as_deref(), Some(&b"live"[..]));
        assert_eq!(wire.try_recv(), None);
        // With nothing buffered the wire comes back unchanged (frames == 0).
        let live = LoopbackLink::default();
        let (_wire, frames) = session.take_replay_wire(Box::new(live));
        assert_eq!(frames, 0);
        // Room path: per-seat frames come before the seat's live frame.
        assert!(session.spool_room_frame(2, b"room-early".to_vec()));
        let mut live = LoopbackLink::default();
        live.send(0, b"room-live");
        let (mut wire, frames) = session.take_room_replay_wire(2, Box::new(live));
        assert_eq!(frames, 1);
        assert_eq!(wire.try_recv().as_deref(), Some(&b"room-early"[..]));
        assert_eq!(wire.try_recv().as_deref(), Some(&b"room-live"[..]));
        let live = LoopbackLink::default();
        let (_wire, frames) = session.take_room_replay_wire(2, Box::new(live));
        assert_eq!(frames, 0);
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
    fn handshake_poll_is_idle_without_a_wait_and_armed_clears_it() {
        let t0 = Instant::now();
        let mut session = Session::new(t0);
        assert_eq!(
            session.poll_handshake(t0 + Duration::from_secs(1), true, false, 0),
            HandshakeOutcome::Idle
        );
        session.link_handshake = Some(t0);
        // Armed wins even while a room is attached; the wait is cleared.
        session.room_attached = true;
        assert_eq!(
            session.poll_handshake(t0 + Duration::from_secs(5), true, false, 0),
            HandshakeOutcome::Armed {
                elapsed: Duration::from_secs(5)
            }
        );
        assert!(session.link_handshake.is_none());
    }

    #[test]
    fn room_handshake_uses_the_capability_width_and_reports_expiry_without_clearing() {
        let t0 = Instant::now();
        let mut session = Session::new(t0);
        session.room_attached = true;
        session.link_handshake = Some(t0);
        // Standard width: 3 s.
        assert_eq!(
            session.poll_handshake(t0 + Duration::from_millis(2999), false, false, 0),
            HandshakeOutcome::RoomWaiting {
                elapsed: Duration::from_millis(2999),
                wait: Duration::from_secs(3),
            }
        );
        assert_eq!(
            session.poll_handshake(t0 + Duration::from_secs(3), false, false, 0),
            HandshakeOutcome::RoomExpired {
                elapsed: Duration::from_secs(3)
            }
        );
        // Four-pad capable: 20 s.
        assert_eq!(
            session.poll_handshake(t0 + Duration::from_secs(19), false, true, 0),
            HandshakeOutcome::RoomWaiting {
                elapsed: Duration::from_secs(19),
                wait: Duration::from_secs(20),
            }
        );
        assert_eq!(
            session.poll_handshake(t0 + Duration::from_secs(20), false, true, 0),
            HandshakeOutcome::RoomExpired {
                elapsed: Duration::from_secs(20)
            }
        );
        assert!(session.link_handshake.is_some(), "the caller ends the room");
    }

    #[test]
    fn pair_handshake_stays_alive_while_state_progress_moves_and_expires_on_stall() {
        let t0 = Instant::now();
        let mut session = Session::new(t0);
        session.link_handshake = Some(t0);
        // 1 s in with no progress: stalled 1 s, still within the 3 s grace.
        assert_eq!(
            session.poll_handshake(t0 + Duration::from_secs(1), false, false, 0),
            HandshakeOutcome::Waiting {
                elapsed: Duration::from_secs(1)
            }
        );
        // Progress moves at 2 s: the stall clock restarts.
        assert_eq!(
            session.poll_handshake(t0 + Duration::from_secs(2), false, false, 100),
            HandshakeOutcome::Waiting {
                elapsed: Duration::from_secs(2)
            }
        );
        // Moving every second keeps a slow transfer alive well past 3 s total.
        assert_eq!(
            session.poll_handshake(t0 + Duration::from_secs(5), false, false, 200),
            HandshakeOutcome::Waiting {
                elapsed: Duration::from_secs(5)
            }
        );
        // No progress from 5 s to 8 s: stalled 3 s -> expired.
        assert_eq!(
            session.poll_handshake(t0 + Duration::from_secs(8), false, false, 200),
            HandshakeOutcome::PairExpired {
                total: Duration::from_secs(8),
                stalled: Duration::from_secs(3),
            }
        );
        // Frozen at the start: expires at the same 3 s stall boundary.
        let mut frozen = Session::new(t0);
        frozen.link_handshake = Some(t0);
        assert_eq!(
            frozen.poll_handshake(t0 + Duration::from_secs(3), false, false, 0),
            HandshakeOutcome::PairExpired {
                total: Duration::from_secs(3),
                stalled: Duration::from_secs(3),
            }
        );
    }

    #[test]
    fn the_session_end_sends_end_on_the_wire_and_resets_the_window() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        struct EndFlag(Arc<AtomicBool>);
        impl Channel for EndFlag {
            fn send(&mut self, _flags: i32, _buf: &[u8]) {}
            fn try_recv(&mut self) -> Option<Vec<u8>> {
                None
            }
            fn send_end(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        let now = Instant::now();
        let mut session = Session::new(now);
        let ended = Arc::new(AtomicBool::new(false));
        session.link_wire = Some(Box::new(EndFlag(ended.clone())));
        // Saying end touches only the wire's end flag.
        session.send_end();
        assert!(ended.load(Ordering::SeqCst));

        // Populate everything the session window can hold.
        session.link_attached = true;
        session.link_handshake = Some(now);
        session.peer_game = Some(game());
        assert!(session.announcer.packet_for(&game()).is_some());
        session.core_noted = Some(([7; 32], 2, 3));
        session
            .room_wires
            .push((2, Box::new(LoopbackLink::default())));
        assert!(session.replay.push(2, b"frame".to_vec()));
        session.room.remote_start = true;
        session.room.join_frame = Some(5);
        session.room.join_pending = true;

        session.reset_session();
        assert!(session.link_wire.is_none());
        assert!(!session.link_attached && session.link_handshake.is_none());
        assert!(session.peer_game.is_none());
        assert!(!session.announcer.is_announced(&game()));
        assert!(session.core_noted.is_none());
        assert!(session.room_wires.is_empty());
        assert!(session.replay.is_empty());
        assert!(!session.room.remote_start);
        assert!(session.room.join_frame.is_none());
        assert!(!session.room.join_pending);
        // With no wire, saying end is a no-op.
        session.send_end();
    }

    #[test]
    fn host_room_start_tells_ready_wires_start_and_ends_the_leftovers() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex};
        struct Recorder {
            sent: Arc<Mutex<Vec<Vec<u8>>>>,
            ends: Arc<AtomicUsize>,
        }
        impl Channel for Recorder {
            fn send(&mut self, _flags: i32, buf: &[u8]) {
                self.sent.lock().unwrap().push(buf.to_vec());
            }
            fn try_recv(&mut self) -> Option<Vec<u8>> {
                None
            }
            fn send_end(&mut self) {
                self.ends.fetch_add(1, Ordering::SeqCst);
            }
        }
        let now = Instant::now();
        let mut session = Session::new(now);
        let ready_sent = Arc::new(Mutex::new(Vec::new()));
        let ready_ends = Arc::new(AtomicUsize::new(0));
        let kept_sent = Arc::new(Mutex::new(Vec::new()));
        let kept_ends = Arc::new(AtomicUsize::new(0));
        let mut ready: Vec<(u8, Box<dyn Channel>)> = vec![
            (
                1,
                Box::new(Recorder {
                    sent: ready_sent.clone(),
                    ends: ready_ends.clone(),
                }),
            ),
            (
                2,
                Box::new(Recorder {
                    sent: ready_sent.clone(),
                    ends: ready_ends.clone(),
                }),
            ),
        ];
        session.room_wires = vec![
            (
                3,
                Box::new(Recorder {
                    sent: kept_sent.clone(),
                    ends: kept_ends.clone(),
                }),
            ),
            (
                4,
                Box::new(Recorder {
                    sent: kept_sent.clone(),
                    ends: kept_ends.clone(),
                }),
            ),
        ];
        session.start_room_host(&mut ready);
        // Both ready wires got ROOM_START and were not ended.
        let expected_start = room_start_packet().to_vec();
        assert_eq!(
            ready_sent.lock().unwrap().as_slice(),
            &[expected_start.clone(), expected_start]
        );
        assert_eq!(ready_ends.load(Ordering::SeqCst), 0);
        assert_eq!(ready.len(), 2, "ready wires stay for the caller");
        // Both leftovers got ROOM_END followed by send_end, then were dropped.
        let expected_end = room_end_packet().to_vec();
        assert_eq!(
            kept_sent.lock().unwrap().as_slice(),
            &[expected_end.clone(), expected_end]
        );
        assert_eq!(kept_ends.load(Ordering::SeqCst), 2);
        assert!(session.room_wires.is_empty());

        // With no leftover wires only the ready seats are told to start.
        let sent = Arc::new(Mutex::new(Vec::new()));
        let ends = Arc::new(AtomicUsize::new(0));
        let mut only: Vec<(u8, Box<dyn Channel>)> = vec![(
            1,
            Box::new(Recorder {
                sent: sent.clone(),
                ends: ends.clone(),
            }),
        )];
        session.start_room_host(&mut only);
        assert_eq!(
            sent.lock().unwrap().as_slice(),
            &[room_start_packet().to_vec()]
        );
        assert_eq!(ends.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn accepted_transports_are_queued_as_pending_join_or_pending_seat() {
        let now = Instant::now();
        let mut session = Session::new(now);
        // A room-mode socket keeps its wire and the frames before LINK_MODE.
        let mut wire = LoopbackLink::default();
        wire.send(0, b"held");
        session.queue_pending_seat(Box::new(wire), vec![b"early".to_vec()], now);
        let seat = session.pending_seat.as_mut().expect("pending seat");
        assert_eq!(seat.first, vec![b"early".to_vec()]);
        assert_eq!(seat.since, now);
        assert_eq!(seat.transport.try_recv().as_deref(), Some(&b"held"[..]));
        // Accepted joiners: a room seat (client 0) and a pair joiner.
        session.queue_pending_join(Some(3), 0, Box::new(LoopbackLink::default()), now);
        session.queue_pending_join(None, 9, Box::new(LoopbackLink::default()), now);
        assert_eq!(session.pending_joins.len(), 2);
        assert_eq!(session.pending_joins[0].seat, Some(3));
        assert_eq!(session.pending_joins[0].client_id, 0);
        assert_eq!(session.pending_joins[0].since, now);
        assert!(session.pending_joins[0].first.is_empty());
        assert_eq!(session.pending_joins[1].seat, None);
        assert_eq!(session.pending_joins[1].client_id, 9);
    }

    #[test]
    fn attach_detach_and_room_start_window_accessors_maintain_their_state() {
        let now = Instant::now();
        let mut session = Session::new(now);
        // Wire hand-over: take leaves none, restore puts it back; no emulator
        // means the same wire returns to the session.
        session.link_wire = Some(Box::new(LoopbackLink::default()));
        let wire = session.take_link_wire().expect("wire taken");
        assert!(session.link_wire.is_none());
        session.restore_link_wire(wire);
        assert!(session.link_wire.is_some());

        // Detached mark clears the attached flag.
        session.link_attached = true;
        session.mark_detached();
        assert!(!session.link_attached);

        // Replay buffer cleared after handing wires to the runtime.
        assert!(session.spool_room_frame(1, b"room-frame".to_vec()));
        assert!(!session.replay.is_empty());
        session.clear_replay();
        assert!(session.replay.is_empty());

        // Late joiner start frame is taken once, 0 when none was reported.
        assert_eq!(session.take_room_join_frame(), 0);
        session.note_room_join_frame(120);
        assert_eq!(session.take_room_join_frame(), 120);
        assert_eq!(session.take_room_join_frame(), 0);

        // Core-mismatch note key: read back after remembering.
        assert!(session.core_noted_key().is_none());
        session.remember_core_noted(([5; 32], 3, 2));
        assert_eq!(session.core_noted_key(), Some(([5; 32], 3, 2)));
    }

    #[test]
    fn pending_handshake_sockets_can_be_taken_restored_and_cleared() {
        let now = Instant::now();
        let mut session = Session::new(now);
        // Pending mode round-trip.
        session.restore_pending_mode(PendingMode::new(5, Box::new(LoopbackLink::default()), now));
        let mode = session.take_pending_mode().expect("mode taken");
        assert_eq!(mode.client_id, 5);
        assert!(session.take_pending_mode().is_none());

        // Pending joins round-trip (empty take stays empty).
        assert!(session.take_pending_joins().is_empty());
        session.restore_pending_joins(vec![PendingJoin::new(
            Some(2),
            0,
            Box::new(LoopbackLink::default()),
            now,
        )]);
        let joins = session.take_pending_joins();
        assert_eq!(joins.len(), 1);
        assert_eq!(joins[0].seat, Some(2));
        assert!(session.take_pending_joins().is_empty());

        // Pending seat round-trip.
        session.restore_pending_seat(PendingSeat::new(
            Box::new(LoopbackLink::default()),
            vec![b"early".to_vec()],
            now,
        ));
        let seat = session.take_pending_seat().expect("seat taken");
        assert_eq!(seat.first, vec![b"early".to_vec()]);
        assert!(session.take_pending_seat().is_none());

        // Room join notes and refused cart.
        assert!(!session.room.join_pending && session.room.join_frame.is_none());
        session.note_room_join_pending();
        session.note_room_join_frame(120);
        assert!(session.room.join_pending);
        assert_eq!(session.room.join_frame, Some(120));
        session.note_refused_cart([3; 32]);
        assert_eq!(session.refused_rom, Some([3; 32]));

        // Inactive app: every held handshake socket is forgotten.
        session.restore_pending_mode(PendingMode::new(1, Box::new(LoopbackLink::default()), now));
        session.restore_pending_joins(vec![PendingJoin::new(
            None,
            2,
            Box::new(LoopbackLink::default()),
            now,
        )]);
        session.restore_pending_seat(PendingSeat::new(
            Box::new(LoopbackLink::default()),
            Vec::new(),
            now,
        ));
        session.clear_pending_handshakes();
        assert!(session.pending_mode.is_none());
        assert!(session.pending_joins.is_empty());
        assert!(session.pending_seat.is_none());
    }

    #[test]
    fn a_joiner_announces_link_join_and_waits_for_link_mode() {
        let now = Instant::now();
        let mut session = Session::new(now);
        session.begin_joiner_handshake(
            7,
            Box::new(LoopbackLink::default()),
            true,
            Some(&game()),
            now,
        );
        let pending = session.pending_mode.as_mut().expect("pending mode");
        assert_eq!(pending.client_id, 7);
        assert_eq!(pending.since, now);
        let frame = pending.transport.try_recv().expect("LINK_JOIN sent");
        let (version, flags, peer_game) = decode_link_join_game(&frame).expect("join tail");
        assert_eq!(version, LINK_PROTOCOL_VERSION);
        assert_eq!(flags & LINK_JOIN_FOUR_PAD, LINK_JOIN_FOUR_PAD);
        assert_eq!(peer_game, Some(game()));
        assert!(pending.transport.try_recv().is_none());

        // No local game yet: the capability flags still go out, without a tail.
        let mut session = Session::new(now);
        session.begin_joiner_handshake(9, Box::new(LoopbackLink::default()), false, None, now);
        let pending = session.pending_mode.as_mut().unwrap();
        let frame = pending.transport.try_recv().unwrap();
        let (version, flags, peer_game) = decode_link_join_game(&frame).unwrap();
        assert_eq!(version, LINK_PROTOCOL_VERSION);
        assert_eq!(flags & LINK_JOIN_FOUR_PAD, 0);
        assert_eq!(peer_game, None);
        assert_eq!(pending.client_id, 9);
    }

    #[test]
    fn installing_a_pair_wire_wraps_first_frames_and_resets_socket_state() {
        let t0 = Instant::now();
        let now = t0 + Duration::from_secs(10);
        let mut session = Session::new(t0);
        // Dirty everything the fresh socket must clear.
        session.link_attached = true;
        session.link_handshake = Some(t0);
        session.peer_game = Some(game());
        session.announcer.packet_for(&game());
        session.clock.packet(1_700_000_000, 0);
        session.following = Some([7; 32]);
        session.ended_rom = Some([7; 32]);
        session.ended_at = Some(t0);
        assert!(session.spool_cable_frame(b"stale"));
        session.attached_at = Some(t0);
        session.refused_rom = Some([7; 32]);
        assert!(!session.clock.due(true));
        let mut live = LoopbackLink::default();
        live.send(0, b"live");
        session.install_pair_wire(vec![b"joined".to_vec()], Box::new(live), now);
        // The replay wrapper delivers the buffered frames first, then live.
        let wire = session.link_wire.as_mut().expect("wire installed");
        assert_eq!(wire.try_recv().as_deref(), Some(&b"joined"[..]));
        assert_eq!(wire.try_recv().as_deref(), Some(&b"live"[..]));
        assert_eq!(wire.try_recv(), None);
        // Every per-socket flag is reset.
        assert!(!session.link_attached);
        assert!(session.link_handshake.is_none());
        assert!(session.peer_game.is_none());
        assert!(!session.announcer.is_announced(&game()));
        assert!(session.clock.due(true));
        assert!(session.following.is_none());
        assert!(session.ended_rom.is_none() && session.ended_at.is_none());
        assert!(session.pending_wire.is_empty());
        assert!(session.attached_at.is_none());
        assert!(session.refused_rom.is_none());
        assert_eq!(session.grace.since_elapsed(now), Some(Duration::ZERO));
        assert_eq!(session.control.quiet_for(now), Duration::ZERO);
    }

    #[test]
    fn a_verified_room_wire_carries_its_early_frames_first() {
        let now = Instant::now();
        let mut session = Session::new(now);
        let mut live = LoopbackLink::default();
        live.send(0, b"live-room");
        session.push_room_wire_replay(2, vec![b"early-room".to_vec()], Box::new(live));
        assert_eq!(session.room_wires.len(), 1);
        assert_eq!(session.room_wires[0].0, 2);
        let wire = &mut session.room_wires[0].1;
        assert_eq!(wire.try_recv().as_deref(), Some(&b"early-room"[..]));
        assert_eq!(wire.try_recv().as_deref(), Some(&b"live-room"[..]));
        assert_eq!(wire.try_recv(), None);
    }

    #[test]
    fn room_assembly_broadcasts_send_game_name_ready_and_roster_on_change() {
        use std::sync::{Arc, Mutex};
        struct Rec(Arc<Mutex<Vec<Vec<u8>>>>);
        impl Channel for Rec {
            fn send(&mut self, _flags: i32, buf: &[u8]) {
                self.0.lock().unwrap().push(buf.to_vec());
            }
            fn try_recv(&mut self) -> Option<Vec<u8>> {
                None
            }
        }
        let now = Instant::now();
        let mut session = Session::new(now);
        // READY needs a wire: without one nothing is sent or marked.
        assert!(!session.send_room_ready());
        assert!(!session.room.ready_sent);
        let sent1 = Arc::new(Mutex::new(Vec::new()));
        let sent2 = Arc::new(Mutex::new(Vec::new()));
        session.room_wires = vec![
            (1, Box::new(Rec(sent1.clone()))),
            (2, Box::new(Rec(sent2.clone()))),
        ];
        // GAME_START goes out on every pass and is recorded.
        session.announce_room_game(&game());
        for sent in [&sent1, &sent2] {
            let frames = sent.lock().unwrap().clone();
            assert_eq!(decode_game_start(&frames[0]), Some(game()));
        }
        assert_eq!(session.room.announced, Some(([7; 32], 2)));

        // NAME only on change (every wire on the first send).
        let before = sent1.lock().unwrap().len();
        assert!(session.send_device_name_to_wires("LivingRoom"));
        let frames = sent2.lock().unwrap().clone();
        assert_eq!(
            decode_name(frames.last().unwrap()).as_deref(),
            Some("LivingRoom")
        );
        let after_first = sent1.lock().unwrap().len();
        assert!(after_first > before);
        assert!(!session.send_device_name_to_wires("LivingRoom"));
        assert_eq!(sent1.lock().unwrap().len(), after_first);
        assert!(session.send_device_name_to_wires("Bedroom"));

        // READY is a one-shot packet on every wire.
        assert!(session.send_room_ready());
        for sent in [&sent1, &sent2] {
            let frames = sent.lock().unwrap().clone();
            assert_eq!(decode_room_ready(frames.last().unwrap()), Some(true));
        }
        let count = sent1.lock().unwrap().len();
        assert!(!session.send_room_ready());
        assert_eq!(sent1.lock().unwrap().len(), count);

        // ROSTER: None when unchanged, Some(entries) and sent on change.
        let entry = RoomRosterEntry {
            seat: 1,
            ready: true,
            name: "Alice".into(),
            game: "Contra".into(),
        };
        assert_eq!(
            session.send_room_roster_to_wires(vec![entry.clone()]),
            Some(1)
        );
        let frames = sent1.lock().unwrap().clone();
        assert_eq!(
            decode_roster(frames.last().unwrap()),
            Some(vec![entry.clone()])
        );
        let count = sent1.lock().unwrap().len();
        assert_eq!(session.send_room_roster_to_wires(vec![entry.clone()]), None);
        assert_eq!(sent1.lock().unwrap().len(), count);
        let mut renamed = entry;
        renamed.name = "Alicia".into();
        assert_eq!(session.send_room_roster_to_wires(vec![renamed]), Some(1));
    }

    #[test]
    fn a_preview_state_is_sent_only_to_seats_that_still_need_it() {
        use std::sync::{Arc, Mutex};
        struct Recorder(Arc<Mutex<Vec<Vec<u8>>>>);
        impl Channel for Recorder {
            fn send(&mut self, _flags: i32, buf: &[u8]) {
                self.0.lock().unwrap().push(buf.to_vec());
            }
            fn try_recv(&mut self) -> Option<Vec<u8>> {
                None
            }
        }
        let now = Instant::now();
        let mut session = Session::new(now);
        let sent1 = Arc::new(Mutex::new(Vec::new()));
        let sent2 = Arc::new(Mutex::new(Vec::new()));
        session.room_wires = vec![
            (1, Box::new(Recorder(sent1.clone()))),
            (2, Box::new(Recorder(sent2.clone()))),
        ];
        session.preview.mark_sent(1);
        assert_eq!(session.send_room_preview(vec![1, 2, 3]), 1);
        // Seat 1 already had it: nothing sent. Seat 2 got the packet and is
        // recorded as sent.
        assert!(sent1.lock().unwrap().is_empty());
        let frames = sent2.lock().unwrap().clone();
        assert_eq!(frames.len(), 1);
        assert_eq!(decode_room_preview(&frames[0]), Some(&[1u8, 2, 3][..]));
        assert!(session.preview.contains(2));
        // Sending again reaches nobody, and the preview request would not be
        // issued for the already-covered seats.
        assert_eq!(session.send_room_preview(vec![9]), 0);
        assert_eq!(sent2.lock().unwrap().len(), 1);
        assert!(!session.wants_room_preview([1, 2].into_iter()));
    }

    #[test]
    fn a_started_room_runtime_marks_both_ends_attached_and_skips_the_handshake_pause() {
        let now = Instant::now();
        let mut session = Session::new(now);
        session.link_handshake = Some(now);
        assert!(!session.room_attached && !session.link_attached);
        session.room_runtime_started();
        assert!(session.room_attached && session.link_attached);
        assert!(session.link_handshake.is_none());
    }

    #[test]
    fn ready_room_wires_wait_with_the_room_state_then_hand_over_only_ready_seats() {
        let t0 = Instant::now();
        let mut session = Session::new(t0);
        // No wires: the gate waits immediately and nothing is stamped.
        assert!(session.take_ready_room_wires(t0, |_| true).is_none());
        assert!(session.room_wires.is_empty() && session.room.join_at.is_none());

        // Two connected seats, none ready yet: collect, stamp the wait start.
        for seat in [1u8, 2] {
            session.push_room_wire_replay(seat, Vec::new(), Box::new(LoopbackLink::default()));
        }
        assert!(session.take_ready_room_wires(t0, |_| false).is_none());
        assert_eq!(session.room.join_at, Some(t0));
        assert_eq!(session.room_wires.len(), 2);

        // Seat 1 ready, seat 2 still announcing: within the grace wait with
        // both wires still held (kept + ready restored).
        assert!(session
            .take_ready_room_wires(t0 + Duration::from_millis(100), |seat| seat == 1)
            .is_none());
        assert_eq!(session.room.join_at, Some(t0));
        let seats: Vec<u8> = session.room_wires.iter().map(|(s, _)| *s).collect();
        assert_eq!(seats.len(), 2);
        assert!(seats.contains(&1) && seats.contains(&2));

        // Past the grace only seat 1 starts; seat 2 remains assembled.
        let ready = session
            .take_ready_room_wires(t0 + crate::session::room_wire::ROOM_START_GRACE, |seat| {
                seat == 1
            })
            .expect("room starts with the ready seat");
        assert_eq!(ready.len(), 1);
        assert_eq!(ready[0].0, 1);
        let kept: Vec<u8> = session.room_wires.iter().map(|(s, _)| *s).collect();
        assert_eq!(kept, vec![2]);
        assert!(session.room.join_at.is_none());

        // All ready: starts at once and clears the wait marker.
        session.push_room_wire_replay(3, Vec::new(), Box::new(LoopbackLink::default()));
        let all = session
            .take_ready_room_wires(t0 + Duration::from_secs(2), |_| true)
            .expect("all remaining seats start");
        assert_eq!(all.len(), 2);
        assert!(session.room_wires.is_empty() && session.room.join_at.is_none());
    }

    #[test]
    fn room_remote_start_seat_presence_and_announcement_reset() {
        let now = Instant::now();
        let mut session = Session::new(now);
        // No room: no seat, nothing announced, not remotely started.
        assert!(!session.has_room_seat(2));
        assert!(session.room.announced.is_none() && !session.room.remote_start);
        // Announcing records the cart; clearing forgets it.
        session.announce_room_game(&game());
        assert_eq!(session.room.announced, Some(([7; 32], 2)));
        session.clear_room_announcement();
        assert!(session.room.announced.is_none());
        // A verified seat is present and disappears with drop_room_seat.
        session.push_room_wire_replay(2, Vec::new(), Box::new(LoopbackLink::default()));
        assert!(session.has_room_seat(2));
        assert!(!session.has_room_seat(1));
        assert!(session.drop_room_seat(2));
        assert!(!session.has_room_seat(2));
        // A classified ROOM_START marks the room remotely started.
        assert!(!session.room.remote_start);
        session.note_remote_start();
        assert!(session.room.remote_start);
        session.note_remote_start();
        assert!(session.room.remote_start);
    }

    #[test]
    fn a_peer_end_remembers_the_ended_cart_and_forgets_follow_and_peer_game() {
        let t0 = Instant::now();
        let mut session = Session::new(t0);
        let mut peer = game();
        peer.rom = [9; 32];
        session.peer_game = Some(peer.clone());
        session.following = Some([9; 32]);
        let now = t0 + Duration::from_secs(3);
        session.note_peer_ended(now);
        assert_eq!(session.ended_rom, Some([9; 32]));
        assert_eq!(session.ended_at, Some(now));
        assert!(session.following.is_none());
        assert!(session.peer_game.is_none());
        // With no peer game known only the time is remembered.
        let mut fresh = Session::new(t0);
        fresh.note_peer_ended(now);
        assert!(fresh.ended_rom.is_none());
        assert_eq!(fresh.ended_at, Some(now));
    }

    #[test]
    fn control_frames_are_classified_and_a_ping_is_answered_inside_the_handler() {
        use crate::session::ControlFrame;
        let now = Instant::now();
        let mut session = Session::new(now);
        // PING on a wire: classified, the first session-peer frame is flagged
        // and one PONG is already queued on the pair wire.
        session.link_wire = Some(Box::new(LoopbackLink::default()));
        let ping = session.handle_control_frame(&ping_packet(), now);
        assert!(matches!(ping.frame, Some(ControlFrame::Ping)));
        assert!(ping.first_from_session_peer);
        {
            let wire = session.link_wire.as_mut().unwrap();
            assert_eq!(wire.try_recv(), Some(crate::session::pong_reply().to_vec()));
            assert_eq!(wire.try_recv(), None);
        }
        // A second PING is answered again but is no longer the first peer frame.
        let again = session.handle_control_frame(&ping_packet(), now);
        assert!(matches!(again.frame, Some(ControlFrame::Ping)));
        assert!(!again.first_from_session_peer);
        assert_eq!(
            session.link_wire.as_mut().unwrap().try_recv(),
            Some(crate::session::pong_reply().to_vec())
        );

        // GAME_START is classified without any automatic wire traffic; the
        // caller decides to reply with its own announcement.
        let start = session.handle_control_frame(&game_start_packet(&game()), now);
        match start.frame {
            Some(ControlFrame::GameStart(got)) => assert_eq!(got, game()),
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(session.link_wire.as_mut().unwrap().try_recv(), None);
        // Non-control traffic yields None.
        let none = session.handle_control_frame(&encode(3, 0x0f0f), now);
        assert!(none.frame.is_none());
        assert!(!none.first_from_session_peer);
    }

    #[test]
    fn room_assembly_frames_are_handled_with_their_session_bookkeeping() {
        let now = Instant::now();
        let mut session = Session::new(now);
        let entry = RoomRosterEntry {
            seat: 1,
            ready: true,
            name: "Alice".into(),
            game: "Contra".into(),
        };
        // SEAT before start is handed to the app; after remote start ignored.
        assert!(matches!(
            session.handle_room_assembly_frame(1, seat_packet(2, 4).to_vec(), true, false),
            RoomFrameAction::Seat {
                assigned: 2,
                capacity: 4
            }
        ));
        session.note_remote_start();
        assert!(matches!(
            session.handle_room_assembly_frame(1, seat_packet(2, 4).to_vec(), true, false),
            RoomFrameAction::IgnoreSeat { assigned: 2 }
        ));
        // The app's own started state also settles the seat.
        let mut fresh = Session::new(now);
        assert!(matches!(
            fresh.handle_room_assembly_frame(1, seat_packet(3, 4).to_vec(), false, true),
            RoomFrameAction::IgnoreSeat { assigned: 3 }
        ));

        // NAME: a change is returned once; as host it resets the roster throttle.
        assert!(session.roster_packet_for(vec![entry.clone()]).is_some());
        let action = session.handle_room_assembly_frame(1, name_packet("Alice"), true, false);
        match action {
            RoomFrameAction::NameChanged { seat, name } => {
                assert_eq!(seat, 1);
                assert_eq!(name, "Alice");
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(session.roster_packet_for(vec![entry.clone()]).is_some());
        assert!(matches!(
            session.handle_room_assembly_frame(1, name_packet("Alice"), true, false),
            RoomFrameAction::None
        ));
        // READY: change returned once; host + ready resets the throttle.
        assert!(session.roster_packet_for(vec![entry.clone()]).is_none());
        assert!(matches!(
            session.handle_room_assembly_frame(1, room_ready_packet(true).to_vec(), true, false),
            RoomFrameAction::ReadyChanged {
                seat: 1,
                ready: true
            }
        ));
        assert!(session.roster_packet_for(vec![entry.clone()]).is_some());
        assert!(matches!(
            session.handle_room_assembly_frame(1, room_ready_packet(true).to_vec(), true, false),
            RoomFrameAction::None
        ));

        // Preview only reaches joiners.
        let preview = room_preview_packet(b"png");
        match session.handle_room_assembly_frame(1, preview.clone(), false, false) {
            RoomFrameAction::Preview(state) => assert_eq!(state, b"png"),
            other => panic!("unexpected {other:?}"),
        }
        assert!(matches!(
            session.handle_room_assembly_frame(1, preview, true, false),
            RoomFrameAction::None
        ));

        // START, GAME_START, ROSTER and END carry their data.
        assert!(matches!(
            session.handle_room_assembly_frame(2, room_start_packet().to_vec(), false, false),
            RoomFrameAction::RemoteStart
        ));
        assert!(session.room.remote_start);
        match session.handle_room_assembly_frame(2, game_start_packet(&game()), false, false) {
            RoomFrameAction::PeerGame { seat, game: start } => {
                assert_eq!(seat, 2);
                assert_eq!(start, game());
            }
            other => panic!("unexpected {other:?}"),
        }
        match session.handle_room_assembly_frame(
            2,
            roster_packet(std::slice::from_ref(&entry)),
            true,
            false,
        ) {
            RoomFrameAction::Roster(entries) => assert_eq!(entries, vec![entry.clone()]),
            other => panic!("unexpected {other:?}"),
        }
        assert!(matches!(
            session.handle_room_assembly_frame(2, room_end_packet().to_vec(), false, false),
            RoomFrameAction::End { seat: 2 }
        ));

        // Host LEAVE removes the seat's wire before reporting the action.
        session.push_room_wire_replay(3, Vec::new(), Box::new(LoopbackLink::default()));
        assert!(matches!(
            session.handle_room_assembly_frame(3, room_leave_packet().to_vec(), true, false),
            RoomFrameAction::Left { seat: 3 }
        ));
        assert!(!session.has_room_seat(3));
        // A joiner's LEAVE is ignored here.
        assert!(matches!(
            session.handle_room_assembly_frame(3, room_leave_packet().to_vec(), false, false),
            RoomFrameAction::None
        ));
        // Pre-attach cable traffic is spooled for the runtime.
        assert!(matches!(
            session.handle_room_assembly_frame(1, encode(7, 0x1234).to_vec(), true, false),
            RoomFrameAction::Cable
        ));
        assert!(!session.replay.is_empty());
    }

    #[test]
    fn room_status_throttle_closed_seats_and_assembly_frame_drain() {
        use std::collections::VecDeque;
        struct TestWire {
            frames: VecDeque<Vec<u8>>,
            closed: bool,
        }
        impl Channel for TestWire {
            fn send(&mut self, _flags: i32, _buf: &[u8]) {}
            fn try_recv(&mut self) -> Option<Vec<u8>> {
                self.frames.pop_front()
            }
            fn is_closed(&self) -> bool {
                self.closed
            }
        }
        let t0 = Instant::now();
        let mut session = Session::new(t0);
        // Status log: due immediately, then once per second, stamping each time.
        assert!(session.room_status_due(t0, Duration::from_secs(1)));
        assert_eq!(session.room.status_at, Some(t0));
        assert!(!session.room_status_due(t0 + Duration::from_millis(999), Duration::from_secs(1)));
        assert_eq!(session.room.status_at, Some(t0));
        assert!(session.room_status_due(t0 + Duration::from_secs(1), Duration::from_secs(1)));
        assert_eq!(session.room.status_at, Some(t0 + Duration::from_secs(1)));

        // Assembly wires: seat 1 open with two frames, seat 2 already closed.
        session.room_wires = vec![
            (
                1,
                Box::new(TestWire {
                    frames: VecDeque::from([b"one".to_vec(), b"two".to_vec()]),
                    closed: false,
                }),
            ),
            (
                2,
                Box::new(TestWire {
                    frames: VecDeque::from([b"three".to_vec()]),
                    closed: true,
                }),
            ),
        ];
        assert_eq!(session.closed_room_seats(), vec![2]);
        assert_eq!(
            session.drain_room_frames(),
            vec![
                (1, b"one".to_vec()),
                (1, b"two".to_vec()),
                (2, b"three".to_vec()),
            ]
        );
        assert!(session.drain_room_frames().is_empty());
        // Closed seats are still reported after their frames were drained.
        assert_eq!(session.closed_room_seats(), vec![2]);
    }

    #[test]
    fn a_fresh_room_seat_forgets_one_shot_name_and_ready_and_roster_packets_throttle() {
        let now = Instant::now();
        let mut session = Session::new(now);
        session.room_wires = vec![(2, Box::new(LoopbackLink::default()))];
        assert!(session.send_room_ready());
        assert!(session.broadcasts.name_packet("LivingRoom").is_some());
        // Same name / READY are throttled away until a fresh SEAT arrives.
        assert!(session.broadcasts.name_packet("LivingRoom").is_none());
        assert!(!session.send_room_ready());
        session.note_fresh_room_seat();
        assert!(session.broadcasts.name_packet("LivingRoom").is_some());
        assert!(session.send_room_ready());

        // The runtime broadcast packet: Some(entries, packet) only on change.
        let entry = RoomRosterEntry {
            seat: 1,
            ready: true,
            name: "Alice".into(),
            game: "Contra".into(),
        };
        let (entries, packet) = session
            .roster_packet_for(vec![entry.clone()])
            .expect("first roster packet");
        assert_eq!(entries, 1);
        assert_eq!(decode_roster(&packet), Some(vec![entry.clone()]));
        assert!(session.roster_packet_for(vec![entry.clone()]).is_none());
        let mut renamed = entry;
        renamed.name = "Alicia".into();
        let (entries, packet) = session
            .roster_packet_for(vec![renamed.clone()])
            .expect("changed roster packet");
        assert_eq!(entries, 1);
        assert_eq!(decode_roster(&packet), Some(vec![renamed]));
    }

    #[test]
    fn late_room_seat_results_update_attach_flags_and_the_roster_throttle() {
        let now = Instant::now();
        let mut session = Session::new(now);
        let entry = RoomRosterEntry {
            seat: 1,
            ready: true,
            name: "Alice".into(),
            game: "Contra".into(),
        };
        // Existing room: only the roster throttle is reset, attach flags stay.
        assert!(session
            .broadcasts
            .roster_packet(vec![entry.clone()])
            .is_some());
        session.note_late_seat_added();
        assert!(session
            .broadcasts
            .roster_packet(vec![entry.clone()])
            .is_some());
        assert!(!session.room_attached && !session.link_attached);
        // Solo host handing off to a fresh room with the late seat: both
        // attach flags set, roster throttle reset, handshake wait untouched.
        session.link_handshake = Some(now);
        session.late_seat_started_room();
        assert!(session.room_attached && session.link_attached);
        assert_eq!(session.link_handshake, Some(now));
        assert!(session.broadcasts.roster_packet(vec![entry]).is_some());
    }

    #[test]
    fn a_late_room_joiner_is_greeted_with_game_start_room_start_and_name() {
        let mut wire = LoopbackLink::default();
        greet_late_room_joiner(&mut wire, &game(), "LivingRoom");
        let first = wire.try_recv().unwrap();
        assert_eq!(decode_game_start(&first), Some(game()));
        let second = wire.try_recv().unwrap();
        assert!(is_room_start(&second));
        let third = wire.try_recv().unwrap();
        assert_eq!(decode_name(&third).as_deref(), Some("LivingRoom"));
        assert!(wire.try_recv().is_none());
    }

    #[test]
    fn preview_requests_are_asked_once_per_connected_seat_and_polled() {
        let now = Instant::now();
        let mut session = Session::new(now);
        // No request in flight; seats 1 and 2 still need the preview.
        assert!(session.wants_room_preview([1, 2].into_iter()));
        let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
        session.set_preview_request(rx);
        // While a request is in flight nothing new is asked, even if seats remain.
        assert!(!session.wants_room_preview([1, 2].into_iter()));
        // No answer yet: None, and the receiver is kept for the next poll.
        assert_eq!(session.poll_preview_state(), None);
        assert!(session.room_preview_rx.is_some());
        tx.send(vec![9, 8, 7]).unwrap();
        assert_eq!(session.poll_preview_state(), Some(vec![9, 8, 7]));
        assert!(session.room_preview_rx.is_none(), "the request is consumed");
        // Marking seats as sent makes the preview unnecessary once all are sent.
        session.preview.mark_sent(1);
        assert!(session.wants_room_preview([1, 2].into_iter()));
        session.preview.mark_sent(2);
        assert!(!session.wants_room_preview([1, 2].into_iter()));
        // A disconnected emulator worker drops the request and reports nothing.
        let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
        session.set_preview_request(rx);
        drop(tx);
        assert_eq!(session.poll_preview_state(), None);
        assert!(session.room_preview_rx.is_none());
    }

    #[test]
    fn dropping_a_room_seat_tells_the_others_and_tracks_join_time() {
        use std::sync::{Arc, Mutex};
        struct Recorder(Arc<Mutex<Vec<Vec<u8>>>>);
        impl Channel for Recorder {
            fn send(&mut self, _flags: i32, buf: &[u8]) {
                self.0.lock().unwrap().push(buf.to_vec());
            }
            fn try_recv(&mut self) -> Option<Vec<u8>> {
                None
            }
        }
        let now = Instant::now();
        let mut session = Session::new(now);
        let sent1 = Arc::new(Mutex::new(Vec::new()));
        let sent2 = Arc::new(Mutex::new(Vec::new()));
        let sent3 = Arc::new(Mutex::new(Vec::new()));
        session.room_wires = vec![
            (1, Box::new(Recorder(sent1.clone()))),
            (2, Box::new(Recorder(sent2.clone()))),
            (3, Box::new(Recorder(sent3.clone()))),
        ];
        session.room.join_at = Some(now);
        // The roster throttle has something recorded, so resetting is visible.
        assert!(session.broadcasts.roster_packet(Vec::new()).is_some());

        // Seat 2 leaves: only the remaining wires hear SEAT_LOST(2).
        assert!(session.drop_room_seat(2));
        let lost2 = seat_lost_packet(2).to_vec();
        assert_eq!(
            sent1.lock().unwrap().as_slice(),
            std::slice::from_ref(&lost2)
        );
        assert!(
            sent2.lock().unwrap().is_empty(),
            "the dropped wire gets nothing"
        );
        assert_eq!(
            sent3.lock().unwrap().as_slice(),
            std::slice::from_ref(&lost2)
        );
        assert_eq!(session.room_wires.len(), 2);
        assert!(session.room.join_at.is_some(), "wires remain");
        // Roster throttle was reset by the drop.
        assert!(session.broadcasts.roster_packet(Vec::new()).is_some());

        // Dropping a seat that is not connected still tells the others and
        // reports false; join time stays while wires remain.
        assert!(!session.drop_room_seat(9));
        assert_eq!(session.room_wires.len(), 2);
        assert!(session.room.join_at.is_some());

        // Dropping the last two seats clears join_at once no wire remains.
        assert!(session.drop_room_seat(1));
        assert!(session.room.join_at.is_some());
        assert!(session.drop_room_seat(3));
        assert!(session.room_wires.is_empty());
        assert!(session.room.join_at.is_none());
    }

    #[test]
    fn room_runtime_stop_says_goodbye_per_role_and_clears_assembly_state() {
        use std::sync::{Arc, Mutex};
        struct Recorder(Arc<Mutex<Vec<Vec<u8>>>>);
        impl Channel for Recorder {
            fn send(&mut self, _flags: i32, buf: &[u8]) {
                self.0.lock().unwrap().push(buf.to_vec());
            }
            fn try_recv(&mut self) -> Option<Vec<u8>> {
                None
            }
        }
        let now = Instant::now();

        // Host: ROOM_END on every queued room wire; state fully cleared.
        let sent = Arc::new(Mutex::new(Vec::new()));
        let mut session = Session::new(now);
        session.room_wires = vec![
            (1, Box::new(Recorder(sent.clone()))),
            (2, Box::new(Recorder(sent.clone()))),
        ];
        session.room_attached = true;
        session.link_attached = true;
        session.link_handshake = Some(now);
        session.replay.push(2, b"cable".to_vec());
        assert!(session.spool_room_frame(3, b"more".to_vec()));
        session.room.announced = Some(([7; 32], 2));
        session.room.join_at = Some(now);
        session.room.ready_sent = true;
        session.room.note_name(1, "Alice");
        session.room.note_ready(1, true);
        session.room.status_at = Some(now);
        session.room.remote_start = true;
        session.room.join_frame = Some(9);
        session.room.join_pending = true;
        let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
        tx.send(vec![1]).unwrap();
        session.room_preview_rx = Some(rx);
        session.preview.mark_sent(1);
        assert!(session.broadcasts.name_packet("LivingRoom").is_some());
        assert!(session.broadcasts.roster_packet(Vec::new()).is_some());

        session.stop_room_runtime(true);
        assert_eq!(
            sent.lock().unwrap().as_slice(),
            &[room_end_packet().to_vec(), room_end_packet().to_vec()]
        );
        assert!(!session.room_attached && !session.link_attached);
        assert!(session.link_handshake.is_none());
        assert!(session.room_wires.is_empty());
        assert!(session.replay.is_empty());
        assert!(session.room.announced.is_none() && session.room.join_at.is_none());
        assert!(!session.room.ready_sent && session.room.status_at.is_none());
        assert!(!session.room.remote_start);
        assert!(session.room.join_frame.is_none() && !session.room.join_pending);
        assert!(session.room.seen_name.iter().all(Option::is_none));
        assert!(session.room.seen_ready.iter().all(|ready| !*ready));
        assert!(session.room_preview_rx.is_none());
        assert!(session.preview.any_unsent([1]));
        // Both one-shot broadcast throttles were reset.
        assert!(session.broadcasts.name_packet("LivingRoom").is_some());
        assert!(session.broadcasts.roster_packet(Vec::new()).is_some());

        // Joiner: ROOM_LEAVE goes out on its assembly wire instead.
        let sent = Arc::new(Mutex::new(Vec::new()));
        let mut joiner = Session::new(now);
        joiner.room_wires = vec![(3, Box::new(Recorder(sent.clone())))];
        joiner.stop_room_runtime(false);
        assert_eq!(
            sent.lock().unwrap().as_slice(),
            &[room_leave_packet().to_vec()]
        );
        assert!(joiner.room_wires.is_empty());
    }
    #[test]
    fn cross_data_observation_times_the_first_game_bytes_once() {
        let t0 = Instant::now();
        let mut session = Session::new(t0);
        // No attempt active: nothing is timed.
        assert_eq!(session.observe_cross_data(t0, 10, 20), None);
        let own = game();
        let mut peer = game();
        peer.rom = [9; 32];
        session.begin_cross_attempt(&own, &peer, t0);
        // First positive traffic at 250 ms is reported once.
        assert_eq!(
            session.observe_cross_data(t0 + Duration::from_millis(250), 10, 20),
            Some(250)
        );
        // Later observations update the counters but are no longer first data.
        assert_eq!(
            session.observe_cross_data(t0 + Duration::from_millis(900), 30, 40),
            None
        );
        let cross = session.cross.as_ref().unwrap();
        assert_eq!(cross.evidence.last_bytes(), (30, 40));
        assert!(cross.evidence.flowing());
    }

    #[test]
    fn a_released_detach_wire_is_kept_unless_a_room_owns_it_or_the_worker_lost_it() {
        let now = Instant::now();
        let mut session = Session::new(now);
        // Some(wire): the persistent socket came back and is kept for the next game.
        let mut live = LoopbackLink::default();
        live.send(0, b"next-game");
        assert_eq!(
            session.release_detach_wire(Some(Box::new(live))),
            DetachWire::Kept
        );
        assert_eq!(
            session.link_wire.as_mut().unwrap().try_recv().as_deref(),
            Some(&b"next-game"[..])
        );
        // None while a room runtime owns the wires: normal, session wire untouched.
        session.room_attached = true;
        assert_eq!(session.release_detach_wire(None), DetachWire::RoomOwns);
        assert!(session.link_wire.is_some());
        session.room_attached = false;
        // None without a room runtime: the worker lost the socket.
        assert_eq!(session.release_detach_wire(None), DetachWire::Lost);
        assert!(session.link_wire.is_none());
    }

    #[test]
    fn solo_note_follow_answers_and_open_cross_candidate_read_session_state() {
        let now = Instant::now();
        let mut session = Session::new(now);
        // Solo hint: None never notes, a cart is noted once, a new cart again.
        assert!(!session.note_solo_game(None));
        assert!(session.solo_noted.is_none());
        assert!(session.note_solo_game(Some("Contra")));
        assert!(!session.note_solo_game(Some("Contra")));
        assert_eq!(session.solo_noted.as_deref(), Some("Contra"));
        assert!(session.note_solo_game(Some("Mario")));
        assert_eq!(session.solo_noted.as_deref(), Some("Mario"));
        assert!(!session.note_solo_game(None));
        assert_eq!(session.solo_noted.as_deref(), Some("Mario"));

        // Follow answers with no peer game known: nothing followed/refused.
        session.accept_follow();
        assert!(session.following.is_none());
        assert_eq!(session.refuse_follow_peer(), None);
        assert!(session.refused_rom.is_none());

        // With a peer cart: accept records following; refuse records refused.
        let mut peer = game();
        peer.platform = 4;
        peer.rom = [9; 32];
        session.peer_game = Some(peer.clone());
        session.accept_follow();
        assert_eq!(session.following, Some([9; 32]));
        assert_eq!(session.refuse_follow_peer(), Some([9; 32]));
        assert_eq!(session.refused_rom, Some([9; 32]));

        // Open cross candidate: needs a known peer cart, candidate pair and no
        // prior refusal of the peer cart.
        let mut own = game();
        own.platform = 4;
        own.rom = [1; 32];
        let mut fresh = Session::new(now);
        assert!(!fresh.has_open_cross(&own, true, true, LinkKind::Cable));
        fresh.peer_game = Some(peer.clone());
        assert!(fresh.has_open_cross(&own, true, true, LinkKind::Cable));
        assert!(!fresh.has_open_cross(&own, true, true, LinkKind::Wireless));
        fresh.decline_cross(peer.rom);
        assert!(!fresh.has_open_cross(&own, true, true, LinkKind::Cable));
    }

    #[test]
    fn the_cross_flow_is_open_only_for_unrefused_candidates_and_notes_a_block_once() {
        let now = Instant::now();
        let mut session = Session::new(now);
        let mut own = game();
        own.platform = 4;
        own.rom = [1; 32];
        let mut peer = game();
        peer.platform = 4;
        peer.rom = [2; 32];
        let open = |session: &Session, own: &GameStart, peer: &GameStart| {
            session.cross_flow_open(own, peer, true, true, LinkKind::Cable)
        };
        // A GBA/gpSP cable pair on two different carts is a candidate.
        assert!(open(&session, &own, &peer));
        // Wrong platform/core/kind or the same cart is not.
        assert!(!session.cross_flow_open(&own, &peer, false, true, LinkKind::Cable));
        assert!(!session.cross_flow_open(&own, &peer, true, false, LinkKind::Cable));
        assert!(!session.cross_flow_open(&own, &peer, true, true, LinkKind::Wireless));
        assert!(!open(&session, &own, &own));
        // A refused peer cart closes the flow for good.
        session.decline_cross(peer.rom);
        assert!(!open(&session, &own, &peer));

        // Blocked-silently hint is logged once per peer cart.
        assert!(session.note_cross_blocked(peer.rom));
        assert!(!session.note_cross_blocked(peer.rom));
        assert_eq!(session.cross_noted, Some(peer.rom));
        assert!(session.note_cross_blocked(own.rom));
    }

    #[test]
    fn a_cross_version_attempt_is_recorded_and_a_decline_remembers_the_cart() {
        let now = Instant::now();
        let mut session = Session::new(now);
        let mut own = game();
        own.name = "Ruby".into();
        own.rom = [1; 32];
        let mut peer = game();
        peer.name = "Sapphire".into();
        peer.rom = [2; 32];
        let pair = session.begin_cross_attempt(&own, &peer, now);
        assert_eq!(pair, PairId::new(&[1; 32], &[2; 32]));
        let cross = session.cross.as_ref().expect("cross attempt recorded");
        assert_eq!(cross.pair, pair);
        assert_eq!(cross.own, "Ruby");
        assert_eq!(cross.peer, "Sapphire");
        assert_eq!(cross.evidence.last_bytes(), (0, 0));

        // Declining remembers the peer cart for follow and cross-version.
        session.decline_cross(peer.rom);
        assert_eq!(session.refused_rom, Some([2; 32]));
        assert_eq!(session.cross_refused, Some([2; 32]));
    }

    #[test]
    fn closing_an_inactive_session_says_goodbye_on_the_wire_and_resets_the_window() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        struct EndRec(Arc<AtomicBool>);
        impl Channel for EndRec {
            fn send(&mut self, _flags: i32, _buf: &[u8]) {}
            fn try_recv(&mut self) -> Option<Vec<u8>> {
                None
            }
            fn send_end(&mut self) {
                self.0.store(true, Ordering::Relaxed);
            }
        }
        let now = Instant::now();
        let ended = Arc::new(AtomicBool::new(false));
        let mut session = Session::new(now);
        session.link_wire = Some(Box::new(EndRec(ended.clone())));
        session.link_attached = true;
        session.link_handshake = Some(now);
        session.peer_game = Some(game());
        session.announcer.packet_for(&game());
        let mut peer = game();
        peer.rom = [9; 32];
        session.peer_announced_game(&peer, None);
        session.room_wires = vec![(1, Box::new(LoopbackLink::default()))];
        session.room.join_pending = true;
        session.room.remote_start = true;
        session.room.join_frame = Some(120);
        let _ = session.spool_cable_frame(b"early");
        session.close_inactive_session();
        assert!(
            ended.load(Ordering::Relaxed),
            "GAME_END was said on the wire"
        );
        assert!(session.link_wire.is_none());
        assert!(!session.link_attached);
        assert!(session.link_handshake.is_none());
        assert!(session.peer_game.is_none());
        assert!(!session.announcer.is_announced(&game()));
        assert!(session.room_wires.is_empty());
        assert!(!session.room.join_pending && !session.room.remote_start);
        assert!(session.room.join_frame.is_none());
        assert!(session.replay.is_empty());
    }

    #[test]
    fn a_peer_announcement_clears_stale_refusals_and_a_ping_is_answered_with_pong() {
        let now = Instant::now();
        let mut session = Session::new(now);
        let mut own = game();
        own.rom = [7; 32];
        let mut peer = game();
        peer.name = "Mario".into();
        peer.rom = [8; 32];
        // Refusals/notes belong to the refused cart; a new cart clears them.
        session.refused_rom = Some([1; 32]);
        session.cross_refused = Some([1; 32]);
        session.cross_noted = Some([1; 32]);
        assert!(!session.peer_announced_game(&peer, Some(&own)));
        assert!(session.refused_rom.is_none());
        assert!(session.cross_refused.is_none());
        assert!(session.cross_noted.is_none());
        assert_eq!(session.peer_game, Some(peer.clone()));
        // The same cart keeps its refusal/note and agrees when own matches.
        session.refused_rom = Some(peer.rom);
        session.cross_noted = Some(peer.rom);
        assert!(session.peer_announced_game(&peer, Some(&peer)));
        assert_eq!(session.refused_rom, Some(peer.rom));
        assert_eq!(session.cross_noted, Some(peer.rom));
        assert!(session.cross_refused.is_none());
        // No local game: never agrees, still records the peer game.
        assert!(!session.peer_announced_game(&own, None));
        assert_eq!(session.peer_game, Some(own));
        // PING: no wire, nothing sent; with a wire a PONG frame goes out.
        assert!(!session.send_pong());
        session.link_wire = Some(Box::new(LoopbackLink::default()));
        assert!(session.send_pong());
        let wire = session.link_wire.as_mut().unwrap();
        assert_eq!(wire.try_recv(), Some(crate::session::pong_reply().to_vec()));
        assert_eq!(wire.try_recv(), None);
    }

    #[test]
    fn session_answers_peer_agreement_and_the_host_waiting_hint_once_per_cart() {
        let now = Instant::now();
        let mut session = Session::new(now);
        assert!(!session.peer_agrees(&game()));
        session.peer_game = Some(game());
        assert!(session.peer_agrees(&game()));
        let mut other = game();
        other.rom = [9; 32];
        assert!(!session.peer_agrees(&other));
        session.peer_game = None;
        assert!(!session.peer_agrees(&game()));

        // Waiting hint: first note for a ROM says yes, repeats say no, a
        // different cart is noted again.
        assert!(session.note_waiting_peer(&game()));
        assert!(!session.note_waiting_peer(&game()));
        assert_eq!(session.waiting_noted, Some([7; 32]));
        assert!(session.note_waiting_peer(&other));
        assert_eq!(session.waiting_noted, Some([9; 32]));
    }

    #[test]
    fn only_an_idle_host_without_pending_handshakes_needs_rearming() {
        let now = Instant::now();
        let mut session = Session::new(now);
        assert!(session.host_needs_waiting(true));
        assert!(
            !session.host_needs_waiting(false),
            "a joiner never re-arms a host"
        );
        // A live session wire means the listener is already serving it.
        session.link_wire = Some(Box::new(LoopbackLink::default()));
        assert!(!session.host_needs_waiting(true));
        session.link_wire = None;
        // Attached cable: the listener is not idle.
        session.link_attached = true;
        assert!(!session.host_needs_waiting(true));
        session.link_attached = false;
        // An accepted socket still in the room-SEAT grace must not be disturbed.
        session.pending_seat = Some(crate::session::handshake::PendingSeat::new(
            Box::new(LoopbackLink::default()),
            Vec::new(),
            now,
        ));
        assert!(!session.host_needs_waiting(true));
        session.pending_seat = None;
        // A freshly accepted pair socket waiting for the joiner's LINK_JOIN is
        // live too: re-arming here would reset the AP before the handshake can
        // finish and reproduce the 2026-12-18 "peer never announced" drops.
        session.queue_pending_join(None, 0, Box::new(LoopbackLink::default()), now);
        assert!(
            !session.host_needs_waiting(true),
            "an accepted socket awaiting LINK_JOIN must keep the listener parked"
        );
        session.clear_pending_handshakes();
        assert!(
            session.host_needs_waiting(true),
            "the host must re-arm after the pending connection is released"
        );
    }

    #[test]
    fn old_peer_grace_reads_attach_and_wire_from_the_session() {
        let t0 = Instant::now();
        let mut session = Session::new(t0);
        // No wire yet: nothing to wait for.
        assert_eq!(
            session.poll_old_peer_grace(t0, Some([7; 32]), false),
            GraceStep::Idle
        );
        session.link_wire = Some(Box::new(LoopbackLink::default()));
        // First poll for this rom (re)starts the grace and asks for the log.
        assert_eq!(
            session.poll_old_peer_grace(t0, Some([7; 32]), false),
            GraceStep::WaitingForAnnounce
        );
        assert_eq!(
            session.poll_old_peer_grace(t0 + Duration::from_millis(1499), Some([7; 32]), false),
            GraceStep::Waiting
        );
        // Attached pair: nothing to do even after the grace would expire.
        session.link_attached = true;
        assert_eq!(
            session.poll_old_peer_grace(t0 + Duration::from_secs(5), Some([7; 32]), false),
            GraceStep::Idle
        );
        session.link_attached = false;
        // Silent peer past the 1.5 s grace attaches anyway.
        assert_eq!(
            session.poll_old_peer_grace(t0 + Duration::from_secs(2), Some([7; 32]), false),
            GraceStep::Expired {
                waited: Duration::from_secs(2)
            }
        );
        // A known peer game means no grace.
        assert_eq!(
            session.poll_old_peer_grace(t0 + Duration::from_secs(3), Some([7; 32]), true),
            GraceStep::Idle
        );
    }

    #[test]
    fn peer_hello_overdue_uses_the_attach_time_and_capability_width() {
        let t0 = Instant::now();
        let mut session = Session::new(t0);
        // Not attached yet.
        assert!(!session.peer_hello_overdue(t0 + Duration::from_secs(60), true, false, true));
        session.attached_at = Some(t0);
        // Standard pair: 2 s; four-pad capable: 8 s.
        assert!(!session.peer_hello_overdue(t0 + Duration::from_millis(1999), true, false, true));
        assert!(session.peer_hello_overdue(t0 + Duration::from_secs(2), true, false, true));
        assert!(!session.peer_hello_overdue(t0 + Duration::from_millis(7999), true, true, true));
        assert!(session.peer_hello_overdue(t0 + Duration::from_secs(8), true, true, true));
        // Peer HELLO present or non-single-machine link: never overdue.
        assert!(!session.peer_hello_overdue(t0 + Duration::from_secs(60), true, true, false));
        assert!(!session.peer_hello_overdue(t0 + Duration::from_secs(60), false, false, true));
    }

    #[test]
    fn cancelling_the_handshake_forgets_the_wait() {
        let now = Instant::now();
        let mut session = Session::new(now);
        session.link_handshake = Some(now);
        session.cancel_handshake();
        assert!(session.link_handshake.is_none());
        assert_eq!(
            session.poll_handshake(now + Duration::from_secs(1), false, false, 0),
            HandshakeOutcome::Idle
        );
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
