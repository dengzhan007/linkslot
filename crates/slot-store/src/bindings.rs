use std::path::Path;

use crate::atomic::atomic_write;
use crate::Platform;

const CONTROLS_FILE: &str = "controls.txt";
const CAROUSEL_FILE: &str = "carousel.txt";
const SHORTCUTS_FILE: &str = "shortcuts.txt";

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Device {
    Up,
    Down,
    Left,
    Right,
    A,
    B,
    X,
    Y,
    L1,
    R1,
    L2,
    R2,
    Select,
    Start,
}

impl Device {
    pub fn leads(self) -> bool {
        matches!(self, Device::Select | Device::Start)
    }

    pub const ALL: [Device; 14] = [
        Device::Up,
        Device::Down,
        Device::Left,
        Device::Right,
        Device::A,
        Device::B,
        Device::X,
        Device::Y,
        Device::L1,
        Device::R1,
        Device::L2,
        Device::R2,
        Device::Select,
        Device::Start,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Device::Up => "up",
            Device::Down => "down",
            Device::Left => "left",
            Device::Right => "right",
            Device::A => "a",
            Device::B => "b",
            Device::X => "x",
            Device::Y => "y",
            Device::L1 => "l1",
            Device::R1 => "r1",
            Device::L2 => "l2",
            Device::R2 => "r2",
            Device::Select => "select",
            Device::Start => "start",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Device::Up => "UP",
            Device::Down => "DOWN",
            Device::Left => "LEFT",
            Device::Right => "RIGHT",
            Device::A => "A",
            Device::B => "B",
            Device::X => "X",
            Device::Y => "Y",
            Device::L1 => "L1",
            Device::R1 => "R1",
            Device::L2 => "L2",
            Device::R2 => "R2",
            Device::Select => "SELECT",
            Device::Start => "START",
        }
    }

    fn parse(key: &str) -> Option<Device> {
        Device::ALL
            .into_iter()
            .find(|d| d.key().eq_ignore_ascii_case(key.trim()))
    }
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Modifier {
    Select,
    Menu,
    Button(Device),
}

impl Modifier {
    fn key(self) -> &'static str {
        match self {
            Modifier::Select => "select",
            Modifier::Menu => "menu",
            Modifier::Button(d) => d.key(),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Modifier::Select => "SEL",
            Modifier::Menu => "MENU",
            Modifier::Button(d) => d.label(),
        }
    }
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct Binding {
    pub modifier: Option<Modifier>,
    pub button: Device,
}

impl Binding {
    pub fn plain(button: Device) -> Option<Binding> {
        Some(Binding {
            modifier: None,
            button,
        })
    }

    pub fn with(modifier: Modifier, button: Device) -> Option<Binding> {
        Some(Binding {
            modifier: Some(modifier),
            button,
        })
    }

    pub fn pair(first: Device, second: Device) -> Option<Binding> {
        match (first, second) {
            _ if first == second => Binding::plain(first),
            (Device::Select, other) | (other, Device::Select) => {
                Binding::with(Modifier::Select, other)
            }
            (Device::Start, other) | (other, Device::Start) => {
                Binding::with(Modifier::Button(Device::Start), other)
            }
            _ if (first as usize) < (second as usize) => {
                Binding::with(Modifier::Button(first), second)
            }
            _ => Binding::with(Modifier::Button(second), first),
        }
    }

    pub fn text(binding: Option<Binding>) -> String {
        match binding {
            None => "NONE".to_string(),
            Some(Binding {
                modifier: None,
                button,
            }) => button.label().to_string(),
            Some(Binding {
                modifier: Some(m),
                button,
            }) => format!("{}+{}", m.label(), button.label()),
        }
    }

    fn key(binding: Option<Binding>) -> String {
        match binding {
            None => "none".to_string(),
            Some(Binding {
                modifier: None,
                button,
            }) => button.key().to_string(),
            Some(Binding {
                modifier: Some(m),
                button,
            }) => format!("{}+{}", m.key(), button.key()),
        }
    }

