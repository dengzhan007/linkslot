use slot_input::{Btn, RawEvent};
use slot_store::{ButtonLayout, Controls, Device, GameButton, Modifier};

/// Remember the binding selected on press, so a menu or setting change cannot
/// strand a held shoulder. Multiple physical keys may share a logical button.
#[derive(Default)]
pub struct Remap {
    held: Vec<(Btn, Btn)>,
}

fn device_btn(device: Device) -> Btn {
    match device {
        Device::Up => Btn::Up,
        Device::Down => Btn::Down,
        Device::Left => Btn::Left,
        Device::Right => Btn::Right,
        Device::A => Btn::A,
        Device::B => Btn::B,
        Device::X => Btn::X,
        Device::Y => Btn::Y,
        Device::L1 => Btn::L1,
        Device::R1 => Btn::R1,
        Device::L2 => Btn::L2,
        Device::R2 => Btn::R2,
        Device::Select => Btn::Select,
        Device::Start => Btn::Start,
    }
}

fn game_btn(button: GameButton) -> Btn {
    match button {
        GameButton::Up => Btn::Up,
        GameButton::Down => Btn::Down,
        GameButton::Left => Btn::Left,
        GameButton::Right => Btn::Right,
        GameButton::A => Btn::A,
        GameButton::B => Btn::B,
        GameButton::Select => Btn::Select,
        GameButton::Start => Btn::Start,
        GameButton::L => Btn::L1,
        GameButton::R => Btn::R1,
        GameButton::X => Btn::X,
        GameButton::Y => Btn::Y,
        GameButton::TurboA => Btn::X,
        GameButton::TurboB => Btn::Y,
    }
}

/// Translate a physical key through the user's Controls file. Defaults are
/// identity, so an absent/old config keeps the old button behaviour.
///
/// `CONFIGURED` includes the Super Famicom / Mega Drive X/Y, so a hand-edited
/// swap (`x=y`, `y=x`) reaches the input layer.  A binding the user actually
/// changed wins over a default one, which keeps the older configs working:
/// e.g. `TurboA=Y` used to shadow the stock `Y=Y` row and still does.
fn controls_map(controls: &Controls, physical: Btn, held: &[Btn]) -> Option<Btn> {
    let default = Controls::default();
    let matches = |button: GameButton, custom_only: bool| {
        let binding = controls.game(button)?;
        if binding.modifier.is_some() || device_btn(binding.button) != physical {
            return None;
        }
        if custom_only && Some(binding) == default.game(button) {
            return None;
        }
        Some(game_btn(button))
    };
    // A chord (hold one key, then press another) is the most specific binding,
    // so it wins over the plain rows it shares keys with.
    let chord = |button: GameButton| {
        let binding = controls.game(button)?;
        if device_btn(binding.button) != physical {
            return None;
        }
        let armed = match binding.modifier? {
            Modifier::Button(first) => {
                let first = device_btn(first);
                first != physical && held.contains(&first)
            }
            Modifier::Select => physical != Btn::Select && held.contains(&Btn::Select),
            Modifier::Menu => false,
        };
        armed.then(|| game_btn(button))
    };
    GameButton::CONFIGURED
        .iter()
        .copied()
        .find_map(chord)
        .or_else(|| {
            GameButton::CONFIGURED
                .iter()
                .copied()
                .find_map(|button| matches(button, true))
        })
        .or_else(|| {
            GameButton::CONFIGURED
                .iter()
                .copied()
                .find_map(|button| matches(button, false))
        })
}

impl Remap {
    pub fn feed(&mut self, event: RawEvent, layout: ButtonLayout) -> Option<RawEvent> {
        self.feed_with(event, layout, &Controls::default())
    }

