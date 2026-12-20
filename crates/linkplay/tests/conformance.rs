//! LinkPlay Protocol V1 conformance tests.
//!
//! These pin the frozen tables of `doc/link-protocol.md` §7 and exercise the
//! codec-level items of the §9 checklist: length/field offsets of every packet,
//! optional `GAME_START` tails, state chunking and checksum, and the rule that
//! no decoder panics on hostile bytes.

use linkplay::proto::v1::*;

const ROM: [u8; 32] = [0x11; 32];

fn game() -> GameStart {
    GameStart {
        platform: 3,
        core: 2,
        rom: ROM,
        name: "Contra".to_string(),
    }
}

fn hello() -> Hello {
    Hello {
        version: HELLO_VERSION,
        platform: 3,
        core: 2,
        rom: ROM,
        device: [0; HELLO_DEVICE],
    }
    .named("LivingRoom")
}

// ---------------------------------------------------------------------------
// Frozen constants and tables (§7)
// ---------------------------------------------------------------------------

#[test]
fn frozen_versions_and_sizes() {
    assert_eq!(LINKPLAY_PROTOCOL_VERSION, 1, "LinkPlay Protocol V1");
    assert_eq!(LINK_PROTOCOL_VERSION, 4, "wire revision of V1");
    assert_eq!(HELLO_VERSION, 2, "HELLO revision of V1");
    assert_eq!(PACKET, 11);
    assert_eq!(PADS_LEN, 17);
    assert_eq!(SIG_LEN, 17);
    assert_eq!(NAME_MAX, 16);
    assert_eq!(GAME_NAME_MAX, 32);
    assert_eq!(ROSTER_NAME_MAX, 24);
    assert_eq!(HELLO_DEVICE, 16);
    assert_eq!(HELLO_LEN, 52);
    assert_eq!(LINK_MODE_LEN, 4);
    assert_eq!(LINK_JOIN_LEN, 3);
    assert_eq!(LINK_JOIN_FOUR_PAD, 0x01);
    assert_eq!(ROOM_FRAME_LEN, 9);
    assert_eq!(ROOM_REJECT_LEN, 2);
    assert_eq!(STATE_CHUNK, 60_000);
    assert_eq!(DELAY, 3);
    assert_eq!(RESYNC_AFTER, 60);
    assert_eq!(QUIET_FRAMES, 180);
}

#[test]
fn platform_ids_are_the_frozen_appendix_only_table() {
    assert_eq!(
        PLATFORM_IDS,
        &[
            (0, "GBA"),
            (1, "GB"),
            (2, "GBC"),
            (3, "FC"),
            (4, "SFC"),
            (5, "MD"),
            (6, "Arcade"),
            (7, "NeoGeo"),
            (8, "ONS"),
        ]
    );
    for (index, (id, name)) in PLATFORM_IDS.iter().enumerate() {
        assert_eq!(*id as usize, index, "platform ids must stay dense");
        assert_eq!(platform_id(name), Some(*id));
        assert_eq!(platform_name(*id), Some(*name));
    }
    assert_eq!(platform_id("NES"), None);
    assert_eq!(platform_name(9), None);
}

#[test]
fn core_ids_are_the_frozen_append_only_table() {
    assert_eq!(
        CORE_IDS,
        &[
            (0, "mgba"),
            (1, "gpsp"),
            (2, "fceumm"),
            (3, "supafaust"),
            (4, "genesis_plus_gx"),
            (5, "snes9x"),
            (6, "nestopia"),
            (7, "arqgba"),
            (8, "fbneo"),
            (9, "onsyuri"),
        ]
    );
    for (index, (id, name)) in CORE_IDS.iter().enumerate() {
        assert_eq!(*id as usize, index, "core ids must stay dense");
        assert_eq!(core_id(name), Some(*id));
        assert_eq!(core_name(*id), Some(*name));
    }
    assert_eq!(core_id("mGBA"), None);
    assert_eq!(core_name(10), None);
}

