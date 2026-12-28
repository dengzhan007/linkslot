use crate::{Btn, Millis, RawEvent};

pub const SELECT_CHORD_MS: Millis = 600;

pub const SELECT_TAP_MS: Millis = 50;
pub const MENU_HOLD_MS: Millis = 1000;
pub const FF_DOUBLE_TAP_MS: Millis = 250;
pub const MUTE_CHORD_MS: Millis = 200;
pub const POWER_HOLD_MS: Millis = 1000;

pub const VOLUME_REPEAT_DELAY_MS: Millis = 400;
pub const VOLUME_REPEAT_MS: Millis = 120;

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Action {
    GbaDown(Btn),
    GbaUp(Btn),
    ShelfLeft,
    ShelfRight,
    Insert,
    Eject,
    Polaroids,
    SaveState,
    LoadState,
    /// Save the whole composed screen as a PNG on the card.
    Screenshot,
    RewindStart,
    RewindStop,
    FfStart,
    FfStop,
    BrightnessUp,
    BrightnessDown,
    BlueLightUp,
    BlueLightDown,
    VolumeUp,
    VolumeDown,
    QuickMenu,
    /// A plain MENU press came back up before it became the hold. The app uses
    /// this to cancel the exit status and commit the deferred in-game menu on
    /// release; screens that answer on the press simply ignore it.
    MenuUp,
    GameMenu,
    MuteToggle,
    ColourCorrectionToggle,
    PaletteNext,
    PalettePrev,
    ShaderNext,
    ShaderPrev,
    PowerPress,
    PowerTap,
    PowerHold,
    PowerOff,
    LidClose,
    LidOpen,
}

#[derive(Copy, Clone, Default)]
enum Select {
    #[default]
    Idle,
    Held {
        since: Millis,
        chorded: bool,
        sent: Option<Millis>,
    },
    ReleaseDue(Millis),
}

#[derive(Default)]
pub struct Gestures {
    select: Select,
    /// ONS uses SELECT as the core's mouse modifier: while this is on, SELECT
    /// and every button pressed with it go straight to the core instead of
    /// being claimed by the SELECT+button shortcut layer.
    select_passthrough: bool,
    select_passthrough_down: bool,
    chord_held: u16,
    menu_down_at: Option<Millis>,
    menu_eject_fired: bool,
    power_down_at: Option<Millis>,
    power_hold_fired: bool,
    vol_up_at: Option<Millis>,
    vol_down_at: Option<Millis>,
    vol_up_ramp: Option<Millis>,
    vol_down_ramp: Option<Millis>,
    /// SELECT+Up/VolUp 与 SELECT+Down/VolDown 的长按亮度 ramp 起点与上次触发时刻。
    bright_up_at: Option<Millis>,
    bright_down_at: Option<Millis>,
    bright_up_ramp: Option<Millis>,
    bright_down_ramp: Option<Millis>,
    mute_fired: bool,
    ff_on: bool,
    ff_latched: bool,
    ff_latching_press: bool,
    r2_refused: bool,
    r2_last_release: Option<Millis>,
    rewinding: bool,
    /// Factory SELECT+button chords that the session's custom shortcut layer
    /// has taken over because the user moved or switched that shortcut off.
    /// Bit values match [`chord`].
    suppressed_chords: u16,
    /// Plain L2→rewind was moved or switched off in the shortcut table.
    plain_rewind_off: bool,
    /// Plain R2→fast-forward was moved or switched off in the shortcut table.
    /// Plain R2 then reaches the game instead of driving the fast-forward latch.
    plain_fast_forward_off: bool,
}

fn ramp_due(down: Option<Millis>, last: Option<Millis>, now: Millis) -> bool {
    let Some(down) = down else {
        return false;
    };
    if now.saturating_sub(down) < VOLUME_REPEAT_DELAY_MS {
        return false;
    }
    last.is_none_or(|l| now.saturating_sub(l) >= VOLUME_REPEAT_MS)
}

impl Gestures {
    pub fn new() -> Self {
        Self::default()
    }

    /// Switch SELECT into passthrough for cores (ONS) that read SELECT as a
    /// mouse modifier.  Turning it on drops any half-formed SELECT tap/chord
    /// state so the next press is delivered as a plain `GbaDown(Select)`.
    pub fn set_select_passthrough(&mut self, on: bool) {
        if self.select_passthrough == on {
            return;
        }
        if on {
            self.select = Select::Idle;
            self.chord_held = 0;
            self.bright_up_at = None;
            self.bright_down_at = None;
            self.bright_up_ramp = None;
            self.bright_down_ramp = None;
        }
        self.select_passthrough = on;
    }

    pub fn ff_latched(&self) -> bool {
        self.ff_latched
    }

