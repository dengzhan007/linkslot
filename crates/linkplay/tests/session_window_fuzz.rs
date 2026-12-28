//! Deterministic fuzz of the session-window facade.
//!
//! Random sequences of wire/room/preview/cross/handshake operations on
//! `linkplay::session::Session` must never panic and must keep the window's
//! structural invariants (bounded pre-attach spools, per-seat preview/slots,
//! a quiet peer's wire dropped, a reset window empty).

use std::time::{Duration, Instant};

use linkplay::proto::v1::*;
use linkplay::session::keepalive::Keepalive;
use linkplay::session::state::Session;
use linkplay::session::wire_ops::classify_inbound;
use linkplay::transport::channel::Channel;
use linkplay::transport::loopback::LoopbackLink;

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

#[test]
fn random_session_window_operations_keep_invariants() {
    let t0 = Instant::now();
    let mut rng = Lcg(0x5eed_1234_abcd_0001);
    let contra = GameStart {
        platform: 3,
        core: 2,
        rom: [7; 32],
        name: "Contra".into(),
    };
    let mario = GameStart {
        platform: 3,
        core: 2,
        rom: [8; 32],
        name: "Mario".into(),
    };
    let mut session = Session::new(t0);
    let mut now = t0;

    for step in 0..3000u64 {
        now += Duration::from_millis(rng.below(400));
        match rng.below(24) {
            0 => {
                // A new pair socket: live wire plus optional pre-mode frames.
                let mut live = LoopbackLink::default();
                live.send(0, b"live");
                let first = if rng.below(2) == 0 {
                    vec![b"early".to_vec()]
                } else {
                    Vec::new()
                };
                session.install_pair_wire(first, Box::new(live), now);
            }
            1 => {
                // A joiner announces LINK_JOIN on a freshly accepted transport.
                let game = if rng.below(2) == 0 {
                    Some(&contra)
                } else {
                    None
                };
                session.begin_joiner_handshake(
                    rng.below(0xffff) as u16,
                    Box::new(LoopbackLink::default()),
                    rng.below(2) == 0,
                    game,
                    now,
                );
            }
            2 => {
                // A host accepts a transport and waits for LINK_JOIN.
                session.queue_pending_join(
                    if rng.below(2) == 0 {
                        Some(1 + rng.below(3) as u8)
                    } else {
                        None
                    },
                    rng.below(0xffff) as u16,
                    Box::new(LoopbackLink::default()),
                    now,
                );
            }
            3 => {
                // A room-mode socket waits for the host's SEAT.
                let first = if rng.below(2) == 0 {
                    vec![b"x".to_vec()]
                } else {
                    Vec::new()
                };
                session.queue_pending_seat(Box::new(LoopbackLink::default()), first, now);
            }
            4 => {
                // Inject a frame into the session wire.
                if let Some(wire) = session.link_wire.as_mut() {
                    let frame: Vec<u8> = match rng.below(6) {
                        0 => ping_packet().to_vec(),
                        1 => game_start_packet(&contra),
                        2 => resync_packet().to_vec(),
                        3 => sig_packet(rng.below(500), rng.below(9999)).to_vec(),
                        4 => encode(rng.below(500), rng.below(0xffff) as u16).to_vec(),
                        _ => vec![0xFF; rng.below(16) as usize],
                    };
                    wire.send(0, &frame);
                }
            }
            5 => {
                // Drain the wire and classify every inbound frame.
                let batch = session.drain_link_wire(now);
                for frame in &batch.frames {
                    let _ = classify_inbound(frame);
                }
                if batch.closed {
                    let _ = session.drop_closed_wire();
                }
            }
            6 => {
                // Spool a pre-attach cable frame (bounded, variable size).
                let len = rng.below(700) as usize;
                let frame = vec![(step & 0xff) as u8; len];
                let _ = session.spool_cable_frame(&frame);
            }
            7 => {
                // Wrap the current wire (and its spooled frames) for replay.
                if session.link_wire.is_none() {
                    session.link_wire = Some(Box::new(LoopbackLink::default()));
                }
                let wire = session.link_wire.take().unwrap();
                let (wire, _) = session.take_replay_wire(wire);
                session.link_wire = Some(wire);
            }
            8 => {
                // Old-peer grace poll with varying inputs.
                let _ = session.poll_old_peer_grace(
                    now,
                    if rng.below(3) == 0 {
                        None
                    } else {
                        Some(contra.rom)
                    },
                    rng.below(4) == 0,
                );
            }
            9 => {
                // HELLO overdue check with varying inputs.
                let _ = session.peer_hello_overdue(
                    now,
                    rng.below(2) == 0,
                    rng.below(2) == 0,
                    rng.below(2) == 0,
                );
            }
            10 => {
                // A verified room seat joins with optional early frames.
                let seat = 1 + rng.below(4) as u8;
                let first = if rng.below(3) == 0 {
                    vec![b"early".to_vec()]
                } else {
                    Vec::new()
                };
                let mut live = LoopbackLink::default();
                live.send(0, b"live");
                session.push_room_wire_replay(seat, first, Box::new(live));
            }
            11 => {
                // Room assembly broadcasts on every pass.
                session.announce_room_game(&contra);
                let _ = session.send_device_name_to_wires(&format!("P{}", rng.below(3)));
                let _ = session.send_room_ready();
                let roster = vec![RoomRosterEntry {
                    seat: 1,
                    ready: rng.below(2) == 0,
                    name: "A".into(),
                    game: "G".into(),
                }];
                let _ = session.send_room_roster_to_wires(roster);
            }
            12 => {
                // Spool and replay per-seat room frames.
                let seat = 1 + rng.below(4) as u8;
                let _ = session.spool_room_frame(seat, b"room-frame".to_vec());
                let (_wire, _frames) =
                    session.take_room_replay_wire(seat, Box::new(LoopbackLink::default()));
            }
            13 => {
                // Start the host runtime: ready wires get START, leftovers END.
                let mut ready = vec![(
                    1u8,
                    Box::new(LoopbackLink::default()) as Box<dyn linkplay::transport::Channel>,
                )];
                session.start_room_host(&mut ready);
            }
            14 => {
                // A room seat is dropped / left / kicked.
                let seat = 1 + rng.below(4) as u8;
                let _ = session.drop_room_seat(seat);
            }
            15 => {
                // Room runtime starts, or stops with either role.
                if rng.below(2) == 0 {
                    session.room_runtime_started();
                } else {
                    session.stop_room_runtime(rng.below(2) == 0);
                }
            }
            16 => {
                // Keepalive tick: a quiet peer's wire is dropped.
                let tick = session.tick_keepalive(now);
                if tick == Keepalive::Quiet {
                    assert!(session.link_wire.is_none());
                }
            }
            17 => {
                // Handshake poll with random arming/progress.
                let _ = session.poll_handshake(
                    now,
                    rng.below(3) == 0,
                    rng.below(2) == 0,
                    rng.below(100_000),
                );
            }
            18 => {
                // Attach cycle: cable or netpacket, optional cancel.
                let cable = rng.below(2) == 0;
                let _ = session.begin_attach(
                    now,
                    cable,
                    rng.below(100_000),
                    rng.below(2) as u16,
                    contra.rom,
                );
                if rng.below(3) == 0 {
                    session.cancel_handshake();
                }
            }
            19 => {
                // Preview request lifecycle.
                let seats: Vec<u8> = session.room_wires.iter().map(|(s, _)| *s).collect();
                if session.wants_room_preview(seats.into_iter()) {
                    let (tx, rx) = std::sync::mpsc::channel();
                    if rng.below(2) == 0 {
                        let _ = tx.send(vec![1, 2, 3]);
                    }
                    session.set_preview_request(rx);
                }
                if let Some(state) = session.poll_preview_state() {
                    let sent = session.send_room_preview(state);
                    assert!(sent <= 4, "at most one packet per seat");
                }
            }
            20 => {
                // Cross-version attempt: begin, feed counters, finish/decline.
                if rng.below(2) == 0 {
                    let _ = session.begin_cross_attempt(&contra, &mario, now);
                }
                if rng.below(2) == 0 {
                    let _ = session.observe_cross_data(now, rng.below(100), rng.below(100));
                }
                if rng.below(3) == 0 {
                    let counters = if rng.below(2) == 0 {
                        None
                    } else {
                        Some((rng.below(100), rng.below(100)))
                    };
                    let _ = session.finish_cross_attempt(now, counters);
                }
                if rng.below(4) == 0 {
                    session.decline_cross(mario.rom);
                }
            }
            21 => {
                // Late seat results / late joiner greeting on a scratch wire.
                if rng.below(2) == 0 {
                    session.note_late_seat_added();
                } else {
                    session.late_seat_started_room();
                }
                let mut wire = LoopbackLink::default();
                linkplay::session::wire_ops::greet_late_room_joiner(&mut wire, &contra, "Host");
            }
            22 => {
                // Detach bookkeeping vs full session reset.
                if rng.below(2) == 0 {
                    session.reset_after_detach(now);
                } else {
                    session.send_end();
                    session.reset_session();
                    assert!(session.link_wire.is_none() && session.room_wires.is_empty());
                }
            }
            _ => {
                // Wire announcements / clock sharing / follow refusal / goodbye.
                let _ = session.announce_game(&contra);
                let _ = session.share_clock(true, 1_700_000_000, 480);
                let _ = session.refuse_follow(FollowRefusal::Busy);
                let _ = session.say_goodbye(true);
            }
        }

        // Structural invariants after every single operation.
        assert!(session.pending_wire.len() <= 512, "pre-attach frame cap");
        let bytes: usize = session.pending_wire.iter().map(Vec::len).sum();
        assert!(bytes <= 4 * 1024 * 1024, "pre-attach byte cap");
        assert!(session.preview.sent_count() <= 4);
        assert_eq!(session.room.seen_name.len(), 4);
        assert_eq!(session.room.seen_ready.len(), 4);
        if session.link_attached {
            // A pair never pings the session-window keepalive while attached.
            let tick = session.tick_keepalive(now);
            assert!(tick == Keepalive::Idle, "attached pair keepalive");
        }
    }

    // The window is still resettable after the random walk (stopping the
    // room runtime first, as the frontend's end-of-session branch does).
    session.stop_room_runtime(false);
    session.send_end();
    session.reset_session();
    assert!(session.link_wire.is_none());
    assert!(session.room_wires.is_empty());
    assert!(!session.link_attached && !session.room_attached);
    assert_eq!(
        session.poll_handshake(now + Duration::from_secs(1), false, false, 0),
        linkplay::session::wire_ops::HandshakeOutcome::Idle
    );
}
