//! Tests for the `RoomEngine` four-pad room engine.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use linkplay::engine::{
    EndReason, Engine, Event, FrameInput, Host, HostError, LeaveReason, Phase, Status, Step,
    WaitReason,
};
use linkplay::input::ButtonMask;
use linkplay::proto::v1::{
    roster_packet, single_payload, Hello, RoomRosterEntry, DELAY, HELLO_DEVICE, HELLO_VERSION,
};
use linkplay::room_engine::RoomEngine;
use linkplay::sync::lockstep::Pairing;
use linkplay::transport::Channel;

#[derive(Clone, Default)]
struct End {
    q: Arc<Mutex<VecDeque<Vec<u8>>>>,
}

impl End {
    fn push(&self, b: Vec<u8>) {
        self.q.lock().unwrap().push_back(b);
    }
    fn pop(&self) -> Option<Vec<u8>> {
        self.q.lock().unwrap().pop_front()
    }
}

struct Pipe {
    inbound: End,
    outbound: End,
}

impl Channel for Pipe {
    fn send(&mut self, _flags: i32, buf: &[u8]) {
        self.outbound.push(buf.to_vec());
    }
    fn try_recv(&mut self) -> Option<Vec<u8>> {
        self.inbound.pop()
    }
}

fn duplex() -> (Pipe, Pipe) {
    let a = End::default();
    let b = End::default();
    (
        Pipe {
            inbound: b.clone(),
            outbound: a.clone(),
        },
        Pipe {
            inbound: a,
            outbound: b,
        },
    )
}

fn hello() -> Hello {
    Hello {
        version: HELLO_VERSION,
        platform: 3,
        core: 2,
        rom: [0x42; 32],
        device: [0; HELLO_DEVICE],
    }
}

/// A stand-in console: the room samples only seat 0 of `poll_input`, saves a
/// fixed state + SRAM payload and records what a joiner restored.
struct MockHost {
    input: ButtonMask,
    state: Vec<u8>,
    ram: Option<Vec<u8>>,
    loaded_state: Option<Vec<u8>>,
    loaded_ram: Option<Vec<u8>>,
    events: Vec<Event>,
    polls: u32,
    refuse_state: bool,
}

impl MockHost {
    fn new(input: u16, state: &[u8], ram: Option<&[u8]>) -> Self {
        MockHost {
            input: ButtonMask(input),
            state: state.to_vec(),
            ram: ram.map(|r| r.to_vec()),
            loaded_state: None,
            loaded_ram: None,
            events: Vec::new(),
            polls: 0,
            refuse_state: false,
        }
    }
}

impl Host for MockHost {
    fn frame(&self) -> u64 {
        0
    }
    fn poll_input(&mut self) -> [ButtonMask; 4] {
        self.polls += 1;
        [
            self.input,
            ButtonMask::default(),
            ButtonMask::default(),
            ButtonMask::default(),
        ]
    }
    fn save_state(&mut self) -> Result<Vec<u8>, HostError> {
        Ok(self.state.clone())
    }
    fn load_state(&mut self, state: &[u8]) -> Result<(), HostError> {
        if self.refuse_state {
            return Err(HostError::LoadState("refused".into()));
        }
        self.loaded_state = Some(state.to_vec());
        Ok(())
    }
    fn save_ram(&mut self) -> Option<Vec<u8>> {
        self.ram.clone()
    }
    fn load_save_ram(&mut self, save: &[u8]) -> Result<(), HostError> {
        self.loaded_ram = Some(save.to_vec());
        Ok(())
    }
    fn on_event(&mut self, event: &Event) {
        self.events.push(event.clone());
    }
}

/// Tick through `&mut dyn Engine` so the trait-object boundary is exercised.
fn tick(engine: &mut RoomEngine, host: &mut MockHost) -> Step {
    let engine: &mut dyn Engine = engine;
    engine.tick(host)
}

