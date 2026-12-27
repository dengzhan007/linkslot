use crate::canvas::{out_h, out_w};
use slot_i18n::Language;
use slot_store::{Device, GbPalette};

use slot_store::{Platform, ResumeKind};

use crate::draw::{Draw, TexId};
use crate::plate::{hint_face_sized, UndoFace};
use crate::power_menu::{MENU_H, MENU_PAD, MENU_PX};
use crate::switch_style;
use crate::text;

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum MenuIcon {
    Clock,
    Globe,
    Calendar,
    Grid,
    Update,
    Info,
    Monitor,
    Shader,
    Palette,
    Mask,
    Theme,
    FastForward,
    Rewind,
    Speaker,
    Rumble,
    Save,
    Load,
    Keyboard,
    Map,
    Layout,
    Home,
    Turbo,
    Wifi,
    Bluetooth,
    Web,
    Cloud,
    Transfer,
    Hotspot,
    Star,
    Prev,
    Next,
    Reset,
    Text,
    Cover,
    Arrows,
    Cart,
    Gamepad,
    DPad,
    Shoulder,
    Gear,
    Sun,
    Moon,
    Link,
    /// Colour temperature: a slider, not a second sun.
    Colour,
    /// Recently played: a clock with a backward arrow.
    History,
    /// Cloud sync content: a cloud with a list.
    Content,
    /// The network entry: a router with its signal, not the Wi-Fi fan.
    Router,
    /// Screen and brightness: a monitor with a sun.
    MonitorSun,
    /// 主界面按键 → 收藏夹: a star with a chevron.
    FavoritesJump,
    /// GBA / GB shader: wide vs tall screen, same scanline family.
    ShaderGba,
    ShaderGb,
    /// Arcade service door: free play is a coin/token.
    Coin,
    /// Arcade service door: leave the board / close the door.
    Eject,
    /// Arcade service door: a core or BIOS chip.
    Chip,
    /// Arcade service door: a DIP bank.
    Dip,
}

