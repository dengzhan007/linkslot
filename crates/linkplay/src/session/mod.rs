//! Session orchestration: the background link/room starters.
//!
//! P4 continues here: the frontend's remaining session glue moves behind a
//! Session facade with LinkControl (events/commands) and FrameGate`n//! (per-frame stepping) boundaries.

pub mod starter;
