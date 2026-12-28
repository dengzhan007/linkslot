//! Session orchestration: the background link/room starters and the
//! session-layer vocabulary shared with the frontend glue.
//!
//! P4 continues here: the frontend's remaining session glue (`slot/src/session.rs`)
//! is being moved behind a `Session` facade with `LinkControl` (events/commands)
//! and `FrameGate` (per-frame stepping) boundaries. `control` holds the
//! control-frame classification and `timing` the arming policy.

pub mod announce;
pub mod clock;
pub mod control;
pub mod cross;
pub mod follow;
pub mod frame_gate;
pub mod grace;
pub mod handshake;
pub mod keepalive;
pub mod link_control;
pub mod pairing;
pub mod pause;
pub mod preview;
pub mod reload;
pub mod role;
pub mod room_buffer;
pub mod room_state;
pub mod room_wire;
pub mod roster;
pub mod sig;
pub mod starter;
pub mod state;
pub mod timing;
pub mod watchdog;
pub mod wire_ops;

pub use announce::Announcer;
pub use control::{classify as classify_control, pong_reply, ControlFrame};
pub use link_control::LinkControl;
pub use state::Session;
