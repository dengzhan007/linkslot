use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use slot_model::{CpuPerformanceMode, MachineId, MACHINES};

use crate::atomic::atomic_write;
use crate::gb_palette::GbPalette;
use crate::Platform;

/// 亮度：0 = 关背光，1..=19 有效（共 20 档）。
///
/// 老卡存的是 0..=9 的刻度，读盘时按 [`OLD_BRIGHTNESS_MAX`] 换算（见
/// [`rescale_brightness`]），不需要玩家手动重调。
pub const BRIGHTNESS_MIN: u8 = 1;
pub const BRIGHTNESS_MAX: u8 = 19;
/// 改 20 档之前的状态文件用的刻度上限。
pub const OLD_BRIGHTNESS_MAX: u8 = 9;
pub const BLUE_LIGHT_MAX: u8 = 9;
pub const VOLUME_MAX: u8 = 100;
pub const BGM_VOLUME_MAX: u8 = 10;

/// 把老状态文件的 0..=9 亮度换算到 0..=[`BRIGHTNESS_MAX`]：0 仍是 0（关背光），
/// 其余按比例铺开，保证升级后屏幕亮度不会突然掉一半。
pub fn rescale_brightness(level: u8) -> u8 {
    if level == 0 {
        return 0;
    }
    let old = u32::from(level.min(OLD_BRIGHTNESS_MAX) - 1);
    let old_span = u32::from(OLD_BRIGHTNESS_MAX - 1);
    let new_span = u32::from(BRIGHTNESS_MAX - 1);
    let scaled = (old * new_span + old_span / 2) / old_span;
    (1 + scaled as u8).min(BRIGHTNESS_MAX)
}

pub const UTC_OFFSET_MIN: i16 = -720;
pub const UTC_OFFSET_MAX: i16 = 840;

pub const FF_SPEEDS: [u8; 5] = [0, 2, 3, 4, 6];

pub const FF_SPEED_DEFAULT: u8 = 6;

pub const RECENTS_MAX: usize = 10;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Recent {
    pub platform: Platform,
    pub stem: String,
}

/// Which automatic resume-state behaviour a switch controls.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum ResumeKind {
    /// Load `resume.state` when a cart is inserted.
    Load,
    /// Write `resume.state` on autosave / lid / power / eject.
    Save,
}

/// Software D-pad crosstalk guard for short-pivot handheld D-pads (e.g. RG34XX).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DpadGuardMode {
    #[default]
    Off,
    DebounceLight,
    DebounceStrong,
    FourWayFirst,
    FourWayLast,
}

impl DpadGuardMode {
    pub fn as_str(self) -> &'static str {
        match self {
            DpadGuardMode::Off => "off",
            DpadGuardMode::DebounceLight => "debounce_light",
            DpadGuardMode::DebounceStrong => "debounce_strong",
            DpadGuardMode::FourWayFirst => "4way_first",
            DpadGuardMode::FourWayLast => "4way_last",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" | "0" | "false" => Some(DpadGuardMode::Off),
            "debounce_light" | "debounce" | "8way_debounce" | "light" => {
                Some(DpadGuardMode::DebounceLight)
            }
            "debounce_strong" | "strong" => Some(DpadGuardMode::DebounceStrong),
            "4way_first" | "sticky" => Some(DpadGuardMode::FourWayFirst),
            "4way_last" | "latest" => Some(DpadGuardMode::FourWayLast),
            _ => None,
        }
    }

    pub fn cycle(self, right: bool) -> Self {
        const ORDER: [DpadGuardMode; 5] = [
            DpadGuardMode::Off,
            DpadGuardMode::DebounceLight,
            DpadGuardMode::DebounceStrong,
            DpadGuardMode::FourWayFirst,
            DpadGuardMode::FourWayLast,
        ];
        let idx = ORDER.iter().position(|&m| m == self).unwrap_or(0);
        let next = if right {
            (idx + 1) % ORDER.len()
        } else {
            (idx + ORDER.len() - 1) % ORDER.len()
        };
        ORDER[next]
    }
}

/// Playback mode for shelf background music (`<root>/BGM/`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BgmPlayMode {
    #[default]
    FolderLoop,
    SingleLoop,
    Shuffle,
}