#[test]
fn packet_kind_table_lists_every_kind_once() {
    let expected = [
        (0x00, "MASK"),
        (0x01, "STATE"),
        (0x02, "STATE_END"),
        (0x03, "READY"),
        (0x04, "HELLO"),
        (0x10, "GAME_START"),
        (0x11, "GAME_END"),
        (0x12, "GAME_REFUSE"),
        (0x13, "PING"),
        (0x14, "PONG"),
        (0x1b, "TIME_SYNC"),
        (0x1c, "RESYNC"),
        (0x20, "PADS"),
        (0x21, "SEAT"),
        (0x22, "SEAT_LOST"),
        (0x23, "ROOM_END"),
        (0x24, "ROSTER"),
        (0x25, "NAME"),
        (0x26, "ROOM_READY"),
        (0x27, "ROOM_START"),
        (0x28, "ROOM_PREVIEW"),
        (0x29, "SIG"),
        (0x2a, "LINK_MODE"),
        (0x2b, "LINK_JOIN"),
        (0x2c, "ROOM_LEAVE"),
        (0x2d, "ROOM_FRAME"),
        (0x2e, "ROOM_REJECT"),
        (0x2f, "ROOM_PENDING"),
    ];
    assert_eq!(PACKET_KINDS, &expected);
    let mut kinds: Vec<u8> = PACKET_KINDS.iter().map(|(kind, _)| *kind).collect();
    let count = kinds.len();
    kinds.sort_unstable();
    kinds.dedup();
    assert_eq!(kinds.len(), count, "duplicate packet kind in table");
    for (kind, name) in PACKET_KINDS {
        assert_eq!(kind_name(*kind), Some(*name));
        assert!(is_known_kind(*kind));
    }
    assert_eq!(kind_name(0x05), None);
    assert!(!is_known_kind(0x05));
}

// ---------------------------------------------------------------------------
// L0 packets
// ---------------------------------------------------------------------------

#[test]
fn mask_frame_round_trips_and_rejects_other_bytes() {
    let bytes = encode(0x0102_0304_0506_0708, 0x0abc);
    assert_eq!(bytes[0], KIND_MASK);
    assert_eq!(&bytes[1..9], &0x0102_0304_0506_0708u64.to_le_bytes());
    assert_eq!(&bytes[9..11], &0x0abcu16.to_le_bytes());
    assert_eq!(decode(&bytes), Some((0x0102_0304_0506_0708, 0x0abc)));
    assert_eq!(decode(&bytes[..10]), None);
    let mut wrong_kind = bytes;
    wrong_kind[0] = KIND_READY;
    assert_eq!(decode(&wrong_kind), None);
}

#[test]
fn pads_frame_round_trips_four_little_endian_masks() {
    let bytes = pads_packet(42, [0x0001, 0x0002, 0x0004, 0x0008]);
    assert_eq!(bytes.len(), PADS_LEN);
    assert_eq!(bytes[0], KIND_PADS);
    assert!(is_pads(&bytes));
    assert_eq!(
        decode_pads(&bytes),
        Some((42, [0x0001, 0x0002, 0x0004, 0x0008]))
    );
    assert_eq!(decode_pads(&bytes[..PADS_LEN - 1]), None);
    assert_eq!(decode_pads(&[]), None);
    // Reserved bits 12–15 must be zero on the wire; the codec is a pure
    // pass-through and does not silently mask a buggy sender.
    let dirty = pads_packet(0, [0xf000, 0, 0, 0]);
    assert_eq!(decode_pads(&dirty).unwrap().1[0], 0xf000);
}

#[test]
fn game_start_round_trips_with_identity_and_name() {
    let start = game();
    let bytes = game_start_packet(&start);
    assert_eq!(bytes.len(), 36 + "Contra".len());
    assert!(is_control(&bytes));
    assert_eq!(decode_game_start(&bytes), Some(start));
}