/// The small 6-9px badge drawn at the bottom-right of the glyph.
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub(crate) enum Badge {
    #[default]
    None,
    Keycap,
    Up,
    Down,
    Left,
    Right,
    CartGba,
    CartGb,
    CartGbc,
    ScreenFc,
    ScreenGb,
    ScreenGbc,
    ScreenSfc,
    /// The Advance's widescreen, and the Mega Drive's 4:3 box.
    ScreenGba,
    ScreenMd,
    /// 街机柜：竖柜 + 屏幕 + 底座。
    ScreenArcade,
    /// NeoGeo：竖着的卡带盒。
    ScreenNeo,
    DpadUp,
    DpadDown,
    DpadLeft,
    DpadRight,
    LetterA,
    LetterB,
    LetterL,
    LetterR,
    Select,
    Start,
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum QuickRow {
    FastForward,
    FastForwardSound,
    Screen,
    Rumble,
    DateTime,
    Mods,
    About,
    SystemUpgrade,
    GbaShader,
    GbShader,
    ColourCorrection,
    Brightness,
    BlueLight,
    Game,
    SaveSettings,
    LoadGba,
    SaveGba,
    LoadGb,
    SaveGb,
    LoadGbc,
    SaveGbc,
    Recents,
    Turbo,
    Rewind,
    GbPalettes,
    RomTitle,
    FallbackCover,
    LidTimeout,
    ButtonSettings,
    SystemSettings,
    Shortcuts,
    Network,
    Wifi,
    Web,
    SyncStorage,
    ShelfKeys,
    ShelfPrev,
    ShelfNext,
    ShelfFav,
    ShortcutMap,
    ShortcutSaveState,
    ShortcutLoadState,
    ShortcutBrightnessUp,
    ShortcutBrightnessDown,
    ShortcutBlueLightDown,
    ShortcutBlueLightUp,
    ShortcutColorCorrection,
    ShortcutPaletteBack,
    ShortcutPaletteNext,
    ShortcutShaderNext,
    ShortcutShaderBack,
    ShortcutFastForward,
    ShortcutRewind,
    ControlUp,
    ControlDown,
    ControlLeft,
    ControlRight,
    ControlA,
    ControlB,
    ControlSelect,
    ControlStart,
    ControlL,
    ControlR,
    ControlTurboA,
    ControlTurboB,
    ControlPreset,
    SyncContent,
    /// 网络设置 → 卡带传输模式.
    CartTransfer,
    /// The shortcut page's last row: put every shortcut back to its default.
    ShortcutReset,
    /// 画面 → 屏幕与亮度 (a second-level page).
    DisplayPanel,
    /// 画面 → 画面效果 (a second-level page).
    DisplayEffects,
    /// 卡带架: the shelf's own settings (a top-level page).
    Shelf,
    /// 卡带架 → 外观与显示 (a second-level page).
    ShelfLook,
    /// 存档设置 top: load resume.state by default on insert.
    DefaultLoad,
    /// 存档设置 top: save resume.state by default on exit.
    DefaultSave,
    /// 画面效果 -> FC: draw the screen overlay from Overlay/FC/*.png.
    FcMask,
    /// 画面效果 -> GB: draw the screen overlay from Overlay/GB/*.png.
    GbMask,
    /// 画面效果 -> GBC: draw the screen overlay from Overlay/GBC/*.png.
    GbcMask,
    /// 画面效果 -> SFC: draw the screen overlay from Overlay/SFC/*.png.
    SfcMask,
    /// 画面 -> 遮罩: the page that holds the screen overlays.
    Masks,
    /// 外观与显示 → 主题: opens the theme list.
    Theme,
    /// 主题 → 默认深色.
    ThemeDefault,
    /// 主题 → 网络青.
    ThemeWeb,
    /// 主题 → 复古暖色.
    ThemeWarm,
    /// 系统 → 语言: the UI language, left/right to switch.
    ///
    /// Appended after every row that already existed, so no stored value or
    /// test index moves.  It sits before `SplitLink` because `SplitLink` stays
    /// the one row outside `QuickRow::ALL`, and `index()` is the enum's
    /// discriminant: keeping `SplitLink` last keeps `Language` inside the value
    /// table.
    HotspotBand,
    /// The system language row.
    Language,
    /// 按键映射 → 默认（全部机种）: the fallback map every other platform uses
    /// until it gets one of its own.  Also the head of the per-platform page.
    ControlPlatformDefault,
    ControlPlatformGba,
    ControlPlatformGb,
    ControlPlatformGbc,
    ControlPlatformFc,
    ControlPlatformSfc,
    ControlPlatformMd,
    ControlPlatformArcade,
    ControlPlatformNeogeo,
    /// 主界面按键 → 收藏夹: the L2 jump to the Favorites rack.
    ShelfJump,
    /// 按键映射页最后一行：这个机种的全部按键恢复默认。
    ControlReset,
    /// 竖屏（TATE）街机板的画面朝哪边转。
    TateFlip,
    /// 系统 → 导入整合包: import every pack dropped in `linkSlot/import/`.
    ImportPacks,
    /// 系统 → 重新扫描游戏库: queue a one-shot full scan for the next boot.
    LibraryRescan,
    /// 画面 → 遮罩 → GBA: `Overlay/GBA/*.png`.  Added just before `SplitLink`
    /// (which is outside `QuickRow::ALL`) so no existing row's index moves.
    GbaMask,
    /// 画面 → 遮罩 → MD: `Overlay/MD/*.png`, same placement rule.
    MdMask,
    /// 画面 → 遮罩 → 街机: `Overlay/ARCADE/*.png`（装了街机平台包才有内容）。
    ArcadeMask,
    /// 画面 → 遮罩 → NeoGeo: `Overlay/NEOGEO/*.png`，同上。
    NeogeoMask,
    /// 系统 → 平台性能模式页面（每机种一行，加一个「自动/随核心」）。
    CpuPerfAuto,
    CpuPerfGba,
    CpuPerfGb,
    CpuPerfGbc,
    CpuPerfFc,
    CpuPerfSfc,
    CpuPerfMd,
    CpuPerfArcade,
    CpuPerfNeogeo,
    /// 系统 → 游戏内长按电源关机：游戏内长按电源键直接帧边界保存并关机（默认关）。
    PowerHoldOff,
    /// 游戏 → GBA BIOS 动画：打开 GBA 卡带时是否播放 BIOS 开机动画（默认开）。
    GbaBiosIntro,
    DpadGuard,
    /// 货架 → 背景音乐 submenu.
    ShelfBgm,
    ShelfSwitchSfx,
    /// 货架 → 背景音乐 → 背景音乐开关.
    BgmEnabled,
    /// 货架 → 背景音乐 → 播放模式.
    BgmMode,
    /// 货架 → 背景音乐 → 背景音量.
    BgmVolume,
    /// 货架 → 背景音乐 → 切换曲目.
    BgmNext,
    /// 按键 → 连发 → GBA.
    TurboGba,
    /// 按键 → 连发 → GB.
    TurboGb,
    /// 按键 → 连发 → GBC.
    TurboGbc,
    /// 按键 → 连发 → FC.
    TurboFc,
    /// 网络 → 蓝牙：the single entry for every Bluetooth feature.  The first
    /// release only has audio devices; controllers join the same page later.
    Bluetooth,
    /// 设置 → 手柄: the saved-controller list and P1–P4 assignment.
    /// Added after every existing row (and after `Bluetooth`) so no stored
    /// value or test index moves; `SplitLink` stays the one row outside
    /// `QuickRow::ALL`, so it remains last in the declaration order.
    Controllers,
    /// 快捷键 → 截图：把整屏存成卡上的 PNG（默认 SELECT+X）。
    ShortcutScreenshot,
    /// 主界面 → 切换卡带音效：同一卡带架内换卡时公用的提示音，可循环切换
    /// 轻咔 / 轻扫 / 复古轻点 / 关闭。追加在所有旧行之后，旧序号不变。
    ShelfCartSfx,
    /// 按键与手柄 → 内置手柄按键映射：A 直接打开内置手柄的机种选择页。
    ControlMap,
    /// 主界面 → 声音与音效：背景音乐四行 + 两个音效开关合成的一页。
    ShelfSound,
    /// 存档设置 → 按机种设置：每个机种一行，进入后是该机种的两行三态开关。
    SavePlatforms,
    SavePlatformGba,
    SavePlatformGb,
    SavePlatformGbc,
    SavePlatformFc,
    SavePlatformSfc,
    SavePlatformMd,
    LoadFc,
    SaveFc,
    LoadSfc,
    SaveSfc,
    LoadMd,
    SaveMd,
    /// 网络 → 联机与传输：卡带传输模式 + 热点频段。
    LinkTransfer,
    /// 系统 → 电源管理：休眠后关机时间 + 游戏内长按电源关机。
    PowerManage,
    /// 系统 → 维护与更新：导入整合包 / 重新扫描 / 插件管理 / 安装更新 / 开发者模式。
    Maintenance,
    /// 系统设置 → 主机模式：切到电视上的 linkDock 主机界面。
    HostMode,
    /// 维护与更新 → 开发者模式：开启时自动切 Debug 日志并放开 Web 文件浏览限制。
    DeveloperMode,
    /// 网络 → 连 WiFi 自动开 Web：Wi-Fi 连上后后台自动启动 Web 管理服务（默认关）。
    WebAutoStart,
    /// The link session page: who is on the other end, and start/stop.  This
    /// row is intentionally absent from QuickRow::ALL.
    SplitLink,
}

impl QuickRow {
    pub const ALL: [QuickRow; 151] = [
        QuickRow::FastForward,
        QuickRow::FastForwardSound,
        QuickRow::Screen,
        QuickRow::Rumble,
        QuickRow::DateTime,
        QuickRow::Mods,
        QuickRow::About,
        QuickRow::SystemUpgrade,
        QuickRow::GbaShader,
        QuickRow::GbShader,
        QuickRow::ColourCorrection,
        QuickRow::Brightness,
        QuickRow::BlueLight,
        QuickRow::Game,
        QuickRow::SaveSettings,
        QuickRow::LoadGba,
        QuickRow::SaveGba,
        QuickRow::LoadGb,
        QuickRow::SaveGb,
        QuickRow::LoadGbc,
        QuickRow::SaveGbc,
        QuickRow::Recents,
        QuickRow::Turbo,
        QuickRow::Rewind,
        QuickRow::GbPalettes,
        QuickRow::RomTitle,
        QuickRow::FallbackCover,
        QuickRow::LidTimeout,
        QuickRow::ButtonSettings,
        QuickRow::SystemSettings,
        QuickRow::Shortcuts,
        QuickRow::Network,
        QuickRow::Wifi,
        QuickRow::Web,
        QuickRow::SyncStorage,
        QuickRow::ShelfKeys,
        QuickRow::ShelfPrev,
        QuickRow::ShelfNext,
        QuickRow::ShelfFav,
        QuickRow::ShortcutMap,
        QuickRow::ShortcutSaveState,
        QuickRow::ShortcutLoadState,
        QuickRow::ShortcutBrightnessUp,
        QuickRow::ShortcutBrightnessDown,
        QuickRow::ShortcutBlueLightDown,
        QuickRow::ShortcutBlueLightUp,
        QuickRow::ShortcutColorCorrection,
        QuickRow::ShortcutPaletteBack,
        QuickRow::ShortcutPaletteNext,
        QuickRow::ShortcutShaderNext,
        QuickRow::ShortcutShaderBack,
        QuickRow::ShortcutFastForward,
        QuickRow::ShortcutRewind,
        QuickRow::ControlUp,
        QuickRow::ControlDown,
        QuickRow::ControlLeft,
        QuickRow::ControlRight,
        QuickRow::ControlA,
        QuickRow::ControlB,
        QuickRow::ControlSelect,
        QuickRow::ControlStart,
        QuickRow::ControlL,
        QuickRow::ControlR,
        QuickRow::ControlTurboA,
        QuickRow::ControlTurboB,
        QuickRow::ControlPreset,
        QuickRow::SyncContent,
        QuickRow::CartTransfer,
        QuickRow::ShortcutReset,
        QuickRow::DisplayPanel,
        QuickRow::DisplayEffects,
        QuickRow::Shelf,
        QuickRow::ShelfLook,
        QuickRow::DefaultLoad,
        QuickRow::DefaultSave,
        QuickRow::FcMask,
        QuickRow::GbMask,
        QuickRow::GbcMask,
        QuickRow::SfcMask,
        QuickRow::Masks,
        QuickRow::Theme,
        QuickRow::ThemeDefault,
        QuickRow::ThemeWeb,
        QuickRow::ThemeWarm,
        QuickRow::HotspotBand,
        QuickRow::Language,
        QuickRow::ControlPlatformDefault,
        QuickRow::ControlPlatformGba,
        QuickRow::ControlPlatformGb,
        QuickRow::ControlPlatformGbc,
        QuickRow::ControlPlatformFc,
        QuickRow::ControlPlatformSfc,
        QuickRow::ControlPlatformMd,
        QuickRow::ControlPlatformArcade,
        QuickRow::ControlPlatformNeogeo,
        QuickRow::ShelfJump,
        QuickRow::ControlReset,
        QuickRow::TateFlip,
        QuickRow::ImportPacks,
        QuickRow::LibraryRescan,
        QuickRow::GbaMask,
        QuickRow::MdMask,
        QuickRow::ArcadeMask,
        QuickRow::NeogeoMask,
        QuickRow::CpuPerfAuto, QuickRow::CpuPerfGba, QuickRow::CpuPerfGb,
        QuickRow::CpuPerfGbc, QuickRow::CpuPerfFc, QuickRow::CpuPerfSfc,
        QuickRow::CpuPerfMd, QuickRow::CpuPerfArcade, QuickRow::CpuPerfNeogeo,
        QuickRow::PowerHoldOff,
        QuickRow::GbaBiosIntro,
        QuickRow::DpadGuard,
        QuickRow::ShelfBgm,
        QuickRow::ShelfSwitchSfx,
        QuickRow::BgmEnabled,
        QuickRow::BgmMode,
        QuickRow::BgmVolume,
        QuickRow::BgmNext,
        QuickRow::TurboGba,
        QuickRow::TurboGb,
        QuickRow::TurboGbc,
        QuickRow::TurboFc,
        QuickRow::Bluetooth,
        QuickRow::Controllers,
        QuickRow::ShortcutScreenshot,
        QuickRow::ShelfCartSfx,
        QuickRow::ControlMap,
        QuickRow::ShelfSound,
        QuickRow::SavePlatforms,
        QuickRow::SavePlatformGba,
        QuickRow::SavePlatformGb,
        QuickRow::SavePlatformGbc,
        QuickRow::SavePlatformFc,
        QuickRow::SavePlatformSfc,
        QuickRow::SavePlatformMd,
        QuickRow::LoadFc,
        QuickRow::SaveFc,
        QuickRow::LoadSfc,
        QuickRow::SaveSfc,
        QuickRow::LoadMd,
        QuickRow::SaveMd,
        QuickRow::LinkTransfer,
        QuickRow::PowerManage,
        QuickRow::Maintenance,
        QuickRow::HostMode,
        QuickRow::DeveloperMode,
        QuickRow::WebAutoStart,
    ];

    pub const MAIN: [QuickRow; 6] = [
        QuickRow::Screen,
        QuickRow::Shelf,
        QuickRow::Game,
        QuickRow::ButtonSettings,
        QuickRow::Network,
        QuickRow::SystemSettings,
    ];

    pub const DISPLAY: [QuickRow; 4] = [
        QuickRow::DisplayPanel,
        QuickRow::DisplayEffects,
        QuickRow::Masks,
        // 竖屏方向 sits last: it is only shown when an arcade pack is hosted,
        // and hiding it leaves the first three rows in place.
        QuickRow::TateFlip,
    ];

    pub const DISPLAY_PANEL: [QuickRow; 2] = [QuickRow::Brightness, QuickRow::BlueLight];

    pub const DISPLAY_EFFECTS: [QuickRow; 4] = [
        // Grouped by machine: GBA first, then the Game Boy family, then the
        // one row that applies everywhere.
        QuickRow::GbaShader,
        QuickRow::GbShader,
        QuickRow::GbPalettes,
        QuickRow::ColourCorrection,
    ];

    /// The four original rows keep their order; the Advance and Mega Drive were
    /// appended when the Web page started uploading a mask per machine, so no
    /// existing row moves under the cursor.
    pub const MASKS: [QuickRow; 8] = [
        QuickRow::FcMask,
        QuickRow::GbMask,
        QuickRow::GbcMask,
        QuickRow::SfcMask,
        QuickRow::GbaMask,
        QuickRow::MdMask,
        QuickRow::ArcadeMask,
        QuickRow::NeogeoMask,
    ];

    /// One shipped theme.  `ThemeDefault`/`ThemeWeb` remain as compatibility
    /// discriminants, but no page can select them any more.
    pub const THEMES: &[QuickRow] = &[QuickRow::ThemeWarm];

    pub const SHELF: [QuickRow; 4] = [
        QuickRow::RomTitle,
        QuickRow::Recents,
        QuickRow::ShelfKeys,
        QuickRow::ShelfSound,
    ];

    /// 声音与音效: the four BGM rows and the two sound-effect rows merged into
    /// one six-row page (exactly one screen).
    pub const SHELF_SOUND: [QuickRow; 6] = [
        QuickRow::BgmEnabled,
        QuickRow::BgmMode,
        QuickRow::BgmVolume,
        QuickRow::BgmNext,
        QuickRow::ShelfSwitchSfx,
        QuickRow::ShelfCartSfx,
    ];

    pub const BUTTON_SETTINGS: [QuickRow; 6] = [
        QuickRow::ControlMap,
        QuickRow::Controllers,
        QuickRow::Shortcuts,
        QuickRow::ShortcutMap,
        // Turbo is a pad mapping switch, so it lives with the pad remap.
        QuickRow::Turbo,
        QuickRow::DpadGuard,
    ];

    /// Order matters: 系统升级 sits right above 关于 at the bottom.
    /// 语言 comes second so it is one press below the date, the row people
    /// reach for first when the screen is in a language they cannot read.
    pub const CPU_PERF: [QuickRow; 8] = [
        QuickRow::CpuPerfGba, QuickRow::CpuPerfGb, QuickRow::CpuPerfGbc,
        QuickRow::CpuPerfFc, QuickRow::CpuPerfSfc, QuickRow::CpuPerfMd,
        QuickRow::CpuPerfArcade, QuickRow::CpuPerfNeogeo,
    ];
    pub const SYSTEM_SETTINGS: [QuickRow; 7] = [
        QuickRow::DateTime,
        QuickRow::Language,
        QuickRow::HostMode,
        QuickRow::PowerManage,
        QuickRow::CpuPerfAuto,
        QuickRow::Maintenance,
        QuickRow::About,
    ];

    pub const POWER_MANAGE: [QuickRow; 2] = [QuickRow::LidTimeout, QuickRow::PowerHoldOff];

    /// Order matters: 安装更新 sits right above 关于's old slot in 系统, now at
    /// the bottom of 维护与更新.
    pub const MAINTENANCE: [QuickRow; 5] = [
        QuickRow::ImportPacks,
        QuickRow::LibraryRescan,
        QuickRow::Mods,
        QuickRow::SystemUpgrade,
        QuickRow::DeveloperMode,
    ];

    pub const NETWORK: [QuickRow; 7] = [
        QuickRow::Wifi,
        QuickRow::Bluetooth,
        QuickRow::Web,
        QuickRow::WebAutoStart,
        QuickRow::SyncStorage,
        QuickRow::SyncContent,
        QuickRow::LinkTransfer,
    ];

    pub const LINK_TRANSFER: [QuickRow; 2] = [QuickRow::CartTransfer, QuickRow::HotspotBand];

    pub const SHELF_KEYS: [QuickRow; 4] = [
        QuickRow::ShelfPrev,
        QuickRow::ShelfNext,
        QuickRow::ShelfFav,
        QuickRow::ShelfJump,
    ];

    pub const SHORTCUTS: [QuickRow; 15] = [
        QuickRow::ShortcutSaveState,
        QuickRow::ShortcutLoadState,
        QuickRow::ShortcutBrightnessUp,
        QuickRow::ShortcutBrightnessDown,
        QuickRow::ShortcutBlueLightDown,
        QuickRow::ShortcutBlueLightUp,
        QuickRow::ShortcutColorCorrection,
        QuickRow::ShortcutPaletteBack,
        QuickRow::ShortcutPaletteNext,
        QuickRow::ShortcutShaderNext,
        QuickRow::ShortcutShaderBack,
        QuickRow::ShortcutFastForward,
        QuickRow::ShortcutRewind,
        QuickRow::ShortcutScreenshot,
        QuickRow::ShortcutReset,
    ];

    /// 按键映射 → 机种.  One row per platform plus the fallback entry: entering
    /// one opens the same mapping page, scoped to that platform.
    pub const CONTROL_PLATFORMS: [QuickRow; 9] = [
        QuickRow::ControlPlatformDefault,
        QuickRow::ControlPlatformGba,
        QuickRow::ControlPlatformGb,
        QuickRow::ControlPlatformGbc,
        QuickRow::ControlPlatformFc,
        QuickRow::ControlPlatformSfc,
        QuickRow::ControlPlatformMd,
        QuickRow::ControlPlatformArcade,
        QuickRow::ControlPlatformNeogeo,
    ];

    pub const TURBO_PLATFORMS: [QuickRow; 4] = [
        QuickRow::TurboGba,
        QuickRow::TurboGb,
        QuickRow::TurboGbc,
        QuickRow::TurboFc,
    ];

    pub const CONTROLS: [QuickRow; 14] = [
        QuickRow::ControlUp,
        QuickRow::ControlDown,
        QuickRow::ControlLeft,
        QuickRow::ControlRight,
        QuickRow::ControlA,
        QuickRow::ControlB,
        QuickRow::ControlSelect,
        QuickRow::ControlStart,
        QuickRow::ControlL,
        QuickRow::ControlR,
        QuickRow::ControlTurboA,
        QuickRow::ControlTurboB,
        QuickRow::ControlPreset,
        QuickRow::ControlReset,
    ];

    pub const GAME: [QuickRow; 6] = [
        QuickRow::FastForward,
        QuickRow::FastForwardSound,
        QuickRow::Rewind,
        QuickRow::Rumble,
        QuickRow::GbaBiosIntro,
        QuickRow::SaveSettings,
    ];

    pub const SAVES: [QuickRow; 3] = [
        QuickRow::DefaultLoad,
        QuickRow::DefaultSave,
        QuickRow::SavePlatforms,
    ];

    /// 存档设置 → 按机种设置: one row per machine that has save settings.
    pub const SAVE_PLATFORMS: [QuickRow; 6] = [
        QuickRow::SavePlatformGba,
        QuickRow::SavePlatformGb,
        QuickRow::SavePlatformGbc,
        QuickRow::SavePlatformFc,
        QuickRow::SavePlatformSfc,
        QuickRow::SavePlatformMd,
    ];

    pub const SAVE_PLATFORM_GBA: [QuickRow; 2] = [QuickRow::LoadGba, QuickRow::SaveGba];
    pub const SAVE_PLATFORM_GB: [QuickRow; 2] = [QuickRow::LoadGb, QuickRow::SaveGb];
    pub const SAVE_PLATFORM_GBC: [QuickRow; 2] = [QuickRow::LoadGbc, QuickRow::SaveGbc];
    pub const SAVE_PLATFORM_FC: [QuickRow; 2] = [QuickRow::LoadFc, QuickRow::SaveFc];
    pub const SAVE_PLATFORM_SFC: [QuickRow; 2] = [QuickRow::LoadSfc, QuickRow::SaveSfc];
    pub const SAVE_PLATFORM_MD: [QuickRow; 2] = [QuickRow::LoadMd, QuickRow::SaveMd];

    /// Translation keys for the page titles, indexed by [`QuickRow::page_index`].
    ///
    /// Stored as keys rather than titles: a `&'static [&'static str]` cannot hold
    /// two languages, and one constant per language would duplicate the table the
    /// parity test exists to keep single.
    const PAGE_KEYS: [&'static str; 31] = [
    "device.quick.title.settings",
    "device.quick.title.display",
    "device.quick.title.screen_light",
    "device.quick.title.picture_effects",
    "device.quick.title.masks",
    "device.quick.title.shelf",
    "device.quick.title.shelf_look",
    "device.quick.title.shelf_keys",
    "device.quick.title.game",
    "device.quick.title.controls",
    "device.quick.title.shortcut_map",
    "device.quick.title.button_layout",
    "device.quick.title.network",
    "device.quick.title.system",
    "device.quick.title.save_settings",
    "device.quick.title.theme",
    "device.quick.title.control_platforms",
    "device.quick.title.cpu_perf",
    "device.quick.title.turbo_platforms",
    "device.quick.title.shelf_bgm",
    "device.quick.title.shelf_sound",
    "device.quick.title.save_platforms",
    "device.quick.title.save_platform_gba",
    "device.quick.title.save_platform_gb",
    "device.quick.title.save_platform_gbc",
    "device.quick.title.save_platform_fc",
    "device.quick.title.save_platform_sfc",
    "device.quick.title.save_platform_md",
    "device.quick.title.link_transfer",
    "device.quick.title.power_manage",
    "device.quick.title.maintenance",
    ];
    pub const QUICK_PAGES: usize = Self::PAGE_KEYS.len();

    /// The page titles in `lang`, indexed like [`QuickRow::page_index`].
    pub fn pages(lang: Language) -> [&'static str; Self::QUICK_PAGES] {
        Self::PAGE_KEYS.map(|key| slot_i18n::t(lang, key))
    }

    /// The title of page `index` in `lang`.
    pub fn page_title_at(index: usize, lang: Language) -> &'static str {
        let index = index.min(Self::QUICK_PAGES - 1);
        slot_i18n::t(lang, Self::PAGE_KEYS[index])
    }

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn page(self) -> &'static [QuickRow] {
        match self {
            QuickRow::DisplayPanel
            | QuickRow::DisplayEffects
            | QuickRow::Masks => &QuickRow::DISPLAY,
            QuickRow::Brightness | QuickRow::BlueLight => &QuickRow::DISPLAY_PANEL,
            QuickRow::GbaShader
            | QuickRow::GbShader
            | QuickRow::ColourCorrection
            | QuickRow::GbPalettes => &QuickRow::DISPLAY_EFFECTS,
            QuickRow::FcMask | QuickRow::GbMask | QuickRow::GbcMask | QuickRow::SfcMask
            | QuickRow::GbaMask | QuickRow::MdMask | QuickRow::ArcadeMask
            | QuickRow::NeogeoMask => &QuickRow::MASKS,
            QuickRow::RomTitle
            | QuickRow::Recents
            | QuickRow::ShelfKeys
            | QuickRow::ShelfSound
            // Compatibility rows that are no longer reachable from the UI.
            | QuickRow::ShelfLook
            | QuickRow::ShelfBgm
            | QuickRow::FallbackCover => &QuickRow::SHELF,
            QuickRow::BgmEnabled
            | QuickRow::BgmMode
            | QuickRow::BgmVolume
            | QuickRow::BgmNext
            | QuickRow::ShelfSwitchSfx
            | QuickRow::ShelfCartSfx => &QuickRow::SHELF_SOUND,
            QuickRow::Theme
            | QuickRow::ThemeDefault
            | QuickRow::ThemeWeb
            | QuickRow::ThemeWarm => &QuickRow::THEMES,
            QuickRow::FastForward
            | QuickRow::FastForwardSound
            | QuickRow::Rewind
            | QuickRow::Rumble
            | QuickRow::GbaBiosIntro
            | QuickRow::SaveSettings
            => &QuickRow::GAME,
            QuickRow::DefaultLoad | QuickRow::DefaultSave | QuickRow::SavePlatforms => {
                &QuickRow::SAVES
            }
            QuickRow::SavePlatformGba
            | QuickRow::SavePlatformGb
            | QuickRow::SavePlatformGbc
            | QuickRow::SavePlatformFc
            | QuickRow::SavePlatformSfc
            | QuickRow::SavePlatformMd => &QuickRow::SAVE_PLATFORMS,
            QuickRow::LoadGba | QuickRow::SaveGba => &QuickRow::SAVE_PLATFORM_GBA,
            QuickRow::LoadGb | QuickRow::SaveGb => &QuickRow::SAVE_PLATFORM_GB,
            QuickRow::LoadGbc | QuickRow::SaveGbc => &QuickRow::SAVE_PLATFORM_GBC,
            QuickRow::LoadFc | QuickRow::SaveFc => &QuickRow::SAVE_PLATFORM_FC,
            QuickRow::LoadSfc | QuickRow::SaveSfc => &QuickRow::SAVE_PLATFORM_SFC,
            QuickRow::LoadMd | QuickRow::SaveMd => &QuickRow::SAVE_PLATFORM_MD,
            QuickRow::Wifi
            | QuickRow::Bluetooth
            | QuickRow::Web
            | QuickRow::WebAutoStart
            | QuickRow::SyncStorage
            | QuickRow::SyncContent
            | QuickRow::LinkTransfer
            | QuickRow::SplitLink => &QuickRow::NETWORK,
            QuickRow::CartTransfer | QuickRow::HotspotBand => &QuickRow::LINK_TRANSFER,
            // 按键与手柄: controller management, shortcuts and turbo live together.
            QuickRow::ControlMap
            | QuickRow::Controllers
            | QuickRow::Shortcuts
            | QuickRow::ShortcutMap
            | QuickRow::Turbo
            | QuickRow::DpadGuard => &QuickRow::BUTTON_SETTINGS,
            QuickRow::DateTime
            | QuickRow::Language
            | QuickRow::HostMode
            | QuickRow::PowerManage
            | QuickRow::CpuPerfAuto
            | QuickRow::Maintenance
            | QuickRow::About => &QuickRow::SYSTEM_SETTINGS,
            QuickRow::LidTimeout | QuickRow::PowerHoldOff => &QuickRow::POWER_MANAGE,
            QuickRow::ImportPacks
            | QuickRow::LibraryRescan
            | QuickRow::Mods
            | QuickRow::SystemUpgrade
            | QuickRow::DeveloperMode => &QuickRow::MAINTENANCE,
            QuickRow::CpuPerfGba
            | QuickRow::CpuPerfGb
            | QuickRow::CpuPerfGbc
            | QuickRow::CpuPerfFc
            | QuickRow::CpuPerfSfc
            | QuickRow::CpuPerfMd
            | QuickRow::CpuPerfArcade
            | QuickRow::CpuPerfNeogeo => &QuickRow::CPU_PERF,
            QuickRow::ShelfPrev
            | QuickRow::ShelfNext
            | QuickRow::ShelfFav
            | QuickRow::ShelfJump => &QuickRow::SHELF_KEYS,
            QuickRow::ShortcutSaveState
            | QuickRow::ShortcutLoadState
            | QuickRow::ShortcutBrightnessUp
            | QuickRow::ShortcutBrightnessDown
            | QuickRow::ShortcutBlueLightDown
            | QuickRow::ShortcutBlueLightUp
            | QuickRow::ShortcutColorCorrection
            | QuickRow::ShortcutPaletteBack
            | QuickRow::ShortcutPaletteNext
            | QuickRow::ShortcutShaderNext
            | QuickRow::ShortcutShaderBack
            | QuickRow::ShortcutFastForward
            | QuickRow::ShortcutRewind
            | QuickRow::ShortcutScreenshot
            | QuickRow::ShortcutReset => &QuickRow::SHORTCUTS,
            QuickRow::ControlReset => &QuickRow::CONTROLS,
            QuickRow::TateFlip => &QuickRow::DISPLAY,
            QuickRow::ControlUp
            | QuickRow::ControlDown
            | QuickRow::ControlLeft
            | QuickRow::ControlRight
            | QuickRow::ControlA
            | QuickRow::ControlB
            | QuickRow::ControlSelect
            | QuickRow::ControlStart
            | QuickRow::ControlL
            | QuickRow::ControlR
            | QuickRow::ControlTurboA
            | QuickRow::ControlTurboB
            | QuickRow::ControlPreset => &QuickRow::CONTROLS,
            QuickRow::ControlPlatformDefault
            | QuickRow::ControlPlatformGba
            | QuickRow::ControlPlatformGb
            | QuickRow::ControlPlatformGbc
            | QuickRow::ControlPlatformFc
            | QuickRow::ControlPlatformSfc
            | QuickRow::ControlPlatformMd
            | QuickRow::ControlPlatformArcade
            | QuickRow::ControlPlatformNeogeo => &QuickRow::CONTROL_PLATFORMS,
            QuickRow::TurboGba
            | QuickRow::TurboGb
            | QuickRow::TurboGbc
            | QuickRow::TurboFc => &QuickRow::TURBO_PLATFORMS,
            _ => &QuickRow::MAIN,
        }
    }

    pub fn page_title(self, lang: Language) -> &'static str {
        Self::page_title_at(self.page_index(), lang)
    }
    pub fn page_index(self) -> usize {
        match self.page()[0] {
            QuickRow::DisplayPanel => 1,
            QuickRow::Brightness => 2,
            QuickRow::GbaShader => 3,
            QuickRow::FcMask => 4,
            QuickRow::RomTitle => 5,
            QuickRow::ShelfPrev => 7,
            QuickRow::FastForward => 8,
            QuickRow::ControlMap | QuickRow::Controllers | QuickRow::Shortcuts => 9,
            QuickRow::ShortcutSaveState => 10,
            QuickRow::ControlUp => 11,
            QuickRow::Wifi => 12,
            QuickRow::DateTime => 13,
            QuickRow::DefaultLoad => 14,
            QuickRow::ThemeWarm => 15,
            QuickRow::ControlPlatformDefault => 16,
            QuickRow::CpuPerfGba => 17,
            QuickRow::TurboGba => 18,
            QuickRow::BgmEnabled => 20,
            QuickRow::SavePlatformGba => 21,
            QuickRow::LoadGba => 22,
            QuickRow::LoadGb => 23,
            QuickRow::LoadGbc => 24,
            QuickRow::LoadFc => 25,
            QuickRow::LoadSfc => 26,
            QuickRow::LoadMd => 27,
            QuickRow::CartTransfer => 28,
            QuickRow::LidTimeout => 29,
            QuickRow::ImportPacks => 30,
            _ => 0,
        }
    }

    pub fn menu_icon(self) -> MenuIcon {
        match self {
            QuickRow::FastForward | QuickRow::ShortcutFastForward => MenuIcon::FastForward,
            QuickRow::FastForwardSound
            | QuickRow::ShelfBgm
            | QuickRow::ShelfSound
            | QuickRow::BgmEnabled
            | QuickRow::BgmVolume => MenuIcon::Speaker,
            // The shelf page already spends Speaker on 背景音乐: platform
            // signatures get the console sound-chip glyph, the shared cart
            // switch tick gets the cartridge glyph.
            QuickRow::ShelfSwitchSfx => MenuIcon::Chip,
            QuickRow::ShelfCartSfx => MenuIcon::Cart,
            QuickRow::BgmMode => MenuIcon::Arrows,
            QuickRow::BgmNext => MenuIcon::Next,
            QuickRow::Screen => MenuIcon::Monitor,
            QuickRow::DisplayPanel => MenuIcon::MonitorSun,
            QuickRow::Rumble => MenuIcon::Rumble,
            QuickRow::DateTime => MenuIcon::Clock,
            QuickRow::HostMode => MenuIcon::Monitor,
            QuickRow::Recents => MenuIcon::History,
            QuickRow::Mods => MenuIcon::Grid,
            QuickRow::About => MenuIcon::Info,
            QuickRow::CpuPerfAuto => MenuIcon::Gear,
            QuickRow::DeveloperMode => MenuIcon::Chip,
            QuickRow::CpuPerfGba => MenuIcon::Cart,
            QuickRow::CpuPerfGb => MenuIcon::Cover,
            QuickRow::CpuPerfGbc => MenuIcon::Palette,
            QuickRow::CpuPerfFc => MenuIcon::Gamepad,
            QuickRow::CpuPerfSfc => MenuIcon::Monitor,
            QuickRow::CpuPerfMd => MenuIcon::Layout,
            QuickRow::CpuPerfArcade => MenuIcon::Star,
            QuickRow::CpuPerfNeogeo => MenuIcon::Home,
            QuickRow::PowerHoldOff => MenuIcon::Save,
            QuickRow::GbaBiosIntro => MenuIcon::Chip,
            QuickRow::TateFlip => MenuIcon::Monitor,
            QuickRow::SystemUpgrade => MenuIcon::Update,
            QuickRow::GbaShader => MenuIcon::ShaderGba,
            QuickRow::GbShader => MenuIcon::ShaderGb,
            QuickRow::ShortcutShaderNext | QuickRow::ShortcutShaderBack => MenuIcon::Shader,
            QuickRow::GbPalettes
            | QuickRow::ShortcutPaletteBack
            | QuickRow::ShortcutPaletteNext
            | QuickRow::DisplayEffects => MenuIcon::Palette,
            QuickRow::ColourCorrection | QuickRow::ShortcutColorCorrection => MenuIcon::Colour,
            QuickRow::Masks
            | QuickRow::FcMask
            | QuickRow::GbMask
            | QuickRow::GbcMask
            | QuickRow::SfcMask
            | QuickRow::GbaMask
            | QuickRow::MdMask
            | QuickRow::ArcadeMask
            | QuickRow::NeogeoMask => MenuIcon::Mask,
            QuickRow::Brightness | QuickRow::ShortcutBrightnessUp | QuickRow::ShortcutBrightnessDown => {
                MenuIcon::Sun
            }
            QuickRow::BlueLight
            | QuickRow::ShortcutBlueLightDown
            | QuickRow::ShortcutBlueLightUp => MenuIcon::Moon,
            QuickRow::Game => MenuIcon::Cart,
            QuickRow::ButtonSettings
            | QuickRow::ControlMap
            | QuickRow::ControlA
            | QuickRow::ControlB
            | QuickRow::ControlSelect
            | QuickRow::ControlStart => MenuIcon::Gamepad,
            // A d-pad, so the top page does not repeat the keyboard settings
            // glyph; 手柄 still reads as a pad at 34 px.
            QuickRow::Controllers => MenuIcon::DPad,
            QuickRow::SaveSettings
            | QuickRow::SaveGba
            | QuickRow::SaveGb
            | QuickRow::SaveGbc
            | QuickRow::SaveFc
            | QuickRow::SaveSfc
            | QuickRow::SaveMd
            | QuickRow::DefaultSave
            | QuickRow::ShortcutSaveState => MenuIcon::Save,
            QuickRow::SavePlatforms
            | QuickRow::SavePlatformGba
            | QuickRow::SavePlatformGb
            | QuickRow::SavePlatformGbc
            | QuickRow::SavePlatformFc
            | QuickRow::SavePlatformSfc
            | QuickRow::SavePlatformMd => MenuIcon::Cart,
            QuickRow::ShortcutScreenshot => MenuIcon::Monitor,
            QuickRow::LoadGba
            | QuickRow::LoadGb
            | QuickRow::LoadGbc
            | QuickRow::LoadFc
            | QuickRow::LoadSfc
            | QuickRow::LoadMd
            | QuickRow::DefaultLoad
            | QuickRow::ShortcutLoadState => MenuIcon::Load,
            QuickRow::Turbo | QuickRow::ControlTurboA | QuickRow::ControlTurboB => MenuIcon::Turbo,
            QuickRow::TurboGba
            | QuickRow::TurboGb
            | QuickRow::TurboGbc
            | QuickRow::TurboFc => MenuIcon::Turbo,
            QuickRow::Rewind | QuickRow::ShortcutRewind => MenuIcon::Rewind,
            QuickRow::ControlPreset | QuickRow::DpadGuard => MenuIcon::Layout,
            QuickRow::RomTitle => MenuIcon::Text,
            QuickRow::FallbackCover | QuickRow::ShelfLook => MenuIcon::Cover,
            QuickRow::LidTimeout => MenuIcon::Calendar,
            QuickRow::ImportPacks => MenuIcon::Transfer,
            QuickRow::LibraryRescan => MenuIcon::Reset,
            QuickRow::SystemSettings => MenuIcon::Gear,
            QuickRow::PowerManage => MenuIcon::Moon,
            QuickRow::Maintenance => MenuIcon::Grid,
            QuickRow::LinkTransfer => MenuIcon::Link,
            QuickRow::Shortcuts => MenuIcon::Keyboard,
            QuickRow::Network => MenuIcon::Router,
            QuickRow::Wifi => MenuIcon::Wifi,
            QuickRow::Bluetooth => MenuIcon::Bluetooth,
            QuickRow::Web => MenuIcon::Web,
            QuickRow::WebAutoStart => MenuIcon::Globe,
            QuickRow::SyncStorage => MenuIcon::Cloud,
            QuickRow::SyncContent => MenuIcon::Content,
            QuickRow::ShelfKeys => MenuIcon::Arrows,
            QuickRow::ShelfPrev => MenuIcon::Prev,
            QuickRow::ShelfNext => MenuIcon::Next,
            QuickRow::ShelfFav => MenuIcon::Star,
            QuickRow::ShelfJump => MenuIcon::FavoritesJump,
            QuickRow::ShortcutMap => MenuIcon::Map,
            QuickRow::ShortcutReset | QuickRow::ControlReset => MenuIcon::Reset,
            QuickRow::ControlUp
            | QuickRow::ControlDown
            | QuickRow::ControlLeft
            | QuickRow::ControlRight => MenuIcon::DPad,
            QuickRow::ControlL | QuickRow::ControlR => MenuIcon::Shoulder,
            QuickRow::CartTransfer => MenuIcon::Transfer,
            QuickRow::Theme
            | QuickRow::ThemeDefault
            | QuickRow::ThemeWeb
            | QuickRow::ThemeWarm => MenuIcon::Theme,
            QuickRow::Shelf => MenuIcon::Home,
            QuickRow::HotspotBand => MenuIcon::Hotspot,
            QuickRow::ControlPlatformDefault => MenuIcon::Gamepad,
            QuickRow::ControlPlatformGba
            | QuickRow::ControlPlatformGb
            | QuickRow::ControlPlatformGbc
            | QuickRow::ControlPlatformFc
            | QuickRow::ControlPlatformSfc
            | QuickRow::ControlPlatformMd
            | QuickRow::ControlPlatformArcade
            | QuickRow::ControlPlatformNeogeo => MenuIcon::Cart,
            QuickRow::Language => MenuIcon::Globe,
            QuickRow::SplitLink => MenuIcon::Link,
        }
    }

    fn menu_badge(self) -> Badge {
        match self {
            QuickRow::SaveGba | QuickRow::LoadGba => Badge::CartGba,
            QuickRow::SaveGb | QuickRow::LoadGb => Badge::CartGb,
            QuickRow::SaveGbc | QuickRow::LoadGbc => Badge::CartGbc,
            QuickRow::SaveFc | QuickRow::LoadFc => Badge::ScreenFc,
            QuickRow::SaveSfc | QuickRow::LoadSfc => Badge::ScreenSfc,
            QuickRow::SaveMd | QuickRow::LoadMd => Badge::ScreenMd,
            QuickRow::SavePlatformGba => Badge::CartGba,
            QuickRow::SavePlatformGb => Badge::CartGb,
            QuickRow::SavePlatformGbc => Badge::CartGbc,
            QuickRow::SavePlatformFc => Badge::ScreenFc,
            QuickRow::SavePlatformSfc => Badge::ScreenSfc,
            QuickRow::SavePlatformMd => Badge::ScreenMd,
            QuickRow::FcMask => Badge::ScreenFc,
            QuickRow::GbMask => Badge::ScreenGb,
            QuickRow::GbcMask => Badge::ScreenGbc,
            QuickRow::SfcMask => Badge::ScreenSfc,
            QuickRow::GbaMask => Badge::ScreenGba,
            QuickRow::MdMask => Badge::ScreenMd,
            QuickRow::ArcadeMask => Badge::ScreenArcade,
            QuickRow::NeogeoMask => Badge::ScreenNeo,
            QuickRow::ControlUp => Badge::DpadUp,
            QuickRow::ControlDown => Badge::DpadDown,
            QuickRow::ControlLeft => Badge::DpadLeft,
            QuickRow::ControlRight => Badge::DpadRight,
            QuickRow::ControlA => Badge::LetterA,
            QuickRow::ControlB => Badge::LetterB,
            QuickRow::ControlSelect => Badge::Select,
            QuickRow::ControlStart => Badge::Start,
            QuickRow::ControlL => Badge::LetterL,
            QuickRow::ControlR => Badge::LetterR,
            QuickRow::ControlTurboA => Badge::LetterA,
            QuickRow::ControlTurboB => Badge::LetterB,
            QuickRow::TurboGba => Badge::CartGba,
            QuickRow::TurboGb => Badge::CartGb,
            QuickRow::TurboGbc => Badge::CartGbc,
            QuickRow::TurboFc => Badge::ScreenFc,
            QuickRow::ShortcutSaveState
            | QuickRow::ShortcutLoadState
            | QuickRow::ShortcutColorCorrection
            | QuickRow::ShortcutFastForward
            | QuickRow::ShortcutRewind
            | QuickRow::ShortcutScreenshot
            | QuickRow::ShortcutReset => Badge::Keycap,
            QuickRow::ShortcutBrightnessUp => Badge::Up,
            QuickRow::ShortcutBrightnessDown => Badge::Down,
            QuickRow::ShortcutBlueLightDown => Badge::Down,
            QuickRow::ShortcutBlueLightUp => Badge::Up,
            QuickRow::ShortcutPaletteBack => Badge::Left,
            QuickRow::ShortcutPaletteNext => Badge::Right,
            QuickRow::ShortcutShaderNext => Badge::Right,
            QuickRow::ShortcutShaderBack => Badge::Left,
            _ => Badge::None,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            QuickRow::FastForward => "device.quick.label.fast_forward",
            QuickRow::FastForwardSound => "device.quick.label.fast_forward_sound",
            QuickRow::Screen => "device.quick.label.screen",
            QuickRow::Rumble => "device.quick.label.rumble",
            QuickRow::DateTime => "device.quick.label.date_time",
            QuickRow::HostMode => "device.quick.label.host_mode",
            QuickRow::Mods => "device.quick.label.mods",
            QuickRow::About => "device.quick.label.about",
            QuickRow::CpuPerfAuto => "device.quick.label.cpu_perf_auto",
            QuickRow::CpuPerfGba => "device.quick.label.cpu_perf_gba",
            QuickRow::CpuPerfGb => "device.quick.label.cpu_perf_gb",
            QuickRow::CpuPerfGbc => "device.quick.label.cpu_perf_gbc",
            QuickRow::CpuPerfFc => "device.quick.label.cpu_perf_fc",
            QuickRow::CpuPerfSfc => "device.quick.label.cpu_perf_sfc",
            QuickRow::CpuPerfMd => "device.quick.label.cpu_perf_md",
            QuickRow::CpuPerfArcade => "device.quick.label.cpu_perf_arcade",
            QuickRow::CpuPerfNeogeo => "device.quick.label.cpu_perf_neogeo",
            QuickRow::PowerHoldOff => "device.quick.label.power_hold_off",
            QuickRow::GbaBiosIntro => "device.quick.label.gba_bios_intro",
            QuickRow::DpadGuard => "device.quick.label.dpad_guard",
            QuickRow::ShelfBgm => "device.quick.label.shelf_bgm",
            QuickRow::ShelfSwitchSfx => "device.quick.label.shelf_switch_sfx",
            QuickRow::ShelfCartSfx => "device.quick.label.shelf_cart_sfx",
            QuickRow::BgmEnabled => "device.quick.label.bgm_enabled",
            QuickRow::BgmMode => "device.quick.label.bgm_mode",
            QuickRow::BgmVolume => "device.quick.label.bgm_volume",
            QuickRow::BgmNext => "device.quick.label.bgm_next",
            QuickRow::SystemUpgrade => "device.quick.label.system_upgrade",
            QuickRow::DeveloperMode => "device.quick.label.developer_mode",
            QuickRow::GbaShader => "device.quick.label.gba_shader",
            QuickRow::GbShader => "device.quick.label.gb_shader",
            QuickRow::ColourCorrection => "device.quick.label.colour_correction",
            QuickRow::Brightness => "device.quick.label.brightness",
            QuickRow::BlueLight => "device.quick.label.blue_light",
            QuickRow::Game => "device.quick.label.game",
            QuickRow::SaveSettings => "device.quick.label.save_settings",
                QuickRow::LoadGba => "device.quick.label.load_gba",
            QuickRow::SaveGba => "device.quick.label.save_gba",
            QuickRow::LoadGb => "device.quick.label.load_gb",
            QuickRow::SaveGb => "device.quick.label.save_gb",
            QuickRow::LoadGbc => "device.quick.label.load_gbc",
            QuickRow::SaveGbc => "device.quick.label.save_gbc",
            QuickRow::LoadFc => "device.quick.label.load_fc",
            QuickRow::SaveFc => "device.quick.label.save_fc",
            QuickRow::LoadSfc => "device.quick.label.load_sfc",
            QuickRow::SaveSfc => "device.quick.label.save_sfc",
            QuickRow::LoadMd => "device.quick.label.load_md",
            QuickRow::SaveMd => "device.quick.label.save_md",
            QuickRow::ControlMap => "device.quick.label.control_map",
            QuickRow::ShelfSound => "device.quick.label.shelf_sound",
            QuickRow::SavePlatforms => "device.quick.label.save_platforms",
            QuickRow::SavePlatformGba => "device.quick.label.control_platform_gba",
            QuickRow::SavePlatformGb => "device.quick.label.control_platform_gb",
            QuickRow::SavePlatformGbc => "device.quick.label.control_platform_gbc",
            QuickRow::SavePlatformFc => "device.quick.label.control_platform_fc",
            QuickRow::SavePlatformSfc => "device.quick.label.control_platform_sfc",
            QuickRow::SavePlatformMd => "device.quick.label.control_platform_md",
            QuickRow::LinkTransfer => "device.quick.label.link_transfer",
            QuickRow::PowerManage => "device.quick.label.power_manage",
            QuickRow::Maintenance => "device.quick.label.maintenance",
            QuickRow::Recents => "device.quick.label.recents",
            QuickRow::Turbo => "device.quick.label.turbo",
            QuickRow::TurboGba => "device.quick.label.control_platform_gba",
            QuickRow::TurboGb => "device.quick.label.control_platform_gb",
            QuickRow::TurboGbc => "device.quick.label.control_platform_gbc",
            QuickRow::TurboFc => "device.quick.label.control_platform_fc",
            QuickRow::Rewind => "device.quick.label.rewind",
            QuickRow::GbPalettes => "device.quick.label.gb_palettes",
            QuickRow::Controllers => "device.quick.label.controllers",
            QuickRow::RomTitle => "device.quick.label.rom_title",
            QuickRow::FallbackCover => "device.quick.label.fallback_cover",
            QuickRow::LidTimeout => "device.quick.label.lid_timeout",
            QuickRow::ImportPacks => "device.quick.label.import_packs",
            QuickRow::LibraryRescan => "device.quick.label.library_rescan",
            QuickRow::ButtonSettings => "device.quick.label.button_settings",
            QuickRow::SystemSettings => "device.quick.label.system_settings",
            QuickRow::Shortcuts => "device.quick.label.shortcuts",
            QuickRow::Network => "device.quick.label.network",
            QuickRow::Wifi => "device.quick.label.wifi",
            QuickRow::Bluetooth => "device.quick.label.bluetooth",
            QuickRow::Web => "device.quick.label.web",
            QuickRow::WebAutoStart => "device.quick.label.web_auto_start",
            QuickRow::SyncStorage => "device.quick.label.sync_storage",
            QuickRow::ShelfKeys => "device.quick.label.shelf_keys",
            QuickRow::ShelfPrev => "device.quick.label.shelf_prev",
            QuickRow::ShelfNext => "device.quick.label.shelf_next",
            QuickRow::ShelfFav => "device.quick.label.shelf_fav",
            QuickRow::ShelfJump => "device.quick.label.shelf_jump",
            QuickRow::ControlReset => "device.quick.label.control_reset",
            QuickRow::TateFlip => "device.quick.label.tate_flip",
            QuickRow::ShortcutMap => "device.quick.label.shortcut_map",
            QuickRow::ShortcutSaveState => "device.quick.label.shortcut_save_state",
            QuickRow::ShortcutLoadState => "device.quick.label.shortcut_load_state",
            QuickRow::ShortcutBrightnessUp => "device.quick.label.shortcut_brightness_up",
            QuickRow::ShortcutBrightnessDown => "device.quick.label.shortcut_brightness_down",
            QuickRow::ShortcutBlueLightDown => "device.quick.label.shortcut_blue_light_down",
            QuickRow::ShortcutBlueLightUp => "device.quick.label.shortcut_blue_light_up",
            QuickRow::ShortcutColorCorrection => "device.quick.label.shortcut_color_correction",
            QuickRow::ShortcutPaletteBack => "device.quick.label.shortcut_palette_back",
            QuickRow::ShortcutPaletteNext => "device.quick.label.shortcut_palette_next",
            QuickRow::ShortcutShaderNext => "device.quick.label.shortcut_shader_next",
            QuickRow::ShortcutShaderBack => "device.quick.label.shortcut_shader_back",
            QuickRow::ShortcutFastForward => "device.quick.label.shortcut_fast_forward",
            QuickRow::ShortcutRewind => "device.quick.label.shortcut_rewind",
            QuickRow::ShortcutScreenshot => "device.quick.label.shortcut_screenshot",
            QuickRow::ControlUp => "device.quick.label.control_up",
            QuickRow::ControlDown => "device.quick.label.control_down",
            QuickRow::ControlLeft => "device.quick.label.control_left",
            QuickRow::ControlRight => "device.quick.label.control_right",
            QuickRow::ControlA => "device.quick.label.control_a",
            QuickRow::ControlB => "device.quick.label.control_b",
            QuickRow::ControlSelect => "device.quick.label.control_select",
            QuickRow::ControlStart => "device.quick.label.control_start",
            QuickRow::ControlL => "device.quick.label.control_l",
            QuickRow::ControlR => "device.quick.label.control_r",
            QuickRow::ControlTurboA => "device.quick.label.control_turbo_a",
            QuickRow::ControlTurboB => "device.quick.label.control_turbo_b",
            QuickRow::ControlPreset => "device.quick.label.control_preset",
            QuickRow::SyncContent => "device.quick.label.sync_content",
            QuickRow::CartTransfer => "device.quick.label.cart_transfer",
            QuickRow::HotspotBand => "device.quick.label.hotspot_band",
            QuickRow::ShortcutReset => "device.quick.label.shortcut_reset",
            QuickRow::DisplayPanel => "device.quick.label.display_panel",
            QuickRow::DisplayEffects => "device.quick.label.display_effects",
            QuickRow::Shelf => "device.quick.label.shelf",
            QuickRow::ShelfLook => "device.quick.label.shelf_look",
            QuickRow::DefaultLoad => "device.quick.label.default_load",
            QuickRow::DefaultSave => "device.quick.label.default_save",
            QuickRow::FcMask => "device.quick.label.fc_mask",
            QuickRow::GbMask => "device.quick.label.gb_mask",
            QuickRow::GbcMask => "device.quick.label.gbc_mask",
            QuickRow::SfcMask => "device.quick.label.sfc_mask",
            QuickRow::GbaMask => "device.quick.label.gba_mask",
            QuickRow::MdMask => "device.quick.label.md_mask",
            QuickRow::ArcadeMask => "device.quick.label.arcade_mask",
            QuickRow::NeogeoMask => "device.quick.label.neogeo_mask",
            QuickRow::Masks => "device.quick.label.masks",
            QuickRow::Theme => "device.quick.label.theme",
            QuickRow::ThemeDefault => "device.quick.label.theme_default",
            QuickRow::ThemeWeb => "device.quick.label.theme_web",
            QuickRow::ThemeWarm => "device.quick.label.theme_warm",
            QuickRow::Language => "device.quick.label.language",
            QuickRow::ControlPlatformDefault => "device.quick.label.control_platform_default",
            QuickRow::ControlPlatformGba => "device.quick.label.control_platform_gba",
            QuickRow::ControlPlatformGb => "device.quick.label.control_platform_gb",
            QuickRow::ControlPlatformGbc => "device.quick.label.control_platform_gbc",
            QuickRow::ControlPlatformFc => "device.quick.label.control_platform_fc",
            QuickRow::ControlPlatformSfc => "device.quick.label.control_platform_sfc",
            QuickRow::ControlPlatformMd => "device.quick.label.control_platform_md",
            QuickRow::ControlPlatformArcade => "device.quick.label.control_platform_arcade",
            QuickRow::ControlPlatformNeogeo => "device.quick.label.control_platform_neogeo",
            QuickRow::SplitLink => "device.quick.label.split_link",
        }
    }

    /// The row's label in `lang`.
    pub fn label(self, lang: Language) -> &'static str {
        slot_i18n::t(lang, self.key())
    }

    pub fn opens(self) -> bool {
        matches!(
            self,
            QuickRow::Shortcuts
                | QuickRow::DateTime
                | QuickRow::Mods
                | QuickRow::ButtonSettings
                | QuickRow::Turbo
                | QuickRow::Controllers
                | QuickRow::ControlMap
                | QuickRow::SystemSettings
                | QuickRow::About
                | QuickRow::SystemUpgrade
                | QuickRow::Screen
                | QuickRow::Shelf
                | QuickRow::ShelfSound
                | QuickRow::DisplayPanel
                | QuickRow::DisplayEffects
                | QuickRow::Masks
                | QuickRow::Game
                | QuickRow::Network
                | QuickRow::LinkTransfer
                | QuickRow::SaveSettings
                | QuickRow::SavePlatforms
                | QuickRow::SavePlatformGba
                | QuickRow::SavePlatformGb
                | QuickRow::SavePlatformGbc
                | QuickRow::SavePlatformFc
                | QuickRow::SavePlatformSfc
                | QuickRow::SavePlatformMd
                | QuickRow::PowerManage
                | QuickRow::Maintenance
                | QuickRow::ShelfKeys
                | QuickRow::ShortcutMap
                | QuickRow::Wifi
                | QuickRow::Bluetooth
                | QuickRow::Web
                | QuickRow::SyncStorage
                | QuickRow::CartTransfer
        )
    }

    pub fn parent(self) -> Option<QuickRow> {
        match self {
            QuickRow::DisplayPanel
            | QuickRow::DisplayEffects
            | QuickRow::Masks
            | QuickRow::Theme => Some(QuickRow::Screen),
            QuickRow::Brightness | QuickRow::BlueLight => Some(QuickRow::DisplayPanel),
            QuickRow::TateFlip => Some(QuickRow::Screen),
            QuickRow::GbaShader
            | QuickRow::GbShader
            | QuickRow::ColourCorrection
            | QuickRow::GbPalettes => Some(QuickRow::DisplayEffects),
            QuickRow::FcMask
            | QuickRow::GbMask
            | QuickRow::GbcMask
            | QuickRow::SfcMask
            | QuickRow::GbaMask
            | QuickRow::MdMask
            | QuickRow::ArcadeMask
            | QuickRow::NeogeoMask => Some(QuickRow::Masks),
            QuickRow::RomTitle
            | QuickRow::Recents
            | QuickRow::ShelfKeys
            | QuickRow::ShelfSound
            | QuickRow::ShelfLook
            | QuickRow::ShelfBgm
            | QuickRow::FallbackCover => Some(QuickRow::Shelf),
            QuickRow::BgmEnabled
            | QuickRow::BgmMode
            | QuickRow::BgmVolume
            | QuickRow::BgmNext
            | QuickRow::ShelfSwitchSfx
            | QuickRow::ShelfCartSfx => Some(QuickRow::ShelfSound),
            QuickRow::ThemeDefault | QuickRow::ThemeWeb | QuickRow::ThemeWarm => {
                Some(QuickRow::Theme)
            }
            QuickRow::ShelfPrev
            | QuickRow::ShelfNext
            | QuickRow::ShelfFav
            | QuickRow::ShelfJump => Some(QuickRow::ShelfKeys),
            QuickRow::FastForward
            | QuickRow::FastForwardSound
            | QuickRow::Rewind
            | QuickRow::Rumble
            | QuickRow::GbaBiosIntro
            | QuickRow::SaveSettings => Some(QuickRow::Game),
            QuickRow::DefaultLoad | QuickRow::DefaultSave | QuickRow::SavePlatforms => {
                Some(QuickRow::SaveSettings)
            }
            QuickRow::SavePlatformGba
            | QuickRow::SavePlatformGb
            | QuickRow::SavePlatformGbc
            | QuickRow::SavePlatformFc
            | QuickRow::SavePlatformSfc
            | QuickRow::SavePlatformMd => Some(QuickRow::SavePlatforms),
            QuickRow::LoadGba | QuickRow::SaveGba => Some(QuickRow::SavePlatformGba),
            QuickRow::LoadGb | QuickRow::SaveGb => Some(QuickRow::SavePlatformGb),
            QuickRow::LoadGbc | QuickRow::SaveGbc => Some(QuickRow::SavePlatformGbc),
            QuickRow::LoadFc | QuickRow::SaveFc => Some(QuickRow::SavePlatformFc),
            QuickRow::LoadSfc | QuickRow::SaveSfc => Some(QuickRow::SavePlatformSfc),
            QuickRow::LoadMd | QuickRow::SaveMd => Some(QuickRow::SavePlatformMd),
            QuickRow::ControlMap
            | QuickRow::Shortcuts
            | QuickRow::ShortcutMap
            | QuickRow::Controllers
            | QuickRow::Turbo
            | QuickRow::DpadGuard => Some(QuickRow::ButtonSettings),
            QuickRow::TurboGba
            | QuickRow::TurboGb
            | QuickRow::TurboGbc
            | QuickRow::TurboFc => Some(QuickRow::Turbo),
            QuickRow::ShortcutSaveState
            | QuickRow::ShortcutLoadState
            | QuickRow::ShortcutBrightnessUp
            | QuickRow::ShortcutBrightnessDown
            | QuickRow::ShortcutBlueLightDown
            | QuickRow::ShortcutBlueLightUp
            | QuickRow::ShortcutColorCorrection
            | QuickRow::ShortcutPaletteBack
            | QuickRow::ShortcutPaletteNext
            | QuickRow::ShortcutShaderNext
            | QuickRow::ShortcutShaderBack
            | QuickRow::ShortcutFastForward
            | QuickRow::ShortcutRewind
            | QuickRow::ShortcutScreenshot
            | QuickRow::ShortcutReset => Some(QuickRow::ShortcutMap),
            // The mapping rows live one level below the platform picker, so B
            // steps back to 机种 instead of skipping it.
            QuickRow::ControlUp
            | QuickRow::ControlDown
            | QuickRow::ControlLeft
            | QuickRow::ControlRight
            | QuickRow::ControlA
            | QuickRow::ControlB
            | QuickRow::ControlSelect
            | QuickRow::ControlStart
            | QuickRow::ControlL
            | QuickRow::ControlR
            | QuickRow::ControlTurboA
            | QuickRow::ControlTurboB
            | QuickRow::ControlPreset
            | QuickRow::ControlReset => Some(QuickRow::ControlPlatformDefault),
            QuickRow::ControlPlatformDefault
            | QuickRow::ControlPlatformGba
            | QuickRow::ControlPlatformGb
            | QuickRow::ControlPlatformGbc
            | QuickRow::ControlPlatformFc
            | QuickRow::ControlPlatformSfc
            | QuickRow::ControlPlatformMd
            | QuickRow::ControlPlatformArcade
            | QuickRow::ControlPlatformNeogeo => Some(QuickRow::ControlMap),
            QuickRow::Wifi
            | QuickRow::Bluetooth
            | QuickRow::Web
            | QuickRow::WebAutoStart
            | QuickRow::SyncStorage
            | QuickRow::SyncContent
            | QuickRow::LinkTransfer
            | QuickRow::SplitLink => Some(QuickRow::Network),
            QuickRow::CartTransfer | QuickRow::HotspotBand => Some(QuickRow::LinkTransfer),
            QuickRow::DateTime
            | QuickRow::Language
            | QuickRow::HostMode
            | QuickRow::PowerManage
            | QuickRow::CpuPerfAuto
            | QuickRow::Maintenance
            | QuickRow::About => Some(QuickRow::SystemSettings),
            QuickRow::LidTimeout | QuickRow::PowerHoldOff => Some(QuickRow::PowerManage),
            QuickRow::ImportPacks
            | QuickRow::LibraryRescan
            | QuickRow::Mods
            | QuickRow::SystemUpgrade
            | QuickRow::DeveloperMode => Some(QuickRow::Maintenance),
            QuickRow::CpuPerfGba
            | QuickRow::CpuPerfGb
            | QuickRow::CpuPerfGbc
            | QuickRow::CpuPerfFc
            | QuickRow::CpuPerfSfc
            | QuickRow::CpuPerfMd
            | QuickRow::CpuPerfArcade
            | QuickRow::CpuPerfNeogeo => Some(QuickRow::CpuPerfAuto),
            _ => None,
        }
    }

    pub fn child(self) -> Option<QuickRow> {
        match self {
            QuickRow::Screen => Some(QuickRow::DISPLAY[0]),
            QuickRow::DisplayPanel => Some(QuickRow::DISPLAY_PANEL[0]),
            QuickRow::DisplayEffects => Some(QuickRow::DISPLAY_EFFECTS[0]),
            QuickRow::Masks => Some(QuickRow::MASKS[0]),
            QuickRow::Shelf => Some(QuickRow::SHELF[0]),
            QuickRow::ShelfSound => Some(QuickRow::SHELF_SOUND[0]),
            QuickRow::ShelfLook => Some(QuickRow::SHELF[0]),
            QuickRow::Theme => Some(QuickRow::THEMES[0]),
            QuickRow::Game => Some(QuickRow::GAME[0]),
            QuickRow::Network => Some(QuickRow::NETWORK[0]),
            QuickRow::LinkTransfer => Some(QuickRow::LINK_TRANSFER[0]),
            QuickRow::ShelfKeys => Some(QuickRow::SHELF_KEYS[0]),
            QuickRow::ShelfBgm => Some(QuickRow::SHELF_SOUND[0]),
            QuickRow::ShortcutMap => Some(QuickRow::SHORTCUTS[0]),
            QuickRow::ControlMap => Some(QuickRow::CONTROL_PLATFORMS[0]),
            QuickRow::ButtonSettings => Some(QuickRow::BUTTON_SETTINGS[0]),
            QuickRow::SystemSettings => Some(QuickRow::SYSTEM_SETTINGS[0]),
            QuickRow::PowerManage => Some(QuickRow::POWER_MANAGE[0]),
            QuickRow::Maintenance => Some(QuickRow::MAINTENANCE[0]),
            QuickRow::Turbo => Some(QuickRow::TURBO_PLATFORMS[0]),
            QuickRow::CpuPerfAuto => Some(QuickRow::CPU_PERF[0]),
            QuickRow::SaveSettings => Some(QuickRow::SAVES[0]),
            QuickRow::SavePlatforms => Some(QuickRow::SAVE_PLATFORMS[0]),
            QuickRow::SavePlatformGba => Some(QuickRow::SAVE_PLATFORM_GBA[0]),
            QuickRow::SavePlatformGb => Some(QuickRow::SAVE_PLATFORM_GB[0]),
            QuickRow::SavePlatformGbc => Some(QuickRow::SAVE_PLATFORM_GBC[0]),
            QuickRow::SavePlatformFc => Some(QuickRow::SAVE_PLATFORM_FC[0]),
            QuickRow::SavePlatformSfc => Some(QuickRow::SAVE_PLATFORM_SFC[0]),
            QuickRow::SavePlatformMd => Some(QuickRow::SAVE_PLATFORM_MD[0]),
            _ => None,
        }
    }

    pub fn position(self) -> usize {
        let page = self.page();
        page.iter().position(|row| *row == self).unwrap_or(0)
    }

    pub fn up(self) -> QuickRow {
        let page = self.page();
        page[(self.position() + page.len() - 1) % page.len()]
    }

    pub fn down(self) -> QuickRow {
        let page = self.page();
        page[(self.position() + 1) % page.len()]
    }

    pub fn resume(self) -> Option<(Platform, ResumeKind)> {
        match self {
            QuickRow::LoadGba => Some((Platform::Gba, ResumeKind::Load)),
            QuickRow::SaveGba => Some((Platform::Gba, ResumeKind::Save)),
            QuickRow::LoadGb => Some((Platform::Gb, ResumeKind::Load)),
            QuickRow::SaveGb => Some((Platform::Gb, ResumeKind::Save)),
            QuickRow::LoadGbc => Some((Platform::Gbc, ResumeKind::Load)),
            QuickRow::SaveGbc => Some((Platform::Gbc, ResumeKind::Save)),
            QuickRow::LoadFc => Some((Platform::Fc, ResumeKind::Load)),
            QuickRow::SaveFc => Some((Platform::Fc, ResumeKind::Save)),
            QuickRow::LoadSfc => Some((Platform::Sfc, ResumeKind::Load)),
            QuickRow::SaveSfc => Some((Platform::Sfc, ResumeKind::Save)),
            QuickRow::LoadMd => Some((Platform::Md, ResumeKind::Load)),
            QuickRow::SaveMd => Some((Platform::Md, ResumeKind::Save)),
            _ => None,
        }
    }

    /// The two global defaults at the top of the save page.
    pub fn resume_default(self) -> Option<ResumeKind> {
        match self {
            QuickRow::DefaultLoad => Some(ResumeKind::Load),
            QuickRow::DefaultSave => Some(ResumeKind::Save),
            _ => None,
        }
    }

    /// True when this row is adjusted strictly with Left/Right and pressing A
    /// does not open a subpage or trigger an action.
    pub fn is_adjust_only(self) -> bool {
        self.resume().is_some() || matches!(self, QuickRow::DefaultLoad | QuickRow::DefaultSave)
            || matches!(
                self,
                QuickRow::FastForward
                    | QuickRow::FastForwardSound
                    | QuickRow::Rewind
                    | QuickRow::Rumble
                    | QuickRow::Brightness
                    | QuickRow::BlueLight
                    | QuickRow::ColourCorrection
                    | QuickRow::GbaShader
                    | QuickRow::GbShader
                    | QuickRow::GbPalettes
                    | QuickRow::FcMask
                    | QuickRow::GbMask
                    | QuickRow::GbcMask
                    | QuickRow::SfcMask
                    | QuickRow::GbaMask
                    | QuickRow::MdMask
                    | QuickRow::ArcadeMask
                    | QuickRow::NeogeoMask
                    | QuickRow::RomTitle
                    | QuickRow::Recents
                    | QuickRow::FallbackCover
                    | QuickRow::TurboGba
                    | QuickRow::TurboGb
                    | QuickRow::TurboGbc
                    | QuickRow::TurboFc
                    | QuickRow::Language
                    | QuickRow::LidTimeout
                    | QuickRow::PowerHoldOff
                    | QuickRow::GbaBiosIntro
                    | QuickRow::DpadGuard
                    | QuickRow::DeveloperMode
                    | QuickRow::WebAutoStart
                    | QuickRow::ShelfSwitchSfx
                    | QuickRow::ShelfCartSfx
                    | QuickRow::BgmEnabled
                    | QuickRow::BgmMode
                    | QuickRow::BgmVolume
                    | QuickRow::SyncContent
                    | QuickRow::CpuPerfGba
                    | QuickRow::CpuPerfGb
                    | QuickRow::CpuPerfGbc
                    | QuickRow::CpuPerfFc
                    | QuickRow::CpuPerfSfc
                    | QuickRow::CpuPerfMd
                    | QuickRow::CpuPerfArcade
                    | QuickRow::CpuPerfNeogeo
                    | QuickRow::ShelfPrev
                    | QuickRow::ShelfNext
                    | QuickRow::ShelfFav
                    | QuickRow::ShelfJump
            )
    }
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum QuickValue {
    Speed2,
    Speed3,
    Speed4,
    Speed6,
    On,
    Off,
    Level0,
    Level1,
    Level2,
    Level3,
    Level4,
    Level5,
    Level6,
    Level7,
    Level8,
    Level9,
    Level10,
    Level11,
    Level12,
    Level13,
    Level14,
    Level15,
    Level16,
    Level17,
    Level18,
    Level19,
    Palette(GbPalette),
    Control(Device),
    Shortcut(Device),
    MenuShortcut(Device),
    PlainShortcut(Device),
    Lcd3x,
    Grid,
    Dot,
    Halftone,
    Simpletex,
    FourPass,
    Reflective,
    SwapShoulders,
    XyShoulders,
    Both,
    Minutes3,
    Minutes10,
    Minutes30,
    Never,
    SyncAll,
    SyncState,
    SyncSav,
    /// A per-platform resume switch that follows the global default, and the
    /// machine rows of the mapping page when a machine has no map of its own.
    Follow,
    /// A machine that carries its own adjusted key map.
    Tuned,
    /// 竖屏方向：正转。
    TateCw,
    /// 竖屏方向：翻转 180°。
    TateFlipped,
    /// A shortcut that was turned off: no chording will fire it.
    Unbound,
    PerfEco,
    PerfBalanced,
    DpadDebounceLight,
    DpadDebounceStrong,
    DpadFourWayFirst,
    DpadFourWayLast,
    BgmFolder,
    BgmSingle,
    BgmShuffle,
    FollowSystem,
    PerfPerformance,
    PerfMax,
    /// The palette that is already selected in the theme list.
    ThemeCurrent,
    /// A palette that can be selected in the theme list.
    ThemePick,
    /// 系统 → 语言 → 中文.
    LanguageZh,
    /// 系统 → 语言 → English.
    LanguageEn,
    /// 设置 → 手柄: a static "P1–P4" hint, so the top page keeps a value
    /// column on that row without a second texture table.
    Controllers,
}

