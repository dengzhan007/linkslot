//! Versioned framed IPC protocol between the handheld main process and the
//! on-demand `linkslot-web` daemon.
//!
//! Wire format: `u32` little-endian payload length followed by one UTF-8 JSON
//! `Envelope` object (`v`, `id`, `reply_to`, `kind`, `payload`).  Frames are
//! capped at [`MAX_FRAME_BYTES`] because the IPC only carries control messages
//! and small status snapshots, never file bodies.

use std::io::{Read, Write};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use slot_store::{BgmPlayMode, SlotState, BGM_VOLUME_MAX};

/// Protocol version; bumped only on incompatible message changes.
pub const PROTO_VERSION: u16 = 1;
/// Package version of both sides (workspace version).
pub const BUILD_ID: &str = env!("CARGO_PKG_VERSION");
/// Maximum IPC frame payload (bytes).
pub const MAX_FRAME_BYTES: usize = 256 * 1024;

pub const KIND_INIT: &str = "init";
pub const KIND_POLICY: &str = "policy";
pub const KIND_REPLY: &str = "reply";
pub const KIND_SHUTDOWN: &str = "shutdown";
pub const KIND_READY: &str = "ready";
pub const KIND_STATE_REQUEST: &str = "state_request";
pub const KIND_LIBRARY_CHANGED: &str = "library_changed";
pub const KIND_JOB_ACQUIRE: &str = "job_acquire";
pub const KIND_JOB_RELEASE: &str = "job_release";
pub const KIND_JOB_PROGRESS: &str = "job_progress";
pub const KIND_JOB_CANCEL: &str = "job_cancel";
pub const KIND_SFX_CHANGED: &str = "sfx_changed";
pub const KIND_FATAL: &str = "fatal";
pub const KIND_LIBRARY_ACK: &str = "library_ack";
pub const KIND_JOB_DECISION: &str = "job_decision";
pub const KIND_JOB_GRANT: &str = "job_grant";
pub const KIND_WEB_ACTIVITY: &str = "web_activity";

const KNOWN_MAIN_KINDS: &[&str] = &[
    KIND_INIT,
    KIND_POLICY,
    KIND_REPLY,
    KIND_SHUTDOWN,
    KIND_LIBRARY_ACK,
    KIND_JOB_DECISION,
    KIND_JOB_GRANT,
    KIND_JOB_CANCEL,
];
const KNOWN_WEB_KINDS: &[&str] = &[
    KIND_READY,
    KIND_STATE_REQUEST,
    KIND_LIBRARY_CHANGED,
    KIND_JOB_ACQUIRE,
    KIND_JOB_RELEASE,
    KIND_JOB_PROGRESS,
    KIND_SFX_CHANGED,
    KIND_FATAL,
    KIND_REPLY,
    KIND_WEB_ACTIVITY,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtoError {
    TooLarge(usize),
    Truncated,
    InvalidUtf8,
    InvalidJson(String),
    UnsupportedVersion(u16),
    UnknownKind(String),
    BadPayload(String),
    Io(String),
}

impl std::fmt::Display for ProtoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProtoError::TooLarge(n) => write!(f, "IPC frame too large: {n} bytes"),
            ProtoError::Truncated => write!(f, "IPC frame truncated"),
            ProtoError::InvalidUtf8 => write!(f, "IPC frame is not valid UTF-8"),
            ProtoError::InvalidJson(e) => write!(f, "IPC frame JSON invalid: {e}"),
            ProtoError::UnsupportedVersion(v) => write!(f, "unsupported IPC version {v}"),
            ProtoError::UnknownKind(k) => write!(f, "unknown IPC kind: {k}"),
            ProtoError::BadPayload(e) => write!(f, "bad IPC payload: {e}"),
            ProtoError::Io(e) => write!(f, "IPC I/O error: {e}"),
        }
    }
}

impl std::error::Error for ProtoError {}

/// Outermost JSON envelope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Envelope {
    pub v: u16,
    pub id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<u64>,
    pub kind: String,
    #[serde(default)]
    pub payload: Value,
}

impl Envelope {
    pub fn new(id: u64, kind: &str, payload: Value) -> Envelope {
        Envelope {
            v: PROTO_VERSION,
            id,
            reply_to: None,
            kind: kind.to_string(),
            payload,
        }
    }

    pub fn reply(&self, reply_id: u64, payload: Value) -> Envelope {
        Envelope {
            v: PROTO_VERSION,
            id: reply_id,
            reply_to: Some(self.id),
            kind: KIND_REPLY.to_string(),
            payload,
        }
    }
}