impl BgmPlayMode {
    pub fn as_str(self) -> &'static str {
        match self {
            BgmPlayMode::FolderLoop => "folder",
            BgmPlayMode::SingleLoop => "single",
            BgmPlayMode::Shuffle => "shuffle",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "folder" | "folder_loop" | "list" | "all" => Some(BgmPlayMode::FolderLoop),
            "single" | "single_loop" | "one" => Some(BgmPlayMode::SingleLoop),
            "shuffle" | "random" => Some(BgmPlayMode::Shuffle),
            _ => None,
        }
    }

    pub fn cycle(self, right: bool) -> Self {
        const ORDER: [BgmPlayMode; 3] = [
            BgmPlayMode::FolderLoop,
            BgmPlayMode::SingleLoop,
            BgmPlayMode::Shuffle,
        ];
        let idx = ORDER.iter().position(|&m| m == self).unwrap_or(0);
        let next = if right {
            (idx + 1) % ORDER.len()
        } else {
            (idx + ORDER.len() - 1) % ORDER.len()
        };
        ORDER[next]
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Blending {
    #[default]
    Off,
    Mix,
    Ghosting,
}

impl Blending {
    pub fn name(self) -> &'static str {
        match self {
            Blending::Off => "off",
            Blending::Mix => "mix",
            Blending::Ghosting => "ghosting",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        [Blending::Off, Blending::Mix, Blending::Ghosting]
            .into_iter()
            .find(|m| m.name() == name)
    }

    pub fn step(self, right: bool) -> Self {
        let all = [Blending::Off, Blending::Mix, Blending::Ghosting];
        let at = all.iter().position(|&m| m == self).unwrap_or(0);
        all[if right {
            (at + 1) % all.len()
        } else {
            (at + all.len() - 1) % all.len()
        }]
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SlotState {
    pub show_rom_title: bool,
    pub fallback_cover: bool,
    /// 竖屏（TATE）街机板：画面朝哪边转。`false` = 正转（反时针 90°…见前端）。
    pub tate_flip: bool,
    pub show_recents: bool,
    pub lid_minutes: u8,
    pub button_layout: ButtonLayout,
    pub cart: Option<String>,
    pub cart_platform: Option<Platform>,
    pub brightness: u8,
    pub blue_light: u8,
    pub volume: u8,
    pub volume_hp: u8,
    /// Bluetooth headset level, independent of the speaker and wired-jack
    /// levels so pairing a headset never inherits or overwrites their volume.
    pub volume_bt: u8,
    pub muted: bool,
    pub muted_hp: bool,
    pub muted_bt: bool,
    pub clock_set: bool,
    pub utc_offset_min: i16,
    pub rumble: bool,
    pub ff_speed: u8,
    pub ff_sound: bool,
    pub colour_correction: bool,
    pub shader_gba: Shader,
    pub shader_gb: Shader,
    /// 帧混合：GBA 单独一档，其余共用 GB 一档（与着色器分桶一致）。
    pub blending_gba: Blending,
    pub blending_gb: Blending,
    /// Per-platform "load resume.state on insert" switches.
    ///
    /// Presence means "the player set this machine explicitly"; absence means
    /// "follow [`SlotState::resume_load_default`]". 键是稳定机种 id，所以新增机种
    /// 只需要加表项，不会再出现"读不回来的 key"。
    pub resume_load: BTreeMap<MachineId, bool>,
    /// Per-platform "automatically save resume.state" switches.
    pub resume_save: BTreeMap<MachineId, bool>,
    /// The global default the platforms without their own switch follow.
    pub resume_load_default: bool,
    pub resume_save_default: bool,
    /// Per-platform X / Y turbo switches.  Absence means off: the switch is
    /// deliberately sparse so a platform that was never touched keeps its
    /// factory default (no turbo) and the state file only grows when the
    /// player turns one on.
    pub turbo_platform: BTreeMap<MachineId, bool>,
    pub rewind: bool,
    pub gb_palettes: bool,
    pub gb_palette: GbPalette,
    /// Screen overlays chosen from `Overlay/<machine>/*.png`, by file name;
    /// `None` means 无. An empty name is the legacy "on" (first file).
    pub fc_mask: Option<String>,
    pub gb_mask: Option<String>,
    pub gbc_mask: Option<String>,
    pub sfc_mask: Option<String>,
    /// The Advance and Mega Drive rows added once the Web page could upload a
    /// mask per machine; cards without the lines read as 无.
    pub gba_mask: Option<String>,
    pub md_mask: Option<String>,
    /// 街机 / NeoGeo 的遮罩：只在装了街机平台包时才有可选项，卡片没这两行读作 无。
    pub arcade_mask: Option<String>,
    pub neogeo_mask: Option<String>,
    pub recents: Vec<Recent>,
    pub favorites: Vec<Recent>,
    pub shelf: Option<String>,
    pub shelf_cart: Option<Recent>,
    /// Whether the shelf was in folder browsing mode.
    pub folder_mode: bool,
    /// The browsed folder.  Folder mode writes a real subdirectory such as
    /// `Some("动作")`; `None` and `Some("")` are legacy "全部" / 根目录 states
    /// and restore to the platform's first real folder.
    pub folder_path: Option<String>,
    /// What the cartridge-transfer room sends: 0 = cart only, 1 = saves only,
    /// 2 = cart and saves.  Kept here so the choice survives a restart; an old
    /// card without the line reads as 0 (cart only), which is what every
    /// previous build did.
    pub transfer_content: u8,
    /// 系统设置：游戏内长按电源键直接保存并关机（不弹电源菜单）。默认开启，旧卡无此行读作开；显式保存的关仍保留。
    pub power_hold_off: bool,
    /// 游戏设置：打开 GBA 卡带时是否播放 GBA BIOS 开机动画（默认开）。
    pub gba_bios_intro: bool,
    pub dpad_guard: DpadGuardMode,
    pub bgm_enabled: bool,
    pub bgm_mode: BgmPlayMode,
    /// 货架背景音量：`None` = 默认（跟随当前系统音量）；`Some(1..=10)` = 独立音量（10%..=100%，不随系统音量缩放）。
    pub bgm_volume: Option<u8>,
    /// 上次在货架云存档模块选中的同步 mod ID；`None` 表示内置云存档。
    pub sync_mod: Option<String>,
    /// Per-platform CPU performance defaults; absent keys follow the core.
    pub perf_platform: BTreeMap<MachineId, CpuPerformanceMode>,
}

/// The three cartridge-transfer content choices, as stored on the card.
pub const TRANSFER_CONTENT_MAX: u8 = 2;

impl SlotState {
    pub fn played(&mut self, platform: Platform, stem: &str) {
        self.recents
            .retain(|r| !(r.platform == platform && r.stem == stem));
        self.recents.insert(
            0,
            Recent {
                platform,
                stem: stem.to_string(),
            },
        );
        self.recents.truncate(RECENTS_MAX);
    }

    pub fn is_favorite(&self, platform: Platform, stem: &str) -> bool {
        self.favorites
            .iter()
            .any(|f| f.platform == platform && f.stem == stem)
    }

    pub fn toggle_favorite(&mut self, platform: Platform, stem: &str) -> bool {
        if self.is_favorite(platform, stem) {
            self.favorites
                .retain(|f| !(f.platform == platform && f.stem == stem));
            return false;
        }
        self.favorites.push(Recent {
            platform,
            stem: stem.to_string(),
        });
        true
    }

    /// Whether `platform` may automatically load/save its resume state.
    pub fn resume(&self, platform: Platform, kind: ResumeKind) -> bool {
        self.resume_override(platform, kind)
            .unwrap_or_else(|| self.resume_default(kind))
    }

    /// The platform's own switch: `None` means "follow the default".
    pub fn resume_override(&self, platform: Platform, kind: ResumeKind) -> Option<bool> {
        let table = match kind {
            ResumeKind::Load => &self.resume_load,
            ResumeKind::Save => &self.resume_save,
        };
        table.get(&platform.machine().id).copied()
    }

    pub fn resume_default(&self, kind: ResumeKind) -> bool {
        match kind {
            ResumeKind::Load => self.resume_load_default,
            ResumeKind::Save => self.resume_save_default,
        }
    }

    pub fn set_resume_default(&mut self, kind: ResumeKind, on: bool) {
        match kind {
            ResumeKind::Load => self.resume_load_default = on,
            ResumeKind::Save => self.resume_save_default = on,
        }
    }

    pub fn set_resume(&mut self, platform: Platform, kind: ResumeKind, on: Option<bool>) {
        let table = match kind {
            ResumeKind::Load => &mut self.resume_load,
            ResumeKind::Save => &mut self.resume_save,
        };
        match on {
            Some(on) => {
                table.insert(platform.machine().id, on);
            }
            None => {
                table.remove(&platform.machine().id);
            }
        }
    }

    /// Cycle one platform's switch: follow the default, on, off, back.
    pub fn toggle_resume(&mut self, platform: Platform, kind: ResumeKind) {
        let next = match self.resume_override(platform, kind) {
            None => Some(true),
            Some(true) => Some(false),
            Some(false) => None,
        };
        self.set_resume(platform, kind, next);
    }

    pub fn toggle_resume_default(&mut self, kind: ResumeKind) {
        self.set_resume_default(kind, !self.resume_default(kind));
    }

    /// Whether X / Y act as turbo A / B on `platform`.
    ///
    /// Only the machines whose pad has no X / Y of its own answer `true`;
    /// the SFC, the Mega Drive and the arcade boards pass those buttons to
    /// the core, so asking them for a turbo switch is always off.
    pub fn turbo(&self, platform: Platform) -> bool {
        platform.xy_is_turbo()
            && self
                .turbo_platform
                .get(&platform.machine().id)
                .copied()
                .unwrap_or(false)
    }

    /// Turn one platform's turbo switch on or off.  A switch that is turned
    /// off is removed from the table, so the card does not accumulate `:0`
    /// entries the next default change would have to second-guess.
    pub fn set_turbo(&mut self, platform: Platform, on: bool) {
        let id = platform.machine().id;
        if on && platform.xy_is_turbo() {
            self.turbo_platform.insert(id, true);
        } else {
            self.turbo_platform.remove(&id);
        }
    }

    pub fn toggle_turbo(&mut self, platform: Platform) {
        let on = !self.turbo(platform);
        self.set_turbo(platform, on);
    }

    /// Whether any machine has turbo on.  The 「连发按键」 row on the 按键 page
    /// uses this so it is not a row with no visible state.
    pub fn any_turbo(&self) -> bool {
        Platform::ALL
            .into_iter()
            .any(|platform| platform.xy_is_turbo() && self.turbo(platform))
    }
}

#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub enum ButtonLayout {
    #[default]
    Off,
    SwapShoulders,
    XyShoulders,
    Both,
}
impl ButtonLayout {
    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::SwapShoulders => "swap-shoulders",
            Self::XyShoulders => "xy-shoulders",
            Self::Both => "both",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "swap-shoulders" => Self::SwapShoulders,
            "xy-shoulders" => Self::XyShoulders,
            "both" => Self::Both,
            _ => Self::Off,
        }
    }
    pub fn uses_xy(self) -> bool {
        matches!(self, Self::XyShoulders | Self::Both)
    }
    pub fn step(self, right: bool) -> Self {
        let all = [
            Self::Off,
            Self::SwapShoulders,
            Self::XyShoulders,
            Self::Both,
        ];
        all[(self as usize + if right { 1 } else { all.len() - 1 }) % all.len()]
    }
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Shader {
    Off,
    Lcd3x,
    Grid,
    Dot,
    /// dot.glsl 的忠实版：点更粗更亮，和调淡过的 `Dot` 一眼能分开。
    Halftone,
    Simpletex,
    FourPass,
    /// 屏幕漏光/反射：干净画面之上叠加 LUCKLUCK 式 3×3 模糊边缘外溢（不再有旧版
    /// 慢响应残影和玻璃反光带）。仍保留原来的持久化名字 `reflective`。
    Reflective,
}

impl Shader {
    pub const GBA: [Shader; 7] = [
        Shader::Off,
        Shader::Lcd3x,
        Shader::Grid,
        Shader::Dot,
        Shader::Halftone,
        Shader::FourPass,
        Shader::Reflective,
    ];
    pub const GB: [Shader; 5] = [
        Shader::Off,
        Shader::Grid,
        Shader::Simpletex,
        Shader::FourPass,
        Shader::Reflective,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Shader::Off => "off",
            Shader::Lcd3x => "lcd3x",
            Shader::Grid => "grid",
            Shader::Dot => "dot",
            Shader::Halftone => "halftone",
            Shader::Simpletex => "simpletex",
            Shader::FourPass => "four-pass",
            Shader::Reflective => "reflective",
        }
    }

    pub fn parse(name: &str) -> Option<Shader> {
        [
            Shader::Off,
            Shader::Lcd3x,
            Shader::Grid,
            Shader::Dot,
            Shader::Halftone,
            Shader::Simpletex,
            Shader::FourPass,
            Shader::Reflective,
        ]
        .into_iter()
        .find(|s| s.name() == name)
    }

    pub fn step(self, choices: &[Shader], right: bool) -> Shader {
        let n = choices.len();
        let at = choices.iter().position(|&s| s == self).unwrap_or(0);
        choices[if right {
            (at + 1) % n
        } else {
            (at + n - 1) % n
        }]
    }
}