    /// Tell the gesture layer which factory shortcuts are still its job.
    ///
    /// `suppressed_chords` lists physical buttons whose factory SELECT+button
    /// chord was moved to another key or switched off; those presses must no
    /// longer trigger the old action. `plain_rewind` / `plain_fast_forward`
    /// keep their factory plain L2/R2 behavior only while the Rewind /
    /// FastForward shortcuts still own those bindings.
    pub fn set_factory_shortcut_overrides(
        &mut self,
        suppressed_chords: &[Btn],
        plain_rewind: bool,
        plain_fast_forward: bool,
    ) {
        let mut mask = 0u16;
        for button in suppressed_chords {
            if let Some((bit, _)) = chord(*button) {
                mask |= bit;
            }
        }
        self.suppressed_chords = mask;
        self.plain_rewind_off = !plain_rewind;
        self.plain_fast_forward_off = !plain_fast_forward;
    }

    /// The session's custom shortcut layer consumed a SELECT+button chord.
    /// Mark SELECT as chorded so its release is swallowed instead of handing a
    /// late SELECT tap to the game.
    pub fn note_select_chord(&mut self) {
        if matches!(self.select, Select::Held { .. }) {
            self.mark_chorded();
        }
    }

    pub fn drop_ff_latch(&mut self) -> Vec<Action> {
        if !self.ff_latched {
            return Vec::new();
        }
        self.ff_clear()
    }

    pub fn feed(&mut self, ev: RawEvent, now: Millis) -> Vec<Action> {
        match ev {
            RawEvent::Down(b) => self.down(b, now),
            RawEvent::Up(b) => self.up(b, now),
        }
    }

    pub fn tick(&mut self, now: Millis) -> Vec<Action> {
        let mut out = Vec::new();
        if !self.select_passthrough && self.select_passthrough_down {
            self.select_passthrough_down = false;
            out.push(Action::GbaUp(Btn::Select));
        }
        if let Select::ReleaseDue(due) = self.select {
            if now >= due {
                self.select = Select::Idle;
                out.push(Action::GbaUp(Btn::Select));
            }
        }
        if let Select::Held {
            since,
            chorded: false,
            sent: None,
        } = self.select
        {
            if now.saturating_sub(since) >= SELECT_CHORD_MS {
                out.extend(self.hand_over_select(now));
            }
        }
        if let Some(d) = self.menu_down_at {
            if !self.menu_eject_fired && now.saturating_sub(d) >= MENU_HOLD_MS {
                self.menu_eject_fired = true;
                out.push(Action::Eject);
            }
        }
        if let Some(d) = self.power_down_at {
            if !self.power_hold_fired && now.saturating_sub(d) >= POWER_HOLD_MS {
                self.power_hold_fired = true;
                out.push(Action::PowerHold);
            }
        }
        if !self.mute_fired {
            if ramp_due(self.vol_up_at, self.vol_up_ramp, now) {
                self.vol_up_ramp = Some(now);
                out.push(Action::VolumeUp);
            }
            if ramp_due(self.vol_down_at, self.vol_down_ramp, now) {
                self.vol_down_ramp = Some(now);
                out.push(Action::VolumeDown);
            }
        }
        // SELECT 组合键的亮度长按：仅当 SELECT 仍在按住时才继续 ramp，
        // 松开 SELECT 后立刻停下（chord_held 位可能残留到方向键松开为止）。
        if matches!(self.select, Select::Held { .. }) {
            if ramp_due(self.bright_up_at, self.bright_up_ramp, now) {
                self.bright_up_ramp = Some(now);
                out.push(Action::BrightnessUp);
            }
            if ramp_due(self.bright_down_at, self.bright_down_ramp, now) {
                self.bright_down_ramp = Some(now);
                out.push(Action::BrightnessDown);
            }
        } else {
            self.bright_up_at = None;
            self.bright_down_at = None;
            self.bright_up_ramp = None;
            self.bright_down_ramp = None;
        }
        out
    }

