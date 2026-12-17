# linkplay

LinkPlay — the console link-session protocol and runtime extracted from linkSlot.
No UI, no frontend crate dependencies (only `serde` + `toml`, and `libc` on Linux for socket keepalive / `syncfs`).

**LinkPlay Protocol V1 = wire revision 4 (`LINK_PROTOCOL_VERSION`) + HELLO revision 2 (`HELLO_VERSION`).**

## Modules

| Module | What it owns | Moved from |
|---|---|---|
| `proto::v1` | Frozen packet kinds/sizes/versions/timing constants, `PLATFORM_IDS`/`CORE_IDS`/`PACKET_KINDS` tables, every V1 encode/decode, golden vectors (`tests/vectors/v1.json`) | `slot/src/cable.rs` codec (P0) |
| `transport::channel` | `Channel` contract (frontend re-exports it as `slot_retro::LinkChannel`), `NETPACKET_RELIABLE` | `slot-retro/src/link.rs` (P1) |
| `transport::tcp` | `TcpLink`, `RoomListener`, `Cancel`, `HOST_BOUND`, `ROOM_JOINERS` | `slot/src/link_net.rs` (P1) |
| `transport::discovery` | Same-LAN UDP `discover` / `advertise` / `HostAdvert` | `slot/src/link_wifi.rs` (P1) |
| `transport::hotspot` | Radio helper (`LinkRole`, `RadioJob(s)`, `up/down`, `set_hotspot_freq`); behind the `device` feature | `slot/src/link_radio.rs` (P1) |
| `transport::loopback` | In-memory `LoopbackLink` channel | `slot-retro/src/link.rs` (P4 slice) |
| `diag` | Host-installed log sink + debug-trace-path hook | new (P1) |
| `input` | `ButtonMask` (frontend re-exports as `slot_retro::ButtonMask`) + mask-typed codec helpers | `slot-retro/src/core.rs` (P2) |
| `sync::lockstep` | `Cable`/`Pairing` lockstep state machine + unit tests | `slot/src/cable.rs` (P2) |
| `sync::state` | GBA paired-state (`SLK1`) helpers | `slot/src/link_state.rs` (P2) |
| `sync::trust` | Cross-version trust policy/verdict store; **app version is host-injected** via `set_app_version` | `slot/src/link_trust.rs` (P3) |
| `room` | Four-pad `RoomHost`/`RoomClient`; talks to a core through the minimal `FrameCore` trait | `slot/src/room.rs` (P2) |
| `session::starter` | Background link/room starters (`LinkStarter`, `RoomStarter`, progress/step/fail types, `link_port`) | `slot/src/link_start.rs` (P4 slice 1) |
| `engine` | Host boundary vocabulary: `Host` trait, `Engine` trait, `Step`/`FrameInput`/`Event`/`Status`/`LeaveReason`/`HostError`/`LinkPlayError` (design §5/§8) | new (P3/P4 foundation) |
| `lockstep` | `LockstepEngine` — V1 pair engine implementing `Engine` over a `Channel` + `Cable`: HELLO identity gate, state+SRAM hand-over in chunks with periodic resend until READY, mask exchange with `DELAY` input delay, PING/PONG, GAME_END farewell via `leave()`, session-frame passthrough (`take_session_frames`/`send_control`), optional silence timeout (`set_silence_timeout` -> `Ended(Lost)`), stall handling (repeat masks in the delay window; at `RESYNC_AFTER` the host sends `RESYNC`, both ends re-arm from the host's fresh state at frame 0 via `Event::Resynced`/`Step::Paused(Resync)`); one host + one joiner (rooms not covered yet) | new (P4 slice 2) |
| `types` | `LinkKind` (Cable/Wireless), `armgba_port`, `link_kind()` | `slot/src/link_kind.rs` (P4 slice 1) |

The frontend keeps its historical module paths as thin re-export shims (`slot::cable`, `slot::link_net`,
`slot::link_trust`, `slot::room`, `slot::link_start`, …) so the app and its integration tests are unchanged.

## Host hooks (install once at startup)

- `diag::install(sink)` / `diag::install_trace(hook)` — route transport diagnostics into the card log.
  `slot::diag::install_linkplay_logging()` does this in `main`.
- `sync::trust::set_app_version(version)` — the running frontend's version, recorded in trust entries and
  compared by `LinkTrust::verdict()`. Falls back to this crate's version only when the host never installs.

## Feature flags

- `device` — enables the real hotspot/radio driver in `transport::hotspot` and the hotspot host address in
  `session::starter`. Off for host builds and tests. `slot`'s `device` feature enables `linkplay/device`.

## Tests

```
cargo test -p linkplay                 # unit + conformance + vectors + stability/loopback/room_stability
cargo test -p linkplay --features device
cargo test -p slot --lib               # frontend unit tests
cargo test -p slot --test link_session # etc.
```

- `tests/conformance.rs` — frozen tables, per-packet round trips, malformed inputs, no-panic decoders.
- `tests/vectors.rs` + `tests/vectors/v1.json` — 33 golden vectors (regenerate with
  `cargo run -q -p linkplay --example v1_vectors > file`, then normalize newlines to LF).
- `tests/stability.rs` — deterministic LCG fuzz at every decoder and at the lockstep entry.
- `tests/loopback.rs` — corrupt state-chunk resend, 600-frame two-end hash equality over a jittery,
  duplicating wire for both `PairedGba` and `SingleMachine`.
- `tests/room_stability.rs` — random frames through `RoomHost`/`RoomClient`; huge state flood at an
  unprimed joiner must never run frames.

## Migration status (see `doc/linkplay-design.md` for the full plan)

- P0 protocol V1, P1 transport, P2 room/lockstep/input/SLK1, P3 trust — done.
- P4 — `emulator worker` runtimes are wired to LinkPlay engines: the pair/cable runtime uses `lockplay::lockstep::LockstepEngine` (commit fb0faf6, with `set_auto_rearm(false)`, `WorkerHost`, `HelloWatchWire`, `take_wire`, progress-aware state resend 181f06c) and the four-pad room runtime uses `linkplay::room_engine::RoomEngine` (commit 9f075ec) inside `crates/slot/src/emu.rs`. Tests: `crates/linkplay/tests/room_engine.rs`, `crates/slot/tests/emu_engine_pair.rs`, plus all existing emu/room/link integration suites.
  **Remaining:** `crates/slot/src/session.rs` still holds the session-layer glue (~25 link methods and ~60 link fields: handshake/dial decisions, trust/cross-version dialogs, keepalive/timeouts, follow/reload, roster assembly). The `Session` facade with `LinkControl` (events/commands) and `FrameGate` has not been extracted from `slot` yet; known behaviour note: the engine answers PING internally (PONG still surfaces as a session frame).

- P5 — deterministic fuzz + in-memory 600-frame loopback done; session-level fault injection depends on P4,
  and the two/four handheld device matrix needs real hardware.
- P6 `linkplay-bridge` — started as a separate crate (`crates/linkplay-bridge`): JSON-lines bridge over `LockstepEngine` for a V1 pair (host+joiner over TCP), with a stdio binary and in-memory duplex tests; room mode is not bridged yet.
- P7 `RetroArchEngine` — explicitly abandoned for now. RetroArch netplay (UDP lobby/relay/rollback) has no protocol specification in this repository and cannot be validated offline here; the `Engine` boundary stays open so a future backend can be added without touching the host vocabulary.
- P8 separate repository — not started (needs P4/P5 complete and a trigger condition).
