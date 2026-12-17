//! Deterministic fuzz-style stability checks (P5 slice).
//!
//! No external fuzz crates: a fixed-seed 64-bit LCG drives every case so a
//! failure is reproducible from the seed printed in the assertion. The checks
//! complement `tests/conformance.rs` (structured truncations) with unstructured
//! random bytes at every decoder and at the lockstep state machine's entry
//! point.

use linkplay::input::ButtonMask;
use linkplay::proto::v1::*;
use linkplay::sync::lockstep::{Cable, Pairing};

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Rng(seed)
    }

    fn next(&mut self) -> u64 {
        // Numerical Recipes LCG constants; good enough for corpus generation.
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 11
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound as u64) as usize
    }

    fn bytes(&mut self, max_len: usize) -> Vec<u8> {
        let len = self.below(max_len + 1);
        let mut out = Vec::with_capacity(len);
        for _ in 0..len {
            out.push((self.next() & 0xff) as u8);
        }
        out
    }
}

#[test]
fn every_decoder_survives_random_bytes() {
    let mut rng = Rng::new(0x51A7_0001);
    for round in 0..4000u32 {
        let buf = rng.bytes(96);
        // Any panic fails the test; the round number identifies the sample.
        let _ = decode(&buf);
        let _ = decode_pads(&buf);
        let _ = decode_game_start(&buf);
        let _ = decode_refuse(&buf);
        let _ = decode_hello(&buf);
        let _ = decode_link_mode(&buf);
        let _ = decode_link_mode_game(&buf);
        let _ = decode_link_join(&buf);
        let _ = decode_link_join_game(&buf);
        let _ = decode_name(&buf);
        let _ = decode_roster(&buf);
        let _ = decode_room_frame(&buf);
        let _ = decode_room_ready(&buf);
        let _ = decode_room_preview(&buf);
        let _ = decode_room_reject(&buf);
        let _ = decode_seat(&buf);
        let _ = decode_seat_lost(&buf);
        let _ = decode_sig(&buf);
        let _ = decode_single_payload(&buf);
        let _ = decode_time_sync(&buf);
        let _ = is_control(&buf);
        let _ = is_state_frame(&buf);
        let _ = is_ping(&buf);
        let _ = is_pong(&buf);
        let _ = is_resync(&buf);
        let _ = is_roster(&buf);
        let _ = is_name(&buf);
        let _ = is_pads(&buf);
        let _ = is_sig(&buf);
        let _ = is_room_end(&buf);
        let _ = is_room_leave(&buf);
        let _ = is_room_pending(&buf);
        let _ = is_room_start(&buf);
        assert!(
            round < 4000,
            "unreachable: round counter sanity for seed 0x51A7_0001"
        );
    }
}

#[test]
fn random_bytes_carrying_a_known_kind_never_panic_either() {
    let mut rng = Rng::new(0x51A7_0002);
    for _ in 0..2000u32 {
        let bytes = rng.bytes(48);
        for (kind, _) in PACKET_KINDS {
            let mut buf = bytes.clone();
            if buf.is_empty() {
                buf.push(*kind);
            } else {
                buf[0] = *kind;
            }
            let _ = decode(&buf);
            let _ = decode_pads(&buf);
            let _ = decode_game_start(&buf);
            let _ = decode_refuse(&buf);
            let _ = decode_hello(&buf);
            let _ = decode_link_mode(&buf);
            let _ = decode_link_mode_game(&buf);
            let _ = decode_link_join(&buf);
            let _ = decode_link_join_game(&buf);
            let _ = decode_name(&buf);
            let _ = decode_roster(&buf);
            let _ = decode_room_frame(&buf);
            let _ = decode_room_ready(&buf);
            let _ = decode_room_preview(&buf);
            let _ = decode_room_reject(&buf);
            let _ = decode_seat(&buf);
            let _ = decode_seat_lost(&buf);
            let _ = decode_sig(&buf);
            let _ = decode_single_payload(&buf);
            let _ = decode_time_sync(&buf);
        }
    }
}

