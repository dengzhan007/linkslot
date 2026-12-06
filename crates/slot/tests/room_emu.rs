//! The room wired into the real emulator worker: four cores, one room.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use slot::audio::Ring;
use slot::cable::{self, Hello, Pairing};
use slot::emu::{CoreState, EmuHandle, Speed};
use slot_retro::{LinkChannel, MockCore};
use slot_store::{Core, Platform};

#[derive(Clone, Default)]
struct Queue(Arc<Mutex<VecDeque<Vec<u8>>>>);

impl Queue {
    fn push(&self, buf: &[u8]) {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push_back(buf.to_vec());
    }

    fn pop(&self) -> Option<Vec<u8>> {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .pop_front()
    }
}

struct End {
    inbound: Queue,
    outbound: Queue,
}

impl LinkChannel for End {
    fn send(&mut self, _flags: i32, buf: &[u8]) {
        self.outbound.push(buf);
    }

    fn try_recv(&mut self) -> Option<Vec<u8>> {
        self.inbound.pop()
    }
}

fn pairing() -> Pairing {
    Pairing::SingleMachine(Hello {
        version: cable::HELLO_VERSION,
        platform: Platform::Fc.index() as u8,
        core: Core::Nes.index() as u8,
        rom: [7; 32],
        device: [0; cable::HELLO_DEVICE],
    })
}

fn spawn() -> EmuHandle {
    let emu = EmuHandle::spawn(
        Box::new(MockCore::new()),
        PathBuf::from("mock"),
        Arc::new(Ring::new(4096)),
        None,
        None,
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while emu.state() == CoreState::Loading {
        assert!(Instant::now() < deadline, "the core never settled");
        std::thread::sleep(Duration::from_millis(5));
    }
    emu
}

#[test]
fn a_host_and_three_joiners_step_frames_in_the_emulator_worker() {
    let mut host_wires = Vec::new();
    let mut client_wires = Vec::new();
    for seat in 1..=3u8 {
        let to_joiner = Queue::default();
        let to_host = Queue::default();
        host_wires.push((
            seat,
            Box::new(End {
                inbound: to_host.clone(),
                outbound: to_joiner.clone(),
            }) as Box<dyn LinkChannel>,
        ));
        client_wires.push(Box::new(End {
            inbound: to_joiner,
            outbound: to_host,
        }) as Box<dyn LinkChannel>);
    }

    let host = spawn();
    let joiners: Vec<EmuHandle> = (0..3).map(|_| spawn()).collect();
    host.begin_room_host(host_wires, pairing());
    for (index, joiner) in joiners.iter().enumerate() {
        joiner.begin_room_client((index + 1) as u8, 4, pairing(), client_wires.remove(0));
    }
    host.set_speed(Speed::Normal);
    for joiner in &joiners {
        joiner.set_speed(Speed::Normal);
    }

    let deadline = Instant::now() + Duration::from_secs(10);
    while host.linked_frames() < 30
        || joiners.iter().any(|joiner| joiner.linked_frames() < 30)
    {
        assert!(
            Instant::now() < deadline,
            "the room stalled at host {} / joiners {:?}",
            host.linked_frames(),
            joiners
                .iter()
                .map(EmuHandle::linked_frames)
                .collect::<Vec<_>>()
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    assert!(host.link_armed(), "the host room was never armed");
    for (index, joiner) in joiners.iter().enumerate() {
        assert!(
            joiner.link_armed(),
            "joiner {} was never armed",
            index + 1
        );
        assert!(
            joiner.linked_frames() >= 30,
            "joiner {} never stepped",
            index + 1
        );
    }

    host.end_link();
    for joiner in &joiners {
        joiner.end_link();
    }
}
