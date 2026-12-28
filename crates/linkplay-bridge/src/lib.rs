//! `linkplay-bridge` core: a JSON-lines command/event bridge over
//! [`LockstepEngine`] for non-Rust frontends.
//!
//! Scope (V1 pair subset): one host (P1) and one joiner (P2) over any
//! [`Channel`] (the binary uses `transport::tcp`). Rooms are not bridged yet.
//!
//! Frontend → bridge commands (one JSON object per line):
//! - `{"cmd":"state","bytes":"<base64>"}` — host: upload (or refresh) the
//!   console save state that is handed to the joiner / used on re-arm.
//! - `{"cmd":"frame","n":123,"pads":[p1,p2,p3,p4]}` — report local controller
//!   masks for the local frame `n`; the engine samples `pads[role]`.
//! - `{"cmd":"leave"}` — say farewell (`GAME_END`) and end.
//! - `{"cmd":"status"}` — ask for a status snapshot.
//!
//! Bridge → frontend events (asynchronous JSON lines):
//! - `{"event":"run","frame":N,"pads":[p1,p2,p3,p4]}` — the frontend may/should
//!   run frame `N` with these four masks (seats 3–4 are always zero in a pair).
//!   Frames are delivered in order starting at 0. Inputs reported for local
//!   frame `f` appear in `run` frame `f + DELAY`.
//! - `{"event":"ended","reason":"peer_left"|"lost"|"error"|"left"}`
//! - `{"event":"status","phase":"handshake"|"lobby"|"playing"|"ended","frame":N,"resyncs":K,"role":"host"|"joiner"}`
//! - `{"event":"error","message":"..."}`
//!
//! The bridge holds a copy of the latest state uploaded with `state`; on a
//! resync the host engine serialises that state again for both ends.

use std::collections::BTreeMap;

use linkplay::engine::{EndReason, Engine, Event, Host, HostError, LeaveReason, Phase, Step};
use linkplay::input::ButtonMask;
use linkplay::lockstep::LockstepEngine;
use linkplay::proto::v1::{Hello, HELLO_DEVICE, HELLO_VERSION};
use linkplay::sync::lockstep::Pairing;
use linkplay::transport::Channel;
use serde_json::{json, Value};