fn status(engine: &RoomEngine) -> Status {
    let engine: &dyn Engine = engine;
    engine.status()
}

fn expected_four(frame: u64) -> [ButtonMask; 4] {
    if frame < DELAY {
        return [ButtonMask::default(); 4];
    }
    [
        ButtonMask(0x0111),
        ButtonMask(0x0222),
        ButtonMask(0x0444),
        ButtonMask(0x0888),
    ]
}

/// Pads of a room that starts with seats 0 (host) and 1 (P2); an optional
/// P3 joins at `join_frame` and only contributes after its seed delay.
fn expected_with_late(frame: u64, join_frame: u64, p3: Option<ButtonMask>) -> [ButtonMask; 4] {
    if frame < DELAY {
        return [ButtonMask::default(); 4];
    }
    let late = match p3 {
        Some(mask) if frame >= join_frame + DELAY => mask,
        _ => ButtonMask::default(),
    };
    [
        ButtonMask(0x0111),
        ButtonMask(0x0222),
        late,
        ButtonMask::default(),
    ]
}

#[test]
fn room_engine_runs_a_four_seat_room_and_says_goodbye() {
    let pairing = Pairing::SingleMachine(hello());
    let host_state = b"host-state".to_vec();
    let host_ram = b"host-sram".to_vec();
    let payload = single_payload(&host_state, Some(&host_ram));

    let mut host_wires: Vec<(u8, Box<dyn Channel>)> = Vec::new();
    let mut client_wires: Vec<Box<dyn Channel>> = Vec::new();
    for seat in 1..=3u8 {
        let (host_side, client_side) = duplex();
        host_wires.push((seat, Box::new(host_side)));
        client_wires.push(Box::new(client_side));
    }
    let mut host_engine = RoomEngine::host(pairing, host_wires, &payload).expect("host room");
    let mut client_engines: Vec<RoomEngine> = client_wires
        .into_iter()
        .enumerate()
        .map(|(index, wire)| {
            RoomEngine::client_at((index + 1) as u8, 4, pairing, wire, 0).expect("joiner room")
        })
        .collect();
    let client_masks = [ButtonMask(0x0222), ButtonMask(0x0444), ButtonMask(0x0888)];
    let mut host = MockHost::new(0x0111, &host_state, Some(&host_ram));
    let mut clients: Vec<MockHost> = client_masks
        .iter()
        .map(|mask| MockHost::new(mask.0, b"joiner-state", None))
        .collect();

    assert!(host_engine.is_host());
    assert!(!client_engines[0].is_host());
    assert_eq!(host_engine.seat_count(), 3);
    assert_eq!(host_engine.frame(), 0);
    assert_eq!(status(&host_engine).phase, Phase::Lobby);
    assert_eq!(status(&host_engine).seats.len(), 3);
    assert_eq!(status(&client_engines[0]).phase, Phase::Lobby);
    assert_eq!(status(&client_engines[0]).seats.len(), 1);
    assert_eq!(status(&client_engines[0]).seats[0].seat, 1);

    let mut host_frames: Vec<FrameInput> = Vec::new();
    let mut joiner_frames: Vec<Vec<FrameInput>> = vec![Vec::new(); 3];
    for _ in 0..400 {
        // Tick joiners first so the host sees their READY in the same pass and
        // both sides sample the first real mask on the same tick.
        for (index, engine) in client_engines.iter_mut().enumerate() {
            match tick(engine, &mut clients[index]) {
                Step::RunFrame(frame) => joiner_frames[index].push(frame),
                Step::Waiting(WaitReason::PeerInput) => {}
                other => panic!("joiner {} unexpected step {other:?}", index + 1),
            }
        }
        match tick(&mut host_engine, &mut host) {
            Step::RunFrame(frame) => host_frames.push(frame),
            Step::Waiting(WaitReason::PeerInput) => {}
            other => panic!("host unexpected step {other:?}"),
        }
        if host_frames.len() >= 30 && joiner_frames.iter().all(|frames| frames.len() >= 30) {
            break;
        }
    }

    assert!(
        host_frames.len() >= 30,
        "host ran {} frames",
        host_frames.len()
    );
    for (index, frames) in joiner_frames.iter().enumerate() {
        assert!(
            frames.len() >= 30,
            "joiner {} only ran {} frames",
            index + 1,
            frames.len()
        );
    }
    for frames in std::iter::once(&host_frames).chain(joiner_frames.iter()) {
        for (index, input) in frames.iter().enumerate() {
            assert_eq!(input.frame, index as u64, "frame numbers arrive in order");
            assert_eq!(
                input.pads,
                expected_four(input.frame),
                "frame {}",
                input.frame
            );
        }
    }
    for (index, client) in clients.iter().enumerate() {
        assert_eq!(
            client.loaded_state.as_deref(),
            Some(host_state.as_slice()),
            "joiner {} never restored the host state",
            index + 1
        );
        assert_eq!(
            client.loaded_ram.as_deref(),
            Some(host_ram.as_slice()),
            "joiner {} never restored the host SRAM",
            index + 1
        );
    }
    assert!(host.events.is_empty(), "host reported a phantom seat loss");
    assert!(host.polls >= 30);

    let host_status = status(&host_engine);
    assert_eq!(host_status.phase, Phase::Playing);
    assert_eq!(host_status.frame, host_frames.len() as u64);
    assert_eq!(
        host_status
            .seats
            .iter()
            .map(|seat| seat.seat)
            .collect::<Vec<_>>(),
        vec![1, 2, 3]
    );
    let first_status = status(&client_engines[0]);
    assert_eq!(first_status.phase, Phase::Playing);
    assert_eq!(first_status.frame, joiner_frames[0].len() as u64);

    // The host's roster broadcast reaches every joiner exactly once.
    let roster = roster_packet(&[RoomRosterEntry {
        seat: 1,
        ready: true,
        name: "P2".into(),
        game: "Mario".into(),
    }]);
    host_engine.broadcast(&roster);
    for _ in 0..3 {
        let _ = tick(&mut host_engine, &mut host);
        for (index, engine) in client_engines.iter_mut().enumerate() {
            let _ = tick(engine, &mut clients[index]);
        }
    }
    for engine in client_engines.iter_mut() {
        assert_eq!(engine.take_roster(), Some(roster.clone()));
        assert_eq!(engine.take_roster(), None, "the roster surfaced twice");
    }
    assert_eq!(host_engine.take_roster(), None);

    // The host's farewell ends every joiner room through the engine boundary.
    host_engine.leave(LeaveReason::User);
    for (index, engine) in client_engines.iter_mut().enumerate() {
        assert_eq!(
            tick(engine, &mut clients[index]),
            Step::Ended(EndReason::RoomClosed)
        );
        assert_eq!(status(engine).phase, Phase::Ended);
        assert_eq!(
            tick(engine, &mut clients[index]),
            Step::Ended(EndReason::RoomClosed)
        );
    }
}

