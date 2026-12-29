//! Hardware abstraction for PaperPlane DRM host mode.

pub mod drm;
pub mod hdmi_audio;
pub mod power;
pub mod sys;

/// Minimal hardware view used by the PaperPlane DRM host session and the
/// in-process host loop.  Display switching itself is handled by DRM/KMS and
/// EGL (`slot-gfx`), not through this trait.
pub trait Device {
    /// `Some(true/false)` when HDMI cable state is known, `None` when unknown.
    fn hdmi_connected(&mut self) -> Option<bool>;
    /// External USB-C power/charger present.
    fn external_power(&mut self) -> bool;
    fn now_ms(&mut self) -> u64;
    fn pid(&self) -> u32;
}
