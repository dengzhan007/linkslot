//! Classification of frames arriving on room assembly wires.
//!
//! Before the room runtime takes the wires, the session reads each joiner wire
//! and dispatches on the packet kind in a fixed order: seat assignment, name,
//! ready flag, preview state, leave, start, game identity, roster, end; anything
//! else is cable traffic (HELLO/state chunks/first pads) held for the runtime.

use crate::proto::v1::*;
use std::time::Duration;

use crate::transport::Channel;

/// One packet decoded from a room assembly wire.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoomWireFrame {
    /// Host assigned this seat and announced the room capacity.
    Seat { assigned: u8, capacity: u8 },
    /// Device name of the seat.
    Name(String),
    /// Ready flag of the seat.
    Ready(bool),
    /// Host preview state for the joiner's emulator.
    Preview(Vec<u8>),
    /// A seat left cleanly.
    Leave,
    /// The host started the room.
    Start,
    /// The game a seat is playing.
    GameStart(GameStart),
    /// Seat roster snapshot.
    Roster(Vec<RoomRosterEntry>),
    /// A joiner's late-join end / rejection.
    End,
    /// Not room-assembly traffic: cable frames held for the room runtime.
    Cable,
}

/// Decode one frame from a room assembly wire in the protocol's dispatch order.
pub fn classify_room_frame(frame: &[u8]) -> RoomWireFrame {
    if let Some((assigned, capacity)) = decode_seat(frame) {
        return RoomWireFrame::Seat { assigned, capacity };
    }
    if let Some(name) = decode_name(frame) {
        return RoomWireFrame::Name(name);
    }
    if let Some(ready) = decode_room_ready(frame) {
        return RoomWireFrame::Ready(ready);
    }
    if let Some(state) = decode_room_preview(frame) {
        return RoomWireFrame::Preview(state.to_vec());
    }
    if is_room_leave(frame) {
        return RoomWireFrame::Leave;
    }
    if is_room_start(frame) {
        return RoomWireFrame::Start;
    }
    if let Some(start) = decode_game_start(frame) {
        return RoomWireFrame::GameStart(start);
    }
    if let Some(entries) = decode_roster(frame) {
        return RoomWireFrame::Roster(entries);
    }
    if is_room_end(frame) {
        return RoomWireFrame::End;
    }
    RoomWireFrame::Cable
}

/// One event produced by reading a joiner's wire while waiting for the host's
/// SEAT assignment (`scan_seat`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SeatEvent {
    GameStart(GameStart),
    RemoteStart,
    Pending,
    JoinFrame(u64),
    Rejected(u8),
    Ended,
    Seat {
        assigned: u8,
        capacity: u8,
    },
    /// Non-handshake frame: keep it for the room replay in arrival order.
    Buffered(Vec<u8>),
}

/// Read up to `*budget` frames from `wire` for a joiner waiting for SEAT.
/// Events are returned in arrival order; reading stops right after a Seat,
/// Rejected or Ended event (remaining frames stay on the wire). Frames that are
/// not room-join handshake traffic are returned as `Buffered` in arrival order.
pub fn scan_seat(wire: &mut dyn Channel, budget: &mut usize) -> Vec<SeatEvent> {
    let mut events = Vec::new();
    while *budget > 0 {
        let Some(frame) = wire.try_recv() else {
            break;
        };
        *budget -= 1;
        if let Some(start) = decode_game_start(&frame) {
            events.push(SeatEvent::GameStart(start));
        } else if is_room_start(&frame) {
            events.push(SeatEvent::RemoteStart);
        } else if is_room_pending(&frame) {
            events.push(SeatEvent::Pending);
        } else if let Some(frame_no) = decode_room_frame(&frame) {
            events.push(SeatEvent::JoinFrame(frame_no));
        } else if let Some(reason) = decode_room_reject(&frame) {
            events.push(SeatEvent::Rejected(reason));
            break;
        } else if is_room_end(&frame) {
            events.push(SeatEvent::Ended);
            break;
        } else if let Some((assigned, capacity)) = decode_seat(&frame) {
            events.push(SeatEvent::Seat { assigned, capacity });
            break;
        } else {
            events.push(SeatEvent::Buffered(frame));
        }
    }
    events
}
/// Grace for the other connected seats to announce the same cart once a first
/// seat is ready, before the host starts the room with only the ready seats.
pub const ROOM_START_GRACE: Duration = Duration::from_millis(750);