#[test]
fn game_start_truncates_on_a_character_boundary() {
    let long_ascii = GameStart {
        name: "a".repeat(40),
        ..game()
    };
    let bytes = game_start_packet(&long_ascii);
    assert_eq!(bytes[35] as usize, GAME_NAME_MAX);
    assert_eq!(decode_game_start(&bytes).unwrap().name, "a".repeat(32));

    let wide = GameStart {
        name: "魂".repeat(11), // 33 bytes
        ..game()
    };
    let bytes = game_start_packet(&wide);
    assert_eq!(bytes[35] as usize, 30, "10 whole characters fit, not 11");
    assert_eq!(decode_game_start(&bytes).unwrap().name, "魂".repeat(10));

    let padded = GameStart {
        name: "  Contra  ".to_string(),
        ..game()
    };
    assert_eq!(
        decode_game_start(&game_start_packet(&padded)).unwrap().name,
        "Contra"
    );
}

#[test]
fn game_start_rejects_malformed_packets() {
    assert_eq!(decode_game_start(&[]), None);
    assert_eq!(decode_game_start(&[KIND_GAME_START; 35]), None);
    let mut good = game_start_packet(&game());
    good[0] = KIND_GAME_END;
    assert_eq!(decode_game_start(&good), None);
    let mut truncated = game_start_packet(&game());
    truncated.pop();
    assert_eq!(decode_game_start(&truncated), None);
    let mut trailing = game_start_packet(&game());
    trailing.push(0);
    assert_eq!(decode_game_start(&trailing), None);
}

#[test]
fn game_end_ping_pong_ready_resync_are_one_byte_kinds() {
    assert_eq!(game_end_packet(), [KIND_GAME_END]);
    assert_eq!(ping_packet(), [KIND_PING]);
    assert_eq!(pong_packet(), [KIND_PONG]);
    assert_eq!(ready_packet(), [KIND_READY]);
    assert_eq!(resync_packet(), [KIND_RESYNC]);
    assert!(is_ping(&[KIND_PING]));
    assert!(is_pong(&[KIND_PONG]));
    assert!(is_resync(&[KIND_RESYNC]));
    assert!(!is_ping(&[KIND_PONG]));
    assert!(!is_pong(&[]));
    assert!(!is_resync(&[KIND_MASK]));
    // The original guard only looks at the first byte.
    assert!(is_ping(&[KIND_PING, 0]));
}

#[test]
fn refusal_codes_round_trip_and_unknown_codes_are_refused() {
    for (reason, code) in [
        (FollowRefusal::Declined, 0u8),
        (FollowRefusal::MissingRom, 1),
        (FollowRefusal::Busy, 2),
    ] {
        let bytes = refuse_packet(reason);
        assert_eq!(bytes, [KIND_GAME_REFUSE, code]);
        assert_eq!(decode_refuse(&bytes), Some(reason));
        assert_eq!(FollowRefusal::from_code(code), Some(reason));
        assert!(!reason.text().is_empty());
    }
    assert_eq!(decode_refuse(&[KIND_GAME_REFUSE, 3]), None);
    assert_eq!(decode_refuse(&[KIND_GAME_REFUSE]), None);
    assert_eq!(decode_refuse(&[KIND_GAME_END, 0]), None);
}

#[test]
fn hello_round_trips_and_agrees_only_on_identity() {
    let hello = hello();
    let bytes = hello_packet(hello);
    assert_eq!(bytes.len(), HELLO_LEN);
    assert_eq!(bytes[0], KIND_HELLO);
    assert_eq!(bytes[1], HELLO_VERSION);
    assert_eq!(&bytes[4..36], &ROM);
    let decoded = decode_hello(&bytes).expect("hello");
    assert_eq!(decoded, hello);
    assert_eq!(decoded.device_name(), "LivingRoom");

    assert!(hello.agrees(&decoded));
    let renamed = decoded.named("OtherName");
    assert!(
        hello.agrees(&renamed),
        "device name takes no part in agrees"
    );
    let mut other = decoded;
    other.version += 1;
    assert!(!hello.agrees(&other));
    let mut other = decoded;
    other.platform += 1;
    assert!(!hello.agrees(&other));
    let mut other = decoded;
    other.core += 1;
    assert!(!hello.agrees(&other));
    let mut other = decoded;
    other.rom[0] ^= 1;
    assert!(!hello.agrees(&other));
}

