//! Frame-rate sampling for the optional host-mode FPS overlay.
//!
//! The counter is `Frontend::frame_counters().0` — every frame the emulator
//! thread actually publishes, so the number reflects real emulation speed
//! (including fast-forward or a slow core) rather than the fixed TV refresh.

use std::time::{Duration, Instant};

/// How long to average before refreshing the on-screen number.  Half a second
/// keeps the badge responsive without making it flicker every frame.
pub const SAMPLE_WINDOW: Duration = Duration::from_millis(500);

#[derive(Debug, Default)]
pub struct HostFpsMeter {
    last: Option<(Instant, u64)>,
}

impl HostFpsMeter {
    /// Forget the baseline, e.g. while paused or when a different game starts.
    pub fn reset(&mut self) {
        self.last = None;
    }

    /// Record the current published-frame counter.  The first call only sets
    /// the baseline; later calls return `Some(fps)` once `SAMPLE_WINDOW` passed.
    pub fn sample(&mut self, now: Instant, published: u64) -> Option<f32> {
        let Some((last_at, last_frames)) = self.last else {
            self.last = Some((now, published));
            return None;
        };
        let elapsed = now.saturating_duration_since(last_at);
        if elapsed < SAMPLE_WINDOW {
            return None;
        }
        let frames = published.saturating_sub(last_frames);
        self.last = Some((now, published));
        let fps = frames as f64 / elapsed.as_secs_f64();
        if !fps.is_finite() {
            return None;
        }
        Some(fps as f32)
    }
}

/// Display label for the overlay badge.
pub fn label(fps: f32) -> String {
    format!("FPS {fps:.1}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_sample_sets_a_baseline_and_waits_for_the_window() {
        let start = Instant::now();
        let mut meter = HostFpsMeter::default();
        assert_eq!(meter.sample(start, 1_000), None);
        assert_eq!(
            meter.sample(start + Duration::from_millis(499), 1_030),
            None
        );
        let fps = meter
            .sample(start + SAMPLE_WINDOW, 1_030)
            .expect("500 ms of frames yields a reading");
        assert!((fps - 60.0).abs() < 0.01, "fps was {fps}");
        assert_eq!(label(fps), "FPS 60.0");
    }

    #[test]
    fn averages_over_a_slow_sample_instead_of_spiking() {
        let start = Instant::now();
        let mut meter = HostFpsMeter::default();
        meter.sample(start, 100);
        // A 1-second stall produced 59 frames: the average must be 59, not 59
        // frames divided by the nominal 500 ms window.
        let fps = meter
            .sample(start + Duration::from_secs(1), 159)
            .expect("reading");
        assert!((fps - 59.0).abs() < 0.01, "fps was {fps}");
        assert_eq!(label(fps), "FPS 59.0");
    }

    #[test]
    fn reset_and_counter_resets_do_not_produce_negative_or_stale_rates() {
        let start = Instant::now();
        let mut meter = HostFpsMeter::default();
        meter.sample(start, 10_000);
        meter.reset();
        // A new core counts from zero again; the first sample after reset is a
        // fresh baseline, not a huge negative delta.
        assert_eq!(meter.sample(start + Duration::from_secs(1), 5), None);
        let fps = meter
            .sample(start + Duration::from_secs(2), 65)
            .expect("reading");
        assert!((fps - 60.0).abs() < 0.01, "fps was {fps}");
        // A counter that appears to go backwards saturates at zero rather than
        // panicking or going negative.
        let zero = meter
            .sample(start + Duration::from_secs(3), 65)
            .expect("reading");
        assert_eq!(zero, 0.0);
    }
}