impl Default for SlotState {
    fn default() -> Self {
        SlotState {
            show_rom_title: true,
            fallback_cover: false,
            tate_flip: false,
            show_recents: false,
            lid_minutes: 3,
            button_layout: ButtonLayout::Off,
            cart: None,
            cart_platform: None,
            brightness: 10,
            blue_light: 0,
            volume: 60,
            volume_hp: 60,
            volume_bt: 60,
            muted: false,
            muted_hp: false,
            muted_bt: false,
            clock_set: false,
            utc_offset_min: 480,
            rumble: true,
            ff_speed: FF_SPEED_DEFAULT,
            ff_sound: false,
            colour_correction: false,
            shader_gba: Shader::Grid,
            shader_gb: Shader::Simpletex,
            blending_gba: Blending::Off,
            blending_gb: Blending::Off,
            resume_load: BTreeMap::new(),
            resume_save: BTreeMap::new(),
            resume_load_default: true,
            resume_save_default: true,
            turbo_platform: BTreeMap::new(),
            rewind: true,
            gb_palettes: false,
            gb_palette: GbPalette::DEFAULT,
            fc_mask: None,
            gb_mask: None,
            gbc_mask: None,
            sfc_mask: None,
            gba_mask: None,
            md_mask: None,
            arcade_mask: None,
            neogeo_mask: None,
            recents: Vec::new(),
            favorites: Vec::new(),
            shelf: None,
            shelf_cart: None,
            folder_mode: false,
            folder_path: None,
            transfer_content: 0,
            power_hold_off: true,
            gba_bios_intro: true,
            dpad_guard: DpadGuardMode::Off,
            bgm_enabled: false,
            bgm_mode: BgmPlayMode::FolderLoop,
            bgm_volume: None,
            sync_mod: None,
            perf_platform: BTreeMap::new(),
        }
    }
}