#[test]
fn hello_names_cut_on_a_character_boundary_and_zero_fill() {
    let base = Hello {
        device: [0xAA; HELLO_DEVICE],
        ..hello()
    };
    let named = base.named("  魂斗罗魂斗罗  "); // 18 bytes of text
    assert_eq!(named.device_name(), "魂斗罗魂斗");
    assert_eq!(&named.device[15..], &[0]);
    let decoded = decode_hello(&hello_packet(named)).unwrap();
    assert_eq!(decoded, named);
    assert_eq!(decode_hello(&[KIND_HELLO; HELLO_LEN - 1]), None);
    let mut wrong = hello_packet(named);
    wrong[0] = KIND_STATE;
    assert_eq!(decode_hello(&wrong), None);
}

#[test]
fn link_mode_round_trips_and_carries_the_optional_game() {
    for mode in [LinkMode::Pair, LinkMode::Room] {
        let bytes = link_mode_packet(mode, 4);
        assert_eq!(bytes.len(), LINK_MODE_LEN);
        assert_eq!(bytes[1], LINK_PROTOCOL_VERSION);
        assert!(is_control(&bytes));
        assert_eq!(
            decode_link_mode(&bytes),
            Some((LINK_PROTOCOL_VERSION, mode, 4))
        );
        assert_eq!(
            decode_link_mode_game(&bytes),
            Some((LINK_PROTOCOL_VERSION, mode, 4, None))
        );
    }
    assert_eq!(link_mode_packet(LinkMode::Pair, 2)[2], 0);
    assert_eq!(link_mode_packet(LinkMode::Room, 4)[2], 1);

    let with_game = link_mode_packet_with_game(LinkMode::Room, 4, &game());
    let expected_len = LINK_MODE_LEN + game_start_packet(&game()).len();
    assert_eq!(with_game.len(), expected_len);
    assert_eq!(
        decode_link_mode(&with_game),
        None,
        "the strict decoder requires exactly LINK_MODE_LEN bytes"
    );
    assert_eq!(
        decode_link_mode_game(&with_game),
        Some((LINK_PROTOCOL_VERSION, LinkMode::Room, 4, Some(game())))
    );

    assert_eq!(decode_link_mode(&[]), None);
    assert_eq!(decode_link_mode(&[KIND_LINK_MODE, 4, 0]), None);
    assert_eq!(decode_link_mode(&[KIND_LINK_MODE, 4, 9, 4]), None);
    assert_eq!(decode_link_mode(&[KIND_LINK_JOIN, 4, 0, 4]), None);
    assert_eq!(
        decode_link_mode_game(&[KIND_LINK_MODE, 4, 1, 4]),
        Some((4, LinkMode::Room, 4, None))
    );
}

#[test]
fn link_join_round_trips_and_carries_the_optional_game() {
    assert_eq!(
        link_join_packet(true),
        [KIND_LINK_JOIN, LINK_PROTOCOL_VERSION, LINK_JOIN_FOUR_PAD]
    );
    assert_eq!(
        link_join_packet(false),
        [KIND_LINK_JOIN, LINK_PROTOCOL_VERSION, 0]
    );
    assert!(is_control(&link_join_packet(true)));
    assert_eq!(
        decode_link_join(&link_join_packet(true)),
        Some((LINK_PROTOCOL_VERSION, LINK_JOIN_FOUR_PAD))
    );
    assert_eq!(decode_link_join(&[KIND_LINK_JOIN, 1]), None);
    assert_eq!(
        decode_link_join_game(&link_join_packet(false)),
        Some((LINK_PROTOCOL_VERSION, 0, None))
    );

    let join = link_join_packet_with_game(true, &game());
    assert_eq!(
        decode_link_join(&join),
        None,
        "the strict decoder requires exactly LINK_JOIN_LEN bytes"
    );
    assert_eq!(
        decode_link_join_game(&join),
        Some((LINK_PROTOCOL_VERSION, LINK_JOIN_FOUR_PAD, Some(game())))
    );
}

