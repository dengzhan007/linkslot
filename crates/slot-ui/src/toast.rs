use crate::canvas::{out_w};
use slot_i18n::Language;
use slot_store::GbPalette;

use crate::hud::HUD_INK;
use crate::plate::UndoFace;
use crate::quick_menu::palette_name;
use crate::switch_style as sw;
use crate::text;
use crate::CartFace;

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Toast {
    StateSaved,
    StateLoaded,
    NeedsGpsp,
    NoLink,
    /// The selected core (arqGBA) has no linkslot-compatible link.
    CoreNoLink,
    /// 机台（街机 / NeoGeo）没有卡带可搬，卡带传输只对白名单机种开放。
    TransferUnsupported,
    /// The extension core disappeared while the picker was open.
    CoreMissing,
    /// An extension pack was installed/removed through the Web page.
    PacksChanged,
    /// 街机服务门在设备运行中打不开。
    ServiceBusy,
    LinkEnded,
    ColourOn,
    ColourOff,
    ShaderOff,
    ShaderLcd3x,
    ShaderGrid,
    ShaderDot,
    ShaderHalftone,
    ShaderSimpletex,
    ShaderFourPass,
    ShaderReflective,
    FavoriteOn,
    FavoriteOff,
    LogDebug,
    LogDebugFailed,
    Palette(GbPalette),
    /// 这张卡不能用 DMG 色板：CGB 增强卡 / GBC 专用卡会按 CGB 模式跑，
    /// 纯 DMG 调色板对它们无效；联机时核心选项归联机方管。
    PaletteUnsupported,
    Duplicate,
    UpgradeNoPackage,
    UpgradeStarted,
    UpgradeFailed,
    /// A peer joined the game this device started.
    LinkJoined,
    /// This device started a game and the peer has not joined yet.
    LinkWaiting,
    /// Every shortcut went back to its factory chord.
    ShortcutsReset,
    /// A machine's key map went back to the default map.
    ControlsReset,
    /// The key pressed in the mapping capture panel was taken.
    ControlsPicked,
    /// The joiner's clock was set from the host's on connect.
    ClockSynced,
    /// The joiner accepted an invite and is switching carts.
    Following,
    /// The host restarted the shared cart; the joiner jumped back with it.
    HostRestarted,
    /// Cartridge transfer mode messages.
    CartTransferWaiting,
    CartTransferReady,
    CartTransferSending,
    CartTransferReceiving,
    CartTransferDone,
    CartTransferFailed,
    CartTransferDuplicate,
    CartTransferAlreadyOwned,
    CartDeleted,
    CartDeleteFailed,
    /// The clock was corrected from an SNTP server after Wi-Fi connected.
    NetworkTimeSynced,
    /// The selected game has no readable TXT guide.
    NoGuide,
    /// A theme was saved; the palette is rebuilt on the next boot.
    ThemeSaved,
    /// Folder browsing was asked for on a platform with no subdirectories.
    FolderNone,
    /// The saved folder no longer exists; the shelf fell back to 全部.
    FolderMissing,
    /// 街机选中的板没有简介：长按 B 本来什么都不会发生，明说一句。
    NoIntro,
    /// 金手指开了：这一局的成就不再发放。
    CheatsNoAchievements,
    /// 整屏截图已经写进存储卡。
    ShotSaved,
    /// 截图没写成（卡满、读回失败）。
    ShotFailed,
    /// 主机已接到对端，正在等它的联机握手。
    LinkHandshakeHost,
    /// 副机已找到主机，正在等主机的联机握手回应。
    LinkHandshakeJoin,
    /// 电缆已挂上，正在把存档与进度同步给对端或从主机恢复。
    LinkSyncing,
    /// 握手与存档同步都完成了，可以从同一帧开始玩。
    LinkReady,
    /// mGBA 上遇到无线卡：提醒再按一次 SELECT+M 切换到 gpSP。
    NeedsGpspConfirm,
    /// 已确认切换 gpSP，正在保存并重启游戏。
    SwitchingGpsp,
    /// mGBA 上遇到无线卡，但本机没有安装 gpSP 扩展核心。
    GpspMissing,
    /// 启动时发现电池存档已变，跳过旧续玩并从新电池存档启动（旧续玩已入相册）。
    ResumeFromBattery,
    /// 同上，但旧续玩转存相册失败，只保证从电池存档启动。
    ResumeFromBatteryNoArchive,
    /// 相册里手动选择了「从当前电池存档重新开始」。
    RestartedFromBattery,
    /// 手动读取了电池存档不同的旧即时存档，读取前已备份当前电池存档。
    OldStateLoadedBackedUp,
    /// 读取旧即时存档前备份当前电池存档失败，已取消读取。
    SavBackupFailed,
}