/// Whether the host can start the room now.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum RoomStartGate {
    /// No seat is ready with the host's cart yet: keep collecting.
    WaitForReady,
    /// Some seats are ready but others are still announcing: wait a bit longer.
    WaitForSeats,
    /// Start the room with the ready seats; the others are left behind.
    Start,
}

/// Decide whether the host can start the room: `ready` seats agreed on the
/// host's cart, `waiting` did not (yet), and `since_first_peer` is how long
/// the host has had a connected peer to collect round (`room_join_at`).
pub fn room_start_gate(
    ready: usize,
    waiting: usize,
    since_first_peer: Option<Duration>,
) -> RoomStartGate {
    if ready == 0 {
        return RoomStartGate::WaitForReady;
    }
    let waited = since_first_peer.is_some_and(|since| since >= ROOM_START_GRACE);
    if waiting > 0 && !waited {
        return RoomStartGate::WaitForSeats;
    }
    RoomStartGate::Start
}

/// Seat wires split into two groups (`ready`, `keep`).
pub type RoomWireGroups<T> = (Vec<(u8, T)>, Vec<(u8, T)>);

/// Split room wires into seats whose peer is ready on a cart agreeing with the
/// host (`ready`) and the rest (`keep`), preserving order within each group.
pub fn partition_room_wires<T>(
    wires: Vec<(u8, T)>,
    mut agrees: impl FnMut(u8) -> bool,
) -> RoomWireGroups<T> {
    let mut ready = Vec::new();
    let mut keep = Vec::new();
    for (seat, wire) in wires {
        if agrees(seat) {
            ready.push((seat, wire));
        } else {
            keep.push((seat, wire));
        }
    }
    (ready, keep)
}
/// A joiner may start its room runtime once the host announced the same cart
/// as `own` (`agrees`), sent `ROOM_START` (`remote_start`) and a wire exists.
/// On success the first `(seat, wire)` is taken out of `wires` and returned.
pub fn joiner_start_seat<T>(
    wires: &mut Vec<(u8, T)>,
    own: &GameStart,
    host_game: Option<&GameStart>,
    remote_start: bool,
) -> Option<(u8, T)> {
    let host_game = host_game?;
    if !own.agrees(host_game) || wires.is_empty() || !remote_start {
        return None;
    }
    Some(wires.remove(0))
}
#[cfg(test)]
mod tests {
    use super::*;

    fn game() -> GameStart {
        GameStart {
            platform: 3,
            core: 2,
            rom: [7; 32],
            name: "Contra".into(),
        }
    }

    #[test]
    fn each_room_assembly_packet_is_classified() {
        assert_eq!(
            classify_room_frame(&seat_packet(2, 4)),
            RoomWireFrame::Seat {
                assigned: 2,
                capacity: 4
            }
        );
        assert_eq!(
            classify_room_frame(&name_packet("Alice")),
            RoomWireFrame::Name("Alice".into())
        );
        assert_eq!(
            classify_room_frame(&room_ready_packet(true)),
            RoomWireFrame::Ready(true)
        );
        assert_eq!(
            classify_room_frame(&room_ready_packet(false)),
            RoomWireFrame::Ready(false)
        );
        assert_eq!(
            classify_room_frame(&room_preview_packet(&[1, 2, 3])),
            RoomWireFrame::Preview(vec![1, 2, 3])
        );
        assert_eq!(
            classify_room_frame(&room_leave_packet()),
            RoomWireFrame::Leave
        );
        assert_eq!(
            classify_room_frame(&room_start_packet()),
            RoomWireFrame::Start
        );
        assert_eq!(
            classify_room_frame(&game_start_packet(&game())),
            RoomWireFrame::GameStart(game())
        );
        let entries = vec![RoomRosterEntry {
            seat: 1,
            ready: true,
            name: "Alice".into(),
            game: "Contra".into(),
        }];
        assert_eq!(
            classify_room_frame(&roster_packet(&entries)),
            RoomWireFrame::Roster(entries)
        );
        assert_eq!(classify_room_frame(&room_end_packet()), RoomWireFrame::End);
    }