    fn parse(value: &str) -> Option<Option<Binding>> {
        let value = value.trim();
        if value.eq_ignore_ascii_case("none") {
            return Some(None);
        }
        let Some((m, b)) = value.split_once('+') else {
            return Some(Binding::plain(Device::parse(value)?));
        };
        let button = Device::parse(b)?;
        if m.trim().eq_ignore_ascii_case(Modifier::Menu.key()) {
            return Some(Binding::with(Modifier::Menu, button));
        }
        Some(Binding::pair(Device::parse(m)?, button))
    }
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum GameButton {
    Up,
    Down,
    Left,
    Right,
    A,
    B,
    Select,
    Start,
    L,
    R,
    /// Face buttons only the Super Famicom pad has (kept out of `ALL`: the
    /// Advance's key screen must not grow two rows it cannot use).
    X,
    Y,
    TurboA,
    TurboB,
}

impl GameButton {
    pub const ALL: [GameButton; 12] = [
        GameButton::Up,
        GameButton::Down,
        GameButton::Left,
        GameButton::Right,
        GameButton::A,
        GameButton::B,
        GameButton::Select,
        GameButton::Start,
        GameButton::L,
        GameButton::R,
        GameButton::TurboA,
        GameButton::TurboB,
    ];

    /// Every button `controls.txt` can carry: [`ALL`] plus the Super Famicom
    /// and Mega Drive's X/Y.  Enum order, so X/Y are matched before the turbo
    /// rows that share their device by default.
    ///
    /// This is deliberately wider than [`GameButton::ALL`]: the Advance's key
    /// screen shows the twelve rows in `ALL`, while a machine with real X/Y
    /// (SFC / MD) can still be remapped by editing the file.
    pub const CONFIGURED: [GameButton; 14] = [
        GameButton::Up,
        GameButton::Down,
        GameButton::Left,
        GameButton::Right,
        GameButton::A,
        GameButton::B,
        GameButton::Select,
        GameButton::Start,
        GameButton::L,
        GameButton::R,
        GameButton::X,
        GameButton::Y,
        GameButton::TurboA,
        GameButton::TurboB,
    ];

    const GAME_BOY: [GameButton; 10] = [
        GameButton::Up,
        GameButton::Down,
        GameButton::Left,
        GameButton::Right,
        GameButton::A,
        GameButton::B,
        GameButton::Select,
        GameButton::Start,
        GameButton::TurboA,
        GameButton::TurboB,
    ];

    const SFC: [GameButton; 12] = [
        GameButton::Up,
        GameButton::Down,
        GameButton::Left,
        GameButton::Right,
        GameButton::A,
        GameButton::B,
        GameButton::X,
        GameButton::Y,
        GameButton::L,
        GameButton::R,
        GameButton::Start,
        GameButton::Select,
    ];

    pub fn of(platform: Platform) -> &'static [GameButton] {
        match platform {
            Platform::Gba | Platform::Ons => &GameButton::ALL,
            // GAME_BOY is exactly the ten buttons a Famicom pad has.
            Platform::Gb | Platform::Gbc | Platform::Fc => &GameButton::GAME_BOY,
            Platform::Sfc | Platform::Md => &GameButton::SFC,
            // TODO(phase 5): FBNeo 的街机面板是 4 键 / 6 键，具体排布要看柜子
            // 与核心的 retropad 映射。先沿用 MD 的六键布局，至少能让手柄映射
            // 页面画出完整的按键表。
            Platform::Arcade | Platform::Neogeo => &GameButton::SFC,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            GameButton::Up => "Up",
            GameButton::Down => "Down",
            GameButton::Left => "Left",
            GameButton::Right => "Right",
            GameButton::A => "A Button",
            GameButton::B => "B Button",
            GameButton::Select => "Select",
            GameButton::Start => "Start",
            GameButton::L => "L Button",
            GameButton::R => "R Button",
            GameButton::X => "X Button",
            GameButton::Y => "Y Button",
            GameButton::TurboA => "Turbo A",
            GameButton::TurboB => "Turbo B",
        }
    }