impl Toast {
    const FIXED: [Toast; 66] = [
        Toast::StateSaved,
        Toast::StateLoaded,
        Toast::NeedsGpsp,
        Toast::NoLink,
        Toast::CoreNoLink,
        Toast::TransferUnsupported,
        Toast::CoreMissing,
        Toast::PacksChanged,
        Toast::LinkEnded,
        Toast::ColourOn,
        Toast::ColourOff,
        Toast::ShaderOff,
        Toast::ShaderLcd3x,
        Toast::ShaderGrid,
        Toast::ShaderDot,
        Toast::ShaderHalftone,
        Toast::ShaderSimpletex,
        Toast::ShaderFourPass,
        Toast::FavoriteOn,
        Toast::FavoriteOff,
        Toast::LogDebug,
        Toast::LogDebugFailed,
        Toast::Duplicate,
        Toast::UpgradeNoPackage,
        Toast::UpgradeStarted,
        Toast::UpgradeFailed,
        Toast::LinkJoined,
        Toast::LinkWaiting,
        Toast::ShortcutsReset,
        Toast::ControlsReset,
        Toast::ControlsPicked,
        Toast::ClockSynced,
        Toast::Following,
        Toast::HostRestarted,
        Toast::CartTransferWaiting,
        Toast::CartTransferReady,
        Toast::CartTransferSending,
        Toast::CartTransferReceiving,
        Toast::CartTransferDone,
        Toast::CartTransferFailed,
        Toast::CartTransferDuplicate,
        Toast::CartTransferAlreadyOwned,
        Toast::CartDeleted,
        Toast::CartDeleteFailed,
        Toast::NetworkTimeSynced,
        Toast::NoGuide,
        Toast::ThemeSaved,
        Toast::FolderNone,
        Toast::FolderMissing,
        Toast::NoIntro,
        Toast::CheatsNoAchievements,
        Toast::ShotSaved,
        Toast::ShotFailed,
        Toast::ShaderReflective,
        Toast::LinkHandshakeHost,
        Toast::LinkHandshakeJoin,
        Toast::LinkSyncing,
        Toast::LinkReady,
        Toast::NeedsGpspConfirm,
        Toast::SwitchingGpsp,
        Toast::GpspMissing,
        Toast::ResumeFromBattery,
        Toast::ResumeFromBatteryNoArchive,
        Toast::RestartedFromBattery,
        Toast::OldStateLoadedBackedUp,
        Toast::SavBackupFailed,
    ];

    pub fn all() -> Vec<Toast> {
        Self::FIXED
            .into_iter()
            .chain(GbPalette::all().map(Toast::Palette))
            .collect()
    }

    /// How the notification should read at a glance.  The small row drew one
    /// neutral card and one white check for everything, so a save, a failed
    /// transfer and "shader off" all looked the same.
    pub fn tone(self) -> ToastTone {
        match self {
            // Something finished: the confirmation the player is waiting for.
            Toast::StateSaved
            | Toast::StateLoaded
            | Toast::FavoriteOn
            | Toast::LogDebug
            | Toast::ShortcutsReset
            | Toast::ClockSynced
            | Toast::LinkJoined
            | Toast::CartTransferDone
            | Toast::CartDeleted
            | Toast::NetworkTimeSynced
            | Toast::ThemeSaved
            | Toast::PacksChanged
            | Toast::ShotSaved
            | Toast::LinkReady
            | Toast::OldStateLoadedBackedUp => ToastTone::Success,
            // Something is wrong or cannot be done right now.
            Toast::NeedsGpsp
            | Toast::NeedsGpspConfirm
            | Toast::GpspMissing
            | Toast::NoLink
            | Toast::CoreNoLink
            | Toast::CoreMissing
            | Toast::ServiceBusy
            | Toast::LinkEnded
            | Toast::LogDebugFailed
            | Toast::Duplicate
            | Toast::UpgradeNoPackage
            | Toast::UpgradeFailed
            | Toast::CartTransferFailed
            | Toast::CartTransferDuplicate
            | Toast::CartTransferAlreadyOwned
            | Toast::CartDeleteFailed
            | Toast::NoGuide
            | Toast::FolderNone
            | Toast::FolderMissing
            | Toast::ShotFailed
            | Toast::ResumeFromBattery
            | Toast::ResumeFromBatteryNoArchive
            | Toast::SavBackupFailed => ToastTone::Warning,
            // A setting changed; there is nothing to celebrate or fix.
            _ => ToastTone::Info,
        }
    }