    #[test]
    fn cable_traffic_is_left_for_the_room_runtime() {
        let hello = Hello {
            version: HELLO_VERSION,
            platform: 3,
            core: 2,
            rom: [7; 32],
            device: [0; HELLO_DEVICE],
        };
        assert_eq!(
            classify_room_frame(&hello_packet(hello)),
            RoomWireFrame::Cable
        );
        assert_eq!(classify_room_frame(&[]), RoomWireFrame::Cable);
        assert_eq!(classify_room_frame(&[0, 1, 2, 3]), RoomWireFrame::Cable);
    }

    #[test]
    fn an_empty_preview_is_still_a_preview_and_game_frames_do_not_leak_into_roster() {
        assert_eq!(
            classify_room_frame(&room_preview_packet(&[])),
            RoomWireFrame::Preview(Vec::new())
        );
        // A GAME_START is classified as such, never as a roster or seat.
        let start = game_start_packet(&game());
        assert!(matches!(
            classify_room_frame(&start),
            RoomWireFrame::GameStart(..)
        ));
    }

    #[test]
    fn seat_scan_collects_handshake_events_in_order_and_stops_at_seat() {
        use crate::transport::loopback::LoopbackLink;
        let mut wire = LoopbackLink::default();
        wire.send(0, b"early");
        wire.send(0, &game_start_packet(&game()));
        wire.send(0, &room_start_packet());
        wire.send(0, &room_pending_packet());
        wire.send(0, &room_frame_packet(42));
        wire.send(0, &[0xEE, 1, 2]);
        wire.send(0, &seat_packet(2, 4));
        wire.send(0, b"after-seat");
        let mut budget = 8;
        let events = scan_seat(&mut wire, &mut budget);
        assert_eq!(
            events,
            vec![
                SeatEvent::Buffered(b"early".to_vec()),
                SeatEvent::GameStart(game()),
                SeatEvent::RemoteStart,
                SeatEvent::Pending,
                SeatEvent::JoinFrame(42),
                SeatEvent::Buffered(vec![0xEE, 1, 2]),
                SeatEvent::Seat {
                    assigned: 2,
                    capacity: 4
                },
            ]
        );
        assert_eq!(budget, 1);
        // Frames after the SEAT stay on the wire for the room.
        assert_eq!(wire.try_recv().as_deref(), Some(&b"after-seat"[..]));
    }

