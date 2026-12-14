use slot_retro::ButtonMask;
use slot_store::DpadGuardMode;

/// Light orthogonal debounce window (~1.5 frames at 60 Hz): drops single-poll
/// (20 ms at 50 Hz) crosstalk spikes while keeping cross-axis latency minimal.
pub const DEBOUNCE_LIGHT_MS: u64 = 25;

/// Strong orthogonal debounce window (~2.7 frames at 60 Hz): drops 1–2 poll
/// (20–40 ms at 50 Hz) crosstalk spikes observed during rapid L/R rocking.
pub const DEBOUNCE_STRONG_MS: u64 = 45;

/// Transition-gap memory window: if an axis was active within this many ms and
/// released (even with a brief neutral gap of 0–20 ms), a sudden pure-orthogonal
/// pulse is still treated as a potential rocking glitch and held for confirmation.
pub const TRANSITION_GAP_MS: u64 = 40;

const X_BITS: u16 = ButtonMask::LEFT | ButtonMask::RIGHT;
const Y_BITS: u16 = ButtonMask::UP | ButtonMask::DOWN;
const DPAD_BITS: u16 = X_BITS | Y_BITS;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Axis {
    X,
    Y,
}

/// Stateful D-pad crosstalk suppressor for handhelds with short-pivot D-pads
/// (e.g. RG34XX).
#[derive(Debug, Default, Clone)]
pub struct DpadGuard {
    primary_axis: Option<Axis>,
    active_axis: Option<Axis>,
    last_axis: Option<Axis>,
    last_axis_ms: u64,
    ortho_pending_since: Option<u64>,
    prev_x: u16,
    prev_y: u16,
}

impl DpadGuard {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    fn filter_debounce(&mut self, x: u16, y: u16, now_ms: u64, window_ms: u64) -> u16 {
        let has_x = x != 0;
        let has_y = y != 0;
        let recent_axis = self.last_axis.filter(|_| {
            self.ortho_pending_since.is_some()
                || now_ms.saturating_sub(self.last_axis_ms) <= TRANSITION_GAP_MS
        });

        match (has_x, has_y) {
            (false, false) => {
                // Keep `last_axis` / `last_axis_ms` so a pure orthogonal glitch
                // arriving 20 ms after release is still caught.
                self.primary_axis = None;
                self.ortho_pending_since = None;
                0
            }
            (true, false) => {
                if recent_axis == Some(Axis::Y) {
                    let start = *self.ortho_pending_since.get_or_insert(now_ms);
                    if now_ms.saturating_sub(start) >= window_ms {
                        self.primary_axis = Some(Axis::X);
                        self.last_axis = Some(Axis::X);
                        self.last_axis_ms = now_ms;
                        self.ortho_pending_since = None;
                        x
                    } else {
                        0
                    }
                } else {
                    self.primary_axis = Some(Axis::X);
                    self.last_axis = Some(Axis::X);
                    self.last_axis_ms = now_ms;
                    self.ortho_pending_since = None;
                    x
                }
            }
            (false, true) => {
                if recent_axis == Some(Axis::X) {
                    let start = *self.ortho_pending_since.get_or_insert(now_ms);
                    if now_ms.saturating_sub(start) >= window_ms {
                        self.primary_axis = Some(Axis::Y);
                        self.last_axis = Some(Axis::Y);
                        self.last_axis_ms = now_ms;
                        self.ortho_pending_since = None;
                        y
                    } else {
                        0
                    }
                } else {
                    self.primary_axis = Some(Axis::Y);
                    self.last_axis = Some(Axis::Y);
                    self.last_axis_ms = now_ms;
                    self.ortho_pending_since = None;
                    y
                }
            }
            (true, true) => match self.primary_axis.or(recent_axis) {
                // Both axes appeared from idle (> TRANSITION_GAP_MS): treat as
                // a deliberate simultaneous diagonal with zero added delay.
                None => {
                    self.ortho_pending_since = None;
                    x | y
                }
                Some(primary) => {
                    self.primary_axis = Some(primary);
                    self.last_axis = Some(primary);
                    self.last_axis_ms = now_ms;
                    let start = *self.ortho_pending_since.get_or_insert(now_ms);
                    if now_ms.saturating_sub(start) >= window_ms {
                        x | y
                    } else if primary == Axis::X {
                        x
                    } else {
                        y
                    }
                }
            },
        }
    }