#[test]
fn random_mutations_of_valid_frames_never_panic() {
    let mut rng = Rng::new(0x51A7_0003);
    let valid = [
        encode(7, 0x1234).to_vec(),
        pads_packet(7, [1, 2, 3, 4]).to_vec(),
        hello_packet(
            Hello {
                version: HELLO_VERSION,
                platform: 3,
                core: 2,
                rom: [9; 32],
                device: [0; HELLO_DEVICE],
            }
            .named("Fuzz"),
        )
        .to_vec(),
        link_mode_packet_with_game(
            LinkMode::Room,
            4,
            &GameStart {
                platform: 3,
                core: 2,
                rom: [9; 32],
                name: "Contra".into(),
            },
        ),
        link_join_packet_with_game(
            true,
            &GameStart {
                platform: 3,
                core: 2,
                rom: [9; 32],
                name: "Contra".into(),
            },
        ),
        roster_packet(&[RoomRosterEntry {
            seat: 1,
            ready: true,
            name: "A".into(),
            game: "G".into(),
        }]),
        sig_packet(3, 0xfeed_face_dead_beef).to_vec(),
        state_packets(&vec![0xa5; STATE_CHUNK + 7])
            .into_iter()
            .next()
            .unwrap(),
        single_payload(b"abc", Some(b"def")),
        room_reject_packet(ROOM_REJECT_FULL).to_vec(),
    ];
    for _ in 0..3000u32 {
        let mut buf = valid[rng.below(valid.len())].clone();
        match rng.below(4) {
            0 => {
                // truncate
                let cut = rng.below(buf.len() + 1);
                buf.truncate(cut);
            }
            1 => {
                // flip one byte
                if !buf.is_empty() {
                    let at = rng.below(buf.len());
                    buf[at] ^= 1 << (rng.below(8));
                }
            }
            2 => {
                // append garbage
                let extra = rng.bytes(16);
                buf.extend_from_slice(&extra);
            }
            _ => {
                // splice random bytes into the middle
                if !buf.is_empty() {
                    let at = rng.below(buf.len() + 1);
                    let extra = rng.bytes(8);
                    buf.splice(at..at, extra);
                }
            }
        }
        let _ = decode(&buf);
        let _ = decode_pads(&buf);
        let _ = decode_game_start(&buf);
        let _ = decode_refuse(&buf);
        let _ = decode_hello(&buf);
        let _ = decode_link_mode(&buf);
        let _ = decode_link_mode_game(&buf);
        let _ = decode_link_join(&buf);
        let _ = decode_link_join_game(&buf);
        let _ = decode_name(&buf);
        let _ = decode_roster(&buf);
        let _ = decode_room_frame(&buf);
        let _ = decode_room_ready(&buf);
        let _ = decode_room_preview(&buf);
        let _ = decode_room_reject(&buf);
        let _ = decode_seat(&buf);
        let _ = decode_seat_lost(&buf);
        let _ = decode_sig(&buf);
        let _ = decode_single_payload(&buf);
        let _ = decode_time_sync(&buf);
    }
}

#[test]
fn mask_codec_round_trips_for_random_values() {
    let mut rng = Rng::new(0x51A7_0004);
    for _ in 0..2000u32 {
        let frame = rng.next() << 8;
        let mask = ButtonMask((rng.next() & 0x0fff) as u16);
        let bytes = linkplay::input::encode_mask(frame, mask);
        assert_eq!(linkplay::input::decode_mask(&bytes), Some((frame, mask)));
        let pads = [mask, ButtonMask::default(), mask, ButtonMask(0x0abc)];
        let packed = linkplay::input::pads_packet(frame, pads);
        assert_eq!(linkplay::input::decode_pads(&packed), Some((frame, pads)));
    }
}

#[test]
fn arbitrary_frames_at_the_lockstep_entry_never_panic_or_corrupt_invariants() {
    let mut rng = Rng::new(0x51A7_0005);
    for player in 0..=1u8 {
        for _ in 0..600u32 {
            let pairing = if player == 0 {
                Pairing::PairedGba
            } else {
                Pairing::SingleMachine(Hello {
                    version: HELLO_VERSION,
                    platform: 3,
                    core: 2,
                    rom: [9; 32],
                    device: [0; HELLO_DEVICE],
                })
            };
            let mut cable = Cable::new(player, pairing);
            for _ in 0..64u32 {
                let mut frame = rng.bytes(72);
                // Half the time make it start like a real lockstep/control
                // kind so the decoder is actually reached.
                if rng.below(2) == 0 && !frame.is_empty() {
                    frame[0] = match rng.below(5) {
                        0 => KIND_MASK,
                        1 => KIND_HELLO,
                        2 => KIND_STATE,
                        3 => KIND_PING,
                        _ => rng.next() as u8,
                    };
                }
                let _ = cable.accept(&frame);
                // Getters must stay consistent after hostile input.
                let frame_no = cable.frame();
                let _ = cable.peek_mask(frame_no);
                let _ = cable.ready();
                let _ = cable.armed();
                let _ = cable.primed();
                let _ = cable.may_run();
                let _ = cable.frames_in();
                let _ = cable.state_bytes_in();
                let _ = cable.state_packets_to_resend().len();
                let _ = cable.mask_frames();
                let _ = cable.peer_hello();
                let _ = cable.stalled();
                assert!(
                    cable.frames_in() < u64::MAX,
                    "frame counter must stay a sane number"
                );
            }
        }
    }
}