fn state_path(root: &Path) -> PathBuf {
    root.join("linkSlot/Config").join("slot.state")
}

const RECENTS_FILE: &str = "recents.txt";
const FAVORITES_FILE: &str = "favorites.txt";

fn list_path(root: &Path, name: &str) -> PathBuf {
    root.join("linkSlot/Config").join(name)
}

pub fn read_slot_state(root: &Path) -> SlotState {
    let mut s: SlotState = std::fs::read(state_path(root))
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
        .and_then(|s| parse(&s))
        .unwrap_or_default();
    s.recents = read_list(root, RECENTS_FILE);
    s.recents.truncate(RECENTS_MAX);
    s.favorites = read_list(root, FAVORITES_FILE);
    s
}

fn read_list(root: &Path, name: &str) -> Vec<Recent> {
    let text = std::fs::read_to_string(list_path(root, name)).unwrap_or_default();
    let mut list: Vec<Recent> = Vec::new();
    for r in text.lines().filter_map(recent_value) {
        if !list.contains(&r) {
            list.push(r);
        }
    }
    list
}

fn write_list(root: &Path, name: &str, list: &[Recent]) -> std::io::Result<()> {
    let path = list_path(root, name);
    if list.is_empty() {
        return match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        };
    }
    let text: String = list
        .iter()
        .map(|r| format!("{}/{}\n", platform_key(r.platform), r.stem))
        .collect();
    if std::fs::read(&path).is_ok_and(|old| old == text.as_bytes()) {
        return Ok(());
    }
    atomic_write(&path, text.as_bytes())
}

pub fn write_slot_state(root: &Path, s: &SlotState) -> std::io::Result<()> {
    let mut text = format!(
        "cart={}\ncart_platform={}\nbrightness={}\nblue_light={}\nvolume={}\nvolume_hp={}\nvolume_bt={}\nmuted={}\nmuted_hp={}\nmuted_bt={}\nclock_set={}\nutc_offset_min={}\nutc_offset_initialized=1\nrumble={}\nff_speed={}\nff_sound={}\ncolour_correction={}\nshader_gba={}\nshader_gb={}\nrewind={}\ngb_palettes={}\ngb_palette={}\nfc_mask={}\ngb_mask={}\ngbc_mask={}\nsfc_mask={}\nbutton_layout={}\nshow_rom_title={}\nfallback_cover={}\nlid_minutes={}\nresume_load_default={}\nresume_save_default={}\ntate_flip={}\n",
        s.cart.as_deref().unwrap_or(""),
        s.cart_platform.map_or(String::new(), platform_key),
        s.brightness,
        s.blue_light,
        s.volume,
        s.volume_hp,
        s.volume_bt,
        s.muted as u8,
        s.muted_hp as u8,
        s.muted_bt as u8,
        s.clock_set as u8,
        s.utc_offset_min,
        s.rumble as u8,
        s.ff_speed,
        s.ff_sound as u8,
        s.colour_correction as u8,
        s.shader_gba.name(),
        s.shader_gb.name(),
        s.rewind as u8,
        s.gb_palettes as u8,
        // The card keeps the name the menu shows; the core is told mGBA's
        // own name for the same palette.
        s.gb_palette.name(),
        fc_mask_line(s.fc_mask.as_deref()),
        fc_mask_line(s.gb_mask.as_deref()),
        fc_mask_line(s.gbc_mask.as_deref()),
        fc_mask_line(s.sfc_mask.as_deref()),
        s.button_layout.name(),
        s.show_rom_title as u8,
        s.fallback_cover as u8,
        s.lid_minutes,
        s.resume_load_default as u8,
        s.resume_save_default as u8,
        s.tate_flip as u8
    );
    // 每机种开关写成一行 CSV（`gba:1,fc:0`），只有玩家显式设置过的机种才会出现；
    // 没有出现的机种跟随 `resume_*_default`。旧版本的前端读不懂这两个 key，
    // 会忽略它们并沿用默认值（与旧格式的 `default` 语义一致）。
    text.push_str(&format!("auto_load={}\n", resume_csv(&s.resume_load)));
    text.push_str(&format!("auto_save={}\n", resume_csv(&s.resume_save)));
    // 平台性能默认同样稀疏：未设置的平台不写入，跟随核心。
    text.push_str(&format!(
        "perf_platform={}\n",
        crate::performance::perf_csv(&s.perf_platform)
    ));
    // 连发开关按机种存（`gba:1,fc:1`），只写打开的机种；没有出现的机种就是关闭。
    // 旧卡上的全局 `turbo_enabled` 在读取时铺到四个连发机种，之后各自独立。
    text.push_str(&format!(
        "turbo_platform={}\n",
        turbo_csv(&s.turbo_platform)
    ));
    text.push_str(&format!("show_recents={}\n", s.show_recents as u8));
    text.push_str(&format!(
        "blending_gba={}\nblending_gb={}\n",
        s.blending_gba.name(),
        s.blending_gb.name()
    ));
    text.push_str(&format!("power_hold_off={}\n", s.power_hold_off as u8));
    text.push_str(&format!("gba_bios_intro={}\n", s.gba_bios_intro as u8));
    text.push_str(&format!("dpad_guard={}\n", s.dpad_guard.as_str()));
    text.push_str(&format!("bgm_enabled={}\n", s.bgm_enabled as u8));
    text.push_str(&format!("bgm_mode={}\n", s.bgm_mode.as_str()));
    match s.bgm_volume {
        None => text.push_str("bgm_volume=default\n"),
        Some(v) => text.push_str(&format!("bgm_volume={}\n", v.clamp(1, BGM_VOLUME_MAX))),
    }
    if let Some(mod_id) = &s.sync_mod {
        if !mod_id.is_empty() {
            text.push_str(&format!("sync_mod={mod_id}\n"));
        }
    }
    // The Advance and Mega Drive masks joined the four older ones when the Web
    // page started uploading masks per machine. Appended rather than put in
    // the main format so a card written by an older build keeps its exact
    // byte layout; readers without these keys fall back to 无.
    text.push_str(&format!(
        "gba_mask={}\nmd_mask={}\n",
        fc_mask_line(s.gba_mask.as_deref()),
        fc_mask_line(s.md_mask.as_deref())
    ));
    // 街机 / NeoGeo 的遮罩同样追加：没有这两行的旧卡读作 无。
    text.push_str(&format!(
        "arcade_mask={}\nneogeo_mask={}\n",
        fc_mask_line(s.arcade_mask.as_deref()),
        fc_mask_line(s.neogeo_mask.as_deref())
    ));
    text.push_str(&format!("shelf={}\n", s.shelf.as_deref().unwrap_or("")));
    text.push_str(&format!(
        "shelf_cart={}\n",
        s.shelf_cart.as_ref().map_or(String::new(), |r| format!(
            "{}/{}",
            platform_key(r.platform),
            r.stem
        ))
    ));
    // The format keeps the old "no line means 全部 / `.` means 根目录"
    // encoding so existing cards still parse; the shelf itself now only writes
    // real subdirectory names while folder mode is active.
    text.push_str(&format!("folder_mode={}\n", s.folder_mode as u8));
    text.push_str(&format!(
        "transfer_content={}\n",
        s.transfer_content.min(TRANSFER_CONTENT_MAX)
    ));
    // 新版写 `brightness_scale=20`；没有这行的老卡亮度是按 0..9 存的，
    // 读盘时换算到 20 档，否则同一份设置升级后会明显变暗。
    text.push_str("brightness_scale=20\n");
    if let Some(path) = &s.folder_path {
        text.push_str(&format!(
            "folder_path={}\n",
            if path.is_empty() { "." } else { path }
        ));
    }
    atomic_write(&state_path(root), text.as_bytes())?;
    write_list(root, RECENTS_FILE, &s.recents)?;
    write_list(root, FAVORITES_FILE, &s.favorites)
}