#[test]
fn time_sync_round_trips_including_negative_values() {
    for (utc, offset) in [(1_700_000_000i64, 480i16), (0, 0), (-1, -300)] {
        let bytes = time_sync_packet(utc, offset);
        assert_eq!(bytes.len(), 11);
        assert_eq!(bytes[0], KIND_TIME_SYNC);
        assert!(is_control(&bytes));
        assert_eq!(decode_time_sync(&bytes), Some((utc, offset)));
    }
    assert_eq!(decode_time_sync(&[KIND_TIME_SYNC; 10]), None);
    assert_eq!(decode_time_sync(&[KIND_PONG; 11]), None);
}

#[test]
fn signature_round_trips() {
    let bytes = sig_packet(7, 0x1122_3344_5566_7788);
    assert_eq!(bytes.len(), SIG_LEN);
    assert!(is_sig(&bytes));
    assert_eq!(decode_sig(&bytes), Some((7, 0x1122_3344_5566_7788)));
    assert_eq!(decode_sig(&bytes[..SIG_LEN - 1]), None);
    let mut wrong = bytes;
    wrong[0] = KIND_PONG;
    assert_eq!(decode_sig(&wrong), None);
}

#[test]
fn state_packets_carry_index_and_the_final_checksum() {
    let state: Vec<u8> = (0..(STATE_CHUNK + 32) as u32)
        .map(|i| (i % 251) as u8)
        .collect();
    let packets = state_packets(&state);
    assert_eq!(packets.len(), 2);
    assert_eq!(packets[0][0], KIND_STATE);
    assert_eq!(packets[0][1], 0);
    assert_eq!(packets[0].len(), 2 + STATE_CHUNK);
    assert_eq!(&packets[0][2..], &state[..STATE_CHUNK]);
    assert_eq!(packets[1][0], KIND_STATE_END);
    assert_eq!(packets[1][1], 1);
    assert_eq!(packets[1].len(), 2 + 32 + 4);
    let checksum_at = packets[1].len() - 4;
    assert_eq!(
        u32::from_le_bytes(packets[1][checksum_at..].try_into().unwrap()),
        state_checksum(&state)
    );
    // Reassembling the payloads gives the state back.
    let mut rebuilt = Vec::new();
    for (index, packet) in packets.iter().enumerate() {
        let data = if index + 1 == packets.len() {
            &packet[2..packet.len() - 4]
        } else {
            &packet[2..]
        };
        rebuilt.extend_from_slice(data);
    }
    assert_eq!(rebuilt, state);
    assert!(packets.iter().all(|p| is_state_frame(p)));
}

#[test]
fn an_empty_state_is_one_end_chunk_with_the_empty_checksum() {
    let packets = state_packets(b"");
    assert_eq!(packets.len(), 1);
    assert_eq!(packets[0][0], KIND_STATE_END);
    assert_eq!(packets[0][1], 0);
    assert_eq!(packets[0].len(), 6);
    assert_eq!(state_checksum(b""), 0x811c_9dc5);
    assert_eq!(
        u32::from_le_bytes(packets[0][2..6].try_into().unwrap()),
        0x811c_9dc5
    );
    // Standard FNV-1a 32-bit vectors (cross-language check).
    assert_eq!(state_checksum(b"a"), 0xe40c_292c);
    assert_eq!(state_checksum(b"foobar"), 0xbf9c_f968);
}

#[test]
fn single_payload_carries_state_and_optional_battery_save() {
    let bytes = single_payload(b"STATE", Some(b"SAV"));
    assert_eq!(&bytes[..4], &5u32.to_le_bytes());
    assert_eq!(&bytes[4..9], b"STATE");
    assert_eq!(&bytes[9..13], &3u32.to_le_bytes());
    assert_eq!(&bytes[13..], b"SAV");
    assert_eq!(
        decode_single_payload(&bytes),
        Some((b"STATE".to_vec(), Some(b"SAV".to_vec())))
    );

    let no_sav = single_payload(b"STATE", None);
    assert_eq!(
        decode_single_payload(&no_sav),
        Some((b"STATE".to_vec(), None))
    );
    let empty_sav = single_payload(b"STATE", Some(b""));
    assert_eq!(
        decode_single_payload(&empty_sav),
        Some((b"STATE".to_vec(), None))
    );

    assert_eq!(decode_single_payload(&[]), None);
    assert_eq!(decode_single_payload(&bytes[..bytes.len() - 1]), None);
    let mut trailing = bytes.clone();
    trailing.push(0);
    assert_eq!(decode_single_payload(&trailing), None);
}