    /// How long the row stays up.  A save or a sync result answers something
    /// the player just did, so it holds longer than a settings echo.
    pub fn hold_ms(self) -> u64 {
        // These three are a persistent activity status rather than an echo:
        // the app clears them on the next stage / failure, and the hold is
        // only a safety net longer than the protocol's own timeout.
        match self {
            Toast::LinkHandshakeHost | Toast::LinkHandshakeJoin => 10_000,
            Toast::LinkSyncing => 35_000,
            _ => self.ordinary_hold_ms(),
        }
    }

    fn ordinary_hold_ms(self) -> u64 {
        match self.tone() {
            ToastTone::Success => 2400,
            ToastTone::Warning => 3000,
            ToastTone::Info => 1500,
        }
    }

    pub fn index(self) -> usize {
        match self {
            Toast::Palette(p) => Self::FIXED.len() + p.index(),
            fixed => Self::FIXED.iter().position(|t| *t == fixed).unwrap_or(0),
        }
    }

    pub fn text(self, lang: Language) -> &'static str {
        match self {
            Toast::Palette(p) => palette_name(p, lang),
            Toast::PaletteUnsupported => {
                slot_i18n::t(lang, "device.toast.palette_unsupported")
            }
            Toast::StateSaved => slot_i18n::t(lang, "device.toast.state_saved"),
            Toast::StateLoaded => slot_i18n::t(lang, "device.toast.state_loaded"),
            Toast::ShotSaved => slot_i18n::t(lang, "device.toast.shot_saved"),
            Toast::ShotFailed => slot_i18n::t(lang, "device.toast.shot_failed"),
            Toast::NeedsGpsp => slot_i18n::t(lang, "device.toast.needs_gpsp"),
            Toast::NeedsGpspConfirm => {
                slot_i18n::t(lang, "device.toast.needs_gpsp_confirm")
            }
            Toast::SwitchingGpsp => slot_i18n::t(lang, "device.toast.switching_gpsp"),
            Toast::GpspMissing => slot_i18n::t(lang, "device.toast.gpsp_missing"),
            Toast::NoLink => slot_i18n::t(lang, "device.toast.no_link"),
            Toast::CoreNoLink => slot_i18n::t(lang, "device.toast.core_no_link"),
            Toast::TransferUnsupported => {
                slot_i18n::t(lang, "device.toast.transfer_unsupported")
            }
            Toast::CoreMissing => slot_i18n::t(lang, "device.toast.core_missing"),
            Toast::PacksChanged => slot_i18n::t(lang, "device.toast.packs_changed"),
            Toast::ServiceBusy => slot_i18n::t(lang, "device.toast.service_busy"),
            Toast::LinkEnded => slot_i18n::t(lang, "device.toast.link_ended"),
            Toast::ColourOn => slot_i18n::t(lang, "device.toast.colour_on"),
            Toast::ColourOff => slot_i18n::t(lang, "device.toast.colour_off"),
            Toast::ShaderOff => slot_i18n::t(lang, "device.toast.shader_off"),
            Toast::ShaderLcd3x => slot_i18n::t(lang, "device.toast.shader_lcd3x"),
            Toast::ShaderGrid => slot_i18n::t(lang, "device.toast.shader_grid"),
            Toast::ShaderDot => slot_i18n::t(lang, "device.toast.shader_dot"),
            Toast::ShaderHalftone => slot_i18n::t(lang, "device.toast.shader_halftone"),
            Toast::ShaderSimpletex => slot_i18n::t(lang, "device.toast.shader_simpletex"),
            Toast::ShaderFourPass => slot_i18n::t(lang, "device.toast.shader_four_pass"),
            Toast::ShaderReflective => slot_i18n::t(lang, "device.toast.shader_reflective"),
            Toast::FavoriteOn => slot_i18n::t(lang, "device.toast.favorite_on"),
            Toast::FavoriteOff => slot_i18n::t(lang, "device.toast.favorite_off"),
            Toast::LogDebug => slot_i18n::t(lang, "device.toast.log_debug"),
            Toast::LogDebugFailed => slot_i18n::t(lang, "device.toast.log_debug_failed"),
            Toast::Duplicate => slot_i18n::t(lang, "device.toast.duplicate"),
            Toast::UpgradeNoPackage => slot_i18n::t(lang, "device.toast.upgrade_no_package"),
            Toast::UpgradeStarted => slot_i18n::t(lang, "device.toast.upgrade_started"),
            Toast::UpgradeFailed => slot_i18n::t(lang, "device.toast.upgrade_failed"),
            Toast::LinkJoined => slot_i18n::t(lang, "device.toast.link_joined"),
            Toast::LinkWaiting => slot_i18n::t(lang, "device.toast.link_waiting"),
            Toast::ShortcutsReset => slot_i18n::t(lang, "device.toast.shortcuts_reset"),
            Toast::ControlsReset => slot_i18n::t(lang, "device.toast.controls_reset"),
            Toast::ControlsPicked => slot_i18n::t(lang, "device.app.toast.controls_picked"),
            Toast::ClockSynced => slot_i18n::t(lang, "device.toast.clock_synced"),
            Toast::Following => slot_i18n::t(lang, "device.toast.following"),
            Toast::HostRestarted => slot_i18n::t(lang, "device.toast.host_restarted"),
            Toast::CartTransferWaiting => slot_i18n::t(lang, "device.toast.cart_transfer_waiting"),
            Toast::CartTransferReady => slot_i18n::t(lang, "device.toast.cart_transfer_ready"),
            Toast::CartTransferSending => slot_i18n::t(lang, "device.toast.cart_transfer_sending"),
            Toast::CartTransferReceiving => {
                slot_i18n::t(lang, "device.toast.cart_transfer_receiving")
            }
            Toast::CartTransferDone => slot_i18n::t(lang, "device.toast.cart_transfer_done"),
            Toast::CartTransferFailed => slot_i18n::t(lang, "device.toast.cart_transfer_failed"),
            Toast::CartTransferDuplicate => {
                slot_i18n::t(lang, "device.toast.cart_transfer_duplicate")
            }
            Toast::CartTransferAlreadyOwned => {
                slot_i18n::t(lang, "device.toast.cart_transfer_already_owned")
            }
            Toast::CartDeleted => slot_i18n::t(lang, "device.toast.cart_deleted"),
            Toast::CartDeleteFailed => slot_i18n::t(lang, "device.toast.cart_delete_failed"),
            Toast::NetworkTimeSynced => slot_i18n::t(lang, "device.toast.network_time_synced"),
            Toast::NoGuide => slot_i18n::t(lang, "device.toast.no_guide"),
            Toast::ThemeSaved => slot_i18n::t(lang, "device.toast.theme_saved"),
            Toast::FolderNone => slot_i18n::t(lang, "device.toast.folder_none"),
            Toast::FolderMissing => slot_i18n::t(lang, "device.toast.folder_missing"),
            Toast::NoIntro => slot_i18n::t(lang, "device.toast.no_intro"),
            Toast::CheatsNoAchievements => slot_i18n::t(lang, "device.toast.cheats_no_ach"),
            Toast::LinkHandshakeHost => slot_i18n::t(lang, "device.toast.link_handshake_host"),
            Toast::LinkHandshakeJoin => slot_i18n::t(lang, "device.toast.link_handshake_join"),
            Toast::LinkSyncing => slot_i18n::t(lang, "device.toast.link_syncing"),
            Toast::LinkReady => slot_i18n::t(lang, "device.toast.link_ready"),
            Toast::ResumeFromBattery => {
                slot_i18n::t(lang, "device.toast.resume_from_battery")
            }
            Toast::ResumeFromBatteryNoArchive => {
                slot_i18n::t(lang, "device.toast.resume_from_battery_no_archive")
            }
            Toast::RestartedFromBattery => {
                slot_i18n::t(lang, "device.toast.restarted_from_battery")
            }
            Toast::OldStateLoadedBackedUp => {
                slot_i18n::t(lang, "device.toast.old_state_loaded_backed_up")
            }
            Toast::SavBackupFailed => {
                slot_i18n::t(lang, "device.toast.sav_backup_failed")
            }
        }
    }
}