#[test]
fn a_joiner_that_refuses_the_host_state_ends_with_error() {
    let pairing = Pairing::SingleMachine(hello());
    let payload = single_payload(b"host-state", Some(b"host-sram"));
    let (host_wire, client_wire) = duplex();
    let mut host_engine = RoomEngine::host(
        pairing,
        vec![(1, Box::new(host_wire) as Box<dyn Channel>)],
        &payload,
    )
    .expect("host room");
    let mut client_engine =
        RoomEngine::client_at(1, 4, pairing, Box::new(client_wire), 0).expect("joiner room");
    let mut host = MockHost::new(0x0111, b"host-state", Some(b"host-sram"));
    let mut client = MockHost::new(0x0222, b"joiner-state", None);
    client.refuse_state = true;

    assert_eq!(
        tick(&mut client_engine, &mut client),
        Step::Ended(EndReason::Error)
    );
    assert_eq!(status(&client_engine).phase, Phase::Ended);
    assert_eq!(
        tick(&mut client_engine, &mut client),
        Step::Ended(EndReason::Error)
    );
    assert!(client.loaded_state.is_none());
    // The host is still waiting for its seat and has not advanced.
    assert_eq!(
        tick(&mut host_engine, &mut host),
        Step::Waiting(WaitReason::PeerInput)
    );
    assert_eq!(host_engine.frame(), 0);
}