impl QuickValue {
    pub const ALL: [QuickValue; 65] = [
        QuickValue::Speed2,
        QuickValue::Speed3,
        QuickValue::Speed4,
        QuickValue::Speed6,
        QuickValue::On,
        QuickValue::Off,
        QuickValue::Level0,
        QuickValue::Level1,
        QuickValue::Level2,
        QuickValue::Level3,
        QuickValue::Level4,
        QuickValue::Level5,
        QuickValue::Level6,
        QuickValue::Level7,
        QuickValue::Level8,
        QuickValue::Level9,
        QuickValue::Level10,
        QuickValue::Level11,
        QuickValue::Level12,
        QuickValue::Level13,
        QuickValue::Level14,
        QuickValue::Level15,
        QuickValue::Level16,
        QuickValue::Level17,
        QuickValue::Level18,
        QuickValue::Level19,
        QuickValue::Lcd3x,
        QuickValue::Grid,
        QuickValue::Dot,
        QuickValue::Halftone,
        QuickValue::Simpletex,
        QuickValue::FourPass,
        QuickValue::Reflective,
        QuickValue::SwapShoulders,
        QuickValue::XyShoulders,
        QuickValue::Both,
        QuickValue::Minutes3,
        QuickValue::Minutes10,
        QuickValue::Minutes30,
        QuickValue::Never,
        QuickValue::SyncAll,
        QuickValue::SyncState,
        QuickValue::SyncSav,
        QuickValue::Follow,
        QuickValue::Tuned,
        QuickValue::TateCw,
        QuickValue::TateFlipped,
        QuickValue::Unbound,
        QuickValue::PerfEco,
        QuickValue::PerfBalanced,
        QuickValue::DpadDebounceLight,
        QuickValue::DpadDebounceStrong,
        QuickValue::DpadFourWayFirst,
        QuickValue::DpadFourWayLast,
        QuickValue::BgmFolder,
        QuickValue::BgmSingle,
        QuickValue::BgmShuffle,
        QuickValue::FollowSystem,
        QuickValue::PerfPerformance,
        QuickValue::PerfMax,
        QuickValue::ThemeCurrent,
        QuickValue::ThemePick,
        QuickValue::LanguageZh,
        QuickValue::LanguageEn,
        QuickValue::Controllers,
    ];