fn parse(text: &str) -> Option<SlotState> {
    let mut cart = None;
    let mut cart_platform = None;
    let mut brightness = None;
    let mut brightness_scale = None;
    let mut blue_light = None;
    let mut volume = None;
    let mut volume_hp = None;
    let mut volume_bt = None;
    let mut muted = None;
    let mut muted_hp = None;
    let mut muted_bt = None;
    let mut clock_set = None;
    let mut utc_offset_min = None;
    let mut utc_offset_initialized = false;
    let mut rumble = None;
    let mut ff_speed = None;
    let mut ff_sound = None;
    let mut colour_correction = None;
    let mut shader_gba = None;
    let mut shader_gb = None;
    let mut blending_gba = None;
    let mut blending_gb = None;
    let mut resume_load: BTreeMap<MachineId, bool> = BTreeMap::new();
    let mut resume_save: BTreeMap<MachineId, bool> = BTreeMap::new();
    let mut perf_platform: BTreeMap<MachineId, CpuPerformanceMode> = BTreeMap::new();
    let mut resume_load_default: Option<bool> = None;
    let mut resume_save_default: Option<bool> = None;
    let mut turbo_platform: BTreeMap<MachineId, bool> = BTreeMap::new();
    let mut turbo_platform_seen = false;
    let mut legacy_turbo: Option<bool> = None;
    let mut button_layout = ButtonLayout::Off;
    let mut show_rom_title = true;
    let mut tate_flip = false;
    let mut fallback_cover = false;
    let mut show_recents = None;
    let mut shelf = None;
    let mut shelf_cart = None;
    let mut folder_mode = false;
    let mut folder_path = None;
    let mut transfer_content = 0u8;
    let mut power_hold_off: Option<bool> = None;
    let mut gba_bios_intro: Option<bool> = None;
    let mut dpad_guard: Option<DpadGuardMode> = None;
    let mut bgm_enabled: Option<bool> = None;
    let mut bgm_mode: Option<BgmPlayMode> = None;
    let mut bgm_volume: Option<Option<u8>> = None;
    let mut sync_mod: Option<String> = None;
    let mut lid_minutes = 3;
    let mut rewind = None;
    let mut gb_palettes = None;
    let mut gb_palette = None;
    let mut fc_mask: Option<Option<String>> = None;
    let mut gb_mask: Option<Option<String>> = None;
    let mut gbc_mask: Option<Option<String>> = None;
    let mut sfc_mask: Option<Option<String>> = None;
    let mut gba_mask: Option<Option<String>> = None;
    let mut md_mask: Option<Option<String>> = None;
    let mut arcade_mask: Option<Option<String>> = None;
    let mut neogeo_mask: Option<Option<String>> = None;
    for line in text.lines().filter(|l| !l.is_empty()) {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        // 新格式：`auto_load=gba:1,fc:0`（只写显式设置过的机种）。
        if key == "auto_load" {
            resume_load = parse_resume(value);
            continue;
        }
        if key == "auto_save" {
            resume_save = parse_resume(value);
            continue;
        }
        if key == "perf_platform" {
            perf_platform = crate::performance::parse_perf_csv(value);
            continue;
        }
        // 连发开关：只保存打开的机种（`gba:1,fc:1`）。
        if key == "turbo_platform" {
            turbo_platform_seen = true;
            turbo_platform = parse_resume(value);
            // 表里只保留真正有 X/Y 连发键、且已打开的机种；手改文件写进
            // `sfc:1` 这种不存在的开关时直接丢掉，不影响其余设置。
            turbo_platform.retain(|id, on| {
                *on && Platform::ALL
                    .iter()
                    .any(|platform| platform.xy_is_turbo() && platform.machine().id == *id)
            });
            continue;
        }
        // 旧格式：`auto_load_gba=1` / `auto_save_gba=0`，逐机种读取以兼容老卡。
        if let Some(rest) = key.strip_prefix("auto_load_") {
            if let Some(machine) = machine_by_key(rest) {
                if let Some(on) = flag(value) {
                    resume_load.insert(machine.id, on);
                }
            }
            continue;
        }
        if let Some(rest) = key.strip_prefix("auto_save_") {
            if let Some(machine) = machine_by_key(rest) {
                if let Some(on) = flag(value) {
                    resume_save.insert(machine.id, on);
                }
            }
            continue;
        }
        match key {
            "cart" => cart = Some(value.to_string()),
            "cart_platform" => cart_platform = platform_value(value),
            "brightness" => brightness = Some(level(value, BRIGHTNESS_MAX)?),
            "brightness_scale" => brightness_scale = value.parse::<u8>().ok(),
            "blue_light" => blue_light = Some(level(value, BLUE_LIGHT_MAX)?),
            "volume" => volume = Some(level(value, VOLUME_MAX)?),
            "volume_hp" => volume_hp = Some(level(value, VOLUME_MAX)?),
            "volume_bt" => volume_bt = Some(level(value, VOLUME_MAX)?),
            "muted" => muted = Some(level(value, 1)? == 1),
            "muted_hp" => muted_hp = Some(level(value, 1)? == 1),
            "muted_bt" => muted_bt = Some(level(value, 1)? == 1),
            "clock_set" => clock_set = Some(level(value, 1)? == 1),
            "utc_offset_min" => utc_offset_min = Some(offset(value)?),
            "utc_offset_initialized" => utc_offset_initialized = flag(value).unwrap_or(false),
            "rumble" => rumble = flag(value),
            "ff_speed" => ff_speed = ff_speed_value(value),
            "ff_sound" => ff_sound = flag(value),
            "colour_correction" => colour_correction = flag(value),
            "shader_gba" => shader_gba = Shader::parse(value).filter(|s| Shader::GBA.contains(s)),
            "blending_gba" => blending_gba = Blending::parse(value),
            "blending_gb" => blending_gb = Blending::parse(value),
            "resume_load_default" => resume_load_default = flag(value),
            "resume_save_default" => resume_save_default = flag(value),
            // Older state files wrote one global `turbo_enabled`.  It is folded
            // into the per-platform table after the whole file is read (see
            // below), so a card upgraded from those builds keeps its turbo.
            "turbo_enabled" => legacy_turbo = flag(value),
            // Older state files wrote `turbo=1` by default.  Do not read that
            // key any more: v0.0.7 starts with button turbo off for everyone.
            "turbo" => {}
            "lid_minutes" => {
                lid_minutes = value
                    .parse::<u8>()
                    .ok()
                    .filter(|v| [0, 3, 10, 30].contains(v))
                    .unwrap_or(3)
            }
            "show_rom_title" => show_rom_title = flag(value).unwrap_or(true),
            "fallback_cover" => fallback_cover = flag(value).unwrap_or(false),
            "tate_flip" => tate_flip = flag(value).unwrap_or(false),
            "power_hold_off" => power_hold_off = flag(value),
            "gba_bios_intro" => gba_bios_intro = flag(value),
            "dpad_guard" => dpad_guard = DpadGuardMode::parse(value),
            "bgm_enabled" => bgm_enabled = flag(value),
            "bgm_mode" => bgm_mode = BgmPlayMode::parse(value),
            "sync_mod" => sync_mod = Some(value.trim().to_string()).filter(|v| !v.is_empty()),
            "bgm_volume" => {
                let t = value.trim().to_ascii_lowercase();
                if t.is_empty() || t == "default" || t == "follow" || t == "auto" || t == "system" {
                    bgm_volume = Some(None);
                } else if let Ok(v) = t.parse::<u8>() {
                    if v == 0 {
                        bgm_volume = Some(None);
                    } else {
                        bgm_volume = Some(Some(v.min(BGM_VOLUME_MAX)));
                    }
                }
            }
            "show_recents" => show_recents = flag(value),
            "shelf" => shelf = Some(value.to_string()).filter(|v| !v.is_empty()),
            "shelf_cart" => shelf_cart = recent_value(value),
            "folder_mode" => folder_mode = flag(value).unwrap_or(false),
            "transfer_content" => {
                transfer_content = value
                    .parse::<u8>()
                    .ok()
                    .filter(|v| *v <= TRANSFER_CONTENT_MAX)
                    .unwrap_or(0)
            }
            "folder_path" => folder_path = folder_path_value(value).flatten(),
            "button_layout" => button_layout = ButtonLayout::parse(value),
            "rewind" => rewind = flag(value),
            "gb_palettes" => gb_palettes = flag(value),
            "gb_palette" => gb_palette = GbPalette::parse(value),
            "fc_mask" => fc_mask = fc_mask_value(value),
            "gb_mask" => gb_mask = fc_mask_value(value),
            "gbc_mask" => gbc_mask = fc_mask_value(value),
            "sfc_mask" => sfc_mask = fc_mask_value(value),
            "gba_mask" => gba_mask = fc_mask_value(value),
            "md_mask" => md_mask = fc_mask_value(value),
            "arcade_mask" => arcade_mask = fc_mask_value(value),
            "neogeo_mask" => neogeo_mask = fc_mask_value(value),
            "shader_gb" => shader_gb = Shader::parse(value).filter(|s| Shader::GB.contains(s)),
            _ => {}
        }
    }
    let cart = cart?;
    let fallback = SlotState::default();
    let new_format = resume_load_default.is_some() || resume_save_default.is_some();
    let default_load = resume_load_default.unwrap_or(true);
    let default_save = resume_save_default.unwrap_or(true);
    // A file from before the defaults existed stores `1` for the old hard
    // default (on): that is "follow the default", not an explicit choice, so a
    // later default change can reach it. An explicit `0` is an off the player
    // asked for and is preserved.
    let migrate = |table: BTreeMap<MachineId, bool>| -> BTreeMap<MachineId, bool> {
        if new_format {
            return table;
        }
        table.into_iter().filter(|(_, on)| !*on).collect()
    };
    let mut utc_offset_min = utc_offset_min?;
    if !utc_offset_initialized && utc_offset_min == 0 {
        // State written before the Beijing default existed did not record
        // whether UTC+0 was intentional.  Treat the old implicit zero as the
        // new default; a later write adds the marker, so an explicit UTC+0
        // survives from then on.
        utc_offset_min = 480;
    }
    // 老卡（没有 `brightness_scale`）的亮度是 0..9 的旧刻度：换算到 20 档。
    let brightness = brightness.map(|value| {
        if brightness_scale == Some(20) {
            value
        } else {
            rescale_brightness(value)
        }
    });
    // 旧版的 `turbo_enabled` 是全局开关：升级时原样铺到四个会用 X/Y 连发的
    // 机种，之后各自独立。已经写过 `turbo_platform` 的卡不再回读旧键，否则
    // 玩家全关之后旧键又会把四台机种一起打开。
    if !turbo_platform_seen && legacy_turbo == Some(true) {
        for platform in [Platform::Gba, Platform::Gb, Platform::Gbc, Platform::Fc] {
            turbo_platform.insert(platform.machine().id, true);
        }
    }
    // `XY 替代 LR` 时 X/Y 是肩键，没有连发可用；旧版在选到该布局时也会把
    // 全局开关清掉，这里保持同样的语义（把四个机种的表清空）。
    if button_layout.uses_xy() {
        turbo_platform.clear();
    }
    Some(SlotState {
        show_rom_title,
        fallback_cover,
        tate_flip,
        show_recents: show_recents.unwrap_or(fallback.show_recents),
        lid_minutes,
        button_layout,
        cart: (!cart.is_empty()).then_some(cart),
        cart_platform,
        brightness: brightness?.clamp(BRIGHTNESS_MIN, BRIGHTNESS_MAX),
        blue_light: blue_light?,
        volume: volume?,
        volume_hp: volume_hp.or(volume)?,
        volume_bt: volume_bt.or(volume)?,
        muted: muted?,
        muted_hp: muted_hp.or(muted)?,
        muted_bt: muted_bt.or(muted)?,
        clock_set: clock_set?,
        utc_offset_min,
        rumble: rumble.unwrap_or(fallback.rumble),
        ff_speed: ff_speed.unwrap_or(fallback.ff_speed),
        ff_sound: ff_sound.unwrap_or(fallback.ff_sound),
        colour_correction: colour_correction.unwrap_or(fallback.colour_correction),
        shader_gba: shader_gba.unwrap_or(fallback.shader_gba),
        shader_gb: shader_gb.unwrap_or(fallback.shader_gb),
        blending_gba: blending_gba.unwrap_or(fallback.blending_gba),
        blending_gb: blending_gb.unwrap_or(fallback.blending_gb),
        resume_load: migrate(resume_load),
        resume_save: migrate(resume_save),
        resume_load_default: default_load,
        resume_save_default: default_save,
        turbo_platform,
        rewind: rewind.unwrap_or(fallback.rewind),
        gb_palettes: gb_palettes.unwrap_or(fallback.gb_palettes),
        gb_palette: gb_palette.unwrap_or(fallback.gb_palette),
        fc_mask: fc_mask.unwrap_or(None),
        gb_mask: gb_mask.unwrap_or(None),
        gbc_mask: gbc_mask.unwrap_or(None),
        sfc_mask: sfc_mask.unwrap_or(None),
        gba_mask: gba_mask.unwrap_or(None),
        md_mask: md_mask.unwrap_or(None),
        arcade_mask: arcade_mask.unwrap_or(None),
        neogeo_mask: neogeo_mask.unwrap_or(None),
        recents: Vec::new(),
        favorites: Vec::new(),
        shelf,
        shelf_cart,
        folder_mode,
        folder_path,
        transfer_content,
        power_hold_off: power_hold_off.unwrap_or(true),
        gba_bios_intro: gba_bios_intro.unwrap_or(true),
        dpad_guard: dpad_guard.unwrap_or(fallback.dpad_guard),
        bgm_enabled: bgm_enabled.unwrap_or(fallback.bgm_enabled),
        bgm_mode: bgm_mode.unwrap_or(fallback.bgm_mode),
        bgm_volume: bgm_volume.unwrap_or(fallback.bgm_volume),
        sync_mod: sync_mod.or(fallback.sync_mod),
        perf_platform,
    })
}