    fn down(&mut self, b: Btn, now: Millis) -> Vec<Action> {
        if self.select_passthrough && b == Btn::Select {
            if self.select_passthrough_down {
                return Vec::new();
            }
            self.select_passthrough_down = true;
            return vec![Action::GbaDown(Btn::Select)];
        }
        if !self.select_passthrough {
            if self.chording(now) {
                if let Some((bit, action)) = chord(b) {
                    if self.suppressed_chords & bit == 0 {
                        self.mark_chorded();
                        self.chord_held |= bit;
                        // 亮度键按住不放时按 ramp 节奏继续加减，起点与首次触发在此登记。
                        match action {
                            Action::BrightnessUp => {
                                self.bright_up_at = Some(now);
                                self.bright_up_ramp = None;
                            }
                            Action::BrightnessDown => {
                                self.bright_down_at = Some(now);
                                self.bright_down_ramp = None;
                            }
                            _ => {}
                        }
                        return vec![action];
                    }
                }
            }
        }
        match b {
            Btn::Select => self.select_down(now),
            Btn::Menu => self.menu_down(now),
            Btn::Power => {
                self.power_down_at = Some(now);
                self.power_hold_fired = false;
                vec![Action::PowerPress]
            }
            Btn::Lid => vec![Action::LidClose],
            Btn::VolUp | Btn::VolDown => self.volume_press(b, now),
            Btn::L2 if !self.plain_rewind_off => self.rewind_start(),
            Btn::R2 if !self.plain_fast_forward_off => self.ff_down(now),
            _ => {
                let mut out = self.hand_over_select(now);
                out.push(Action::GbaDown(b));
                out
            }
        }
    }

    fn up(&mut self, b: Btn, now: Millis) -> Vec<Action> {
        if self.select_passthrough && b == Btn::Select {
            if !self.select_passthrough_down {
                return Vec::new();
            }
            self.select_passthrough_down = false;
            return vec![Action::GbaUp(Btn::Select)];
        }
        if let Some((bit, action)) = chord(b) {
            if self.chord_held & bit != 0 {
                self.chord_held &= !bit;
                match action {
                    Action::BrightnessUp => {
                        self.bright_up_at = None;
                        self.bright_up_ramp = None;
                    }
                    Action::BrightnessDown => {
                        self.bright_down_at = None;
                        self.bright_down_ramp = None;
                    }
                    _ => {}
                }
                return Vec::new();
            }
        }
        match b {
            Btn::Select => self.select_up(now),
            Btn::Menu => self.menu_up(),
            Btn::Power => self.power_up(),
            Btn::Lid => vec![Action::LidOpen],
            Btn::VolUp | Btn::VolDown => self.volume_release(b),
            // A binding change mid-hold still has to stop the hold it began.
            Btn::L2 if !self.plain_rewind_off || self.rewinding => self.rewind_stop(),
            Btn::R2
                if !self.plain_fast_forward_off
                    || self.ff_on
                    || self.ff_latched
                    || self.r2_refused
                    || self.ff_latching_press =>
            {
                self.ff_up(now)
            }
            _ => vec![Action::GbaUp(b)],
        }
    }

    fn chording(&self, now: Millis) -> bool {
        match self.select {
            Select::Held { since, chorded, .. } => {
                chorded || now.saturating_sub(since) < SELECT_CHORD_MS
            }
            _ => false,
        }
    }

    fn mark_chorded(&mut self) {
        if let Select::Held { chorded, .. } = &mut self.select {
            *chorded = true;
        }
    }

    fn select_down(&mut self, now: Millis) -> Vec<Action> {
        let mut out = Vec::new();
        if matches!(self.select, Select::ReleaseDue(_)) {
            out.push(Action::GbaUp(Btn::Select));
        }
        if !matches!(self.select, Select::Held { .. }) {
            self.select = Select::Held {
                since: now,
                chorded: false,
                sent: None,
            };
        }
        out
    }

    fn hand_over_select(&mut self, now: Millis) -> Vec<Action> {
        match &mut self.select {
            Select::Held {
                chorded: false,
                sent: sent @ None,
                ..
            } => {
                *sent = Some(now);
                vec![Action::GbaDown(Btn::Select)]
            }
            _ => Vec::new(),
        }
    }

    fn select_up(&mut self, now: Millis) -> Vec<Action> {
        let Select::Held { chorded, sent, .. } = std::mem::take(&mut self.select) else {
            return Vec::new();
        };
        match (sent, chorded) {
            (Some(at), _) if now.saturating_sub(at) >= SELECT_TAP_MS => {
                vec![Action::GbaUp(Btn::Select)]
            }
            (Some(at), _) => {
                self.select = Select::ReleaseDue(at + SELECT_TAP_MS);
                Vec::new()
            }
            (None, true) => Vec::new(),
            (None, false) => {
                self.select = Select::ReleaseDue(now + SELECT_TAP_MS);
                vec![Action::GbaDown(Btn::Select)]
            }
        }
    }

    fn menu_down(&mut self, now: Millis) -> Vec<Action> {
        if self.chording(now) {
            self.mark_chorded();
            self.menu_down_at = None;
            return vec![Action::GameMenu];
        }
        self.menu_down_at = Some(now);
        self.menu_eject_fired = false;
        // Emit the menu intent on the press. Shelf and overlay screens still
        // answer immediately; only a running game defers it until release so
        // the same press can become a hold-to-exit without flashing a menu.
        // Every release short of the hold still opens the menu, including the
        // band beyond the old 250 ms tap window.
        vec![Action::QuickMenu]
    }