    pub fn index(self) -> usize {
        match self {
            QuickValue::Palette(p) => Self::ALL.len() + p.index(),
            QuickValue::Control(d) => {
                Self::ALL.len()
                    + GbPalette::COUNT
                    + Device::ALL.iter().position(|x| *x == d).unwrap_or(0)
            }
            QuickValue::Shortcut(d) => {
                Self::ALL.len()
                    + GbPalette::COUNT
                    + Device::ALL.len()
                    + Device::ALL.iter().position(|x| *x == d).unwrap_or(0)
            }
            QuickValue::MenuShortcut(d) => {
                Self::ALL.len()
                    + GbPalette::COUNT
                    + Device::ALL.len() * 2
                    + Device::ALL.iter().position(|x| *x == d).unwrap_or(0)
            }
            QuickValue::PlainShortcut(d) => {
                Self::ALL.len()
                    + GbPalette::COUNT
                    + Device::ALL.len() * 3
                    + Device::ALL.iter().position(|x| *x == d).unwrap_or(0)
            }
            other => Self::ALL.iter().position(|v| *v == other).unwrap_or(0),
        }
    }

    pub fn palette_values() -> impl Iterator<Item = QuickValue> {
        GbPalette::all().map(QuickValue::Palette)
    }

    pub fn control_values() -> impl Iterator<Item = QuickValue> {
        Device::ALL.into_iter().map(QuickValue::Control)
    }