/// Encode one envelope as a length-prefixed UTF-8 JSON frame.
pub fn encode_frame(env: &Envelope) -> Result<Vec<u8>, ProtoError> {
    let body = serde_json::to_vec(env).map_err(|e| ProtoError::InvalidJson(e.to_string()))?;
    if body.len() > MAX_FRAME_BYTES {
        return Err(ProtoError::TooLarge(body.len()));
    }
    let mut out = Vec::with_capacity(4 + body.len());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

/// Decode one complete frame (without the 4-byte length prefix).
pub fn decode_frame(body: &[u8]) -> Result<Envelope, ProtoError> {
    if body.len() > MAX_FRAME_BYTES {
        return Err(ProtoError::TooLarge(body.len()));
    }
    let text = std::str::from_utf8(body).map_err(|_| ProtoError::InvalidUtf8)?;
    serde_json::from_str(text).map_err(|e| ProtoError::InvalidJson(e.to_string()))
}

/// Read one frame from `r`.  `Ok(None)` only for a clean EOF at a frame
/// boundary; a half header/body is [`ProtoError::Truncated`].
pub fn read_frame<R: Read>(r: &mut R) -> Result<Option<Envelope>, ProtoError> {
    let mut len = [0u8; 4];
    let mut got = 0usize;
    while got < 4 {
        match r.read(&mut len[got..]) {
            Ok(0) if got == 0 => return Ok(None),
            Ok(0) => return Err(ProtoError::Truncated),
            Ok(n) => got += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(ProtoError::Io(e.to_string())),
        }
    }
    let len = u32::from_le_bytes(len) as usize;
    if len > MAX_FRAME_BYTES {
        return Err(ProtoError::TooLarge(len));
    }
    let mut body = vec![0u8; len];
    let mut got = 0usize;
    while got < len {
        match r.read(&mut body[got..]) {
            Ok(0) => return Err(ProtoError::Truncated),
            Ok(n) => got += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(ProtoError::Io(e.to_string())),
        }
    }
    decode_frame(&body).map(Some)
}

/// Write one frame and flush it.
pub fn write_frame<W: Write>(w: &mut W, env: &Envelope) -> Result<(), ProtoError> {
    let bytes = encode_frame(env)?;
    w.write_all(&bytes)
        .and_then(|_| w.flush())
        .map_err(|e| ProtoError::Io(e.to_string()))
}

// ---------------------------------------------------------------- DTOs

/// Partial background-music settings update.  Shared by the Web route, the
/// daemon IPC and the App's authoritative `SlotState`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BgmRequest {
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub mode: Option<BgmPlayMode>,
    /// Outer option = provided in request; inner option = follow system volume.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub volume: Option<Option<u8>>,
}

fn deserialize_double_option<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

impl BgmRequest {
    pub fn is_empty(&self) -> bool {
        self.enabled.is_none() && self.mode.is_none() && self.volume.is_none()
    }

    pub fn merge(&mut self, newer: BgmRequest) {
        if newer.enabled.is_some() {
            self.enabled = newer.enabled;
        }
        if newer.mode.is_some() {
            self.mode = newer.mode;
        }
        if newer.volume.is_some() {
            self.volume = newer.volume;
        }
    }