/// The state line for the FC mask: "none", the legacy "1" (first file), or
/// the chosen file name.
fn fc_mask_line(value: Option<&str>) -> String {
    match value {
        None => "none".to_string(),
        Some(name) if name.is_empty() => "1".to_string(),
        Some(name) => name.to_string(),
    }
}

/// Parse the FC mask line; the outer Option is "the key was there".
fn fc_mask_value(value: &str) -> Option<Option<String>> {
    let value = value.trim();
    if value.is_empty() || value.eq_ignore_ascii_case("none") {
        return Some(None);
    }
    if value == "1" || value.eq_ignore_ascii_case("true") {
        return Some(Some(String::new()));
    }
    Some(Some(value.to_string()))
}
fn platform_key(platform: Platform) -> String {
    platform.dir_name().to_ascii_lowercase()
}

/// 按目录名查机种（大小写无关），用于解析 `auto_load_<dir>` / CSV 项。
fn machine_by_key(key: &str) -> Option<&'static slot_model::Machine> {
    MACHINES.iter().find(|m| m.dir.eq_ignore_ascii_case(key))
}

/// 把每机种开关写成 `gba:1,fc:0`；未出现的机种跟随全局默认。
fn resume_csv(table: &BTreeMap<MachineId, bool>) -> String {
    table
        .iter()
        .map(|(id, on)| format!("{}:{}", id.0.to_ascii_lowercase(), u8::from(*on)))
        .collect::<Vec<_>>()
        .join(",")
}