    pub fn shortcut_values() -> impl Iterator<Item = QuickValue> {
        Device::ALL.into_iter().map(QuickValue::Shortcut)
    }

    pub fn menu_shortcut_values() -> impl Iterator<Item = QuickValue> {
        Device::ALL.into_iter().map(QuickValue::MenuShortcut)
    }

    pub fn plain_shortcut_values() -> impl Iterator<Item = QuickValue> {
        Device::ALL.into_iter().map(QuickValue::PlainShortcut)
    }

    /// The value's text in `lang`.
    ///
    /// The two language names are translated even though they read the same in
    /// both languages — that is what keeps the row legible to someone who
    /// switched by accident.
    pub fn text(self, lang: Language) -> &'static str {
        match self {
            QuickValue::LanguageZh => slot_i18n::t(lang, "device.quick.value.language_zh"),
            QuickValue::LanguageEn => slot_i18n::t(lang, "device.quick.value.language_en"),
            QuickValue::Controllers => slot_i18n::t(lang, "device.quick.value.controllers"),
            QuickValue::Speed2 => "2×",
            QuickValue::Speed3 => "3×",
            QuickValue::Speed4 => "4×",
            QuickValue::Speed6 => "6×",
            QuickValue::On => slot_i18n::t(lang, "device.quick.value.on"),
            QuickValue::Off => slot_i18n::t(lang, "device.quick.value.off"),
            QuickValue::Level0 => "0",
            QuickValue::Level1 => "1",
            QuickValue::Level2 => "2",
            QuickValue::Level3 => "3",
            QuickValue::Level4 => "4",
            QuickValue::Level5 => "5",
            QuickValue::Level6 => "6",
            QuickValue::Level7 => "7",
            QuickValue::Level8 => "8",
            QuickValue::Level9 => "9",
            QuickValue::Level10 => "10",
            QuickValue::Level11 => "11",
            QuickValue::Level12 => "12",
            QuickValue::Level13 => "13",
            QuickValue::Level14 => "14",
            QuickValue::Level15 => "15",
            QuickValue::Level16 => "16",
            QuickValue::Level17 => "17",
            QuickValue::Level18 => "18",
            QuickValue::Level19 => "19",
            QuickValue::Palette(p) => palette_name(p, lang),
            QuickValue::Control(d) => d.label(),
            QuickValue::Shortcut(d) => shortcut_chord(d),
            QuickValue::MenuShortcut(d) => menu_shortcut_chord(d),
            QuickValue::PlainShortcut(d) => d.label(),
            QuickValue::Lcd3x => "LCD3x",
            QuickValue::Grid => slot_i18n::t(lang, "device.quick.value.grid"),
            QuickValue::Dot => slot_i18n::t(lang, "device.quick.value.dot"),
            QuickValue::Halftone => slot_i18n::t(lang, "device.quick.value.halftone"),
            QuickValue::Simpletex => slot_i18n::t(lang, "device.quick.value.simpletex"),
            QuickValue::FourPass => slot_i18n::t(lang, "device.quick.value.four_pass"),
            QuickValue::Reflective => slot_i18n::t(lang, "device.quick.value.reflective"),
            QuickValue::SwapShoulders => slot_i18n::t(lang, "device.quick.value.swap_shoulders"),
            QuickValue::XyShoulders => slot_i18n::t(lang, "device.quick.value.xy_shoulders"),
            QuickValue::Both => slot_i18n::t(lang, "device.quick.value.both"),
            QuickValue::Minutes3 => slot_i18n::t(lang, "device.quick.value.minutes_3"),
            QuickValue::Minutes10 => slot_i18n::t(lang, "device.quick.value.minutes_10"),
            QuickValue::Minutes30 => slot_i18n::t(lang, "device.quick.value.minutes_30"),
            QuickValue::Never => slot_i18n::t(lang, "device.quick.value.never"),
            QuickValue::SyncAll => slot_i18n::t(lang, "device.quick.value.sync_all"),
            QuickValue::SyncState => slot_i18n::t(lang, "device.quick.value.sync_state"),
            QuickValue::SyncSav => slot_i18n::t(lang, "device.quick.value.sync_sav"),
            QuickValue::Follow => slot_i18n::t(lang, "device.quick.value.follow"),
            QuickValue::Tuned => slot_i18n::t(lang, "device.quick.value.tuned"),
            QuickValue::TateCw => slot_i18n::t(lang, "device.quick.value.tate_cw"),
            QuickValue::TateFlipped => slot_i18n::t(lang, "device.quick.value.tate_flipped"),
            QuickValue::Unbound => slot_i18n::t(lang, "device.quick.value.unbound"),
            QuickValue::PerfEco => slot_i18n::t(lang, "device.quick.value.perf_eco"),
            QuickValue::PerfBalanced => slot_i18n::t(lang, "device.quick.value.perf_balanced"),
            QuickValue::DpadDebounceLight => slot_i18n::t(lang, "device.quick.value.dpad_debounce_light"),
            QuickValue::DpadDebounceStrong => slot_i18n::t(lang, "device.quick.value.dpad_debounce_strong"),
            QuickValue::DpadFourWayFirst => slot_i18n::t(lang, "device.quick.value.dpad_4way_first"),
            QuickValue::DpadFourWayLast => slot_i18n::t(lang, "device.quick.value.dpad_4way_last"),
            QuickValue::BgmFolder => slot_i18n::t(lang, "device.quick.value.bgm_folder"),
            QuickValue::BgmSingle => slot_i18n::t(lang, "device.quick.value.bgm_single"),
            QuickValue::BgmShuffle => slot_i18n::t(lang, "device.quick.value.bgm_shuffle"),
            QuickValue::FollowSystem => slot_i18n::t(lang, "device.quick.value.follow_system"),
            QuickValue::PerfPerformance => slot_i18n::t(lang, "device.quick.value.perf_performance"),
            QuickValue::PerfMax => slot_i18n::t(lang, "device.quick.value.perf_max"),
            QuickValue::ThemeCurrent => slot_i18n::t(lang, "device.quick.value.theme_current"),
            QuickValue::ThemePick => slot_i18n::t(lang, "device.quick.value.theme_pick"),
        }
    }

    pub fn speed(frames: u8) -> Option<QuickValue> {
        match frames {
            0 => Some(QuickValue::Off),
            2 => Some(QuickValue::Speed2),
            3 => Some(QuickValue::Speed3),
            4 => Some(QuickValue::Speed4),
            6 => Some(QuickValue::Speed6),
            _ => None,
        }
    }

    pub fn flag(on: bool) -> QuickValue {
        if on {
            QuickValue::On
        } else {
            QuickValue::Off
        }
    }

    pub fn level(n: u8) -> QuickValue {
        [
            QuickValue::Level0,
            QuickValue::Level1,
            QuickValue::Level2,
            QuickValue::Level3,
            QuickValue::Level4,
            QuickValue::Level5,
            QuickValue::Level6,
            QuickValue::Level7,
            QuickValue::Level8,
            QuickValue::Level9,
            QuickValue::Level10,
            QuickValue::Level11,
            QuickValue::Level12,
            QuickValue::Level13,
            QuickValue::Level14,
            QuickValue::Level15,
            QuickValue::Level16,
            QuickValue::Level17,
            QuickValue::Level18,
            QuickValue::Level19,
        ][usize::from(n).min(19)]
    }
}

