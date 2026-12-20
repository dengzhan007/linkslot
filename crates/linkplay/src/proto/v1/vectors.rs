//! Golden wire vectors for LinkPlay Protocol V1.
//!
//! These bytes are the cross-language conformance fixture: any implementation
//! (Rust, C, Go, JavaScript…) that produces the same bytes for the same inputs
//! and decodes them back to the same values speaks V1. The checked-in copy is
//! `crates/linkplay/tests/vectors/v1.json`; regenerate it after an intentional
//! fixture change (which is a protocol event) with:
//!
//! ```text
//! cargo run -p linkplay --example v1_vectors > crates/linkplay/tests/vectors/v1.json
//! ```

use std::fmt::Write as _;

use super::*;

fn push(vectors: &mut Vec<(&'static str, Vec<u8>)>, name: &'static str, bytes: Vec<u8>) {
    vectors.push((name, bytes));
}

/// Fixed inputs → encoded packets, in a stable order.
pub fn v1_vectors() -> Vec<(&'static str, Vec<u8>)> {
    let rom: [u8; 32] = std::array::from_fn(|i| i as u8);
    let game = GameStart {
        platform: 3,
        core: 2,
        rom,
        name: "Contra".to_string(),
    };
    let hello = Hello {
        version: HELLO_VERSION,
        platform: 3,
        core: 2,
        rom,
        device: [0; HELLO_DEVICE],
    }
    .named("LivingRoom");

    let mut v = Vec::new();

    // L0: lockstep + handshake.
    push(
        &mut v,
        "mask_frame",
        encode(0x0102_0304_0506_0708, 0x0abc).to_vec(),
    );
    push(&mut v, "ready", ready_packet().to_vec());
    push(&mut v, "resync", resync_packet().to_vec());
    push(&mut v, "hello", hello_packet(hello).to_vec());
    push(
        &mut v,
        "state_small",
        state_packets(b"hello state").remove(0),
    );
    push(&mut v, "state_empty", state_packets(b"").remove(0));
    push(&mut v, "sig", sig_packet(7, 0x1122_3344_5566_7788).to_vec());
    push(&mut v, "game_start", game_start_packet(&game));
    let utf8_game = GameStart {
        platform: 3,
        core: 2,
        rom,
        name: "魂斗罗".to_string(),
    };
    push(&mut v, "game_start_utf8", game_start_packet(&utf8_game));
    push(&mut v, "game_end", game_end_packet().to_vec());
    for (name, reason) in [
        ("game_refuse_declined", FollowRefusal::Declined),
        ("game_refuse_missing_rom", FollowRefusal::MissingRom),
        ("game_refuse_busy", FollowRefusal::Busy),
    ] {
        push(&mut v, name, refuse_packet(reason).to_vec());
    }
    push(&mut v, "ping", ping_packet().to_vec());
    push(&mut v, "pong", pong_packet().to_vec());
    push(
        &mut v,
        "time_sync",
        time_sync_packet(1_700_000_000, 480).to_vec(),
    );
    push(
        &mut v,
        "link_mode_pair",
        link_mode_packet(LinkMode::Pair, 2).to_vec(),
    );
    push(
        &mut v,
        "link_mode_room_with_game",
        link_mode_packet_with_game(LinkMode::Room, 4, &game),
    );
    push(&mut v, "link_join_pair", link_join_packet(false).to_vec());
    push(
        &mut v,
        "link_join_four_pad_with_game",
        link_join_packet_with_game(true, &game),
    );

    // L1: room / multi-seat.
    push(
        &mut v,
        "pads",
        pads_packet(42, [0x0001, 0x0002, 0x0004, 0x0008]).to_vec(),
    );
    push(&mut v, "seat", seat_packet(1, 4).to_vec());
    push(&mut v, "seat_lost", seat_lost_packet(2).to_vec());
    let roster = [
        RoomRosterEntry {
            seat: 1,
            ready: true,
            name: "Alice".to_string(),
            game: "Contra".to_string(),
        },
        RoomRosterEntry {
            seat: 2,
            ready: false,
            name: "Bob".to_string(),
            game: "Mario".to_string(),
        },
    ];
    push(&mut v, "roster", roster_packet(&roster));
    push(&mut v, "name", name_packet("Kov2"));
    push(&mut v, "room_ready_true", room_ready_packet(true).to_vec());
    push(&mut v, "room_start", room_start_packet().to_vec());
    push(
        &mut v,
        "room_preview",
        room_preview_packet(&[0xde, 0xad, 0xbe, 0xef]),
    );
    push(&mut v, "room_end", room_end_packet().to_vec());
    push(&mut v, "room_leave", room_leave_packet().to_vec());
    push(
        &mut v,
        "room_frame",
        room_frame_packet(123_456_789).to_vec(),
    );
    push(
        &mut v,
        "room_reject_full",
        room_reject_packet(ROOM_REJECT_FULL).to_vec(),
    );
    push(&mut v, "room_pending", room_pending_packet().to_vec());

    v
}

/// The golden fixture as JSON: `[{"name":"…","hex":"…"}, …]`.
///
/// Kept in the library (not only in tests) so the generator example and the
/// fixture test cannot drift apart and so another implementation can dump the
/// same list without depending on serde.
pub fn v1_vectors_json() -> String {
    let mut out = String::from("[\n");
    let vectors = v1_vectors();
    for (index, (name, bytes)) in vectors.iter().enumerate() {
        out.push_str("  {\"name\":\"");
        out.push_str(name);
        out.push_str("\",\"hex\":\"");
        for byte in bytes {
            let _ = write!(out, "{byte:02x}");
        }
        out.push_str("\"}");
        if index + 1 < vectors.len() {
            out.push(',');
        }
        out.push('\n');
    }
    out.push_str("]\n");
    out
}