#[test]
fn a_late_seat_joins_the_running_room_at_the_host_frame() {
    let pairing = Pairing::SingleMachine(hello());
    let payload = single_payload(b"host-state", None);
    let (first_host_wire, first_client_wire) = duplex();
    let mut host_engine = RoomEngine::host(
        pairing,
        vec![(1, Box::new(first_host_wire) as Box<dyn Channel>)],
        &payload,
    )
    .expect("host room");
    let mut first_client =
        RoomEngine::client_at(1, 4, pairing, Box::new(first_client_wire), 0).expect("seat 1");
    let mut host = MockHost::new(0x0111, b"host-state", None);
    let mut p2 = MockHost::new(0x0222, b"joiner-state", None);

    let mut host_frames = 0u64;
    let mut p2_frames = 0u64;
    while host_engine.frame() < 8 {
        if let Step::RunFrame(input) = tick(&mut first_client, &mut p2) {
            assert_eq!(input.frame, p2_frames);
            assert_eq!(input.pads, expected_with_late(input.frame, 0, None));
            p2_frames += 1;
        }
        if let Step::RunFrame(input) = tick(&mut host_engine, &mut host) {
            assert_eq!(input.frame, host_frames);
            assert_eq!(input.pads, expected_with_late(input.frame, 0, None));
            host_frames += 1;
        }
    }
    assert_eq!(host_frames, 8);
    // The joiner lags the host by the frame whose PADS is still in flight.
    assert_eq!(p2_frames, 7);

    let (late_host_wire, late_client_wire) = duplex();
    let frame = host_engine
        .add_seat(2, Box::new(late_host_wire), &payload)
        .expect("the host accepts a late seat")
        .expect("a host engine reports the starting frame");
    assert_eq!(frame, 8);
    assert_eq!(
        host_engine.add_seat(2, Box::new(duplex().0), &payload),
        Err("DuplicateSeat(2)".to_string())
    );
    let mut late_client =
        RoomEngine::client_at(2, 4, pairing, Box::new(late_client_wire), frame).expect("seat 2");
    let mut p3 = MockHost::new(0x0444, b"late-state", None);
    assert_eq!(late_client.frame(), 8);
    assert_eq!(status(&late_client).phase, Phase::Lobby);
    assert!(late_client.take_roster().is_none());

    let late_mask = Some(ButtonMask(0x0444));
    let mut late_frames = 0u64;
    for _ in 0..120 {
        // The existing seat keeps running; the host pauses until the late seat
        // has restored its state and said READY.
        if let Step::RunFrame(input) = tick(&mut first_client, &mut p2) {
            assert_eq!(input.frame, p2_frames);
            assert_eq!(input.pads, expected_with_late(input.frame, 8, late_mask));
            p2_frames += 1;
        }
        if let Step::RunFrame(input) = tick(&mut late_client, &mut p3) {
            assert_eq!(input.frame, 8 + late_frames);
            assert_eq!(input.pads, expected_with_late(input.frame, 8, late_mask));
            late_frames += 1;
        }
        if let Step::RunFrame(input) = tick(&mut host_engine, &mut host) {
            assert_eq!(input.frame, host_frames);
            assert_eq!(input.pads, expected_with_late(input.frame, 8, late_mask));
            host_frames += 1;
        }
        if host_frames >= 20 && late_frames >= 8 {
            break;
        }
    }
    assert!(host_frames >= 20, "host stopped at {}", host_frames);
    assert!(
        late_frames >= 8,
        "late seat only ran {} frames",
        late_frames
    );
    assert!(
        p2_frames >= 18,
        "the existing seat stopped at {}",
        p2_frames
    );
    assert_eq!(
        p3.loaded_state.as_deref(),
        Some(b"host-state".as_slice()),
        "the late seat never restored the host state"
    );
    assert_eq!(status(&late_client).phase, Phase::Playing);
    assert_eq!(status(&late_client).frame, 8 + late_frames);
    // Before its seed delay the late seat contributes idle masks; after it,
    // its real input appears in P3's slot on every engine.
    assert_eq!(
        expected_with_late(8, 8, late_mask)[2],
        ButtonMask::default()
    );
    assert_eq!(expected_with_late(11, 8, late_mask)[2], ButtonMask(0x0444));
}