const TOAST_W: u32 = 360;
const TOAST_H: u32 = 22;
const TOAST_PX: f32 = 14.0;
const TOAST_MIN_PX: f32 = 11.0;

/// The three readings a toast can have.  The colour and the glyph both follow
/// it, so the row is recognisable before the eye reaches the text.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum ToastTone {
    Success,
    Warning,
    Info,
}

/// Success green, the same family as the achievement check and the sync bar.
const OK_INK: [u8; 3] = [0x4f, 0xcf, 0xa0];
/// The quiet tone: a status line, not a result.
const QUIET_INK: [u8; 3] = [0x9a, 0x9a, 0xa2];

fn tone_ink(tone: ToastTone) -> [u8; 3] {
    match tone {
        ToastTone::Success => OK_INK,
        ToastTone::Warning => sw::accent(),
        ToastTone::Info => QUIET_INK,
    }
}

fn rgba(ink: [u8; 3]) -> [u8; 4] {
    [ink[0], ink[1], ink[2], 255]
}

/// Mix `ink` into `base` by `amount` (0..1), keeping the base's alpha.
fn tint(base: [u8; 4], ink: [u8; 3], amount: f32) -> [u8; 4] {
    let mix = |a: u8, b: u8| (a as f32 * (1.0 - amount) + b as f32 * amount).round() as u8;
    [
        mix(base[0], ink[0]),
        mix(base[1], ink[1]),
        mix(base[2], ink[2]),
        base[3],
    ]
}