    fn menu_up(&mut self) -> Vec<Action> {
        if self.menu_down_at.take().is_none() {
            return Vec::new();
        }
        // Releasing before the hold cancels its exit status and lets the app
        // commit a deferred in-game menu. Release after a completed hold is
        // silent because the gesture already ejected.
        match std::mem::take(&mut self.menu_eject_fired) {
            true => Vec::new(),
            false => vec![Action::MenuUp],
        }
    }

    fn power_up(&mut self) -> Vec<Action> {
        let held = self.power_hold_fired;
        self.power_down_at = None;
        self.power_hold_fired = false;
        vec![if held {
            Action::PowerOff
        } else {
            Action::PowerTap
        }]
    }

    fn volume_press(&mut self, b: Btn, now: Millis) -> Vec<Action> {
        let (mine, other, action) = match b {
            Btn::VolUp => (&mut self.vol_up_at, self.vol_down_at, Action::VolumeUp),
            _ => (&mut self.vol_down_at, self.vol_up_at, Action::VolumeDown),
        };
        *mine = Some(now);
        match b {
            Btn::VolUp => self.vol_up_ramp = None,
            _ => self.vol_down_ramp = None,
        }
        let mut out = vec![action];
        let paired = other.is_some_and(|t| now.abs_diff(t) <= MUTE_CHORD_MS);
        if paired && !self.mute_fired {
            self.mute_fired = true;
            out.push(Action::MuteToggle);
        }
        out
    }

    fn volume_release(&mut self, b: Btn) -> Vec<Action> {
        match b {
            Btn::VolUp => (self.vol_up_at, self.vol_up_ramp) = (None, None),
            _ => (self.vol_down_at, self.vol_down_ramp) = (None, None),
        }
        if self.vol_up_at.is_none() && self.vol_down_at.is_none() {
            self.mute_fired = false;
        }
        Vec::new()
    }

    fn rewind_start(&mut self) -> Vec<Action> {
        if self.rewinding {
            return Vec::new();
        }
        let mut out = Vec::new();
        out.extend(self.ff_clear());
        self.rewinding = true;
        out.push(Action::RewindStart);
        out
    }

    fn rewind_stop(&mut self) -> Vec<Action> {
        if !self.rewinding {
            return Vec::new();
        }
        self.rewinding = false;
        vec![Action::RewindStop]
    }

    fn ff_down(&mut self, now: Millis) -> Vec<Action> {
        if self.rewinding {
            self.r2_refused = true;
            return Vec::new();
        }
        if self.ff_latched {
            self.ff_latching_press = false;
        } else {
            let double = self
                .r2_last_release
                .is_some_and(|rel| now.saturating_sub(rel) <= FF_DOUBLE_TAP_MS);
            self.ff_latched = double;
            self.ff_latching_press = double;
        }
        if self.ff_on {
            return Vec::new();
        }
        self.ff_on = true;
        vec![Action::FfStart]
    }

    fn ff_up(&mut self, now: Millis) -> Vec<Action> {
        if std::mem::take(&mut self.r2_refused) {
            return Vec::new();
        }
        self.r2_last_release = Some(now);
        if self.ff_latching_press {
            self.ff_latching_press = false;
            return Vec::new();
        }
        self.ff_clear()
    }

    fn ff_clear(&mut self) -> Vec<Action> {
        self.ff_latched = false;
        self.ff_latching_press = false;
        if !self.ff_on {
            return Vec::new();
        }
        self.ff_on = false;
        vec![Action::FfStop]
    }
}

fn chord(b: Btn) -> Option<(u16, Action)> {
    Some(match b {
        Btn::Up => (1, Action::BrightnessUp),
        Btn::Down => (2, Action::BrightnessDown),
        Btn::Left => (4, Action::BlueLightDown),
        Btn::Right => (8, Action::BlueLightUp),
        Btn::L1 => (16, Action::LoadState),
        Btn::R1 => (32, Action::SaveState),
        Btn::Y => (64, Action::ColourCorrectionToggle),
        Btn::L2 => (128, Action::PalettePrev),
        Btn::R2 => (256, Action::PaletteNext),
        Btn::A => (512, Action::ShaderNext),
        Btn::B => (1024, Action::ShaderPrev),
        // 整屏截图：出厂表里 SELECT+X 是最后一格空位（其余十二个和弦见上）。
        Btn::X => (8192, Action::Screenshot),
        Btn::VolUp => (2048, Action::BrightnessUp),
        Btn::VolDown => (4096, Action::BrightnessDown),
        _ => return None,
    })
}
