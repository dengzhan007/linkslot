//! Synchronisation engines: the lockstep cable (V1).
//!
//! Later phases add the state pair/trust helpers here; P7 adds an engine
//! trait so other netplay backends can plug in.

pub mod lockstep;
pub mod state;
pub mod trust;
