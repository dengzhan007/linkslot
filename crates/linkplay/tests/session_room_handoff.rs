//! Hand-off from the session-window room assembly to real `RoomEngine`s.
//!
//! A host `session::Session` accepts three joiners through its pending-join
//! queue, validates their `LINK_JOIN` with `decide_join`, stores the verified
//! wires with early-frame replay, and emits `ROOM_START` via `start_room_host`.
//! The same wires are then handed to `RoomEngine::host` / `RoomEngine::client_at`
//! and must arm and run frames together without any other glue.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use linkplay::engine::{Engine, FrameInput, Host, HostError, Step, WaitReason};
use linkplay::input::ButtonMask;
use linkplay::proto::v1::{
    decode_link_join_game, single_payload, GameStart, Hello, RoomRosterEntry, HELLO_DEVICE,
    HELLO_VERSION,
};
use linkplay::room_engine::RoomEngine;
use linkplay::session::handshake::{decide_join, JoinDecision};
use linkplay::session::room_wire::{classify_room_frame, RoomWireFrame};
use linkplay::session::state::Session;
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

struct MockHost {
    input: ButtonMask,
    state: Vec<u8>,
    ram: Option<Vec<u8>>,
    loaded_state: Option<Vec<u8>>,
}

impl MockHost {
    fn new(input: u16, state: &[u8], ram: Option<&[u8]>) -> Self {
        MockHost {
            input: ButtonMask(input),
            state: state.to_vec(),
            ram: ram.map(|r| r.to_vec()),
            loaded_state: None,
        }
    }
}

impl Host for MockHost {
    fn frame(&self) -> u64 {
        0
    }
    fn poll_input(&mut self) -> [ButtonMask; 4] {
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
        self.loaded_state = Some(state.to_vec());
        Ok(())
    }
    fn save_ram(&mut self) -> Option<Vec<u8>> {
        self.ram.clone()
    }
    fn load_save_ram(&mut self, _save: &[u8]) -> Result<(), HostError> {
        Ok(())
    }
}

fn tick(engine: &mut RoomEngine, host: &mut MockHost) -> Step {
    let engine: &mut dyn Engine = engine;
    engine.tick(host)
}

#[test]
fn room_window_assembly_hands_its_wires_to_live_room_engines() {
    let t0 = std::time::Instant::now();
    let pairing = Pairing::SingleMachine(hello());
    let game = GameStart {
        platform: 3,
        core: 2,
        rom: [0x42; 32],
        name: "Contra".into(),
    };
    let mut host_session = Session::new(t0);
    let mut joiners: Vec<Session> = Vec::new();

    // The host accepts three transports and waits for each LINK_JOIN; every
    // joiner announces itself with begin_joiner_handshake.
    for seat in 1..=3u8 {
        let (host_side, client_side) = duplex();
        host_session.queue_pending_join(Some(seat), 0, Box::new(host_side), t0);
        let mut joiner = Session::new(t0);
        joiner.begin_joiner_handshake(seat as u16, Box::new(client_side), true, Some(&game), t0);
        joiners.push(joiner);
    }

    // Host side: validate every LINK_JOIN and install the verified wire with
    // its early frames replayed.
    let pending = std::mem::take(&mut host_session.pending_joins);
    assert_eq!(pending.len(), 3);
    for mut pending in pending {
        let seat = pending.seat.expect("room seat offered");
        let frame = pending.transport.try_recv().expect("LINK_JOIN arrived");
        let decoded = decode_link_join_game(&frame).expect("LINK_JOIN tail");
        let decision = decide_join(decoded, pending.seat, false, Some(&game));
        assert_eq!(decision, JoinDecision::Seat { seat });
        host_session.push_room_wire_replay(
            seat,
            std::mem::take(&mut pending.first),
            pending.transport,
        );
    }
    assert_eq!(host_session.room_wires.len(), 3);

    let roster = vec![RoomRosterEntry {
        seat: 1,
        ready: true,
        name: "Alice".into(),
        game: "Contra".into(),
    }];
    assert_eq!(host_session.send_room_roster_to_wires(roster), Some(1));

    // ROOM_START goes out on every ready wire; leftovers none.
    let mut ready = std::mem::take(&mut host_session.room_wires);
    host_session.start_room_host(&mut ready);
    host_session.room_runtime_started();
    assert!(host_session.room_attached);
    assert_eq!(ready.len(), 3);

    // Each joiner consumes its ROOM_START and hands its wire to the engine.
    let mut client_engines: Vec<RoomEngine> = Vec::new();
    for (index, joiner) in joiners.iter_mut().enumerate() {
        let mut pending = joiner.pending_mode.take().expect("pending mode");
        // LINK_JOIN/ROOM_READY/ROSTER/ROOM_START share the client's pipe in
        // order; the client's room opener drains frames until ROOM_START.
        loop {
            let frame = pending.transport.try_recv().expect("frame for joiner");
            match classify_room_frame(&frame) {
                RoomWireFrame::Start => break,
                RoomWireFrame::Ready(_) | RoomWireFrame::Roster(_) => continue,
                other => panic!("joiner {} unexpected pre-start frame {other:?}", index + 1),
            }
        }
        client_engines.push(
            RoomEngine::client_at((index + 1) as u8, 4, pairing, pending.transport, 0)
                .expect("joiner engine"),
        );
    }
    let payload = single_payload(b"host-state", Some(b"host-sram"));
    let mut host_engine = RoomEngine::host(pairing, ready, &payload).expect("host engine");
    assert!(host_engine.is_host());
    assert_eq!(host_engine.seat_count(), 3);

    let client_masks = [ButtonMask(0x0222), ButtonMask(0x0444), ButtonMask(0x0888)];
    let mut host = MockHost::new(0x0111, b"host-state", Some(b"host-sram"));
    let mut clients: Vec<MockHost> = client_masks
        .iter()
        .map(|mask| MockHost::new(mask.0, b"joiner-state", None))
        .collect();

    let mut host_frames: Vec<FrameInput> = Vec::new();
    let mut joiner_frames: Vec<Vec<FrameInput>> = vec![Vec::new(); 3];
    for _ in 0..400 {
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
    assert!(host_frames.len() >= 30, "host ran {}", host_frames.len());
    for (index, frames) in joiner_frames.iter().enumerate() {
        assert!(
            frames.len() >= 30,
            "joiner {} ran {} frames",
            index + 1,
            frames.len()
        );
    }
    // The joiner restored the host's state through the wire the window handed
    // to the engine.
    for (index, client) in clients.iter().enumerate() {
        assert_eq!(
            client.loaded_state.as_deref(),
            Some(&b"host-state"[..]),
            "joiner {} restored host state",
            index + 1
        );
    }

    // Runtime teardown: engines say goodbye on the same wires, the window
    // leaves the room clean.
    for engine in &mut client_engines {
        engine.goodbye();
    }
    host_engine.goodbye();
    host_session.stop_room_runtime(true);
    assert!(!host_session.room_attached && !host_session.link_attached);
    assert!(host_session.room_wires.is_empty());
}
