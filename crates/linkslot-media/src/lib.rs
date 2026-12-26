//! Versioned protocol and optional decode helpers for the `linkslot-media`
//! helper process.  The main `slot` crate only depends on this crate with
//! `default-features = false`, so the codec dependencies stay out of the
//! handheld ELF and out of desktop in-process builds that do not opt in.

pub mod proto;

#[cfg(feature = "codec")]
mod audio;
#[cfg(feature = "codec")]
mod video;

#[cfg(feature = "codec")]
pub use audio::{decode_custom_audio, TrackDecoder};
#[cfg(feature = "codec")]
pub use video::{decode_video_frames, validate_video_bytes, FRAME_MS, MAX_FRAMES, TIMED_FRAME_MS};