/// The card's plate and rim for a tone: success and warning are tinted so the
/// row is recognisable from its colour alone, before the text is read.
fn tone_card(tone: ToastTone) -> ([u8; 4], [u8; 4]) {
    match tone {
        ToastTone::Success => (
            tint(sw::surface(), OK_INK, 0.16),
            tint(sw::surface_border(), OK_INK, 0.65),
        ),
        ToastTone::Warning => (
            tint(sw::surface(), sw::accent(), 0.16),
            tint(sw::surface_border(), sw::accent(), 0.65),
        ),
        ToastTone::Info => (sw::surface(), sw::surface_border()),
    }
}

/// The shared notification plate: a rounded card with the tone's tint.
fn tone_plate(w: u32, h: u32, tone: ToastTone) -> UndoFace {
    let mut face = UndoFace {
        rgba: vec![0u8; (w * h * 4) as usize],
        w,
        h,
    };
    let (fill, rim) = tone_card(tone);
    sw::fill_round(&mut face, 0.0, 0.0, w as f32, h as f32, 10.0, rim);
    sw::fill_round(
        &mut face,
        1.0,
        1.0,
        w as f32 - 2.0,
        h as f32 - 2.0,
        9.0,
        fill,
    );
    face
}

/// The left rule every notification row carries, in the tone's colour.
fn draw_rule(face: &mut UndoFace, tone: ToastTone, h: u32) {
    let ink = tone_ink(tone);
    let top = (h as f32 - 24.0) / 2.0;
    sw::fill_round(face, 8.0, top, 3.0, 24.0, 1.5, rgba(ink));
}

/// A filled disc with a white mark inside: a check for success, an exclamation
/// for a warning.  The quiet tone keeps the plain check.
fn draw_badge(face: &mut UndoFace, tone: ToastTone) {
    let ink = tone_ink(tone);
    match tone {
        ToastTone::Success | ToastTone::Warning => {
            sw::fill_round(face, 14.0, 11.0, 18.0, 18.0, 9.0, rgba(ink));
        }
        ToastTone::Info => {}
    }
    let white = rgba(HUD_INK);
    match tone {
        ToastTone::Warning => {
            kb_fill(face, 21.5, 15.0, 3.0, 7.0, white);
            kb_fill(face, 21.5, 24.0, 3.0, 3.0, white);
        }
        _ => {
            for (dx, dy) in [
                (2.0, 9.0),
                (4.0, 11.0),
                (6.0, 13.0),
                (8.0, 11.0),
                (10.0, 9.0),
                (12.0, 7.0),
            ] {
                kb_fill(face, 14.0 + dx, 11.0 + dy, 2.0, 2.0, white);
            }
        }
    }
}