/// P5 matrix #2: in a running four-seat room one joiner leaves mid-match; the
/// host reports `SeatLeft` to its frontend, stops waiting for that seat and
/// the remaining seats keep stepping the same frames with the dropped pad 0.
#[test]
fn a_mid_match_seat_drop_lets_remaining_seats_keep_running() {
    let pairing = Pairing::SingleMachine(hello());
    let host_state = b"host-state".to_vec();
    let host_ram = b"host-sram".to_vec();
    let payload = single_payload(&host_state, Some(&host_ram));

    let mut host_wires: Vec<(u8, Box<dyn Channel>)> = Vec::new();
    let mut client_wires: Vec<Box<dyn Channel>> = Vec::new();
    for seat in 1..=3u8 {
        let (host_side, client_side) = duplex();
        host_wires.push((seat, Box::new(host_side)));
        client_wires.push(Box::new(client_side));
    }
    let mut host_engine = RoomEngine::host(pairing, host_wires, &payload).expect("host room");
    let masks = [0x0222u16, 0x0444, 0x0888];
    let mut seats: Vec<(u8, RoomEngine, MockHost, u64)> = client_wires
        .into_iter()
        .enumerate()
        .map(|(index, wire)| {
            (
                (index + 1) as u8,
                RoomEngine::client_at((index + 1) as u8, 4, pairing, wire, 0).expect("joiner room"),
                MockHost::new(masks[index], b"joiner-state", None),
                index as u64,
            )
        })
        .collect();
    let mut host = MockHost::new(0x0111, &host_state, Some(&host_ram));
    let mut host_runs = 0u64;
    let mut host_frames: Vec<FrameInput> = Vec::new();
    let mut joiner_frames: Vec<Vec<FrameInput>> = vec![Vec::new(); 3];

    // First play 20 frames with all four seats present.
    for _ in 0..500 {
        for (seat, engine, core, index) in seats.iter_mut() {
            match tick(engine, core) {
                Step::RunFrame(input) => {
                    assert_eq!(
                        input.frame,
                        joiner_frames[*index as usize].len() as u64,
                        "seat {seat}"
                    );
                    assert_eq!(input.pads, expected_four(input.frame), "seat {seat}");
                    joiner_frames[*index as usize].push(input);
                }
                Step::Waiting(WaitReason::PeerInput) => {}
                other => panic!("seat {seat} unexpected step {other:?}"),
            }
        }
        match tick(&mut host_engine, &mut host) {
            Step::RunFrame(input) => {
                assert_eq!(input.frame, host_runs, "host frame");
                assert_eq!(input.pads, expected_four(input.frame), "host pads");
                host_runs += 1;
                host_frames.push(input);
            }
            Step::Waiting(WaitReason::PeerInput) => {}
            other => panic!("host unexpected step {other:?}"),
        }
        if host_runs >= 20 && joiner_frames.iter().all(|frames| frames.len() >= 19) {
            break;
        }
    }
    assert!(host_runs >= 20, "host only ran {host_runs} frames");
    assert!(
        joiner_frames.iter().all(|frames| frames.len() >= 19),
        "not every joiner reached 19 frames"
    );
    assert!(host.events.is_empty(), "phantom seat loss before the drop");

    // Seat 2 (the middle entry) leaves cleanly mid-match.
    let (seat, mut engine, _core, index) = seats.remove(1);
    assert_eq!(seat, 2);
    engine.goodbye();
    drop(engine);
    let _ = index;
    let dropped_before = host_runs;

    // The host notices the leave on its next tick: one SeatLeft event to the
    // frontend and a Waiting(Seat) tick, not a frozen room.
    assert_eq!(
        tick(&mut host_engine, &mut host),
        Step::Waiting(WaitReason::Seat),
        "the tick that observes the leave waits for the seat transition"
    );
    let seat_left: Vec<(u8, LeaveReason)> = host
        .events
        .iter()
        .filter_map(|event| match event {
            Event::SeatLeft { seat, reason } => Some((*seat, *reason)),
            _ => None,
        })
        .collect();
    assert_eq!(
        seat_left,
        vec![(2, LeaveReason::SeatLost)],
        "the frontend must receive SeatLeft for the dropped seat"
    );
    let remaining: Vec<u8> = status(&host_engine).seats.iter().map(|s| s.seat).collect();
    assert_eq!(remaining, vec![1, 3], "remaining seats after the drop");

    // The remaining seats keep running the same frames; the dropped seat's pad
    // is zero from then on and every remaining player sees the same pads.
    let expected_after = |frame: u64| -> [ButtonMask; 4] {
        if frame < DELAY {
            return [ButtonMask::default(); 4];
        }
        [
            ButtonMask(0x0111),
            ButtonMask(0x0222),
            ButtonMask::default(),
            ButtonMask(0x0888),
        ]
    };
    let mut runs_after = [0u64; 2];
    let mut host_runs_after = 0u64;
    for _ in 0..600 {
        for (i, (seat, engine, core, index)) in seats.iter_mut().enumerate() {
            match tick(engine, core) {
                Step::RunFrame(input) => {
                    let base = joiner_frames[*index as usize].len() as u64;
                    assert_eq!(
                        input.frame,
                        base + runs_after[i],
                        "seat {seat} frame continuity after the drop"
                    );
                    // The PADS already in flight when the leave was reported
                    // still carries the leaving seat's last pad; every frame
                    // broadcast after the seat is removed carries zero.
                    let expected = if runs_after[i] == 0 {
                        expected_four(input.frame)
                    } else {
                        expected_after(input.frame)
                    };
                    assert_eq!(input.pads, expected, "seat {seat} pads after the drop");
                    runs_after[i] += 1;
                }
                Step::Waiting(WaitReason::PeerInput) => {}
                other => panic!("seat {seat} unexpected step after drop: {other:?}"),
            }
        }
        match tick(&mut host_engine, &mut host) {
            Step::RunFrame(input) => {
                assert_eq!(input.frame, dropped_before + host_runs_after);
                assert_eq!(input.pads, expected_after(input.frame));
                host_runs_after += 1;
            }
            Step::Waiting(WaitReason::PeerInput) => {}
            other => panic!("host unexpected step after drop: {other:?}"),
        }
        if host_runs_after >= 20 && runs_after.iter().all(|runs| *runs >= 19) {
            break;
        }
    }
    assert!(
        host_runs_after >= 20,
        "host stopped after the drop at {host_runs_after}"
    );
    assert!(
        runs_after.iter().all(|runs| *runs >= 19),
        "a remaining joiner stopped after the drop: {runs_after:?}"
    );
    assert_eq!(
        host.events.len(),
        1,
        "exactly one SeatLeft event for the single drop: {:?}",
        host.events
    );
    assert_eq!(
        status(&host_engine)
            .seats
            .iter()
            .map(|s| s.seat)
            .collect::<Vec<_>>(),
        vec![1, 3]
    );
}