    /// Apply to the App's authoritative state; returns whether anything changed.
    pub fn apply(&self, state: &mut SlotState) -> bool {
        let before = (state.bgm_enabled, state.bgm_mode, state.bgm_volume);
        if let Some(enabled) = self.enabled {
            state.bgm_enabled = enabled;
        }
        if let Some(mode) = self.mode {
            state.bgm_mode = mode;
        }
        if let Some(volume) = self.volume {
            state.bgm_volume = volume.map(|value| value.clamp(1, BGM_VOLUME_MAX));
        }
        before != (state.bgm_enabled, state.bgm_mode, state.bgm_volume)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WallpaperEffects {
    pub parallax: bool,
    pub vignette: bool,
}

impl Default for WallpaperEffects {
    fn default() -> Self {
        WallpaperEffects {
            parallax: true,
            vignette: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Init {
    pub root: String,
    pub canvas: (u32, u32),
    pub proto: u16,
    pub build_id: String,
    pub developer_mode: bool,
    pub writable: bool,
    #[serde(default)]
    pub media_helper: Option<String>,
}

/// Snapshot of main-only state pushed from the main process to the daemon.
/// `seq` is monotonic; daemon drops stale/non-increasing policies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Policy {
    pub seq: u64,
    pub writable: bool,
    #[serde(default)]
    pub writable_reason: Option<String>,
    pub developer_mode: bool,
    pub wallpaper: WallpaperEffects,
    pub led_generation: u64,
    pub sfx_generation: u64,
    /// Serialized `LedRuntimeSnapshot` (typed in `slot-card-ops`).
    #[serde(default)]
    pub led_runtime: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ready {
    pub proto: u16,
    pub build_id: String,
    pub pid: u32,
    pub port: u16,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reply {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl Reply {
    pub fn ok() -> Reply {
        Reply {
            ok: true,
            error: None,
            code: None,
            data: None,
        }
    }
    pub fn with_data(data: Value) -> Reply {
        Reply {
            ok: true,
            error: None,
            code: None,
            data: Some(data),
        }
    }
    pub fn err(code: &str, message: impl Into<String>) -> Reply {
        Reply {
            ok: false,
            error: Some(message.into()),
            code: Some(code.to_string()),
            data: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum StateRequest {
    ClockSet { utc: i64, offset_min: i16 },
    BgmSettings { request: BgmRequest },
    WallpaperEffects { parallax: bool, vignette: bool },
    LedChanged,
    LedPreview { request: Value },
    SfxChanged { generation: u64 },
    /// Host-side cart face render for the Web front editor (only used by a
    /// daemon built without the optional `cart-render` UI feature).
    RenderCart { cart: slot_store::Cart, template: bool },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryChanged {
    pub generation: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryAck {
    pub ok: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobAcquire {
    pub job_id: u64,
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobGrant {
    pub granted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobRelease {
    pub job_id: u64,
    #[serde(default)]
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobDecision {
    pub job_id: u64,
    pub granted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobCancel {
    pub job_id: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobProgress {
    pub job_id: u64,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub stage: String,
    #[serde(default)]
    pub done: u64,
    #[serde(default)]
    pub total: u64,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SfxChanged {
    pub generation: u64,
}

/// The Web helper served HTTP traffic recently.  `request_age_ms` is the age
/// of the request when the daemon sent this notice; the main process uses it
/// for the same idle-WiFi / LED policy as the in-process server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebActivity {
    #[serde(default)]
    pub request_age_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fatal {
    pub message: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Init(Init),
    Policy(Policy),
    Reply(Reply),
    Shutdown,
    Ready(Ready),
    StateRequest(StateRequest),
    LibraryChanged(LibraryChanged),
    LibraryAck(LibraryAck),
    JobAcquire(JobAcquire),
    JobGrant(JobGrant),
    JobDecision(JobDecision),
    JobRelease(JobRelease),
    JobCancel(JobCancel),
    JobProgress(JobProgress),
    SfxChanged(SfxChanged),
    WebActivity(WebActivity),
    Fatal(Fatal),
}

/// Validate version + kind and deserialize strongly typed payload.
pub fn parse_envelope(env: &Envelope) -> Result<Message, ProtoError> {
    if env.v != PROTO_VERSION {
        return Err(ProtoError::UnsupportedVersion(env.v));
    }
    let known = KNOWN_MAIN_KINDS.contains(&env.kind.as_str())
        || KNOWN_WEB_KINDS.contains(&env.kind.as_str());
    if !known {
        return Err(ProtoError::UnknownKind(env.kind.clone()));
    }
    let bad = |e: serde_json::Error| ProtoError::BadPayload(e.to_string());
    let msg = match env.kind.as_str() {
        KIND_INIT => Message::Init(serde_json::from_value(env.payload.clone()).map_err(bad)?),
        KIND_POLICY => Message::Policy(serde_json::from_value(env.payload.clone()).map_err(bad)?),
        KIND_REPLY => Message::Reply(serde_json::from_value(env.payload.clone()).map_err(bad)?),
        KIND_SHUTDOWN => Message::Shutdown,
        KIND_READY => Message::Ready(serde_json::from_value(env.payload.clone()).map_err(bad)?),
        KIND_STATE_REQUEST => {
            Message::StateRequest(serde_json::from_value(env.payload.clone()).map_err(bad)?)
        }
        KIND_LIBRARY_CHANGED => {
            Message::LibraryChanged(serde_json::from_value(env.payload.clone()).map_err(bad)?)
        }
        KIND_LIBRARY_ACK => {
            Message::LibraryAck(serde_json::from_value(env.payload.clone()).map_err(bad)?)
        }
        KIND_JOB_ACQUIRE => {
            Message::JobAcquire(serde_json::from_value(env.payload.clone()).map_err(bad)?)
        }
        KIND_JOB_RELEASE => {
            Message::JobRelease(serde_json::from_value(env.payload.clone()).map_err(bad)?)
        }
        KIND_JOB_PROGRESS => {
            Message::JobProgress(serde_json::from_value(env.payload.clone()).map_err(bad)?)
        }
        KIND_JOB_DECISION => {
            Message::JobDecision(serde_json::from_value(env.payload.clone()).map_err(bad)?)
        }
        KIND_JOB_GRANT => {
            Message::JobGrant(serde_json::from_value(env.payload.clone()).map_err(bad)?)
        }
        KIND_JOB_CANCEL => {
            Message::JobCancel(serde_json::from_value(env.payload.clone()).map_err(bad)?)
        }
        KIND_SFX_CHANGED => {
            Message::SfxChanged(serde_json::from_value(env.payload.clone()).map_err(bad)?)
        }
        KIND_WEB_ACTIVITY => {
            Message::WebActivity(serde_json::from_value(env.payload.clone()).map_err(bad)?)
        }
        KIND_FATAL => Message::Fatal(serde_json::from_value(env.payload.clone()).map_err(bad)?),
        other => return Err(ProtoError::UnknownKind(other.to_string())),
    };
    Ok(msg)
}

/// Build an envelope from a typed message.  `state_request`/`job_acquire` use
/// `id` so the peer's `reply` can carry `reply_to = Some(id)`.
pub fn envelope_for(id: u64, message: &Message) -> Result<Envelope, ProtoError> {
    let bad = |e: serde_json::Error| ProtoError::InvalidJson(e.to_string());
    let (kind, payload) = match message {
        Message::Init(m) => (KIND_INIT, serde_json::to_value(m).map_err(bad)?),
        Message::Policy(m) => (KIND_POLICY, serde_json::to_value(m).map_err(bad)?),
        Message::Reply(m) => (KIND_REPLY, serde_json::to_value(m).map_err(bad)?),
        Message::Shutdown => (KIND_SHUTDOWN, Value::Null),
        Message::Ready(m) => (KIND_READY, serde_json::to_value(m).map_err(bad)?),
        Message::StateRequest(m) => (KIND_STATE_REQUEST, serde_json::to_value(m).map_err(bad)?),
        Message::LibraryChanged(m) => (KIND_LIBRARY_CHANGED, serde_json::to_value(m).map_err(bad)?),
        Message::LibraryAck(m) => (KIND_LIBRARY_ACK, serde_json::to_value(m).map_err(bad)?),
        Message::JobAcquire(m) => (KIND_JOB_ACQUIRE, serde_json::to_value(m).map_err(bad)?),
        Message::JobGrant(m) => (KIND_JOB_GRANT, serde_json::to_value(m).map_err(bad)?),
        Message::JobRelease(m) => (KIND_JOB_RELEASE, serde_json::to_value(m).map_err(bad)?),
        Message::JobDecision(m) => (KIND_JOB_DECISION, serde_json::to_value(m).map_err(bad)?),
        Message::JobCancel(m) => (KIND_JOB_CANCEL, serde_json::to_value(m).map_err(bad)?),
        Message::JobProgress(m) => (KIND_JOB_PROGRESS, serde_json::to_value(m).map_err(bad)?),
        Message::SfxChanged(m) => (KIND_SFX_CHANGED, serde_json::to_value(m).map_err(bad)?),
        Message::WebActivity(m) => (KIND_WEB_ACTIVITY, serde_json::to_value(m).map_err(bad)?),
        Message::Fatal(m) => (KIND_FATAL, serde_json::to_value(m).map_err(bad)?),
    };
    Ok(Envelope::new(id, kind, payload))
}

/// Monotonic request-id allocator for client→server requests.
#[derive(Debug, Default)]
pub struct IdAllocator {
    next: u64,
}

impl IdAllocator {
    pub fn new() -> Self {
        IdAllocator { next: 1 }
    }
    pub fn next_id(&mut self) -> u64 {
        let id = self.next.max(1);
        self.next = id.wrapping_add(1).max(1);
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip_and_check_length() {
        let env = Envelope::new(7, KIND_SHUTDOWN, Value::Null);
        let bytes = encode_frame(&env).unwrap();
        let mut cursor = std::io::Cursor::new(bytes);
        let got = read_frame(&mut cursor).unwrap().unwrap();
        assert_eq!(got, env);
        assert!(read_frame(&mut cursor).unwrap().is_none());
    }

    #[test]
    fn truncated_and_half_frames_are_errors() {
        let env = Envelope::new(1, KIND_SHUTDOWN, Value::Null);
        let bytes = encode_frame(&env).unwrap();
        for cut in [1usize, 2, 3, 5, bytes.len() - 1] {
            let mut cursor = std::io::Cursor::new(bytes[..cut].to_vec());
            assert!(read_frame(&mut cursor).is_err(), "cut {cut} did not error");
        }
    }

    #[test]
    fn oversized_invalid_utf8_and_json_are_rejected() {
        let mut huge = (MAX_FRAME_BYTES as u32 + 1).to_le_bytes().to_vec();
        huge.extend_from_slice(&vec![b' '; 4]);
        assert!(matches!(
            read_frame(&mut std::io::Cursor::new(huge)).unwrap_err(),
            ProtoError::TooLarge(_)
        ));
        let bad = vec![0xff, 0xfe];
        let mut frame = (bad.len() as u32).to_le_bytes().to_vec();
        frame.extend_from_slice(&bad);
        assert!(matches!(
            read_frame(&mut std::io::Cursor::new(frame)).unwrap_err(),
            ProtoError::InvalidUtf8
        ));
        let bad = b"{not json}".to_vec();
        let mut frame = (bad.len() as u32).to_le_bytes().to_vec();
        frame.extend_from_slice(&bad);
        assert!(matches!(
            read_frame(&mut std::io::Cursor::new(frame)).unwrap_err(),
            ProtoError::InvalidJson(_)
        ));
    }

    #[test]
    fn unsupported_version_and_unknown_kind_are_rejected() {
        let mut env = Envelope::new(1, KIND_SHUTDOWN, Value::Null);
        env.v = PROTO_VERSION + 1;
        assert_eq!(parse_envelope(&env), Err(ProtoError::UnsupportedVersion(2)));
        let env = Envelope::new(1, "no_such_kind", Value::Null);
        assert_eq!(
            parse_envelope(&env),
            Err(ProtoError::UnknownKind("no_such_kind".into()))
        );
    }

    #[test]
    fn all_messages_round_trip_through_envelopes() {
        let msgs = vec![
            Message::Init(Init {
                root: "C:/card".into(),
                canvas: (720, 480),
                proto: PROTO_VERSION,
                build_id: BUILD_ID.into(),
                developer_mode: false,
                writable: true,
                media_helper: None,
            }),
            Message::Policy(Policy {
                seq: 3,
                writable: true,
                writable_reason: None,
                developer_mode: true,
                wallpaper: WallpaperEffects::default(),
                led_generation: 4,
                sfx_generation: 5,
                led_runtime: Value::Null,
            }),
            Message::Reply(Reply::with_data(serde_json::json!({"ok": true}))),
            Message::Shutdown,
            Message::Ready(Ready {
                proto: PROTO_VERSION,
                build_id: BUILD_ID.into(),
                pid: 42,
                port: 8080,
                url: "http://127.0.0.1:8080".into(),
            }),
            Message::StateRequest(StateRequest::ClockSet {
                utc: 1_800_000_000,
                offset_min: 480,
            }),
            Message::StateRequest(StateRequest::BgmSettings {
                request: BgmRequest {
                    enabled: Some(true),
                    mode: Some(BgmPlayMode::Shuffle),
                    volume: Some(None),
                },
            }),
            Message::LibraryChanged(LibraryChanged { generation: 9 }),
            Message::LibraryAck(LibraryAck { ok: true }),
            Message::JobAcquire(JobAcquire {
                job_id: 11,
                kind: "sync".into(),
            }),
            Message::JobDecision(JobDecision {
                job_id: 11,
                granted: true,
                error: None,
            }),
            Message::JobRelease(JobRelease {
                job_id: 11,
                kind: "sync".into(),
            }),
            Message::JobProgress(JobProgress {
                job_id: 11,
                kind: "sync".into(),
                stage: "同步".into(),
                done: 2,
                total: 4,
                error: None,
            }),
            Message::SfxChanged(SfxChanged { generation: 12 }),
            Message::WebActivity(WebActivity {
                request_age_ms: 1500,
            }),
            Message::Fatal(Fatal {
                message: "boom".into(),
            }),
        ];
        for (i, msg) in msgs.iter().enumerate() {
            let env = envelope_for(i as u64 + 1, msg).unwrap();
            let bytes = encode_frame(&env).unwrap();
            let got_env = read_frame(&mut std::io::Cursor::new(bytes)).unwrap().unwrap();
            let got = parse_envelope(&got_env).unwrap();
            assert_eq!(&got, msg, "roundtrip failed for {msg:?}");
        }
    }
}