// ---------------------------------------------------------------------------
// L1 packets (rooms / roster)
// ---------------------------------------------------------------------------

#[test]
fn seat_and_room_control_packets_round_trip() {
    let seat = seat_packet(1, 4);
    assert_eq!(seat, [KIND_SEAT, 1, 4]);
    assert!(is_control(&seat));
    assert_eq!(decode_seat(&seat), Some((1, 4)));
    assert_eq!(decode_seat(&[KIND_SEAT, 1]), None);
    assert_eq!(decode_seat(&[KIND_SEAT, 1, 4, 0]), None);
    assert_eq!(decode_seat(&[KIND_PADS, 1, 4]), None);

    let lost = seat_lost_packet(2);
    assert_eq!(lost, [KIND_SEAT_LOST, 2]);
    assert!(is_control(&lost));
    assert_eq!(decode_seat_lost(&lost), Some(2));
    assert_eq!(decode_seat_lost(&lost[..1]), None);

    let ready = room_ready_packet(true);
    assert_eq!(ready, [KIND_ROOM_READY, 1]);
    assert!(is_control(&ready));
    assert_eq!(decode_room_ready(&ready), Some(true));
    assert_eq!(decode_room_ready(&room_ready_packet(false)), Some(false));
    assert_eq!(decode_room_ready(&[KIND_ROOM_READY, 0, 0]), None);

    assert_eq!(room_start_packet(), [KIND_ROOM_START]);
    assert!(is_room_start(&[KIND_ROOM_START]));
    assert!(is_control(&room_start_packet()));
    assert_eq!(room_end_packet(), [KIND_ROOM_END]);
    assert!(is_room_end(&[KIND_ROOM_END]));
    assert!(!is_room_end(&[KIND_ROOM_START]));

    assert_eq!(room_leave_packet(), [KIND_ROOM_LEAVE]);
    assert!(is_room_leave(&[KIND_ROOM_LEAVE]));
    assert!(
        !is_room_leave(&[KIND_ROOM_LEAVE, 0]),
        "leave is exactly one byte"
    );
    assert!(is_control(&room_leave_packet()));

    assert_eq!(room_pending_packet(), [KIND_ROOM_PENDING]);
    assert!(is_room_pending(&[KIND_ROOM_PENDING]));
    assert!(!is_room_pending(&[KIND_ROOM_PENDING, 0]));
    assert!(is_control(&room_pending_packet()));
}

#[test]
fn room_frame_and_reject_round_trip() {
    let frame = room_frame_packet(123_456_789);
    assert_eq!(frame.len(), ROOM_FRAME_LEN);
    assert_eq!(frame[0], KIND_ROOM_FRAME);
    assert!(is_control(&frame));
    assert_eq!(decode_room_frame(&frame), Some(123_456_789));
    assert_eq!(
        decode_room_frame(&room_frame_packet(u64::MAX)),
        Some(u64::MAX)
    );
    assert_eq!(decode_room_frame(&frame[..8]), None);

    for reason in [
        ROOM_REJECT_DENIED,
        ROOM_REJECT_TIMEOUT,
        ROOM_REJECT_FULL,
        ROOM_REJECT_BUSY,
        ROOM_REJECT_CLOSED,
        99,
    ] {
        let bytes = room_reject_packet(reason);
        assert_eq!(bytes, [KIND_ROOM_REJECT, reason]);
        assert!(is_control(&bytes));
        assert_eq!(decode_room_reject(&bytes), Some(reason));
    }
    assert_eq!(decode_room_reject(&[KIND_ROOM_REJECT]), None);
    assert_eq!(decode_room_reject(&[KIND_ROOM_PENDING, 0]), None);
}

