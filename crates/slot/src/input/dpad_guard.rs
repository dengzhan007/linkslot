use slot_retro::ButtonMask;
use slot_store::DpadGuardMode;

/// Orthogonal diagonal debounce window for [`DpadGuardMode::Debounce`].
/// Short enough to keep deliberate diagonals responsive (~2 frames at 60 Hz),
/// long enough to drop transient crosstalk glitches on short-pivot D-pads.
pub const DEBOUNCE_MS: u64 = 30;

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
    ortho_pending_since: Option<u64>,
    prev_x: u16,
    prev_y: u16,
}

impl DpadGuard {
    pub fn reset(&mut self) {
        *self = Self::default();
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
            DpadGuardMode::Debounce => match (has_x, has_y) {
                (false, false) => {
                    self.primary_axis = None;
                    self.ortho_pending_since = None;
                    0
                }
                (true, false) => {
                    self.primary_axis = Some(Axis::X);
                    self.ortho_pending_since = None;
                    x
                }
                (false, true) => {
                    self.primary_axis = Some(Axis::Y);
                    self.ortho_pending_since = None;
                    y
                }
                (true, true) => match self.primary_axis {
                    // Both axes appeared on the exact same poll: treat as a
                    // deliberate simultaneous diagonal.
                    None => {
                        self.ortho_pending_since = None;
                        x | y
                    }
                    Some(primary) => {
                        let start = *self.ortho_pending_since.get_or_insert(now_ms);
                        if now_ms.saturating_sub(start) >= DEBOUNCE_MS {
                            x | y
                        } else if primary == Axis::X {
                            x
                        } else {
                            y
                        }
                    }
                },
            },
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
    fn debounce_drops_short_crosstalk_and_allows_deliberate_diagonal() {
        let mut g = DpadGuard::default();
        // Holding Right cleanly.
        assert_eq!(
            g.filter(m(ButtonMask::RIGHT), DpadGuardMode::Debounce, 0),
            m(ButtonMask::RIGHT)
        );
        // Transient Down glitch for 20 ms -> suppressed.
        assert_eq!(
            g.filter(m(ButtonMask::RIGHT | ButtonMask::DOWN), DpadGuardMode::Debounce, 10),
            m(ButtonMask::RIGHT)
        );
        assert_eq!(
            g.filter(m(ButtonMask::RIGHT | ButtonMask::DOWN), DpadGuardMode::Debounce, 25),
            m(ButtonMask::RIGHT)
        );
        // Glitch releases before 30 ms -> back to Right cleanly.
        assert_eq!(
            g.filter(m(ButtonMask::RIGHT), DpadGuardMode::Debounce, 30),
            m(ButtonMask::RIGHT)
        );
        // Deliberate Down held for >= 30 ms -> passes through as diagonal.
        assert_eq!(
            g.filter(m(ButtonMask::RIGHT | ButtonMask::DOWN), DpadGuardMode::Debounce, 100),
            m(ButtonMask::RIGHT)
        );
        assert_eq!(
            g.filter(m(ButtonMask::RIGHT | ButtonMask::DOWN), DpadGuardMode::Debounce, 130),
            m(ButtonMask::RIGHT | ButtonMask::DOWN)
        );
    }

    #[test]
    fn four_way_first_sticks_to_primary_axis_until_released() {
        let mut g = DpadGuard::default();
        assert_eq!(
            g.filter(m(ButtonMask::UP | ButtonMask::B), DpadGuardMode::FourWayFirst, 0),
            m(ButtonMask::UP | ButtonMask::B)
        );
        // Crosstalk Left while Up is held -> suppressed, B preserved.
        assert_eq!(
            g.filter(
                m(ButtonMask::UP | ButtonMask::LEFT | ButtonMask::B),
                DpadGuardMode::FourWayFirst,
                100
            ),
            m(ButtonMask::UP | ButtonMask::B)
        );
        // Once Up is released, Left takes over.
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
        // Roll thumb onto Up without lifting Right -> switches to Up only.
        assert_eq!(
            g.filter(m(ButtonMask::RIGHT | ButtonMask::UP), DpadGuardMode::FourWayLast, 16),
            m(ButtonMask::UP)
        );
        // Stays on Up while both held.
        assert_eq!(
            g.filter(m(ButtonMask::RIGHT | ButtonMask::UP), DpadGuardMode::FourWayLast, 32),
            m(ButtonMask::UP)
        );
        // Lift Up -> falls back to Right.
        assert_eq!(
            g.filter(m(ButtonMask::RIGHT), DpadGuardMode::FourWayLast, 48),
            m(ButtonMask::RIGHT)
        );
    }
}
