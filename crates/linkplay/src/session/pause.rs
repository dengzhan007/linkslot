//! Core pacing policy for a linked session.
//!
//! One pause reason wins, in priority order: inserting, ejecting, the
//! polaroid animation, doze, the link handshake, and finally the menu (held
//! while neither paired nor started). When nothing pauses the core it either
//! fast-forwards (requested by the player) or runs normally. The frontend
//! still drives the emulator; this module owns the precedence rule so it can
//! be tested without a core.

/// Why the linked core is paused, most important first.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PauseReason {
    Inserting,
    Ejecting,
    Polaroids,
    Doze,
    Handshake,
    Menu,
}

impl PauseReason {
    pub fn as_str(self) -> &'static str {
        match self {
            PauseReason::Inserting => "inserting",
            PauseReason::Ejecting => "ejecting",
            PauseReason::Polaroids => "polaroids",
            PauseReason::Doze => "doze",
            PauseReason::Handshake => "handshake",
            PauseReason::Menu => "menu",
        }
    }
}

/// The speed the emulator should be set to this frame.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CoreSpeed {
    Paused(PauseReason),
    Fast,
    Normal,
}

/// Inputs of the pacing decision (booleans read from the session/app state).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct PaceInputs {
    pub inserting: bool,
    pub ejecting: bool,
    pub polaroids: bool,
    pub dozing: bool,
    pub handshake: bool,
    /// A menu/overlay holds the game (cart table or similar).
    pub held: bool,
    pub link_paired: bool,
    pub room_started: bool,
    pub fast_forwarding: bool,
}

/// Decide the core speed from the current flags.
pub fn core_speed(input: PaceInputs) -> CoreSpeed {
    let pause = if input.inserting {
        Some(PauseReason::Inserting)
    } else if input.ejecting {
        Some(PauseReason::Ejecting)
    } else if input.polaroids {
        Some(PauseReason::Polaroids)
    } else if input.dozing {
        Some(PauseReason::Doze)
    } else if input.handshake {
        Some(PauseReason::Handshake)
    } else if input.held && !input.link_paired && !input.room_started {
        Some(PauseReason::Menu)
    } else {
        None
    };
    match pause {
        Some(reason) => CoreSpeed::Paused(reason),
        None if input.fast_forwarding => CoreSpeed::Fast,
        None => CoreSpeed::Normal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running() -> PaceInputs {
        PaceInputs::default()
    }

    #[test]
    fn pause_reasons_follow_the_priority_order() {
        let mut input = PaceInputs::default();
        assert_eq!(core_speed(input), CoreSpeed::Normal);

        // Menu only pauses when the game is neither paired nor in a started room.
        input.held = true;
        assert_eq!(core_speed(input), CoreSpeed::Paused(PauseReason::Menu));
        input.link_paired = true;
        assert_eq!(core_speed(input), CoreSpeed::Normal);
        input.link_paired = false;
        input.room_started = true;
        assert_eq!(core_speed(input), CoreSpeed::Normal);
        input.room_started = false;

        // Handshake beats the menu.
        input.handshake = true;
        assert_eq!(core_speed(input), CoreSpeed::Paused(PauseReason::Handshake));
        // Doze beats the handshake.
        input.dozing = true;
        assert_eq!(core_speed(input), CoreSpeed::Paused(PauseReason::Doze));
        // Polaroids beat doze.
        input.polaroids = true;
        assert_eq!(core_speed(input), CoreSpeed::Paused(PauseReason::Polaroids));
        // Ejecting beats polaroids.
        input.ejecting = true;
        assert_eq!(core_speed(input), CoreSpeed::Paused(PauseReason::Ejecting));
        // Inserting wins over everything.
        input.inserting = true;
        assert_eq!(core_speed(input), CoreSpeed::Paused(PauseReason::Inserting));
    }

    #[test]
    fn fast_forward_only_applies_when_nothing_pauses_the_core() {
        let mut input = PaceInputs {
            fast_forwarding: true,
            ..running()
        };
        assert_eq!(core_speed(input), CoreSpeed::Fast);
        input.handshake = true;
        assert_eq!(core_speed(input), CoreSpeed::Paused(PauseReason::Handshake));
        input.handshake = false;
        input.dozing = true;
        assert_eq!(core_speed(input), CoreSpeed::Paused(PauseReason::Doze));
    }

    #[test]
    fn reason_strings_match_the_frontend_log_vocabulary() {
        let all = [
            (PauseReason::Inserting, "inserting"),
            (PauseReason::Ejecting, "ejecting"),
            (PauseReason::Polaroids, "polaroids"),
            (PauseReason::Doze, "doze"),
            (PauseReason::Handshake, "handshake"),
            (PauseReason::Menu, "menu"),
        ];
        for (reason, text) in all {
            assert_eq!(reason.as_str(), text);
        }
    }
}