    pub fn feed_with(
        &mut self,
        event: RawEvent,
        layout: ButtonLayout,
        controls: &Controls,
    ) -> Option<RawEvent> {
        let (RawEvent::Down(key) | RawEvent::Up(key)) = event;
        let held: Vec<Btn> = self.held.iter().map(|(physical, _)| *physical).collect();
        let custom = if controls == &Controls::default() {
            None
        } else {
            controls_map(controls, key, &held)
        };
        let default_controls = Controls::default();
        // Once any control row is customised, a physical button that used to
        // carry a default game binding but no longer maps to anything must not
        // fall back to its raw identity. Otherwise moving A to B (or setting A
        // to None) would leave the old A working as a second A binding. L2/R2
        // have no default game-control rows and still pass through for the
        // system shortcuts.
        let orphaned = controls != &default_controls
            && custom.is_none()
            && GameButton::CONFIGURED.iter().any(|button| {
                default_controls.game(*button).is_some_and(|binding| {
                    binding.modifier.is_none() && device_btn(binding.button) == key
                })
            });
        if custom.is_none()
            && !orphaned
            && !matches!(key, Btn::X | Btn::Y | Btn::L1 | Btn::R1 | Btn::L2 | Btn::R2)
        {
            return Some(event);
        }
        match event {
            RawEvent::Down(physical) => {
                if orphaned {
                    return None;
                }
                if self.held.iter().any(|(p, _)| *p == physical) {
                    return None;
                }
                let logical = custom.unwrap_or(match (layout, physical) {
                    (ButtonLayout::SwapShoulders | ButtonLayout::Both, Btn::L1) => Btn::L2,
                    (ButtonLayout::SwapShoulders | ButtonLayout::Both, Btn::R1) => Btn::R2,
                    (ButtonLayout::SwapShoulders | ButtonLayout::Both, Btn::L2) => Btn::L1,
                    (ButtonLayout::SwapShoulders | ButtonLayout::Both, Btn::R2) => Btn::R1,
                    (ButtonLayout::XyShoulders | ButtonLayout::Both, Btn::X) => Btn::L1,
                    (ButtonLayout::XyShoulders | ButtonLayout::Both, Btn::Y) => Btn::R1,
                    _ => physical,
                });
                let already = self.held.iter().any(|(_, l)| *l == logical);
                self.held.push((physical, logical));
                (!already).then_some(RawEvent::Down(logical))
            }
            RawEvent::Up(physical) => {
                let i = self.held.iter().position(|(p, _)| *p == physical)?;
                let (_, logical) = self.held.remove(i);
                if orphaned {
                    return None;
                }
                (!self.held.iter().any(|(_, l)| *l == logical)).then_some(RawEvent::Up(logical))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slot_store::Binding;

    /// 上就是上：默认表、改过的表、街机布局都不许把 Up 变成 Down。
    #[test]
    fn no_map_turns_up_into_down() {
        // The fallback map, a machine override and the arcade layout all agree
        // with the physical key for the four directions.
        let mut controls = Controls::default();
        controls.seed_platform(slot_store::Platform::Arcade);
        controls.set_game_for(
            Some(slot_store::Platform::Arcade),
            GameButton::Right,
            Binding::plain(Device::Right),
        );
        let arcade = controls.effective(slot_store::Platform::Arcade);
        for (physical, expected) in [
            (Btn::Up, Btn::Up),
            (Btn::Down, Btn::Down),
            (Btn::Left, Btn::Left),
            (Btn::Right, Btn::Right),
        ] {
            let mut remap = Remap::default();
            assert_eq!(
                remap.feed_with(RawEvent::Down(physical), ButtonLayout::Off, &arcade),
                Some(RawEvent::Down(expected)),
                "{physical:?} did not stay {expected:?}"
            );
        }

        // ...and the pad mask carries exactly the libretro joypad id of the
        // direction: UP is 4, DOWN is 5, never swapped.
        use crate::input::{Pad, PadLayout};
        use slot_input::Action;
        let mut pad = Pad::default();
        pad.apply_for(Action::GbaDown(Btn::Up), PadLayout::Arcade);
        assert_eq!(pad.mask().0, slot_retro::ButtonMask::UP);
        pad.apply_for(Action::GbaUp(Btn::Up), PadLayout::Arcade);
        assert_eq!(pad.mask().0, 0, "Up left a bit behind");
        pad.apply_for(Action::GbaDown(Btn::Down), PadLayout::Arcade);
        assert_eq!(pad.mask().0, slot_retro::ButtonMask::DOWN);
    }

    /// Hold one key, tap another: the pair fires the game button it is bound to.
    #[test]
    fn a_chord_fires_while_its_first_key_is_held() {
        use slot_store::{Binding, Device, Modifier};

        let mut controls = Controls::default();
        // Start = held A + press B.
        controls.set_game(
            GameButton::Start,
            Some(Binding {
                modifier: Some(Modifier::Button(Device::A)),
                button: Device::B,
            }),
        );
        let mut remap = Remap::default();
        // Hold A: it is its own plain binding, so it still goes through.
        assert_eq!(
            remap.feed_with(RawEvent::Down(Btn::A), ButtonLayout::Off, &controls),
            Some(RawEvent::Down(Btn::A))
        );
        // B now fires Start, not B.
        assert_eq!(
            remap.feed_with(RawEvent::Down(Btn::B), ButtonLayout::Off, &controls),
            Some(RawEvent::Down(Btn::Start)),
            "the chord did not fire"
        );
        // Releasing B releases Start, and A stays held for its own binding.
        assert_eq!(
            remap.feed_with(RawEvent::Up(Btn::B), ButtonLayout::Off, &controls),
            Some(RawEvent::Up(Btn::Start))
        );
        assert_eq!(
            remap.feed_with(RawEvent::Up(Btn::A), ButtonLayout::Off, &controls),
            Some(RawEvent::Up(Btn::A))
        );

        // With nothing held, B keeps its plain meaning.
        let mut alone = Remap::default();
        assert_eq!(
            alone.feed_with(RawEvent::Down(Btn::B), ButtonLayout::Off, &controls),
            Some(RawEvent::Down(Btn::B))
        );
    }

    #[test]
    fn a_platform_override_only_moves_that_platform() {
        use slot_store::Platform;
        let mut controls = Controls::default();
        controls.seed_platform(Platform::Gba);
        controls.set_game_for(
            Some(Platform::Gba),
            GameButton::A,
            Binding::plain(Device::B),
        );

        let mut gba = Remap::default();
        assert_eq!(
            gba.feed_with(
                RawEvent::Down(Btn::B),
                ButtonLayout::Off,
                &controls.effective(Platform::Gba)
            ),
            Some(RawEvent::Down(Btn::A)),
            "the GBA override did not reach the remap"
        );

        let mut fc = Remap::default();
        assert_eq!(
            fc.feed_with(
                RawEvent::Down(Btn::B),
                ButtonLayout::Off,
                &controls.effective(Platform::Fc)
            ),
            Some(RawEvent::Down(Btn::B)),
            "the Famicom map picked up the GBA override"
        );
    }

    #[test]
    fn a_custom_control_moves_the_physical_button() {
        let mut controls = Controls::default();
        controls.set_game(GameButton::A, Binding::plain(Device::B));
        let mut remap = Remap::default();
        assert_eq!(
            remap.feed_with(
                RawEvent::Down(Btn::B),
                ButtonLayout::Off,
                &controls
            ),
            Some(RawEvent::Down(Btn::A))
        );
        assert_eq!(
            remap.feed_with(RawEvent::Up(Btn::B), ButtonLayout::Off, &controls),
            Some(RawEvent::Up(Btn::A))
        );
    }

    #[test]
    fn a_swapped_x_and_y_reaches_the_super_famicom_buttons() {
        // The Super Famicom / Mega Drive can swap their extra face buttons
        // through controls.txt; the defaults leave them alone.
        let mut controls = Controls::default();
        controls.set_game(GameButton::X, Binding::plain(Device::Y));
        controls.set_game(GameButton::Y, Binding::plain(Device::X));
        let mut remap = Remap::default();
        assert_eq!(
            remap.feed_with(RawEvent::Down(Btn::Y), ButtonLayout::Off, &controls),
            Some(RawEvent::Down(Btn::X)),
            "physical Y did not become the console's X"
        );
        assert_eq!(
            remap.feed_with(RawEvent::Down(Btn::X), ButtonLayout::Off, &controls),
            Some(RawEvent::Down(Btn::Y)),
            "physical X did not become the console's Y"
        );
        assert_eq!(
            remap.feed_with(RawEvent::Up(Btn::Y), ButtonLayout::Off, &controls),
            Some(RawEvent::Up(Btn::X))
        );
        assert_eq!(
            remap.feed_with(RawEvent::Up(Btn::X), ButtonLayout::Off, &controls),
            Some(RawEvent::Up(Btn::Y))
        );
    }

    #[test]
    fn a_customised_turbo_alias_still_wins_over_the_stock_x_and_y() {
        // Older cards could bind 连发 A to the Y key.  The SFC's real X/Y rows
        // now default to Y, but an explicit turbo binding must keep working.
        let mut controls = Controls::default();
        controls.set_game(GameButton::TurboA, Binding::plain(Device::Y));
        let mut remap = Remap::default();
        assert_eq!(
            remap.feed_with(RawEvent::Down(Btn::Y), ButtonLayout::Off, &controls),
            Some(RawEvent::Down(Btn::X)),
            "the customised turbo A alias lost to the stock Y row"
        );
    }

    #[test]
    fn the_default_controls_keep_the_old_layout() {
        let mut remap = Remap::default();
        assert_eq!(
            remap.feed(RawEvent::Down(Btn::L1), ButtonLayout::SwapShoulders),
            Some(RawEvent::Down(Btn::L2))
        );
    }

    #[test]
    fn moving_or_disabling_a_game_button_drops_its_old_physical_key() {
        use slot_store::{Binding, Device, GameButton};

        let mut controls = Controls::default();
        controls.set_game(GameButton::A, Binding::plain(Device::B));
        let mut moved = Remap::default();
        assert_eq!(
            moved.feed_with(RawEvent::Down(Btn::B), ButtonLayout::Off, &controls),
            Some(RawEvent::Down(Btn::A)),
            "the new physical key did not become A"
        );
        assert_eq!(
            moved.feed_with(RawEvent::Down(Btn::A), ButtonLayout::Off, &controls),
            None,
            "old physical A still reaches the game after A moved to B"
        );
        assert_eq!(
            moved.feed_with(RawEvent::Up(Btn::A), ButtonLayout::Off, &controls),
            None
        );
        assert_eq!(
            moved.feed_with(RawEvent::Up(Btn::B), ButtonLayout::Off, &controls),
            Some(RawEvent::Up(Btn::A))
        );
        // Physical buttons with no game-control row still reach the gesture
        // layer even while other controls are customised.
        assert_eq!(
            moved.feed_with(RawEvent::Down(Btn::R2), ButtonLayout::Off, &controls),
            Some(RawEvent::Down(Btn::R2))
        );

        controls.set_game(GameButton::Start, None);
        let mut disabled = Remap::default();
        assert_eq!(
            disabled.feed_with(RawEvent::Down(Btn::Start), ButtonLayout::Off, &controls),
            None,
            "disabled Start still reaches the game"
        );
        assert_eq!(
            disabled.feed_with(RawEvent::Down(Btn::B), ButtonLayout::Off, &controls),
            Some(RawEvent::Down(Btn::A))
        );
    }
}