/// 连发表了只写打开的机种（`gba:1,fc:1`）；关闭就是不在表里，读卡时也按
/// 「没有 = 关」处理。
fn turbo_csv(table: &BTreeMap<MachineId, bool>) -> String {
    table
        .iter()
        .filter(|(_, on)| **on)
        .map(|(id, _)| format!("{}:1", id.0.to_ascii_lowercase()))
        .collect::<Vec<_>>()
        .join(",")
}

/// 解析 `gba:1,fc:0`；未知机种或非法值整项跳过（不毁掉其余设置）。
fn parse_resume(value: &str) -> BTreeMap<MachineId, bool> {
    let mut table = BTreeMap::new();
    for item in value.split(',').filter(|s| !s.is_empty()) {
        let Some((dir, raw)) = item.split_once(':') else {
            continue;
        };
        let Some(machine) = machine_by_key(dir) else {
            continue;
        };
        if let Some(on) = flag(raw) {
            table.insert(machine.id, on);
        }
    }
    table
}

/// Parse the browsed folder.  The outer `None` means "全部" (either the line is
/// absent or it is not a safe relative path); `Some("")` is 根目录.
fn folder_path_value(value: &str) -> Option<Option<String>> {
    let value = value.trim().replace('\\', "/");
    if value.is_empty() || value == "." {
        return Some(Some(String::new()));
    }
    let mut parts = Vec::new();
    for part in value.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Some(None);
        }
        if part.contains(':') || part.starts_with('/') {
            return Some(None);
        }
        parts.push(part);
    }
    if parts.is_empty() {
        return Some(None);
    }
    Some(Some(parts.join("/")))
}

fn recent_value(value: &str) -> Option<Recent> {
    let (platform, stem) = value.split_once('/')?;
    Some(Recent {
        platform: platform_value(platform)?,
        stem: stem.to_string(),
    })
    .filter(|r| !r.stem.is_empty())
}

fn platform_value(value: &str) -> Option<Platform> {
    Platform::ALL
        .into_iter()
        .find(|p| value.eq_ignore_ascii_case(p.dir_name()))
}