    fn key(self) -> &'static str {
        match self {
            GameButton::Up => "up",
            GameButton::Down => "down",
            GameButton::Left => "left",
            GameButton::Right => "right",
            GameButton::A => "a",
            GameButton::B => "b",
            GameButton::Select => "select",
            GameButton::Start => "start",
            GameButton::L => "l",
            GameButton::R => "r",
            GameButton::X => "x",
            GameButton::Y => "y",
            GameButton::TurboA => "turbo_a",
            GameButton::TurboB => "turbo_b",
        }
    }

    fn default_device(self) -> Device {
        match self {
            GameButton::Up => Device::Up,
            GameButton::Down => Device::Down,
            GameButton::Left => Device::Left,
            GameButton::Right => Device::Right,
            GameButton::A => Device::A,
            GameButton::B => Device::B,
            GameButton::Select => Device::Select,
            GameButton::Start => Device::Start,
            GameButton::L => Device::L1,
            GameButton::R => Device::R1,
            GameButton::X => Device::X,
            GameButton::Y => Device::Y,
            GameButton::TurboA => Device::X,
            GameButton::TurboB => Device::Y,
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Shortcut {
    SaveState,
    LoadState,
    BrightnessUp,
    BrightnessDown,
    BlueLightDown,
    BlueLightUp,
    ColorCorrection,
    PaletteBack,
    PaletteNext,
    ShaderNext,
    ShaderBack,
    FastForward,
    Rewind,
    /// 整屏截图（`SELECT+X`）。
    Screenshot,
}

impl Shortcut {
    pub const ALL: [Shortcut; 14] = [
        Shortcut::SaveState,
        Shortcut::LoadState,
        Shortcut::BrightnessUp,
        Shortcut::BrightnessDown,
        Shortcut::BlueLightDown,
        Shortcut::BlueLightUp,
        Shortcut::ColorCorrection,
        Shortcut::PaletteBack,
        Shortcut::PaletteNext,
        Shortcut::ShaderNext,
        Shortcut::ShaderBack,
        Shortcut::FastForward,
        Shortcut::Rewind,
        Shortcut::Screenshot,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Shortcut::SaveState => "Save State",
            Shortcut::LoadState => "Load State",
            Shortcut::BrightnessUp => "Brightness Up",
            Shortcut::BrightnessDown => "Brightness Down",
            Shortcut::BlueLightDown => "Blue Light Down",
            Shortcut::BlueLightUp => "Blue Light Up",
            Shortcut::ColorCorrection => "Color Correction",
            Shortcut::PaletteBack => "Palette Back",
            Shortcut::PaletteNext => "Palette Next",
            Shortcut::ShaderNext => "Shader Next",
            Shortcut::ShaderBack => "Shader Back",
            Shortcut::FastForward => "Fast Forward",
            Shortcut::Rewind => "Rewind",
            Shortcut::Screenshot => "Screenshot",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Shortcut::SaveState => "save_state",
            Shortcut::LoadState => "load_state",
            Shortcut::BrightnessUp => "brightness_up",
            Shortcut::BrightnessDown => "brightness_down",
            Shortcut::BlueLightDown => "blue_light_down",
            Shortcut::BlueLightUp => "blue_light_up",
            Shortcut::ColorCorrection => "color_correction",
            Shortcut::PaletteBack => "palette_back",
            Shortcut::PaletteNext => "palette_next",
            Shortcut::ShaderNext => "shader_next",
            Shortcut::ShaderBack => "shader_back",
            Shortcut::FastForward => "fast_forward",
            Shortcut::Rewind => "rewind",
            Shortcut::Screenshot => "screenshot",
        }
    }

    fn default_binding(self) -> Option<Binding> {
        let select = |b| Binding::with(Modifier::Select, b);
        match self {
            Shortcut::SaveState => select(Device::R1),
            Shortcut::LoadState => select(Device::L1),
            Shortcut::BrightnessUp => select(Device::Up),
            Shortcut::BrightnessDown => select(Device::Down),
            Shortcut::BlueLightDown => select(Device::Left),
            Shortcut::BlueLightUp => select(Device::Right),
            Shortcut::ColorCorrection => select(Device::Y),
            Shortcut::PaletteBack => select(Device::L2),
            Shortcut::PaletteNext => select(Device::R2),
            Shortcut::ShaderNext => select(Device::A),
            Shortcut::ShaderBack => select(Device::B),
            Shortcut::FastForward => Binding::plain(Device::R2),
            Shortcut::Rewind => Binding::plain(Device::L2),
            // SELECT+X is the one chord the thirteen existing shortcuts leave free.
            Shortcut::Screenshot => select(Device::X),
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// How many per-platform maps a [`Controls`] carries: one per `Platform`.
pub const PLATFORM_MAPS: usize = 9;

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct Controls {
    /// The fallback map: used by any platform without its own entry.
    game: [Option<Binding>; 14],
    /// Per-platform overrides, indexed by `Platform::index()`.
    platform: [[Option<Binding>; 14]; PLATFORM_MAPS],
    /// Which platform slots carry an override.  An override can legitimately
    /// equal the default map, so presence needs its own flag.
    custom: [bool; PLATFORM_MAPS],
}

impl Default for Controls {
    fn default() -> Self {
        let mut game: [Option<Binding>; 14] = [None; 14];
        for button in GameButton::ALL {
            game[button.index()] = Binding::plain(button.default_device());
        }
        // X/Y are SFC-only defaults (kept out of `ALL` so the Advance's key
        // screen keeps its twelve rows).
        game[GameButton::X.index()] = Binding::plain(GameButton::X.default_device());
        game[GameButton::Y.index()] = Binding::plain(GameButton::Y.default_device());
        Controls {
            game,
            platform: [[None; 14]; PLATFORM_MAPS],
            custom: [false; PLATFORM_MAPS],
        }
    }
}

impl Controls {
    /// The fallback binding (the map a platform uses when it has no override).
    pub fn game(&self, button: GameButton) -> Option<Binding> {
        self.game[button.index()]
    }

    pub fn set_game(&mut self, button: GameButton, binding: Option<Binding>) {
        self.game[button.index()] = binding;
    }

    /// The binding a platform's games actually use.
    pub fn game_for(&self, platform: Platform, button: GameButton) -> Option<Binding> {
        let at = platform.index();
        if self.custom[at] {
            self.platform[at][button.index()]
        } else {
            self.game[button.index()]
        }
    }

    /// Write one button: `Some(platform)` edits that platform's override,
    /// `None` edits the fallback map.
    pub fn set_game_for(
        &mut self,
        platform: Option<Platform>,
        button: GameButton,
        binding: Option<Binding>,
    ) {
        match platform {
            Some(platform) => {
                let at = platform.index();
                self.platform[at][button.index()] = binding;
                self.custom[at] = true;
            }
            None => self.set_game(button, binding),
        }
    }

    /// Start a platform's override from the fallback map, so editing one button
    /// does not reset the other thirteen.  No-op once the platform has one.
    pub fn seed_platform(&mut self, platform: Platform) {
        let at = platform.index();
        if !self.custom[at] {
            self.platform[at] = self.game;
            self.custom[at] = true;
        }
    }

    /// Drop a platform's override, putting it back on the fallback map.
    pub fn clear_platform(&mut self, platform: Platform) {
        let at = platform.index();
        self.custom[at] = false;
        self.platform[at] = [None; 14];
    }

    /// Whether a platform carries its own map.
    pub fn platform_custom(&self, platform: Platform) -> bool {
        self.custom[platform.index()]
    }

    /// The fallback map on its own: a machine override must not reach the
    /// menus, so outside a running game the input layer uses this.
    pub fn fallback_only(&self) -> Controls {
        Controls {
            game: self.game,
            platform: [[None; 14]; PLATFORM_MAPS],
            custom: [false; PLATFORM_MAPS],
        }
    }

    /// The map resolved for one platform, shaped like a [`Controls`] so the
    /// input layer can keep its "is this the default map?" fast path.
    pub fn effective(&self, platform: Platform) -> Controls {
        let at = platform.index();
        let game = if self.custom[at] {
            self.platform[at]
        } else {
            self.game
        };
        Controls {
            game,
            platform: [[None; 14]; PLATFORM_MAPS],
            custom: [false; PLATFORM_MAPS],
        }
    }

    fn text(&self) -> String {
        let mut out: String = GameButton::CONFIGURED
            .iter()
            .map(|g| format!("{}={}\n", g.key(), Binding::key(self.game(*g))))
            .collect();
        for platform in Platform::ALL {
            let at = platform.index();
            if !self.custom[at] {
                continue;
            }
            out.push_str(&format!("\n[{}]\n", platform.dir_name()));
            for button in GameButton::CONFIGURED {
                out.push_str(&format!(
                    "{}={}\n",
                    button.key(),
                    Binding::key(self.platform[at][button.index()])
                ));
            }
        }
        out
    }

    fn parse(text: &str) -> Controls {
        enum Section {
            Fallback,
            Platform(Platform),
            /// An unknown `[name]`: ignore its lines instead of leaking them
            /// into the fallback map.
            Unknown,
        }
        let mut c = Controls::default();
        let mut section = Section::Fallback;
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                section = match Platform::ALL
                    .iter()
                    .copied()
                    .find(|platform| platform.dir_name().eq_ignore_ascii_case(name.trim()))
                {
                    Some(platform) => {
                        c.seed_platform(platform);
                        Section::Platform(platform)
                    }
                    None => Section::Unknown,
                };
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let game = GameButton::CONFIGURED
                .into_iter()
                .find(|g| g.key().eq_ignore_ascii_case(key.trim()));
            let (Some(game), Some(binding)) = (game, Binding::parse(value)) else {
                continue;
            };
            match section {
                Section::Fallback => c.set_game(game, binding),
                Section::Platform(platform) => c.set_game_for(Some(platform), game, binding),
                Section::Unknown => {}
            }
        }
        c
    }
}

#[cfg(test)]
mod per_platform_tests {
    use super::*;

    #[test]
    fn a_platform_override_only_affects_that_platform() {
        let mut controls = Controls::default();
        controls.seed_platform(Platform::Gba);
        controls.set_game_for(Some(Platform::Gba), GameButton::A, Binding::plain(Device::Y));

        assert_eq!(
            controls.game_for(Platform::Gba, GameButton::A),
            Binding::plain(Device::Y)
        );
        assert_eq!(
            controls.game_for(Platform::Fc, GameButton::A),
            Controls::default().game(GameButton::A),
            "another platform picked up the GBA override"
        );
        // The other GBA buttons keep the fallback map.
        assert_eq!(
            controls.game_for(Platform::Gba, GameButton::B),
            Controls::default().game(GameButton::B)
        );
    }

    #[test]
    fn a_platform_section_round_trips_and_legacy_text_still_parses() {
        let mut controls = Controls::default();
        controls.seed_platform(Platform::Sfc);
        controls.set_game_for(Some(Platform::Sfc), GameButton::X, Binding::plain(Device::L1));
        let text = controls.text();
        assert!(text.contains("[SFC]"), "the platform section is missing:\n{text}");

        let parsed = Controls::parse(&text);
        assert_eq!(parsed, controls);
        assert!(parsed.platform_custom(Platform::Sfc));

        // The pre-per-platform file (plain `key=binding` lines) still loads into
        // the fallback map.
        let legacy = Controls::parse("a=b\nup=down\n");
        assert_eq!(legacy.game(GameButton::A), Binding::plain(Device::B));
        assert_eq!(legacy.game(GameButton::Up), Binding::plain(Device::Down));
        assert!(!legacy.platform_custom(Platform::Gba));
    }

    #[test]
    fn clearing_a_platform_returns_it_to_the_fallback() {
        let mut controls = Controls::default();
        controls.seed_platform(Platform::Gb);
        controls.set_game_for(Some(Platform::Gb), GameButton::A, Binding::plain(Device::X));
        controls.clear_platform(Platform::Gb);
        assert!(!controls.platform_custom(Platform::Gb));
        assert_eq!(
            controls.game_for(Platform::Gb, GameButton::A),
            Controls::default().game(GameButton::A)
        );
    }

    #[test]
    fn the_fallback_map_ignores_every_machine_override() {
        let mut controls = Controls::default();
        controls.seed_platform(Platform::Gba);
        controls.set_game_for(Some(Platform::Gba), GameButton::A, Binding::plain(Device::Y));

        // Outside a running game the input layer resolves the fallback map, so a
        // GBA override must not leak into the menus.
        let menu = controls.fallback_only();
        assert_eq!(menu.game(GameButton::A), Controls::default().game(GameButton::A));
        assert_eq!(
            menu,
            Controls::default(),
            "the fallback map carried a machine override"
        );
        assert!(!menu.platform_custom(Platform::Gba));
    }

    #[test]
    fn the_effective_map_of_an_untouched_platform_is_the_default_map() {
        let mut controls = Controls::default();
        controls.seed_platform(Platform::Md);
        controls.set_game_for(Some(Platform::Md), GameButton::A, Binding::plain(Device::X));
        assert_eq!(
            controls.effective(Platform::Gba),
            Controls::default(),
            "an untouched platform must keep the input layer's identity path"
        );
        assert_ne!(controls.effective(Platform::Md), Controls::default());
    }
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct ShortcutKeys {
    keys: [Option<Binding>; 14],
}

impl Default for ShortcutKeys {
    fn default() -> Self {
        ShortcutKeys {
            keys: Shortcut::ALL.map(Shortcut::default_binding),
        }
    }
}

impl ShortcutKeys {
    pub fn get(&self, shortcut: Shortcut) -> Option<Binding> {
        self.keys[shortcut.index()]
    }

    pub fn set(&mut self, shortcut: Shortcut, binding: Option<Binding>) {
        self.keys[shortcut.index()] = binding;
    }
}

pub fn read_shortcuts(root: &Path) -> ShortcutKeys {
    read_shortcuts_file(&root.join(crate::config::LINKSLOT_DIR).join(SHORTCUTS_FILE))
}

pub fn write_shortcuts(root: &Path, keys: &ShortcutKeys) -> std::io::Result<()> {
    write_shortcuts_file(&root.join(crate::config::LINKSLOT_DIR).join(SHORTCUTS_FILE), keys)
}

pub(crate) fn read_shortcuts_file(path: &Path) -> ShortcutKeys {
    let mut keys = ShortcutKeys::default();
    let Ok(text) = std::fs::read_to_string(path) else {
        return keys;
    };
    for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
        let shortcut = Shortcut::ALL
            .into_iter()
            .find(|s| s.key().eq_ignore_ascii_case(key.trim()));
        if let (Some(shortcut), Some(binding)) = (shortcut, Binding::parse(value)) {
            keys.set(shortcut, binding);
        }
    }
    keys
}

pub(crate) fn write_shortcuts_file(path: &Path, keys: &ShortcutKeys) -> std::io::Result<()> {
    let text: String = Shortcut::ALL
        .iter()
        .map(|s| format!("{}={}\n", s.key(), Binding::key(keys.get(*s))))
        .collect();
    write(path, &text)
}

fn write(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    atomic_write(path, text.as_bytes())
}

pub fn read_controls(root: &Path) -> Controls {
    read_controls_file(&root.join(crate::config::LINKSLOT_DIR).join(CONTROLS_FILE))
}

pub fn write_controls(root: &Path, c: &Controls) -> std::io::Result<()> {
    write_controls_file(&root.join(crate::config::LINKSLOT_DIR).join(CONTROLS_FILE), c)
}

pub(crate) fn read_controls_file(path: &Path) -> Controls {
    std::fs::read_to_string(path).map_or_else(|_| Controls::default(), |text| Controls::parse(&text))
}

pub(crate) fn write_controls_file(path: &Path, c: &Controls) -> std::io::Result<()> {
    write(path, &c.text())
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum CarouselAction {
    PreviousShelf,
    NextShelf,
    Favorite,
    /// Jump straight to the Favorites rack (not a toggle: the shelf already has
    /// `Favorite` for that).
    Favorites,
}

impl CarouselAction {
    pub const ALL: [CarouselAction; 4] = [
        CarouselAction::PreviousShelf,
        CarouselAction::NextShelf,
        CarouselAction::Favorite,
        CarouselAction::Favorites,
    ];

    pub fn label(self) -> &'static str {
        match self {
            CarouselAction::PreviousShelf => "Previous Shelf",
            CarouselAction::NextShelf => "Next Shelf",
            CarouselAction::Favorite => "Favorite",
            CarouselAction::Favorites => "Jump to Favorites",
        }
    }

    fn key(self) -> &'static str {
        match self {
            CarouselAction::PreviousShelf => "previous_shelf",
            CarouselAction::NextShelf => "next_shelf",
            CarouselAction::Favorite => "favorite",
            CarouselAction::Favorites => "favorites",
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct CarouselKeys {
    keys: [Option<Binding>; 4],
}

impl Default for CarouselKeys {
    fn default() -> Self {
        CarouselKeys {
            keys: [
                Binding::plain(Device::L1),
                Binding::plain(Device::R1),
                Binding::plain(Device::Y),
                Binding::plain(Device::L2),
            ],
        }
    }
}

impl CarouselKeys {
    pub fn get(&self, action: CarouselAction) -> Option<Binding> {
        self.keys[action.index()]
    }

    pub fn set(&mut self, action: CarouselAction, binding: Option<Binding>) {
        self.keys[action.index()] = binding;
    }
}

pub fn read_carousel(root: &Path) -> CarouselKeys {
    let mut keys = CarouselKeys::default();
    let Ok(text) = std::fs::read_to_string(root.join(crate::config::LINKSLOT_DIR).join(CAROUSEL_FILE)) else {
        return keys;
    };
    for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
        let action = CarouselAction::ALL
            .into_iter()
            .find(|a| a.key().eq_ignore_ascii_case(key.trim()));
        if let (Some(action), Some(binding)) = (action, Binding::parse(value)) {
            keys.set(action, binding);
        }
    }
    keys
}

pub fn write_carousel(root: &Path, keys: &CarouselKeys) -> std::io::Result<()> {
    let text: String = CarouselAction::ALL
        .iter()
        .map(|a| format!("{}={}\n", a.key(), Binding::key(keys.get(*a))))
        .collect();
    write(&root.join(crate::config::LINKSLOT_DIR).join(CAROUSEL_FILE), &text)
}
