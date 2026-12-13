use slot_input::{Action, Btn};
use slot_retro::ButtonMask;

/// 按键布局。`Default` 是卡带的同名映射，`Arcade` 是 MAME 的六键顺序。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum PadLayout {
    #[default]
    Default,
    /// 街机 / NeoGeo（FBNeo）：B1..B6 见 `arcade::ARCADE_BUTTONS`。
    Arcade,
    /// 世嘉 MD（genesis_plus_gx）：libretro 的 B/Y/A 是 MD 的 A/B/C，L/R 是
    /// MD 的 Y/Z，所以"按 A 出 C"——标签和面板对不上。这张表按**面板标签**
    /// 排：A→MD A、B→MD B、X→MD X、Y→MD Y，C/Z 落在 L1/R1。
    Md,
}

impl PadLayout {
    /// 这套布局的物理键顺序（B1..B6）。`Arcade` 直接返回那张常量表，
    /// `Default`（卡带）没有六键概念，返回空切片。
    ///
    /// 存在的意义：验收能断言"表 → 布局"没有第二次手写
    /// （`arcade_buttons() == PadLayout::Arcade.buttons()`）。
    pub fn buttons(self) -> &'static [Btn] {
        match self {
            PadLayout::Arcade => &crate::arcade::ARCADE_BUTTONS,
            PadLayout::Md => &MD_BUTTONS,
            PadLayout::Default => &[],
        }
    }
}

#[derive(Default)]
pub struct Pad {
    mask: u16,
}

impl Pad {
    /// 卡带布局（保持既有行为，旧调用点不用改）。
    pub fn apply(&mut self, action: Action) {
        self.apply_for(action, PadLayout::Default);
    }

    /// 按指定布局按下/松开。街机布局只表在 `arcade::arcade_pad`，这里不做第二份映射。
    pub fn apply_for(&mut self, action: Action, layout: PadLayout) {
        match action {
            Action::GbaDown(b) => {
                if let Some(bit) = mapped(b, layout) {
                    self.mask |= bit;
                }
            }
            Action::GbaUp(b) => {
                if let Some(bit) = mapped(b, layout) {
                    self.mask &= !bit;
                }
            }
            _ => {}
        }
    }

    pub fn mask(&self) -> ButtonMask {
        ButtonMask(self.mask)
    }

    pub fn clear(&mut self) {
        self.mask = 0;
    }
}

/// The Mega Drive's six buttons in **panel order**: A, B, X, Y on the face and
/// C, Z on the shoulders.  The libretro ids behind them are the MD pad's own
/// arrangement (B/Y/A/X/L/R), not the labels.
pub const MD_BUTTONS: [Btn; 6] = [Btn::A, Btn::B, Btn::X, Btn::Y, Btn::L1, Btn::R1];

fn mapped(btn: Btn, layout: PadLayout) -> Option<u16> {
    match layout {
        PadLayout::Default => bit(btn),
        // 街机表只接管六键 + START/SELECT；方向键仍走卡带那张表
        // （`arcade_pad` 对方向返回 `None`，不是"街机不能用方向"）。
        PadLayout::Arcade => crate::arcade::arcade_pad(btn).or_else(|| bit(btn)),
        PadLayout::Md => md_bit(btn),
    }
}

/// What genesis_plus_gx reads for the Mega Drive's own buttons - taken from its
/// own input descriptors, which name each libretro id:
///
/// ```text
/// retro B -> MD B    retro Y -> MD A    retro A -> MD C
/// retro X -> MD Y    retro L -> MD X    retro R -> MD Z
/// ```
///
/// The stock table sends the panel's A to retro A, which the core names **C**:
/// press A, play C.  This one goes by the panel labels instead, and puts the two
/// leftover Mega Drive buttons on the shoulders (C on L1, Z on R1).
fn md_bit(btn: Btn) -> Option<u16> {
    use slot_retro::ButtonMask;
    Some(match btn {
        Btn::A => ButtonMask::Y,
        Btn::B => ButtonMask::B,
        Btn::X => ButtonMask::L,
        Btn::Y => ButtonMask::X,
        Btn::L1 => ButtonMask::A,
        Btn::R1 => ButtonMask::R,
        _ => return bit(btn),
    })
}

fn bit(btn: Btn) -> Option<u16> {
    Some(match btn {
        Btn::Up => ButtonMask::UP,
        Btn::Down => ButtonMask::DOWN,
        Btn::Left => ButtonMask::LEFT,
        Btn::Right => ButtonMask::RIGHT,
        Btn::A => ButtonMask::A,
        Btn::B => ButtonMask::B,
        Btn::X => ButtonMask::X,
        Btn::Y => ButtonMask::Y,
        Btn::L1 => ButtonMask::L,
        Btn::R1 => ButtonMask::R,
        Btn::L2 => ButtonMask::L2,
        Btn::R2 => ButtonMask::R2,
        Btn::Start => ButtonMask::START,
        Btn::Select => ButtonMask::SELECT,
        _ => return None,
    })
}

#[cfg(test)]
mod md_pad_tests {
    use super::*;
    use slot_retro::ButtonMask;

    /// The panel labels are what a player reads: A must play MD A, not MD C.
    #[test]
    fn the_mega_drive_pad_follows_the_panel_labels() {
        for (btn, bit) in [
            (Btn::A, ButtonMask::Y),
            (Btn::B, ButtonMask::B),
            (Btn::X, ButtonMask::L),
            (Btn::Y, ButtonMask::X),
            (Btn::L1, ButtonMask::A),
            (Btn::R1, ButtonMask::R),
        ] {
            assert_eq!(mapped(btn, PadLayout::Md), Some(bit), "{btn:?} moved");
        }
        // Directions and START/SELECT keep the stock bits.
        assert_eq!(mapped(Btn::Up, PadLayout::Md), Some(ButtonMask::UP));
        assert_eq!(mapped(Btn::Start, PadLayout::Md), Some(ButtonMask::START));
        assert_eq!(mapped(Btn::Select, PadLayout::Md), Some(ButtonMask::SELECT));
    }

    /// Pressing A must not also press C: every mapped bit is distinct.
    #[test]
    fn no_two_mega_drive_buttons_share_a_bit() {
        let mut seen = 0u16;
        for btn in MD_BUTTONS {
            let bit = mapped(btn, PadLayout::Md).expect("mapped");
            assert_eq!(seen & bit, 0, "{btn:?} shares a bit");
            seen |= bit;
        }
        assert_eq!(seen, ButtonMask::B | ButtonMask::Y | ButtonMask::X | ButtonMask::L | ButtonMask::A | ButtonMask::R);
    }
}