fn offset(value: &str) -> Option<i16> {
    value
        .parse()
        .ok()
        .filter(|n| (UTC_OFFSET_MIN..=UTC_OFFSET_MAX).contains(n))
}

fn ff_speed_value(value: &str) -> Option<u8> {
    value.parse().ok().filter(|n| FF_SPEEDS.contains(n))
}

fn level(value: &str, max: u8) -> Option<u8> {
    value.parse().ok().filter(|n| *n <= max)
}

fn flag(value: &str) -> Option<bool> {
    level(value, 1).map(|n| n == 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(state: SlotState) -> SlotState {
        let dir = tempfile::tempdir().unwrap();
        write_slot_state(dir.path(), &state).unwrap();
        read_slot_state(dir.path())
    }

    #[test]
    fn the_transfer_content_choice_survives_a_roundtrip() {
        let state = SlotState {
            transfer_content: 2,
            ..SlotState::default()
        };
        assert_eq!(roundtrip(state).transfer_content, 2);
    }

    #[test]
    fn an_old_state_file_reads_as_cart_only() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("linkSlot/Config");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(
            config.join("slot.state"),
            "cart=\ncart_platform=\nbrightness=5\nblue_light=0\nvolume=60\nvolume_hp=60\nmuted=0\nmuted_hp=0\nclock_set=1\nutc_offset_min=480\nutc_offset_initialized=1\nrumble=1\nff_speed=6\nff_sound=0\ncolour_correction=0\nshader_gba=grid\nshader_gb=simpletex\nturbo_enabled=0\nrewind=1\ngb_palettes=0\ngb_palette=default\nfc_mask=none\ngb_mask=none\ngbc_mask=none\nsfc_mask=none\nbutton_layout=off\nshow_rom_title=1\nfallback_cover=0\nlid_minutes=3\nresume_load_default=1\nresume_save_default=1\n",
        )
        .unwrap();
        assert_eq!(read_slot_state(dir.path()).transfer_content, 0);
    }

    #[test]
    fn folder_mode_and_a_subdirectory_survive_a_roundtrip() {
        let state = SlotState {
            folder_mode: true,
            folder_path: Some("动作/横版".into()),
            ..SlotState::default()
        };
        let read = roundtrip(state);
        assert!(read.folder_mode);
        assert_eq!(read.folder_path.as_deref(), Some("动作/横版"));
    }

    #[test]
    fn the_root_folder_is_written_as_a_dot_and_read_back_empty() {
        let dir = tempfile::tempdir().unwrap();
        let state = SlotState {
            folder_mode: true,
            folder_path: Some(String::new()),
            ..SlotState::default()
        };
        write_slot_state(dir.path(), &state).unwrap();
        let text = std::fs::read_to_string(dir.path().join("linkSlot/Config/slot.state")).unwrap();
        assert!(text.contains("\nfolder_path=.\n"), "{text}");
        let read = read_slot_state(dir.path());
        assert_eq!(read.folder_path.as_deref(), Some(""));
    }

    #[test]
    fn all_folders_writes_no_path_line() {
        let dir = tempfile::tempdir().unwrap();
        let state = SlotState {
            folder_mode: true,
            folder_path: None,
            ..SlotState::default()
        };
        write_slot_state(dir.path(), &state).unwrap();
        let text = std::fs::read_to_string(dir.path().join("linkSlot/Config/slot.state")).unwrap();
        assert!(!text.contains("folder_path="), "{text}");
        let read = read_slot_state(dir.path());
        assert!(read.folder_mode);
        assert_eq!(read.folder_path, None);
    }

    #[test]
    fn a_legacy_state_file_defaults_to_normal_mode() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("linkSlot/Config");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(
            config.join("slot.state"),
            "cart=\ncart_platform=\nbrightness=5\nblue_light=0\nvolume=60\nvolume_hp=60\nmuted=0\nmuted_hp=0\nclock_set=1\nutc_offset_min=480\nutc_offset_initialized=1\nrumble=1\nff_speed=6\nff_sound=0\ncolour_correction=0\nshader_gba=grid\nshader_gb=simpletex\nturbo_enabled=0\nrewind=1\ngb_palettes=0\ngb_palette=default\nfc_mask=none\ngb_mask=none\ngbc_mask=none\nsfc_mask=none\nbutton_layout=off\nshow_rom_title=1\nfallback_cover=0\nlid_minutes=3\nresume_load_default=1\nresume_save_default=1\n",
        )
        .unwrap();
        let read = read_slot_state(dir.path());
        assert!(!read.folder_mode);
        assert_eq!(read.folder_path, None);
    }

    #[test]
    fn an_unsafe_folder_path_falls_back_to_all() {
        for raw in [
            "../秘密",
            "/绝对",
            "C:/Windows",
            "动作//横版",
            "动作/../横版",
        ] {
            assert_eq!(
                folder_path_value(raw),
                Some(None),
                "{raw} should not be accepted"
            );
        }
        assert_eq!(
            folder_path_value("动作/横版"),
            Some(Some("动作/横版".into()))
        );
        assert_eq!(folder_path_value("."), Some(Some(String::new())));
    }

    #[test]
    fn power_hold_off_defaults_on_for_new_and_legacy_state() {
        assert!(
            SlotState::default().power_hold_off,
            "a fresh state enables in-game hold power off"
        );
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("linkSlot/Config");
        std::fs::create_dir_all(&config).unwrap();
        // An old slot.state without the power_hold_off line.
        std::fs::write(
            config.join("slot.state"),
            "cart=\ncart_platform=\nbrightness=5\nvolume=60\nmuted=0\nrewind=1\n",
        )
        .unwrap();
        let read = read_slot_state(dir.path());
        assert!(
            read.power_hold_off,
            "a legacy card without the line uses the new enabled default"
        );
    }

    #[test]
    fn an_explicit_power_hold_off_choice_survives_a_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let off = SlotState {
            power_hold_off: false,
            ..SlotState::default()
        };
        write_slot_state(dir.path(), &off).unwrap();
        let text = std::fs::read_to_string(dir.path().join("linkSlot/Config/slot.state")).unwrap();
        assert!(text.contains("\npower_hold_off=0\n"), "{text}");
        assert!(
            !read_slot_state(dir.path()).power_hold_off,
            "an explicitly saved off choice must not be overridden by the default"
        );
        let on = SlotState {
            power_hold_off: true,
            ..SlotState::default()
        };
        write_slot_state(dir.path(), &on).unwrap();
        assert!(read_slot_state(dir.path()).power_hold_off);
    }
}