#[test]
fn room_preview_round_trips_with_opaque_state() {
    let bytes = room_preview_packet(&[0xde, 0xad, 0xbe, 0xef]);
    assert_eq!(bytes, [KIND_ROOM_PREVIEW, 0xde, 0xad, 0xbe, 0xef]);
    assert!(is_control(&bytes));
    assert_eq!(
        decode_room_preview(&bytes),
        Some(&[0xde, 0xad, 0xbe, 0xef][..])
    );
    let empty = room_preview_packet(&[]);
    assert_eq!(decode_room_preview(&empty), Some(&[][..]));
    assert_eq!(decode_room_preview(&[]), None);
    assert_eq!(decode_room_preview(&[KIND_PING]), None);
}

#[test]
fn roster_round_trips_and_caps_at_four_seats() {
    let entries = vec![
        RoomRosterEntry {
            seat: 1,
            ready: true,
            name: "Alice".into(),
            game: "Contra".into(),
        },
        RoomRosterEntry {
            seat: 2,
            ready: false,
            name: "Bob".into(),
            game: "Mario".into(),
        },
    ];
    let bytes = roster_packet(&entries);
    assert!(is_roster(&bytes));
    assert!(is_control(&bytes));
    assert_eq!(decode_roster(&bytes), Some(entries));

    let five: Vec<RoomRosterEntry> = (1..=5)
        .map(|seat| RoomRosterEntry {
            seat,
            ready: seat % 2 == 0,
            name: format!("P{seat}"),
            game: "G".into(),
        })
        .collect();
    let capped = decode_roster(&roster_packet(&five)).unwrap();
    assert_eq!(capped.len(), 4);
    assert!(capped.iter().all(|entry| entry.seat <= 4));

    let long = RoomRosterEntry {
        seat: 1,
        ready: true,
        name: "n".repeat(40),
        game: "g".repeat(40),
    };
    let decoded = decode_roster(&roster_packet(&[long])).unwrap();
    assert_eq!(decoded[0].name.len(), ROSTER_NAME_MAX);
    assert_eq!(decoded[0].game.len(), GAME_NAME_MAX);

    assert_eq!(decode_roster(&[]), None);
    assert_eq!(decode_roster(&bytes[..bytes.len() - 1]), None);
    let mut trailing = bytes.clone();
    trailing.push(0);
    assert_eq!(decode_roster(&trailing), None);
    let mut bad_utf8 = vec![KIND_ROSTER, 1, 1, 0, 1, 0xff, 0];
    assert_eq!(decode_roster(&bad_utf8), None);
    bad_utf8[5] = 0x41;
    assert_eq!(decode_roster(&bad_utf8).unwrap()[0].name, "A");
}

#[test]
fn name_packet_round_trips_and_rejects_bad_lengths() {
    let bytes = name_packet("Kov2");
    assert_eq!(bytes, [KIND_NAME, 4, b'K', b'o', b'v', b'2']);
    assert!(is_name(&bytes));
    assert!(is_control(&bytes));
    assert_eq!(decode_name(&bytes), Some("Kov2".to_string()));

    let long = name_packet(&"n".repeat(40));
    assert_eq!(long[1] as usize, NAME_MAX);
    assert_eq!(decode_name(&long).unwrap().len(), NAME_MAX);

    assert_eq!(decode_name(&[]), None);
    assert_eq!(decode_name(&[KIND_NAME]), None);
    assert_eq!(decode_name(&[KIND_NAME, 1]), None);
    let mut trailing = bytes.clone();
    trailing.push(0);
    assert_eq!(decode_name(&trailing), None);
    let oversized: Vec<u8> = [&[KIND_NAME, 17u8][..], &[b'a'; 17][..]].concat();
    assert_eq!(decode_name(&oversized), None);
    assert_eq!(decode_name(&[KIND_NAME, 1, 0xff]), None);
    assert_eq!(decode_name(&[KIND_PING, 0]), None);
}

// ---------------------------------------------------------------------------
// Classification + robustness
// ---------------------------------------------------------------------------