/// A palette's name in `lang`.
///
/// Chinese uses the fork's own name; English uses the mGBA name, which is
/// already English (`Grayscale`, `DMG Green`, …) and is what the state file
/// stores, so nothing new has to be translated for 48 palettes.
pub fn palette_name(palette: GbPalette, lang: Language) -> &'static str {
    match lang {
        Language::ZhCn => palette.label(),
        Language::EnUs => palette.core_name(),
    }
}

/// The Switch-style face for a Select chord, e.g. `SEL+UP`.
fn menu_shortcut_chord(device: Device) -> &'static str {
    match device {
        Device::Up => "MENU+UP",
        Device::Down => "MENU+DOWN",
        Device::Left => "MENU+LEFT",
        Device::Right => "MENU+RIGHT",
        Device::A => "MENU+A",
        Device::B => "MENU+B",
        Device::X => "MENU+X",
        Device::Y => "MENU+Y",
        Device::L1 => "MENU+L1",
        Device::R1 => "MENU+R1",
        Device::L2 => "MENU+L2",
        Device::R2 => "MENU+R2",
        Device::Select => "MENU+SELECT",
        Device::Start => "MENU+START",
    }
}

fn shortcut_chord(device: Device) -> &'static str {
    match device {
        Device::Up => "SEL+UP",
        Device::Down => "SEL+DOWN",
        Device::Left => "SEL+LEFT",
        Device::Right => "SEL+RIGHT",
        Device::A => "SEL+A",
        Device::B => "SEL+B",
        Device::X => "SEL+X",
        Device::Y => "SEL+Y",
        Device::L1 => "SEL+L1",
        Device::R1 => "SEL+R1",
        Device::L2 => "SEL+L2",
        Device::R2 => "SEL+R2",
        Device::Select => "SEL+SELECT",
        Device::Start => "SEL+START",
    }
}

pub const QUICK_PITCH: f32 = 58.0;
pub const QUICK_TOP: f32 = 90.0;
pub const QUICK_EDGE: f32 = 24.0;
/// 快捷菜单卡宽：Wide 上 672，640 上 592。
pub fn quick_card_w() -> u32 {
    crate::layout::row_w() as u32
}
/// Wide / 640 上的卡高；方屏上单行更高，见 [`quick_card_h`]。
pub const QUICK_CARD_H: u32 = 52;
const CARD_Y: f32 = 90.0;
const ICON_BOX: f32 = 34.0;
const ICON_X: f32 = 40.0;
const LABEL_X: f32 = 84.0;
const RIGHT_PAD: f32 = 18.0;
const CARET_PX: f32 = 18.0;
const LEGEND_Y: f32 = 444.0;