/// A toast sits directly under the 36 px clock/battery strip: all notifications
/// and the volume/brightness/rewind bar share this top stack.  No notice is
/// left floating over the bottom key legend.
pub const TOAST_TOP: f32 = 36.0;

struct Setting {
    w: u32,
    h: u32,
    px: f32,
    min_px: f32,
}

fn setting(_toast: Toast) -> Setting {
    Setting {
        w: TOAST_W,
        h: TOAST_H,
        px: TOAST_PX,
        min_px: TOAST_MIN_PX,
    }
}

pub fn toast_rect(toast: Toast) -> (f32, f32, f32, f32) {
    let (w, h) = toast_box(toast);
    let (w, h) = (w as f32, h as f32);
    ((out_w() as f32 - w) / 2.0, TOAST_TOP, w, h)
}

/// The storage-card alarm: a persistent large notification in the top stack.
pub fn alarm_rect() -> (f32, f32, f32, f32) {
    let (w, h) = (crate::notice::NOTICE_W, crate::notice::NOTICE_H);
    ((out_w() as f32 - w) / 2.0, TOAST_TOP, w, h)
}

const TOAST_PAD: u32 = 9;

pub fn toast_box(toast: Toast) -> (u32, u32) {
    let s = setting(toast);
    (s.w + 2 * TOAST_PAD, s.h + 2 * TOAST_PAD)
}

pub fn toast_face(toast: Toast, lang: Language) -> CartFace {
    let Some(font) = text::label_font() else {
        return CartFace {
            rgba: Vec::new(),
            w: 0,
            h: 0,
        };
    };
    let s = setting(toast);
    let (w, h) = toast_box(toast);
    let tone = toast.tone();
    let mut face = tone_plate(w, h, tone);
    draw_rule(&mut face, tone, h);
    draw_badge(&mut face, tone);
    let text_x = 38.0;
    let text_w = w.saturating_sub(50);
    let layout = text::fit(font, toast.text(lang), text_w as f32, 1, s.px, s.min_px);
    let mut title = UndoFace {
        rgba: vec![0u8; (text_w * s.h * 4) as usize],
        w: text_w,
        h: s.h,
    };
    text::draw_left(&mut title.rgba, text_w, s.h, &layout, HUD_INK, 0.0);
    blit_face(&mut face, &title, text_x as u32, TOAST_PAD);
    let (face_w, face_h) = (face.w, face.h);
    CartFace {
        rgba: face.rgba,
        w: face_w,
        h: face_h,
    }
}

/// 动态文案的通知条：与内置 Toast 共用同一块底板、左侧色条与徽章，
/// 用于应用启动失败等运行时拼出来的错误提示（不扩 `Toast` 枚举）。
pub fn notice_face(text: &str, tone: ToastTone) -> CartFace {
    let Some(font) = text::label_font() else {
        return CartFace {
            rgba: Vec::new(),
            w: 0,
            h: 0,
        };
    };
    let s = setting(Toast::StateSaved);
    let (w, h) = toast_box(Toast::StateSaved);
    let mut face = tone_plate(w, h, tone);
    draw_rule(&mut face, tone, h);
    draw_badge(&mut face, tone);
    let text_x = 38.0;
    let text_w = w.saturating_sub(50);
    let layout = text::fit(font, text, text_w as f32, 1, s.px, s.min_px);
    let mut title = UndoFace {
        rgba: vec![0u8; (text_w * s.h * 4) as usize],
        w: text_w,
        h: s.h,
    };
    text::draw_left(&mut title.rgba, text_w, s.h, &layout, HUD_INK, 0.0);
    blit_face(&mut face, &title, text_x as u32, TOAST_PAD);
    let (face_w, face_h) = (face.w, face.h);
    CartFace {
        rgba: face.rgba,
        w: face_w,
        h: face_h,
    }
}

/// Top-stack notification shown while MENU is held in a running game. It uses
/// the ordinary notification plate, but carries only one centered status line:
/// no rule, badge, title or hint. The slim progress track is baked in; the
/// caller paints its accent-coloured fill at frame rate.
pub const EXIT_STATUS_W: u32 = TOAST_W + 2 * TOAST_PAD;
pub const EXIT_STATUS_H: u32 = TOAST_H + 2 * TOAST_PAD;
/// Fill area relative to the notification face: `[x, y, w, h]`.
pub const EXIT_STATUS_BAR: [f32; 4] = [18.0, 31.0, 342.0, 4.0];

