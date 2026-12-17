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
| `transport::replay` | `ReplayLink` — wraps a live wire with frames to deliver first (pre-attach cable frames / room replay); re-exported as `transport::ReplayLink` | `slot/src/session.rs` (P4) |
| `transport::hello_watch` | `HelloWatch` (shared HELLO observation for a single-machine pair: local identity, peer identity, mismatch flag; `observe_frame`/`observe_peer`/`wrap`/`clear_mismatch`) + `HelloWatchWire` (channel wrapper that records peer HELLO before the engine reads it); re-exported as `transport::{HelloWatch, HelloWatchWire}` | `slot/src/emu.rs` (P4) |
| `diag` | Host-installed log sink + debug-trace-path hook | new (P1) |
| `input` | `ButtonMask` (frontend re-exports as `slot_retro::ButtonMask`) + mask-typed codec helpers | `slot-retro/src/core.rs` (P2) |
| `sync::lockstep` | `Cable`/`Pairing` lockstep state machine + unit tests | `slot/src/cable.rs` (P2) |
| `sync::state` | GBA paired-state (`SLK1`) helpers | `slot/src/link_state.rs` (P2) |
| `sync::trust` | Cross-version trust policy/verdict store; **app version is host-injected** via `set_app_version` | `slot/src/link_trust.rs` (P3) |
| `room` | Four-pad `RoomHost`/`RoomClient`; talks to a core through the minimal `FrameCore` trait | `slot/src/room.rs` (P2) |
| `session::starter` | Background link/room starters (`LinkStarter`, `RoomStarter`, progress/step/fail types, `link_port`) | `slot/src/link_start.rs` (P4 slice 1) |
| `engine` | Host boundary vocabulary: `Host` trait, `Engine` trait, `Step`/`FrameInput`/`Event`/`Status`/`LeaveReason`/`HostError`/`LinkPlayError` (design §5/§8) | new (P3/P4 foundation) |
| `room_engine` | `RoomEngine` — four-pad room implementing `Engine` over `RoomHost`/`RoomClient`; host/client handshake, seat loss, late `add_seat`, roster/name passthrough | new (P4 slice 3) |
| `session::control` | Session-window control frame classification (`ControlFrame`: GameStart/Ping/Pong/Refused/TimeSync/PeerEnded) + `pong_reply` | `slot/src/session.rs` (P4) |
| `session::timing` | Pair/room wait policy: `pair_arm_expired`, `PAIR_ARM_CAP`, HELLO/room waits (`hello_wait`/`room_arm_wait`), `LINK_MODE_WAIT`, `RESTART_NOTE`, `ArmClock` (progress-reset stall clock), `hello_overdue` | `slot/src/session.rs` (P4) |
| `session::keepalive` / `LinkControl` | Keepalive state machine (`Idle`/`Wait`/`Ping`/`Quiet`; 1 s PING, 5 s silence) and `LinkControl` bundling it with control-frame classification (`on_frame`/`heard`/`keepalive`/`ping_sent`/`quiet_for`) | `slot/src/session.rs` (P4) |
| `session::handshake` | `scan_link_mode`/`scan_link_join` (buffer pre-announcement frames, budget 8, version/mode/capacity/peer game), the pending-socket holders `PendingMode`/`PendingSeat`/`PendingJoin` (wire + early frames + since) and pure decisions `decide_mode`→`ModeDecision`, `decide_join`→`JoinDecision` | `slot/src/session.rs` (P4) |
| `session::pairing` / `session::announce` | `single_machine_pairing`/`cable_pairing` builders; `Announcer` throttle sending `GAME_START` once per `(rom, core)` | `slot/src/session.rs` (P4) |
| `session::cross` | Cross-version candidate rule, trust `decide_cross`→`CrossDecision`, `CrossEvidence`/`CrossResult` (first-data latency, bytes/secs, Data/Network/NoData outcome) | `slot/src/session.rs` (P4) |
| `session::reload` | Link-session core-reload wait: `ReloadProbe { Loading, Ready, Failed }`, `ReloadStep { Idle, Loading, Done, Failed }`, `Session::begin_reload` / `poll_reload(probe)` (Done/Failed clear the wait; a retry begins a new one) | `slot/src/session.rs` (P4) |
| `session::role` | Pure local link-shape decisions: `four_pad_room(platform_is_fc, arcade_room)`, `cable_link(single_machine_link, arcade_link, core_is_mgba)`, `link_pairing(single_machine_link, arcade_link, platform, core, rom, device) -> Pairing` (PairedGba unless cable link) | `slot/src/session.rs` (P4) |
| `session::roster` / `session::follow` | Room broadcast throttles `RoomBroadcasts` (NAME/ROSTER), `peer_roster_entry`; follow gate `follow_gate`, `register_core_mismatch` (same cart other core) | `slot/src/session.rs` (P4) |
| `session::clock` / `session::grace` / `session::pause` | `ClockShare` (host TIME_SYNC once per socket); `OldPeerGrace` (silent old peer gets 1.5 s grace); `core_speed`/`PauseReason`/`CoreSpeed` linked-core pacing priority | `slot/src/session.rs` (P4) |
| `session::room_wire` / `session::room_buffer` | `RoomWireFrame`/`classify_room_frame`, `SeatEvent`/`scan_seat`, `room_start_gate`/`partition_room_wires`, `joiner_start_seat`; `RoomReplayBuffer` (per-seat pre-attach cable frames, 1024 cap) | `slot/src/session.rs` (P4) |
| `session::frame_gate` / `session::watchdog` | `FrameGate` (holds handshake-produced frame for the next slot; drops on cable epoch change/end); `PairWatchdog` (unarmed-pair progress watchdog) and `RoomWaitWatchdog` (30 s room wait timeout) | `slot/src/emu.rs` (P4) |
| `session::sig` | `SigHistory` (newest `SIG_HISTORY`=8 state signatures, `record`/`conflict`); `EngineFrame` + `classify_engine_frame` for engine session frames while attached (Resync / Sig{at, peer} / Control / Other) | `slot/src/emu.rs` (P4) |
| `session::preview` / `session::Session` | `PreviewSeats` (host preview still picture sent once per seat); `Session` — the LinkPlay-owned session-window state bundle holding `LinkControl`, `Announcer`, `OldPeerGrace`, `ClockShare`, `RoomBroadcasts`, `RoomReplayBuffer`, `PreviewSeats`, `ArmClock` plus the peer/cross/follow bookkeeping (`peer_game`, `core_noted`, `refused_rom`, `following`, `ended_rom`/`ended_at`, `cross_refused`/`cross_noted`, `cross: Option<CrossAttempt>`) room-assembly bookkeeping `room: RoomBook` (`announced`, `ready_sent`, `remote_start`, `join_frame`, `join_pending`, `join_at`, `status_at`, `seen_name`/`seen_ready` with `note_name`/`note_ready`/`reset_seen`), the pending handshake sockets `pending_mode: Option<PendingMode>`, `pending_joins: Vec<PendingJoin>`, `pending_seat: Option<PendingSeat>`, the runtime/timing/hint flags (`link_attached`, `room_attached`, `link_handshake`, `attached_at`, `solo_noted`, `waiting_noted`, `speed_note`), the channel wires / pre-attach frames (`link_wire: Option<Box<dyn Channel>>`, `room_wires: Vec<(u8, Box<dyn Channel>)>`, `pending_wire: Vec<Vec<u8>>`), the host preview request receiver (`room_preview_rx: Option<Receiver<Vec<u8>>>`) and the link-driven core `reloading` flag; constructed with `Session::new(now)`; `Session` also performs the session-window wire operations itself (`session::wire_ops`: `announce_game`, `share_clock`, `refuse_follow`, `tick_keepalive`, `drain_link_wire`/`classify_inbound`→`SessionInbound`, `drop_closed_wire`, `spool_cable_frame`/`take_pending_wire`/`take_replay_wire`, `queue_pending_join(seat, client_id, transport, now)`, `queue_pending_seat(transport, first, now)` (hold freshly accepted transports while waiting for LINK_JOIN / SEAT), `begin_cross_attempt(own, peer, now)` (records CrossAttempt + evidence clock, returns PairId), `release_detach_wire(released)->DetachWire` (`Kept`/`RoomOwns`/`Lost`: keep the worker-returned socket, ignore `None` while a room runtime owns it, or clear a lost session wire), `close_inactive_session` (GAME_END on the wire, then reset the window when the app ended the session), `note_solo_game(stem)` (solo-only cart hint once per cart), `accept_follow` / `refuse_follow_peer` (follow answer bookkeeping), `has_open_cross(own, platform_is_gba, core_is_gpsp, kind)` (peer cart forms a currently open cross-version flow), `peer_announced_game(start, own)->agrees` (clears per-cart refusals/notes for a different cart, records peer_game), `send_pong` (answer PING on the pair wire), `cross_flow_open(own, peer, platform_is_gba, core_is_gpsp, kind)` (not refused + a valid cross-version candidate) and `note_cross_blocked(peer_rom)` (blocked-silently diagnostic noted once per cart), `observe_cross_data(now, rx, tx)->Option<first_data_ms>` (feed emulator counters to the active attempt, first positive traffic timed once), `finish_cross_attempt(now, counters)->Option<FinishedCross>` (takes the active attempt, finishes its evidence clock from newest or last-observed counters, yields pair/names/CrossResult for the trust store) and `decline_cross(peer_rom)` (remembers refused cart for follow + cross-version), `begin_joiner_handshake(client_id, transport, four_pad_capable, game, now)` (send LINK_JOIN with optional game tail, hold wire in pending_mode), `install_pair_wire(first, transport, now)` (wrap pre-mode frames in ReplayLink, install `link_wire`, reset per-socket state incl. grace/keepalive/clock/follow/ended/refused), `push_room_wire_replay(seat, first, transport)` (verified join/SEAT wire with early frames replayed), `spool_room_frame`/`take_room_replay_wire`, `greet_late_room_joiner` (GAME_START + ROOM_START + NAME on the late joiner's wire), `wants_room_preview`/`set_preview_request`/`poll_preview_state`/`send_room_preview` (host preview state request lifecycle + per-seat packet send), `room_runtime_started` (room attached, no 2P handshake pause), `poll_old_peer_grace` (grace poll using session attach/wire state), `peer_hello_overdue` (HELLO timeout retry using `attached_at`), `cancel_handshake`, `peer_agrees`, `note_waiting_peer` (host waiting hint once per cart), `host_needs_waiting` (idle host re-arm condition excluding a pending SEAT socket), `announce_room_game`, `send_device_name_to_wires` (NAME throttle), `send_room_ready` (one-shot READY once a wire exists), `send_room_roster_to_wires` (ROSTER throttle + wire broadcast), `roster_packet_for` (ROSTER throttle returning `(entries, packet)` for the runtime broadcast), `note_fresh_room_seat` (fresh SEAT on a new wire forgets one-shot NAME/READY), `take_ready_room_wires(now, agrees)->Option<ready wires>` (host start gate: stamps/clears `room.join_at`, partitions assembly wires by ready+agreeing seats, applies `room_start_gate`, waits with wires restored or hands over the ready wires and keeps the rest), `note_remote_start` (classified ROOM_START sets `room.remote_start`), `has_room_seat(seat)` (assembly wire held for seat), `clear_room_announcement` (no local game), `room_status_due(now, every)` (periodic room status log throttle), `closed_room_seats` (assembly wires the peer closed before start), `drain_room_frames` (all queued `(seat, frame)` pairs for classification), `note_late_seat_added` / `late_seat_started_room` (late-join results: roster throttle reset; solo-to-room hand-off sets room/link attached without touching any 2P handshake wait), `start_room_host(&mut ready)` (ROOM_START to ready wires; ROOM_END + send_end and drop for leftovers), `drop_room_seat(seat)` (drop the wire, SEAT_LOST to the other seats, reset roster throttle, clear join time when no wires remain), `stop_room_runtime(host)` (ROOM_END/ROOM_LEAVE via write-waiting `send_sync` on assembly wires, then clear room wires/replay/attached flags/broadcast throttles/seen/preview), `reset_after_detach`, `say_goodbye`, `send_end`/`reset_session` (session ended: END on the wire then clear wire/room wires/replay/peer game/announcement/core note/attached flags/room start+join markers), `begin_attach` — handshake clock + attached/follow/ended bookkeeping, returns whether the joiner should be told the host restarted the cart; `poll_handshake(now, armed, four_pad_capable, progress)`→`HandshakeOutcome` {Idle, Waiting, Armed, RoomWaiting, RoomExpired, PairExpired}; send PING / drop a quiet peer's wire, peer game and announcement); `slot::Session` owns one as `link_session` | `slot/src/session.rs` (P4) |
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
- `tests/session_room_handoff.rs` — host `session::Session` accepts three joiners through its pending-join
  queue (`queue_pending_join` + joiner `begin_joiner_handshake`), validates LINK_JOIN with `decide_join`,
  installs the wires via `push_room_wire_replay`, broadcasts a ROSTER and emits ROOM_START with
  `start_room_host`; the same wires then drive real `RoomEngine::host`/`RoomEngine::client_at` instances
  through 30+ lockstep frames with the host state restored on every joiner.
- `tests/session_window_fuzz.rs` — deterministic LCG walk over `session::Session`'s window operations
  (pair/joiner/room sockets, spooling and replay wrapping, broadcasts, preview, handshake/grace/cross,
  keepalive, detach/reset) checking bounded spools, per-seat slots and a resettable window without panics.

## Migration status (see `doc/linkplay-design.md` for the full plan)

- P0 protocol V1, P1 transport, P2 room/lockstep/input/SLK1, P3 trust — done.
- P4 — `emulator worker` runtimes are wired to LinkPlay engines: the pair/cable runtime uses `linkplay::lockstep::LockstepEngine` (`WorkerHost`, `HelloWatch`/`HelloWatchWire`, `FrameGate` for handshake frames, `PairWatchdog`) and the four-pad room runtime uses `linkplay::room_engine::RoomEngine` (`RoomWorkerHost`, `RoomWaitWatchdog`). The LinkPlay-owned session-window facade is `linkplay::session::Session` (state in `session::state`, operations in `session::wire_ops`, plus `control`/`LinkControl`, `timing`/`ArmClock`, `keepalive`, `handshake`, `pairing`, `announce`, `cross`, `roster`, `follow`, `clock`, `grace`, `pause`, `room_wire`, `room_buffer`, `frame_gate`, `watchdog`, `preview`, `room_state`, `sig`, `role`, `reload`, `transport::{ReplayLink, HelloWatch}`): it owns every session-window field (socket wires, pending mode/joins/SEAT, room book/assembly wires/replay buffer, peer game/refusals/cross notes, solo note, reload wait, preview seats) and performs socket install/reset, wire drain/classification/spooling/replay, attach/handshake/grace/keepalive/announce/clock, goodbye/reset, room broadcasts/gates/drop/start/stop/late-seat/preview, cross-version candidate/attempt/evidence/finish and the reload wait. `crates/slot/src/session.rs` no longer declares link-state fields; it calls `Session` and keeps only the App/emu adapter: App phase/can-link checks, notifications and logs, emu begin/release/broadcast calls, `sync_cross` dialogs, follow cart lookup and cross trust-store writes. Tests: `crates/linkplay/tests/room_engine.rs`, `session_room_handoff.rs`, `session_window_fuzz.rs`, `crates/slot/tests/emu_engine_pair.rs` and all emu/room/link integration suites. Known behaviour note: the engine answers PING internally (PONG still surfaces as a session frame).
- P5 — deterministic fuzz + in-memory 600-frame loopback done; session-level fault injection depends on P4,
  and the two/four handheld device matrix needs real hardware.
- P6 `linkplay-bridge` — started as a separate crate (`crates/linkplay-bridge`): JSON-lines bridge over `LockstepEngine` for a V1 pair (host+joiner over TCP), with a stdio binary and in-memory duplex tests; room mode is not bridged yet.
- P7 `RetroArchEngine` — explicitly abandoned for now. RetroArch netplay (UDP lobby/relay/rollback) has no protocol specification in this repository and cannot be validated offline here; the `Engine` boundary stays open so a future backend can be added without touching the host vocabulary.
- P8 separate repository — not started (needs P4/P5 complete and a trigger condition).