/// 页脚图例贴底：Wide 上 444。
fn legend_y() -> f32 {
    out_h() as f32 - 36.0
}

/// 菜单卡的高度：480 高画布是 52；720×720 的方屏上单行更高。
///
/// 方屏比 Wide 多 240 px 高，卡宽也已经铺到 672；行还是 52 高会显得又扁又空，
/// 所以按 72 来画（圆角跟着卡高走）。
pub fn quick_card_h() -> u32 {
    if out_h() >= 720 {
        72
    } else {
        QUICK_CARD_H
    }
}

/// 行距：480 高画布保持历史值 58，方屏把 6 行铺到图例上方。
///
/// 以前行距和卡高都是写死的 58 / 52（Wide 的排法），方屏上六行只占上半屏，
/// 图例上方空出一大块。方屏现在按"首行贴标题、末行贴图例"算行距。
pub fn quick_pitch() -> f32 {
    if out_h() <= 480 {
        return QUICK_PITCH;
    }
    let rows = MAX_ROWS as f32 - 1.0;
    if rows <= 0.0 {
        return QUICK_PITCH;
    }
    ((legend_y() - CARD_Y - quick_card_h() as f32) / rows).max(QUICK_PITCH)
}
const LEGEND_PX: f32 = 18.0;
/// Height of a legend row: `hint_face_sized` rounds `px × 1.5`.
pub(crate) const LEGEND_H: u32 = 27;
pub const QUICK_SPLIT: f32 = LEGEND_Y - 2.0;
/// Face heights for the three type roles on a menu page.  A face must be at
/// least `1.2 × px` tall or the raster clips the ascenders.
pub(crate) const TITLE_H: u32 = 36;
#[allow(dead_code)]
pub(crate) const META_H: u32 = 18;
pub(crate) const VALUE_H: u32 = 22;

/// Console Flat menu: only the selected row has a face.  Unselected rows are
/// the flat page background; the face stays transparent.
pub fn quick_card_face(selected: bool) -> UndoFace {
    let h = quick_card_h();
    if selected {
        switch_style::rounded_face(
            quick_card_w(),
            h,
            (h as f32 * 0.21).round(),
            switch_style::selected(),
            None,
        )
    } else {
        UndoFace {
            rgba: vec![0u8; (quick_card_w() * h * 4) as usize],
            w: quick_card_w(),
            h,
        }
    }
}

pub fn quick_label_face(row: QuickRow, lang: Language) -> UndoFace {
    quick_label_face_state(row, false, lang)
}

pub fn quick_label_face_state(row: QuickRow, lit: bool, lang: Language) -> UndoFace {
    quick_text_face_at(
        row.label(lang),
        if lit {
            switch_style::ink_selected()
        } else {
            switch_style::ink()
        },
        24.0,
        16.0,
        MENU_H,
    )
}

/// `text` is already resolved: the clock, a mask file name and a menu value all
/// arrive as strings, so this builder takes the string rather than a value.
pub fn quick_value_face(text: &str, lit: bool) -> UndoFace {
    quick_text_face_at(
        text,
        if lit {
            switch_style::ink_selected_dim()
        } else {
            switch_style::ink_dim()
        },
        17.0,
        13.0,
        VALUE_H,
    )
}

/// The page header, drawn from the page's index rather than a title string so
/// the language decides the text.
pub fn quick_title_face(index: usize, lang: Language) -> UndoFace {
    quick_text_face_at(
        QuickRow::page_title_at(index, lang),
        switch_style::ink(),
        30.0,
        18.0,
        TITLE_H,
    )
}

/// A page title built from runtime text, used when the page is scoped to one
/// controller (`Xbox Wireless Controller · P2 · 按键映射`).
pub fn quick_title_text_face(text: &str) -> UndoFace {
    quick_text_face_at(text, switch_style::ink(), 30.0, 18.0, TITLE_H)
}

/// Right-aligned page coordinate, e.g. `03 / 12` (current page / total pages).
/// The page name already sits on the left of the header, so the right side is
/// just a language-neutral position marker.
pub fn quick_page_meta_face(page: usize, total: usize) -> UndoFace {
    let _ = (page, total);
    UndoFace {
        rgba: Vec::new(),
        w: 0,
        h: 0,
    }
}

/// The old menu has no printed row number.
pub fn quick_number_face(number: usize) -> UndoFace {
    let _ = number;
    UndoFace {
        rgba: Vec::new(),
        w: 0,
        h: 0,
    }
}

/// The row glyph, rasterised at the menu's own 34px box.  The vector renderer in
/// `crate::menu_icon` anti-aliases at the final size, so nothing is enlarged.
pub fn quick_icon_face(row: QuickRow, lit: bool, _lang: Language) -> crate::cart::CartFace {
    quick_icon_face_at(row, lit, ICON_BOX as u32)
}

/// The same glyph at an arbitrary pixel size.  The renderer draws vectors, so
/// a design preview can ask for 136px and get the same edges the panel shows at
/// 34px instead of an enlargement of a small raster.
pub fn quick_icon_face_at(row: QuickRow, lit: bool, size: u32) -> crate::cart::CartFace {
    let ink = if lit { switch_style::ink_selected() } else { switch_style::ink() };
    let tile = crate::menu_icon::glyph(row.menu_icon(), row.menu_badge(), ink, size);
    crate::cart::CartFace {
        rgba: tile.rgba,
        w: tile.w,
        h: tile.h,
    }
}

fn quick_text_face_at(label: &str, colour: [u8; 3], px: f32, min_px: f32, height: u32) -> UndoFace {
    let Some(font) = text::label_font() else {
        return UndoFace {
            rgba: Vec::new(),
            w: 0,
            h: 0,
        };
    };
    // Long labels shrink instead of being special-cased per language: English
    // strings are routinely wider than the Chinese they replace.
    let layout = text::fit(font, label, out_w() as f32, 1, px, min_px);
    let set = layout
        .lines
        .iter()
        .map(|l| text::line_width(font, l, layout.px, layout.tracking))
        .fold(0.0, f32::max);
    let w = set.ceil() as u32 + 2 * MENU_PAD;
    let mut rgba = vec![0u8; (w * height * 4) as usize];
    text::draw_centred(&mut rgba, w, height, &layout, colour);
    UndoFace {
        rgba,
        w,
        h: height,
    }
}

pub fn quick_caret_face(right: bool) -> UndoFace {
    quick_caret_face_state(right, false)
}

pub fn quick_caret_face_state(right: bool, lit: bool) -> UndoFace {
    let glyph = if right { '\u{f0da}' } else { '\u{f0d9}' };
    let ink = if lit {
        switch_style::ink_selected_dim()
    } else {
        switch_style::ink_dim()
    };
    let (Some(symbols), Some(label)) = (crate::icon::symbols_font(), text::label_font()) else {
        return UndoFace {
            rgba: Vec::new(),
            w: 0,
            h: 0,
        };
    };
    let (m, cov) = symbols.rasterize(glyph, CARET_PX);
    let (w, h) = (m.width as u32, MENU_H);
    let centre = match label.horizontal_line_metrics(MENU_PX) {
        Some(v) => {
            (h as f32 - v.new_line_size) / 2.0 + v.ascent
                - label.metrics('H', MENU_PX).height as f32 / 2.0
        }
        None => h as f32 / 2.0,
    };
    let top = (centre - m.height as f32 / 2.0).round() as i32;
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for gy in 0..m.height {
        let y = top + gy as i32;
        if y < 0 || y >= h as i32 {
            continue;
        }
        for gx in 0..m.width {
            let at = ((y as u32 * w + gx as u32) * 4) as usize;
            let a = cov[gy * m.width + gx];
            rgba[at..at + 4].copy_from_slice(&[ink[0], ink[1], ink[2], a]);
        }
    }
    UndoFace { rgba, w, h }
}

/// The bottom key hints.  They are rasterised at the menu's own type size; the
/// compositor used to shrink a 16px row to 72%, which left the footer unreadable.
pub fn quick_legend_faces(lang: Language) -> [UndoFace; 6] {
    [
        hint_face_sized("B", slot_i18n::t(lang, "device.quick.legend.back"), LEGEND_PX),
        hint_face_sized("A", slot_i18n::t(lang, "device.quick.legend.open"), LEGEND_PX),
        crate::plate::arrows_hint_face(slot_i18n::t(lang, "device.quick.legend.adjust")),
        // Same cream cap + cream label as the other two hints: the old warm
        // fill (`#2A2420` cap, `#B3A596` label) all but vanished on the
        // charcoal footer.
        hint_face_sized(
            "M",
            slot_i18n::t(lang, "device.quick.legend.close"),
            LEGEND_PX,
        ),
        hint_face_sized("X", slot_i18n::t(lang, "device.quick.legend.reset_default"), LEGEND_PX),
        hint_face_sized("Y", slot_i18n::t(lang, "device.quick.legend.reset_all"), LEGEND_PX),
    ]
}

/// Old warm menu ground: warm charcoal top fading into a darker foot.
pub fn quick_background_face() -> UndoFace {
    let mut face = UndoFace {
        rgba: vec![0u8; (out_w() * out_h() * 4) as usize],
        w: out_w(),
        h: out_h(),
    };
    for px in face.rgba.chunks_exact_mut(4) {
        px.copy_from_slice(&switch_style::bg());
    }
    face
}

pub struct QuickMenuFaces {
    pub background: (TexId, u32, u32),
    pub cards: [(TexId, u32, u32); 2],
    pub labels: Vec<[(TexId, u32, u32); 2]>,
    pub values: Vec<[(TexId, u32, u32); 2]>,
    /// [left, right] × [unselected, selected]
    pub carets: [[(TexId, u32, u32); 2]; 2],
    pub icons: Vec<[(TexId, u32, u32); 2]>,
    /// One title per page, indexed by `QuickRow::page_index`.
    pub titles: [(TexId, u32, u32); QuickRow::QUICK_PAGES],
    /// Per-page `03 / 12` coordinate.
    pub page_metas: [(TexId, u32, u32); QuickRow::QUICK_PAGES],
    /// 01–07 row index faces.
    pub numbers: Vec<(TexId, u32, u32)>,
    pub legend: [(TexId, u32); 6],
}

pub struct QuickMenu<'a> {
    pub row: QuickRow,
    /// Runtime header that replaces the static page title, used by the
    /// per-controller mapping pages.
    pub title_override: Option<(TexId, u32, u32)>,
    pub values: [Option<QuickValue>; QuickRow::ALL.len()],
    /// 这一行在当前卡上不可用（灰色、没有值、按了只给提示）。
    /// GB 色板是第一个用例：CGB 增强卡跑在 CGB 模式，DMG 色板无效。
    pub unavailable: Option<QuickRow>,
    pub clock: Option<[(TexId, u32, u32); 2]>,
    /// Mask values are file names, so they arrive as ready faces.
    pub fc_mask_value: Option<(TexId, u32, u32)>,
    pub gb_mask_value: Option<(TexId, u32, u32)>,
    pub gbc_mask_value: Option<(TexId, u32, u32)>,
    pub sfc_mask_value: Option<(TexId, u32, u32)>,
    pub gba_mask_value: Option<(TexId, u32, u32)>,
    pub md_mask_value: Option<(TexId, u32, u32)>,
    pub arcade_mask_value: Option<(TexId, u32, u32)>,
    pub neogeo_mask_value: Option<(TexId, u32, u32)>,
    pub mods_value: Option<[(TexId, u32, u32); 2]>,
    pub version_value: Option<[(TexId, u32, u32); 2]>,
    pub bgm_track_value: Option<[(TexId, u32, u32); 2]>,
    pub switch_sfx_value: Option<[(TexId, u32, u32); 2]>,
    pub cart_sfx_value: Option<[(TexId, u32, u32); 2]>,
    /// Chords are runtime text (`A+B`), so the mapping rows get ready faces,
    /// indexed by `QuickRow::index()`.
    pub chord_values: Vec<Option<[(TexId, u32, u32); 2]>>,
    /// Which platform's map the 按键映射 page is showing (`GBA`, `默认`); only
    /// present on that page.
    pub platform_chip: Option<(TexId, u32, u32)>,
    /// A row that is not shown on its page right now (竖屏方向 when no arcade
    /// pack is installed).  Selection skips it and the window closes over it.
    pub hidden_row: Option<QuickRow>,
    pub faces: Option<&'a QuickMenuFaces>,
}