pub fn exit_status_rect() -> (f32, f32, f32, f32) {
    (
        (out_w() as f32 - EXIT_STATUS_W as f32) / 2.0,
        TOAST_TOP,
        EXIT_STATUS_W as f32,
        EXIT_STATUS_H as f32,
    )
}

pub fn exit_status_fill() -> [f32; 4] {
    let accent = sw::accent();
    [
        accent[0] as f32 / 255.0,
        accent[1] as f32 / 255.0,
        accent[2] as f32 / 255.0,
        1.0,
    ]
}

pub fn exit_status_face(lang: Language) -> UndoFace {
    let mut face = tone_plate(EXIT_STATUS_W, EXIT_STATUS_H, ToastTone::Info);
    if let Some(font) = text::label_font() {
        let text_w = EXIT_STATUS_W - 36;
        let layout = text::fit(
            font,
            slot_i18n::t(lang, "device.quick.nav.exit_status"),
            text_w as f32,
            1,
            TOAST_PX,
            TOAST_MIN_PX,
        );
        let mut title = UndoFace {
            rgba: vec![0u8; (text_w * 26 * 4) as usize],
            w: text_w,
            h: 26,
        };
        text::draw_centred(&mut title.rgba, text_w, 26, &layout, HUD_INK);
        blit_face(&mut face, &title, 18, 3);
    }
    let [bx, by, bw, bh] = EXIT_STATUS_BAR;
    sw::fill_round(
        &mut face,
        bx,
        by,
        bw,
        bh,
        bh / 2.0,
        sw::surface_border(),
    );
    face
}

/// A sync result on the small 378x40 notification shell: the same card as the
/// transient toasts.  A finished sync is a success, so it gets the green rule
/// and the filled check exactly like a saved state does.
pub fn small_result_face(text: &str) -> CartFace {
    small_face(text, SmallGlyph::Check, ToastTone::Success)
}

