//! Radio (Wi-Fi/hotspot) helper for the link feature.
//!
//! The implementation lives in `linkplay::transport::hotspot` (behind the
//! `device` feature); this module keeps the historical path so the frontend
//! and its tests are unchanged.

pub use linkplay::transport::hotspot::{
    down, radio_jobs, set_hotspot_freq, up, LinkRole, RadioFail, RadioJob, RadioJobs, RadioQueue,
};