    pub fn filter(&mut self, raw: ButtonMask, mode: DpadGuardMode, now_ms: u64) -> ButtonMask {
        let bits = raw.0;
        let non_dpad = bits & !DPAD_BITS;
        let x = bits & X_BITS;
        let y = bits & Y_BITS;

        if mode == DpadGuardMode::Off {
            self.reset();
            return raw;
        }

        let has_x = x != 0;
        let has_y = y != 0;

        let out_dpad = match mode {
            DpadGuardMode::Off => unreachable!(),
            DpadGuardMode::DebounceLight => {
                self.filter_debounce(x, y, now_ms, DEBOUNCE_LIGHT_MS)
            }
            DpadGuardMode::DebounceStrong => {
                self.filter_debounce(x, y, now_ms, DEBOUNCE_STRONG_MS)
            }
            DpadGuardMode::FourWayFirst => match (has_x, has_y) {
                (false, false) => {
                    self.primary_axis = None;
                    0
                }
                (true, false) => {
                    self.primary_axis = Some(Axis::X);
                    x
                }
                (false, true) => {
                    self.primary_axis = Some(Axis::Y);
                    y
                }
                (true, true) => match self.primary_axis {
                    Some(Axis::Y) => y,
                    Some(Axis::X) => x,
                    None => {
                        self.primary_axis = Some(Axis::X);
                        x
                    }
                },
            },
            DpadGuardMode::FourWayLast => {
                let x_changed = has_x && x != self.prev_x;
                let y_changed = has_y && y != self.prev_y;
                match (has_x, has_y) {
                    (false, false) => {
                        self.active_axis = None;
                        0
                    }
                    (true, false) => {
                        self.active_axis = Some(Axis::X);
                        x
                    }
                    (false, true) => {
                        self.active_axis = Some(Axis::Y);
                        y
                    }
                    (true, true) => {
                        if x_changed && !y_changed {
                            self.active_axis = Some(Axis::X);
                        } else if y_changed && !x_changed {
                            self.active_axis = Some(Axis::Y);
                        } else if self.active_axis.is_none() {
                            self.active_axis = Some(Axis::X);
                        }
                        if self.active_axis == Some(Axis::Y) {
                            y
                        } else {
                            x
                        }
                    }
                }
            }
        };

        self.prev_x = x;
        self.prev_y = y;
        ButtonMask(non_dpad | out_dpad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(bits: u16) -> ButtonMask {
        ButtonMask(bits)
    }

    #[test]
    fn off_passes_raw_diagonals_unchanged() {
        let mut g = DpadGuard::default();
        let raw = m(ButtonMask::UP | ButtonMask::LEFT | ButtonMask::A);
        assert_eq!(g.filter(raw, DpadGuardMode::Off, 0), raw);
    }

    #[test]
    fn debounce_light_drops_20ms_diagonal_and_allows_deliberate() {
        let mut g = DpadGuard::default();
        assert_eq!(
            g.filter(m(ButtonMask::RIGHT), DpadGuardMode::DebounceLight, 0),
            m(ButtonMask::RIGHT)
        );
        // 20 ms transient Down glitch -> suppressed.
        assert_eq!(
            g.filter(
                m(ButtonMask::RIGHT | ButtonMask::DOWN),
                DpadGuardMode::DebounceLight,
                10
            ),
            m(ButtonMask::RIGHT)
        );
        assert_eq!(
            g.filter(
                m(ButtonMask::RIGHT | ButtonMask::DOWN),
                DpadGuardMode::DebounceLight,
                25
            ),
            m(ButtonMask::RIGHT)
        );
        assert_eq!(
            g.filter(m(ButtonMask::RIGHT), DpadGuardMode::DebounceLight, 30),
            m(ButtonMask::RIGHT)
        );
        // Deliberate diagonal held >= 25 ms -> passes through.
        assert_eq!(
            g.filter(
                m(ButtonMask::RIGHT | ButtonMask::DOWN),
                DpadGuardMode::DebounceLight,
                100
            ),
            m(ButtonMask::RIGHT)
        );
        assert_eq!(
            g.filter(
                m(ButtonMask::RIGHT | ButtonMask::DOWN),
                DpadGuardMode::DebounceLight,
                125
            ),
            m(ButtonMask::RIGHT | ButtonMask::DOWN)
        );
    }

    #[test]
    fn rg34xx_evtest_replay_transition_gap_glitches() {
        // Replay of real RG34XX evtest capture:
        // Event 1: Right -> same-frame pure Up for 40 ms -> Left.
        // Event 2: Right -> neutral 20 ms -> pure Down for 20 ms -> Left.
        let mut strong = DpadGuard::default();
        let mut light = DpadGuard::default();

        // Holding Right up to t=280.
        assert_eq!(
            strong.filter(m(ButtonMask::RIGHT), DpadGuardMode::DebounceStrong, 280),
            m(ButtonMask::RIGHT)
        );
        // t=280..320 (40 ms): pure Up glitch during Right->Left rock.
        for t in [280, 296, 312] {
            assert_eq!(
                strong.filter(m(ButtonMask::UP), DpadGuardMode::DebounceStrong, t),
                m(0),
                "strong should drop 40 ms pure-Up glitch at t={t}"
            );
        }
        // t=320: Left arrives immediately with zero delay.
        assert_eq!(
            strong.filter(m(ButtonMask::LEFT), DpadGuardMode::DebounceStrong, 320),
            m(ButtonMask::LEFT)
        );

        // Event 2: Right at t=600 -> neutral at t=600..620 -> pure Down 20 ms (620..640) -> Left at 640.
        assert_eq!(
            light.filter(m(ButtonMask::RIGHT), DpadGuardMode::DebounceLight, 584),
            m(ButtonMask::RIGHT)
        );
        assert_eq!(
            light.filter(m(0), DpadGuardMode::DebounceLight, 600),
            m(0)
        );
        assert_eq!(
            light.filter(m(ButtonMask::DOWN), DpadGuardMode::DebounceLight, 620),
            m(0)
        );
        assert_eq!(
            light.filter(m(ButtonMask::DOWN), DpadGuardMode::DebounceLight, 636),
            m(0)
        );
        assert_eq!(
            light.filter(m(ButtonMask::LEFT), DpadGuardMode::DebounceLight, 640),
            m(ButtonMask::LEFT)
        );
    }

    #[test]
    fn stationary_orthogonal_press_has_zero_delay() {
        let mut g = DpadGuard::default();
        assert_eq!(
            g.filter(m(ButtonMask::RIGHT), DpadGuardMode::DebounceStrong, 100),
            m(ButtonMask::RIGHT)
        );
        assert_eq!(
            g.filter(m(0), DpadGuardMode::DebounceStrong, 116),
            m(0)
        );
        // After > 40 ms idle, pressing Down responds immediately.
        assert_eq!(
            g.filter(m(ButtonMask::DOWN), DpadGuardMode::DebounceStrong, 160),
            m(ButtonMask::DOWN)
        );
    }

    #[test]
    fn four_way_first_sticks_to_primary_axis_until_released() {
        let mut g = DpadGuard::default();
        assert_eq!(
            g.filter(m(ButtonMask::UP | ButtonMask::B), DpadGuardMode::FourWayFirst, 0),
            m(ButtonMask::UP | ButtonMask::B)
        );
        assert_eq!(
            g.filter(
                m(ButtonMask::UP | ButtonMask::LEFT | ButtonMask::B),
                DpadGuardMode::FourWayFirst,
                100
            ),
            m(ButtonMask::UP | ButtonMask::B)
        );
        assert_eq!(
            g.filter(m(ButtonMask::LEFT), DpadGuardMode::FourWayFirst, 120),
            m(ButtonMask::LEFT)
        );
    }

    #[test]
    fn four_way_last_switches_cleanly_to_newest_axis() {
        let mut g = DpadGuard::default();
        assert_eq!(
            g.filter(m(ButtonMask::RIGHT), DpadGuardMode::FourWayLast, 0),
            m(ButtonMask::RIGHT)
        );
        assert_eq!(
            g.filter(m(ButtonMask::RIGHT | ButtonMask::UP), DpadGuardMode::FourWayLast, 16),
            m(ButtonMask::UP)
        );
        assert_eq!(
            g.filter(m(ButtonMask::RIGHT | ButtonMask::UP), DpadGuardMode::FourWayLast, 32),
            m(ButtonMask::UP)
        );
        assert_eq!(
            g.filter(m(ButtonMask::RIGHT), DpadGuardMode::FourWayLast, 48),
            m(ButtonMask::RIGHT)
        );
    }
}