/// Standard base64 (with padding).
pub fn b64_encode(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        out.push(T[(b[0] >> 2) as usize] as char);
        out.push(T[(((b[0] & 0x03) << 4) | (b[1] >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 {
            T[(((b[1] & 0x0f) << 2) | (b[2] >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[(b[2] & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Strict standard base64 decoder (`=` padding, no whitespace).
pub fn b64_decode(text: &str) -> Result<Vec<u8>, String> {
    let value = |c: u8| -> Option<u8> {
        match c {
            b'A'..=b'Z' => Some(c - b'A'),
            b'a'..=b'z' => Some(c - b'a' + 26),
            b'0'..=b'9' => Some(c - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return Err("base64 length is not a multiple of 4".into());
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for (i, chunk) in bytes.chunks(4).enumerate() {
        let last = i + 1 == bytes.len() / 4;
        let a = value(chunk[0]).ok_or("bad base64 digit")?;
        let b = value(chunk[1]).ok_or("bad base64 digit")?;
        let c = if chunk[2] == b'=' {
            None
        } else {
            Some(value(chunk[2]).ok_or("bad base64 digit")?)
        };
        let d = if chunk[3] == b'=' {
            None
        } else {
            Some(value(chunk[3]).ok_or("bad base64 digit")?)
        };
        out.push((a << 2) | (b >> 4));
        match (c, d) {
            (Some(c), Some(d)) => {
                out.push((b << 4) | (c >> 2));
                out.push((c << 6) | d);
            }
            (Some(c), None) => {
                if !last || chunk[3] != b'=' {
                    return Err("misplaced base64 padding".into());
                }
                out.push((b << 4) | (c >> 2));
            }
            (None, None) => {
                if !last || chunk[3] != b'=' {
                    return Err("misplaced base64 padding".into());
                }
            }
            _ => return Err("bad base64 padding".into()),
        }
    }
    Ok(out)
}

/// Decode a ROM digest given as 64 hex digits or base64 of 32 bytes.
pub fn decode_digest(text: &str) -> Result<[u8; 32], String> {
    let bytes = if text.len() == 64 {
        let mut out = [0u8; 32];
        for (i, pair) in text.as_bytes().chunks(2).enumerate() {
            let hex = |c: u8| -> Result<u8, String> {
                match c {
                    b'0'..=b'9' => Ok(c - b'0'),
                    b'a'..=b'f' => Ok(c - b'a' + 10),
                    b'A'..=b'F' => Ok(c - b'A' + 10),
                    _ => Err("rom digest must be hex or base64".into()),
                }
            };
            out[i] = (hex(pair[0])? << 4) | hex(pair[1])?;
        }
        out.to_vec()
    } else {
        b64_decode(text)?
    };
    bytes
        .try_into()
        .map_err(|_| "rom digest must be 32 bytes".to_string())
}

/// Build the `HELLO` identity from a `game` JSON object:
/// `{"platform":3,"core":2,"rom":"<hex|b64>","name":"..."}` (all optional;
/// defaults: FC / fceumm / zero ROM / "bridge").
pub fn hello_from_game(game: Option<&Value>, default_name: &str) -> Result<Hello, String> {
    let get_u8 = |key: &str, default: u8| -> Result<u8, String> {
        match game.and_then(|g| g.get(key)) {
            None => Ok(default),
            Some(v) => v
                .as_u64()
                .and_then(|n| u8::try_from(n).ok())
                .ok_or_else(|| format!("{key} must be an integer 0..=255")),
        }
    };
    let platform = get_u8("platform", 3)?;
    let core = get_u8("core", 2)?;
    let rom = match game.and_then(|g| g.get("rom")).and_then(|v| v.as_str()) {
        Some(text) => decode_digest(text)?,
        None => [0u8; 32],
    };
    let name = game
        .and_then(|g| g.get("name"))
        .and_then(|v| v.as_str())
        .filter(|n| !n.is_empty())
        .unwrap_or(default_name);
    Ok(Hello {
        version: HELLO_VERSION,
        platform,
        core,
        rom,
        device: [0; HELLO_DEVICE],
    }
    .named(name))
}

struct BridgeIo<'a> {
    frame: u64,
    pads: [ButtonMask; 4],
    state: &'a mut Vec<u8>,
}

impl Host for BridgeIo<'_> {
    fn frame(&self) -> u64 {
        self.frame
    }

    fn poll_input(&mut self) -> [ButtonMask; 4] {
        self.pads
    }

    fn save_state(&mut self) -> Result<Vec<u8>, HostError> {
        if self.state.is_empty() {
            Err(HostError::SaveState("no state uploaded".into()))
        } else {
            Ok(self.state.clone())
        }
    }

    fn load_state(&mut self, state: &[u8]) -> Result<(), HostError> {
        if state.is_empty() {
            return Err(HostError::LoadState("empty state".into()));
        }
        *self.state = state.to_vec();
        Ok(())
    }

    fn on_event(&mut self, _event: &Event) {}
}

fn reason_name(reason: EndReason) -> &'static str {
    match reason {
        EndReason::Left => "left",
        EndReason::PeerLeft => "peer_left",
        EndReason::RoomClosed => "room_closed",
        EndReason::Lost => "lost",
        EndReason::Error => "error",
    }
}

/// One bridged endpoint (host or joiner).
pub struct Bridge {
    role: u8,
    engine: Option<LockstepEngine>,
    state: Vec<u8>,
    pads: BTreeMap<u64, [ButtonMask; 4]>,
    host_frame: u64,
    ended: bool,
}

impl Bridge {
    fn new(role: u8, hello: Hello, state: Vec<u8>) -> Self {
        let pairing = Pairing::SingleMachine(hello);
        Bridge {
            role,
            engine: Some(LockstepEngine::pair(role, pairing)),
            state,
            pads: BTreeMap::new(),
            host_frame: 0,
            ended: false,
        }
    }

    /// Host (P1). `state` is the console save state to hand to the joiner; the
    /// same bytes are re-sent after a RESYNC re-arm.
    pub fn host(hello: Hello, state: Vec<u8>) -> Self {
        Self::new(0, hello, state)
    }

    /// Joiner (P2). Its state starts empty and is filled from the host.
    pub fn join(hello: Hello) -> Self {
        Self::new(1, hello, Vec::new())
    }

    /// Attach the transport and start the handshake.
    pub fn attach(&mut self, wire: Box<dyn Channel>) {
        if let Some(engine) = self.engine.as_mut() {
            engine.attach(wire);
        }
    }

    pub fn role(&self) -> u8 {
        self.role
    }

    /// Latest state bytes (host: uploaded state; joiner: state loaded from host).
    pub fn state(&self) -> &[u8] {
        &self.state
    }

    /// Next local frame number the bridge expects pads for.
    pub fn host_frame(&self) -> u64 {
        self.host_frame
    }

    fn error(message: impl Into<String>) -> String {
        json!({"event":"error","message": message.into()}).to_string()
    }

    /// Handle one JSON command line; returns event lines produced immediately.
    pub fn handle_line(&mut self, line: &str) -> Vec<String> {
        let value: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(error) => return vec![Self::error(format!("bad json: {error}"))],
        };
        match value.get("cmd").and_then(|c| c.as_str()) {
            Some("frame") => {
                let Some(n) = value.get("n").and_then(|v| v.as_u64()) else {
                    return vec![Self::error("frame needs an integer n")];
                };
                let Some(raw) = value.get("pads").and_then(|v| v.as_array()) else {
                    return vec![Self::error("frame needs pads[4]")];
                };
                if raw.len() != 4 {
                    return vec![Self::error("pads must have 4 entries")];
                }
                let mut pads = [ButtonMask::default(); 4];
                for (i, item) in raw.iter().enumerate() {
                    let Some(mask) = item.as_u64().and_then(|m| u16::try_from(m).ok()) else {
                        return vec![Self::error("pads entries must be integers 0..=65535")];
                    };
                    pads[i] = ButtonMask(mask);
                }
                self.pads.insert(n, pads);
                self.pump()
            }
            Some("state") => {
                let Some(text) = value.get("bytes").and_then(|v| v.as_str()) else {
                    return vec![Self::error("state needs base64 bytes")];
                };
                match b64_decode(text) {
                    Ok(bytes) if bytes.is_empty() => vec![Self::error("state must not be empty")],
                    Ok(bytes) => {
                        if self.role == 0 {
                            self.state = bytes;
                        }
                        vec![]
                    }
                    Err(error) => vec![Self::error(format!("bad state: {error}"))],
                }
            }
            Some("leave") => {
                if let Some(engine) = self.engine.take() {
                    engine.leave(LeaveReason::User);
                }
                self.ended = true;
                vec![json!({"event":"ended","reason":"left"}).to_string()]
            }
            Some("status") => vec![self.status_event()],
            other => vec![Self::error(format!("unknown command {other:?}"))],
        }
    }

    fn status_event(&self) -> String {
        let (phase, frame, resyncs) = match self.engine.as_ref() {
            Some(engine) => {
                let status = engine.status();
                (
                    match status.phase {
                        Phase::Handshake => "handshake",
                        Phase::Lobby => "lobby",
                        Phase::Playing => "playing",
                        Phase::Ended => "ended",
                    },
                    status.frame,
                    status.resyncs,
                )
            }
            None => ("ended", self.host_frame, 0),
        };
        json!({
            "event":"status",
            "phase": phase,
            "frame": frame,
            "resyncs": resyncs,
            "role": if self.role == 0 { "host" } else { "joiner" },
        })
        .to_string()
    }

    /// Advance the engine as far as currently possible and return the events.
    /// Call this whenever new transport data may have arrived.
    pub fn pump(&mut self) -> Vec<String> {
        let mut events = Vec::new();
        if self.ended {
            return events;
        }
        while let Some(engine) = self.engine.as_mut() {
            let phase = engine.status().phase;
            // While armed the engine samples our mask every tick; never feed
            // it a frame the frontend has not reported yet.
            if phase == Phase::Playing && !self.pads.contains_key(&self.host_frame) {
                break;
            }
            let pads = self
                .pads
                .get(&self.host_frame)
                .copied()
                .unwrap_or([ButtonMask::default(); 4]);
            let step = {
                let mut io = BridgeIo {
                    frame: self.host_frame,
                    pads,
                    state: &mut self.state,
                };
                engine.tick(&mut io)
            };
            match step {
                Step::RunFrame(input) => {
                    self.host_frame = self.host_frame.wrapping_add(1);
                    events.push(
                        json!({
                            "event":"run",
                            "frame": input.frame,
                            "pads": [
                                input.pads[0].0,
                                input.pads[1].0,
                                input.pads[2].0,
                                input.pads[3].0
                            ],
                        })
                        .to_string(),
                    );
                }
                Step::Waiting(_) => break,
                Step::Paused(linkplay::engine::PauseReason::Resync { .. }) => break,
                Step::Paused(_) => break,
                Step::Ended(reason) => {
                    self.ended = true;
                    events.push(json!({"event":"ended","reason": reason_name(reason)}).to_string());
                    break;
                }
            }
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trips_with_padding() {
        for sample in [
            &b""[..],
            b"a",
            b"ab",
            b"abc",
            b"hello world",
            &[0xff, 0x00, 0x80, 0x7f],
        ] {
            let text = b64_encode(sample);
            assert_eq!(b64_decode(&text).unwrap(), sample, "{text}");
        }
        assert_eq!(b64_decode("aGVsbG8=").unwrap(), b"hello");
        assert!(b64_decode("not base64!").is_err());
        assert!(b64_decode("aGVsbG8").is_err());
        assert!(b64_decode("aG=k").is_err());
    }

    #[test]
    fn a_digest_can_be_hex_or_base64() {
        let raw = [7u8; 32];
        let hex: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(decode_digest(&hex).unwrap(), raw);
        assert_eq!(decode_digest(&b64_encode(&raw)).unwrap(), raw);
        assert!(decode_digest("abcd").is_err());
        assert!(decode_digest(&"zz".repeat(32)).is_err());
    }

    #[test]
    fn bad_commands_produce_error_events_instead_of_panicking() {
        let mut bridge = Bridge::host(hello_from_game(None, "H").unwrap(), b"seed".to_vec());
        for bad in [
            "not json",
            "{}",
            r#"{"cmd":"frame"}"#,
            r#"{"cmd":"frame","n":0,"pads":[1,2,3]}"#,
            r#"{"cmd":"frame","n":0,"pads":[1,2,3,70000]}"#,
            r#"{"cmd":"state","bytes":"!!!"}"#,
            r#"{"cmd":"state","bytes":""}"#,
            r#"{"cmd":"bogus"}"#,
        ] {
            let events = bridge.handle_line(bad);
            assert!(
                events.iter().any(|e| e.contains(r#""event":"error""#)),
                "{bad} -> {events:?}"
            );
        }
    }

    #[test]
    fn status_and_leave_commands_answer_with_events() {
        let mut bridge = Bridge::join(hello_from_game(None, "J").unwrap());
        let status = bridge.handle_line(r#"{"cmd":"status"}"#);
        assert!(status[0].contains(r#""event":"status""#));
        assert!(status[0].contains(r#""role":"joiner""#));
        assert!(status[0].contains(r#""phase":"handshake""#));
        let left = bridge.handle_line(r#"{"cmd":"leave"}"#);
        assert!(left[0].contains(r#""event":"ended""#));
        assert!(left[0].contains(r#""reason":"left""#));
        assert!(bridge.pump().is_empty());
    }

    #[test]
    fn game_identity_defaults_and_overrides() {
        let hello = hello_from_game(
            Some(&json!({"platform":4,"core":3,"name":"Room"})),
            "fallback",
        )
        .unwrap();
        assert_eq!(hello.platform, 4);
        assert_eq!(hello.core, 3);
        assert_eq!(hello.device_name(), "Room");
        let hello = hello_from_game(None, "fallback").unwrap();
        assert_eq!(hello.platform, 3);
        assert_eq!(hello.core, 2);
        assert_eq!(hello.device_name(), "fallback");
        assert!(hello_from_game(Some(&json!({"platform":999})), "x").is_err());
        assert!(hello_from_game(Some(&json!({"rom":"xyz"})), "x").is_err());
    }
}
