//! One Famicom with four pads, shared by one host and up to three joiners.
//!
//! The room deliberately reuses the existing pair-wise [`Cable`] instead of
//! inventing a second handshake: each joiner still says hello, restores one
//! state blob and sends one mask per frame.  The only new traffic is the
//! host's [`crate::input::pads_packet`]: the four masks every device has to
//! run the same frame with.
//!
//! The host is the clock.  It combines its own mask with one mask from each
//! seat, broadcasts the four-pad frame, and only then steps its core.  A
//! joiner sends its mask ahead of time and steps when that frame's `PADS`
//! packet lands.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crate::input::ButtonMask;
use crate::proto::v1::{self as cable, Hello};
use crate::sync::lockstep::{Cable, Pairing};
use crate::transport::{Channel as LinkChannel, NETPACKET_RELIABLE};

/// The part of the emulator core a room drives.
///
/// A room only needs to run one frame with four pads and, for a joiner
/// catching up, restore the host's save state and battery save. The frontend
/// adapts its emulator wrapper to this small interface.
pub trait FrameCore {
    /// Run one frame with the four seat masks (seat 0 = P1).
    fn run_frame_pads(&mut self, pads: [ButtonMask; 4]);
    /// Restore the host's save state. `false` when the core refused it.
    fn restore_state(&mut self, state: &[u8]) -> bool;
    /// Restore the battery save. `false` when the core refused it.
    fn restore_save_ram(&mut self, save: &[u8]) -> bool;
}
/// Host (P1) plus three joiners (P2–P4).
pub const MAX_SEATS: u8 = 4;
/// Joiner seats only; P1 belongs to the host.
pub const MAX_JOINERS: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoomError {
    NoJoiners,
    DuplicateSeat(u8),
    SeatOutOfRange(u8),
    NotSingleMachine,
    State(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostStep {
    Waiting,
    Ran { frame: u64, pads: [ButtonMask; 4] },
    SeatLost(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClientStep {
    Waiting,
    Ran { frame: u64, pads: [ButtonMask; 4] },
    Ended,
    Failed,
}

/// How long a closed joiner seat is held before it is removed.  The core pauses
/// while the seat is held, so a brief network hiccup does not cut a four-player
/// round short.
const LOST_GRACE: Duration = Duration::from_secs(2);

/// How long a late seat may stay un-armed before it is aborted.  The rest of
/// the room resumes instead of treating the whole shared cable as lost.
const JOIN_GRACE: Duration = Duration::from_secs(10);

/// One heartbeat a second keeps a room's wires alive: the game itself stops
/// sending masks whenever the room is waiting (a lost seat, a late join, the
/// host between carts), so silence has to be measured on the heartbeat, not on
/// the frame stream.
const PING_EVERY: Duration = Duration::from_secs(1);

/// A host seat that has not said anything for this long is gone.  A half-open
/// socket can otherwise hide a departure until the TCP keepalive notices it
/// (~25 s), and every other player is frozen while the room waits for a mask
/// that will never come.  Long enough to cover a joiner that is still loading
/// its core and restoring the hand-over state.
const SEAT_SILENCE: Duration = Duration::from_secs(5);

/// A joiner gives the host this long before it calls the room over.  Longer
/// than a heartbeat because the host may be busy adding a late seat.
const HOST_SILENCE: Duration = Duration::from_secs(6);

struct HostSeat {
    seat: u8,
    cable: Cable,
    transport: Box<dyn LinkChannel>,
    closed: bool,
    /// The joiner sent an explicit ROOM_LEAVE; do not wait out LOST_GRACE.
    left_clean: bool,
    lost_at: Option<Instant>,
    /// Last frame of any kind heard on this seat; the heartbeat for silence.
    last_heard: Instant,
}

pub struct RoomHost {
    pairing: Pairing,
    seats: Vec<HostSeat>,
    frame: u64,
    last_sent: Option<u64>,
    /// A late seat that has not armed yet, and when it was added.  If it
    /// never arms, only this seat is aborted; the existing room resumes.
    late_seat: Option<(u8, Instant)>,
    /// Device names joiners sent after their seat was assigned.  The session
    /// takes them for the room page; they never travel back over the cable.
    names: Vec<(u8, String)>,
    /// When the last heartbeat went out.
    last_ping: Instant,
    /// How long silence may last before a seat is dropped.  Tests shrink this.
    silence: Duration,
}

impl RoomHost {
    /// Open a room and send every joiner the same hello, seat and state.
    ///
    /// `state` is the payload produced by [`cable::single_payload`]; the host
    /// serializes once, so all joiners start from the exact same moment.
    pub fn new(
        pairing: Pairing,
        joiners: Vec<(u8, Box<dyn LinkChannel>)>,
        state: &[u8],
    ) -> Result<Self, RoomError> {
        let Pairing::SingleMachine(hello) = pairing else {
            return Err(RoomError::NotSingleMachine);
        };
        if joiners.is_empty() {
            return Err(RoomError::NoJoiners);
        }
        let mut seen = [false; MAX_SEATS as usize];
        let mut seats = Vec::with_capacity(joiners.len());
        for (seat, transport) in joiners {
            if !(1..MAX_SEATS).contains(&seat) {
                return Err(RoomError::SeatOutOfRange(seat));
            }
            if seen[seat as usize] {
                return Err(RoomError::DuplicateSeat(seat));
            }
            seen[seat as usize] = true;
            let mut cable = Cable::new(0, pairing);
            cable.prime();
            seats.push(HostSeat {
                seat,
                cable,
                transport,
                closed: false,
                left_clean: false,
                lost_at: None,
                last_heard: Instant::now(),
            });
        }

        let mut host = RoomHost {
            pairing,
            seats,
            frame: 0,
            last_sent: None,
            late_seat: None,
            names: Vec::new(),
            last_ping: Instant::now(),
            silence: SEAT_SILENCE,
        };
        // The identity first: a single-machine cable must not accept a state
        // from a game it is not running.  Every joiner gets one copy.
        let hello = cable::hello_packet(hello);
        host.send_all(&hello);
        for seat in &mut host.seats {
            let packet = cable::seat_packet(seat.seat, MAX_SEATS);
            seat.transport.send(NETPACKET_RELIABLE, &packet);
        }
        for packet in cable::state_packets(state) {
            host.send_all(&packet);
        }
        Ok(host)
    }

    pub fn frame(&self) -> u64 {
        self.frame
    }

    /// Add a seat to an existing room.  `state` must be a snapshot taken at the
    /// host's current frame; the new cable is seeded to that frame so its pad
    /// stream lines up with the existing seats.
    pub fn add_seat(
        &mut self,
        seat: u8,
        mut transport: Box<dyn LinkChannel>,
        state: &[u8],
    ) -> Result<(), RoomError> {
        if !(1..MAX_SEATS).contains(&seat) {
            return Err(RoomError::SeatOutOfRange(seat));
        }
        if self.seats.iter().any(|host| host.seat == seat) {
            return Err(RoomError::DuplicateSeat(seat));
        }
        let Pairing::SingleMachine(hello) = self.pairing else {
            return Err(RoomError::NotSingleMachine);
        };
        let mut cable = Cable::new_at_frame(0, self.pairing, self.frame);
        cable.prime();
        transport.send(NETPACKET_RELIABLE, &cable::hello_packet(hello));
        transport.send(NETPACKET_RELIABLE, &cable::room_frame_packet(self.frame));
        transport.send(NETPACKET_RELIABLE, &cable::seat_packet(seat, MAX_SEATS));
        for packet in cable::state_packets(state) {
            transport.send(NETPACKET_RELIABLE, &packet);
        }
        self.seats.push(HostSeat {
            seat,
            cable,
            transport,
            closed: false,
            left_clean: false,
            lost_at: None,
            last_heard: Instant::now(),
        });
        self.late_seat = Some((seat, Instant::now()));
        self.last_sent = None;
        Ok(())
    }

    /// Remove a seat without ending the room.  The caller owns the roster /
    /// `SEAT_LOST` broadcast.
    pub fn remove_seat(&mut self, seat: u8) -> bool {
        let before = self.seats.len();
        self.seats.retain(|host| host.seat != seat);
        if self.late_seat.is_some_and(|(late, _)| late == seat) {
            self.late_seat = None;
        }
        self.last_sent = None;
        self.seats.len() != before
    }

    /// Device names received from joiners since the last poll.  The session
    /// takes them for the host's room page; the room never answers them.
    pub fn take_names(&mut self) -> Vec<(u8, String)> {
        std::mem::take(&mut self.names)
    }

    /// Send one session-level packet (the room roster) to every live seat.
    /// Nothing is awaited: a joiner that misses it keeps its last picture and
    /// the next roster change sends another.
    pub fn broadcast(&mut self, packet: &[u8]) {
        self.send_all(packet);
    }

    /// Tell every seat the room is over, and wait for each wire to hand the
    /// frame to its socket.  The caller drops the room right after, and a
    /// dropped wire only shuts its socket down: a queued goodbye would be lost
    /// and the joiners would sit frozen until their own watchdog fired.
    pub fn say_goodbye(&mut self) {
        let end = cable::room_end_packet();
        for seat in &mut self.seats {
            if seat.closed {
                continue;
            }
            seat.transport.send_sync(NETPACKET_RELIABLE, &end);
        }
    }

    pub fn seats(&self) -> impl Iterator<Item = u8> + '_ {
        self.seats.iter().map(|seat| seat.seat)
    }

    pub fn seat_count(&self) -> usize {
        self.seats.len()
    }

    pub fn pairing(&self) -> Pairing {
        self.pairing
    }

    /// Both directions of every joiner have reached "state restored".
    pub fn armed(&self) -> bool {
        !self.seats.is_empty()
            && self
                .seats
                .iter()
                .all(|seat| !seat.closed && seat.cable.armed())
    }

    pub fn peer_hello(&self, seat: u8) -> Option<Hello> {
        self.seats
            .iter()
            .find(|local| local.seat == seat)
            .and_then(|local| local.cable.peer_hello())
    }

    /// Read every joiner wire.  A closed wire is held for [`LOST_GRACE`], then
    /// removed; the return value names the seat that just left (if any).
    ///
    /// Any frame counts as the seat saying it is alive: the game's masks are
    /// the natural heartbeat, and one ping a second covers the stretches where
    /// the room is waiting and no masks move at all.  A seat that goes quiet
    /// for [`SEAT_SILENCE`] is dropped without waiting for the socket's TCP
    /// keepalive, which is what used to freeze the other players for ~25 s
    /// after one machine left mid-game.
    pub fn pump(&mut self) -> Option<u8> {
        let now = Instant::now();
        for seat in &mut self.seats {
            while let Some(frame) = seat.transport.try_recv() {
                seat.last_heard = now;
                if cable::is_room_leave(&frame) {
                    seat.closed = true;
                    seat.left_clean = true;
                    continue;
                }
                if cable::is_ping(&frame) {
                    seat.transport
                        .send(NETPACKET_RELIABLE, &cable::pong_packet());
                    continue;
                }
                if cable::is_pong(&frame) {
                    continue;
                }
                if let Some(name) = cable::decode_name(&frame) {
                    // The joiner's identity belongs to the room page, not the
                    // cable: every other control frame is dropped here, so the
                    // session would never learn a late joiner's name.
                    self.names.push((seat.seat, name));
                    continue;
                }
                if cable::is_control(&frame) {
                    continue;
                }
                seat.cable.accept(&frame);
            }
            if !seat.closed && seat.transport.is_closed() {
                seat.closed = true;
                seat.lost_at = Some(now);
            }
            if !seat.closed && seat.last_heard.elapsed() >= self.silence {
                crate::diag::warn(format!(
                    "room: seat {} went silent for {} ms; dropping it",
                    seat.seat,
                    seat.last_heard.elapsed().as_millis()
                ));
                seat.closed = true;
                // The silence was already the grace: remove it on this pump
                // instead of freezing the room for another LOST_GRACE.
                seat.lost_at = Some(now.checked_sub(LOST_GRACE).unwrap_or(now));
            }
        }
        if self.last_ping.elapsed() >= PING_EVERY {
            self.last_ping = now;
            let ping = cable::ping_packet();
            self.send_all(&ping);
        }
        let mut lost = None;
        let mut keep = Vec::with_capacity(self.seats.len());
        for seat in self.seats.drain(..) {
            let gone = seat.left_clean || seat.lost_at.is_some_and(|at| at.elapsed() >= LOST_GRACE);
            if gone {
                lost.get_or_insert(seat.seat);
            } else {
                keep.push(seat);
            }
        }
        self.seats = keep;
        if let Some(seat) = lost {
            if self.late_seat.is_some_and(|(late, _)| late == seat) {
                self.late_seat = None;
            }
            let packet = cable::seat_lost_packet(seat);
            self.send_all(&packet);
        }
        lost
    }

    /// Step one frame when every seat has a mask for it.
    ///
    /// The host samples its own mask once, sends that one mask to every
    /// joiner (the per-seat cables keep their own copies), waits for the
    /// joiners' masks, broadcasts `PADS`, then runs the core.
    pub fn step(&mut self, core: &mut dyn FrameCore, local: ButtonMask) -> HostStep {
        if let Some(seat) = self.pump() {
            return HostStep::SeatLost(seat);
        }
        if let Some((seat, since)) = self.late_seat {
            if !self.armed() && since.elapsed() >= JOIN_GRACE {
                crate::diag::warn(format!(
                    "room: late seat {seat} never armed; aborting only that seat"
                ));
                self.remove_seat(seat);
                let packet = cable::seat_lost_packet(seat);
                self.send_all(&packet);
                return HostStep::SeatLost(seat);
            }
        }
        if !self.armed() {
            return HostStep::Waiting;
        }
        self.late_seat = None;
        let frame = self.frame;
        if self.last_sent != Some(frame) {
            let mut first = None;
            for seat in &mut self.seats {
                let packet = seat.cable.sample(local);
                first.get_or_insert(packet);
            }
            if let Some(packet) = first {
                self.send_all(&packet);
                self.last_sent = Some(frame);
            }
        }

        let mut pads = [ButtonMask::default(); MAX_SEATS as usize];
        for (index, seat) in self.seats.iter().enumerate() {
            let Some((mine, theirs)) = seat.cable.ready() else {
                return HostStep::Waiting;
            };
            if index == 0 {
                pads[0] = mine;
            }
            pads[seat.seat as usize] = theirs;
        }

        let packet = crate::input::pads_packet(frame, pads);
        self.send_all(&packet);
        core.run_frame_pads(pads);
        if frame <= 8 && std::env::var_os("SLOT_LINK_PROBE").is_some() {
            crate::diag::debug(format!(
                "room: host step frame={frame} pads={:?}",
                pads.map(|pad| pad.0)
            ));
        }
        for seat in &mut self.seats {
            seat.cable.advance();
        }
        self.frame += 1;
        self.last_sent = None;
        HostStep::Ran { frame, pads }
    }

    fn send_all(&mut self, buf: &[u8]) {
        for seat in &mut self.seats {
            seat.transport.send(NETPACKET_RELIABLE, buf);
        }
    }
}

pub struct RoomClient {
    seat: u8,
    capacity: u8,
    cable: Cable,
    transport: Box<dyn LinkChannel>,
    pads: BTreeMap<u64, [ButtonMask; 4]>,
    last_sent: Option<u64>,
    ended: bool,
    failed: bool,
    /// The newest room roster the host sent, waiting for the session.  The
    /// host never waits for an answer; the page just repaints.
    roster: Option<Vec<u8>>,
    /// Last frame of any kind heard from the host; the heartbeat for silence.
    last_heard: Instant,
    /// When the last heartbeat went out.
    last_ping: Instant,
    /// How long the host may be silent before the room is called over.  Tests
    /// shrink this.
    silence: Duration,
}

impl RoomClient {
    pub fn new(
        seat: u8,
        capacity: u8,
        pairing: Pairing,
        transport: Box<dyn LinkChannel>,
    ) -> Result<Self, RoomError> {
        Self::new_at_frame(seat, capacity, pairing, transport, 0)
    }

    /// A late-joining client starts its cable at the host's current frame.
    pub fn new_at_frame(
        seat: u8,
        capacity: u8,
        pairing: Pairing,
        transport: Box<dyn LinkChannel>,
        frame: u64,
    ) -> Result<Self, RoomError> {
        if !matches!(pairing, Pairing::SingleMachine(_)) {
            return Err(RoomError::NotSingleMachine);
        }
        let now = Instant::now();
        Ok(RoomClient {
            seat,
            capacity,
            cable: Cable::new_at_frame(1, pairing, frame),
            transport,
            pads: BTreeMap::new(),
            last_sent: None,
            ended: false,
            failed: false,
            roster: None,
            last_heard: now,
            last_ping: now,
            silence: HOST_SILENCE,
        })
    }

    pub fn seat(&self) -> u8 {
        self.seat
    }

    pub fn capacity(&self) -> u8 {
        self.capacity
    }

    pub fn frame(&self) -> u64 {
        self.cable.frame()
    }

    /// Tell the host this side is leaving, and wait for the wire to take the
    /// frame.  Dropping the room right after only shuts the socket down, and a
    /// queued `ROOM_LEAVE` would be lost: the host would hold the seat for its
    /// keepalive and freeze the room in the meantime.
    pub fn say_goodbye(&mut self) {
        if self.ended {
            return;
        }
        self.transport
            .send_sync(NETPACKET_RELIABLE, &cable::room_leave_packet());
    }

    pub fn armed(&self) -> bool {
        self.cable.armed()
    }

    /// Whether the room is over for this joiner: the host said goodbye, the
    /// wire closed, the host went silent, or the host state was refused.
    pub fn is_ended(&self) -> bool {
        self.ended || self.failed
    }

    pub fn claimed_seat(&self) -> u8 {
        self.seat
    }

    /// The newest roster packet the host sent, if the session has not taken it.
    pub fn take_roster(&mut self) -> Option<Vec<u8>> {
        self.roster.take()
    }

    /// Read the host's hello, seat, state and per-frame pads.
    ///
    /// Every frame is a heartbeat: a joiner that hears nothing for
    /// [`HOST_SILENCE`] calls the room over instead of sitting on "connected"
    /// while the host is gone (a half-open socket hides that for ~25 s).
    pub fn pump(&mut self) {
        let now = Instant::now();
        while let Some(buf) = self.transport.try_recv() {
            self.last_heard = now;
            if let Some((seat, capacity)) = cable::decode_seat(&buf) {
                self.seat = seat;
                self.capacity = capacity;
                continue;
            }
            if cable::is_room_end(&buf) {
                self.ended = true;
                continue;
            }
            if cable::is_ping(&buf) {
                self.transport
                    .send(NETPACKET_RELIABLE, &cable::pong_packet());
                continue;
            }
            if cable::is_pong(&buf) {
                continue;
            }
            if crate::proto::v1::is_roster(&buf) {
                // Keep only the newest roster; the session polls it once a
                // frame and repaints the room page from it.
                self.roster = Some(buf);
                continue;
            }
            if let Some((frame, pads)) = crate::input::decode_pads(&buf) {
                if frame >= self.cable.frame() {
                    self.pads.insert(frame, pads);
                } else {
                    crate::diag::debug(format!(
                        "room: client seat={} dropped old pads frame={} current={}",
                        self.seat,
                        frame,
                        self.cable.frame()
                    ));
                }
                continue;
            }
            self.cable.accept(&buf);
        }
        if self.transport.is_closed() {
            self.ended = true;
        }
    }

    /// Apply the host's state once, then run one frame when its pads arrive.
    pub fn step(&mut self, core: &mut dyn FrameCore, local: ButtonMask) -> ClientStep {
        self.pump();
        if self.ended {
            return ClientStep::Ended;
        }
        if self.failed {
            return ClientStep::Failed;
        }
        let now = Instant::now();
        if self.last_ping.elapsed() >= PING_EVERY {
            self.last_ping = now;
            self.transport
                .send(NETPACKET_RELIABLE, &cable::ping_packet());
        }
        if self.last_heard.elapsed() >= self.silence {
            crate::diag::warn(format!(
                "room: client seat={} lost the host ({} ms of silence); ending the room",
                self.seat,
                self.last_heard.elapsed().as_millis()
            ));
            self.ended = true;
            return ClientStep::Ended;
        }

        // A single-machine state is a shapeless blob: do not apply it until
        // the host's hello says this is the same game.
        if !self.cable.primed() && self.cable.may_run() {
            if let Some(state) = self.cable.take_state() {
                crate::diag::debug(format!(
                    "room: client seat={} applying state bytes={}",
                    self.seat,
                    state.len()
                ));
                let Some((cart_state, sav)) = cable::decode_single_payload(&state) else {
                    self.failed = true;
                    return ClientStep::Failed;
                };
                let mut sig = 0xcbf2_9ce4_8422_2325u64;
                for byte in cart_state.iter() {
                    sig ^= *byte as u64;
                    sig = sig.wrapping_mul(0x100_0000_01b3);
                }
                crate::diag::debug(format!(
                    "room: client seat={} state sig={:016x}",
                    self.seat, sig
                ));
                if !core.restore_state(&cart_state) {
                    self.failed = true;
                    return ClientStep::Failed;
                }
                if let Some(sav) = sav {
                    if !core.restore_save_ram(&sav) {
                        self.failed = true;
                        return ClientStep::Failed;
                    }
                }
                self.cable.prime();
                self.transport
                    .send(NETPACKET_RELIABLE, &cable::ready_packet());
                crate::diag::debug(format!(
                    "room: client seat={} state applied frame={}",
                    self.seat,
                    self.cable.frame()
                ));
            }
        }
        if !self.cable.primed() {
            return ClientStep::Waiting;
        }

        let frame = self.cable.frame();
        if self.last_sent != Some(frame) {
            let packet = self.cable.sample(local);
            self.transport.send(NETPACKET_RELIABLE, &packet);
            self.last_sent = Some(frame);
        }

        if self.cable.ready().is_some() {
            if let Some(pads) = self.pads.remove(&frame) {
                core.run_frame_pads(pads);
                if frame <= 8 && std::env::var_os("SLOT_LINK_PROBE").is_some() {
                    crate::diag::debug(format!(
                        "room: client step seat={} frame={frame} pads={:?}",
                        self.seat,
                        pads.map(|pad| pad.0)
                    ));
                }
                self.cable.advance();
                self.last_sent = None;
                return ClientStep::Ran { frame, pads };
            }
        }
        ClientStep::Waiting
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct MockCore {
        frames: usize,
    }

    impl MockCore {
        fn new() -> MockCore {
            MockCore { frames: 0 }
        }
        fn frames(&self) -> usize {
            self.frames
        }
        fn run_frame_pads(&mut self, _pads: [ButtonMask; 4]) {
            self.frames += 1;
        }
    }

    impl FrameCore for MockCore {
        fn run_frame_pads(&mut self, pads: [ButtonMask; 4]) {
            MockCore::run_frame_pads(self, pads);
        }
        fn restore_state(&mut self, _state: &[u8]) -> bool {
            true
        }
        fn restore_save_ram(&mut self, _save: &[u8]) -> bool {
            true
        }
    }

    /// The room's first real deadline: frame `DELAY` is the first one whose
    /// masks are the players' actual buttons rather than the seeded idle.
    #[test]
    fn a_room_has_a_seat_for_every_joiner_and_no_more() {
        assert_eq!(MAX_SEATS, 4);
        assert_eq!(MAX_JOINERS, 3);
        assert_eq!(MAX_SEATS as usize - 1, MAX_JOINERS);
        assert_eq!(crate::proto::v1::DELAY, 3);
    }

    #[test]
    fn a_room_refuses_duplicate_or_out_of_range_seats() {
        let hello = Hello {
            version: cable::HELLO_VERSION,
            platform: 3,
            core: 2,
            rom: [7; 32],
            device: [0; cable::HELLO_DEVICE],
        };
        let pairing = Pairing::SingleMachine(hello);
        let bus = || Box::new(LoopbackWire) as Box<dyn LinkChannel>;
        assert!(matches!(
            RoomHost::new(pairing, vec![(0, bus())], &[]),
            Err(RoomError::SeatOutOfRange(0))
        ));
        assert!(matches!(
            RoomHost::new(pairing, vec![(1, bus()), (1, bus())], &[]),
            Err(RoomError::DuplicateSeat(1))
        ));
        assert!(matches!(
            RoomHost::new(Pairing::PairedGba, vec![(1, bus())], &[]),
            Err(RoomError::NotSingleMachine)
        ));
    }

    #[test]
    fn a_closed_seat_is_held_for_the_grace_then_removed() {
        let hello = Hello {
            version: cable::HELLO_VERSION,
            platform: 3,
            core: 2,
            rom: [7; 32],
            device: [0; cable::HELLO_DEVICE],
        };
        let mut host = RoomHost::new(
            Pairing::SingleMachine(hello),
            vec![(1, Box::new(ClosedWire)), (2, Box::new(LoopbackWire))],
            &[],
        )
        .unwrap();
        assert_eq!(host.seat_count(), 2);
        assert_eq!(host.pump(), None, "the seat was dropped before the grace");
        std::thread::sleep(LOST_GRACE + Duration::from_millis(20));
        assert_eq!(host.pump(), Some(1), "the closed seat was not removed");
        assert_eq!(host.seat_count(), 1);
    }

    #[test]
    fn a_clean_leave_removes_the_seat_without_waiting_for_the_grace() {
        let hello = Hello {
            version: cable::HELLO_VERSION,
            platform: 3,
            core: 2,
            rom: [7; 32],
            device: [0; cable::HELLO_DEVICE],
        };
        let mut host = RoomHost::new(
            Pairing::SingleMachine(hello),
            vec![
                (1, Box::new(LeaveWire::default())),
                (2, Box::new(LoopbackWire)),
            ],
            &[],
        )
        .unwrap();
        assert_eq!(
            host.pump(),
            Some(1),
            "a clean ROOM_LEAVE waited for the lost grace"
        );
        assert_eq!(host.seat_count(), 1);
    }

    #[derive(Default)]
    struct LeaveWire {
        sent: bool,
    }

    impl LinkChannel for LeaveWire {
        fn send(&mut self, _flags: i32, _buf: &[u8]) {}
        fn try_recv(&mut self) -> Option<Vec<u8>> {
            if self.sent {
                None
            } else {
                self.sent = true;
                Some(cable::room_leave_packet().to_vec())
            }
        }
    }

    #[test]
    fn a_room_host_can_add_and_remove_a_late_seat() {
        let hello = Hello {
            version: cable::HELLO_VERSION,
            platform: 3,
            core: 2,
            rom: [7; 32],
            device: [0; cable::HELLO_DEVICE],
        };
        let mut host = RoomHost::new(
            Pairing::SingleMachine(hello),
            vec![(1, Box::new(LoopbackWire))],
            b"state",
        )
        .unwrap();
        let late = RecordWire::default();
        host.add_seat(2, Box::new(late.clone()), b"state at late join")
            .unwrap();
        assert_eq!(host.seat_count(), 2);
        let sent = late.sent.lock().unwrap();
        assert!(sent
            .iter()
            .any(|frame| cable::decode_hello(frame).is_some()));
        assert!(sent.iter().any(|frame| cable::decode_seat(frame).is_some()));
        assert_eq!(
            sent.iter()
                .find_map(|frame| cable::decode_room_frame(frame)),
            Some(0)
        );
        assert!(
            sent.iter().any(|frame| {
                !cable::is_control(frame) && matches!(frame.first(), Some(1) | Some(2))
            }),
            "the late seat never received a state transfer"
        );
        assert!(matches!(
            host.add_seat(2, Box::new(LoopbackWire), b"duplicate"),
            Err(RoomError::DuplicateSeat(2))
        ));
        assert!(host.remove_seat(2));
        assert_eq!(host.seat_count(), 1);
        assert!(!host.remove_seat(2));
    }

    #[derive(Clone, Default)]
    struct RecordWire {
        sent: std::sync::Arc<std::sync::Mutex<Vec<Vec<u8>>>>,
    }

    impl LinkChannel for RecordWire {
        fn send(&mut self, _flags: i32, buf: &[u8]) {
            self.sent.lock().unwrap().push(buf.to_vec());
        }

        fn try_recv(&mut self) -> Option<Vec<u8>> {
            None
        }
    }

    #[derive(Default)]
    struct LoopbackWire;

    struct ClosedWire;

    impl LinkChannel for ClosedWire {
        fn send(&mut self, _flags: i32, _buf: &[u8]) {}
        fn try_recv(&mut self) -> Option<Vec<u8>> {
            None
        }
        fn is_closed(&self) -> bool {
            true
        }
    }

    impl LinkChannel for LoopbackWire {
        fn send(&mut self, _flags: i32, _buf: &[u8]) {}
        fn try_recv(&mut self) -> Option<Vec<u8>> {
            None
        }
    }

    /// A wire the test feeds frames into and reads back what the room sent.
    #[derive(Clone, Default)]
    struct FeedWire {
        inbox: std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<Vec<u8>>>>,
        sent: std::sync::Arc<std::sync::Mutex<Vec<Vec<u8>>>>,
    }

    impl FeedWire {
        fn feed(&self, buf: &[u8]) {
            self.inbox.lock().unwrap().push_back(buf.to_vec());
        }
    }

    impl LinkChannel for FeedWire {
        fn send(&mut self, _flags: i32, buf: &[u8]) {
            self.sent.lock().unwrap().push(buf.to_vec());
        }

        fn try_recv(&mut self) -> Option<Vec<u8>> {
            self.inbox.lock().unwrap().pop_front()
        }
    }

    fn single_machine_hello() -> Hello {
        Hello {
            version: cable::HELLO_VERSION,
            platform: 3,
            core: 2,
            rom: [7; 32],
            device: [0; cable::HELLO_DEVICE],
        }
    }

    /// A joiner's name arrives on the room wire, where the session cannot read
    /// it; the room host has to keep it for the room page.  The roster itself
    /// is broadcast to every seat, without waiting for an answer.
    #[test]
    fn a_room_host_keeps_joiner_names_and_broadcasts_the_roster() {
        let wire = FeedWire::default();
        let sent = wire.sent.clone();
        let mut host = RoomHost::new(
            Pairing::SingleMachine(single_machine_hello()),
            vec![(1, Box::new(wire.clone()))],
            b"state",
        )
        .unwrap();
        assert!(host.take_names().is_empty(), "a fresh room had names");

        wire.feed(&cable::name_packet("客厅机"));
        assert_eq!(host.pump(), None);
        assert_eq!(
            host.take_names(),
            vec![(1, "客厅机".to_string())],
            "the room host dropped the joiner's name"
        );

        sent.lock().unwrap().clear();
        let roster = cable::roster_packet(&[cable::RoomRosterEntry {
            seat: 1,
            ready: true,
            name: "客厅机".into(),
            game: "Mario".into(),
        }]);
        host.broadcast(&roster);
        assert!(
            sent.lock().unwrap().iter().any(|packet| packet == &roster),
            "the room host did not send the roster to its seat"
        );
    }

    /// The joiner-side runtime has to surface the host's roster: the session
    /// owns the app, the worker owns the wire, and the roster is one-way.
    #[test]
    fn a_room_client_surfaces_the_hosts_roster() {
        let wire = FeedWire::default();
        let mut client = RoomClient::new(
            1,
            4,
            Pairing::SingleMachine(single_machine_hello()),
            Box::new(wire.clone()),
        )
        .unwrap();
        let roster = cable::roster_packet(&[cable::RoomRosterEntry {
            seat: 2,
            ready: false,
            name: "PC3".into(),
            game: String::new(),
        }]);
        wire.feed(&roster);
        client.pump();
        assert_eq!(client.take_roster(), Some(roster));
        assert_eq!(client.take_roster(), None, "the roster was surfaced twice");
    }

    #[test]
    fn a_late_room_client_starts_at_the_host_frame() {
        let hello = Hello {
            version: cable::HELLO_VERSION,
            platform: 3,
            core: 2,
            rom: [7; 32],
            device: [0; cable::HELLO_DEVICE],
        };
        let client = RoomClient::new_at_frame(
            2,
            4,
            Pairing::SingleMachine(hello),
            Box::new(LoopbackWire),
            1234,
        )
        .unwrap();
        assert_eq!(client.frame(), 1234);
        assert!(!client.armed(), "a late client armed without a state");
    }

    #[test]
    fn a_client_needs_a_single_machine_pairing() {
        let hello = Hello {
            version: cable::HELLO_VERSION,
            platform: 3,
            core: 2,
            rom: [7; 32],
            device: [0; cable::HELLO_DEVICE],
        };
        assert!(
            RoomClient::new(1, 4, Pairing::SingleMachine(hello), Box::new(LoopbackWire)).is_ok()
        );
        assert!(matches!(
            RoomClient::new(1, 4, Pairing::PairedGba, Box::new(LoopbackWire)),
            Err(RoomError::NotSingleMachine)
        ));
    }

    #[test]
    fn a_room_host_says_goodbye_on_every_seat() {
        let one = RecordWire::default();
        let two = RecordWire::default();
        let mut host = RoomHost::new(
            Pairing::SingleMachine(single_machine_hello()),
            vec![(1, Box::new(one.clone())), (2, Box::new(two.clone()))],
            b"state",
        )
        .unwrap();
        // Clear the hello/seat/state the room opened with; only the goodbye
        // matters here.
        one.sent.lock().unwrap().clear();
        two.sent.lock().unwrap().clear();
        host.say_goodbye();
        let end = cable::room_end_packet();
        for wire in [one, two] {
            let sent = wire.sent.lock().unwrap();
            assert!(
                sent.iter().any(|frame| frame == &end),
                "the host dropped a seat without sending ROOM_END"
            );
        }
    }

    #[test]
    fn a_room_client_says_leave_when_it_goes() {
        let wire = RecordWire::default();
        let sent = wire.sent.clone();
        let mut client = RoomClient::new(
            1,
            4,
            Pairing::SingleMachine(single_machine_hello()),
            Box::new(wire),
        )
        .unwrap();
        client.say_goodbye();
        let sent = sent.lock().unwrap();
        assert!(
            sent.iter()
                .any(|frame| *frame == cable::room_leave_packet()),
            "the joiner dropped its wire without sending ROOM_LEAVE"
        );
    }

    #[test]
    fn a_silent_seat_is_dropped_without_the_tcp_keepalive() {
        let wire = FeedWire::default();
        let mut host = RoomHost::new(
            Pairing::SingleMachine(single_machine_hello()),
            vec![(1, Box::new(wire))],
            b"state",
        )
        .unwrap();
        // The real silence window is seconds; the test's is a few milliseconds.
        host.silence = Duration::from_millis(5);
        std::thread::sleep(Duration::from_millis(12));
        assert_eq!(
            host.pump(),
            Some(1),
            "a silent seat held the whole room for the keepalive's ~25 s"
        );
    }

    #[test]
    fn the_host_answers_a_joiners_ping_with_a_pong() {
        let wire = FeedWire::default();
        let sent = wire.sent.clone();
        let mut host = RoomHost::new(
            Pairing::SingleMachine(single_machine_hello()),
            vec![(1, Box::new(wire.clone()))],
            b"state",
        )
        .unwrap();
        sent.lock().unwrap().clear();
        wire.feed(&cable::ping_packet());
        host.pump();
        assert!(
            sent.lock()
                .unwrap()
                .iter()
                .any(|frame| frame == &cable::pong_packet()),
            "the host never answered the heartbeat"
        );
    }

    #[test]
    fn the_joiner_answers_the_hosts_ping_and_ends_on_silence() {
        let wire = FeedWire::default();
        let sent = wire.sent.clone();
        let mut client = RoomClient::new(
            1,
            4,
            Pairing::SingleMachine(single_machine_hello()),
            Box::new(wire.clone()),
        )
        .unwrap();
        sent.lock().unwrap().clear();
        wire.feed(&cable::ping_packet());
        client.pump();
        assert!(
            sent.lock()
                .unwrap()
                .iter()
                .any(|frame| frame == &cable::pong_packet()),
            "the joiner never answered the host's heartbeat"
        );

        // And a host that stops answering ends the room instead of the
        // joiner sitting on "connected" until its 30 s wait limit.
        client.silence = Duration::from_millis(5);
        std::thread::sleep(Duration::from_millis(12));
        let mut core = MockCore::new();
        assert_eq!(
            client.step(&mut core, ButtonMask::default()),
            ClientStep::Ended
        );
    }

    #[test]
    fn the_mock_core_reports_its_frame() {
        let mut core = MockCore::new();
        assert_eq!(core.frames(), 0);
        core.run_frame_pads([ButtonMask::default(); 4]);
        assert_eq!(core.frames(), 1);
    }
}
