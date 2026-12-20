//! Two bridges over an in-memory duplex wire: JSON commands in, JSON events out.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use linkplay::proto::v1::DELAY;
use linkplay::transport::Channel;
use linkplay_bridge::{b64_encode, hello_from_game, Bridge};
use serde_json::{json, Value};

type Queue = Arc<Mutex<VecDeque<Vec<u8>>>>;

struct Endpoint {
    inbound: Queue,
    outbound: Queue,
}

impl Channel for Endpoint {
    fn send(&mut self, _flags: i32, buf: &[u8]) {
        self.outbound.lock().unwrap().push_back(buf.to_vec());
    }
    fn try_recv(&mut self) -> Option<Vec<u8>> {
        self.inbound.lock().unwrap().pop_front()
    }
}

fn duplex() -> (Endpoint, Endpoint) {
    let a = Arc::new(Mutex::new(VecDeque::new()));
    let b = Arc::new(Mutex::new(VecDeque::new()));
    (
        Endpoint {
            inbound: b.clone(),
            outbound: a.clone(),
        },
        Endpoint {
            inbound: a,
            outbound: b,
        },
    )
}

fn pad_for(player: u8, frame: u64) -> u16 {
    let v = (frame as u16)
        .wrapping_mul(0x9e37)
        .wrapping_add((player as u16 + 1).wrapping_mul(0x1234));
    v & 0x0fff
}

fn run_sim(state: u64, frame: u64, pads: &[u16; 4]) -> u64 {
    let mut h = state;
    let mut mix = |value: u64| {
        for byte in value.to_le_bytes() {
            h ^= byte as u64;
            h = h.wrapping_mul(0x100_0000_01b3);
        }
    };
    mix(0xf001);
    mix(frame);
    for pad in pads {
        mix(*pad as u64);
    }
    h
}

fn frame_command(n: u64) -> String {
    json!({"cmd":"frame","n":n,"pads":[pad_for(0,n), pad_for(1,n), 0, 0]}).to_string()
}

fn parse_events(events: &[String]) -> Vec<Value> {
    events
        .iter()
        .map(|line| {
            serde_json::from_str::<Value>(line).unwrap_or_else(|_| panic!("bad event {line}"))
        })
        .collect()
}

fn run_until(target: u64) -> (Vec<u64>, Vec<u64>, Bridge, Bridge) {
    let (hwire, jwire) = duplex();
    let hello = hello_from_game(None, "bridge").unwrap();
    let seed = b"BRIDGE-STATE-SEED-0123456789".to_vec();
    let mut host = Bridge::host(hello, seed.clone());
    let mut joiner = Bridge::join(hello);
    host.attach(Box::new(hwire));
    joiner.attach(Box::new(jwire));

    let mut sent = [0u64; 2];
    let mut next_run = [0u64; 2];
    let mut states = [0xcbf2_9ce4_8422_2325u64; 2];
    let mut hashes = [Vec::new(), Vec::new()];
    let mut ended_seen = false;

    for _ in 0..200_000u32 {
        // Frontends report local inputs a few frames ahead.
        for side in 0..2usize {
            while sent[side] <= next_run[side] + 2 && sent[side] < target + 10 {
                let command = frame_command(sent[side]);
                let bridge = if side == 0 { &mut host } else { &mut joiner };
                let events = parse_events(&bridge.handle_line(&command));
                collect(
                    side,
                    &events,
                    &mut next_run,
                    &mut states,
                    &mut hashes,
                    target,
                    &mut ended_seen,
                );
                sent[side] += 1;
            }
        }
        for side in 0..2usize {
            let bridge = if side == 0 { &mut host } else { &mut joiner };
            let events = parse_events(&bridge.pump());
            collect(
                side,
                &events,
                &mut next_run,
                &mut states,
                &mut hashes,
                target,
                &mut ended_seen,
            );
        }
        if hashes[0].len() as u64 == target && hashes[1].len() as u64 == target {
            break;
        }
    }
    assert!(!ended_seen, "a bridge ended before the target frame count");
    assert_eq!(host.state(), seed.as_slice(), "host state must stay intact");
    assert_eq!(
        joiner.state(),
        seed.as_slice(),
        "joiner must load the host state"
    );
    (hashes[0].clone(), hashes[1].clone(), host, joiner)
}