impl QuickMenu<'_> {
    pub fn draw(&self, out: &mut Vec<Draw>) {
        out.push(Draw::Rect {
            x: 0.0,
            y: 0.0,
            w: out_w() as f32,
            h: out_h() as f32,
            colour: colour(switch_style::bg()),
        });
        if let Some(faces) = self.faces {
            let (bg_tex, bg_w, bg_h) = faces.background;
            push(out, bg_tex, 0.0, 0.0, bg_w, bg_h);
        }
        out.push(Draw::Rect {
            x: 28.0,
            y: 40.0,
            w: out_w() as f32 - 56.0,
            h: 1.0,
            colour: colour(switch_style::surface_border()),
        });
        let Some(faces) = self.faces else {
            return;
        };
        let page = self.row.page_index();
        if let Some((tex, w, h)) = self
            .title_override
            .or_else(|| faces.titles.get(page).copied())
        {
            push(out, tex, 14.0, 44.0, w, h);
        }
        if let Some((chip_tex, chip_w, chip_h)) = self.platform_chip {
            let title_w = self
                .title_override
                .map_or(faces.titles[page].1, |(_, w, _)| w);
            push(
                out,
                chip_tex,
                14.0 + title_w as f32 + 14.0,
                52.0,
                chip_w,
                chip_h,
            );
        }
        let card_x = QUICK_EDGE;
        let card_right = card_x + faces.cards[0].1 as f32;
        // A row can be hidden for the current machine state (竖屏方向 without
        // an arcade pack).  Build the visible page on the stack so selection,
        // windowing and the scroll cue all follow the shortened list.
        let source = self.row.page();
        let mut visible = [self.row; 16];
        let mut visible_len = 0;
        for &row in source {
            if self.hidden_row == Some(row) {
                continue;
            }
            visible[visible_len] = row;
            visible_len += 1;
        }
        let page = &visible[..visible_len];
        let selected = page.iter().position(|row| *row == self.row).unwrap_or(0);
        let (offset, take) = page_window(page, selected);
        let pitch = quick_pitch();
        for (at, &row) in page.iter().enumerate().skip(offset).take(take) {
            let y = CARD_Y + pitch * (at - offset) as f32;
            let lit = row == self.row;
            let state = lit as usize;
            // 当前卡上不可用的行：字号照样画，但调暗、不画值也不画箭头——按下去
            // 只会弹一句原因（GB 色板遇到 CGB 增强卡就是这样）。
            let dim = if self.unavailable == Some(row) { 0.4 } else { 1.0 };
            let (card_tex, card_w, card_h) = faces.cards[state];
            if lit {
                push(out, card_tex, card_x, y, card_w, card_h);
                out.push(Draw::Rect {
                    x: card_x - 8.0,
                    y: y + (card_h as f32 - 26.0) / 2.0,
                    w: 3.0,
                    h: 26.0,
                    colour: colour([switch_style::accent()[0], switch_style::accent()[1], switch_style::accent()[2], 255]),
                });
            }
            if let Some(&(tex, w, h)) = faces.icons.get(row.index()).map(|f| &f[state]) {
                let _ = ICON_BOX;
                push_alpha(out, tex, ICON_X, y + (card_h as f32 - h as f32) / 2.0, w, h, dim);
            }
            if let Some(&(tex, w, h)) = faces.labels.get(row.index()).map(|f| &f[state]) {
                push_alpha(out, tex, LABEL_X, y + (card_h as f32 - h as f32) / 2.0, w, h, dim);
            }
            if dim < 1.0 {
                continue;
            }
            let value = match row {
                QuickRow::DateTime => self.clock.map(|c| c[state]),
                QuickRow::FcMask => self.fc_mask_value,
                QuickRow::GbMask => self.gb_mask_value,
                QuickRow::GbcMask => self.gbc_mask_value,
                QuickRow::SfcMask => self.sfc_mask_value,
                QuickRow::GbaMask => self.gba_mask_value,
                QuickRow::MdMask => self.md_mask_value,
                QuickRow::ArcadeMask => self.arcade_mask_value,
                QuickRow::NeogeoMask => self.neogeo_mask_value,
                QuickRow::Mods => self.mods_value.map(|v| v[state]),
                QuickRow::SystemUpgrade => self.version_value.map(|v| v[state]),
                QuickRow::BgmNext => self.bgm_track_value.map(|v| v[state]),
                QuickRow::ShelfSwitchSfx => self.switch_sfx_value.map(|v| v[state]),
                QuickRow::ShelfCartSfx => self.cart_sfx_value.map(|v| v[state]),
                QuickRow::ControlUp
                | QuickRow::ControlDown
                | QuickRow::ControlLeft
                | QuickRow::ControlRight
                | QuickRow::ControlA
                | QuickRow::ControlB
                | QuickRow::ControlSelect
                | QuickRow::ControlStart
                | QuickRow::ControlL
                | QuickRow::ControlR
                | QuickRow::ControlTurboA
                | QuickRow::ControlTurboB => self
                    .chord_values
                    .get(row.index())
                    .copied()
                    .flatten()
                    .map(|v| v[state])
                    .or_else(|| {
                        self.values[row.index()]
                            .and_then(|v| faces.values.get(v.index()))
                            .map(|v| v[state])
                    }),
                _ => self.values[row.index()]
                    .and_then(|v| faces.values.get(v.index()))
                    .map(|v| v[state]),
            };
            let (chevron_tex, cw, ch) = faces.carets[1][state];
            let cx = card_right - RIGHT_PAD - cw as f32;
            if let Some((tex, w, h)) = value {
                push(
                    out,
                    tex,
                    cx - 8.0 - w as f32,
                    y + (card_h as f32 - h as f32) / 2.0,
                    w,
                    h,
                );
            }
            push(
                out,
                chevron_tex,
                cx,
                y + (card_h as f32 - ch as f32) / 2.0,
                cw,
                ch,
            );
        }

        // Pages taller than the six-row window get a slim scroll bar so rows
        // below the fold are visible instead of silent.
        if page.len() > take {
            let track_x = out_w() as f32 - 16.0;
            let track_top = CARD_Y + 4.0;
            let track_h = pitch * (take - 1) as f32 + quick_card_h() as f32 - 8.0;
            let track = switch_style::ink_dim();
            out.push(Draw::Rect {
                x: track_x,
                y: track_top,
                w: 3.0,
                h: track_h,
                colour: colour([track[0], track[1], track[2], 90]),
            });
            let thumb_h = (track_h * take as f32 / page.len() as f32).max(20.0);
            let travel = (track_h - thumb_h).max(0.0);
            let steps = page.len().saturating_sub(take).max(1) as f32;
            let thumb_y = track_top + travel * offset as f32 / steps;
            let accent = switch_style::accent();
            out.push(Draw::Rect {
                x: track_x,
                y: thumb_y,
                w: 3.0,
                h: thumb_h,
                colour: colour([accent[0], accent[1], accent[2], 230]),
            });
        }

        // Old warm menu keybar: B 返回 / A 打开·调整 on the left, M 关闭 on
        // the right.  The faces still contain the keycap, now at full size.
        let legend_y = legend_y();
        let mut x = 28.0;
        if QuickRow::CPU_PERF.contains(&self.row) {
            for i in [0, 2, 4, 5] {
                let (tex, w) = faces.legend[i];
                push(out, tex, x, legend_y, w, LEGEND_H);
                x += w as f32 - 2.0 + 10.0;
            }
        } else {
            let action_idx = if self.row.is_adjust_only() { 2 } else { 1 };
            for i in [0, action_idx] {
                let (tex, w) = faces.legend[i];
                push(out, tex, x, legend_y, w, LEGEND_H);
                x += w as f32 - 2.0 + 14.0;
            }
        }
        let (close_tex, close_w) = faces.legend[3];
        push(
            out,
            close_tex,
            out_w() as f32 - 28.0 - close_w as f32,
            legend_y,
            close_w,
            LEGEND_H,
        );
    }
}

fn colour(c: [u8; 4]) -> [f32; 4] {
    [
        c[0] as f32 / 255.0,
        c[1] as f32 / 255.0,
        c[2] as f32 / 255.0,
        c[3] as f32 / 255.0,
    ]
}

pub fn row_top(row: QuickRow) -> f32 {
    CARD_Y + quick_pitch() * row.position() as f32
}

const MAX_ROWS: usize = 6;

fn page_window(page: &[QuickRow], selected: usize) -> (usize, usize) {
    let take = page.len().min(MAX_ROWS);
    if take == 0 {
        return (0, 0);
    }
    let offset = selected
        .saturating_sub(MAX_ROWS - 1)
        .min(page.len().saturating_sub(take));
    (offset, take)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_has_distinct_menu_icons() {
        let pages: [&[QuickRow]; 27] = [
            &QuickRow::MAIN,
            &QuickRow::DISPLAY,
            &QuickRow::DISPLAY_PANEL,
            &QuickRow::DISPLAY_EFFECTS,
            &QuickRow::MASKS,
            &QuickRow::SHELF,
            &QuickRow::SHELF_KEYS,
            &QuickRow::GAME,
            &QuickRow::SAVES,
            &QuickRow::SAVE_PLATFORMS,
            &QuickRow::SAVE_PLATFORM_GBA,
            &QuickRow::SAVE_PLATFORM_GB,
            &QuickRow::SAVE_PLATFORM_GBC,
            &QuickRow::SAVE_PLATFORM_FC,
            &QuickRow::SAVE_PLATFORM_SFC,
            &QuickRow::SAVE_PLATFORM_MD,
            &QuickRow::BUTTON_SETTINGS,
            &QuickRow::CONTROLS,
            &QuickRow::SHORTCUTS,
            &QuickRow::NETWORK,
            &QuickRow::LINK_TRANSFER,
            &QuickRow::SYSTEM_SETTINGS,
            &QuickRow::POWER_MANAGE,
            &QuickRow::MAINTENANCE,
            &QuickRow::CPU_PERF,
            QuickRow::THEMES,
            &QuickRow::TURBO_PLATFORMS,
        ];
        for (page_index, rows) in pages.iter().enumerate() {
            let mut seen: Vec<(MenuIcon, Badge)> = Vec::new();
            for row in *rows {
                let key = (row.menu_icon(), row.menu_badge());
                assert!(
                    !seen.contains(&key),
                    "page {page_index} repeats {key:?} for {row:?}"
                );
                seen.push(key);
            }
        }
    }

    #[test]
    fn a_thirteen_row_page_scrolls_to_keep_the_selection_on_screen() {
        assert_eq!(page_window(&QuickRow::SHORTCUTS, 0), (0, 6));
        assert_eq!(page_window(&QuickRow::SHORTCUTS, 7), (2, 6));
        assert_eq!(page_window(&QuickRow::SHORTCUTS, 8), (3, 6));
        assert_eq!(page_window(&QuickRow::SHORTCUTS, 12), (7, 6));
    }

    #[test]
    fn every_quick_row_indexes_into_the_value_table() {
        for row in QuickRow::ALL {
            assert!(
                row.index() < QuickRow::ALL.len(),
                "{row:?} is outside the value table"
            );
        }
    }

    /// 方屏上六行要铺到图例上方；两个 480 高画布的排法一个像素都不动。
    #[test]
    fn the_square_canvas_stretches_the_rows_to_the_legend() {
        use crate::canvas::{with_canvas, Canvas};

        with_canvas(Canvas::SQUARE, || {
            assert_eq!(quick_card_h(), 72);
            let pitch = quick_pitch();
            let last_bottom =
                CARD_Y + pitch * (MAX_ROWS - 1) as f32 + quick_card_h() as f32;
            assert!(
                last_bottom <= legend_y() + 1.0,
                "the last row overlaps the legend: {last_bottom} > {}",
                legend_y()
            );
            assert!(
                last_bottom >= out_h() as f32 - 40.0,
                "the last row stops short of the legend: {last_bottom}"
            );
        });
        for canvas in [Canvas::WIDE, Canvas::STANDARD] {
            with_canvas(canvas, || {
                assert_eq!(quick_card_h(), QUICK_CARD_H);
                assert_eq!(quick_pitch(), QUICK_PITCH);
                assert_eq!(row_top(QuickRow::Wifi), QUICK_TOP);
            });
        }
    }

    #[test]
    fn the_main_page_keeps_all_six_rows_visible() {
        assert_eq!(page_window(&QuickRow::MAIN, 5), (0, 6));
        assert_eq!(QuickRow::MAIN.len(), 6);
        // 画面 now holds four rows; with 竖屏方向 hidden it leaves three.
        assert_eq!(page_window(&QuickRow::DISPLAY, 3), (0, 4));
    }

    #[test]
    fn every_top_level_page_fits_the_six_row_window() {
        for page in [
            &QuickRow::DISPLAY[..],
            &QuickRow::SHELF[..],
            &QuickRow::GAME[..],
            &QuickRow::BUTTON_SETTINGS[..],
        ] {
            assert!(page.len() <= MAX_ROWS, "{page:?} would scroll");
        }
        // 网络 gained 连 WiFi 自动开 Web as a seventh row, scrolling one row
        // at the bottom while keeping WiFi 连接 pinned first.
        assert_eq!(QuickRow::NETWORK.len(), 7);
        assert_eq!(page_window(&QuickRow::NETWORK, 0), (0, 6));
        assert_eq!(page_window(&QuickRow::NETWORK, 6), (1, 6));
        // 系统设置 gained 主机模式 as a seventh row: it scrolls one row at
        // the bottom while keeping 日期与时间 pinned as the first visible row.
        assert_eq!(QuickRow::SYSTEM_SETTINGS.len(), 7);
        assert_eq!(page_window(&QuickRow::SYSTEM_SETTINGS, 0), (0, 6));
        assert_eq!(page_window(&QuickRow::SYSTEM_SETTINGS, 6), (1, 6));
    }

    #[test]
    fn every_row_sits_at_its_own_discriminant_so_no_index_moves() {
        // `index()` is the enum discriminant and the key into the value table,
        // so `ALL` must list the variants in declaration order.  New rows are
        // appended (the per-platform 按键映射 entries come after 语言), which
        // keeps every existing index stable.
        for (at, row) in QuickRow::ALL.iter().enumerate() {
            assert_eq!(row.index(), at, "{row:?} moved off its discriminant");
        }
        assert!(QuickRow::Language.index() < QuickRow::ALL.len());
        assert_eq!(QuickRow::Language.page(), &QuickRow::SYSTEM_SETTINGS[..]);
        assert!(QuickRow::SYSTEM_SETTINGS.contains(&QuickRow::Language));
        // 日期与时间 must stay first: `page_index()` reads `page()[0]`.
        assert_eq!(QuickRow::SYSTEM_SETTINGS[0], QuickRow::DateTime);
        assert_eq!(
            QuickRow::Language.page_index(),
            QuickRow::DateTime.page_index()
        );
        assert_eq!(QuickRow::Language.parent(), Some(QuickRow::SystemSettings));
        // A value row, not a page: it must not steal the A button.
        assert!(!QuickRow::Language.opens());
    }

    #[test]
    fn the_language_values_are_last_and_read_in_the_requested_language() {
        // 手柄's static P1–P4 hint was appended after the two language names;
        // every existing value index is unchanged.
        assert_eq!(
            *QuickValue::ALL.last().expect("ALL is not empty"),
            QuickValue::Controllers
        );
        assert_eq!(
            QuickValue::ALL[QuickValue::ALL.len() - 2],
            QuickValue::LanguageEn
        );
        assert_eq!(QuickValue::Controllers.text(Language::ZhCn), "P1–P4");
        assert_eq!(QuickValue::Controllers.text(Language::EnUs), "P1–P4");
        assert_eq!(QuickValue::LanguageZh.text(Language::ZhCn), "中文");
        assert_eq!(QuickValue::LanguageZh.text(Language::EnUs), "中文");
        assert_eq!(QuickValue::LanguageEn.text(Language::ZhCn), "English");
        assert_eq!(QuickValue::LanguageEn.text(Language::EnUs), "English");
        assert_eq!(QuickRow::Language.label(Language::ZhCn), "语言");
        assert_eq!(QuickRow::Language.label(Language::EnUs), "Language");
    }

    #[test]
    fn page_titles_follow_the_language() {
        for (index, key) in QuickRow::PAGE_KEYS.iter().enumerate() {
            let zh = QuickRow::page_title_at(index, Language::ZhCn);
            let en = QuickRow::page_title_at(index, Language::EnUs);
            assert_eq!(zh, slot_i18n::t(Language::ZhCn, key));
            assert_eq!(en, slot_i18n::t(Language::EnUs, key));
            assert_ne!(zh, en, "page title {key} did not switch language");
        }
    }
}

fn push(out: &mut Vec<Draw>, tex: TexId, x: f32, y: f32, w: u32, h: u32) {
    push_alpha(out, tex, x, y, w, h, 1.0);
}

/// 同上，但带透明度（不可用的行要画得淡一点）。
fn push_alpha(out: &mut Vec<Draw>, tex: TexId, x: f32, y: f32, w: u32, h: u32, alpha: f32) {
    out.push(Draw::Tex {
        x: x.round(),
        y: y.round(),
        w: w as f32,
        h: h as f32,
        tex,
        alpha,
    });
}