#[test]
fn control_and_state_classification_matches_the_frozen_lists() {
    let control = [
        KIND_GAME_START,
        KIND_GAME_END,
        KIND_GAME_REFUSE,
        KIND_PING,
        KIND_PONG,
        KIND_TIME_SYNC,
        KIND_SEAT,
        KIND_SEAT_LOST,
        KIND_ROOM_END,
        KIND_ROSTER,
        KIND_NAME,
        KIND_ROOM_READY,
        KIND_ROOM_START,
        KIND_ROOM_PREVIEW,
        KIND_LINK_MODE,
        KIND_LINK_JOIN,
        KIND_ROOM_LEAVE,
        KIND_ROOM_FRAME,
        KIND_ROOM_REJECT,
        KIND_ROOM_PENDING,
    ];
    for (kind, _) in PACKET_KINDS {
        let expected = control.contains(kind);
        assert_eq!(is_control(&[*kind]), expected, "is_control(0x{kind:02x})");
        assert!(!is_control(&[]));
    }
    for (kind, expected) in [
        (KIND_MASK, false),
        (KIND_STATE, true),
        (KIND_STATE_END, true),
        (KIND_HELLO, false),
        (KIND_READY, false),
        (KIND_RESYNC, false),
        (KIND_PADS, false),
        (KIND_SIG, false),
        (KIND_PING, false),
    ] {
        assert_eq!(
            is_state_frame(&[kind]),
            expected,
            "is_state_frame(0x{kind:02x})"
        );
    }
    assert!(!is_state_frame(&[]));
}

#[test]
fn decoders_never_panic_on_hostile_bytes() {
    let mut corpus: Vec<Vec<u8>> = vec![
        vec![],
        vec![0x00],
        vec![0xff],
        vec![0u8; 2],
        vec![0u8; 3],
        vec![0xffu8; 64],
        vec![0u8; 300],
    ];
    for (kind, _) in PACKET_KINDS {
        let kind = *kind;
        corpus.push(vec![kind]);
        corpus.push(vec![kind, 0]);
        corpus.push(vec![kind, 0xff, 0xff, 0xff]);
        corpus.push(vec![kind; 80]);
    }
    let state_packet = state_packets(&[7u8; 100]).remove(0);
    for sample in [
        encode(1, 2).to_vec(),
        pads_packet(1, [1, 2, 3, 4]).to_vec(),
        game_start_packet(&game()),
        hello_packet(hello()).to_vec(),
        link_mode_packet_with_game(LinkMode::Room, 4, &game()),
        link_join_packet_with_game(true, &game()),
        roster_packet(&[RoomRosterEntry::default()]),
        time_sync_packet(1, 2).to_vec(),
        sig_packet(1, 2).to_vec(),
        state_packet,
        single_payload(b"abc", Some(b"def")),
        room_reject_packet(ROOM_REJECT_FULL).to_vec(),
    ] {
        for cut in 0..sample.len() {
            corpus.push(sample[..cut].to_vec());
        }
        corpus.push(sample);
    }

    for buf in &corpus {
        let _ = decode(buf);
        let _ = decode_pads(buf);
        let _ = decode_game_start(buf);
        let _ = decode_refuse(buf);
        let _ = decode_hello(buf);
        let _ = decode_link_mode(buf);
        let _ = decode_link_mode_game(buf);
        let _ = decode_link_join(buf);
        let _ = decode_link_join_game(buf);
        let _ = decode_name(buf);
        let _ = decode_roster(buf);
        let _ = decode_room_frame(buf);
        let _ = decode_room_ready(buf);
        let _ = decode_room_preview(buf);
        let _ = decode_room_reject(buf);
        let _ = decode_seat(buf);
        let _ = decode_seat_lost(buf);
        let _ = decode_sig(buf);
        let _ = decode_single_payload(buf);
        let _ = decode_time_sync(buf);
        let _ = is_control(buf);
        let _ = is_state_frame(buf);
        let _ = is_ping(buf);
        let _ = is_pong(buf);
        let _ = is_resync(buf);
        let _ = is_roster(buf);
        let _ = is_name(buf);
        let _ = is_pads(buf);
        let _ = is_sig(buf);
        let _ = is_room_end(buf);
        let _ = is_room_leave(buf);
        let _ = is_room_pending(buf);
        let _ = is_room_start(buf);
    }
}