    #[test]
    fn seat_scan_stops_at_reject_or_end_and_resumes_after_a_budget_cut() {
        use crate::transport::loopback::LoopbackLink;
        let mut wire = LoopbackLink::default();
        wire.send(0, &room_pending_packet());
        wire.send(0, &room_reject_packet(3));
        wire.send(0, &seat_packet(1, 4));
        let mut budget = 8;
        assert_eq!(
            scan_seat(&mut wire, &mut budget),
            vec![SeatEvent::Pending, SeatEvent::Rejected(3)]
        );
        assert_eq!(wire.try_recv().as_deref(), Some(&seat_packet(1, 4)[..]));

        let mut wire = LoopbackLink::default();
        wire.send(0, b"one");
        wire.send(0, &room_start_packet());
        wire.send(0, &room_end_packet());
        wire.send(0, b"tail");
        let mut budget = 8;
        assert_eq!(
            scan_seat(&mut wire, &mut budget),
            vec![
                SeatEvent::Buffered(b"one".to_vec()),
                SeatEvent::RemoteStart,
                SeatEvent::Ended
            ]
        );
        assert_eq!(wire.try_recv().as_deref(), Some(&b"tail"[..]));

        // A cut budget stops early; a later pass resumes where it left off.
        let mut wire = LoopbackLink::default();
        wire.send(0, b"a");
        wire.send(0, b"b");
        wire.send(0, &seat_packet(3, 4));
        let mut budget = 2;
        assert_eq!(
            scan_seat(&mut wire, &mut budget),
            vec![
                SeatEvent::Buffered(b"a".to_vec()),
                SeatEvent::Buffered(b"b".to_vec())
            ]
        );
        assert_eq!(budget, 0);
        let mut budget = 8;
        assert_eq!(
            scan_seat(&mut wire, &mut budget),
            vec![SeatEvent::Seat {
                assigned: 3,
                capacity: 4
            }]
        );
    }

    #[test]
    fn room_start_needs_a_ready_seat_and_waits_for_others_during_the_grace() {
        use RoomStartGate::*;
        assert_eq!(room_start_gate(0, 0, None), WaitForReady);
        assert_eq!(
            room_start_gate(0, 2, Some(Duration::from_secs(5))),
            WaitForReady
        );
        // Everyone connected is ready: start immediately, no grace needed.
        assert_eq!(room_start_gate(2, 0, None), Start);
        // Others still announcing: wait until the grace has elapsed.
        assert_eq!(room_start_gate(1, 1, None), WaitForSeats);
        assert_eq!(
            room_start_gate(1, 1, Some(Duration::from_millis(749))),
            WaitForSeats
        );
        assert_eq!(
            room_start_gate(1, 1, Some(Duration::from_millis(750))),
            Start
        );
        assert_eq!(room_start_gate(1, 2, Some(Duration::from_secs(2))), Start);
    }

    #[test]
    fn ready_and_unready_wires_are_partitioned_preserving_order() {
        let wires = vec![(1u8, 'a'), (2, 'b'), (3, 'c'), (4, 'd')];
        let (ready, keep) = partition_room_wires(wires.clone(), |seat| seat == 1 || seat == 3);
        assert_eq!(ready, vec![(1, 'a'), (3, 'c')]);
        assert_eq!(keep, vec![(2, 'b'), (4, 'd')]);
        let (ready, keep) = partition_room_wires(wires, |_| false);
        assert!(ready.is_empty());
        assert_eq!(keep.len(), 4);
        let (ready, keep) = partition_room_wires(vec![(2, 'b')], |_| true);
        assert_eq!(ready, vec![(2, 'b')]);
        assert!(keep.is_empty());
    }

    #[test]
    fn joiner_starts_only_on_same_cart_remote_start_and_a_wire() {
        let own = game();
        let mut other = game();
        other.rom = [9; 32];
        let mut wires = vec![(2u8, 'w'), (3, 'x')];
        // Not started by the host yet.
        assert!(joiner_start_seat(&mut wires, &own, Some(&own), false).is_none());
        // Host on another cart.
        assert!(joiner_start_seat(&mut wires, &own, Some(&other), true).is_none());
        // Host game unknown.
        assert!(joiner_start_seat(&mut wires, &own, None, true).is_none());
        assert_eq!(wires.len(), 2, "a refused start must not consume wires");
        // Ready: the first wire is handed over and the rest stay queued.
        assert_eq!(
            joiner_start_seat(&mut wires, &own, Some(&own), true),
            Some((2, 'w'))
        );
        assert_eq!(wires, vec![(3, 'x')]);
        // No wire left.
        let mut none: Vec<(u8, char)> = Vec::new();
        assert!(joiner_start_seat(&mut none, &own, Some(&own), true).is_none());
    }
}