fn collect(
    side: usize,
    events: &[Value],
    next_run: &mut [u64; 2],
    states: &mut [u64; 2],
    hashes: &mut [Vec<u64>; 2],
    target: u64,
    ended_seen: &mut bool,
) {
    for event in events {
        match event.get("event").and_then(|e| e.as_str()) {
            Some("run") => {
                let frame = event["frame"].as_u64().unwrap();
                assert_eq!(frame, next_run[side], "side {side}: frames arrive in order");
                if frame >= target {
                    next_run[side] = frame + 1;
                    continue;
                }
                let raw = event["pads"].as_array().unwrap();
                let mut pads = [0u16; 4];
                for (i, item) in raw.iter().enumerate() {
                    pads[i] = item.as_u64().unwrap() as u16;
                }
                if frame < DELAY {
                    assert_eq!(
                        pads, [0u16; 4],
                        "seeded idle masks for the first DELAY frames"
                    );
                } else {
                    let sampled_at = frame - DELAY;
                    assert_eq!(
                        pads,
                        [pad_for(0, sampled_at), pad_for(1, sampled_at), 0, 0],
                        "side {side}: wrong pads at frame {frame}"
                    );
                }
                states[side] = run_sim(states[side], frame, &pads);
                hashes[side].push(states[side]);
                next_run[side] = frame + 1;
            }
            Some("ended") => *ended_seen = true,
            Some("error") => panic!("bridge error: {event}"),
            _ => {}
        }
    }
}

#[test]
fn two_bridges_play_a_full_pair_match_through_json_commands() {
    let (host_hashes, joiner_hashes, mut host, mut joiner) = run_until(150);
    assert_eq!(host_hashes.len(), 150);
    assert_eq!(host_hashes, joiner_hashes, "bridged pair diverged");
    assert!(host_hashes.windows(2).all(|pair| pair[0] != pair[1]));
    // Inputs reported a few frames ahead let the pair run slightly past the
    // 150 comparable frames; event delivery on the two bridges can lag by a
    // few frames because the driver stops pumping as soon as both recorded
    // 150 run events.
    assert!(host.host_frame() >= 150);
    assert!(joiner.host_frame() >= host.host_frame());

    let status = parse_events(&host.handle_line(r#"{"cmd":"status"}"#));
    assert_eq!(status[0]["event"], "status");
    assert_eq!(status[0]["role"], "host");
    assert_eq!(status[0]["phase"], "playing");
    assert!(status[0]["frame"].as_u64().unwrap() >= 150);

    // Leaving says farewell through the engine; the other side observes it.
    let left = parse_events(&host.handle_line(r#"{"cmd":"leave"}"#));
    assert_eq!(left[0]["event"], "ended");
    assert_eq!(left[0]["reason"], "left");
    let mut peer_ended = None;
    for _ in 0..100 {
        for event in parse_events(&joiner.pump()) {
            if event["event"] == "ended" {
                peer_ended = event["reason"].as_str().map(str::to_string);
            }
        }
        if peer_ended.is_some() {
            break;
        }
    }
    assert_eq!(peer_ended.as_deref(), Some("peer_left"));
}

#[test]
fn a_host_can_upload_and_replace_its_state_via_the_state_command() {
    let hello = hello_from_game(None, "H").unwrap();
    let mut host = Bridge::host(hello, b"first".to_vec());
    let replacement = vec![0u8, 1, 2, 0xfe, 0xff];
    let events =
        host.handle_line(&json!({"cmd":"state","bytes": b64_encode(&replacement)}).to_string());
    assert!(events.is_empty());
    assert_eq!(host.state(), replacement.as_slice());
    // Joiner role ignores state uploads (its state comes from the host).
    let mut joiner = Bridge::join(hello);
    let events = joiner.handle_line(&json!({"cmd":"state","bytes": b64_encode(b"x")}).to_string());
    assert!(events.is_empty());
    assert!(joiner.state().is_empty());
}
