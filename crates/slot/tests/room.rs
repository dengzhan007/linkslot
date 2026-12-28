//! Four devices, one Famicom: the headless room demo.
//!
//! The transports are in-memory queues, so the test exercises the real
//! [`RoomHost`]/[`RoomClient`] state machines and the real [`Cable`] packets
//! without sockets or timing.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use slot::cable::{self, Hello, Pairing};
use slot::room::{CoreAdapter, HostStep, RoomClient, RoomHost};
use slot_retro::{ButtonMask, LinkChannel, MockCore, RetroCore};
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

fn pads() -> [ButtonMask; 4] {
    [
        ButtonMask(ButtonMask::A),
        ButtonMask(ButtonMask::B),
        ButtonMask(ButtonMask::START),
        ButtonMask(ButtonMask::SELECT),
    ]
}

#[test]
fn one_host_and_three_joiners_run_the_same_four_pad_frames() {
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

    let mut host_core = MockCore::new();
    let state = cable::single_payload(
        &host_core.serialize().expect("host state"),
        host_core.save_ram().as_deref(),
    );
    let mut host = RoomHost::new(pairing(), host_wires, &state).expect("host room");
    let mut clients: Vec<RoomClient> = client_wires
        .into_iter()
        .enumerate()
        .map(|(index, wire)| {
            RoomClient::new((index + 1) as u8, 4, pairing(), wire).expect("client room")
        })
        .collect();
    let mut cores: Vec<MockCore> = (0..3).map(|_| MockCore::new()).collect();
    let masks = pads();

    let mut host_ran = 0u64;
    for tick in 0..10_000 {
        if host_ran < 300 {
            if let HostStep::Ran { .. } = host.step(&mut CoreAdapter(&mut host_core), masks[0]) {
                host_ran += 1;
            }
        }
        for (index, client) in clients.iter_mut().enumerate() {
            if cores[index].frames() < 300 {
                let _ = client.step(&mut CoreAdapter(&mut cores[index]), masks[index + 1]);
            }
        }
        if host_ran == 300 && cores.iter().all(|core| core.frames() == 300) {
            break;
        }
        assert!(tick < 9_999, "the room stalled at host frame {host_ran}");
    }

    assert_eq!(host_core.frames(), 300, "the host did not run 300 frames");
    assert!(
        host.armed(),
        "the host ended the run without all three seats armed"
    );
    assert_eq!(
        clients.iter().map(RoomClient::seat).collect::<Vec<_>>(),
        vec![1, 2, 3],
        "the host handed out the wrong seats"
    );

    let host_state = host_core.serialize().expect("host final state");
    for (index, core) in cores.iter_mut().enumerate() {
        assert_eq!(core.frames(), 300, "joiner {} fell behind", index + 1);
        assert_eq!(
            core.last_pads(),
            masks,
            "joiner {} saw another frame's pads",
            index + 1
        );
        assert_eq!(
            core.serialize().expect("joiner final state"),
            host_state,
            "joiner {} diverged from the host",
            index + 1
        );
    }
    assert_eq!(host_core.last_pads(), masks);
}
