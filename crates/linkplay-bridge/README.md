# linkplay-bridge

A small JSON-lines bridge process over `linkplay::lockstep::LockstepEngine`, for
non-Rust frontends. Stdout carries events, stdin carries commands.

**Scope: LinkPlay V1 pair (one host P1 + one joiner P2) over `transport::tcp`.**
Rooms (4 seats / roster) and rollback are not bridged yet.

## Run

```
linkplay-bridge            # reads JSON lines from stdin, writes JSON lines to stdout
```

Start with an optional `state` upload (host), then `host` or `join`:

```jsonc
// frontend -> bridge
{"cmd":"state","bytes":"<standard base64 of the console save state>"}   // host only
{"cmd":"host","addr":"0.0.0.0","port":7211,"game":{"platform":3,"core":2,"rom":"<64 hex or base64 32 bytes>","name":"Host"}}
{"cmd":"join","addr":"10.42.0.1:7211","game":{"platform":3,"core":2,"rom":"...","name":"Joiner"}}
{"cmd":"frame","n":123,"pads":[p1,p2,0,0]}   // local controller masks; the engine samples pads[role]
{"cmd":"state","bytes":"<base64>"}           // host: replace the state used for a resync re-arm
{"cmd":"status"}
{"cmd":"leave"}
```

`game` and all its fields are optional (defaults: FC `platform` 3, `core` 2
(fceumm), zero ROM digest, names "Host"/"Joiner"). Both ends must announce the
same game identity for the single-machine pairing gate.

```jsonc
// bridge -> frontend (asynchronous)
{"event":"listening","addr":"0.0.0.0:7211"}
{"event":"started","role":"host"}             // or "joiner"
{"event":"run","frame":126,"pads":[p1,p2,0,0]} // run frame N with these masks (seats 3-4 are always 0)
{"event":"ended","reason":"peer_left"}        // "left" | "peer_left" | "lost" | "error" | "room_closed"
{"event":"status","phase":"playing","frame":126,"resyncs":0,"role":"host"}
{"event":"error","message":"..."}
```

Frame/input model: the frontend reports local pads for local frame `n` (a few
frames ahead is fine; the bridge only ticks the engine while it has pads for the
frame being sampled). Frames are delivered as `run` events in order from 0. The
pair uses LinkPlay's input delay: inputs reported for frame `f` appear in the
`run` pads of frame `f + DELAY` (DELAY = 3); the first DELAY frames run on idle
masks. State uploaded for the host is what the joiner restores; on a RESYNC
re-arm the host re-serialises that same state (or the latest one uploaded with
`state`).

## Limits / notes

- One host + one joiner only; no room mode in the bridge yet.
- Session-layer frames (`RESYNC`, `SIG`, room controls) are either handled by
  the engine (`RESYNC`) or not surfaced by this pair bridge.
- No authentication: this speaks plain LinkPlay V1 over TCP, like the handheld link.

## Tests

```
cargo test -p linkplay-bridge
```

- Unit: base64 / digest decoding, bad commands become `error` events (no panic),
  status/leave answers, game identity defaults.
- `tests/bridge_pair.rs`: two `Bridge` instances over an in-memory duplex wire
  driven purely by JSON commands play 150 frames; both receive identical
  per-frame pads and produce identical state hashes; the joiner restores the
  host state; `leave` on the host reaches the joiner as `ended: peer_left`.