/// The persistent "mod is running" status on the small shell: a cartridge and
/// the current stage line.
pub fn small_status_face(text: &str) -> CartFace {
    small_face(text, SmallGlyph::Cart, ToastTone::Info)
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum SmallGlyph {
    Check,
    Cart,
}

fn small_face(text: &str, glyph: SmallGlyph, tone: ToastTone) -> CartFace {
    let Some(font) = text::label_font() else {
        return CartFace {
            rgba: Vec::new(),
            w: 0,
            h: 0,
        };
    };
    let (w, h) = crate::toast::toast_box(Toast::StateSaved);
    let mut face = tone_plate(w, h, tone);
    draw_rule(&mut face, tone, h);
    let white = [HUD_INK[0], HUD_INK[1], HUD_INK[2], 255];
    if glyph == SmallGlyph::Check {
        draw_badge(&mut face, tone);
    } else {
        // A tiny cartridge outline: body, label window, bottom notch.
        kb_fill(&mut face, 14.0, 11.0, 12.0, 2.0, white);
        kb_fill(&mut face, 14.0, 11.0, 2.0, 16.0, white);
        kb_fill(&mut face, 24.0, 11.0, 2.0, 16.0, white);
        kb_fill(&mut face, 14.0, 25.0, 12.0, 2.0, white);
        kb_fill(&mut face, 17.0, 15.0, 6.0, 2.0, white);
    }
    let text_w = w.saturating_sub(50);
    let layout = text::fit(font, text, text_w as f32, 1, TOAST_PX, TOAST_MIN_PX);
    let mut title = UndoFace {
        rgba: vec![0u8; (text_w * 22 * 4) as usize],
        w: text_w,
        h: 22,
    };
    text::draw_left(&mut title.rgba, text_w, 22, &layout, HUD_INK, 0.0);
    blit_face(&mut face, &title, 38, TOAST_PAD);
    let (face_w, face_h) = (face.w, face.h);
    CartFace {
        rgba: face.rgba,
        w: face_w,
        h: face_h,
    }
}

fn kb_fill(face: &mut UndoFace, x: f32, y: f32, w: f32, h: f32, colour: [u8; 4]) {
    for py in y as u32..(y + h) as u32 {
        for px in x as u32..(x + w) as u32 {
            if px < face.w && py < face.h {
                let at = ((py * face.w + px) * 4) as usize;
                face.rgba[at..at + 4].copy_from_slice(&colour);
            }
        }
    }
}

fn blit_face(dst: &mut UndoFace, src: &UndoFace, x: u32, y: u32) {
    for sy in 0..src.h {
        for sx in 0..src.w {
            let di = (((y + sy) * dst.w + x + sx) * 4) as usize;
            let si = ((sy * src.w + sx) * 4) as usize;
            let a = src.rgba[si + 3] as u32;
            if a == 0 {
                continue;
            }
            for c in 0..3 {
                dst.rgba[di + c] =
                    ((src.rgba[si + c] as u32 * a + dst.rgba[di + c] as u32 * (255 - a) + 127)
                        / 255) as u8;
            }
            dst.rgba[di + 3] = 255;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ink_width(toast: Toast) -> u32 {
        let font = text::label_font().expect("label font");
        let s = setting(toast);
        let layout = text::fit(
            font,
            toast.text(Language::ZhCn),
            s.w as f32,
            1,
            s.px,
            s.min_px,
        );
        let cov = text::coverage(s.w, s.h, &layout);
        let cols: Vec<u32> = (0..s.w)
            .filter(|x| (0..s.h).any(|y| cov[(y * s.w + x) as usize] > 0))
            .collect();
        match (cols.first(), cols.last()) {
            (Some(a), Some(b)) => b - a + 1,
            _ => 0,
        }
    }

    fn ink_rows(face: &CartFace) -> (u32, u32) {
        let mut first = None;
        let mut last = 0;
        for y in 0..face.h {
            let inked = (0..face.w).any(|x| face.rgba[((y * face.w + x) * 4 + 3) as usize] > 0);
            if inked {
                first.get_or_insert(y);
                last = y;
            }
        }
        (first.unwrap_or(0), last)
    }

    fn ink_height_at(toast: Toast, px: f32) -> u32 {
        let font = text::label_font().expect("label font");
        let layout = text::fit(font, toast.text(Language::ZhCn), TOAST_W as f32, 1, px, px);
        let cov = text::coverage(TOAST_W, TOAST_H, &layout);
        let rows: Vec<u32> = (0..TOAST_H)
            .filter(|y| (0..TOAST_W).any(|x| cov[(y * TOAST_W + x) as usize] > 0))
            .collect();
        match (rows.first(), rows.last()) {
            (Some(a), Some(b)) => b - a + 1,
            _ => 0,
        }
    }

    #[test]
    fn the_ended_line_is_rastered_the_size_the_others_are() {
        let ended = toast_face(Toast::LinkEnded, Language::ZhCn);
        let saved = toast_face(Toast::StateSaved, Language::ZhCn);
        assert_eq!(
            (ended.w, ended.h),
            (saved.w, saved.h),
            "one box holds every banner"
        );
        let (top, bottom) = ink_rows(&ended);
        assert!(bottom > top, "the line rastered to nothing at all");

        let shipped = ink_height_at(Toast::LinkEnded, TOAST_PX);
        let shrunk = ink_height_at(Toast::LinkEnded, TOAST_MIN_PX);
        assert!(
            shipped > shrunk,
            "the shipped line is no taller than the {TOAST_MIN_PX} px fallback: {shipped} against {shrunk}"
        );
        let reference = ink_height_at(Toast::StateSaved, TOAST_PX);
        assert!(
            shipped.abs_diff(reference) <= 1,
            "LINK ENDED is {shipped} px of ink where STATE SAVED is {reference}"
        );
    }

    #[test]
    fn every_toast_is_set_at_full_size() {
        let font = text::label_font().expect("label font");
        for t in Toast::all() {
            let s = setting(t);
            let layout = text::fit(font, t.text(Language::ZhCn), s.w as f32, 1, s.px, s.min_px);
            assert_eq!(
                layout.px,
                s.px,
                "{:?} ({:?}) was shrunk to {} px to fit {}",
                t,
                t.text(Language::ZhCn),
                layout.px,
                s.w
            );
            assert_eq!(layout.lines.len(), 1, "{t:?} wrapped onto a second line");
            let w = ink_width(t);
            assert!(w <= s.w, "{:?} is {w} px wide in a {} px box", t, s.w);
        }
    }
}
