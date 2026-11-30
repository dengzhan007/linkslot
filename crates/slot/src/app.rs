use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;

use slot_gfx::{OUT_H, OUT_W};
use slot_i18n::Language;
use slot_input::{Action, Btn, MUTE_CHORD_MS};
use slot_power::{Battery, Charge, LedState, LidPolicy, Power, RepairResult};
use slot_retro::{LinkChannel, NETPACKET_RELIABLE};
use slot_store::{
    format_stamp, read_slot_state, scan, write_slot_state, Binding, CarouselAction, CarouselKeys,
    Cart, CartModel, Controls, Core, Device, FolderCatalog, GbPalette, GameButton, Modifier,
    Platform, Recent,
    ResumeKind, Shader, Shortcut, ShortcutKeys, SlotState, StateEntry, StateRing, Theme,
    ThemePreset, BLUE_LIGHT_MAX, BRIGHTNESS_MAX, FF_SPEEDS, RING_MAX, VOLUME_MAX,
};
use slot_ui::{
    board_from_for, board_zoom, draw_backdrop, draw_empty_slot_with, draw_shelf_legend,
    draw_about, draw_slot_name, ease, grown, lid_at, lid_from_for, lift_of, on_board_for,
    shelf_cart_at, ClockPicker,
    Draw, FfState, GbShell, Hud, HudKind, Icon, LinkBadge, Millis, Placed, Polaroids, PowerChoice,
    QuickMenu, QuickMenuFaces, QuickRow, QuickValue, Refusal, Shelf, SlotChrome, StatusBar, TexId,
    Toast, BOARD_W, BOARD_X, CART_W, CHIP_H, CHIP_U, CHIP_V, CHIP_W, HINT_EDGE, HINT_H, HOP_LIFT,
    SHADOW_H, SHADOW_W, SOCKET_H, SOCKET_U, SOCKET_V, SOCKET_W, TURN_PAD,
};

use crate::audio::Sfx;

/// Cartridge scan started while the GL context is still being created.
static PREFETCH_SCAN: OnceLock<Mutex<Option<(PathBuf, std::thread::JoinHandle<Vec<Cart>>)>>> =
    OnceLock::new();
use crate::boot_mods::{BootJob, BootSchedule};
use crate::cart_transfer::{Stage as TransferStage, Transfer, TransferMode};
use crate::core_picker::{Chip, CorePicker, Outcome, Press, ThreeLayout, CLOSE_MS, OPEN_MS};
use crate::link_kind::{link_carried, link_kind, serial_option, LinkKind};
use crate::link_radio::{radio_jobs, LinkRole, RadioJob, RadioJobs};
use crate::link_screen::LinkSprites;
use crate::link_start::{
    link_port, LinkFail, LinkProgress, LinkStarter, LinkStep, LinkTransport, RoomProgress,
    RoomStarter,
};
use crate::linkcfg;
use crate::rom_id::{self, Digest};
use crate::persist::{self, Snapshot};
use crate::rom_index::RomIndex;
use crate::sync_job::{
    ConflictInfo, Direction, ExpectedVersions, Resolve, ResolveSpec, SyncLauncher, SyncOutcome,
    SyncRequest, SyncRequestMode, SyncResult, SyncRun, SyncStage, SyncUpdate, SystemLauncher,
    UnitKind, VersionInfo, WifiWarmup, SYNC_HOLD_MS, SYNC_RESULT_MS, SYNC_TIMEOUT_MS,
};
use crate::video_mode::{self, VideoMode};
use crate::web::WebServer;
use crate::wifi_job::{self, WifiJob, WifiMsg, WifiStatus};

/// Retry a failed automatic SNTP lookup this often while Wi-Fi stays up.
const CLOCK_SYNC_RETRY_MS: Millis = 10 * 60 * 1000;
/// Anything before 2020 is a dead RTC, not a real user clock.  Fall back to the
/// firmware's build timestamp until Wi-Fi SNTP supplies the real time.
const CLOCK_FLOOR: i64 = 1_577_836_800;
/// Re-sync a healthy clock this often.
const CLOCK_SYNC_REFRESH_MS: Millis = 6 * 60 * 60 * 1000;
/// Used when the player never picked a timezone and IP geolocation is
/// unavailable.  The target device is a China-market handheld.
const DEFAULT_UTC_OFFSET_MIN: i16 = 480;

/// Pick the offset a successful network sync should apply.  An explicit
/// timezone is preserved unless the player turned on the Web force switch.
fn network_clock_offset(
    timezone_explicit: bool,
    force_network_time: bool,
    detected: Option<i16>,
    current: i16,
) -> i16 {
    if force_network_time || !timezone_explicit {
        detected.unwrap_or(DEFAULT_UTC_OFFSET_MIN)
    } else {
        current
    }
}

/// How often the shelf stats `linkSlot/Config/language.txt` looking for a change made
/// from the Web page.  One `metadata` call a second is invisible; a read per
/// frame would walk the card while a game runs.
const LANGUAGE_POLL_MS: Millis = 1_000;

pub const INSERT_S: f32 = 0.73;
/// Sync screen power-on/off: the same beat as a game launch.
const SYNC_FADE_S: f32 = 0.22;
/// The card swap behind the selected game card.
const SYNC_SWAP_S: f32 = 0.18;
/// The chosen network cartridge goes into the slot with the same 0.73s
/// launch beat.
const SYNC_INSERT_S: f32 = INSERT_S;
/// Open PCB, pulse the network chip, close the shell, then insert.
const SYNC_OPENING_S: f32 = 1.20;
/// Start the chip preview this long before the long-press threshold.  The PCB
/// only holds the screen for a short beat before the chip takes over.
const SYNC_PREVIEW_MS: u64 = 1_100;
/// The zoom finishes at this share of the preview window, leaving a short beat
/// with the chip fully open before the threshold lands.
const SYNC_ZOOM_SHARE: f32 = 0.75;
/// Power-on fade for the pin-1 lamp once the chip is in front.
const SYNC_MARK_FADE_S: f32 = 0.08;

/// Preview progress after the initial cartridge-opening beat.
fn sync_preview_at(elapsed: Millis) -> f32 {
    let start = SYNC_HOLD_MS.saturating_sub(SYNC_PREVIEW_MS);
    let span = SYNC_PREVIEW_MS.max(1) as f32;
    (elapsed.saturating_sub(start) as f32 / span).clamp(0.0, 1.0)
}
/// Zoom the sync chip into the foreground from the PCB page.
const SYNC_PICKER_ZOOM_S: f32 = 0.40;
/// The cartridge reaches the slot lip on the launch curve.
const SYNC_SEAT_S: f32 = SEATED_AT;
/// The sync animation pulls the game card from the slot to its left-side
/// stage position.
const INSERT_HOLD_S: f32 = 0.28;

pub const SEATED_AT: f32 = INSERT_S - INSERT_HOLD_S;

pub const EJECT_S: f32 = SEATED_AT;

/// Keep the card seated this long after the peer reports that it already owns
/// the ROM, so the player can read the reason before it is ejected.
pub const TRANSFER_DUPLICATE_HOLD_MS: Millis = 1_000;

/// Even a tiny FC ROM keeps the transfer screen up this long, so the player
/// can read the progress instead of seeing a one-frame flash.
pub const TRANSFER_MIN_VISIBLE_MS: Millis = 1_000;

/// A status card slides down from this far above the screen when a room or
/// folder opens.  The transfer room and the folder header share the slow beat
/// so entering and leaving either screen reads as a deliberate curtain.
pub const HEADER_SLIDE_PX: f32 = 90.0;
const HEADER_SLIDE_MS: Millis = 450;

/// Where the frontend rests the transfer-room card (just below the 36 px
/// clock/battery strip).  Its height comes from the shared face size.
pub const TRANSFER_HEADER_Y: f32 = 40.0;
/// Air kept between that card and a full-size cartridge in the room.
const TRANSFER_HEADER_GAP: f32 = 8.0;
/// Air between the rows of the top notification stack.
const TOP_STACK_GAP: f32 = 8.0;

/// Vertical slots of the top notification stack, top to bottom: the storage
/// alarm, the notice/achievement card, the toast, then the volume/brightness/
/// rewind bar.  Every row is optional; the stack closes the gaps.
#[derive(Clone, Copy, Debug, Default)]
struct TopStack {
    alarm: Option<f32>,
    notice: Option<f32>,
    toast: Option<f32>,
    bar: Option<f32>,
}

const EJECT_HOLD_S: f32 = 0.35;

const POWER_ON_S: f32 = 0.22;

const POWER_OFF_S: f32 = 0.16;

const VOLUME_STEP: u8 = 5;

const AUTOSAVE_MS: Millis = 60_000;
const CARD_CHECK_MS: Millis = 2_000;

const BATTERY_CRITICAL: u8 = 5;

const BATTERY_POLL_MS: Millis = 10_000;

const CHARGE_POLL_MS: Millis = 1_000;
const HEADPHONES_POLL_MS: Millis = 500;
/// How often the shelf header re-reads the Wi-Fi carrier state.
const WIFI_POLL_MS: Millis = 2_000;

const BATTERY_LOW: u8 = 20;

pub const UNDO_GRACE_MS: Millis = 30_000;

pub const LINK_LOST_MS: Millis = 2000;

const PLAY_HOLD_MS: Millis = 500;
/// Long-pressing SELECT on the shelf enters or leaves folder browsing.
const FOLDER_HOLD_MS: Millis = 1_000;
/// The progress bar stays hidden for this long so a tap cannot flash it.
const FOLDER_HINT_DELAY_MS: Millis = 120;
/// Releasing before the hold completes fades the bar instead of snapping it off.
const FOLDER_HOLD_FADE_MS: Millis = 80;
const FOLDER_GROUP_ANIM_MS: Millis = 120;
/// Faces belonging to the filtered shelf use a shelf index outside the real
/// rack table, so the full library's textures stay keyed as before.
const FOLDER_VIEW_SHELF: usize = usize::MAX;
/// Hold B this long to commit to the intro; the bar and the animation both
/// start on the press and finish together at this mark.
const INTRO_HOLD_MS: Millis = 800;
/// A short still beat so the press registers before the cartridge moves.
const INTRO_ANTICIPATION_MS: Millis = 100;
/// Pull the cartridge out toward the viewer (no flip to the back).
const INTRO_CART_PULL_MS: Millis = 160;
/// Pull the page out of the slot as a narrow edge, then let it grow.
const INTRO_PAGE_EMERGE_MS: Millis = 500;
const INTRO_OPEN_MS: Millis = INTRO_HOLD_MS;
const _: () = assert!(INTRO_ANTICIPATION_MS + INTRO_CART_PULL_MS
    + INTRO_PAGE_EMERGE_MS
    <= INTRO_OPEN_MS);
/// Releasing B before this point plays the beat backwards; after it the
/// opening finishes on its own ("a third of the page is already out").
const INTRO_COMMIT_MS: Millis =
    INTRO_ANTICIPATION_MS + INTRO_CART_PULL_MS + INTRO_PAGE_EMERGE_MS / 3;
/// Releasing B early plays the whole beat backwards over this span.
const INTRO_CANCEL_MS: Millis = 220;
const INTRO_CLOSE_MS: Millis = 420;
/// The final page plate the slot-emerge animation grows into.
const INTRO_PLATE_W: f32 = 640.0;
const INTRO_PLATE_H: f32 = 420.0;
/// One paper colour for the back label, the paper tab and the card itself.
pub const INTRO_PAPER: [u8; 4] = [240, 232, 219, 255];
pub const INTRO_PAPER_BORDER: [u8; 4] = [212, 186, 159, 255];
/// Ink on that paper; kept for the small cartridge-label art.
pub const INTRO_INK: [u8; 3] = [56, 28, 20];
/// Dark dossier surface for the detail card.
pub const INTRO_PANEL: [u8; 4] = [0x26, 0x26, 0x2b, 255];
pub const INTRO_PANEL_EDGE: [u8; 4] = [0x3a, 0x3a, 0x42, 255];
pub const INTRO_TEXT: [u8; 3] = [0xf4, 0xf4, 0xf1];
pub const INTRO_MUTED: [u8; 3] = [0xa6, 0xa6, 0xad];
pub const INTRO_DIM: [u8; 3] = [0x74, 0x74, 0x7c];
pub const INTRO_TRACK: [u8; 3] = [0x3a, 0x3a, 0x42];

/// 街机简介卡：文字区在卡槽卡（348,320,364,108）的槽口下面，和 `draw_arcade`
/// 的卡内布局一致。`W/H` 是可见文字区，`PX` 是字号，`HOLD_MS` 是长按 B 的门槛。
pub(crate) const ARCADE_INTRO_PX: f32 = 12.0;
pub(crate) const ARCADE_INTRO_W: u32 = 340;
pub(crate) const ARCADE_INTRO_H: u32 = 74;
pub(crate) const ARCADE_INTRO_HOLD_MS: u64 = 650;

/// 简介框一次能显示的行数（行高取字体度量，和 `frontend` 烤贴图时一致）。
fn arcade_intro_visible_lines() -> usize {
    let line_h = slot_ui::text::line_height(ARCADE_INTRO_PX).max(1.0);
    ((ARCADE_INTRO_H as f32 / line_h).floor() as usize).max(1)
}

/// 核心刚起来时还在开机自检，早投的币会被机器丢掉：第一枚补币前先等一会儿。
pub(crate) const ARCADE_COIN_DELAY_MS: Millis = 1200;
/// 两枚补币之间的间隔（也是 SELECT 的松开时长）。
pub(crate) const ARCADE_COIN_GAP_MS: Millis = 300;
/// 一枚补币按住 SELECT 的时长：FBNeo 按帧采样，40ms 够跨两帧。
pub(crate) const ARCADE_COIN_HOLD_MS: Millis = 40;

/// 投币瞬间 CREDIT 计数的放大倍率：在入槽之后 0.14 s 内 1 → 1.18 → 1。
fn credit_pop(coin_anim: f32) -> f32 {
    if coin_anim <= 0.0 {
        return 1.0;
    }
    let p = 1.0 - (coin_anim / crate::arcade::COIN_ANIM_SECS).clamp(0.0, 1.0);
    if !(0.32..0.58).contains(&p) {
        return 1.0;
    }
    let u = (p - 0.32) / 0.26;
    1.0 + 0.18 * (u * std::f32::consts::PI).sin()
}

/// The small label on the back of each cartridge, in cart pixels.  It is much
/// smaller than the front label: the shell around it is what makes the object
/// read as a cartridge rather than a page.
pub(crate) fn intro_back_label_box(platform: Platform) -> (f32, f32, f32, f32) {
    match platform {
        Platform::Gba => (92.0, 104.0, 176.0, 74.0),
        Platform::Gb => (58.0, 150.0, 124.0, 78.0),
        Platform::Gbc => (58.0, 160.0, 124.0, 72.0),
        Platform::Fc => (105.0, 172.0, 150.0, 76.0),
        Platform::Sfc => (100.0, 120.0, 160.0, 72.0),
        Platform::Md => (100.0, 120.0, 160.0, 72.0),
        // 街机 / NeoGeo 的卡面借 MD 的几何，背面标签框跟着走。
        Platform::Arcade | Platform::Neogeo => (100.0, 120.0, 160.0, 72.0),
    }
}

/// The in-game menu, top to bottom.
///
/// One flat list, eight rows — exactly what `navigation::panel` shows on a page
/// before it starts asking the player to flip with left/right, so the whole
/// menu is one screen. The order is the safety rule: the three that only read
/// (save album, cheats, shortcut list) come first, then linking, then the two
/// that end the run. Both of those flush the battery save and the resume state
/// on their way out, so the bottom of the list never costs a lost game — but it
/// is where a stray press lands, so they sit furthest from the row M opens on.
///
/// `返回游戏` used to hold the last slot. It is gone: B and M both return and
/// the panel's own footer says so, so the slot was worth more to these three.
///
/// The panel and the A handler both walk `ALL`, so moving a row cannot leave
/// the wrong action under the cursor — the one bug this menu must not have.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
enum GameMenuRow {
    Album,
    Cheats,
    Guide,
    Shortcuts,
    Link,
    Restart,
    Exit,
}

impl GameMenuRow {
    const ALL: [GameMenuRow; 7] = [
        GameMenuRow::Album,
        GameMenuRow::Cheats,
        GameMenuRow::Guide,
        GameMenuRow::Link,
        GameMenuRow::Shortcuts,
        GameMenuRow::Restart,
        GameMenuRow::Exit,
    ];

    fn label(self, lang: Language) -> &'static str {
        match self {
            GameMenuRow::Album => slot_i18n::t(lang, "device.app.menu.album"),
            GameMenuRow::Cheats => slot_i18n::t(lang, "device.app.menu.cheats"),
            GameMenuRow::Guide => slot_i18n::t(lang, "device.app.menu.guide"),
            GameMenuRow::Shortcuts => slot_i18n::t(lang, "device.app.menu.shortcuts"),
            GameMenuRow::Link => slot_i18n::t(lang, "device.app.menu.link"),
            GameMenuRow::Restart => slot_i18n::t(lang, "device.app.menu.restart"),
            GameMenuRow::Exit => slot_i18n::t(lang, "device.app.menu.exit"),
        }
    }
}

/// One row of the link page (SELECT+M / 游戏菜单 → 联机).
///
/// The row set follows the session; the labels carry the live status, so the
/// page is a place to look, not a place to hunt for a setting.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
enum LinkAdminRow {
    Status,
    ThisGame,
    PeerGame,
    /// The joiner may re-ask to join the host's game after declining once.
    Follow,
    /// The host starts a four-pad room once the seats it wants are ready.
    StartRoom,
    Start,
    Stop,
    Back,
}

/// How long the "the host started a game, switch to it?" question waits for an
/// answer before it counts as a no.
const FOLLOW_ASK_MS: Millis = 10_000;

/// 街机开局后左下角机台小牌停留的时长（淡入 180 ms、淡出 400 ms 都算在内）。
const ARCADE_PLAQUE_MS: Millis = 2_600;


/// The delete-cart confirmation opens on Cancel; Up/Down moves to Delete.
const DELETE_CONFIRM_CANCEL: usize = 1;

/// How long A must be held on the About page before debug logging is enabled.
const ABOUT_DEBUG_HOLD_MS: Millis = 1_000;

/// How long a MENU press has to last before the "keep holding to leave" prompt
/// appears.
///
/// This is what keeps a plain tap of MENU clean: the menu opens at once, and
/// nothing about leaving is mentioned until the button has been down long
/// enough to not be a tap. The rest of the hold (`MENU_HOLD_MS` in
/// `slot-input`) is what the bar fills over, so the prompt only ever shows a
/// bar that is about to complete rather than one that starts at zero.
const HOLD_PROMPT_MS: Millis = 300;

/// Utility panel kinds for the shortcut mapping popups: capturing a key, and
/// the "this will set the shortcut to 无" question.
const SHORTCUT_CAPTURE: u8 = 8;
/// The cartridge-transfer content chooser ("传输内容").  Kinds 8 and 9 are
/// the shortcut keys and 11..14 the help pages, so this one takes 15.
const TRANSFER_CONTENT: u8 = 15;
const SHORTCUT_CLEAR: u8 = 9;
/// 按键映射：等待按键。
const CONTROL_CAPTURE: u8 = 16;
/// 按键映射：确认这个键。
const CONTROL_CONFIRM: u8 = 17;
/// 快捷键：确认这个组合键。
const SHORTCUT_CONFIRM: u8 = 18;
/// The four-seat Famicom room page.
const ROOM_PANEL: u8 = 19;

/// The game-only shortcut page opened from the in-game menu.  The shelf copy
/// (`kind 2`) stays the full, static help list.
const GAME_HELP: u8 = 11;

/// A small modal shown when the game has no readable guide.
const GUIDE_MISSING: u8 = 12;
/// Phase 1 achievements list page (opened from the game menu).
const ACHIEVEMENTS_PAGE: u8 = 13;

/// How long the slot_i18n::t(lang, "device.app.common.cancelled") banner stays up after a cancelled sync.
const SYNC_CANCEL_MS: Millis = 1_000;
/// How long the completed cloud-sync frame stays up before the result banner.
const SYNC_SETTLE_MS: Millis = 1_100;
const SYNC_HOLD_BAR_W: f32 = 120.0;
const SYNC_HOLD_BAR_H: f32 = 6.0;
const SYNC_CYAN: [f32; 4] = [0.34, 0.89, 0.95, 1.0];

/// The dimmed shelf behind the sync sheet.  The screen is deliberately still
/// semi-transparent: the player can see the cartridge shelf they came from.
const SYNC_PAGE_BG: [f32; 4] = [13.0 / 255.0, 13.0 / 255.0, 15.0 / 255.0, 0.72];
#[allow(dead_code)]
const SYNC_STAGE_BOX: (f32, f32, f32, f32) = (102.0, 180.0, 196.0, 110.0);

const SHUTDOWN_SHOW_MS: Millis = 250;

const CORE_PICKER_RECEDE: f32 = 0.26;

const SLOT_NAME_IN_MS: Millis = 200;
const SLOT_NAME_HOLD_MS: Millis = 1200;
const SLOT_NAME_OUT_MS: Millis = 800;
const SLOT_NAME_ALPHA: f32 = 0.82;
const CORE_PICKER_DIM: f32 = 0.614;
const CORE_LEGEND_Y: f32 = 386.0;
const LINK_TEXT_Y: f32 = 51.0;
const LINK_LEGEND_Y: f32 = 422.0;
const LINK_LEGEND_GAP: f32 = 40.0;
const LID_SHADOW_W: f32 = 168.0;
const LID_SHADOW_H: f32 = 18.0;
const LID_SHADOW_DROP: f32 = 29.0;
const LID_SHADOW_ALPHA: f32 = 0.8;
const FACES_WAIT_MS: Millis = 1500;

const ALERT_HOLD: f32 = 0.45;
const ALERT_GONE: f32 = 0.9;

pub enum PendingUndo {
    Save {
        stamp: String,
        evicted: Option<(String, Vec<u8>, Vec<u8>)>,
    },
    Load {
        prior: Vec<u8>,
    },
}

struct LinkSession {
    client_id: u16,
    lost_at: Option<Millis>,
    /// The other device's name, from its link hello.
    peer: Option<String>,
    /// The game the other side announced it is playing, with the identity
    /// needed to find the same cart here.
    peer_game: Option<crate::cable::GameStart>,
    /// The game *this* side is playing, for the link page.
    game: Option<String>,
    /// A cable is open to the peer right now (as opposed to a live session
    /// that is merely waiting for the next game).
    paired: bool,
    /// A Famicom four-pad room: two pads on every other machine.
    capacity: LinkCapacity,
    /// The other seats in a room; empty for a pair-wise link.
    peers: Vec<RoomPeerView>,
}

/// One joiner as the link page sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomPeerView {
    pub seat: u8,
    pub name: Option<String>,
    pub game: Option<crate::cable::GameStart>,
    /// The cart name from a room roster, for joiners that never see the full
    /// `GameStart` packet.
    pub game_name: Option<String>,
    /// The joiner pressed A on the room page and is waiting for the host.
    pub ready: bool,
}

/// A game the peer started that this device could switch to.
struct FollowAsk {
    name: String,
    stem: String,
    /// The core the peer runs it on, so the joiner can match it.
    core: u8,
    since: Millis,
}

/// What the player decided about following the peer.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum FollowAnswer {
    /// The switch is already under way (the app started ejecting).
    Accept,
    /// The peer has to be told why this side is not coming.
    Refuse(crate::cable::FollowRefusal),
}

enum LinkStarting {
    /// The existing one-socket path (GBA/GB/2P Famicom).
    Pair { starter: LinkStarter, client_id: u16 },
    /// A host room that keeps accepting joiners for P2–P4.
    Room { starter: RoomStarter, capacity: u8 },
}

impl LinkStarting {
    fn cancel(&mut self) {
        match self {
            LinkStarting::Pair { starter, .. } => starter.cancel(),
            LinkStarting::Room { starter, .. } => starter.cancel(),
        }
    }
}

struct Reload {
    stem: String,
    role: LinkRow,
    cancelled: bool,
    from: LinkKind,
    from_serial: &'static str,
    fallback: bool,
}

/// One piece of pre-rasterised text for the shelf sync overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyncFace {
    pub tex: TexId,
    pub w: u32,
    pub h: u32,
}

/// The overlay text faces the frontend has rasterised; `None` while the state
/// has nothing to say on that line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SyncFaces {
    pub title: Option<SyncFace>,
    pub subtitle: Option<SyncFace>,
    pub banner: Option<SyncFace>,
    /// The 378x40 small result line (check + text) after the sheet closes.
    pub result: Option<SyncFace>,
    /// The 378x40 persistent status line while a manual mod runs.
    pub status: Option<SyncFace>,
    pub rail_labels: [Option<SyncFace>; 5],
    pub progress_left: Option<SyncFace>,
    /// The manual mod's real percentage, when it reports one.
    pub progress_right: Option<SyncFace>,
    /// The `A 完成` hint in the settled state.
    pub completion_hint: Option<SyncFace>,
    /// The `B 返回` hint in the settled "already up to date" state.
    pub return_hint: Option<SyncFace>,
    /// The `B 取消` hint while the sync runs.
    pub cancel_hint: Option<SyncFace>,
}

/// The strings behind [`SyncFaces`]; the frontend re-rasterises only when this
/// value changes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncTexts {
    /// Heading above the animation; empty while no animation owns the screen.
    pub title: String,
    /// `《游戏名》`, with the direction or the completion suffix.
    pub subtitle: String,
    /// The current stage or result line.
    pub banner: String,
    /// Stage labels (network / cloud or link / transfer / verify / done).
    pub rail: [String; 5],
    pub progress_left: String,
    pub progress_right: String,
    /// The settled state's action: `完成` (shown as `A 完成`).
    pub completion_hint: String,
}

/// The static artwork the frontend uploads once at boot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyncArt {
    pub card: SyncFace,
    /// `ring[n]` is the ring with `n` completed stages; `[5]` is closed.
    pub ring: [SyncFace; 6],
    pub cloud: SyncFace,
    pub target: SyncFace,
    pub check: SyncFace,
    pub arrow_up: SyncFace,
    pub arrow_down: SyncFace,
    pub seal: SyncFace,
    pub head: SyncFace,
    pub scan: SyncFace,
}

/// A screen rectangle: left, top, width, height.
type SyncRect = (f32, f32, f32, f32);

/// Which side wins a conflict.  "Overwrite the local unit" is the default: it
/// is the reversible direction (project book §6.3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SyncChoice {
    #[default]
    Download,
    Upload,
}

impl SyncChoice {
    pub fn other(self) -> Self {
        match self {
            SyncChoice::Download => SyncChoice::Upload,
            SyncChoice::Upload => SyncChoice::Download,
        }
    }

    /// The direction label from project book appendix A.
    pub fn text(self, lang: Language) -> &'static str {
        match self {
            SyncChoice::Download => slot_i18n::t(lang, "device.app.sync.overwrite_local"),
            SyncChoice::Upload => slot_i18n::t(lang, "device.app.sync.overwrite_cloud"),
        }
    }

    /// The CLI direction this choice resolves to.
    pub fn direction(self) -> Direction {
        match self {
            SyncChoice::Download => Direction::Download,
            SyncChoice::Upload => Direction::Upload,
        }
    }

    pub fn resolve(self) -> Resolve {
        match self {
            SyncChoice::Download => Resolve::Download,
            SyncChoice::Upload => Resolve::Upload,
        }
    }
}

/// One page of the multi-page conflict overlay (project book §7.1/§7.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictPage {
    All,
    State,
    Sav,
}

impl ConflictPage {
    fn unit(self) -> Option<UnitKind> {
        match self {
            ConflictPage::All => None,
            ConflictPage::State => Some(UnitKind::State),
            ConflictPage::Sav => Some(UnitKind::Sav),
        }
    }
}

fn unit_index(kind: UnitKind) -> usize {
    match kind {
        UnitKind::State => 0,
        UnitKind::Sav => 1,
    }
}

fn unit_page(kind: UnitKind) -> ConflictPage {
    match kind {
        UnitKind::State => ConflictPage::State,
        UnitKind::Sav => ConflictPage::Sav,
    }
}

/// A conflicting unit and the version information the user decides against.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ConflictUnit {
    kind: UnitKind,
    info: ConflictInfo,
    reason: &'static str,
}

/// What the current page's A press synchronises; carried across the CLI run so
/// the result can lock the right page or retry the failed subset.
#[derive(Clone, Debug, PartialEq, Eq)]
enum ConflictPending {
    Both(Vec<UnitKind>),
    Unit(UnitKind),
}

/// The multi-page conflict state machine (project book §7.4).
#[derive(Clone, Debug)]
pub struct ConflictState {
    units: Vec<ConflictUnit>,
    pages: Vec<ConflictPage>,
    page: ConflictPage,
    /// `state`/`sav` locked flags, indexed by [`unit_index`].
    locked: [bool; 2],
    all_choice: SyncChoice,
    state_choice: SyncChoice,
    sav_choice: SyncChoice,
    error: Option<String>,
    notice: Option<String>,
    /// On the "全部" page: units to retry after a partial failure.
    retry: Vec<UnitKind>,
    since: Millis,
    pending: Option<ConflictPending>,
}

impl ConflictState {
    /// Build the conflict pages from the CLI's conflict outcome.  Both
    /// conflicting units produce 3 pages; one produces a single page (no tabs).
    fn from_outcome(outcome: &SyncOutcome, now: Millis) -> Option<Self> {
        if outcome.result != SyncResult::Conflict {
            return None;
        }
        let kinds: Vec<UnitKind> = if outcome.conflict_units.is_empty() {
            UnitKind::ALL
                .into_iter()
                .filter(|kind| outcome.unit_result(*kind) == Some(SyncResult::Conflict))
                .collect()
        } else {
            outcome.conflict_units.clone()
        };
        let mut units: Vec<ConflictUnit> = kinds
            .into_iter()
            .map(|kind| {
                let unit = outcome.unit(kind);
                ConflictUnit {
                    kind,
                    info: unit
                        .and_then(|unit| unit.info.clone())
                        .or_else(|| outcome.info.clone())
                        .unwrap_or_default(),
                    reason: unit
                        .map(|unit| unit.conflict_line())
                        .unwrap_or_else(|| outcome.conflict_line()),
                }
            })
            .collect();
        if units.is_empty() {
            // Legacy/malformed conflict output: keep the old single-unit page.
            units.push(ConflictUnit {
                kind: UnitKind::State,
                info: outcome.info.clone().unwrap_or_default(),
                reason: outcome.conflict_line(),
            });
        }
        units.sort_by_key(|unit| unit_index(unit.kind));
        units.dedup_by_key(|unit| unit_index(unit.kind));
        let unit_pages: Vec<ConflictPage> = units.iter().map(|unit| unit_page(unit.kind)).collect();
        let pages = if units.len() >= 2 {
            vec![ConflictPage::All, ConflictPage::State, ConflictPage::Sav]
        } else {
            unit_pages
        };
        Some(ConflictState {
            units,
            page: pages[0],
            locked: [false, false],
            all_choice: SyncChoice::Download,
            state_choice: SyncChoice::Download,
            sav_choice: SyncChoice::Download,
            error: None,
            notice: None,
            retry: Vec::new(),
            pending: None,
            pages,
            since: now,
        })
    }

    fn unit(&self, kind: UnitKind) -> Option<&ConflictUnit> {
        self.units.iter().find(|unit| unit.kind == kind)
    }

    fn has_unit(&self, kind: UnitKind) -> bool {
        self.unit(kind).is_some()
    }

    fn is_locked(&self, kind: UnitKind) -> bool {
        self.locked[unit_index(kind)]
    }

    fn lock(&mut self, kind: UnitKind) {
        self.locked[unit_index(kind)] = true;
    }

    fn all_locked(&self) -> bool {
        self.units.iter().all(|unit| self.is_locked(unit.kind))
    }

    fn locked_page(&self) -> bool {
        self.page.unit().is_some_and(|kind| self.is_locked(kind))
    }

    /// The "全部" page also becomes read-only as soon as any of its two units
    /// has been synced (audit point for T18).
    fn page_locked(&self) -> bool {
        match self.page {
            ConflictPage::All => self.units.iter().any(|unit| self.is_locked(unit.kind)),
            _ => self.locked_page(),
        }
    }

    fn direction(&self) -> SyncChoice {
        match self.page {
            ConflictPage::All => self.all_choice,
            ConflictPage::State => self.state_choice,
            ConflictPage::Sav => self.sav_choice,
        }
    }

    fn set_direction(&mut self, choice: SyncChoice) {
        match self.page {
            ConflictPage::All => self.all_choice = choice,
            ConflictPage::State => self.state_choice = choice,
            ConflictPage::Sav => self.sav_choice = choice,
        }
    }

    fn next_page(&mut self) {
        if let Some(index) = self.pages.iter().position(|page| *page == self.page) {
            if self.pages.len() > 1 {
                self.page = self.pages[(index + 1) % self.pages.len()];
            }
        }
    }

    fn prev_page(&mut self) {
        if let Some(index) = self.pages.iter().position(|page| *page == self.page) {
            if self.pages.len() > 1 {
                let len = self.pages.len();
                self.page = self.pages[(index + len - 1) % len];
            }
        }
    }

    /// The next unlocked unit page after locking `kind` (for focus switching).
    fn next_focus_page(&self) -> Option<ConflictPage> {
        [ConflictPage::State, ConflictPage::Sav]
            .into_iter()
            .find(|page| page.unit().is_some_and(|kind| self.has_unit(kind) && !self.is_locked(kind)))
    }

    /// After the CLI reported `changed-since`: keep the pages, refresh the
    /// version information the CLI sent, and reset every decision (project
    /// book §7.8).
    fn apply_changed_since(&mut self, outcome: &SyncOutcome, now: Millis, lang: Language) {
        for unit in &mut self.units {
            if let Some(fresh) = outcome.unit(unit.kind).and_then(|unit| unit.info.clone()) {
                unit.info = fresh;
            }
        }
        self.locked = [false, false];
        self.all_choice = SyncChoice::Download;
        self.state_choice = SyncChoice::Download;
        self.sav_choice = SyncChoice::Download;
        self.page = self.pages[0];
        self.error = None;
        self.retry.clear();
        self.pending = None;
        self.notice = Some(slot_i18n::t(lang, "device.app.sync.cloud_moved").to_string());
        self.since = now;
    }

    fn to_ui(&self, syncing: bool, lang: Language) -> ConflictUi {
        ConflictUi {
            pages: self.pages.clone(),
            page: self.page,
            direction: self.direction(),
            state: self.unit_ui(UnitKind::State, lang),
            sav: self.unit_ui(UnitKind::Sav, lang),
            locked_state: self.is_locked(UnitKind::State),
            locked_sav: self.is_locked(UnitKind::Sav),
            error: self.error.clone(),
            notice: self.notice.clone(),
            syncing,
        }
    }

    fn unit_ui(&self, kind: UnitKind, lang: Language) -> Option<ConflictUnitUi> {
        let unit = self.unit(kind)?;
        Some(ConflictUnitUi {
            cloud_line: version_info_line(
                slot_i18n::t(lang, "device.app.sync.side_cloud"),
                &unit.info.cloud,
                lang,
            ),
            local_line: version_info_line(
                slot_i18n::t(lang, "device.app.sync.side_local"),
                &unit.info.local,
                lang,
            ),
            reason: unit.reason.to_string(),
            locked: self.is_locked(kind),
        })
    }
}

/// Per-unit conflict information for the UI (owned so the frontend can cache
/// the rendered face by plain equality).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictUnitUi {
    pub cloud_line: String,
    pub local_line: String,
    pub reason: String,
    pub locked: bool,
}

/// Everything the conflict faces print (project book §7.2/§7.6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConflictUi {
    pub pages: Vec<ConflictPage>,
    pub page: ConflictPage,
    pub direction: SyncChoice,
    pub state: Option<ConflictUnitUi>,
    pub sav: Option<ConflictUnitUi>,
    pub locked_state: bool,
    pub locked_sav: bool,
    pub error: Option<String>,
    pub notice: Option<String>,
    /// True while a per-page sync is running (A was pressed).
    pub syncing: bool,
}

/// The main-shelf sync overlay state machine (project book §6.4/§7.4).
pub enum ShelfSync {
    Idle,
    /// Y is down; holding for `SYNC_HOLD_MS` starts the sync.
    Holding {
        since: Millis,
    },
    /// The long-press flourish: open the PCB, light its network chip,
    /// close the shell, then insert the cartridge.
    Opening {
        since: Millis,
        request: SyncRequest,
    },
    /// Y was released early: put the game card back in front.
    Unholding {
        since: Millis,
        from: f32,
        preview: f32,
    },
    /// After a picker choice: swap the chosen card out from behind the game
    /// card, then insert it.
    Swapping {
        since: Millis,
        card: (TexId, u32, u32),
    },
    Running {
        run: Box<dyn SyncRun>,
        request: SyncRequest,
        started: Millis,
        stage: Option<SyncStage>,
        direction: Option<Direction>,
        /// Set when this run was launched from a conflict page; the state is
        /// resumed when the CLI finishes so locks/retries survive.
        conflict: Option<ConflictState>,
        /// `mods.progress` value, 0.0–1.0. Cloud sync uses its stage mapping.
        progress: Option<f32>,
        progress_label: Option<String>,
    },
    /// The cloud animation's completion beat.  It owns the screen briefly,
    /// then turns into the normal result banner.
    Settling {
        until: Millis,
        text: String,
        direction: Option<Direction>,
        noop: bool,
        only: Option<UnitKind>,
        /// The manual mod's declarative animation, so a mod's settled frame
        /// keeps its title and target card instead of turning into a cloud.
        ui: Option<slot_mods::ActionUi>,
        manual: bool,
    },
    /// The network cartridge leaves the slot after the sync screen closes.
    Ejecting {
        since: Millis,
        text: String,
    },
    /// `linkSlot sync` answered exit 2: the user picks who wins.
    Conflict {
        state: ConflictState,
    },
    /// A manual mod asked for a choice (`LINKSLOT_RESULT=choice`).
    Choice {
        request: SyncRequest,
        state: ModChoiceState,
    },
    /// A short banner ("已拉取版本 7", slot_i18n::t(lang, "device.app.sync.offline"), …) that dismisses itself.
    Result {
        text: String,
        until: Millis,
    },
    /// The Y picker is closed but Wi-Fi is still being brought up.
    Connecting {
        since: Millis,
    },
}

/// The device-side modal state for a generic mod choice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModChoiceState {
    pub request: slot_mods::ChoiceRequest,
    pub selected: usize,
}

impl ModChoiceState {
    fn new(request: slot_mods::ChoiceRequest) -> Self {
        let selected = request.default_index();
        ModChoiceState { request, selected }
    }

    fn previous(&mut self) {
        let count = self.request.options.len().max(1);
        self.selected = (self.selected + count - 1) % count;
    }

    fn next(&mut self) {
        let count = self.request.options.len().max(1);
        self.selected = (self.selected + 1) % count;
    }
}

/// The labels the frontend renders for [`ShelfSync::Choice`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModChoiceUi {
    pub title: String,
    pub body: String,
    pub options: Vec<String>,
    pub selected: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpgradeUiState {
    Confirm,
    Applying,
    Rebooting,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpgradeUi {
    pub target: String,
    pub state: UpgradeUiState,
}

/// What one card of the long-press Y chooser starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncPick {
    /// The built-in cloud sync, as a long press used to start directly.
    Cloud,
    /// One mod's manual action (`mods run --id --action`).
    Mod {
        mod_id: String,
        action_id: String,
        /// Optional declarative animation from the action manifest.
        ui: Option<slot_mods::ActionUi>,
    },
}

/// The animated foreground picker opened with Y on the PCB page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SyncPicker {
    original: usize,
    since: Millis,
}

/// Compact names shown on the network chip, not the full manifest title.
fn short_sync_name(mod_id: &str, full: &str) -> String {
    match mod_id {
        "gbastation-battery-sync" => "GBAStation".to_string(),
        "savedeck-battery-bridge" => "SaveDeck".to_string(),
        "ai-game-info" => "AI".to_string(),
        "metadata-migrate" => "Metadata".to_string(),
        "tianma-gba-info" => "TianmaG".to_string(),
        _ => full
            .split_whitespace()
            .next()
            .filter(|word| !word.is_empty())
            .unwrap_or(full)
            .to_string(),
    }
}

/// One cloud-sync mod exposed by the cartridge's network chip.
#[derive(Clone, Debug, PartialEq, Eq)]
struct SyncModChoice {
    /// The built-in cloud route, always available, and the default.
    cloud: bool,
    name: String,
    mod_id: String,
    action_id: String,
    ui: Option<slot_mods::ActionUi>,
}

/// A soft shadow plus a dark hairline around the cover/video, so bright box
/// art (often white titles) does not melt into the paper.
fn push_media_frame(out: &mut Vec<Draw>, x: f32, y: f32, w: f32, h: f32) {
    out.push(Draw::Rect {
        x: x - 4.0,
        y: y - 4.0,
        w: w + 8.0,
        h: h + 8.0,
        colour: [0.0, 0.0, 0.0, 0.28],
    });
    let edge = [
        INTRO_PANEL_EDGE[0] as f32 / 255.0,
        INTRO_PANEL_EDGE[1] as f32 / 255.0,
        INTRO_PANEL_EDGE[2] as f32 / 255.0,
        0.90,
    ];
    out.push(Draw::Rect { x: x - 1.0, y: y - 1.0, w: w + 2.0, h: 1.0, colour: edge });
    out.push(Draw::Rect { x: x - 1.0, y: y + h, w: w + 2.0, h: 1.0, colour: edge });
    out.push(Draw::Rect { x: x - 1.0, y: y - 1.0, w: 1.0, h: h + 2.0, colour: edge });
    out.push(Draw::Rect { x: x + w, y: y - 1.0, w: 1.0, h: h + 2.0, colour: edge });
}

/// The page rectangle during the slot-emerge beat: a narrow edge at the slot
/// mouth at `t = 0`, the full 640x420 plate at `t = 1`.
fn intro_emerge_rect(
    cart: (f32, f32, f32, f32),
    plate_x: f32,
    plate_y: f32,
    t: f32,
) -> (f32, f32, f32, f32) {
    let t = t.clamp(0.0, 1.0);
    let slot_w = 120.0;
    let slot_h = 8.0;
    let slot_x = cart.0 + cart.2 / 2.0 - slot_w / 2.0;
    let slot_y = cart.1 + cart.3 - slot_h;
    (
        slot_x + (plate_x - slot_x) * t,
        slot_y + (plate_y - slot_y) * t,
        slot_w + (INTRO_PLATE_W - slot_w) * t,
        slot_h + (INTRO_PLATE_H - slot_h) * t,
    )
}

/// Map the finished card into a target rectangle and multiply its alpha.
fn transform_intro_draws(
    draws: Vec<Draw>,
    target: (f32, f32, f32, f32),
    alpha: f32,
) -> Vec<Draw> {
    let plate_x = (OUT_W as f32 - INTRO_PLATE_W) / 2.0;
    let plate_y = (OUT_H as f32 - INTRO_PLATE_H) / 2.0;
    let (tx, ty, tw, th) = target;
    let sx = tw / INTRO_PLATE_W;
    let sy = th / INTRO_PLATE_H;
    draws
        .into_iter()
        .map(|draw| {
            let map = |x: f32, y: f32, w: f32, h: f32| {
                (
                    tx + (x - plate_x) * sx,
                    ty + (y - plate_y) * sy,
                    w * sx,
                    h * sy,
                )
            };
            match draw {
                Draw::Rect { x, y, w, h, mut colour } => {
                    colour[3] *= alpha;
                    let (x, y, w, h) = map(x, y, w, h);
                    Draw::Rect { x, y, w, h, colour }
                }
                Draw::Tex { x, y, w, h, tex, alpha: a } => {
                    let (x, y, w, h) = map(x, y, w, h);
                    Draw::Tex { x, y, w, h, tex, alpha: a * alpha }
                }
                Draw::Turned { x, y, w, h, tex, alpha: a, turn } => {
                    let (x, y, w, h) = map(x, y, w, h);
                    Draw::Turned { x, y, w, h, tex, alpha: a * alpha, turn }
                }
                other => other,
            }
        })
        .collect()
}

fn cloud_sync_choice(lang: Language) -> SyncModChoice {
    SyncModChoice {
        cloud: true,
        name: slot_i18n::t(lang, "device.app.shelf.cloud").to_string(),
        mod_id: String::new(),
        action_id: String::new(),
        ui: None,
    }
}

/// The game-intro overlay opened by holding X on the shelf. Description and
/// cover are read lazily; the frontend rasterises the text faces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameIntro {
    pub platform: Platform,
    /// The cartridge's plastic colour, so the back matches the front face.
    pub shell: [u8; 3],
    pub title: String,
    pub description: String,
    /// 已玩次数 / 最近启动时间（`device.app.intro.stats*` 已格式化）。
    pub stats: String,
    /// 成就摘要（`device.app.achievement.summary` 已格式化）。
    pub achievements: String,
    /// 已解锁数 / 总数，用于卡片底部进度条。
    pub ach_done: u32,
    pub ach_total: u32,
    pub cover: Option<PathBuf>,
    pub demo: Option<PathBuf>,
    pub started: Millis,
    /// Set when the player asked to close; the card plays back out and is
    /// dropped after [`INTRO_CLOSE_MS`].
    pub closing: Option<Millis>,
    /// True once B has been held for the full beat.  Before that the card is
    /// only a preview: releasing B plays it back and drops it.
    pub armed: bool,
    /// Set when the preview is playing backwards after an early release.
    pub cancel: Option<Millis>,
    /// The back of the cartridge: paper label with title and a short summary.
    pub back: Option<(TexId, u32, u32)>,
    pub faces: Option<GameIntroFaces>,
    /// First visible description line.
    pub scroll: usize,
    /// Last useful scroll offset, filled in by the frontend after wrapping.
    pub max_scroll: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameIntroFaces {
    pub plate: (TexId, u32, u32),
    /// The game title printed on the paper card in ink.
    pub title: (TexId, u32, u32),
    pub body: (TexId, u32, u32),
    /// Description line currently baked into `body`.
    pub body_scroll: usize,
    pub cover: Option<(TexId, u32, u32)>,
    pub video: Option<IntroVideoFaces>,
    pub hint: (TexId, u32, u32),
    /// Separate cap face for Y so it matches the B cap instead of being plain
    /// text inside the B label.
    pub hint_delete: (TexId, u32, u32),
    /// X on the card opens the per-game achievement list.
    pub hint_achievements: (TexId, u32, u32),
    /// "已玩 N 次 · 最近 YYYY-MM-DD HH:MM:SS" under the description.
    pub stats: Option<(TexId, u32, u32)>,
    /// "成就 3/15 · 累计 25 分" progress line under the stats.
    pub achievements: Option<(TexId, u32, u32)>,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct TransferFaces {
    pub docket: Option<SyncFace>,
    pub percent: Option<SyncFace>,
    pub bytes: Option<SyncFace>,
}

/// The static transfer-docket artwork uploaded once at boot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransferArt {
    pub check: SyncFace,
    pub badge: SyncFace,
    pub arrow_right: SyncFace,
    pub arrow_left: SyncFace,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferFlow {
    Waiting,
    Sending,
    Receiving,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferAssetGroup {
    Cart,
    Save,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferAssetView {
    pub label: String,
    pub group: TransferAssetGroup,
    pub size: u64,
    /// 0..1000, the item's own byte progress.
    pub progress: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferView {
    pub percent: u32,
    pub flow: TransferFlow,
    /// True when bytes move from the peer to this device (receiving / received).
    pub reverse: bool,
    pub host: bool,
    pub partial: bool,
    pub game: String,
    pub platform: Platform,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub assets: Vec<TransferAssetView>,
    pub title: String,
    pub status: String,
    pub content: String,
    pub platform_line: String,
    pub role_local: String,
    pub role_peer: String,
    pub group_cart: String,
    pub group_save: String,
    pub not_included: String,
    pub partial_note: String,
    pub waiting_line: String,
    pub waiting_after: String,
    pub footer_hint: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntroVideoFaces {
    /// One texture per kept frame, plus its display time in milliseconds.
    pub frames: Vec<(TexId, u32)>,
    pub width: u32,
    pub height: u32,
}

/// The chosen game card staying on the shelf while the module clips on, then
/// entering the native slot directly.
struct SyncInsert {
    tex: TexId,
    w: u32,
    h: u32,
    shadow: Option<TexId>,
    /// Some for the no-mod auto card: start where it was in the shelf.
    from: Option<SyncRect>,
    started: Millis,
    sounded: bool,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum GameMenu {
    Pick(LinkRow),
    Working {
        role: LinkRow,
        step: LinkStep,
        since: Millis,
    },
    Linked {
        role: LinkRow,
        worked: Millis,
        since: Millis,
        opened: bool,
    },
    Failed {
        role: LinkRow,
        fail: LinkFail,
        worked: Millis,
        since: Millis,
    },
    Unplug {
        role: LinkRow,
        since: Millis,
    },
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LinkRow {
    Host,
    Join,
}

impl LinkRow {
    pub const ALL: [LinkRow; 2] = [LinkRow::Host, LinkRow::Join];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn text(self, lang: Language) -> &'static str {
        match self {
            LinkRow::Host => slot_i18n::t(lang, "device.app.link.create"),
            LinkRow::Join => slot_i18n::t(lang, "device.app.link.join"),
        }
    }

    pub fn role(self) -> LinkRole {
        match self {
            LinkRow::Host => LinkRole::Host,
            LinkRow::Join => LinkRole::Join,
        }
    }

    pub fn client_id(self) -> u16 {
        match self {
            LinkRow::Host => 0,
            LinkRow::Join => 1,
        }
    }

    pub fn other(self) -> LinkRow {
        match self {
            LinkRow::Host => LinkRow::Join,
            LinkRow::Join => LinkRow::Host,
        }
    }

    pub fn from_client_id(id: u16) -> LinkRow {
        if id == 0 {
            LinkRow::Host
        } else {
            LinkRow::Join
        }
    }
}

/// How many pads a single-machine link carries.
#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub enum LinkCapacity {
    #[default]
    Two,
    Four,
}

impl LinkCapacity {
    pub fn pads(self) -> usize {
        match self {
            LinkCapacity::Two => 2,
            LinkCapacity::Four => 4,
        }
    }

    pub fn is_four(self) -> bool {
        self == LinkCapacity::Four
    }

    pub fn count(self) -> u8 {
        self.pads() as u8
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LinkLegend {
    Cancel,
    Mode,
    Swap,
    Capacity,
    Link,
    Ok,
    Back,
    EndLink,
}

impl LinkLegend {
    pub const ALL: [LinkLegend; 8] = [
        LinkLegend::Cancel,
        LinkLegend::Mode,
        LinkLegend::Swap,
        LinkLegend::Capacity,
        LinkLegend::Link,
        LinkLegend::Ok,
        LinkLegend::Back,
        LinkLegend::EndLink,
    ];

    pub fn index(self) -> usize {
        self as usize
    }
}

pub const LINKED_HOLD_MS: Millis = 1000;

pub const UNPLUG_HOLD_MS: Millis = 420;

#[derive(Debug)]
pub enum Phase {
    SetClock {
        picker: ClockPicker,
        seed: i64,
        from_menu: bool,
    },
    Shelf,
    /// 街机 / NeoGeo 的主界面：柜内预览 + PCB 架。状态全在 `ArcadeScreen` 里，
    /// 这一层只负责画与转发按键。
    Arcade {
        screen: crate::arcade::ArcadeScreen,
    },
    /// 服务门（只读页 + FREE PLAY + 本机记录）。
    Service {
        state: crate::service::ServiceState,
    },
    QuickMenu {
        row: QuickRow,
    },
    Inserting {
        cart: String,
        t: f32,
        core_ready: bool,
        resumed: bool,
        clean: bool,
    },
    Playing {
        cart: String,
    },
    Ejecting {
        cart: String,
        t: f32,
    },
    Polaroids {
        cart: String,
    },
    About,
    Doze {
        cart: Option<String>,
    },
}

/// An image rendered as a full guide page.
#[derive(Debug)]
pub struct GuideImage {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug)]
enum GuidePage {
    /// One scrollable text block: the whole TXT file, or one EPUB chapter.
    Text(Vec<String>),
    Image(Arc<GuideImage>),
}

/// Where the guide reader's position is stored inside a game's metadata.  The
/// value is `{"page": n, "scroll": m}`; a bare number is a bookmark written by
/// the old fixed-page reader and is read as a page number.
const GUIDE_PAGE_KEY: &str = "guide_page";

/// Holding the D-pad scrolls one line after this beat, then at these rates.
const GUIDE_REPEAT_DELAY_MS: Millis = 380;
const GUIDE_REPEAT_MS: [Millis; 4] = [110, 85, 70, 60];

/// A TXT/EPUB guide, opened from the in-game menu.  The game stays paused
/// underneath; B returns to the menu rather than resuming immediately.
///
/// Text is not cut into fixed pages: `scroll` is the first visible line of the
/// current text block and the D-pad moves it one line at a time, while L/R move
/// a whole screen.  EPUB images are their own single screen.
#[derive(Debug)]
pub struct GuideView {
    title: String,
    pages: Vec<GuidePage>,
    /// Index into `pages`, i.e. the current text block or image.
    page: usize,
    /// First visible line of the current text block.
    scroll: usize,
    /// D-pad auto-repeat: direction, next step time, steps fired.
    held: Option<(i32, Millis, usize)>,
}

impl GuideView {
    fn visible(&self) -> usize {
        slot_ui::guide::visible_lines()
    }

    fn lines(&self) -> &[String] {
        match self.pages.get(self.page) {
            Some(GuidePage::Text(lines)) => lines,
            _ => &[],
        }
    }

    fn max_scroll(&self) -> usize {
        self.lines().len().saturating_sub(self.visible())
    }

    fn clamp(&mut self) {
        self.scroll = self.scroll.min(self.max_scroll());
    }

    /// Screens this block occupies when turning with L/R.  A block whose last
    /// screen would start exactly on a line boundary needs no extra one; the
    /// bottom-aligned screen otherwise gets its own page.
    fn screens_at(&self, page: usize) -> usize {
        match self.pages.get(page) {
            Some(GuidePage::Text(lines)) => {
                let visible = self.visible();
                let max = lines.len().saturating_sub(visible);
                max / visible + 1 + usize::from(max % visible != 0)
            }
            Some(GuidePage::Image(_)) => 1,
            None => 0,
        }
    }

    fn page_count(&self) -> usize {
        (0..self.pages.len())
            .map(|page| self.screens_at(page))
            .sum::<usize>()
            .max(1)
    }

    /// Screen index inside the current block.  The bottom-aligned last screen
    /// is one past the last line boundary, so it counts as its own page.
    fn screen_of(&self, scroll: usize) -> usize {
        let visible = self.visible();
        let max = self.max_scroll();
        scroll / visible
            + usize::from(scroll == max && max % visible != 0)
    }

    fn scroll_of(&self, screen: usize) -> usize {
        screen
            .saturating_mul(self.visible())
            .min(self.max_scroll())
    }

    /// Zero-based screen number across the whole guide.
    fn page_number(&self) -> usize {
        let before: usize = (0..self.page.min(self.pages.len()))
            .map(|page| self.screens_at(page))
            .sum();
        before + self.screen_of(self.scroll)
    }

    fn window(&self) -> Vec<String> {
        self.lines()
            .iter()
            .skip(self.scroll)
            .take(self.visible())
            .cloned()
            .collect()
    }

    fn image(&self) -> Option<Arc<GuideImage>> {
        match self.pages.get(self.page) {
            Some(GuidePage::Image(image)) => Some(Arc::clone(image)),
            _ => None,
        }
    }

    fn to_top(&mut self) {
        self.page = 0;
        self.scroll = 0;
    }

    fn scroll_by(&mut self, lines: i32) {
        let max = self.max_scroll() as i32;
        self.scroll = (self.scroll as i32 + lines).clamp(0, max) as usize;
    }

    /// L/R: one screen.  At a boundary the reader crosses into the neighbouring
    /// block or image instead of stopping dead.  The bottom-aligned last screen
    /// keeps the final line visible.
    fn turn(&mut self, forward: bool) {
        let screen = self.screen_of(self.scroll);
        let screens = self.screens_at(self.page);
        if forward {
            if screen + 1 < screens {
                self.scroll = self.scroll_of(screen + 1);
            } else if self.page + 1 < self.pages.len() {
                self.page += 1;
                self.scroll = 0;
            }
        } else if screen > 0 {
            self.scroll = self.scroll_of(screen - 1);
        } else if self.page > 0 {
            self.page -= 1;
            self.scroll = self.max_scroll();
        }
        self.clamp();
    }

    /// Restore a bookmark by block and line.
    fn seek(&mut self, page: usize, scroll: usize) {
        self.page = page.min(self.pages.len().saturating_sub(1));
        self.scroll = scroll;
        self.clamp();
    }

    /// Restore an old bookmark, which counted whole screens.  It also keeps a
    /// remembered position from overrunning a guide that got shorter.
    fn seek_screen(&mut self, screen: usize) {
        let mut left = screen;
        for page in 0..self.pages.len() {
            let screens = self.screens_at(page);
            if left < screens {
                self.page = page;
                self.scroll = self.scroll_of(left);
                self.clamp();
                return;
            }
            left -= screens;
        }
        self.page = self.pages.len().saturating_sub(1);
        self.scroll = self.max_scroll();
    }

    fn hold(&mut self, direction: i32, now: Millis) {
        self.held = Some((direction, now.saturating_add(GUIDE_REPEAT_DELAY_MS), 0));
    }

    fn release(&mut self) {
        self.held = None;
    }

    fn tick(&mut self, now: Millis) {
        let Some((direction, due, fired)) = self.held else {
            return;
        };
        if now < due {
            return;
        }
        let before = self.scroll;
        self.scroll_by(direction);
        if self.scroll == before {
            // At an edge: stop repeating instead of waking up for nothing.
            self.held = None;
            return;
        }
        let rate = GUIDE_REPEAT_MS[fired.min(GUIDE_REPEAT_MS.len() - 1)];
        self.held = Some((direction, now.saturating_add(rate), fired + 1));
    }
}

/// Everything one frame of the reader needs: the title, the visible window or
/// image, and the position that keys the frontend's cached face.
#[derive(Debug)]
pub struct GuideFrame {
    pub title: String,
    pub lines: Vec<String>,
    pub image: Option<Arc<GuideImage>>,
    /// Index of the current text block or image.
    pub section: usize,
    /// Zero-based screen number across the whole guide.
    pub page: usize,
    pub pages: usize,
    pub scroll: usize,
    pub max_scroll: usize,
}

fn guide_text_page(text: &str) -> Option<GuidePage> {
    let lines = slot_ui::text::wrap_paragraphs(
        text,
        slot_ui::guide::TEXT_PX,
        slot_ui::guide::TEXT_W,
    );
    (!lines.is_empty()).then_some(GuidePage::Text(lines))
}

fn decode_guide_image(bytes: &[u8]) -> Option<GuideImage> {
    if let Some((rgba, width, height)) = slot_ui::decode_bytes(bytes) {
        return Some(GuideImage {
            rgba,
            width,
            height,
        });
    }
    let mut decoder = jpeg_decoder::Decoder::new(std::io::Cursor::new(bytes));
    let pixels = decoder.decode().ok()?;
    let info = decoder.info()?;
    let (width, height) = (info.width as u32, info.height as u32);
    if width == 0 || height == 0 {
        return None;
    }
    let rgba = match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => {
            let mut rgba = vec![255u8; pixels.len() / 3 * 4];
            for (at, pixel) in pixels.chunks_exact(3).enumerate() {
                rgba[at * 4..at * 4 + 3].copy_from_slice(pixel);
            }
            rgba
        }
        jpeg_decoder::PixelFormat::L8 => {
            let mut rgba = vec![255u8; pixels.len() * 4];
            for (at, value) in pixels.iter().enumerate() {
                rgba[at * 4..at * 4 + 3].fill(*value);
            }
            rgba
        }
        _ => return None,
    };
    Some(GuideImage {
        rgba,
        width,
        height,
    })
}

fn guide_epub_pages(blocks: Vec<crate::epub::Block>, lang: Language) -> Vec<GuidePage> {
    let mut pages = Vec::new();
    for block in blocks {
        match block {
            crate::epub::Block::Text(text) => {
                if let Some(page) = guide_text_page(&text) {
                    pages.push(page);
                }
            }
            crate::epub::Block::Image { name, data } => {
                if let Some(image) = decode_guide_image(&data) {
                    pages.push(GuidePage::Image(Arc::new(image)));
                } else if let Some(page) = guide_text_page(&slot_i18n::t_args(
                    lang,
                    "device.app.guide.broken_image",
                    &[("name", name.as_str())],
                )) {
                    pages.push(page);
                }
            }
        }
    }
    pages
}

/// What the on-screen keyboard is collecting.  The SSID is carried through
/// the password prompt so the two prompts stay one flow.
pub enum KeyboardPurpose {
    WifiPassword { ssid: String },
    WifiSsid,
    GameSearch,
}

/// Which footer bar the on-screen keyboard shows.  Kept as a small enum so the
/// frontend's panel cache can key on it instead of the old hint string.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum KeyboardBar {
    Password,
    Ssid,
    Search,
    SearchGrid,
}

impl KeyboardBar {
    fn hints(self, lang: Language) -> Vec<(slot_ui::HintCap<'static>, String)> {
        let t = |key: &'static str| slot_i18n::t(lang, key).to_string();
        use slot_ui::HintCap;
        match self {
            KeyboardBar::Password => vec![
                (HintCap::Key("A"), t("device.app.keyboard.input")),
                (HintCap::Key("B"), t("device.app.keyboard.delete")),
                (HintCap::Key("Y"), t("device.app.keyboard.layout")),
                (HintCap::Key("START"), t("device.app.keyboard.confirm")),
                (HintCap::Key("X"), t("device.app.keyboard.cancel")),
            ],
            KeyboardBar::Ssid => vec![
                (HintCap::Key("A"), t("device.app.keyboard.input")),
                (HintCap::Key("B"), t("device.app.keyboard.delete")),
                (HintCap::Key("Y"), t("device.app.keyboard.layout")),
                (HintCap::Key("START"), t("device.app.keyboard.next")),
                (HintCap::Key("X"), t("device.app.keyboard.cancel")),
            ],
            KeyboardBar::Search => vec![
                (HintCap::Key("A"), t("device.app.keyboard.input")),
                (HintCap::Key("SELECT"), t("device.app.keyboard.candidates")),
                (HintCap::Key("START"), t("device.app.keyboard.search")),
                (HintCap::Key("X"), t("device.app.keyboard.cancel")),
            ],
            KeyboardBar::SearchGrid => vec![
                (HintCap::Arrows, t("device.app.keyboard.pick")),
                (HintCap::VerticalArrows, t("device.app.keyboard.pages")),
                (HintCap::Key("A"), t("device.app.keyboard.choose")),
                (HintCap::Key("SELECT"), t("device.app.keyboard.back_to_keys")),
            ],
        }
    }
}

pub struct KeyboardState {
    pub purpose: KeyboardPurpose,
    pub title: String,
    pub masked: bool,
    pub text: String,
    pub cursor: slot_ui::keyboard::Cursor,
    /// The footer keycap bar.
    pub bar: Vec<(slot_ui::HintCap<'static>, String)>,
    /// Which bar it is, for the frontend's face cache.
    pub bar_id: KeyboardBar,
    pub error: Option<String>,
    pub composition: String,
    pub candidates: Vec<String>,
    pub candidate_page: usize,
    pub candidate_pages: usize,
    pub candidate_selected: usize,
    pub candidate_focus: bool,
}

impl KeyboardState {
    /// Switch the footer bar in place (the search screen swaps between typing
    /// and picking a candidate) without rebuilding the whole keyboard state.
    pub fn set_bar(&mut self, bar: KeyboardBar, lang: Language) {
        self.bar_id = bar;
        self.bar = bar.hints(lang);
    }
}

/// The full-screen Wi-Fi menu, shown as an overlay while the quick menu stays
/// underneath (so `held()` keeps the game paused).
pub struct WifiUi {
    pub status: String,
    pub connected: Option<String>,
    pub error: Option<String>,
    pub rows: Vec<slot_ui::network::WifiEntry>,
    pub saved: Vec<crate::linkcfg::SavedWifi>,
    pub selected: usize,
    pub offset: usize,
    pub manual: bool,
    pub connecting: Option<String>,
    pub job: Option<WifiJob>,
    pub status_job: Option<WifiJob>,
    pub radio_on: bool,
    pub radio_known: bool,
    pub radio_job: Option<WifiJob>,
    pub radio_pending: Option<bool>,
    pub auto_off_minutes: u16,
}

pub enum WebPopup {
    Starting,
    Started { url: String },
    Failed { message: String },
}

/// A modal on top of a live link session: `EndLink` asks before a long M ends
/// the session.  Disconnects are told with a notice, not a dialog.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LinkPopup {
    EndLink,
}

pub struct SyncUi {
    pub profiles: Vec<linkcfg::StorageProfile>,
    pub active: String,
    pub selected: usize,
    pub tested: Option<String>,
    pub testing_id: Option<String>,
    pub job: Option<crate::storage_test::StorageTestJob>,
    pub status: String,
    pub error: Option<String>,
    pub switching: bool,
    /// First use: no profile has a URL yet.  The page offers to start the Web
    /// service instead of pretending the empty default profile is editable.
    pub needs_setup: bool,
}

/// The full-screen `mod 设置` list, shown over the quick menu.  `rows` is a
/// snapshot of `mods/`; A toggles `mod.json`'s total enabled flag.
pub struct ModsUi {
    pub rows: Vec<slot_mods::ModEntry>,
    pub selected: usize,
    pub offset: usize,
    pub error: Option<String>,
}


pub struct SearchResults {
    pub query: String,
    pub hits: Vec<crate::game_search::SearchHit>,
    pub selected: usize,
    pub offset: usize,
}

pub const SEARCH_ROWS: usize = 7;

/// The PCB overlay that lets the player choose the default shell or one of up
/// to five custom front faces.  Index 0 is always the untouched default shell,
/// so the deck is usable even when the card has no custom fronts yet.
struct FrontDeck {
    root: PathBuf,
    cart: Cart,
    faces: Vec<slot_store::fronts::FrontFace>,
    selected: usize,
    scroll: f32,
    velocity: f32,
    held: Option<(i32, Millis)>,
}

impl FrontDeck {
    fn count(&self) -> usize {
        self.faces.len() + 1
    }

    fn step(&mut self, direction: i32) {
        let count = self.count();
        self.selected = (self.selected as i32 + direction).rem_euclid(count as i32) as usize;
    }
}

fn signed_deck_offset(index: usize, scroll: f32, count: usize) -> f32 {
    let mut offset = index as f32 - scroll;
    let half = count as f32 / 2.0;
    while offset > half {
        offset -= count as f32;
    }
    while offset < -half {
        offset += count as f32;
    }
    offset
}

/// 通知的类型：普通提示按键即走；成就通知只允许 SELECT 提前关闭。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NoticeKind {
    Info,
    Achievement,
}

/// 按键映射的一次捕获：从哪一行来、要改哪个键、暂存了哪个按键。
#[derive(Clone, Debug)]
struct ControlCapture {
    /// 完成后回到这一行所在的映射页。
    row: QuickRow,
    button: GameButton,
    /// 开始时的映射页（`None` = 默认（全部机种））。
    platform: Option<Platform>,
    /// 用户按下的那个键（带修饰键时就是组合键）；`None` = 还没按。
    picked: Option<Binding>,
    /// 捕获这一刻还按着的物理键：按着 A 再点 B 就是 A+B。
    held: Vec<Btn>,
}

pub struct App {
    pub utility: Option<(u8,usize)>,
    theme_preset: ThemePreset,
    /// The UI language.
    ///
    /// Deliberately not part of [`SlotState`]: it lives in
    /// `linkSlot/Config/language.txt` so the Web page can change it without rewriting
    /// the device's state file.  The device keeps a copy because the menu must
    /// not read the card while a game is running.
    language: Language,
    /// When `linkSlot/Config/language.txt` was last read, throttling the poll that picks
    /// up a change made from the Web page.
    ///
    /// Deliberately a timestamp of *our* last look rather than the file's: the
    /// card is usually exFAT or FAT32, whose mtime has one- or two-second
    /// granularity, so a Web write can land on exactly the same stamp as the
    /// read before it and a mtime comparison would never notice.
    language_checked_at: Millis,
    pub guide: Option<GuideView>,
    pub cheat_rows: Vec<slot_store::cheats::Cheat>,
    cheat_key: String,
    pub cheat_pending: Option<Vec<String>>,
    /// 这一局用过金手指：成就（rcheevos 解锁 + 内置按游戏成就）一律不发。
    ///
    /// 金手指改的是内存，关掉也回不去，所以是**粘住**的：一局里开过一次就锁到
    /// 这局结束（重新插卡 / 换游戏时在 `Inserting → Playing` 里清掉）。
    cheats_used: bool,
    phase: Phase,
    pub wifi_ui: Option<WifiUi>,
    pub sync_ui: Option<SyncUi>,
    upgrade_ui: Option<UpgradeUi>,
    sync_refresh_at: Millis,
    pub mods_ui: Option<ModsUi>,
    pub keyboard: Option<KeyboardState>,
    pub search_index: Option<crate::game_search::GameSearchIndex>,
    pub search_results: Option<SearchResults>,
    pub web_popup: Option<WebPopup>,
    pub link_popup: Option<LinkPopup>,
    /// The non-blocking notice under the status bar: text, when it started, and its kind.
    notice: Option<(String, String, Millis, NoticeKind, Option<Vec<u8>>)>,
    web: Option<WebServer>,
    web_starting: Option<Receiver<Result<WebServer, String>>>,
    web_cancel: bool,
    wifi_pending: Option<(String, String)>,
    playtime_dir: Option<PathBuf>,
    playtime_ms: u64,
    /// Phase 1 global achievements: unlock set, aggregate cache and the
    /// per-session baseline used to add playtime deltas.
    achievements: crate::achievements::Unlocks,
    ach_totals: crate::achievements::Totals,
    ach_ready: bool,
    ach_baseline: Option<(PathBuf, u64, u64)>,
    ach_notices: std::collections::VecDeque<(String, String, Option<Vec<u8>>)>,
    /// Ordinary notices that arrived while an achievement notice was on
    /// screen; shown after it ends so the unlock card is never replaced.
    deferred_notices: std::collections::VecDeque<(String, String)>,
    /// Rows for the shelf's per-game achievement page (loaded on open).
    game_ach_rows: Option<Vec<String>>,
    game_ach_view: Option<Vec<slot_ui::navigation::BadgeRow>>,
    game_ach_rules: Option<Vec<crate::cheevos::Rule>>,
    /// Measured progress by runtime numeric id while a game runs.
    ach_progress: std::collections::HashMap<u32, (u32, u32)>,
    /// Last time the cloud-merged notice file was polled.
    cloud_merged_checked: Millis,
    shelves: Vec<(Rack, Shelf)>,
    shelf_at: usize,
    /// Browse sets for every platform with at least one ROM subdirectory.
    folder_catalog: FolderCatalog,
    folder_mode: bool,
    folder_view: Option<FolderView>,
    folder_hold_since: Option<Millis>,
    folder_hold_fade: Option<(Millis, f32)>,
    folder_anim: Option<FolderAnim>,
    invalidated_faces: Vec<TexId>,
    face_generation: u64,
    /// The backing plates behind the shelf's side cartridges, uploaded once at
    /// boot.  A shelf rebuilt by `restock` or `reload_shelves` starts without
    /// them, so the ids live here and are re-applied to every new shelf.
    cart_shadow_face: Option<TexId>,
    gb_shadow_face: Option<TexId>,
    gbc_shadow_face: Option<TexId>,
    carousel: CarouselKeys,
    shortcuts: ShortcutKeys,
    controls: Controls,
    controls_reload: bool,
    /// Which platform's map the 按键映射 page edits.  `None` is the fallback
    /// entry (按键映射 → 默认), which every platform without its own map uses.
    controls_platform: Option<Platform>,
    shortcut_reload: bool,
    play_held: Option<Millis>,
    /// A on the About page; held for [`ABOUT_DEBUG_HOLD_MS`] to enable debug logs.
    about_hold: Option<Millis>,
    about_page: slot_ui::AboutPage,
    refusal: Option<Refusal>,
    refused_from: Option<f32>,
    alert_face: Option<TexId>,
    shutdown_faces: Vec<(TexId, u32, u32)>,
    power_menu: Option<usize>,
    power_cards: Option<[(TexId, u32, u32); 2]>,
    power_labels: Vec<[(TexId, u32, u32); 2]>,
    power_icons: Vec<[(TexId, u32, u32); 2]>,
    power_title: Option<(TexId, u32, u32)>,
    power_panel: Option<(TexId, u32, u32)>,
    core_picker: Option<CorePicker>,
    core_board_face: Option<TexId>,
    core_lid_face: Option<TexId>,
    /// The tray plate behind a third GBA core (built from the switch-style
    /// card face). None until the core page's faces are uploaded.
    core_tray_face: Option<TexId>,
    core_tray_label: Option<(TexId, u32, u32)>,
    core_highlight_face: Option<TexId>,
    core_selection_glow: Option<TexId>,
    core_selection_caret: Option<TexId>,
    core_running_face: Option<(TexId, u32, u32)>,
    core_faces_stem: Option<String>,
    core_socket_faces: Vec<TexId>,
    /// Chip faces keyed by platform, then core index.
    core_chip_faces: Vec<Vec<TexId>>,
    core_blank_chip_faces: Vec<TexId>,
    core_chip_shadow_face: Option<TexId>,
    front_deck: Option<FrontDeck>,
    front_deck_texs: Vec<(TexId, u32, u32)>,
    front_deck_title: Option<(TexId, u32, u32)>,
    core_picker_title: Option<(TexId, u32, u32)>,
    front_deck_controls: Vec<(TexId, u32)>,
    front_deck_names: Vec<(TexId, u32, u32)>,
    front_deck_counter: Option<(TexId, u32, u32)>,
    network_face: Option<TexId>,
    network_face_off: Option<TexId>,
    sync_picker_face: Option<TexId>,
    /// The same chip with its pin-1 mark lit, used once the chip is fully open.
    sync_picker_face_lit: Option<TexId>,
    /// The face that was on screen just before a vertical switch.
    sync_picker_prev: Option<TexId>,
    sync_picker_swap: Option<Millis>,
    /// +1 when the selection moved down, -1 when it moved up.
    sync_picker_dir: f32,
    sync_mods: Vec<SyncModChoice>,
    sync_mod_index: usize,
    sync_picker: Option<SyncPicker>,
    core_legend_faces: Vec<(TexId, u32)>,
    game_menu: Option<GameMenu>,
    link_sprites: Option<LinkSprites>,
    link_hardware: LinkKind,
    /// Network used by FC/SFC/MD link and cartridge transfer; GBA stays on Hotspot.
    link_network: LinkTransport,
    link_band: linkcfg::LinkBand,
    five_ghz_supported: bool,
    link_band_faces: Vec<(TexId, u32, u32)>,
    link_band_blocks: Vec<(TexId, u32, u32)>,
    /// Prompt stack position while asking the player to join a Wi-Fi.
    last_role: LinkRow,
    link_choices: HashMap<String, LinkKind>,
    link_loaded: Option<&'static str>,
    link_reload: Option<(String, &'static str)>,
    reload: Option<Reload>,
    link_menu_faces: Vec<(TexId, u32, u32)>,
    /// `[2 人, 4 人]` segmented faces for the Famicom host picker.
    link_capacity_faces: Vec<(TexId, u32, u32)>,
    link_mode_faces: Vec<(TexId, u32, u32)>,
    link_linked_face: Option<(TexId, u32, u32)>,
    link_confirm_face: Option<(TexId, u32, u32)>,
    cart_delete_face: Option<(TexId, u32, u32)>,
    cart_delete_confirm: bool,
    link_step_faces: Vec<(TexId, u32, u32)>,
    link_fail_faces: Vec<(TexId, u32, u32)>,
    link_legend_faces: Vec<(TexId, u32)>,
    starting: Option<LinkStarting>,
    /// Accepted wires waiting for the session: one for a pair, up to three
    /// for a Famicom room.
    link_transports: Vec<(u16, Box<dyn LinkChannel>)>,
    /// Cartridge transfer room.  This is independent of play-link sessions.
    transfer: Option<Transfer>,
    /// Normal shelf insert animation for the card being handed over.
    transfer_insert_at: Option<Millis>,
    transfer_insert_stem: Option<String>,
    /// The card is in the slot until a rejection/duplicate/completion ejects it.
    transfer_seated: bool,
    transfer_eject_at: Option<Millis>,
    /// When the room header first became drawable; drives its drop-in.
    transfer_header_at: Option<Millis>,
    /// When a matched room started lifting its header before closing.
    transfer_leaving_at: Option<Millis>,
    transfer_progress_started: Option<Millis>,
    transfer_done_pending: bool,
    /// When the seated card's insert finished; the docket slides in then.
    transfer_docket_at: Option<Millis>,
    /// When the transfer first reached Done; the stamp pops in then.
    transfer_done_at: Option<Millis>,
    /// Stamp/check/shadow faces uploaded once at boot.
    transfer_art: Option<TransferArt>,
    transfer_faces: Option<TransferFaces>,
    /// A blank receiver card generated by the frontend before the real face
    /// arrives; without this the preview draws only the slot's placeholder.
    transfer_blank_face: Option<(TexId, u32, u32)>,
    restarting: bool,
    /// When the MENU press behind the open exit prompt went down, if one is
    /// running. Set on the press, cleared when it comes back up or when the
    /// hold completes, so the prompt's bar is a view of one press only.
    hold_exit: Option<Millis>,
    /// A restart was asked for in place: the session drops the old core once.
    restart_pending: bool,
    /// The replacement core must not restore the resume state written by the
    /// restart itself.  Unlike `restart_pending`, this stays set until the
    /// fresh core reports ready.
    restart_clean: bool,
    /// A cart to insert once the current one has left the slot: how the joiner
    /// follows the host into its game without the player touching the shelf.
    /// The core is the host's choice for that cart.
    insert_after_eject: Option<(String, Option<Core>)>,
    /// The peer started a game this side could switch to; waiting on the
    /// player's answer.
    follow_ask: Option<FollowAsk>,
    /// A shortcut row is waiting for the player to press its new key.
    shortcut_capture: Option<Shortcut>,
    /// 快捷键捕获里暂存的那个组合键（还没确认，不写盘）。
    shortcut_picked: Option<Binding>,
    /// 捕获结束后回到这一行。
    shortcut_row: Option<QuickRow>,
    /// 按键映射：A 打开捕获面板，按一个键暂存、M 结束、A/B 确认或取消。
    control_capture: Option<ControlCapture>,
    /// The answer the session acts on (taken once).
    follow_answer: Option<FollowAnswer>,
    /// Famicom cart hashes, computed on demand for follow matching.
    rom_hashes: HashMap<String, Digest>,
    /// Content hashes of the whole card, persisted and filled in the
    /// background so a link request never reads ROMs on the UI thread.
    rom_index: RomIndex,
    repairing: bool,
    act_at: Millis,
    last_input_at: Millis,
    root: Option<PathBuf>,
    state: SlotState,
    vol_before: Vec<(u8, bool, Millis)>,
    snapshot: Option<Box<dyn Snapshot>>,
    core: Core,
    colour_pending: Option<bool>,
    palette_live: bool,
    palette_pending: Option<GbPalette>,
    link_player: Option<u8>,
    /// Two pads on every machine except a Famicom four-pad room.
    link_capacity: LinkCapacity,
    /// Host asked the four-pad room to start; joiners wait for this.
    room_started: bool,
    /// Selected seat card on the four-seat page, 0 = P1.
    room_selected: usize,
    /// Host asked the session to drop this joiner seat.
    room_kick: Option<u8>,
    /// The host ejected while a four-pad room was live: stop the room runtime
    /// but keep the link listener so the same joiners can come back.
    room_rehost: bool,
    /// This joiner pressed A on the room page.
    room_ready: bool,
    platform: Platform,
    named_core: bool,
    video_mode: VideoMode,
    link: Option<LinkSession>,
    sfx: Option<Sfx>,
    polaroids: Option<Polaroids>,
    pending: Option<(PendingUndo, Millis)>,
    legend_faces: Vec<TexId>,
    undo_face: Option<TexId>,
    clock_faces: Option<(TexId, TexId)>,
    quick_menu_faces: Option<QuickMenuFaces>,
    /// Faces for the chords drawn on the mapping rows.
    quick_chord_values: Vec<Option<[(TexId, u32, u32); 2]>>,
    /// 机种 names for the 按键映射 page's chip: default first, then
    /// `Platform::ALL` in order.
    quick_platform_faces: Vec<(TexId, u32, u32)>,
    quick_clock_faces: Option<[(TexId, u32, u32); 2]>,
    quick_mods_faces: Option<[(TexId, u32, u32); 2]>,
    quick_version_faces: Option<[(TexId, u32, u32); 2]>,
    about_face: Option<TexId>,
    wallpaper: Option<TexId>,
    /// The active machine's screen overlay, once the frontend has uploaded
    /// it. Drawn over the game, under the menus.
    fc_mask_face: Option<TexId>,
    /// Every Overlay/{FC,GB,GBC,SFC}/*.png on the card, sorted; index 0 is 无.
    fc_masks: Vec<String>,
    fc_mask_index: usize,
    gb_masks: Vec<String>,
    gb_mask_index: usize,
    gbc_masks: Vec<String>,
    gbc_mask_index: usize,
    sfc_masks: Vec<String>,
    sfc_mask_index: usize,
    /// File names drawn in the four mask rows (dynamic faces).
    fc_mask_value: Option<(TexId, u32, u32)>,
    gb_mask_value: Option<(TexId, u32, u32)>,
    gbc_mask_value: Option<(TexId, u32, u32)>,
    sfc_mask_value: Option<(TexId, u32, u32)>,
    /// The marker the previous run left behind when it died mid-game or while
    /// linked; `Some` means this boot follows an unclean exit.
    previous_run_note: Option<String>,
    shelf_backdrop: Option<TexId>,
    collection_overlays: [Option<TexId>; COLLECTION_KINDS],
    /// Per-machine background images uploaded from the Web settings page.
    collection_backdrops: [Option<TexId>; COLLECTION_KINDS],
    /// Per-rack nameplate drawn inside the cartridge slot (built-in plate or
    /// the card's `System/linkSlot/assets/carts/slot_back_*.png`).
    collection_slot_back: [Option<(TexId, u32, u32)>; COLLECTION_KINDS],
    battery_percent: slot_ui::Printed,
    bolt: Option<TexId>,
    shelf_platform: slot_ui::Printed,
    shelf_playtime_text: String,
    /// Prefix-free duration used by the shelf v2 title meta line.
    shelf_playtime_compact: String,
    shelf_playtime_key: Option<(String, Platform)>,
    shelf_playtime_face: Option<(TexId, u32, u32)>,
    name_pending: bool,
    slot_letter: Option<char>,
    shelf_named: Option<Millis>,
    shelf_clock: slot_ui::Printed,
    hud: Hud,
    screen: f32,
    lift: f32,
    game_ready: bool,
    clock: f64,
    power: Option<Power>,
    dozed_at: Millis,
    woke_on_press: bool,
    autosave_at: Millis,
    pending_save: Option<std::thread::JoinHandle<()>>,
    card_failing: Arc<AtomicBool>,
    card_read_only: bool,
    card_check_at: Millis,
    select_held: bool,
    battery_at: Millis,
    charge_at: Millis,
    wifi_connected: bool,
    clock_sync_job: Option<Receiver<Result<crate::network_time::ClockSync, String>>>,
    timezone_explicit: bool,
    force_network_time: bool,
    clock_sync_retry_at: Millis,
    wifi_at: Millis,
    wifi_face: Option<(TexId, u32, u32)>,
    wifi_auto_off_minutes: u16,
    wifi_radio_on: Option<bool>,
    wifi_radio_job: Option<WifiJob>,
    wifi_radio_poll_at: Millis,
    wifi_idle: crate::wifi_power::WifiIdle,
    wifi_off_job: Option<WifiJob>,
    wifi_off_retry_at: Millis,
    shelf_legend: (Vec<(TexId, u32)>, Vec<(TexId, u32)>),
    /// 已激活的平台包机种（Arcade / NeoGeo）；空 = 没装包，书架只有 8 架。
    hosted: Vec<Platform>,
    /// 扫描到的**全部** cart（含 Arcade / NeoGeo）。
    ///
    /// `carts()` 只遍历六个卡带架，街机卡带不落在任何一排里，所以柜子的数据
    /// 必须另存一份；否则主界面永远看到空列表。
    library: Vec<Cart>,
    /// 主界面的 DAT（set → 标题/机板）。进入 Arcade 时加载一次，库刷新时重载。
    arcade_catalog: Option<slot_store::arcade_dat::Catalog>,
    /// 主界面筛选条（机板名，按频次降序），与 `arcade_catalog` 一起重算。
    arcade_systems: Vec<String>,
    /// 当前筛选下的板子（缓存：按键与绘制都用它，避免每帧重扫整库）。
    arcade_boards: Vec<Cart>,
    /// The cabinet screen, parked while the quick menu is open over it.  M on
    /// the arcade screen used to be swallowed; closing the menu now returns to
    /// the cabinet instead of dropping to the shelf.
    arcade_paused: Option<crate::arcade::ArcadeScreen>,
    /// 街机开局时记下的 SET / 机板 / 币，供游戏中的小牌使用。
    arcade_play: Option<ArcadePlay>,
    /// 小牌的计时起点：真正进 `Playing` 的那一刻。
    arcade_play_at: Millis,
    /// 从主界面 START 开局时**存下的那张主界面**（机种 + 筛选 + 光标）：
    /// `Some` 表示这局是机台开的——退出要回主界面而不是书架，且回到出发那块板
    /// （不是光标回第 1 块的全新机台）；同时不能污染卡带续玩指针
    /// （见 `record_cart`）。
    arcade_return: Option<crate::arcade::ArcadeScreen>,
    /// 开服务门时存下的那张主界面：关门回到同一块板、同一筛选。
    arcade_door: Option<crate::arcade::ArcadeScreen>,
    /// 开局前在**机台面板**上投的、还没交给核心的币数。
    ///
    /// 面板上的 `CREDIT n` 只是柜子自己的计数，核心是开局才起来的；FBNeo 的投币
    /// 输入就是 SELECT，所以核心跑起来后按"按一下再松开"把这些币补给它，否则玩家
    /// 投了币、进游戏却还是 0 credit。
    arcade_coins: u8,
    /// 下一枚补币的最早时刻（`Millis`）。
    arcade_coin_at: Millis,
    /// 当前这枚补币按到什么时候；`> now` 就是 SELECT 正按着。
    arcade_coin_until: Millis,
    /// 补币的 SELECT 键现在是不是按下（`session::sync_pad` 把它并进 pad）。
    arcade_coin_down: bool,
    /// 核心加载时报告的画面旋转（libretro 0..=3）；`None` = 核心没提。
    ///
    /// FBNeo 用 1/3 表示竖板（3 是镜像的那一半），这是**唯一**按板给出的
    /// 方向信号；DAT 只作为核心还没加载时的回退。
    core_rotation: Option<u32>,
    /// 主界面底栏提示。
    arcade_legend: (Vec<(TexId, u32)>, Vec<(TexId, u32)>),
    /// 进简介框之后的底栏：↑↓ 逐行 / B 退出（其余键全隐藏）。
    arcade_intro_legend: (Vec<(TexId, u32)>, Vec<(TexId, u32)>),
    /// attract 阶段的底栏：B 返回 / SELECT 投币 / START 开始。
    arcade_attract_legend: (Vec<(TexId, u32)>, Vec<(TexId, u32)>),
    /// 柜子上（书架里停住时）的底栏提示：A 进入 / ←→ 选柜。
    cabinet_legend: (Vec<(TexId, u32)>, Vec<(TexId, u32)>),
    /// 柜子 marquee 上的机种名（[0] Arcade，[1] NeoGeo）。
    cabinet_marquee: [Option<(TexId, u32, u32)>; 2],
    /// 主界面的文字纹理，由 `frontend` 在视图变化时刷新。
    arcade_faces: ArcadeFaces,
    /// 街机简介缓存：`(机种, 板下标, 折行后的简介)`；选中项变了才重读文件。
    arcade_intro: Option<(Platform, usize, Vec<String>)>,
    /// 长按 B 的按下时刻（进简介框用）。
    arcade_b_held: Option<u64>,
    /// 上一次写进 `state.ini` 的街机选中项（变了才持久化）。
    arcade_remembered: Option<(Platform, usize)>,
    /// 服务门的文字纹理（视图变化时重建）。
    service_faces: ServiceFaces,
    /// 服务门底栏：B 关闭 / A 选择 / ←→ 切页。
    service_legend: (Vec<(TexId, u32)>, Vec<(TexId, u32)>),
    /// Bottom hints while a transfer room is open: A sends the selected cart,
    /// M leaves the room.  The shelf's Y/X/B legend is meaningless there.
    transfer_legend: (Vec<(TexId, u32)>, Vec<(TexId, u32)>),
    /// Gold star pinned to the selected cartridge when it is favorited.
    favorite_star: Option<(TexId, u32, u32)>,
    headphones: bool,
    headphones_at: Millis,
    battery: Option<Battery>,
    last_led: Option<LedState>,
    powering_off: bool,
    radio: Box<dyn RadioJobs>,
    state_writer: crate::state_writer::StateWriter,
    sync_launcher: Box<dyn SyncLauncher>,
    /// `[sync] mode`: which units a long-press Y sync processes.
    sync_mode: linkcfg::SyncMode,
    /// The open long-press Y chooser, if any.
    sync_insert: Option<SyncInsert>,
    /// The last insert ended with the side card attached to the game
    /// card.  The sync stage keeps the card in the native slot instead of
    /// pulling it to the old left-side position.
    sync_hold_capability: bool,
    sync_pop_at: Option<Millis>,
    sync_warmup: Option<WifiWarmup>,
    sync_pending: Option<SyncRequest>,
    /// Power-on fade for the sync screen; same beat as a game launch.
    sync_open_at: Option<Millis>,
    /// Power-off fade once the sync result is ready.
    sync_close_at: Option<Millis>,
    /// The static cloud network cartridge used when no manual mod is installed.
    auto_cloud_card: Option<(TexId, u32, u32)>,
    /// The card being swapped out from behind the game card.
    sync_swap_card: Option<(TexId, u32, u32)>,
    /// The chosen network cartridge, kept for the closing eject.
    sync_card: Option<(TexId, u32, u32)>,
    game_intro: Option<GameIntro>,
    shelf_sync: ShelfSync,
    sync_faces: SyncFaces,
    sync_art: Option<SyncArt>,
    /// Enabled `after_boot` actions, loaded once when the card is mounted.
    boot_mods: Option<BootSchedule>,
    boot_job: Option<BootJob>,
}

const FACE_AHEAD: i32 = 8;
const FACE_KEEP: i32 = 12;

/// One browse set currently drawn on the shelf.  The full `shelves` table is
/// never replaced, so favourites, recents, search and save keys keep seeing the
/// whole library.
struct FolderView {
    rack_at: usize,
    group_index: usize,
    shelf: Shelf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderHeader {
    /// The relative directory path shown in the status bar.
    pub folder: String,
    pub platform: String,
    /// 1-based position inside this platform's groups.
    pub index: usize,
    pub total: usize,
    /// `None` when `show_rom_title` is off.
    pub game: Option<String>,
    /// Part of the frontend's cache key: the status line itself is translated.
    pub language: Language,
}

/// The transfer room's top-centre header: the mode name and side (host or
/// joiner) on the card, plus the selected cartridge on the chip underneath.
/// Same rectangle as [`FolderHeader`], so the frontend swaps the two faces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferHeader {
    pub host: bool,
    /// `None` when `show_rom_title` is off.
    pub game: Option<String>,
    pub language: Language,
    /// What the room sends when the player presses A, shown as a chip so the
    /// choice stays visible after the content panel closes.
    pub content: TransferMode,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FolderAnimKind {
    Enter,
    Leave,
    Group,
}

impl FolderAnimKind {
    fn duration(self) -> Millis {
        match self {
            FolderAnimKind::Enter | FolderAnimKind::Leave => HEADER_SLIDE_MS,
            FolderAnimKind::Group => FOLDER_GROUP_ANIM_MS,
        }
    }
}

/// What the frontend needs to animate the header without moving the shelf.
#[derive(Clone, Debug)]
pub struct FolderAnimation {
    pub kind: FolderAnimKind,
    pub progress: f32,
    pub direction: i32,
    /// The header that was on screen before a group switch or an exit.
    pub previous: Option<FolderHeader>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FolderHold {
    pub progress: f32,
    pub alpha: f32,
}

#[derive(Clone, Debug)]
struct FolderAnim {
    started: Millis,
    kind: FolderAnimKind,
    direction: i32,
    previous: Option<FolderHeader>,
}

type FaceKey = (Platform, PathBuf);

/// Take every uploaded cover off a shelf, keyed by the cart they belong to, so
/// a new filtered shelf can keep the covers it still needs and return the rest
/// to the texture pool instead of leaking them.
fn drain_faces(shelf: &mut Shelf) -> Vec<(FaceKey, TexId)> {
    let mut faces = Vec::new();
    for index in 0..shelf.carts.len() {
        let key = (shelf.carts[index].platform, shelf.carts[index].rom.clone());
        if let Some(tex) = shelf.take_face(index) {
            faces.push((key, tex));
        }
    }
    faces
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FaceWant {
    pub shelf: usize,
    pub index: usize,
    pub on_screen: bool,
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub(crate) enum Rack {
    Recents,
    Favorites,
    Of(Platform),
    /// 街机 / NeoGeo 的柜子：不是卡带架，架子恒空，靠 `is_cabinet()` 参与导航。
    Cabinet(Platform),
}

impl Rack {
    fn platform(self) -> Option<Platform> {
        match self {
            Rack::Of(p) => Some(p),
            // 柜子不是卡带架：`platform()` 只用来回答"这条 cart 该进哪一排"，
            // 柜子若返回 Some 会把街机卡带塞进一个恒空的架子里。
            Rack::Recents | Rack::Favorites | Rack::Cabinet(_) => None,
        }
    }

    /// 柜子（街机 / NeoGeo 的入口）。
    fn cabinet(self) -> Option<Platform> {
        match self {
            Rack::Cabinet(p) => Some(p),
            _ => None,
        }
    }

    fn is_cabinet(self) -> bool {
        matches!(self, Rack::Cabinet(_))
    }

    fn name(self, lang: Language) -> &'static str {
        match self {
            Rack::Recents => slot_i18n::t(lang, "device.app.shelf.recents"),
            Rack::Favorites => slot_i18n::t(lang, "device.app.shelf.favorites"),
            Rack::Cabinet(platform) => match platform {
                Platform::Neogeo => slot_i18n::t(lang, "device.app.arcade.neogeo"),
                _ => slot_i18n::t(lang, "device.app.arcade.title"),
            },
            Rack::Of(platform) => match platform {
                Platform::Gba => slot_i18n::t(lang, "device.app.platform.gba"),
                Platform::Gb => slot_i18n::t(lang, "device.app.platform.gb"),
                Platform::Gbc => slot_i18n::t(lang, "device.app.platform.gbc"),
                Platform::Fc => slot_i18n::t(lang, "device.app.platform.fc"),
                Platform::Sfc => slot_i18n::t(lang, "device.app.platform.sfc"),
                Platform::Md => slot_i18n::t(lang, "device.app.platform.md"),
                // 街机 / NeoGeo 的入口是柜子（`Rack::Cabinet`），这两个变体只剩
                // 兜底用途。
                Platform::Arcade => slot_i18n::t(lang, "device.app.arcade.title"),
                Platform::Neogeo => slot_i18n::t(lang, "device.app.arcade.neogeo"),
            },
        }
    }

    fn key(self) -> String {
        match self {
            Rack::Recents => "recents".into(),
            Rack::Favorites => "favorites".into(),
            // 与卡带架 `"arcade"` 区分：柜子是"物件"，不能和平台架共用一个 key，
            // 否则 reload 时会把光标从柜子挪到同名的空架子上。
            Rack::Cabinet(p) => format!("cabinet-{}", p.dir_name().to_ascii_lowercase()),
            Rack::Of(p) => p.dir_name().to_ascii_lowercase(),
        }
    }

    fn collection_kind(self) -> slot_ui::CollectionKind {
        match self {
            Rack::Recents => slot_ui::CollectionKind::Recents,
            Rack::Favorites => slot_ui::CollectionKind::Favorites,
            Rack::Cabinet(Platform::Neogeo) | Rack::Of(Platform::Neogeo) => {
                slot_ui::CollectionKind::Neogeo
            }
            Rack::Cabinet(_) | Rack::Of(Platform::Arcade) => slot_ui::CollectionKind::Arcade,
            Rack::Of(Platform::Gba) => slot_ui::CollectionKind::Gba,
            Rack::Of(Platform::Gbc) => slot_ui::CollectionKind::Gbc,
            Rack::Of(Platform::Gb) => slot_ui::CollectionKind::Gb,
            Rack::Of(Platform::Fc) => slot_ui::CollectionKind::Fc,
            Rack::Of(Platform::Sfc) => slot_ui::CollectionKind::Sfc,
            Rack::Of(Platform::Md) => slot_ui::CollectionKind::Md,
        }
    }

    /// A small accent identity per collection.  The Switch UI keeps the dark
    /// neutral ground; only the collection plate and a wash use this colour.
    fn accent(self) -> [u8; 3] {
        match self {
            Rack::Recents => slot_ui::collection_style::recents().base,
            Rack::Favorites => slot_ui::collection_style::favorites().base,
            Rack::Cabinet(p) => slot_ui::collection_style::platform(p).base,
            Rack::Of(platform) => slot_ui::collection_style::platform(platform).base,
        }
    }

    fn ink(self) -> [u8; 3] {
        match self {
            Rack::Recents => slot_ui::collection_style::recents().on_dark,
            Rack::Favorites => slot_ui::collection_style::favorites().on_dark,
            Rack::Cabinet(p) => slot_ui::collection_style::platform(p).on_dark,
            Rack::Of(platform) => slot_ui::collection_style::platform(platform).on_dark,
        }
    }
}

const RECENTS_AT: usize = 0;
const FAVORITES_AT: usize = 1;

/// How many collection kinds the boot face tables hold. Derived from
/// `CollectionKind::ALL` so adding a collection cannot leave these tables one
/// short — the SFC addition did exactly that, and the boot-time overlay loop
/// then panicked with an out-of-bounds index instead of reaching the shelf.
const COLLECTION_KINDS: usize = slot_ui::CollectionKind::ALL.len();

/// 货架的完整清单：Recents、Favorites、内置六台，然后按 `hosted` 追加柜子。
///
/// `hosted` 是**已激活**的平台包机种（`available_platforms` 去掉内置六台）；
/// 没装包时传空切片，书架就还是原来那 8 架，不会出现空柜。
/// A fresh [`Shelf`] starts with no backing plate: `App` keeps the boot shadow
/// ids and re-applies them with `apply_shelf_shadows` after every rebuild, so
/// a new construction path must go through that helper too.
pub(crate) fn shelves_of(
    carts: Vec<Cart>,
    state: &SlotState,
    hosted: &[Platform],
) -> Vec<(Rack, Shelf)> {
    let mut rows: Vec<(Rack, Vec<Cart>)> = vec![
        (Rack::Recents, Vec::new()),
        (Rack::Favorites, Vec::new()),
    ];
    rows.extend(Platform::BUILTIN.iter().map(|p| (Rack::Of(*p), Vec::new())));
    // 柜子追加在**末尾**，顺序与 `hosted` 一致（Arcade 在前、NeoGeo 在后）。
    rows.extend(hosted.iter().map(|p| (Rack::Cabinet(*p), Vec::new())));
    let original: Vec<Cart> = carts.clone();
    for cart in carts {
        if let Some((_, row)) = rows
            .iter_mut()
            .find(|(rack, _)| rack.platform() == Some(cart.platform))
        {
            row.push(cart);
        }
    }
    let recents = if state.show_recents {
        state
            .recents
            .iter()
            .filter_map(|r| {
                original
                    .iter()
                    .find(|c| c.platform == r.platform && c.stem == r.stem)
            })
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    let favorites: Vec<Cart> = original
        .iter()
        .filter(|c| state.is_favorite(c.platform, &c.stem))
        .cloned()
        .collect();
    rows[RECENTS_AT].1 = recents;
    rows[FAVORITES_AT].1 = favorites;
    rows.into_iter()
        .map(|(rack, carts)| (rack, Shelf::new(carts)))
        .collect()
}

/// 在环上按 `by` 走 **`|by|` 步**，每一步都落到"下一个可选的位置"。
///
/// `selectable` 与 `len` 用切片表达，方便脱离 `App` 单测；`shelves` 的"可选"
/// 是 `!carts.is_empty() || rack.is_cabinet()`（柜子的架子恒空，但它要能被选中）。
///
/// 语义（每条都有用例）：
/// - **`|by|` 是"走几步"，不是"一次跳几格"**：`by = 2` = 连走两次单步
///   （`0→2→3`）；`L1` 连按两次就是两次单步。
/// - **每一步都跳过不可选的架**：一步 = 沿方向找下一个可选；一步之内绕完整圈
///   仍没有可选的 → `None`。（这条是货架导航的底线：一张只玩 GBA 的卡，从柜子
///   往回按一下必须落到 GBA，而不是停在中间的 MD/SFC 空架上。）
/// - **`by == 0` / `by` 是 `len` 的整数倍**：位置不变，但**只有起点可选时**才
///   成立；不可选的起点返回 `None`——那里本来就不该停，拒绝移动比"假装没动"诚实。
///   整圈特判是必要的：可选架有 3 个、环长 10 时，"走 10 个单步"会落到第
///   `10 % 3` 个可选架（≠ 起点），而契约要求 `±len` 回到起点。
/// - **`at >= len` → `None`，不取模**：把越界下标悄悄折回合法范围，会让"调用方
///   传了坏下标"这件事永远查不出来。
pub(crate) fn ring_step(len: usize, at: usize, by: i32, selectable: &[bool]) -> Option<usize> {
    if len == 0 || selectable.len() != len || at >= len {
        return None;
    }
    let len_i = len as i32;
    if by == 0 || by.rem_euclid(len_i) == 0 {
        // 不动：起点可选才算"没动"。
        return selectable[at].then_some(at);
    }
    let direction = by.signum();
    let mut position = at;
    for _ in 0..by.unsigned_abs() {
        let mut next = None;
        for step in 1..=len_i {
            let candidate = (position as i32 + direction * step).rem_euclid(len_i) as usize;
            if selectable[candidate] {
                next = Some(candidate);
                break;
            }
        }
        position = next?;
    }
    Some(position)
}

/// 书架重建（装/卸平台包、库刷新）后，把光标落回一个**可选**的架子上。
///
/// 规则：优先留在原位；原位不可选时先往**前**找最近的，再往**后**找，都没有
/// 才回 0。柜子被卸载时它会从末尾消失，索引可能直接越界——这条路径必须不 panic。
pub(crate) fn reconcile_shelf_at(shelves: &[(Rack, Shelf)], at: usize) -> usize {
    let selectable = |index: usize| {
        shelves
            .get(index)
            .is_some_and(|(rack, shelf)| !shelf.carts.is_empty() || rack.is_cabinet())
    };
    if selectable(at) {
        return at;
    }
    (0..at).rev().find(|index| selectable(*index)).unwrap_or_else(|| {
        (at + 1..shelves.len())
            .find(|index| selectable(*index))
            .unwrap_or(0)
    })
}

/// 主界面要显示的文字（`app` 只算字符串，`frontend` 负责光栅化）。
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ArcadeView {
    pub header: String,
    /// 当前柜子的机种（默认封面按它取机种色）。
    pub platform: Platform,
    /// 筛选 chip：`[0]` 是"全部"，其余是机板名。
    pub filters: Vec<String>,
    /// 当前筛选项（`filters` 的下标）。
    pub filter_index: usize,
    pub title: String,
    pub meta: Option<String>,
    pub set: Option<String>,
    pub bios_missing: bool,
    /// 上一次 START 因核心缺失失败（CRT 上的一行红字）。
    pub core_missing: bool,
    /// 屏幕几何（只有 NeoGeo 有固定值：`304×224 · 2x`）。
    pub geometry: Option<String>,
    /// 这块板是竖屏（TATE）的吗？只用于信息卡文字：**画面本身不旋转**。
    pub vertical: bool,
    /// 当前阶段（**无载荷**的拷贝枚举：`t`/`coin_t`/`blink` 这类每帧量不能进来，
    /// 否则"视图变了才重建纹理"会变成每帧重建）。
    pub stage: crate::arcade::ArcadeStage,
    pub credits: u8,
    pub free_play: bool,
    /// 封面网格当前这一页的板名（页内顺序）；`covers` 是同一批板的封面路径。
    pub titles: Vec<String>,
    pub covers: Vec<Option<PathBuf>>,
    pub index: usize,
    pub count: usize,
    /// 选中的板子的简介（按卡宽折行；空 = 没有简介）。
    pub intro_lines: Vec<String>,
    /// 简介框是否高亮可滚（长按 B 进入）。
    pub intro_focus: bool,
    /// 简介框的起始行（已夹紧）。
    pub intro_scroll: usize,
    /// 简介框一次能显示的行数。
    pub intro_visible: usize,
}

/// 从机台 START 进游戏后要记住的一小片机台信息：机台相位已经被 `Playing`
/// 换掉了，左下那块小牌还要靠它写 SET / 机板 / 币。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArcadePlay {
    pub title: String,
    pub meta: String,
    pub free_play: bool,
    /// 竖屏（TATE）板：画面按"正持显示"处理——旋转成竖屏、两侧留黑。
    pub vertical: bool,
}

/// 封面网格里的一张卡片：封面贴图 + 标题贴图（`slot` 是页内槽位）。
#[derive(Clone, Default)]
pub struct ArcadeGridCard {
    pub slot: usize,
    pub cover: Option<(TexId, u32, u32)>,
    pub title: Option<(TexId, u32, u32)>,
}

/// 主界面的文字纹理。由 `frontend::sync_arcade` 在 `ArcadeView` 变化时重建。
#[derive(Clone, Default)]
pub struct ArcadeFaces {
    pub header: Option<(TexId, u32, u32)>,
    /// `(chip 下标, 纹理, 宽, 高)`；未选中时的灰字版本。
    pub filters: Vec<(usize, TexId, u32, u32)>,
    /// 同一批 chip 的深色字版本，画在奶油胶囊上（当前筛选）。
    pub filters_lit: Vec<(usize, TexId, u32, u32)>,
    pub title: Option<(TexId, u32, u32)>,
    /// marquee 上的大字：按 270x34 的灯箱宽度排，不是信息卡那一行。
    pub marquee: Option<(TexId, u32, u32)>,
    /// 封面网格这一页的卡片（页内槽位 → 封面 + 标题）。
    pub grid: Vec<ArcadeGridCard>,
    /// 游戏中左下小牌的两行字（机台相位不在时也要有）。
    pub plaque_title: Option<(TexId, u32, u32)>,
    pub plaque_meta: Option<(TexId, u32, u32)>,
    /// 载入中的一行字（`正在载入 DINO`）。
    pub loading: Option<(TexId, u32, u32)>,
    pub meta: Option<(TexId, u32, u32)>,
    pub set: Option<(TexId, u32, u32)>,
    pub bios: Option<(TexId, u32, u32)>,
    /// 屏幕几何（`304×224 · 2x`），画在 CRT 下方。
    pub geometry: Option<(TexId, u32, u32)>,
    /// 槽口左侧的丝印（`JAMMA SLOT`）。
    pub slot: Option<(TexId, u32, u32)>,
    /// 咬合条上的小标签（板名）。
    pub seat_label: Option<(TexId, u32, u32)>,
    /// 空槽的三行提示：`NO CARTRIDGE` / 自动落槽说明 / B 取消说明。
    pub no_cartridge: Option<(TexId, u32, u32)>,
    pub dock_hint: Option<(TexId, u32, u32)>,
    /// 右侧 `JAMMA PCB 架` 标题。
    pub rack: Option<(TexId, u32, u32)>,
    /// CRT attract picture = the selected board's own cover, already fitted to
    /// the 4:3 glass.  `None` keeps the generated placeholder.
    pub crt: Option<(TexId, u32, u32)>,
    /// `INSERT COIN`（闪烁只改 alpha，不重建）。
    pub insert_coin: Option<(TexId, u32, u32)>,
    /// `CREDIT {n}`（只在 credits 变化时重建）。
    pub credit: Option<(TexId, u32, u32)>,
    /// `核心缺失`（与 BIOS 红字同一位置）。
    pub core_missing: Option<(TexId, u32, u32)>,
    /// `FREE PLAY`（自由游玩，右上角）。
    pub free_play: Option<(TexId, u32, u32)>,
    /// 简介卡：可见的几行简介（按 `intro_scroll` 取的窗口）。
    pub intro: Option<(TexId, u32, u32)>,
    /// 投币金币（正圆贴图；下落时按宽度挤压表现翻转）。
    pub coin: Option<(TexId, u32, u32)>,
    /// 入槽火花环（软边光环；放大 + 降 alpha 表示扩散）。
    pub coin_ring: Option<(TexId, u32, u32)>,
    /// 投币成功时从槽口上浮的「+1」。
    pub coin_plus: Option<(TexId, u32, u32)>,
}

/// 服务门要显示的文字（`app` 只算字符串，`frontend` 光栅化）。
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ServiceView {
    /// 页标题。
    pub title: String,
    /// 只读说明 / 页脚提示（灰字）。
    pub note: Option<String>,
    /// 正文行，每行一张纹理。
    pub rows: Vec<String>,
    /// `dirty` 时的确认框："保存并关闭 / 放弃 / 取消"三行，选中项由 `focus` 决定。
    pub confirm: Option<Vec<String>>,
    pub focus: usize,
    pub dirty: bool,
}

/// 服务门的文字纹理。
#[derive(Clone, Default)]
pub struct ServiceFaces {
    pub title: Option<(TexId, u32, u32)>,
    pub note: Option<(TexId, u32, u32)>,
    pub rows: Vec<(TexId, u32, u32)>,
    pub confirm: Vec<(TexId, u32, u32)>,
}

impl App {
    pub fn new(carts: Vec<Cart>) -> Self {
        let folder_catalog = FolderCatalog::build_from_paths(&carts);
        // `App::new` 时还没有 `root`（`session.rs` 之后才赋），所以这里拿不到
        // 平台包记录：先按"没有柜子"建架，`sync_hosted_platforms()` 在 root
        // 到位后补上两台柜子。
        let library = carts.clone();
        let shelves = shelves_of(carts, &SlotState::default(), &[]);
        let mut carousel = CarouselKeys::default();
        carousel.set(CarouselAction::Favorite, Binding::plain(Device::R2));
        // L2 jumps to the Favorites rack, as it always did; the row in
        // 主界面按键 now lets the player move it.
        carousel.set(CarouselAction::Favorites, Binding::plain(Device::L2));
        let shelf_at = shelves
            .iter()
            .position(|(_, s)| !s.carts.is_empty())
            .unwrap_or(0);
        let state_writer = crate::state_writer::StateWriter::spawn();
        let card_failing = state_writer.card_failing();
        App {
            radio: radio_jobs(),
            state_writer,
            sync_launcher: Box::new(SystemLauncher::new()),
            sync_mode: linkcfg::SyncMode::default(),
            sync_insert: None,
            sync_hold_capability: false,
            sync_pop_at: None,
            sync_warmup: None,
            sync_pending: None,
            sync_open_at: None,
            sync_close_at: None,
            auto_cloud_card: None,
            sync_swap_card: None,
            sync_card: None,
            game_intro: None,
            shelf_sync: ShelfSync::Idle,
            sync_faces: SyncFaces::default(),
            sync_art: None,
            boot_mods: None,
            boot_job: None,
            utility: None, guide: None,
            theme_preset: ThemePreset::Warm,
            language: Language::default(),
            language_checked_at: 0,
            cheat_rows: Vec::new(), cheat_key: String::new(), cheat_pending: None,
            cheats_used: false,
            phase: Phase::Shelf,
            wifi_ui: None,
            sync_ui: None,
            upgrade_ui: None,
            sync_refresh_at: 0,
            mods_ui: None,
            keyboard: None,
            search_index: None,
            search_results: None,
            web_popup: None,
            link_popup: None,
            notice: None,
            web: None,
            web_starting: None,
            web_cancel: false,
            wifi_pending: None,
            playtime_dir: None,
            playtime_ms: 0,
            achievements: crate::achievements::Unlocks::default(),
            ach_totals: crate::achievements::Totals::default(),
            ach_ready: false,
            ach_baseline: None,
            ach_notices: std::collections::VecDeque::new(),
            deferred_notices: std::collections::VecDeque::new(),
            game_ach_rows: None,
            game_ach_view: None,
            game_ach_rules: None,
            ach_progress: std::collections::HashMap::new(),
            cloud_merged_checked: 0,
            shelves,
            shelf_at,
            library,
            folder_catalog,
            folder_mode: false,
            folder_view: None,
            folder_hold_since: None,
            folder_hold_fade: None,
            folder_anim: None,
            invalidated_faces: Vec::new(),
            face_generation: 0,
            cart_shadow_face: None,
            gb_shadow_face: None,
            gbc_shadow_face: None,
            carousel,
            shortcuts: ShortcutKeys::default(),
            controls: Controls::default(),
            controls_reload: false,
            controls_platform: None,
            shortcut_reload: false,
            play_held: None,
            about_hold: None,
            about_page: slot_ui::AboutPage::Main,
            refusal: None,
            refused_from: None,
            alert_face: None,
            shutdown_faces: Vec::new(),
            power_menu: None,
            power_cards: None,
            power_labels: Vec::new(),
            power_icons: Vec::new(),
            power_title: None,
            power_panel: None,
            core_picker: None,
            core_board_face: None,
            core_lid_face: None,
            core_tray_face: None,
            core_tray_label: None,
            core_highlight_face: None,
            core_selection_glow: None,
            core_selection_caret: None,
            core_running_face: None,
            core_faces_stem: None,
            core_socket_faces: Vec::new(),
            core_chip_faces: Vec::new(),
            core_blank_chip_faces: Vec::new(),
            core_chip_shadow_face: None,
            front_deck: None,
            front_deck_texs: Vec::new(),
            front_deck_title: None,
            core_picker_title: None,
            front_deck_controls: Vec::new(),
            front_deck_names: Vec::new(),
            front_deck_counter: None,
            network_face: None,
            network_face_off: None,
            sync_picker_face: None,
            sync_picker_face_lit: None,
            sync_picker_prev: None,
            sync_picker_swap: None,
            sync_picker_dir: 1.0,
            sync_mods: Vec::new(),
            sync_mod_index: 0,
            sync_picker: None,
            core_legend_faces: Vec::new(),
            game_menu: None,
            link_sprites: None,
            link_hardware: LinkKind::Cable,
            link_network: if cfg!(feature = "device") {
                LinkTransport::Hotspot
            } else {
                // The desktop host already sits on the PC's LAN.  It has no
                // slot-wifi.sh, so Hotspot's 127.0.0.1 loopback is only useful
                // for two local instances; default to LAN discovery instead.
                LinkTransport::Wifi
            },
            link_band: linkcfg::LinkBand::default(),
            five_ghz_supported: true,
            link_band_faces: Vec::new(),
            link_band_blocks: Vec::new(),
            last_role: LinkRow::Host,
            link_choices: HashMap::new(),
            link_loaded: None,
            link_reload: None,
            reload: None,
            link_menu_faces: Vec::new(),
            link_capacity_faces: Vec::new(),
            link_mode_faces: Vec::new(),
            link_linked_face: None,
            link_confirm_face: None,
            cart_delete_face: None,
            cart_delete_confirm: false,
            link_step_faces: Vec::new(),
            link_fail_faces: Vec::new(),
            link_legend_faces: Vec::new(),
            starting: None,
            link_transports: Vec::new(),
            transfer: None,
            transfer_insert_at: None,
            transfer_insert_stem: None,
            transfer_seated: false,
            transfer_eject_at: None,
            transfer_header_at: None,
            transfer_leaving_at: None,
            transfer_progress_started: None,
            transfer_done_pending: false,
            transfer_docket_at: None,
            transfer_done_at: None,
            transfer_art: None,
            transfer_faces: None,
            transfer_blank_face: None,
            restarting: false,
            hold_exit: None,
            restart_pending: false,
            restart_clean: false,
            insert_after_eject: None,
            follow_ask: None,
            shortcut_capture: None,
            shortcut_picked: None,
            shortcut_row: None,
            control_capture: None,
            follow_answer: None,
            rom_hashes: HashMap::new(),
            rom_index: RomIndex::empty(),
            repairing: false,
            act_at: 0,
            last_input_at: 0,
            root: None,
            state: SlotState::default(),
            vol_before: Vec::new(),
            snapshot: None,
            core: Core::default(),
            colour_pending: None,
            palette_live: false,
            palette_pending: None,
            link_player: None,
            link_capacity: LinkCapacity::Two,
            room_started: false,
            room_selected: 0,
            room_kick: None,
            room_rehost: false,
            room_ready: false,
            platform: Platform::default(),
            named_core: false,
            video_mode: VideoMode::default(),
            link: None,
            sfx: None,
            polaroids: None,
            pending: None,
            legend_faces: Vec::new(),
            undo_face: None,
            clock_faces: None,
            quick_menu_faces: None,
            quick_chord_values: Vec::new(),
            quick_platform_faces: Vec::new(),
            quick_clock_faces: None,
            quick_mods_faces: None,
            quick_version_faces: None,
            about_face: None,
            wallpaper: None,
            fc_mask_face: None,
            fc_masks: Vec::new(),
            fc_mask_index: 0,
            gb_masks: Vec::new(),
            gb_mask_index: 0,
            gbc_masks: Vec::new(),
            gbc_mask_index: 0,
            sfc_masks: Vec::new(),
            sfc_mask_index: 0,
            fc_mask_value: None,
            gb_mask_value: None,
            gbc_mask_value: None,
            sfc_mask_value: None,
            previous_run_note: None,
            shelf_backdrop: None,
            collection_overlays: [None; COLLECTION_KINDS],
            collection_backdrops: [None; COLLECTION_KINDS],
            collection_slot_back: [None; COLLECTION_KINDS],
            battery_percent: slot_ui::Printed::default(),
            bolt: None,
            shelf_platform: slot_ui::Printed::default(),
            shelf_playtime_text: String::new(),
            shelf_playtime_compact: String::new(),
            shelf_playtime_key: None,
            shelf_playtime_face: None,
            name_pending: false,
            slot_letter: None,
            shelf_named: None,
            shelf_clock: slot_ui::Printed::default(),
            hud: Hud::new(),
            screen: 0.0,
            lift: 1.0,
            game_ready: false,
            clock: 0.0,
            power: None,
            dozed_at: 0,
            woke_on_press: false,
            autosave_at: AUTOSAVE_MS,
            pending_save: None,
            card_failing,
            card_read_only: false,
            card_check_at: 0,
            select_held: false,
            battery_at: BATTERY_POLL_MS,
            charge_at: CHARGE_POLL_MS,
            wifi_connected: false,
            clock_sync_job: None,
            timezone_explicit: false,
            force_network_time: false,
            clock_sync_retry_at: 0,
            wifi_at: 0,
            wifi_face: None,
            wifi_auto_off_minutes: 10,
            wifi_radio_on: None,
            wifi_radio_job: None,
            wifi_radio_poll_at: 0,
            wifi_idle: crate::wifi_power::WifiIdle::default(),
            wifi_off_job: None,
            wifi_off_retry_at: 0,
            shelf_legend: (Vec::new(), Vec::new()),
            hosted: Vec::new(),
            arcade_catalog: None,
            arcade_systems: Vec::new(),
            arcade_boards: Vec::new(),
            arcade_paused: None,
            arcade_play: None,
            arcade_play_at: 0,
            arcade_return: None,
            arcade_door: None,
            arcade_coins: 0,
            arcade_coin_at: 0,
            arcade_coin_until: 0,
            arcade_coin_down: false,
            core_rotation: None,
            arcade_legend: (Vec::new(), Vec::new()),
            arcade_intro_legend: (Vec::new(), Vec::new()),
            arcade_attract_legend: (Vec::new(), Vec::new()),
            cabinet_legend: (Vec::new(), Vec::new()),
            cabinet_marquee: [None, None],
            arcade_faces: ArcadeFaces::default(),
            arcade_intro: None,
            arcade_b_held: None,
            arcade_remembered: None,
            service_faces: ServiceFaces::default(),
            service_legend: (Vec::new(), Vec::new()),
            transfer_legend: (Vec::new(), Vec::new()),
            favorite_star: None,
            headphones: false,
            headphones_at: 0,
            battery: None,
            last_led: None,
            powering_off: false,
        }
    }

    /// Start the cartridge scan while the EGL context is still coming up.
    /// The scan is the slowest disk walk of the boot path (~0.4 s for ~570
    /// games) and it only needs the card root, so it can run underneath
    /// `eglInitialize`/compositor setup.
    pub fn prefetch_scan_async(root: PathBuf) {
        let cell = PREFETCH_SCAN.get_or_init(|| Mutex::new(None));
        let mut slot = cell.lock().unwrap_or_else(|error| error.into_inner());
        if slot.is_some() {
            return;
        }
        let key = root.clone();
        let spawned = std::thread::Builder::new()
            .name("slot-boot-scan".into())
            .spawn(move || scan(&root).unwrap_or_default());
        if let Ok(handle) = spawned {
            *slot = Some((key, handle));
        }
    }

    /// Take (and join) the prefetched scan, if it was for this root.
    fn take_prefetched_scan(root: &Path) -> Option<Vec<Cart>> {
        let cell = PREFETCH_SCAN.get_or_init(|| Mutex::new(None));
        let pending = {
            let mut slot = cell.lock().unwrap_or_else(|error| error.into_inner());
            slot.take()
        };
        match pending {
            Some((scanned_root, handle)) if scanned_root == root => handle.join().ok(),
            Some((_, handle)) => {
                // A prefetch for another root (tests, or a remounted card):
                // let it finish quietly and scan normally below.
                let _ = handle.join();
                None
            }
            None => None,
        }
    }

    pub fn boot(root: &Path) -> Self {
        crate::root::ensure(root);
        let purged = crate::root::purge_legacy_carts(root);
        if purged > 0 {
            eprintln!("slot: carts: removed {purged} legacy stock nameplate(s)");
        }
        crate::boot_time::mark("root ready");
        // A theme pack is resolved before anything rasterises: the label font
        // and the palette are baked into cached textures for the whole run.
        let pack = crate::theme_pack::active(root);
        if let Some(font) = pack.as_ref().and_then(|pack| pack.font()) {
            match std::fs::read(&font) {
                Ok(bytes) => {
                    slot_ui::install_font(bytes);
                }
                Err(error) => {
                    eprintln!(
                        "slot: theme pack: could not read {}: {error}",
                        font.display()
                    );
                }
            }
        }
        let theme = match pack.as_ref() {
            Some(pack) => pack.theme(root),
            None => Theme::read(root),
        };
        let theme_preset = theme.preset;
        slot_ui::set_theme(theme);
        if let Some(pack) = &pack {
            eprintln!(
                "slot: theme pack: {} ({}) theme={} wallpaper={} font={}",
                pack.id,
                pack.name,
                pack.theme_file().is_some(),
                pack.wallpaper().is_some(),
                pack.font().is_some(),
            );
        }
        crate::boot_time::mark("root and theme");
        crate::boot_time::mark("scan start");
        let mut carts = Self::take_prefetched_scan(root)
            .unwrap_or_else(|| scan(root).unwrap_or_default());
        crate::boot_time::mark("scan: list");
        let rom_index = RomIndex::load(root);
        crate::boot_time::mark("scan: index");
        if let Err(error) = slot_store::cart_color::assign_missing(root, &mut carts) {
            eprintln!("slot: initial cart colours: {error}");
        }
        crate::boot_time::mark("scan: colours");
        if let Err(error) = slot_store::cart_meta::ensure_all(root, &carts) {
            eprintln!("slot: initial cart metadata: {error}");
        }
        crate::boot_time::mark("scan");
        let mut app = App::new(carts);
        crate::boot_time::mark("app constructed");
        app.root = Some(root.to_path_buf());
        // 平台包记录现在读得到：把两台柜子补进书架（没装包时这是一次空操作）。
        app.sync_hosted_platforms();
        let library: Vec<Cart> = app.carts().cloned().collect();
        app.folder_catalog = FolderCatalog::build(root, &library);
        let clock_settings = linkcfg::read_clock_settings(root);
        app.timezone_explicit = clock_settings.timezone_explicit;
        app.force_network_time = clock_settings.force_network_time;
        app.link_band = linkcfg::read_link_band(root);
        app.five_ghz_supported = linkcfg::five_ghz_supported();
        if !app.five_ghz_supported && app.link_band == linkcfg::LinkBand::FiveGhz {
            app.link_band = linkcfg::LinkBand::TwoPointFourGhz;
            let _ = linkcfg::write_link_band(root, app.link_band);
        }
        crate::link_radio::set_hotspot_freq(app.link_band.frequency());
        app.rom_index = rom_index;
        // A marker left by the last run means it died mid-game or while linked
        // (crash, rail cut): say so once, in the same log the link uses.
        app.previous_run_note = linkcfg::read_last_run(root);
        if let Some(note) = app.previous_run_note.clone() {
            let detail = note.replace(['\n', '\r'], ", ");
            crate::link_log::warn_to(root, format!("previous run ended unexpectedly ({detail})"));
            linkcfg::clear_last_run(root);
        }
        if root.join("System/linkSlot/shell/linkslot.sh").is_file() {
            app.boot_mods = Some(BootSchedule::load(root));
        }
        app.state = read_slot_state(root);
        crate::boot_time::mark("state");
        app.language = slot_store::read_language(root);
        crate::boot_time::mark("language");
        app.theme_preset = theme_preset;
        if root.join("linkSlot/Config/carousel.txt").is_file() {
            app.carousel = slot_store::read_carousel(root);
        }
        if root.join("linkSlot/Config/shortcuts.txt").is_file() {
            app.shortcuts = slot_store::read_shortcuts(root);
        }
        if root.join("linkSlot/Config/controls.txt").is_file() {
            app.controls = slot_store::read_controls(root);
        }
        app.restock_recents();
        app.restock_favorites();
        crate::boot_time::mark("restock");
        let config = linkcfg::read(root);
        app.wifi_auto_off_minutes = config.wifi.auto_off_minutes;
        app.sync_mode = config.sync.mode;
        app.wifi_radio_poll_at = 0;
        // A fresh card does not stop at a clock picker: the first Wi-Fi
        // connection runs SNTP, and the clock remains editable from settings.
        app.start();
        crate::boot_time::mark("shelf started");
        app.refresh_masks();
        crate::boot_time::mark("masks");
        app
    }

    fn start(&mut self) {
        // `insert`/`remember_shelf` persist while the game is being resumed.
        // Keep the state file's folder request across that write; the restore
        // below is what decides whether it can still be honoured.
        let wanted_folder_mode = self.state.folder_mode;
        // 上次停在街机界面：直接回柜子（含选中的板和筛选），不再先闪一下书架。
        if let Some(at) = self.arcade_shelf_at() {
            self.shelf_at = at;
            if let Some(platform) = self.shelves[at].0.cabinet() {
                self.enter_arcade(platform);
                if let Phase::Arcade { screen } = &mut self.phase {
                    if let Some(recent) = self.state.shelf_cart.as_ref() {
                        if let Some(index) = self.arcade_boards.iter().position(|cart| {
                            cart.platform == recent.platform && cart.stem == recent.stem
                        }) {
                            screen.index = index;
                        }
                    }
                }
                // 柜子界面不用书架的文件夹视图；`state.folder_mode` 原样留着，
                // 下次回到卡带架时再按需恢复。
                return;
            }
        }
        let seated = if self.single_cart() {
            Some((self.shelf_at, 0))
        } else {
            let stem = self.state.cart.clone();
            let platform = self.state.cart_platform;
            stem.and_then(|stem| self.seat_of(&stem, platform))
        };
        self.phase = Phase::Shelf;
        match seated {
            Some((at, i)) => {
                self.shelf_at = at;
                self.shelf_mut().select(i);
                self.insert(false);
                if let Phase::Inserting { resumed, t, .. } = &mut self.phase {
                    *resumed = true;
                    *t = INSERT_S;
                }
            }
            None => {
                if let Some((at, i)) = self.last_shelf() {
                    self.shelf_at = at;
                    self.shelves[at].1.select(i);
                }
                self.state.cart = None;
                self.state.cart_platform = None;
                self.name_pending = true;
            }
        }
        self.state.folder_mode = wanted_folder_mode;
        self.restore_folder_mode();
    }

    fn last_shelf(&self) -> Option<(usize, usize)> {
        let key = self.state.shelf.as_deref()?;
        let cart = self.state.shelf_cart.as_ref()?;
        let at = self.shelves.iter().position(|(rack, _)| rack.key() == key)?;
        let i = self.shelves[at]
            .1
            .carts
            .iter()
            .position(|c| c.platform == cart.platform && c.stem == cart.stem)?;
        Some((at, i))
    }

    /// 上次停在街机界面时，对应柜子在书架里的下标（开机直接回街机用）。
    fn arcade_shelf_at(&self) -> Option<usize> {
        let key = self.state.shelf.as_deref()?;
        let at = self.shelves.iter().position(|(rack, _)| rack.key() == key)?;
        self.shelves[at].0.cabinet().map(|_| at)
    }

    /// 街机界面记进 `state.ini`：机种 + 选中的板（开机直接回到这里）。
    fn remember_arcade(&mut self) {
        let (platform, index) = match &self.phase {
            Phase::Arcade { screen } => (screen.platform, screen.index),
            _ => return,
        };
        let Some(cart) = self.arcade_boards.get(index) else {
            return;
        };
        let Some((rack, _)) = self.shelves.get(self.shelf_at) else {
            return;
        };
        if rack.cabinet() != Some(platform) {
            return;
        }
        self.state.shelf = Some(rack.key());
        self.state.shelf_cart = Some(Recent {
            platform,
            stem: cart.stem.clone(),
        });
        self.persist();
    }

    fn remember_shelf(&mut self) {
        let shelf = self.shelf();
        let Some(cart) = shelf.carts.get(shelf.index) else {
            return;
        };
        self.state.shelf_cart = Some(Recent {
            platform: cart.platform,
            stem: cart.stem.clone(),
        });
        self.state.shelf = Some(self.shelves[self.shelf_at].0.key());
        self.state.folder_mode = self.folder_mode;
        if self.folder_mode {
            self.state.folder_path = self.current_group_path();
        }
        self.persist();
    }

    fn shelf(&self) -> &Shelf {
        match &self.folder_view {
            Some(view) if view.rack_at == self.shelf_at => &view.shelf,
            _ => &self.shelves[self.shelf_at].1,
        }
    }

    fn shelf_mut(&mut self) -> &mut Shelf {
        match &mut self.folder_view {
            Some(view) if view.rack_at == self.shelf_at => &mut view.shelf,
            _ => &mut self.shelves[self.shelf_at].1,
        }
    }

    fn rack_at(&self, platform: Platform) -> Option<usize> {
        self.shelves
            .iter()
            .position(|(rack, _)| rack.platform() == Some(platform))
    }

    fn current_group(&self) -> Option<&slot_store::FolderGroup> {
        let view = self.folder_view.as_ref()?;
        self.folder_catalog.groups.get(view.group_index)
    }

    fn current_group_path(&self) -> Option<String> {
        let group = self.current_group()?;
        Some(group.path.clone())
    }

    fn folder_display_label(&self) -> Option<String> {
        let group = self.current_group()?;
        Some(group.path.clone())
    }

    /// The header the frontend draws, or `None` outside folder mode.
    pub fn folder_mode(&self) -> bool {
        self.folder_mode
    }

    pub fn folder_header(&self) -> Option<FolderHeader> {
        let view = self.folder_view.as_ref()?;
        let group = self.folder_catalog.groups.get(view.group_index)?;
        let range = self.folder_catalog.range_for(group.platform)?;
        let folder = group.path.clone();
        let game = if self.state.show_rom_title {
            self.selected_stem().map(str::to_string)
        } else {
            None
        };
        Some(FolderHeader {
            folder,
            platform: self.shelves[view.rack_at]
                .0
                .name(self.language)
                .to_string(),
            index: view.group_index - range.start + 1,
            total: range.len(),
            game,
            language: self.language,
        })
    }

    pub fn folder_animation(&self) -> Option<FolderAnimation> {
        let anim = self.folder_anim.as_ref()?;
        let progress =
            (self.now().saturating_sub(anim.started) as f32 / anim.kind.duration() as f32)
                .clamp(0.0, 1.0);
        Some(FolderAnimation {
            kind: anim.kind,
            progress,
            direction: anim.direction,
            previous: anim.previous.clone(),
        })
    }

    /// The hold bar's fill and its fade-out alpha, or `None` when it is hidden.
    pub fn folder_hold_prompt(&self) -> Option<FolderHold> {
        let now = self.now();
        if let Some(since) = self.folder_hold_since {
            let elapsed = now.saturating_sub(since);
            if elapsed < FOLDER_HINT_DELAY_MS {
                return None;
            }
            let span = FOLDER_HOLD_MS - FOLDER_HINT_DELAY_MS;
            let progress = ((elapsed - FOLDER_HINT_DELAY_MS) as f32 / span as f32).clamp(0.0, 1.0);
            return Some(FolderHold {
                progress,
                alpha: 1.0,
            });
        }
        let (at, progress) = self.folder_hold_fade?;
        let gone = now.saturating_sub(at) as f32 / FOLDER_HOLD_FADE_MS as f32;
        (gone < 1.0).then_some(FolderHold {
            progress,
            alpha: 1.0 - gone,
        })
    }

    fn folder_hold_allowed(&self) -> bool {
        self.navigation_visible()
            && self.search_results.is_none()
            && self.search_index.is_none()
            && self.keyboard.is_none()
            && self.utility.is_none()
            && self.web_popup.is_none()
            && self.link_popup.is_none()
            && self.wifi_ui.is_none()
            && self.sync_ui.is_none()
            && self.mods_ui.is_none()
            && self.guide.is_none()
            && self.transfer.is_none()
            && self.sync_insert.is_none()
            && matches!(self.shelf_sync, ShelfSync::Idle)
            && !self.powering_off
    }

    fn cancel_folder_hold(&mut self) {
        self.folder_hold_since = None;
        self.folder_hold_fade = None;
    }

    /// The SELECT key came back up: keep the bar fading instead of blinking out.
    fn release_folder_hold(&mut self) {
        let now = self.now();
        if let Some(since) = self.folder_hold_since.take() {
            let elapsed = now.saturating_sub(since);
            if elapsed >= FOLDER_HINT_DELAY_MS && elapsed < FOLDER_HOLD_MS {
                let span = FOLDER_HOLD_MS - FOLDER_HINT_DELAY_MS;
                let progress = (elapsed - FOLDER_HINT_DELAY_MS) as f32 / span as f32;
                self.folder_hold_fade = Some((now, progress.clamp(0.0, 1.0)));
            }
        }
    }

    fn tick_folder_hold(&mut self, now: Millis) {
        if let Some((at, _)) = self.folder_hold_fade {
            if now.saturating_sub(at) >= FOLDER_HOLD_FADE_MS {
                self.folder_hold_fade = None;
            }
        }
        let Some(since) = self.folder_hold_since else {
            return;
        };
        if !self.folder_hold_allowed() {
            self.cancel_folder_hold();
            return;
        }
        if now.saturating_sub(since) < FOLDER_HOLD_MS {
            return;
        }
        self.folder_hold_since = None;
        self.folder_hold_fade = None;
        self.toggle_folder_mode();
    }

    fn tick_folder_anim(&mut self, now: Millis) {
        if self
            .folder_anim
            .as_ref()
            .is_some_and(|anim| now.saturating_sub(anim.started) >= anim.kind.duration())
        {
            self.folder_anim = None;
        }
    }

    fn toggle_folder_mode(&mut self) {
        if self.folder_mode {
            self.leave_folder_mode();
        } else {
            self.enter_folder_mode();
        }
    }

    fn enter_folder_mode(&mut self) -> bool {
        if self.folder_mode {
            return true;
        }
        let Some(cart) = self.shelf().carts.get(self.shelf().index).cloned() else {
            self.hud.toast(Toast::FolderNone, self.now());
            return false;
        };
        // Platform racks browse their own folders.  The collection racks
        // (Recents, Favorites) have no platform of their own, so use the
        // selected cart's platform and jump to its rack: SELECT still opens
        // the game's folder from any shelf.
        let wanted = self.shelves[self.shelf_at]
            .0
            .platform()
            .unwrap_or(cart.platform);
        // Entry is not a property of the machine on screen: a rack whose ROMs
        // all sit in `Games/<platform>/` has nothing to browse, so the hold
        // opens the first machine that does have folders instead of refusing.
        // Only a card with no folders at all has nothing to show.
        let platform = if self.folder_catalog.is_browsable(wanted) {
            wanted
        } else {
            match self.folder_catalog.groups.first() {
                Some(group) => group.platform,
                None => {
                    self.hud.toast(Toast::FolderNone, self.now());
                    return false;
                }
            }
        };
        let Some(rack_at) = self.rack_at(platform) else {
            self.hud.toast(Toast::FolderNone, self.now());
            return false;
        };
        // A folder of the machine on screen opens the selected cart's own
        // folder when it has one; a fallback machine opens its first folder
        // (the selected cart lives elsewhere, so it has no folder here).
        let group_index = if platform == wanted {
            self.folder_catalog
                .group_or_first(&cart, self.root.as_deref())
        } else {
            self.folder_catalog.first_index(platform)
        };
        let Some(group_index) = group_index else {
            self.hud.toast(Toast::FolderNone, self.now());
            return false;
        };
        if rack_at != self.shelf_at {
            self.show_shelf(rack_at);
        }
        let previous = None;
        if !self.install_folder_view(rack_at, group_index, Some(&cart)) {
            self.hud.toast(Toast::FolderNone, self.now());
            return false;
        }
        self.folder_mode = true;
        self.state.folder_mode = true;
        self.state.folder_path = self.current_group_path();
        self.state.shelf = Some(self.shelves[rack_at].0.key());
        self.state.shelf_cart = Some(Recent {
            platform: cart.platform,
            stem: cart.stem.clone(),
        });
        self.bump_face_generation();
        self.folder_anim = Some(FolderAnim {
            started: self.now(),
            kind: FolderAnimKind::Enter,
            direction: 1,
            previous,
        });
        self.folder_hold_fade = None;
        self.invalidate_shelf_playtime();
        self.name_pending = true;
        self.persist();
        true
    }

    fn leave_folder_mode(&mut self) {
        if !self.folder_mode {
            return;
        }
        let now = self.now();
        let selected = self.shelf().carts.get(self.shelf().index).cloned();
        let previous = self.folder_header();
        let rack_at = self
            .folder_view
            .as_ref()
            .map(|view| view.rack_at)
            .unwrap_or(self.shelf_at);
        let faces = self.take_view_faces();
        self.folder_mode = false;
        self.folder_view = None;
        self.state.folder_mode = false;
        self.bump_face_generation();
        self.apply_view_faces(rack_at, faces);
        self.shelf_at = rack_at;
        let shelf = &mut self.shelves[rack_at].1;
        let index = selected
            .as_ref()
            .and_then(|cart| shelf.carts.iter().position(|c| c.rom == cart.rom))
            .unwrap_or(0);
        if !shelf.carts.is_empty() {
            shelf.select(index.min(shelf.carts.len() - 1));
            self.state.shelf_cart = shelf.carts.get(shelf.index).map(|cart| Recent {
                platform: cart.platform,
                stem: cart.stem.clone(),
            });
        }
        self.state.shelf = Some(self.shelves[rack_at].0.key());
        self.folder_anim = Some(FolderAnim {
            started: now,
            kind: FolderAnimKind::Leave,
            direction: 1,
            previous,
        });
        self.invalidate_shelf_playtime();
        self.name_pending = true;
        self.persist();
    }

    /// Leaving folder mode because another rack took over (favourites, recents,
    /// a followed game) is immediate: there is no title to cross-fade.
    fn abandon_folder_mode(&mut self) {
        if !self.folder_mode {
            return;
        }
        let faces = self.take_view_faces();
        self.folder_mode = false;
        self.folder_view = None;
        self.folder_anim = None;
        self.folder_hold_since = None;
        self.folder_hold_fade = None;
        self.state.folder_mode = false;
        self.bump_face_generation();
        self.invalidated_faces.extend(faces.into_iter().map(|(_, tex)| tex));
        self.persist();
    }

    fn take_view_faces(&mut self) -> Vec<((Platform, PathBuf), TexId)> {
        let Some(mut view) = self.folder_view.take() else {
            return Vec::new();
        };
        let mut faces = Vec::new();
        for index in 0..view.shelf.carts.len() {
            let key = (
                view.shelf.carts[index].platform,
                view.shelf.carts[index].rom.clone(),
            );
            if let Some(tex) = view.shelf.take_face(index) {
                faces.push((key, tex));
            }
        }
        faces
    }

    fn apply_view_faces(&mut self, rack_at: usize, faces: Vec<((Platform, PathBuf), TexId)>) {
        if faces.is_empty() {
            return;
        }
        let Some(shelf) = self.shelves.get_mut(rack_at).map(|(_, shelf)| shelf) else {
            self.invalidated_faces
                .extend(faces.into_iter().map(|(_, tex)| tex));
            return;
        };
        for (key, tex) in faces {
            match shelf
                .carts
                .iter()
                .position(|cart| cart.platform == key.0 && cart.rom == key.1)
            {
                Some(index) => {
                    if let Some(old) = shelf.set_face(index, tex) {
                        self.invalidated_faces.push(old);
                    }
                }
                None => self.invalidated_faces.push(tex),
            }
        }
    }

    fn install_folder_view(
        &mut self,
        rack_at: usize,
        group_index: usize,
        selected: Option<&Cart>,
    ) -> bool {
        let Some(group) = self.folder_catalog.groups.get(group_index).cloned() else {
            return false;
        };
        if self.rack_at(group.platform) != Some(rack_at) {
            return false;
        }
        let mut shelf = Shelf::new(group.carts.clone());
        let source = self
            .folder_view
            .as_ref()
            .map(|view| &view.shelf)
            .unwrap_or(&self.shelves[rack_at].1);
        if let Some(shadow) = source.shadow() {
            shelf.set_shadow(shadow);
        }
        let (notched, rounded) = source.gb_shadows();
        if let Some(notched) = notched {
            shelf.set_gb_shadow(GbShell::Notched, notched);
        }
        if let Some(rounded) = rounded {
            shelf.set_gb_shadow(GbShell::Rounded, rounded);
        }
        let faces = match self.folder_view.take() {
            Some(mut view) => {
                let mut faces = Vec::new();
                for index in 0..view.shelf.carts.len() {
                    let key = (
                        view.shelf.carts[index].platform,
                        view.shelf.carts[index].rom.clone(),
                    );
                    if let Some(tex) = view.shelf.take_face(index) {
                        faces.push((key, tex));
                    }
                }
                faces
            }
            None => drain_faces(&mut self.shelves[rack_at].1),
        };
        let mut free = Vec::new();
        for (key, tex) in faces {
            match shelf
                .carts
                .iter()
                .position(|cart| cart.platform == key.0 && cart.rom == key.1)
            {
                Some(index) => {
                    if let Some(old) = shelf.set_face(index, tex) {
                        free.push(old);
                    }
                }
                None => free.push(tex),
            }
        }
        if let Some(cart) = selected {
            if let Some(index) = shelf.carts.iter().position(|c| c.rom == cart.rom) {
                shelf.select(index);
            } else if let Some(index) = shelf.carts.iter().position(|c| c.stem == cart.stem) {
                shelf.select(index);
            }
        }
        self.invalidated_faces.extend(free);
        self.folder_view = Some(FolderView {
            rack_at,
            group_index,
            shelf,
        });
        self.apply_shelf_shadows();
        true
    }

    fn switch_folder_group(&mut self, direction: i32) {
        if self
            .folder_anim
            .as_ref()
            .is_some_and(|anim| matches!(anim.kind, FolderAnimKind::Enter | FolderAnimKind::Leave))
        {
            return;
        }
        let Some(view) = self.folder_view.as_ref() else {
            return;
        };
        let Some(target) = self.folder_catalog.step(view.group_index, direction) else {
            return;
        };
        if target == view.group_index {
            return;
        }
        let selected = self.shelf().carts.get(self.shelf().index).cloned();
        let previous = self.folder_header();
        let platform = self.folder_catalog.groups[target].platform;
        let Some(rack_at) = self.rack_at(platform) else {
            return;
        };
        let old_platform = self.shelves[self.shelf_at].0.platform();
        if !self.install_folder_view(rack_at, target, selected.as_ref()) {
            return;
        }
        self.shelf_at = rack_at;
        self.bump_face_generation();
        self.folder_anim = Some(FolderAnim {
            started: self.now(),
            kind: FolderAnimKind::Group,
            direction: direction.signum(),
            previous,
        });
        if old_platform != Some(platform) {
            self.shelf_platform = slot_ui::Printed::default();
            self.slot_letter = None;
            self.shelf_named = None;
        }
        self.name_pending = true;
        self.state.folder_mode = true;
        self.state.folder_path = self.current_group_path();
        self.state.shelf = Some(self.shelves[rack_at].0.key());
        self.state.shelf_cart = self
            .shelf()
            .carts
            .get(self.shelf().index)
            .map(|cart| Recent {
                platform: cart.platform,
                stem: cart.stem.clone(),
            });
        self.invalidate_shelf_playtime();
        self.persist();
    }

    fn bump_face_generation(&mut self) {
        self.face_generation = self.face_generation.wrapping_add(1);
        self.core_faces_stem = None;
    }

    fn restore_folder_mode(&mut self) {
        if let Some(mut view) = self.folder_view.take() {
            self.invalidated_faces.extend(view.shelf.take_faces());
        }
        self.folder_mode = false;
        self.folder_anim = None;
        if !self.state.folder_mode {
            return;
        }
        let Some(key) = self.state.shelf.as_deref() else {
            self.state.folder_mode = false;
            self.state.folder_path = None;
            return;
        };
        let Some(rack_at) = self
            .shelves
            .iter()
            .position(|(rack, _)| rack.key() == key)
        else {
            self.state.folder_mode = false;
            self.state.folder_path = None;
            return;
        };
        let Some(platform) = self.shelves[rack_at].0.platform() else {
            self.state.folder_mode = false;
            self.state.folder_path = None;
            return;
        };
        let Some(first) = self.folder_catalog.first_index(platform) else {
            self.folder_mode = false;
            self.state.folder_mode = false;
            self.state.folder_path = None;
            return;
        };
        let running = self
            .state
            .cart
            .as_ref()
            .and_then(|stem| self.seat_of(stem, self.state.cart_platform))
            .and_then(|(at, index)| self.shelves[at].1.carts.get(index).cloned());
        let mut missing = false;
        let mut target = running.as_ref().and_then(|cart| {
            (cart.platform == platform)
                .then(|| {
                    self.folder_catalog
                        .group_of_cart(cart, self.root.as_deref())
                })
                .flatten()
        });
        if target.is_none() {
            // Missing and legacy states (`全部` / `根目录`) both land on the
            // platform's first real folder; only a vanished real folder gets
            // the "folder is gone" notice.
            target = match self
                .state
                .folder_path
                .as_deref()
                .filter(|path| !path.is_empty())
            {
                None => Some(first),
                Some(path) => match self.folder_catalog.find(platform, path) {
                    Some(index) => Some(index),
                    None => {
                        missing = true;
                        Some(first)
                    }
                },
            };
        }
        let Some(group_index) = target else {
            self.state.folder_mode = false;
            self.state.folder_path = None;
            return;
        };
        let selected = running.or_else(|| {
            let want = self.state.shelf_cart.as_ref()?;
            self.folder_catalog.groups[group_index]
                .carts
                .iter()
                .find(|cart| cart.platform == want.platform && cart.stem == want.stem)
                .cloned()
        });
        self.shelf_at = rack_at;
        if !self.install_folder_view(rack_at, group_index, selected.as_ref()) {
            self.folder_mode = false;
            self.state.folder_mode = false;
            self.state.folder_path = None;
            return;
        }
        self.folder_mode = true;
        self.state.folder_mode = true;
        self.state.folder_path = self.current_group_path();
        self.state.shelf = Some(self.shelves[rack_at].0.key());
        self.state.shelf_cart = selected.as_ref().map(|cart| Recent {
            platform: cart.platform,
            stem: cart.stem.clone(),
        });
        self.invalidate_shelf_playtime();
        self.name_pending = true;
        if missing {
            self.hud.toast(Toast::FolderMissing, self.now());
        }
        self.persist();
    }

    fn switch_shelf(&mut self, by: i32) {
        let Some(to) = self.next_shelf(by) else {
            return;
        };
        self.show_shelf(to);
    }

    /// L2 on the shelf jumps straight to the Favorites rack.  It is a
    /// deliberate shortcut for filling the collection from a large library.
    fn jump_to_favorites(&mut self) {
        if self.shelf_at == FAVORITES_AT || self.shelves[FAVORITES_AT].1.carts.is_empty() {
            return;
        }
        self.shelves[FAVORITES_AT].1.select(0);
        self.show_shelf(FAVORITES_AT);
    }

    fn show_shelf(&mut self, to: usize) {
        self.cancel_folder_hold();
        self.abandon_folder_mode();
        self.folder_anim = None;
        self.shelf_mut().release_hold();
        self.play_held = None;
        self.shelf_at = to;
        self.shelves[to].1.release_hold();
        self.shelf_platform = slot_ui::Printed::default();
        self.slot_letter = None;
        self.shelf_named = None;
        self.name_pending = true;
        // 柜子不再单独占一页：切到柜子就直接进街机主界面。
        if let Some(platform) = self.shelves[to].0.cabinet() {
            self.enter_arcade(platform);
        }
    }

    fn jump_letter(&mut self, dir: i32) {
        let before = self.shelf().index;
        match dir > 0 {
            true => self.shelf_mut().jump_next_letter(),
            false => self.shelf_mut().jump_prev_letter(),
        }
        if self.shelf().index == before {
            return;
        }
        let Some(letter) = self.selected_stem().map(slot_store::initial) else {
            return;
        };
        if self.slot_letter != Some(letter) {
            self.shelf_platform = slot_ui::Printed::default();
        }
        self.slot_letter = Some(letter);
        self.shelf_named = None;
        self.name_pending = true;
    }

    /// 当前已激活的平台包机种；没 `root`（`App::new` 阶段）时为空。
    fn hosted_now(&self) -> Vec<Platform> {
        let Some(root) = self.root.as_deref() else {
            return Vec::new();
        };
        slot_store::platform_packs::active_platforms(root)
    }

    /// 平台包被装上/卸掉后同步两台柜子。
    ///
    /// 只在"柜子列表真的变了"时重建书架：每次库刷新都重建会丢掉各架的选中项，
    /// 而装包/卸包是低频事件。重建时按 rack key 找回光标，找不到就按
    /// [`reconcile_shelf_at`] 的规则回落到最近的可选架。
    pub(crate) fn sync_hosted_platforms(&mut self) {
        let hosted = self.hosted_now();
        if hosted == self.hosted {
            return;
        }
        self.hosted = hosted;
        // 主界面若开着而它的平台没了，直接回书架，别画一个空柜。
        self.leave_arcade_if_unhosted();
        let carts: Vec<Cart> = self.library.clone();
        let current = self.shelves[self.shelf_at].0.key();
        let cursors: Vec<(String, Option<(Platform, String)>)> = self
            .shelves
            .iter()
            .map(|(rack, shelf)| {
                let cursor = shelf
                    .carts
                    .get(shelf.index)
                    .map(|cart| (cart.platform, cart.stem.clone()));
                (rack.key(), cursor)
            })
            .collect();
        let old_at = self.shelf_at;
        self.shelves = shelves_of(carts, &self.state, &self.hosted);
        self.shelf_at = self
            .shelves
            .iter()
            .position(|(rack, _)| rack.key() == current)
            .unwrap_or_else(|| {
                reconcile_shelf_at(&self.shelves, old_at.min(self.shelves.len().saturating_sub(1)))
            });
        for (rack, shelf) in &mut self.shelves {
            let Some((_, Some((platform, stem)))) =
                cursors.iter().find(|(key, _)| *key == rack.key())
            else {
                continue;
            };
            if let Some(index) = shelf
                .carts
                .iter()
                .position(|cart| cart.platform == *platform && cart.stem == *stem)
            {
                shelf.select(index);
            }
        }
        let len = self.shelves[self.shelf_at].1.carts.len();
        self.shelves[self.shelf_at].1.index = self.shelves[self.shelf_at].1.index.min(len.saturating_sub(1));
    }

    /// 主界面若还开着、但它依赖的平台已经不在 `hosted` 里，就回书架。
    ///
    /// 这条必须跟着"平台包列表变化"走：Web 页面可以在浏览主界面时卸载平台包，
    /// 柜子会从书架消失、板列表变空；若 `phase` 还停在 `Arcade`，用户就滞留在
    /// 一个已经不存在的主机上（不 panic，但状态是错的）。
    fn leave_arcade_if_unhosted(&mut self) {
        match &self.phase {
            Phase::Arcade { screen } => {
                if !self.hosted.contains(&screen.platform) {
                    self.phase = Phase::Shelf;
                }
            }
            // 门开着时包被卸掉：直接关门回书架（记录留在卡上，不丢）。
            Phase::Service { state } => {
                if !self.hosted.contains(&state.platform) {
                    self.phase = Phase::Shelf;
                    self.arcade_door = None;
                    self.hud.toast(Toast::PacksChanged, self.now());
                }
            }
            _ => {}
        }
    }

    /// 库或平台包变化后的书架重建（**这是生产路径**：`reload_shelves` 扫完盘就
    /// 调它，测试也调它，没有第二份拷贝）。
    ///
    /// 做四件事：同步柜子列表（并让已失去平台的主界面退回书架）、按 `carts`
    /// 重建书架、按 rack key 还原每架的选中项、主界面开着时刷新 DAT 与板列表。
    ///
    /// `cursors` 由调用方在**清空书架之前**收集（`reload_shelves` 还要把 folder
    /// 模式下的当前项覆盖进去）；测试传空切片即可。
    pub(crate) fn resync_after_library_change(
        &mut self,
        carts: Vec<Cart>,
        folder_catalog: FolderCatalog,
        cursors: Vec<(String, Option<(Platform, String)>)>,
    ) {
        self.hosted = self.hosted_now();
        self.leave_arcade_if_unhosted();
        let current = self.shelves[self.shelf_at].0.key();
        let old_at = self.shelf_at;
        self.library = carts.clone();
        self.shelves = shelves_of(carts, &self.state, &self.hosted);
        self.apply_shelf_shadows();
        self.folder_catalog = folder_catalog;
        self.shelf_at = self
            .shelves
            .iter()
            .position(|(rack, _)| rack.key() == current)
            .unwrap_or_else(|| {
                reconcile_shelf_at(&self.shelves, old_at.min(self.shelves.len().saturating_sub(1)))
            });
        for (rack, shelf) in &mut self.shelves {
            let Some((_, Some((platform, stem)))) =
                cursors.iter().find(|(key, _)| *key == rack.key())
            else {
                continue;
            };
            if let Some(index) = shelf
                .carts
                .iter()
                .position(|cart| cart.platform == *platform && cart.stem == *stem)
            {
                shelf.select(index);
            }
        }
        if let Phase::Arcade { screen } = &self.phase {
            let platform = screen.platform;
            self.reload_arcade_catalog(platform);
            self.refresh_arcade_boards();
        }
    }

    /// 进入柜子对应的主界面（A 键）。
    fn enter_arcade(&mut self, platform: Platform) {
        let mut screen = crate::arcade::ArcadeScreen::new(platform);
        // FREE PLAY 存在 `Config/arcade.ini`；读不到就用默认（开）。
        if let Some(root) = self.root.clone() {
            screen.free_play = crate::service::read_records(&root).free_play;
        }
        // 从货架进柜是**全新机台**：上一局留下的快照（退出 / 服务门）不该带进来。
        self.arcade_return = None;
        self.arcade_door = None;
        self.arcade_coins = 0;
        self.arcade_coin_down = false;
        self.phase = Phase::Arcade { screen };
        self.reload_arcade_catalog(platform);
        self.refresh_arcade_boards();
    }

    /// L1/R1：和书架一致——切到相邻机种，也就是先退出柜子、再按书架规则换架。
    /// 这样街机界面里的 L1/R1 和其他机种的手感完全一样。
    fn switch_arcade_machine(&mut self, by: i32) {
        let Some(to) = self.next_shelf(by) else {
            return;
        };
        // 先离开街机相位；`show_shelf` 遇到柜子会直接进入另一个街机机种。
        self.phase = Phase::Shelf;
        self.show_shelf(to);
    }

    /// 加载主界面用的 DAT 与筛选条。只在进入 Arcade / 切平台 / 库刷新时调用，
    /// 不能每帧调：一张 8039 条的 DAT release 也要 13 ms。
    fn reload_arcade_catalog(&mut self, platform: Platform) {
        let Some(root) = self.root.clone() else {
            self.arcade_catalog = None;
            self.arcade_systems = Vec::new();
            return;
        };
        let catalog = slot_store::arcade_dat::Catalog::load(&root, platform);
        let screen = crate::arcade::ArcadeScreen::new(platform);
        self.arcade_systems = screen.systems(&catalog, &self.library);
        self.arcade_catalog = Some(catalog);
    }

    /// 按当前筛选重算"这一屏有哪些板"，并把 `index` 夹进新长度。
    fn refresh_arcade_boards(&mut self) {
        let Phase::Arcade { screen } = &self.phase else {
            self.arcade_boards.clear();
            return;
        };
        let boards = match self.arcade_catalog.as_ref() {
            Some(catalog) => screen
                .boards(catalog, &self.library)
                .into_iter()
                .cloned()
                .collect(),
            None => Vec::new(),
        };
        self.arcade_boards = boards;
        let len = self.arcade_boards.len();
        if let Phase::Arcade { screen } = &mut self.phase {
            screen.set_index(screen.index, len);
        }
    }

    /// 回到机台那一屏之后要做的事：把快照里的选中项**按 set 名**落回最新的板列表。
    ///
    /// 快照的下标属于开局那一刻的列表；游戏期间库可能变了（卡带传输收到新板、
    /// Web 端加了 ROM），直接用旧下标会指到别的板上——所以与开机续玩（`start`）、
    /// 换库后复位光标（`resync_after_library_change`）一样，按 `stem` 找回。
    /// 找不到（板被删了 / 不在当前筛选里）就留在 `refresh_arcade_boards` 夹紧后
    /// 的位置。阶段不动：`ArcadeScreen::parked()` 拍的时候就是 `Main`，要回
    /// attract 的调用方自己改。
    ///
    /// 只重算板列表、**不重读 DAT**：筛选条（`arcade_systems`）与快照里的筛选是
    /// 进柜时配好的一对，退回来不该变；重读一次 8039 条的 DAT 要 13 ms，而真读
    /// 挂了会把带筛选的光标落进一片空列表里。装包 / 卸包走 `resync_after_library_change`。
    /// 连 DAT 都没有时（只可能是异常状态）整段跳过：重算只会把缓存清空。
    fn reseat_arcade(&mut self) {
        // 平台包在游戏里被卸掉：别把用户留在一台不存在的机台上。
        self.leave_arcade_if_unhosted();
        let Phase::Arcade { screen } = &self.phase else {
            return;
        };
        // 没有 DAT 就没有筛选条、也重算不了板列表（`refresh_arcade_boards` 会清空
        // 缓存并把光标夹到 0）：这种情况保留缓存的那份，光标不动。
        if self.arcade_catalog.is_none() {
            return;
        }
        // 旧列表还在：先用它把快照下标翻译成 set 名。
        let wanted = self.arcade_boards.get(screen.index).map(|cart| cart.stem.clone());
        self.refresh_arcade_boards();
        // 简介缓存按 `(机种, 下标)` 命中，下标的含义可能已经换了；重读一次。
        self.arcade_intro = None;
        self.arcade_remembered = None;
        if let Some(stem) = wanted {
            let len = self.arcade_boards.len();
            if let Some(at) = self.arcade_boards.iter().position(|cart| cart.stem == stem) {
                if let Phase::Arcade { screen } = &mut self.phase {
                    screen.set_index(at, len);
                }
            }
        }
    }

    /// 主界面的按键：全部在这里消化，**绝不**落到书架的翻架/启动/返回分支。
    fn arcade_input(&mut self, action: Action) {
        use crate::arcade::{ArcadeAction, ArcadeKey, ArcadeStage};
        let stage = match &self.phase {
            Phase::Arcade { screen } => screen.stage(),
            _ => return,
        };
        match stage {
            // 落槽 / 退卡 / 通电动画期间所有键都吞掉（状态机自己也拒绝，这里是双保险）。
            ArcadeStage::Dock | ArcadeStage::Undock | ArcadeStage::Inserting => return,
            ArcadeStage::Attract => {
                match action {
                    Action::GbaDown(Btn::Select) => self.arcade_coin(),
                    Action::GbaDown(Btn::Start) => self.arcade_start(),
                    Action::GbaUp(Btn::B) => self.arcade_back(),
                    // The menu still opens over the attract loop.
                    Action::QuickMenu | Action::GameMenu => self.pause_arcade_into_menu(),
                    // 其余键（含 ←/→、A、X、Y）在 attract 里不响应。
                    _ => {}
                }
                return;
            }
            ArcadeStage::Main => {
                // 简介框：长按 B（进度条走满，见 `update`）进入；进入后
                // ↑↓ 逐行滚动、B 退出，其余键吞掉。
                if matches!(&self.phase, Phase::Arcade { screen } if screen.intro_focus) {
                    let max = self.arcade_intro_scroll_max();
                    let Phase::Arcade { screen } = &mut self.phase else {
                        return;
                    };
                    match action {
                        Action::GbaDown(Btn::Down) => {
                            screen.intro_scroll = (screen.intro_scroll + 1).min(max);
                        }
                        Action::GbaDown(Btn::Up) => {
                            screen.intro_scroll = screen.intro_scroll.saturating_sub(1);
                        }
                        Action::GbaUp(Btn::B) => {
                            // 进简介框的那次长按，松手不算退出；之后再按 B 才退。
                            if self.arcade_b_held.take().is_none() {
                                screen.intro_focus = false;
                            }
                        }
                        _ => {}
                    }
                    return;
                }
                match action {
                    Action::GbaDown(Btn::B) => {
                        // 没有简介的板：长按本来什么都不会发生，直接说一声，
                        // 别让手感像"按键坏了"。（简介还没读出来时按原样走长按。）
                        if self.arcade_intro.is_some() && !self.arcade_has_intro() {
                            self.hud.toast(Toast::NoIntro, self.now());
                            return;
                        }
                        self.arcade_b_held = Some(self.now());
                        return;
                    }
                    Action::GbaUp(Btn::B) => {
                        // 没走满进度条就松手 = 普通 B（主界面本来就没有动作）。
                        self.arcade_b_held = None;
                        return;
                    }
                    _ => {}
                }
            }
        }
        let key = match action {
            // 封面网格：←/→ 选游戏、↑/↓ 换行。
            Action::GbaDown(Btn::Left) => ArcadeKey::Left,
            Action::GbaDown(Btn::Right) => ArcadeKey::Right,
            Action::GbaDown(Btn::Up) => ArcadeKey::Up,
            Action::GbaDown(Btn::Down) => ArcadeKey::Down,
            // L1/R1：换机种（和书架一致：退出柜子，切到相邻机种）。
            Action::GbaDown(Btn::L1) | Action::ShelfLeft => {
                self.switch_arcade_machine(-1);
                return;
            }
            Action::GbaDown(Btn::R1) | Action::ShelfRight => {
                self.switch_arcade_machine(1);
                return;
            }
            Action::QuickMenu | Action::GameMenu => {
                self.pause_arcade_into_menu();
                return;
            }
            Action::GbaUp(Btn::X) => ArcadeKey::Filter,
            Action::GbaUp(Btn::B) => ArcadeKey::Back,
            Action::GbaUp(Btn::A) | Action::Insert => ArcadeKey::Insert,
            // Main 下 START 开门；Attract 的 START 走 `arcade_start()`（已在上面的
            // 阶段分派里处理），这里只处理 Main。
            Action::GbaDown(Btn::Start) => {
                self.open_service();
                return;
            }
            // 其余键（MENU、字母跳转、L2/R2…）在本阶段一律吞掉。
            _ => return,
        };
        let boards = self.arcade_boards.len();
        let systems = self.arcade_systems.clone();
        let Phase::Arcade { screen } = &mut self.phase else {
            return;
        };
        let outcome = screen.key(key, boards, &systems);
        match outcome {
            ArcadeAction::Insert => {
                // A：把选中的板插进 JAMMA 槽，进入消磁/attract（5b 才启动核心）。
                let Phase::Arcade { screen } = &mut self.phase else {
                    return;
                };
                screen.insert(boards);
            }
            ArcadeAction::None => {
                // 换了筛选 → 板列表变了，重算缓存。
                if key == ArcadeKey::Filter {
                    self.refresh_arcade_boards();
                }
            }
        }
    }

    /// M on the cabinet screen: park the screen and open the quick menu over it.
    /// Closing the menu comes back here instead of to the shelf.
    fn pause_arcade_into_menu(&mut self) {
        let Phase::Arcade { screen } = std::mem::replace(&mut self.phase, Phase::Shelf) else {
            return;
        };
        self.arcade_paused = Some(screen);
        self.open_quick_menu();
    }

    /// SELECT：投币（只在 attract 生效）。
    fn arcade_coin(&mut self) {
        if let Phase::Arcade { screen } = &mut self.phase {
            screen.coin();
        }
    }

    /// START：开始游戏。**5a 不启动核心**，只留一条日志并留在 attract。
    fn arcade_start(&mut self) {
        let Phase::Arcade { screen } = &self.phase else {
            return;
        };
        let stem = self
            .arcade_boards
            .get(screen.index)
            .map(|cart| cart.stem.clone())
            .unwrap_or_default();
        // 面板上已经投进去的币：核心起来后要原数补给游戏（`arcade_coin_*`）。
        let credits = screen.credits();
        // 机台信息留一份给游戏中的小牌（机台相位马上就被 Inserting 换掉了）。
        let plaque = self.arcade_view().map(|view| ArcadePlay {
            title: view.title.clone(),
            meta: view.meta.clone().unwrap_or_default(),
            free_play: view.free_play,
            vertical: view.vertical,
        });
        let Phase::Arcade { screen } = &mut self.phase else {
            return;
        };
        if !screen.start() {
            return;
        }
        self.arcade_play = plaque;
        // 面板上投过的币记下来，等核心起来再补给游戏（见 `tick_arcade_coins`）。
        // `credits` 取的是 `start()` **之前**的值：非 FREE PLAY 下开局那枚会被扣，
        // 但机器上确实收到过它，所以一并补给核心。
        self.arcade_coins = credits;
        self.arcade_coin_at = 0;
        self.arcade_coin_until = 0;
        self.arcade_coin_down = false;
        // 记一次开局（`Config/arcade.ini`），失败只打日志。
        if let Some(root) = self.root.clone() {
            let mut records = crate::service::read_records(&root);
            crate::service::bump_launch(&mut records, &stem, &slot_store::stamp_now());
            if let Err(error) = crate::service::write_records(&root, &records) {
                eprintln!("slot: arcade records: {error}");
            }
        }
        // 真正启动走卡带那条管线：`session::sync_core` 看到 `Inserting` 才开核心、
        // 起 emu，`core_ready` 回调后才进 `Playing`。`app` 自己 `open_core` 只会
        // 得到一个没有线程喂帧的 `Playing`（黑屏）。
        // 存一张主界面快照（机种 / 筛选 / 光标，卡槽已清空）：退出游戏要回到
        // 出发那块板，而不是光标回第 1 块的全新机台。
        self.arcade_return = Some(screen.parked());
        self.state.cart = None;
        self.state.cart_platform = None;
        self.phase = Phase::Inserting {
            cart: stem,
            t: 0.0,
            core_ready: false,
            resumed: false,
            clean: false,
        };
    }

    /// 把机台面板上投的币补给核心：FBNeo 的投币输入就是 SELECT，所以这里按
    /// "按住 [`ARCADE_COIN_HOLD_MS`] → 松开 [`ARCADE_COIN_GAP_MS`]" 逐枚发脉冲。
    ///
    /// 只在"机台开的、正在跑"的游戏里发；币数留着等真正进游戏（核心还没就绪时
    /// 不能把币丢给一台还没上电的机器）。
    fn tick_arcade_coins(&mut self) {
        if self.arcade_coins == 0 || !self.arcade_playing() {
            self.arcade_coin_down = false;
            return;
        }
        let now = self.now();
        if self.arcade_coin_down {
            self.arcade_coin_down = now < self.arcade_coin_until;
            return;
        }
        if now >= self.arcade_coin_at {
            self.arcade_coins -= 1;
            self.arcade_coin_down = true;
            self.arcade_coin_until = now.saturating_add(ARCADE_COIN_HOLD_MS);
            self.arcade_coin_at = now.saturating_add(ARCADE_COIN_GAP_MS);
        }
    }

    /// B：attract → 回到 PCB 架。
    fn arcade_back(&mut self) {
        if let Phase::Arcade { screen } = &mut self.phase {
            screen.back();
        }
    }

    /// 选中的板有没有可读的简介：决定长按 B 是进简介框还是只说一声。
    fn arcade_has_intro(&self) -> bool {
        self.arcade_intro
            .as_ref()
            .is_some_and(|(_, _, lines)| !lines.is_empty())
    }

    /// 简介框一次能显示的行数（字号/行高和 `frontend` 的简介贴图一致）。
    fn arcade_intro_scroll_max(&self) -> usize {
        let lines = self
            .arcade_intro
            .as_ref()
            .map_or(0, |(_, _, lines)| lines.len());
        lines.saturating_sub(arcade_intro_visible_lines())
    }

    /// 选中的板子换了就重读简介文件（`Info/<platform>/<stem>.txt`），并折行。
    fn sync_arcade_intro(&mut self) {
        let (platform, index) = match &self.phase {
            Phase::Arcade { screen } => (screen.platform, screen.index),
            _ => return,
        };
        if self
            .arcade_intro
            .as_ref()
            .is_some_and(|(cached_platform, cached_index, _)| {
                *cached_platform == platform && *cached_index == index
            })
        {
            return;
        }
        let mut lines = Vec::new();
        if let (Some(root), Some(cart)) = (self.root.clone(), self.arcade_boards.get(index)) {
            if let Some(path) = slot_store::cart_meta::intro_path(&root, cart) {
                if let Ok(text) = std::fs::read_to_string(path) {
                    let text = text.trim();
                    if !text.is_empty() {
                        lines = slot_ui::text::wrap_lines(
                            text,
                            ARCADE_INTRO_PX,
                            ARCADE_INTRO_W as f32 - 4.0,
                        )
                        .into_iter()
                        .take(400)
                        .collect();
                    }
                }
            }
        }
        self.arcade_intro = Some((platform, index, lines));
    }

    /// 服务门要显示的文字（`frontend` 光栅化）。只算字符串，不碰 `Draw`。
    pub fn service_view(&self) -> Option<ServiceView> {
        let Phase::Service { state } = &self.phase else {
            return None;
        };
        let lang = self.language;
        fn t(lang: slot_i18n::Language, key: &'static str) -> String {
            slot_i18n::t(lang, key).to_string()
        }
        let on_off = |on: bool| {
            if on {
                t(lang, "device.app.arcade.service.on")
            } else {
                t(lang, "device.app.arcade.service.off")
            }
        };
        let bios = match self.root.as_deref().map(|root| state.bios(root)) {
            Some(crate::arcade::BiosState::Present) => "Present".to_string(),
            Some(crate::arcade::BiosState::Missing) => "Missing".to_string(),
            _ => "—".to_string(),
        };
        let record = state.records.set(&state.set);
        let meta = self
            .arcade_catalog
            .as_ref()
            .and_then(|catalog| catalog.get(&state.set))
            .map(|entry| {
                (
                    entry.title.clone(),
                    entry.system.clone(),
                    entry.year.clone(),
                )
            });
        let mut rows = Vec::new();
        let mut note = None;
        match state.page {
            crate::service::ServicePage::Overview => {
                rows.push(format!("{}: FBNeo", t(lang, "device.app.arcade.service.selected_core")));
                rows.push(format!("BIOS: {bios}"));
                rows.push(format!(
                    "{}: {}",
                    t(lang, "device.app.arcade.service.free_play"),
                    on_off(state.free_play())
                ));
                rows.push(format!("{}: {}", t(lang, "device.app.arcade.service.jamma"), ""));
            }
            crate::service::ServicePage::Board => {
                let (title, system, year) = meta.unwrap_or_default();
                rows.push(format!("SET: {}", state.set));
                rows.push(format!("TITLE: {title}"));
                rows.push(format!("SYSTEM: {system} · {year}"));
                rows.push(format!(
                    "{}: {}",
                    t(lang, "device.app.arcade.service.launches"),
                    record.launches
                ));
                rows.push(format!(
                    "{}: {}",
                    t(lang, "device.app.arcade.service.last_played"),
                    record
                        .last_played
                        .unwrap_or_else(|| t(lang, "device.app.arcade.service.never"))
                ));
                rows.push(t(lang, "device.app.arcade.service.leave_board"));
            }
            crate::service::ServicePage::Bios => {
                rows.push(format!("BIOS/fbneo/neogeo.zip: {bios}"));
                rows.push(format!("BIOS/neogeo.zip: {bios}"));
                note = Some(t(lang, "device.app.arcade.service.read_only"));
            }
            crate::service::ServicePage::Core => {
                rows.push(format!("{}: FBNeo", t(lang, "device.app.arcade.service.selected_core")));
                note = Some(t(lang, "device.app.arcade.service.only_core"));
            }
            crate::service::ServicePage::Dip => match state.dips() {
                Some(bits) => {
                    for (index, on) in bits.iter().enumerate() {
                        rows.push(format!("DIP {}: {}", index + 1, on_off(*on)));
                    }
                    note = Some(t(lang, "device.app.arcade.service.dip_note"));
                }
                None => note = Some(t(lang, "device.app.arcade.service.no_dip")),
            },
        }
        let confirm = state.confirm.map(|_| {
            vec![
                t(lang, "device.app.arcade.service.save_close"),
                t(lang, "device.app.arcade.service.discard"),
                t(lang, "device.app.arcade.service.cancel"),
            ]
        });
        Some(ServiceView {
            // 标题就是页名；`dirty` 只在底栏与确认框里体现，不塞进标题。
            title: t(lang, state.page.title_key()),
            note,
            rows,
            confirm,
            focus: state.focus,
            dirty: state.dirty,
        })
    }

    pub fn set_service_faces(&mut self, faces: ServiceFaces) {
        self.service_faces = faces;
    }

    pub fn set_service_legend_faces(&mut self, left: Vec<(TexId, u32)>, right: Vec<(TexId, u32)>) {
        self.service_legend = (left, right);
    }

    /// 开门（`Main` + START）。记录从 `Config/arcade.ini` 读；FREE PLAY 也从那里来。
    fn open_service(&mut self) {
        let (stage, platform, index) = match &self.phase {
            Phase::Arcade { screen } => (screen.stage(), screen.platform, screen.index),
            _ => return,
        };
        if !crate::service::door_opens(stage) {
            // START is the cabinet's service key too: say why nothing opened.
            self.hud.toast(Toast::ServiceBusy, self.now());
            return;
        }
        let set = self
            .arcade_boards
            .get(index)
            .map(|cart| cart.stem.clone())
            .unwrap_or_default();
        // 存一张主界面快照：关门要回到开门前那块板、那个筛选，不是全新机台。
        if let Phase::Arcade { screen } = &self.phase {
            self.arcade_door = Some(screen.parked());
        }
        let records = match self.root.as_deref() {
            Some(root) => crate::service::read_records(root),
            None => crate::service::Records::default(),
        };
        let state = crate::service::ServiceState::open(records, platform, set);
        self.phase = Phase::Service { state };
    }

    /// 关门（`save` 为真是"保存并关闭"）。
    fn close_service(&mut self, save: bool) {
        let Phase::Service { state } = &mut self.phase else {
            return;
        };
        let platform = state.platform;
        if save {
            if let Some(root) = self.root.clone() {
                state.save(&root);
            }
        }
        let free_play = state.free_play();
        // 回到开门前那块板、那个筛选（快照在 `open_service` 里存）；没有快照
        // （从别处进的门）才退回全新机台。
        let mut screen = self
            .arcade_door
            .take()
            .unwrap_or_else(|| crate::arcade::ArcadeScreen::new(platform));
        screen.free_play = free_play;
        self.phase = Phase::Arcade { screen };
        self.reseat_arcade();
    }

    /// 门内的按键：全部在这里消化，绝不穿透到书架/主界面。
    fn service_input(&mut self, action: Action) {
        let Phase::Service { state } = &mut self.phase else {
            return;
        };
        if state.confirm.is_some() {
            match action {
                Action::GbaDown(Btn::Left) | Action::ShelfLeft => state.move_confirm(-1),
                Action::GbaDown(Btn::Right) | Action::ShelfRight => state.move_confirm(1),
                Action::GbaUp(Btn::A) | Action::Insert => {
                    let choice = state.resolve_confirm();
                    match choice {
                        Some(save) => self.close_service(save),
                        None => {}
                    }
                }
                Action::GbaUp(Btn::B) => {
                    state.confirm = None;
                }
                _ => {}
            }
            return;
        }
        match action {
            Action::ShelfLeft | Action::GbaDown(Btn::Left) | Action::GbaDown(Btn::L1) => {
                state.prev_page()
            }
            Action::ShelfRight | Action::GbaDown(Btn::Right) | Action::GbaDown(Btn::R1) => {
                state.next_page()
            }
            Action::GbaDown(Btn::Up) => state.move_focus(-1),
            Action::GbaDown(Btn::Down) => state.move_focus(1),
            Action::GbaUp(Btn::A) | Action::Insert => {
                let leave = state.activate();
                if leave {
                    self.close_service(true);
                }
            }
            Action::GbaUp(Btn::B) => {
                if state.request_close() {
                    self.close_service(false);
                }
            }
            // 其余键（START / MENU / X / Y…）在门里没有动作，吞掉。
            _ => {}
        }
    }

    /// 主界面当前要显示的一切**文字**，由 `frontend` 光栅化。
    ///
    /// `app` 只会用已上传的纹理，不能自己排版；所以这里把字符串算好，前端只负责
    /// "把这段字做成贴图"。返回值同样被前端当作签名：相等就复用旧纹理。
    pub fn arcade_view(&self) -> Option<ArcadeView> {
        let Phase::Arcade { screen } = &self.phase else {
            return None;
        };
        let lang = self.language;
        let platform = screen.platform;
        let boards = &self.arcade_boards;
        let count = boards.len();
        let current = boards.get(screen.index);

        let mut filters = vec![slot_i18n::t(lang, "device.app.arcade.filter_all").to_string()];
        filters.extend(self.arcade_systems.iter().cloned());
        let filter_index = match screen.filter.system() {
            None => 0,
            Some(system) => self
                .arcade_systems
                .iter()
                .position(|name| name == system)
                .map(|index| index + 1)
                .unwrap_or(0),
        };

        let title = match platform {
            Platform::Neogeo => slot_i18n::t(lang, "device.app.arcade.neogeo"),
            _ => slot_i18n::t(lang, "device.app.arcade.title"),
        };
        let header = format!(
            "{title} · {}",
            slot_i18n::t(lang, "device.app.arcade.boards")
                .replace("{n}", &count.to_string())
        );
        let vertical = current.is_some_and(|cart| {
            self.arcade_catalog
                .as_ref()
                .and_then(|catalog| catalog.get(&cart.stem))
                .or_else(|| {
                    self.arcade_catalog
                        .as_ref()
                        .and_then(|catalog| catalog.get(&cart.stem.to_ascii_lowercase()))
                })
                .is_some_and(|entry| {
                    entry.orientation == slot_store::arcade_dat::Orientation::Vertical
                })
        });
        let meta = current.map(|cart| {
            let (system, year, players, orientation) = match self
                .arcade_catalog
                .as_ref()
                .and_then(|catalog| catalog.get(&cart.stem))
            {
                Some(entry) => (
                    entry.system.clone(),
                    entry.year.clone(),
                    entry.players,
                    entry.orientation,
                ),
                None => (String::new(), String::new(), 1, Default::default()),
            };
            let orientation = match orientation {
                slot_store::arcade_dat::Orientation::Vertical => {
                    slot_i18n::t(lang, "device.app.arcade.orientation_v").to_string()
                }
                _ => slot_i18n::t(lang, "device.app.arcade.orientation_h").to_string(),
            };
            let system = if system.is_empty() {
                "—".to_string()
            } else {
                system
            };
            let year = if year.is_empty() {
                "—".to_string()
            } else {
                year
            };
            format!("{system} · {year} · {players}P · {orientation}")
        });
        let set = current.map(|cart| {
            slot_i18n::t(lang, "device.app.arcade.set")
                .replace("{set}", &cart.stem)
                .replace("{core}", "FBNeo")
        });
        let bios_missing = matches!(
            self.arcade_catalog.is_some()
                .then(|| self.root.as_deref())
                .flatten()
                .map(|root| crate::arcade::bios_state(root, platform)),
            Some(crate::arcade::BiosState::Missing)
        );
        // NeoGeo 的屏幕是固定的 304×224（MVS 硬件），Arcade 的各板不同就不写死。
        //
        // 注意 `304` 是**可视区**（设计稿画的框），帧缓冲是 `320×224`（见
        // `slot_model::machine::NEOGEO.canvas`）。两者不是同一个数，别当成 bug
        // 把文案改成 320：玩家看到的是可视区。
        let geometry = match platform {
            Platform::Neogeo => Some("304×224 · 2x".to_string()),
            _ => None,
        };
        let page = crate::arcade::grid_window(screen.index, count);
        let page_boards: Vec<&Cart> = page.clone().filter_map(|at| boards.get(at)).collect();
        let titles: Vec<String> = page_boards.iter().map(|cart| cart.title.clone()).collect();
        let covers: Vec<Option<PathBuf>> = page_boards
            .iter()
            .map(|cart| self.arcade_cover_for(cart))
            .collect();
        Some(ArcadeView {
            header,
            platform,
            filters,
            filter_index,
            titles,
            covers,
            title: current
                .map(|cart| cart.title.clone())
                .unwrap_or_else(|| slot_i18n::t(lang, "device.app.arcade.no_boards").to_string()),
            meta,
            set,
            bios_missing,
            core_missing: screen.core_missing(),
            geometry,
            vertical,
            stage: screen.stage(),
            credits: match screen.stage {
                crate::arcade::Stage::Attract { credits, .. } => credits,
                _ => 0,
            },
            free_play: screen.free_play(),
            index: screen.index,
            count,
            intro_lines: self
                .arcade_intro
                .as_ref()
                .map(|(_, _, lines)| lines.clone())
                .unwrap_or_default(),
            intro_focus: screen.intro_focus,
            intro_scroll: {
                let lines = self
                    .arcade_intro
                    .as_ref()
                    .map_or(0, |(_, _, lines)| lines.len());
                screen
                    .intro_scroll
                    .min(lines.saturating_sub(arcade_intro_visible_lines()))
            },
            intro_visible: arcade_intro_visible_lines(),
        })
    }

    /// The selected board's artwork for the cabinet CRT: `slot_store` resolves
    /// the cover sidecar, the label art and the conventional path in one call.
    pub fn arcade_cover_path(&self) -> Option<PathBuf> {
        let Phase::Arcade { screen } = &self.phase else {
            return None;
        };
        let cart = self.arcade_boards.get(screen.index)?;
        self.arcade_cover_for(cart)
    }

    /// 封面网格里某一块板的封面路径（`None` = 用占位）。
    fn arcade_cover_for(&self, cart: &Cart) -> Option<PathBuf> {
        let root = self.root.as_deref()?;
        slot_store::cart_meta::cover_path(root, cart)
    }

    /// 选中卡带的介绍视频（Tianma 的 `media/<game>/video.mp4`，或卡上的
    /// `Info/<平台>/<stem>.mp4`）。`None` = CRT 退回封面。
    pub fn arcade_video_path(&self) -> Option<PathBuf> {
        let Phase::Arcade { screen } = &self.phase else {
            return None;
        };
        let cart = self.arcade_boards.get(screen.index)?;
        let root = self.root.as_deref()?;
        slot_store::cart_meta::video_path(root, cart)
    }

    /// 换掉街机 CRT 的画面（视频帧），`None` = 交回封面/内置 attract。
    pub fn set_arcade_crt_face(&mut self, face: Option<(TexId, u32, u32)>) {
        self.arcade_faces.crt = face;
    }

    /// 街机开局那 0.73 s（可能更久：核心还没就绪时相位会一直停着）要用的一行
    /// 载入文案。`None` = 现在不是街机载入。
    pub fn arcade_loading_label(&self) -> Option<String> {
        if !matches!(self.phase, Phase::Inserting { .. }) || self.arcade_return.is_none() {
            return None;
        }
        let play = self.arcade_play.as_ref()?;
        let lang = self.language;
        Some(format!(
            "{}  {}",
            slot_i18n::t(lang, "device.app.arcade.loading"),
            play.title
        ))
    }

    /// 从机台开的游戏还在跑吗？（决定要不要画街机小牌）
    pub fn arcade_playing(&self) -> bool {
        matches!(self.phase, Phase::Playing { .. }) && self.arcade_return.is_some()
    }

    /// 游戏中左下小牌的两行字：`(SET 标题, 机板 · 年份 · 免费/币)`。
    pub fn arcade_plaque(&self) -> Option<(String, String)> {
        if !self.arcade_playing() {
            return None;
        }
        let play = self.arcade_play.as_ref()?;
        let meta = if play.free_play {
            format!("{} · FREE PLAY", play.meta)
        } else {
            play.meta.clone()
        };
        Some((play.title.clone(), meta))
    }

    /// 游戏中开场 2.6 s 的机台小牌：surface 牌 + 红色书脊 + 两行字。
    fn draw_arcade_plaque(&self, out: &mut Vec<Draw>) {
        let elapsed = self.now().saturating_sub(self.arcade_play_at);
        if elapsed >= ARCADE_PLAQUE_MS {
            return;
        }
        // 180 ms 淡入 + 最后 400 ms 淡出。
        let fade = (elapsed as f32 / 180.0).min(1.0)
            * ((ARCADE_PLAQUE_MS - elapsed) as f32 / 400.0).min(1.0);
        let alpha = fade.clamp(0.0, 1.0);
        let plate = slot_ui::cabinet::Rect::new(16.0, OUT_H as f32 - 62.0, 268.0, 46.0);
        let surface = switch_colour(slot_ui::switch_style::surface());
        out.push(Draw::Rect {
            x: plate.x,
            y: plate.y,
            w: plate.w,
            h: plate.h,
            colour: [surface[0], surface[1], surface[2], 0.92 * alpha],
        });
        let border = switch_colour(slot_ui::switch_style::surface_border());
        for (x, y, w, h) in [
            (plate.x, plate.y, plate.w, 1.0),
            (plate.x, plate.bottom() - 1.0, plate.w, 1.0),
            (plate.x, plate.y, 1.0, plate.h),
            (plate.right() - 1.0, plate.y, 1.0, plate.h),
        ] {
            out.push(Draw::Rect {
                x,
                y,
                w,
                h,
                colour: [border[0], border[1], border[2], alpha],
            });
        }
        let accent = slot_ui::switch_style::accent();
        out.push(Draw::Rect {
            x: plate.x,
            y: plate.y + 10.0,
            w: 3.0,
            h: plate.h - 20.0,
            colour: [
                accent[0] as f32 / 255.0,
                accent[1] as f32 / 255.0,
                accent[2] as f32 / 255.0,
                alpha,
            ],
        });
        if let Some((tex, w, h)) = self.arcade_faces.plaque_title {
            out.push(Draw::Tex {
                x: plate.x + 14.0,
                y: plate.y + 8.0,
                w: w as f32,
                h: h as f32,
                tex,
                alpha,
            });
        }
        if let Some((tex, w, h)) = self.arcade_faces.plaque_meta {
            out.push(Draw::Tex {
                x: plate.x + 14.0,
                y: plate.y + 27.0,
                w: w as f32,
                h: h as f32,
                tex,
                alpha: 0.85 * alpha,
            });
        }
    }

    /// 载入条上方那行字（由 `frontend::sync_arcade_loading` 上传）。
    pub fn set_arcade_loading_face(&mut self, face: Option<(TexId, u32, u32)>) {
        self.arcade_faces.loading = face;
    }

    /// 游戏中左下小牌的两行字（由 `frontend::sync_arcade_play` 上传）。
    pub fn set_arcade_plaque_faces(
        &mut self,
        title: Option<(TexId, u32, u32)>,
        meta: Option<(TexId, u32, u32)>,
    ) {
        self.arcade_faces.plaque_title = title;
        self.arcade_faces.plaque_meta = meta;
    }

    pub fn set_arcade_faces(&mut self, faces: ArcadeFaces) {
        self.arcade_faces = faces;
    }

    fn next_shelf(&self, by: i32) -> Option<usize> {
        let selectable: Vec<bool> = self
            .shelves
            .iter()
            .map(|(rack, shelf)| !shelf.carts.is_empty() || rack.is_cabinet())
            .collect();
        // `ring_step` 的整圈那一步（`by == ±len` 在可选起点上回原地）是它自己的
        // 契约；对"换架"来说"回到自己"不算换架——只有一个可选架时（一张只玩
        // GBA 的卡）必须返回 `None`，否则 `neighbour_shelves()` 会把自己当邻居，
        // 同一张卡的贴纸被要两遍，`switch_shelf` 还会因为"移动到自己"重播机种牌。
        ring_step(self.shelves.len(), self.shelf_at, by, &selectable)
            .filter(|at| *at != self.shelf_at)
    }

    fn restock(&mut self, at: usize, carts: Vec<Cart>) {
        let _old = std::mem::replace(&mut self.shelves[at].1, Shelf::new(carts));
        self.apply_shelf_shadows();
        if self.shelf_at == at {
            if self.shelves[at].1.carts.is_empty() {
                self.shelf_at = self.next_shelf(1).unwrap_or(0);
            } else {
                self.shelves[at].1.select(0);
            }
        }
    }

    fn restock_recents(&mut self) {
        let carts = if self.state.show_recents {
            self.state
                .recents
                .iter()
                .filter_map(|r| {
                    self.carts()
                        .find(|c| c.platform == r.platform && c.stem == r.stem)
                        .cloned()
                })
                .collect()
        } else {
            Vec::new()
        };
        self.restock(RECENTS_AT, carts);
    }

    fn restock_favorites(&mut self) {
        let carts = self
            .carts()
            .filter(|c| self.state.is_favorite(c.platform, &c.stem))
            .cloned()
            .collect();
        self.restock(FAVORITES_AT, carts);
    }

    fn carousel_action(row: QuickRow) -> Option<CarouselAction> {
        match row {
            QuickRow::ShelfPrev => Some(CarouselAction::PreviousShelf),
            QuickRow::ShelfNext => Some(CarouselAction::NextShelf),
            QuickRow::ShelfFav => Some(CarouselAction::Favorite),
            QuickRow::ShelfJump => Some(CarouselAction::Favorites),
            _ => None,
        }
    }

    fn carousel_value(&self, action: CarouselAction) -> Option<QuickValue> {
        let binding = self.carousel.get(action)?;
        (binding.modifier.is_none()).then_some(QuickValue::Control(binding.button))
    }

    fn carousel_action_for(&self, physical: Btn) -> Option<CarouselAction> {
        CarouselAction::ALL.into_iter().find(|action| {
            self.carousel.get(*action).is_some_and(|binding| {
                binding.modifier.is_none() && app_device_btn(binding.button) == physical
            })
        })
    }

    fn change_carousel(&mut self, action: CarouselAction, right: bool) {
        let current = self
            .carousel
            .get(action)
            .map(|b| b.button)
            .unwrap_or(Device::L1);
        let at = Device::ALL
            .iter()
            .position(|d| *d == current)
            .unwrap_or(0);
        let to = Device::ALL[if right {
            (at + 1) % Device::ALL.len()
        } else {
            (at + Device::ALL.len() - 1) % Device::ALL.len()
        }];
        self.carousel.set(action, Binding::plain(to));
        if let Some(root) = &self.root {
            if let Err(error) = slot_store::write_carousel(root, &self.carousel) {
                eprintln!("slot: carousel keys: {error}");
            }
        }
    }

    pub fn take_shortcut_reload(&mut self) -> bool {
        std::mem::take(&mut self.shortcut_reload)
    }

    pub fn take_controls_reload(&mut self) -> bool {
        std::mem::take(&mut self.controls_reload)
    }

    fn control_row(row: QuickRow) -> Option<GameButton> {
        match row {
            QuickRow::ControlUp => Some(GameButton::Up),
            QuickRow::ControlDown => Some(GameButton::Down),
            QuickRow::ControlLeft => Some(GameButton::Left),
            QuickRow::ControlRight => Some(GameButton::Right),
            QuickRow::ControlA => Some(GameButton::A),
            QuickRow::ControlB => Some(GameButton::B),
            QuickRow::ControlSelect => Some(GameButton::Select),
            QuickRow::ControlStart => Some(GameButton::Start),
            QuickRow::ControlL => Some(GameButton::L),
            QuickRow::ControlR => Some(GameButton::R),
            QuickRow::ControlTurboA => Some(GameButton::TurboA),
            QuickRow::ControlTurboB => Some(GameButton::TurboB),
            _ => None,
        }
    }

    /// The chord drawn on a mapping row (e.g. `A+B`), when that row carries one.
    /// Plain bindings still come from the shared value table.
    pub fn control_chord_text(&self, row: QuickRow) -> Option<String> {
        let button = Self::control_row(row)?;
        let binding = match self.controls_platform {
            Some(platform) => self.controls.game_for(platform, button),
            None => self.controls.game(button),
        }?;
        binding
            .modifier
            .is_some()
            .then(|| Self::binding_label(binding))
    }

    pub fn set_quick_chord_values(&mut self, faces: Vec<Option<[(TexId, u32, u32); 2]>>) {
        self.quick_chord_values = faces;
    }

    fn control_value(&self, button: GameButton) -> Option<QuickValue> {
        let binding = match self.controls_platform {
            Some(platform) => self.controls.game_for(platform, button),
            None => self.controls.game(button),
        }?;
        binding
            .modifier
            .is_none()
            .then_some(QuickValue::Control(binding.button))
    }


    /// The reverse of shortcut_row, for the mapping popup's title.
    fn shortcut_row_of(shortcut: Shortcut) -> Option<QuickRow> {
        QuickRow::ALL
            .into_iter()
            .find(|row| Self::shortcut_row(*row) == Some(shortcut))
    }

    fn shortcut_row(row: QuickRow) -> Option<Shortcut> {
        match row {
            QuickRow::ShortcutSaveState => Some(Shortcut::SaveState),
            QuickRow::ShortcutLoadState => Some(Shortcut::LoadState),
            QuickRow::ShortcutBrightnessUp => Some(Shortcut::BrightnessUp),
            QuickRow::ShortcutBrightnessDown => Some(Shortcut::BrightnessDown),
            QuickRow::ShortcutBlueLightDown => Some(Shortcut::BlueLightDown),
            QuickRow::ShortcutBlueLightUp => Some(Shortcut::BlueLightUp),
            QuickRow::ShortcutColorCorrection => Some(Shortcut::ColorCorrection),
            QuickRow::ShortcutPaletteBack => Some(Shortcut::PaletteBack),
            QuickRow::ShortcutPaletteNext => Some(Shortcut::PaletteNext),
            QuickRow::ShortcutShaderNext => Some(Shortcut::ShaderNext),
            QuickRow::ShortcutShaderBack => Some(Shortcut::ShaderBack),
            QuickRow::ShortcutFastForward => Some(Shortcut::FastForward),
            QuickRow::ShortcutRewind => Some(Shortcut::Rewind),
            _ => None,
        }
    }

    fn shortcut_value(&self, shortcut: Shortcut) -> Option<QuickValue> {
        match self.shortcuts.get(shortcut) {
            Some(Binding {
                modifier: Some(Modifier::Select),
                button,
            }) => Some(QuickValue::Shortcut(button)),
            Some(Binding {
                modifier: Some(Modifier::Menu),
                button,
            }) => Some(QuickValue::MenuShortcut(button)),
            Some(Binding {
                modifier: None,
                button,
            }) => Some(QuickValue::PlainShortcut(button)),
            None => Some(QuickValue::Unbound),
            _ => Some(QuickValue::Off),
        }
    }

    fn change_shortcut(&mut self, shortcut: Shortcut, right: bool) {
        // The cycle is: 无 -> Select+key × N -> Menu+key × N -> plain key × N,
        // so a shortcut can be switched off from the menu and back on again.
        let n = Device::ALL.len();
        let (kind, at) = match self.shortcuts.get(shortcut) {
            Some(Binding {
                modifier: Some(Modifier::Select),
                button,
            }) => (0, Device::ALL.iter().position(|d| *d == button).unwrap_or(0)),
            Some(Binding {
                modifier: Some(Modifier::Menu),
                button,
            }) => (1, Device::ALL.iter().position(|d| *d == button).unwrap_or(0)),
            Some(Binding {
                modifier: None,
                button,
            }) => (2, Device::ALL.iter().position(|d| *d == button).unwrap_or(0)),
            None => (3, 0),
            _ => (0, 0),
        };
        let total = n * 3 + 1;
        let flat = (kind * n + at + if right { 1 } else { total - 1 }) % total;
        let binding = if flat == n * 3 {
            None
        } else {
            let next_kind = flat / n;
            let to = Device::ALL[flat % n];
            let modifier = match next_kind {
                1 => Modifier::Menu,
                2 => Modifier::Button(to),
                _ => Modifier::Select,
            };
            // Plain is represented by no modifier; Button would need a second key.
            if next_kind == 2 {
                Binding::plain(to)
            } else {
                Binding::with(modifier, to)
            }
        };
        let duplicate = Shortcut::ALL
            .into_iter()
            .any(|other| other != shortcut && self.shortcuts.get(other) == binding);
        self.shortcuts.set(shortcut, binding);
        self.shortcut_reload = true;
        if duplicate {
            self.hud.toast(Toast::Duplicate, self.now());
        }
        if let Some(root) = &self.root {
            if let Err(error) = slot_store::write_shortcuts(root, &self.shortcuts) {
                eprintln!("slot: shortcut keys: {error}");
            }
        }
    }

    /// Open the 「按一个键」 popup for one shortcut row.
    /// 按键映射：开捕获面板。面板里按一个键暂存，M 进确认，A 写入、B 放弃，
    /// 最后都回到这张映射页。
    fn begin_control_capture(&mut self, row: QuickRow, button: GameButton) {
        self.control_capture = Some(ControlCapture {
            row,
            button,
            platform: self.controls_platform,
            picked: None,
            held: Vec::new(),
        });
        self.utility = Some((CONTROL_CAPTURE, 0));
    }

    /// 捕获面板的输入：按一个键就暂存它（再按换一个），M 进确认，B 放弃。
    fn capture_control_input(&mut self, action: Action) {
        if self.control_capture.is_none() {
            return;
        }
        match action {
            Action::GbaDown(btn) => {
                let Some(device) = btn_device(btn) else {
                    return;
                };
                if let Some(capture) = &mut self.control_capture {
                    // Hold one key, tap another: that pair is a chord.  SELECT
                    // keeps its old job as the generic modifier.
                    let first = capture
                        .held
                        .iter()
                        .copied()
                        .filter(|held| *held != btn)
                        .find_map(btn_device);
                    let modifier = first.map(|first| {
                        if first == Device::Select {
                            Modifier::Select
                        } else {
                            Modifier::Button(first)
                        }
                    });
                    capture.picked = Some(Binding { modifier, button: device });
                    if !capture.held.contains(&btn) {
                        capture.held.push(btn);
                    }
                }
                self.utility = Some((CONTROL_CAPTURE, 0));
                self.hud.toast(Toast::ControlsPicked, self.now());
            }
            Action::GbaUp(btn) => {
                if let Some(capture) = &mut self.control_capture {
                    capture.held.retain(|held| *held != btn);
                }
            }
            Action::QuickMenu => {
                let some = self
                    .control_capture
                    .as_ref()
                    .is_some_and(|capture| capture.picked.is_some());
                if some {
                    self.utility = Some((CONTROL_CONFIRM, 0));
                } else {
                    self.back_to_control_page();
                }
            }
            _ => {}
        }
    }

    /// 确认面板：上下（左右也行）选「确认设置 / 取消」，A 执行选中项，B 放弃。
    /// 两种都回映射页。
    fn confirm_control_input(&mut self, action: Action) {
        let Some(capture) = self.control_capture.clone() else {
            self.back_to_control_page();
            return;
        };
        let picked = self
            .utility
            .filter(|(kind, _)| *kind == CONTROL_CONFIRM)
            .map_or(0, |(_, index)| index.min(1));
        match action {
            Action::GbaDown(Btn::Up) | Action::GbaDown(Btn::Left) => {
                self.utility = Some((CONTROL_CONFIRM, 0));
            }
            Action::GbaDown(Btn::Down) | Action::GbaDown(Btn::Right) => {
                self.utility = Some((CONTROL_CONFIRM, 1));
            }
            Action::GbaDown(Btn::A) => {
                if picked == 0 {
                    if let Some(binding) = capture.picked {
                        self.apply_control_binding(capture.platform, capture.button, binding);
                    }
                }
                self.back_to_control_page();
            }
            Action::GbaDown(Btn::B) | Action::QuickMenu => self.back_to_control_page(),
            _ => {}
        }
    }

    fn back_to_control_page(&mut self) {
        let row = self.control_capture.take().map(|capture| capture.row);
        self.utility = None;
        if let Some(row) = row {
            self.phase = Phase::QuickMenu { row };
        }
    }

    /// 真正写一个按键（或组合键）：先按平台的现有表播种，再改这一格。
    fn apply_control_binding(
        &mut self,
        platform: Option<Platform>,
        button: GameButton,
        binding: Binding,
    ) {
        let duplicate = GameButton::ALL.into_iter().any(|other| {
            other != button
                && match platform {
                    Some(platform) => self.controls.game_for(platform, other),
                    None => self.controls.game(other),
                }
                .is_some_and(|other_binding| other_binding == binding)
        });
        if let Some(platform) = platform {
            self.controls.seed_platform(platform);
        }
        self.controls.set_game_for(platform, button, Some(binding));
        self.controls_reload = true;
        if let Some(root) = &self.root {
            if let Err(error) = slot_store::write_controls(root, &self.controls) {
                eprintln!("slot: control bindings: {error}");
            }
        }
        if duplicate {
            self.hud.toast(Toast::Duplicate, self.now());
        }
    }

    fn begin_shortcut_capture(&mut self, shortcut: Shortcut, row: QuickRow) {
        self.shortcut_capture = Some(shortcut);
        self.shortcut_picked = None;
        self.shortcut_row = Some(row);
        self.utility = Some((SHORTCUT_CAPTURE, 0));
    }

    /// Input while the popup waits for a key: a press only *stages* the binding
    /// (SEL held = a chord), M moves on to the confirm panel, and nothing is
    /// written until A there - a stray START can no longer become the save-state
    /// shortcut the moment it is touched.
    fn capture_shortcut_input(&mut self, action: Action) {
        let Some(shortcut) = self.shortcut_capture else {
            return;
        };
        match action {
            Action::QuickMenu => {
                if self.shortcut_picked.is_some() {
                    self.utility = Some((SHORTCUT_CONFIRM, 0));
                } else {
                    // Nothing captured means "set to 无", which asks once more
                    // before it forgets the old chord.
                    self.utility = Some((SHORTCUT_CLEAR, 0));
                }
            }
            Action::GbaDown(btn) => {
                let Some(device) = btn_device(btn) else {
                    return;
                };
                if device == Device::Select {
                    // SELECT is the chord modifier, not a key on its own.
                    return;
                }
                self.shortcut_picked = if self.select_held {
                    Binding::with(Modifier::Select, device)
                } else {
                    Binding::plain(device)
                };
                if Shortcut::ALL
                    .into_iter()
                    .any(|other| other != shortcut && self.shortcuts.get(other) == self.shortcut_picked)
                {
                    self.hud.toast(Toast::Duplicate, self.now());
                }
                self.utility = Some((SHORTCUT_CAPTURE, 0));
            }
            _ => {}
        }
    }

    /// 快捷键确认面板：上下选「确认设置 / 取消」，A 执行，B 放弃。
    fn confirm_shortcut_input(&mut self, action: Action) {
        let Some(shortcut) = self.shortcut_capture else {
            self.back_to_shortcut_page();
            return;
        };
        let picked = self
            .utility
            .filter(|(kind, _)| *kind == SHORTCUT_CONFIRM)
            .map_or(0, |(_, index)| index.min(1));
        match action {
            Action::GbaDown(Btn::Up) | Action::GbaDown(Btn::Left) => {
                self.utility = Some((SHORTCUT_CONFIRM, 0));
            }
            Action::GbaDown(Btn::Down) | Action::GbaDown(Btn::Right) => {
                self.utility = Some((SHORTCUT_CONFIRM, 1));
            }
            Action::GbaDown(Btn::A) => {
                if picked == 0 {
                    if let Some(binding) = self.shortcut_picked {
                        let clash = Shortcut::ALL
                            .into_iter()
                            .any(|other| other != shortcut && self.shortcuts.get(other) == Some(binding));
                        if clash {
                            self.hud.toast(Toast::Duplicate, self.now());
                            return;
                        }
                        self.set_shortcut(shortcut, Some(binding));
                    }
                }
                self.back_to_shortcut_page();
            }
            Action::GbaDown(Btn::B) | Action::QuickMenu => self.back_to_shortcut_page(),
            _ => {}
        }
    }

    fn back_to_shortcut_page(&mut self) {
        let row = self.shortcut_row.take();
        self.shortcut_capture = None;
        self.shortcut_picked = None;
        self.utility = None;
        if let Some(row) = row {
            self.phase = Phase::QuickMenu { row };
        }
    }

    fn confirm_clear_shortcut(&mut self) {
        if let Some(shortcut) = self.shortcut_capture.take() {
            self.set_shortcut(shortcut, None);
        }
        self.shortcut_picked = None;
        self.shortcut_row = None;
        self.utility = None;
    }

    fn cancel_shortcut_capture(&mut self) {
        self.back_to_shortcut_page();
    }

    /// `SELECT+X` / `MENU+X` / `X`, for the capture and confirm panels.
    fn binding_label(binding: Binding) -> String {
        match binding.modifier {
            Some(Modifier::Select) => format!("SELECT+{}", binding.button.label()),
            Some(Modifier::Menu) => format!("MENU+{}", binding.button.label()),
            Some(Modifier::Button(first)) => format!("{}+{}", first.label(), binding.button.label()),
            None => binding.button.label().to_string(),
        }
    }

    fn set_shortcut(&mut self, shortcut: Shortcut, binding: Option<Binding>) {
        self.shortcuts.set(shortcut, binding);
        self.shortcut_reload = true;
        if let Some(root) = &self.root {
            if let Err(error) = slot_store::write_shortcuts(root, &self.shortcuts) {
                eprintln!("slot: shortcut keys: {error}");
            }
        }
    }

    /// 「恢复默认按键」: the machine page drops its override and follows the
    /// fallback map again; the fallback page restores the factory bindings while
    /// keeping every machine's own map.
    fn reset_controls(&mut self) {
        match self.controls_platform {
            Some(platform) => self.controls.clear_platform(platform),
            None => {
                let factory = slot_store::Controls::default();
                for button in slot_store::GameButton::CONFIGURED {
                    self.controls.set_game(button, factory.game(button));
                }
            }
        }
        self.controls_reload = true;
        if let Some(root) = &self.root {
            if let Err(error) = slot_store::write_controls(root, &self.controls) {
                eprintln!("slot: control bindings: {error}");
            }
        }
        self.hud.toast(Toast::ControlsReset, self.now());
    }

    /// 「重置快捷键」: every shortcut back to the factory chord.
    fn reset_shortcuts(&mut self) {
        self.shortcuts = slot_store::ShortcutKeys::default();
        self.shortcut_reload = true;
        if let Some(root) = &self.root {
            if let Err(error) = slot_store::write_shortcuts(root, &self.shortcuts) {
                eprintln!("slot: shortcut keys: {error}");
            }
        }
        self.hud.toast(Toast::ShortcutsReset, self.now());
    }

    fn toggle_favorite(&mut self) {        let Some((platform, stem)) = self
            .shelf()
            .carts
            .get(self.shelf().index)
            .map(|c| (c.platform, c.stem.clone()))
        else {
            return;
        };
        let on = self.state.toggle_favorite(platform, &stem);
        self.restock_favorites();
        self.persist();
        let said = if on {
            Toast::FavoriteOn
        } else {
            Toast::FavoriteOff
        };
        self.hud.toast(said, self.now());
    }

    fn remember_played(&mut self, platform: Platform, stem: &str) {
        self.state.played(platform, stem);
        self.restock_recents();
        self.persist();
    }

    fn seat_of(&self, stem: &str, platform: Option<Platform>) -> Option<(usize, usize)> {
        self.shelves
            .iter()
            .enumerate()
            .filter(|(_, (rack, _))| platform.is_none_or(|want| rack.platform() == Some(want)))
            .find_map(|(at, (_, shelf))| {
                shelf
                    .carts
                    .iter()
                    .position(|c| c.stem == stem)
                    .map(|i| (at, i))
            })
    }

    pub fn confirm_clock(&mut self) {
        let Phase::SetClock {
            picker,
            seed,
            from_menu,
        } = &self.phase
        else {
            return;
        };
        let (moved, offset, from_menu) = (picker.secs() - *seed, picker.offset_min(), *from_menu);
        let utc = self.utc_secs() + moved;
        if let Some(power) = &mut self.power {
            power.set_clock(utc);
        }
        self.state.utc_offset_min = offset as i16;
        self.state.clock_set = true;
        // The first-boot screen is just a clock sanity check; only the
        // settings-page picker proves the player chose a timezone.
        if from_menu {
            self.timezone_explicit = true;
            if let Some(root) = self.root.as_deref() {
                let mut settings = linkcfg::read_clock_settings(root);
                settings.timezone_explicit = true;
                let _ = linkcfg::write_clock_settings(root, &settings);
            }
        }
        self.persist();
        if from_menu {
            self.phase = Phase::QuickMenu {
                row: QuickRow::DateTime,
            };
        } else {
            self.start();
        }
    }

    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    pub fn wall_secs(&self) -> i64 {
        self.utc_secs() + i64::from(self.state.utc_offset_min) * 60
    }

    pub fn utc_offset_min(&self) -> i16 {
        self.state.utc_offset_min
    }

    /// What the host shares when a link connects: the UTC clock and the offset
    /// its owner chose, so both screens show the same local time.
    pub fn clock_sync_payload(&self) -> (i64, i16) {
        (self.utc_secs(), self.state.utc_offset_min)
    }

    /// Take the host's clock after a link connects.
    pub fn apply_clock_sync(&mut self, utc: i64, offset_min: i16) {
        if let Some(power) = &mut self.power {
            power.set_clock(utc);
        }
        self.state.utc_offset_min = offset_min;
        self.state.clock_set = true;
        self.persist();
        self.hud.toast(Toast::ClockSynced, self.now());
    }

    fn utc_secs(&self) -> i64 {
        self.power.as_ref().map_or_else(system_secs, |p| p.now())
    }

    pub fn picker(&self) -> Option<&ClockPicker> {
        match &self.phase {
            Phase::SetClock { picker, .. } => Some(picker),
            _ => None,
        }
    }

    pub fn quick_menu(&self) -> Option<QuickRow> {
        match self.phase {
            Phase::QuickMenu { row } => Some(row),
            _ => None,
        }
    }

    /// The 机种 chip on the mapping page: which platform's map is on screen.
    fn quick_platform_chip(&self) -> Option<(TexId, u32, u32)> {
        let Phase::QuickMenu { row } = self.phase else {
            return None;
        };
        if !QuickRow::CONTROLS.contains(&row) {
            return None;
        }
        let index = match self.controls_platform {
            None => 0,
            Some(platform) => 1 + Platform::ALL.iter().position(|p| *p == platform)?,
        };
        self.quick_platform_faces.get(index).copied()
    }

    pub fn quick_value(&self, row: QuickRow) -> Option<QuickValue> {
        // 按键映射 → 机种: the row itself carries no value; the marker is the
        // "customised" badge the mapping page shows.
        match row {
            // 按键映射 → 机种: says whether that machine carries its own map
            // (自定义) or still follows the fallback (默认).  The fallback row
            // itself has no state of its own.
            QuickRow::ControlPlatformGba
            | QuickRow::ControlPlatformGb
            | QuickRow::ControlPlatformGbc
            | QuickRow::ControlPlatformFc
            | QuickRow::ControlPlatformSfc
            | QuickRow::ControlPlatformMd
            | QuickRow::ControlPlatformArcade
            | QuickRow::ControlPlatformNeogeo => {
                let platform = Self::control_platform_of(row)??;
                Some(if self.controls.platform_custom(platform) {
                    QuickValue::Tuned
                } else {
                    QuickValue::Follow
                })
            }
            // 竖屏方向 shows the turn the picture is actually taking: a flipped
            // TATE board (core rotation 3) inverts the manual switch, so reading
            // the raw setting here would label the screen wrong.
            QuickRow::TateFlip => {
                let flipped = if self.tate() {
                    self.tate_flip()
                } else {
                    self.state.tate_flip
                };
                Some(if flipped {
                    QuickValue::TateFlipped
                } else {
                    QuickValue::TateCw
                })
            }
            QuickRow::ControlPlatformDefault => None,
            // 恢复默认按键: the row acts on A, it has no value column.
            QuickRow::ControlReset => None,
            QuickRow::FastForward => QuickValue::speed(self.state.ff_speed),
            QuickRow::FastForwardSound => Some(QuickValue::flag(self.state.ff_sound)),
            QuickRow::ColourCorrection => Some(QuickValue::flag(self.state.colour_correction)),
            QuickRow::GbPalettes => Some(if self.state.gb_palettes {
                QuickValue::Palette(self.state.gb_palette)
            } else {
                QuickValue::Off
            }),
            QuickRow::ShelfPrev => self.carousel_value(CarouselAction::PreviousShelf),
            QuickRow::ShelfNext => self.carousel_value(CarouselAction::NextShelf),
            QuickRow::ShelfFav => self.carousel_value(CarouselAction::Favorite),
            QuickRow::ShelfJump => self.carousel_value(CarouselAction::Favorites),
            QuickRow::ShortcutSaveState => self.shortcut_value(Shortcut::SaveState),
            QuickRow::ShortcutLoadState => self.shortcut_value(Shortcut::LoadState),
            QuickRow::ShortcutBrightnessUp => self.shortcut_value(Shortcut::BrightnessUp),
            QuickRow::ShortcutBrightnessDown => self.shortcut_value(Shortcut::BrightnessDown),
            QuickRow::ShortcutBlueLightDown => self.shortcut_value(Shortcut::BlueLightDown),
            QuickRow::ShortcutBlueLightUp => self.shortcut_value(Shortcut::BlueLightUp),
            QuickRow::ShortcutColorCorrection => self.shortcut_value(Shortcut::ColorCorrection),
            QuickRow::ShortcutPaletteBack => self.shortcut_value(Shortcut::PaletteBack),
            QuickRow::ShortcutPaletteNext => self.shortcut_value(Shortcut::PaletteNext),
            QuickRow::ShortcutShaderNext => self.shortcut_value(Shortcut::ShaderNext),
            QuickRow::ShortcutShaderBack => self.shortcut_value(Shortcut::ShaderBack),
            QuickRow::ShortcutFastForward => self.shortcut_value(Shortcut::FastForward),
            QuickRow::ShortcutRewind => self.shortcut_value(Shortcut::Rewind),
            QuickRow::ControlUp => self.control_value(GameButton::Up),
            QuickRow::ControlDown => self.control_value(GameButton::Down),
            QuickRow::ControlLeft => self.control_value(GameButton::Left),
            QuickRow::ControlRight => self.control_value(GameButton::Right),
            QuickRow::ControlA => self.control_value(GameButton::A),
            QuickRow::ControlB => self.control_value(GameButton::B),
            QuickRow::ControlSelect => self.control_value(GameButton::Select),
            QuickRow::ControlStart => self.control_value(GameButton::Start),
            QuickRow::ControlL => self.control_value(GameButton::L),
            QuickRow::ControlR => self.control_value(GameButton::R),
            QuickRow::ControlTurboA => self.control_value(GameButton::TurboA),
            QuickRow::ControlTurboB => self.control_value(GameButton::TurboB),
            QuickRow::ControlPreset => Some(match self.state.button_layout {
                slot_store::ButtonLayout::Off => QuickValue::Off,
                slot_store::ButtonLayout::SwapShoulders => QuickValue::SwapShoulders,
                slot_store::ButtonLayout::XyShoulders => QuickValue::XyShoulders,
                slot_store::ButtonLayout::Both => QuickValue::Both,
            }),
            QuickRow::GbaShader => Some(shader_value(self.state.shader_gba)),
            QuickRow::GbShader => Some(shader_value(self.state.shader_gb)),
            QuickRow::Rumble => Some(QuickValue::flag(self.state.rumble)),
            QuickRow::SaveSettings => None,
            QuickRow::DefaultLoad | QuickRow::DefaultSave => row
                .resume_default()
                .map(|kind| QuickValue::flag(self.state.resume_default(kind))),
            QuickRow::LoadGba
            | QuickRow::SaveGba
            | QuickRow::LoadGb
            | QuickRow::SaveGb
            | QuickRow::LoadGbc
            | QuickRow::SaveGbc => row.resume().map(|(platform, kind)| {
                match self.state.resume_override(platform, kind) {
                    Some(on) => QuickValue::flag(on),
                    None => QuickValue::Follow,
                }
            }),
            QuickRow::Brightness => Some(QuickValue::level(self.state.brightness)),
            QuickRow::BlueLight => Some(QuickValue::level(self.state.blue_light)),
            QuickRow::Recents => Some(QuickValue::flag(self.state.show_recents)),
            QuickRow::Theme => None,
            // Technical compatibility slots: the first is Paper (device
            // default), the last is Warm.  ThemeWeb stays for QuickRow index
            // stability but is no longer shown.
            QuickRow::ThemeDefault => Some(self.theme_value(ThemePreset::Warm)),
            QuickRow::ThemeWeb => Some(self.theme_value(ThemePreset::Warm)),
            QuickRow::ThemeWarm => Some(self.theme_value(ThemePreset::Warm)),
            QuickRow::RomTitle => Some(QuickValue::flag(self.state.show_rom_title)),
            QuickRow::FallbackCover => Some(QuickValue::flag(self.state.fallback_cover)),
            QuickRow::LidTimeout => Some(match self.state.lid_minutes { 10=>QuickValue::Minutes10,30=>QuickValue::Minutes30,0=>QuickValue::Never,_=>QuickValue::Minutes3 }),
            QuickRow::Language => Some(match self.language {
                Language::ZhCn => QuickValue::LanguageZh,
                Language::EnUs => QuickValue::LanguageEn,
            }),
            QuickRow::ButtonLayout => None,
            QuickRow::Turbo => Some(QuickValue::flag(self.turbo())),
            QuickRow::Rewind => Some(QuickValue::flag(self.state.rewind)),
            QuickRow::SyncContent => Some(sync_mode_value(self.sync_mode)),
            QuickRow::CartTransfer => None,
            QuickRow::HotspotBand => None,
            QuickRow::FcMask => Some(QuickValue::flag(self.fc_mask_index > 0)),
            QuickRow::GbMask => Some(QuickValue::flag(self.gb_mask_index > 0)),
            QuickRow::GbcMask => Some(QuickValue::flag(self.gbc_mask_index > 0)),
            QuickRow::SfcMask => Some(QuickValue::flag(self.sfc_mask_index > 0)),
            QuickRow::SplitLink => None,
            QuickRow::ShortcutReset => None,
            QuickRow::Shortcuts | QuickRow::DateTime | QuickRow::Mods | QuickRow::ButtonSettings
            | QuickRow::SystemSettings | QuickRow::About | QuickRow::SystemUpgrade | QuickRow::Screen
            | QuickRow::Game | QuickRow::Network | QuickRow::ShelfKeys | QuickRow::ShortcutMap
            | QuickRow::Wifi | QuickRow::Web | QuickRow::SyncStorage | QuickRow::Shelf
            | QuickRow::ShelfLook | QuickRow::DisplayPanel | QuickRow::DisplayEffects
            | QuickRow::Masks => None,
        }
    }

    pub fn set_quick_platform_faces(&mut self, faces: Vec<(TexId, u32, u32)>) {
        self.quick_platform_faces = faces;
    }

    pub fn set_quick_menu_faces(&mut self, faces: QuickMenuFaces) {
        self.quick_menu_faces = Some(faces);
    }

    pub fn set_quick_special_values(
        &mut self,
        mods: [(TexId, u32, u32); 2],
        version: [(TexId, u32, u32); 2],
    ) {
        self.quick_mods_faces = Some(mods);
        self.quick_version_faces = Some(version);
    }

    pub fn quick_mods_count(&self) -> usize {
        self.root
            .as_deref()
            .and_then(|root| slot_mods::list(root).ok())
            .map_or(0, |rows| rows.len())
    }

    /// The language the UI should be drawn in.
    ///
    /// `Frontend` compares this against the language its baked faces were built
    /// for; a mismatch is what triggers the texture rebuild.
    pub fn language(&self) -> Language {
        self.language
    }

    /// 系统 → 语言, left/right.
    ///
    /// The in-memory choice is applied first and unconditionally.  A card that
    /// refuses the write must still let someone who switched by accident get
    /// back to a menu they can read — the notice explains that the choice lasts
    /// only until the next boot.
    fn cycle_language(&mut self, right: bool) {
        let next = self.language.next(right);
        if next == self.language {
            return;
        }
        self.language = next;
        let title = slot_i18n::t(next, "device.app.language.title");
        let Some(root) = self.root.clone() else {
            return;
        };
        match slot_store::write_language(&root, next) {
            Ok(()) => {
                let detail = slot_i18n::t_args(
                    next,
                    "device.app.language.switched",
                    &[("name", next.menu_label())],
                );
                self.say_notice(title, detail);
            }
            Err(error) => {
                eprintln!("slot: language: {error}");
                let detail = slot_i18n::t(next, "device.app.language.not_written");
                self.say_notice(title, detail);
            }
        }
    }

    /// Picks up a language written by the Web page.
    ///
    /// At most one small read a second, compared by content.  Comparing the
    /// file's mtime looked cheaper but is wrong on the cards this ships on:
    /// exFAT and FAT32 stamp whole seconds (FAT32 two of them), so a Web write
    /// that lands inside the same stamp as the previous read is invisible and
    /// the menu stays in the old language until something else touches the file.
    /// Four bytes a second is not worth that bug.
    ///
    /// A missing or unreadable file leaves the current language alone rather
    /// than snapping back to Chinese mid-session.
    fn poll_language_file(&mut self) {
        if self.now().saturating_sub(self.language_checked_at) < LANGUAGE_POLL_MS {
            return;
        }
        self.language_checked_at = self.now();
        let Some(root) = self.root.as_deref() else {
            return;
        };
        let Some(code) = slot_store::read_language_code(root) else {
            return;
        };
        if code != self.language {
            self.language = code;
        }
    }

    pub fn set_quick_clock_faces(&mut self, dim: (TexId, u32, u32), lit: (TexId, u32, u32)) {
        self.quick_clock_faces = Some([dim, lit]);
    }

    pub fn set_about_face(&mut self, face: TexId) {
        self.about_face = Some(face);
    }

    pub fn set_clock_faces(&mut self, line: TexId, hint: TexId) {
        self.clock_faces = Some((line, hint));
    }

    pub fn set_cart_shadow(&mut self, face: TexId) {
        self.cart_shadow_face = Some(face);
        self.apply_shelf_shadows();
    }

    pub fn set_gb_cart_shadows(&mut self, notched: TexId, rounded: TexId) {
        self.gb_shadow_face = Some(notched);
        self.gbc_shadow_face = Some(rounded);
        self.apply_shelf_shadows();
    }

    /// Re-apply the boot backing plates to every shelf.  `restock` and
    /// `reload_shelves` replace shelves wholesale, and a fresh `Shelf` starts
    /// with no shadow: without this the side cartridges lose their backing
    /// plate after a favourite, a play, a Web refresh or a delete.
    fn apply_shelf_shadows(&mut self) {
        let (cart, notched, rounded) = (
            self.cart_shadow_face,
            self.gb_shadow_face,
            self.gbc_shadow_face,
        );
        let apply = |shelf: &mut Shelf| {
            if let Some(face) = cart {
                shelf.set_shadow(face);
            }
            if let Some(face) = notched {
                shelf.set_gb_shadow(GbShell::Notched, face);
            }
            if let Some(face) = rounded {
                shelf.set_gb_shadow(GbShell::Rounded, face);
            }
        };
        for (_, shelf) in &mut self.shelves {
            apply(shelf);
        }
        if let Some(view) = &mut self.folder_view {
            apply(&mut view.shelf);
        }
    }

    pub fn set_wallpaper(&mut self, face: TexId) {
        self.wallpaper = Some(face);
    }

    /// The frontend owns the active mask texture; the app only decides when
    /// to draw it. Only one machine can be running, so one face is enough.
    pub fn set_mask_face(&mut self, face: Option<TexId>) {
        self.fc_mask_face = face;
    }

    pub fn mask_face(&self) -> Option<TexId> {
        self.fc_mask_face
    }

    /// Legacy FC-only name used by the FC mask tests.
    pub fn fc_mask_wanted(&self) -> bool {
        self.platform == Platform::Fc && self.mask_wanted()
    }

    /// The overlay is only drawn when the running machine has a mask and the
    /// player has selected one.
    pub fn mask_wanted(&self) -> bool {
        let Some((files, index)) = self.mask_entries(self.platform) else {
            return false;
        };
        index > 0 && !files.is_empty()
    }

    /// The mask file the running machine uses, if any.
    pub fn current_mask(&self) -> Option<&str> {
        let (files, index) = self.mask_entries(self.platform)?;
        files.get(index.checked_sub(1)?).map(String::as_str)
    }

    /// What the menu row for one machine prints: 无 or the chosen file name.
    pub fn mask_label_for(&self, platform: Platform) -> String {
        let lang = self.language;
        self.mask_entries(platform)
            .and_then(|(files, index)| files.get(index.checked_sub(1)?))
            .cloned()
            .unwrap_or_else(|| slot_i18n::t(lang, "device.app.common.none").to_string())
    }

    pub fn fc_mask_label(&self) -> String {
        self.mask_label_for(Platform::Fc)
    }

    pub fn set_fc_mask_value(&mut self, value: Option<(TexId, u32, u32)>) {
        self.fc_mask_value = value;
    }

    pub fn set_gb_mask_value(&mut self, value: Option<(TexId, u32, u32)>) {
        self.gb_mask_value = value;
    }

    pub fn set_gbc_mask_value(&mut self, value: Option<(TexId, u32, u32)>) {
        self.gbc_mask_value = value;
    }

    pub fn set_sfc_mask_value(&mut self, value: Option<(TexId, u32, u32)>) {
        self.sfc_mask_value = value;
    }

    pub fn fc_mask_value(&self) -> Option<(TexId, u32, u32)> {
        self.fc_mask_value
    }

    pub fn gb_mask_value(&self) -> Option<(TexId, u32, u32)> {
        self.gb_mask_value
    }

    pub fn gbc_mask_value(&self) -> Option<(TexId, u32, u32)> {
        self.gbc_mask_value
    }

    pub fn sfc_mask_value(&self) -> Option<(TexId, u32, u32)> {
        self.sfc_mask_value
    }

    /// Directory below `Overlay/` for a mask-capable machine.
    pub fn mask_dir(platform: Platform) -> Option<&'static str> {
        match platform {
            Platform::Fc => Some("FC"),
            Platform::Gb => Some("GB"),
            Platform::Gbc => Some("GBC"),
            Platform::Sfc => Some("SFC"),
            Platform::Md => None,
            Platform::Gba => None,
            // TODO(phase 5): 街机 / NeoGeo 的"叠加层"是柜子的 CRT 玻璃框，
            // 与这里的 Overlay 遮罩不是一回事；先声明为 none。
            Platform::Arcade | Platform::Neogeo => None,
        }
    }

    pub fn mask_dir_name(&self) -> Option<&'static str> {
        Self::mask_dir(self.platform)
    }

    fn mask_entries(&self, platform: Platform) -> Option<(&[String], usize)> {
        match platform {
            Platform::Fc => Some((&self.fc_masks, self.fc_mask_index)),
            Platform::Gb => Some((&self.gb_masks, self.gb_mask_index)),
            Platform::Gbc => Some((&self.gbc_masks, self.gbc_mask_index)),
            Platform::Sfc => Some((&self.sfc_masks, self.sfc_mask_index)),
            Platform::Md => None,
            Platform::Gba => None,
            Platform::Arcade | Platform::Neogeo => None,
        }
    }

    /// Re-read Overlay/{FC,GB,GBC,SFC}/*.png and resolve each saved selection.
    pub fn refresh_masks(&mut self) {
        let root = self.root.clone();
        let scan = |dir: &str| {
            root.as_deref()
                .map(|root| scan_masks(root, dir))
                .unwrap_or_default()
        };
        self.fc_masks = scan("FC");
        self.gb_masks = scan("GB");
        self.gbc_masks = scan("GBC");
        self.sfc_masks = scan("SFC");
        self.fc_mask_index = resolve_mask_index(&self.fc_masks, self.state.fc_mask.as_deref());
        self.gb_mask_index = resolve_mask_index(&self.gb_masks, self.state.gb_mask.as_deref());
        self.gbc_mask_index = resolve_mask_index(&self.gbc_masks, self.state.gbc_mask.as_deref());
        self.sfc_mask_index = resolve_mask_index(&self.sfc_masks, self.state.sfc_mask.as_deref());
    }

    /// Compatibility wrapper for the FC mask tests.
    pub fn refresh_fc_masks(&mut self) {
        self.refresh_masks();
    }

    fn cycle_mask(&mut self, platform: Platform, right: bool) {
        let Some((files, index)) = self.mask_entries(platform) else {
            return;
        };
        let count = files.len();
        let next = if right {
            (index + 1) % (count + 1)
        } else {
            (index + count) % (count + 1)
        };
        let name = next.checked_sub(1).and_then(|at| files.get(at)).cloned();
        match platform {
            Platform::Fc => {
                self.fc_mask_index = next;
                self.state.fc_mask = name;
            }
            Platform::Gb => {
                self.gb_mask_index = next;
                self.state.gb_mask = name;
            }
            Platform::Gbc => {
                self.gbc_mask_index = next;
                self.state.gbc_mask = name;
            }
            Platform::Sfc => {
                self.sfc_mask_index = next;
                self.state.sfc_mask = name;
            }
            Platform::Md | Platform::Gba | Platform::Arcade | Platform::Neogeo => {}
        }
    }

    pub fn set_shelf_backdrop(&mut self, face: TexId) {
        self.shelf_backdrop = Some(face);
    }

    pub fn set_collection_backdrop(&mut self, kind: slot_ui::CollectionKind, face: Option<TexId>) {
        self.collection_backdrops[kind.index()] = face;
    }

    pub fn set_collection_overlay(&mut self, kind: slot_ui::CollectionKind, face: TexId) {
        self.collection_overlays[kind.index()] = Some(face);
    }

    /// The rack's nameplate, shown inside the cartridge slot behind the cart.
    pub fn set_collection_slot_back(
        &mut self,
        kind: slot_ui::CollectionKind,
        face: Option<(TexId, u32, u32)>,
    ) {
        self.collection_slot_back[kind.index()] = face;
    }

    fn collection_slot_back(
        &self,
        kind: slot_ui::CollectionKind,
    ) -> Option<(TexId, u32, u32)> {
        self.collection_slot_back[kind.index()]
    }

    fn collection_backdrop(&self, kind: slot_ui::CollectionKind) -> Option<TexId> {
        self.collection_backdrops[kind.index()].or(self.wallpaper)
    }

    fn collection_overlay(&self, kind: slot_ui::CollectionKind) -> Option<TexId> {
        self.collection_overlays[kind.index()]
    }

    pub fn set_bolt_face(&mut self, bolt: TexId) {
        self.bolt = Some(bolt);
    }

    pub fn set_wifi_face(&mut self, face: TexId, w: u32, h: u32) {
        self.wifi_face = Some((face, w, h));
    }

    pub fn set_shelf_legend_faces(&mut self, left: Vec<(TexId, u32)>, right: Vec<(TexId, u32)>) {
        self.shelf_legend = (left, right);
    }

    /// 停在柜子上时的底栏：A 进入 / ←→ 选柜。
    pub fn set_cabinet_legend_faces(&mut self, left: Vec<(TexId, u32)>, right: Vec<(TexId, u32)>) {
        self.cabinet_legend = (left, right);
    }

    /// 货架上柜子 marquee 的机种名纹理：`[Arcade, NeoGeo]`。
    pub fn set_cabinet_marquee(&mut self, faces: [Option<(TexId, u32, u32)>; 2]) {
        self.cabinet_marquee = faces;
    }

    /// 主界面底栏：B 返回 / ←→ 选板 / A 插板 / Y 收藏 / X 筛选 / START 服务。
    pub fn set_arcade_legend_faces(&mut self, left: Vec<(TexId, u32)>, right: Vec<(TexId, u32)>) {
        self.arcade_legend = (left, right);
    }

    /// 简介框的底栏：`↑/↓ 逐行` + `B 退出`（进简介时只显示这两项）。
    pub fn set_arcade_intro_legend_faces(
        &mut self,
        left: Vec<(TexId, u32)>,
        right: Vec<(TexId, u32)>,
    ) {
        self.arcade_intro_legend = (left, right);
    }

    /// attract 阶段的底栏（B 返回 / SELECT 投币 / START 开始）。
    pub fn set_arcade_attract_legend_faces(
        &mut self,
        left: Vec<(TexId, u32)>,
        right: Vec<(TexId, u32)>,
    ) {
        self.arcade_attract_legend = (left, right);
    }

    pub fn set_transfer_legend_faces(
        &mut self,
        left: Vec<(TexId, u32)>,
        right: Vec<(TexId, u32)>,
    ) {
        self.transfer_legend = (left, right);
    }

    pub fn set_favorite_star(&mut self, face: TexId, w: u32, h: u32) {
        self.favorite_star = Some((face, w, h));
    }

    pub fn set_shelf_platform_face(&mut self, face: TexId, w: u32) {
        self.shelf_platform = slot_ui::Printed::new(face, w);
    }

    pub fn set_shelf_platform_face_sized(&mut self, face: TexId, w: u32, h: u32) {
        self.shelf_platform = slot_ui::Printed::sized(face, w, h);
    }

    pub fn clear_shelf_platform(&mut self) {
        self.shelf_platform = slot_ui::Printed::default();
    }

    pub fn slot_text(&self) -> Option<String> {
        match self.slot_letter {
            Some(letter) => Some(letter.to_string()),
            None => self.shelf_platform_name().map(str::to_string),
        }
    }

    /// Legacy warm shelf header: active platform, `游戏库` and the item count.
    pub fn shelf_header_text(&self) -> Option<(String, String, String)> {
        let (platform, _) = self.shelf_plate_text()?;
        let count = self.carts().count();
        Some((
            platform,
            slot_i18n::t(self.language, "device.app.shelf.game_library").to_string(),
            slot_i18n::t_args(
                self.language,
                "device.app.shelf.count",
                &[("count", &count.to_string())],
            )
            .to_string(),
        ))
    }

    /// Plate under the shelf slot: short code plus the full machine name.
    pub fn shelf_plate_text(&self) -> Option<(String, String)> {
        let code = self.slot_text()?;
        let name = match code.as_str() {
            "GBA" => "GAME BOY ADVANCE",
            "GB" => "GAME BOY",
            "GBC" => "GAME BOY COLOR",
            "FC" => "FAMICOM",
            "SFC" => "SUPER FAMICOM",
            "MD" => "MEGA DRIVE",
            _ => "LINKSLOT LIBRARY",
        };
        Some((code, name.to_string()))
    }

    pub fn shelf_platform_name(&self) -> Option<&'static str> {
        Some(self.shelves[self.shelf_at].0.name(self.language))
    }

    pub fn shelf_game_title_text(&self) -> Option<String> {
        if !self.navigation_visible() || !self.state.show_rom_title {
            return None;
        }
        self.shelf()
            .carts
            .get(self.shelf().index)
            .map(slot_ui::label_text)
    }

    /// Taller cartridges (GB/GBC/SFC/MD/FC) leave less than a full 58px title
    /// band above the cart, so they use the compact one-line title instead of
    /// painting the title over the cartridge shell.
    pub fn shelf_title_compact(&self) -> bool {
        self.shelf()
            .carts
            .get(self.shelf().index)
            .is_some_and(|cart| !matches!(cart.platform, Platform::Gba))
    }

    pub fn shelf_meta_text(&self) -> String {
        if self.shelf_game_title_text().is_none() {
            return String::new();
        }
        let Some(cart) = self.shelf().carts.get(self.shelf().index) else {
            return String::new();
        };
        let platform = match cart.platform {
            Platform::Gba => slot_i18n::t(self.language, "device.app.platform.gba"),
            Platform::Gb => slot_i18n::t(self.language, "device.app.platform.gb"),
            Platform::Gbc => slot_i18n::t(self.language, "device.app.platform.gbc"),
            Platform::Fc => slot_i18n::t(self.language, "device.app.platform.fc"),
            Platform::Sfc => slot_i18n::t(self.language, "device.app.platform.sfc"),
            Platform::Md => slot_i18n::t(self.language, "device.app.platform.md"),
            // 街机与 NeoGeo 复用平台包里的显示名，避免再造一套 `platform.*` 键。
            Platform::Arcade => slot_i18n::t(self.language, "device.app.arcade.title"),
            Platform::Neogeo => slot_i18n::t(self.language, "device.app.arcade.neogeo"),
        };
        if self.shelf_playtime_compact.is_empty() {
            platform.to_string()
        } else {
            format!("{} · {}", platform, self.shelf_playtime_compact)
        }
    }

    /// Colour of the shelf's platform / collection name.  A one-letter jump
    /// keeps the neutral ink so only real collection identities are coloured.
    pub fn shelf_collection_ink(&self) -> [u8; 3] {
        if self.slot_letter.is_some() {
            slot_ui::switch_style::ink()
        } else {
            self.shelves[self.shelf_at].0.ink()
        }
    }

    pub fn set_battery_percent_face(&mut self, face: TexId, w: u32) {
        self.battery_percent = slot_ui::Printed::new(face, w);
    }

    pub fn set_shelf_clock_face(&mut self, face: TexId, w: u32) {
        self.shelf_clock = slot_ui::Printed::new(face, w);
    }

    pub fn shelf_playtime_text(&self) -> &str {
        &self.shelf_playtime_text
    }

    pub fn set_shelf_playtime_face(&mut self, face: TexId, w: u32, h: u32) {
        self.shelf_playtime_face = Some((face, w, h));
    }

    pub fn clear_shelf_playtime_face(&mut self) {
        self.shelf_playtime_face = None;
    }

    pub fn phase(&self) -> &Phase {
        &self.phase
    }

    /// 这次游戏是不是从街机主界面启动的（退出要回主界面而不是书架）。
    ///
    /// 生产侧直接读字段就够；这个访问器是给验收用例与 Phase 6 的服务门用的。
    #[allow(dead_code)]
    pub(crate) fn arcade_return(&self) -> Option<Platform> {
        self.arcade_return.as_ref().map(|screen| screen.platform)
    }

    /// 这一帧要不要给核心按一下"投币"（SELECT）：机台面板上投过的币正在补给游戏。
    ///
    /// `session::sync_pad` 每帧读它并进 pad；别的地方不要用。
    pub(crate) fn arcade_coin_down(&self) -> bool {
        self.arcade_coin_down
    }

    /// 还有几枚面板上投的币没交给核心（给测试与诊断看）。
    #[allow(dead_code)]
    pub(crate) fn arcade_coins_pending(&self) -> u8 {
        self.arcade_coins
    }

    /// 书架光标停在哪个架子上。
    #[allow(dead_code)]
    pub(crate) fn shelf_at(&self) -> usize {
        self.shelf_at
    }

    /// quick menu 现在可不可用。街机开始游戏后 `phase` 就是 `Playing`，走的是
    /// 同一套菜单（存档 / 读档 / 重启 / 退出）。
    #[allow(dead_code)]
    pub(crate) fn quick_menu_available(&self) -> bool {
        matches!(self.phase, Phase::Playing { .. })
    }

    pub fn carts(&self) -> impl Iterator<Item = &Cart> {
        self.shelves
            .iter()
            .filter(|(rack, _)| rack.platform().is_some())
            .flat_map(|(_, shelf)| shelf.carts.iter())
    }

    pub fn seated_cart(&self) -> Option<&Cart> {
        let stem = match &self.phase {
            Phase::Inserting { cart, .. }
            | Phase::Playing { cart }
            | Phase::Ejecting { cart, .. }
            | Phase::Polaroids { cart } => cart,
            Phase::Doze { cart: Some(cart) } => cart,
            _ => return None,
        };
        self.shelf()
            .carts
            .iter()
            .find(|c| c.stem == *stem)
            .or_else(|| self.carts().find(|c| c.stem == *stem))
            // 街机 / NeoGeo 的板不在任何卡带架里，只在 `library`；`session`
            // 靠 `seated_cart()` 找 ROM，缺了这条就永远开不了核心。
            .or_else(|| self.library.iter().find(|c| c.stem == *stem))
    }

    pub fn single_cart(&self) -> bool {
        self.carts().count() == 1
    }

    pub fn set_faces(&mut self, faces: Vec<TexId>) {
        let mut faces = faces.into_iter();
        for (_, shelf) in &mut self.shelves {
            let n = shelf.carts.len();
            shelf.set_faces(faces.by_ref().take(n).collect());
        }
        if let Some(view) = &mut self.folder_view {
            let n = view.shelf.carts.len();
            view.shelf.set_faces(faces.take(n).collect());
        }
    }

    fn face_tex(&self, shelf: usize, index: usize) -> Option<TexId> {
        if shelf == FOLDER_VIEW_SHELF {
            return self.folder_view.as_ref()?.shelf.face(index);
        }
        self.shelves.get(shelf)?.1.face(index)
    }

    pub fn face_wants(&self) -> Vec<FaceWant> {
        let here = self.shelf();
        let screen = here.on_screen();
        let shelf_key = if self.folder_mode {
            FOLDER_VIEW_SHELF
        } else {
            self.shelf_at
        };
        let mut wants: Vec<(usize, usize)> = screen.iter().map(|i| (shelf_key, *i)).collect();
        for at in self.neighbour_shelves() {
            wants.extend(self.shelves[at].1.on_screen().into_iter().map(|i| (at, i)));
        }
        wants.extend(
            here.around(FACE_AHEAD)
                .into_iter()
                .filter(|i| !screen.contains(i))
                .map(|i| (shelf_key, i)),
        );
        wants
            .into_iter()
            .filter(|(at, i)| self.face_tex(*at, *i).is_none())
            .map(|(shelf, index)| FaceWant {
                shelf,
                index,
                on_screen: shelf == shelf_key && screen.contains(&index),
            })
            .collect()
    }

    pub(crate) fn face_generation(&self) -> u64 {
        self.face_generation
    }

    pub(crate) fn take_invalidated_faces(&mut self) -> Vec<TexId> {
        std::mem::take(&mut self.invalidated_faces)
    }

    fn invalidate_cart_faces(&mut self) {
        self.face_generation = self.face_generation.wrapping_add(1);
        let mut faces = Vec::new();
        for (_, shelf) in &mut self.shelves {
            faces.extend(shelf.take_faces());
        }
        if let Some(view) = &mut self.folder_view {
            faces.extend(view.shelf.take_faces());
        }
        self.invalidated_faces.extend(faces);
        // Keep the current PCB/lid face alive while the frontend rebuilds the
        // changed cartridge skin.  The core picker's own cache key includes
        // the front path, so the old board stays on screen until the new one
        // arrives instead of disappearing for several frames.
    }

    /// Re-read the library after the Web page or a manual mod edited ROMs,
    /// folders, covers or sidecars.  This has to rebuild the shelf table and
    /// the folder catalog: a file moved into or out of a directory changes the
    /// browse sets, not only the cart labels.
    fn refresh_library_after_web(&mut self) {
        self.reload_shelves();
    }

    pub fn face_cart(&self, shelf: usize, index: usize) -> Option<&Cart> {
        if shelf == FOLDER_VIEW_SHELF {
            return self.folder_view.as_ref()?.shelf.carts.get(index);
        }
        self.shelves.get(shelf)?.1.carts.get(index)
    }

    pub fn set_cart_face(&mut self, shelf: usize, index: usize, tex: TexId) -> Option<TexId> {
        if shelf == FOLDER_VIEW_SHELF {
            return self.folder_view.as_mut()?.shelf.set_face(index, tex);
        }
        self.shelves.get_mut(shelf)?.1.set_face(index, tex)
    }

    pub fn shed_faces(&mut self) -> Vec<TexId> {
        let neighbours = self.neighbour_shelves();
        let mut shed = Vec::new();
        for (at, (_, shelf)) in self.shelves.iter_mut().enumerate() {
            let keep = if at == self.shelf_at && self.folder_mode {
                // The filtered view owns this rack's covers now.
                Vec::new()
            } else if at == self.shelf_at {
                shelf.around(FACE_KEEP)
            } else if neighbours.contains(&at) {
                shelf.on_screen()
            } else {
                Vec::new()
            };
            for i in 0..shelf.carts.len() {
                if !keep.contains(&i) {
                    shed.extend(shelf.take_face(i));
                }
            }
        }
        if let Some(view) = &mut self.folder_view {
            let keep = view.shelf.around(FACE_KEEP);
            for i in 0..view.shelf.carts.len() {
                if !keep.contains(&i) {
                    shed.extend(view.shelf.take_face(i));
                }
            }
        }
        shed
    }

    fn neighbour_shelves(&self) -> Vec<usize> {
        let mut out = Vec::new();
        for by in [1, -1] {
            if let Some(at) = self.next_shelf(by) {
                if !out.contains(&at) {
                    out.push(at);
                }
            }
        }
        out
    }

    pub fn set_snapshot(&mut self, snapshot: Box<dyn Snapshot>) {
        self.snapshot = Some(snapshot);
    }

    pub fn set_core(&mut self, core: Core) {
        self.core = core;
        self.invalidate_shelf_playtime();
    }

    pub fn set_platform(&mut self, platform: Platform) {
        self.platform = platform;
    }

    pub fn set_named_core(&mut self, named: bool) {
        self.named_core = named;
    }

    pub fn set_video_mode(&mut self, mode: VideoMode) {
        self.video_mode = mode;
    }

    /// The shoulder layout for one machine.  The 「XY 替代 LR」 switch belongs to
    /// the machines that have no X/Y of their own: on the Super Famicom, the Mega
    /// Drive and the arcade boards those two buttons are the game's, so turning
    /// the switch on would swallow them (the reported "ABC 映射消失").
    pub fn button_layout_for(&self, platform: Platform) -> slot_store::ButtonLayout {
        let layout = self.state.button_layout;
        let has_xy = matches!(platform, Platform::Sfc | Platform::Md | Platform::Arcade | Platform::Neogeo);
        if !has_xy {
            return layout;
        }
        match layout {
            slot_store::ButtonLayout::XyShoulders | slot_store::ButtonLayout::Both => {
                slot_store::ButtonLayout::Off
            }
            other => other,
        }
    }

    pub fn source_rect(&self) -> [f32; 4] {
        if self.tate() {
            // The crop table is authored against the landscape canvas; a turned
            // picture is shown whole instead of being sliced by it.
            return [0.0, 0.0, 1.0, 1.0];
        }
        video_mode::source_rect(self.platform, self.video_mode)
    }

    /// L1's "fill the height" mode for the 8:7 machines. It keeps the picture's
    /// aspect, so SFC/FC lose the top and bottom bars and only keep side bars;
    /// GB/GBC keep their older crop-and-stretch behaviour instead.
    ///
    /// Arcade / NeoGeo always fill: their canvases are not integer multiples of
    /// the screen (a 384x224 board at 1x left a black frame on all four sides),
    /// and the cabinet bezel is meant to cover the side margins.
    pub fn picture_fit(&self) -> bool {
        match self.platform {
            Platform::Arcade | Platform::Neogeo => true,
            Platform::Fc | Platform::Sfc | Platform::Md => {
                self.video_mode == VideoMode::Stretch
            }
            _ => false,
        }
    }

    /// Whether the frontend owns L1/R1 outright.
    ///
    /// The Advance's L/R belong to the game. The Famicom, Game Boy and Game
    /// Boy Color have no shoulder of their own, so L1/R1 stay the frontend's.
    /// The Super Famicom and Mega Drive have real L/R: those go to the game,
    /// and their picture moves to the SELECT+L2/R2 chord so SELECT+L1/R1 can
    /// stay the load/save-state shortcut.
    fn slot_owns_the_shoulders(&self) -> bool {
        matches!(self.phase, Phase::Playing { .. })
            && matches!(self.platform, Platform::Fc | Platform::Gb | Platform::Gbc)
    }

    /// SELECT+L2/R2 is the picture chord on the machines with real shoulders.
    fn display_chord(&self) -> bool {
        matches!(self.phase, Phase::Playing { .. })
            && matches!(self.platform, Platform::Md | Platform::Sfc)
            && self.select_held
    }

    /// Whether plain L1/R1 select the picture mode rather than going to the game.
    fn shoulders_change_picture(&self) -> bool {
        self.slot_owns_the_shoulders()
    }

    pub fn taken_buttons(&self) -> &'static [Btn] {
        if self.slot_owns_the_shoulders() {
            &[Btn::L1, Btn::R1]
        } else if self.display_chord() {
            &[Btn::L2, Btn::R2]
        } else {
            &[]
        }
    }

    /// The session sees SELECT before the gesture layer decides whether it is
    /// a tap, a chord or a shortcut. The MD display chord needs the physical
    /// hold state, not only the action the gesture layer eventually emits.
    pub fn set_select_held(&mut self, held: bool) {
        self.select_held = held;
    }

    pub fn takes_from_the_game(&self, action: Action) -> bool {
        match action {
            Action::GbaDown(btn) | Action::GbaUp(btn) => self.taken_buttons().contains(&btn),
            _ => false,
        }
    }

    fn set_picture(&mut self, mode: VideoMode) {
        if self.video_mode == mode {
            return;
        }
        self.video_mode = mode;
        let (Some(root), Phase::Playing { cart }) = (self.root.clone(), &self.phase) else {
            return;
        };
        let written = video_mode::write_video_mode(&root, cart, mode);
        if let Err(e) = &written {
            eprintln!("slot: video: could not write video_mode.txt: {e}");
        }
        self.card_failing.store(written.is_err(), Ordering::Relaxed);
    }

    pub fn set_link_loaded(&mut self, serial: &'static str) {
        self.link_loaded = Some(serial);
    }

    pub fn link_mode(&self, stem: &str) -> (LinkKind, &'static str) {
        let Some((cart, auto)) = self.auto_link(stem) else {
            return (LinkKind::Cable, "auto");
        };
        let chosen = self.link_choices.get(stem).copied().unwrap_or(auto);
        (chosen, serial_option(chosen, auto, &cart.code, &cart.title))
    }

    pub fn link_active(&self) -> bool {
        self.link.is_some()
    }

    /// Whether this machine is one console played by two pads (Famicom,
    /// Super Famicom or Mega Drive). Its link is a single machine, not a pair
    /// of handhelds: the cable carries one save state and two controller
    /// masks.
    pub fn single_machine_link(&self) -> bool {
        matches!(self.platform, Platform::Fc | Platform::Sfc | Platform::Md)
    }

    pub fn link_kind(&self) -> LinkKind {
        self.link_hardware
    }

    pub fn link_transport(&self) -> LinkTransport {
        self.link_network
    }

    /// Whether this link is a cable session (one socket, many carts) rather
    /// than gpSP's per-game netpacket connection.
    ///
    /// `link_player` is what the cable path sets when a game opens the core in
    /// link mode; the single-machine consoles qualify by machine because their
    /// cable needs no core options at all.
    pub fn cable_session(&self) -> bool {
        if !self.link_active() {
            return false;
        }
        self.single_machine_link() || self.link_player.is_some()
    }

    pub fn begin_link(&mut self, client_id: u16) {
        crate::link_log::debug(format!("link active client_id={client_id}"));
        self.wifi_activity_started();
        // The card is about to be used by a game: never let a sync outlive it.
        self.cancel_shelf_sync();
        self.link = Some(LinkSession {
            client_id,
            lost_at: None,
            peer: None,
            peer_game: None,
            game: self.seated_cart().map(|cart| cart.stem.clone()),
            // A link started while a cart is in the slot is on the cable at
            // once; one started from the shelf waits for the first cart.
            paired: self.seated_cart().is_some(),
            capacity: self.link_capacity,
            peers: Vec::new(),
        });
        self.room_started = false;
        // A session knows which half of the cable it is as soon as it opens:
        // the cable path needs that before the next cart opens its core, and
        // gpSP's netpacket half has no such notion.
        if self.core == Core::Mgba || self.single_machine_link() {
            self.link_player = Some(client_id as u8);
        }
        self.sync_link_badge();
    }

    /// The other device named itself in its hello.
    pub fn set_link_peer(&mut self, name: &str) {
        if let Some(session) = &mut self.link {
            let name = name.trim();
            if !name.is_empty() {
                session.peer = Some(name.to_string());
            }
        }
    }

    /// The other side started or stopped a game (session layer).
    pub fn set_peer_game(&mut self, game: Option<crate::cable::GameStart>) {
        if let Some(session) = &mut self.link {
            session.peer_game = game;
        }
    }

    pub fn peer_game(&self) -> Option<&crate::cable::GameStart> {
        self.link.as_ref()?.peer_game.as_ref()
    }

    /// This side started or stopped a game; the session itself stays.
    pub fn set_link_game(&mut self, game: Option<String>) {
        if let Some(session) = &mut self.link {
            session.game = game;
        }
    }

    /// A game ended on this side but the link stays open for the next one.
    pub fn link_game_ended(&mut self) {
        if self.link.is_some() {
            self.set_link_game(None);
            self.link_paired_now(false);
            crate::link_log::debug("link: game ended, the session stays");
        }
    }

    pub fn link_peer(&self) -> Option<&str> {
        self.link.as_ref()?.peer.as_deref()
    }

    /// The peer started a game this side is not in: ask before switching.
    ///
    /// Only ever one question at a time; the session keeps the peer's next
    /// announce out until this one is answered or times out.
    pub fn ask_follow(&mut self, name: &str, stem: &str, core: u8) {
        if self.follow_ask.is_some() {
            return;
        }
        self.follow_ask = Some(FollowAsk {
            name: name.to_string(),
            stem: stem.to_string(),
            core,
            since: self.now(),
        });
        self.utility = Some((4, 0));
    }

    /// The link page and the confirm panel read this to know whose game the
    /// question is about.
    pub fn follow_name(&self) -> Option<&str> {
        self.follow_ask.as_ref().map(|ask| ask.name.as_str())
    }

    pub fn follow_pending(&self) -> bool {
        self.follow_ask.is_some()
    }

    /// Close the question without answering it (the session's own refusal
    /// paths use this).
    pub fn clear_follow(&mut self) {
        self.follow_ask = None;
        if matches!(self.utility, Some((4, _))) {
            self.utility = None;
        }
    }

    fn answer_follow(&mut self, answer: FollowAnswer) {
        self.follow_answer = Some(answer);
        self.clear_follow();
    }

    /// A on the join question: do the switch here, and remember only the
    /// outcome for the session to relay.
    fn accept_follow(&mut self) {
        let Some(ask) = self.follow_ask.take() else {
            return;
        };
        let answer = match self.follow_game(&ask.stem, ask.core) {
            Ok(()) => {
                // Immediate feedback: the shelf may take a moment to jump to
                // the cart's own rack and run the insert.
                self.hud.toast(Toast::Following, self.now());
                FollowAnswer::Accept
            }
            Err(reason) => FollowAnswer::Refuse(reason),
        };
        self.answer_follow(answer);
    }

    /// B (or the timeout) on the join question: that is a "no".
    fn ask_declined(&mut self) {
        if self.follow_ask.is_none() {
            return;
        }
        self.answer_follow(FollowAnswer::Refuse(
            crate::cable::FollowRefusal::Declined,
        ));
    }

    /// Hand the player's answer to the session, once.
    pub fn take_follow_answer(&mut self) -> Option<FollowAnswer> {
        self.follow_answer.take()
    }

    /// Persist SHA-256 values the background index finished since the last
    /// frame.  `set_sha256` re-checks the file stamp, so a ROM replaced after
    /// the worker read it is not labelled with the old content.
    fn persist_rom_sha_updates(&mut self) {
        let updates = self.rom_index.take_sha_updates();
        if updates.is_empty() {
            return;
        }
        let Some(root) = self.root.as_deref() else {
            return;
        };
        let updates: Vec<_> = updates
            .into_iter()
            .map(|update| (update.path, update.sha256, update.size, update.mtime))
            .collect();
        let _ = slot_store::cart_meta::set_sha256_many(root, &updates);
    }

    /// Start the background content-hash index for the current shelves.
    pub fn start_rom_index(&mut self) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let carts: Vec<PathBuf> = self
            .shelves
            .iter()
            .flat_map(|(_, shelf)| shelf.carts.iter())
            .map(|cart| cart.rom.clone())
            .collect();
        self.rom_index.start(&root, carts);
    }

    /// Find the local cart for a peer's announced game.
    pub fn app_find_follow(&mut self, game: &crate::cable::GameStart) -> Option<String> {
        self.find_follow_cart_named(game.platform, game.core, game.rom, &game.name)
    }

    /// A joiner pressing A over a different cart on the four-seat page.
    pub fn room_follow_host(&mut self) -> bool {
        if self.link_client_id() == Some(0) || !self.link_capacity.is_four() {
            return false;
        }
        let Some(host) = self.peer_game().cloned() else {
            return false;
        };
        let Some(stem) = self.app_find_follow(&host) else {
            return false;
        };
        if self.follow_game(&stem, host.core).is_err() {
            return false;
        }
        self.room_ready = false;
        self.close_room_panel();
        true
    }

    /// A cart's SHA-256, from the persisted index when possible.
    pub fn cart_hash(&self, stem: &str, path: &Path) -> Digest {
        if let Some(hash) = self.rom_index.hash(path) {
            return hash;
        }
        if let Some(hash) = self.rom_hashes.get(stem) {
            return *hash;
        }
        rom_id::digest_file(path).unwrap_or([0u8; 32])
    }

    /// Find the cart the peer is playing: same machine, same ROM **content**.
    ///
    /// Once the background index is running this touches only memory; the
    /// fallback below exists for the desktop host and for tests that boot an
    /// `App` without a session.
    pub fn find_follow_cart(&mut self, platform: u8, _core: u8, rom: Digest) -> Option<String> {
        let want = Platform::ALL
            .into_iter()
            .find(|candidate| candidate.index() as u8 == platform)?;
        let carts: Vec<(String, PathBuf)> = self
            .shelves
            .iter()
            .flat_map(|(_, shelf)| shelf.carts.iter())
            .filter(|cart| cart.platform == want)
            .map(|cart| (cart.stem.clone(), cart.rom.clone()))
            .collect();
        for (stem, path) in carts {
            let hash = match self.rom_index.hash(&path) {
                Some(hash) => Some(hash),
                None if self.rom_hashes.contains_key(&stem) => {
                    self.rom_hashes.get(&stem).copied()
                }
                None => {
                    let hash = rom_id::digest_file(&path).unwrap_or([0u8; 32]);
                    self.rom_hashes.insert(stem.clone(), hash);
                    Some(hash)
                }
            };
            if hash == Some(rom) {
                return Some(stem);
            }
        }
        None
    }

    /// The hash match above, then a name fallback for a cart the index has not
    /// reached yet. A name is only trusted while that cart's content hash is
    /// unknown; once the index knows it, a same-name different ROM must not
    /// be silently followed.
    pub fn find_follow_cart_named(
        &mut self,
        platform: u8,
        core: u8,
        rom: Digest,
        name: &str,
    ) -> Option<String> {
        if let Some(stem) = self.find_follow_cart(platform, core, rom) {
            return Some(stem);
        }
        if !self.rom_index.started() {
            return None;
        }
        let want = Platform::ALL
            .into_iter()
            .find(|candidate| candidate.index() as u8 == platform)?;
        self.shelves
            .iter()
            .flat_map(|(_, shelf)| shelf.carts.iter())
            .find(|cart| {
                cart.platform == want
                    && cart.stem.eq_ignore_ascii_case(name)
                    && self.rom_index.hash(&cart.rom).is_none()
            })
            .map(|cart| cart.stem.clone())
    }

    /// Switch to the peer's cart: leave the current game, then insert theirs.
    ///
    /// Answers false when this card cannot do it (read-only, a write in
    /// flight, cart gone), which the session turns into a refusal.
    pub fn follow_game(
        &mut self,
        stem: &str,
        core: u8,
    ) -> Result<(), crate::cable::FollowRefusal> {
        use crate::cable::FollowRefusal;
        if self.card_read_only
            || self
                .power
                .as_ref()
                .is_some_and(|power| power.card_read_only())
        {
            return Err(FollowRefusal::Busy);
        }
        if self.web.as_ref().is_some_and(|web| web.busy()) {
            return Err(FollowRefusal::Busy);
        }
        // The cart's *own* shelf, not the one on screen: the joiner may be
        // looking at another platform (or the shelf) when the invite arrives.
        let platform = self.cart_platform(stem).ok_or(FollowRefusal::MissingRom)?;
        // The host's game runs on the host's core on every machine, not only
        // on the Advance: mGBA/gpSP/armGBA carry the GBA link, and the
        // Famicom's fceumm/Nestopia (like the SFC and MD cores) write
        // core-specific save states.  Adopt exactly the peer's core for this
        // cart before the core opens.
        let want = Core::EVERY
            .into_iter()
            .find(|candidate| candidate.index() as u8 == core && candidate.runs(platform));
        if want.is_none() {
            return Err(FollowRefusal::Busy);
        }
        match self.phase {
            Phase::Playing { .. } | Phase::Inserting { .. } => {
                self.insert_after_eject = Some((stem.to_string(), want));
                self.eject_inner(true);
                Ok(())
            }
            Phase::Shelf => {
                if self.seat_cart(stem, platform, want) {
                    Ok(())
                } else {
                    Err(FollowRefusal::Busy)
                }
            }
            _ => Err(FollowRefusal::Busy),
        }
    }

    /// Which shelf a cart lives on, whatever is on screen right now.
    pub fn cart_platform(&self, stem: &str) -> Option<Platform> {
        self.shelves
            .iter()
            .flat_map(|(_, shelf)| shelf.carts.iter())
            .find(|cart| cart.stem == stem)
            .map(|cart| cart.platform)
    }

    /// Put a specific cart in the slot, from the shelf.
    fn seat_cart(&mut self, stem: &str, platform: Platform, core: Option<Core>) -> bool {
        if !matches!(self.phase, Phase::Shelf) {
            return false;
        }
        // A followed cart can live outside the browsed folder; the full shelf
        // has to be visible again before its seat can be selected.
        self.abandon_folder_mode();
        let Some((at, index)) = self.seat_of(stem, Some(platform)) else {
            return false;
        };
        self.shelf_at = at;
        self.shelves[at].1.select(index);
        // `write_core` names the *selected* cart, so this has to come after
        // the selection and before the insert opens the core.
        if let Some(core) = core {
            self.write_core(core);
        }
        self.insert(true);
        true
    }

    /// Whether the cart in the slot can use a link at all on the core it is
    /// running on. Session bookkeeping asks this before announcing a game.
    pub fn game_can_link(&self) -> bool {
        if self.single_machine_link() {
            return true;
        }
        if self.platform != Platform::Gba {
            // Game Boy / Color serial link is always there.
            return true;
        }
        let Some(stem) = self.seated() else {
            return true;
        };
        match self.core {
            Core::Mgba => self.link_mode(stem).0 == crate::link_kind::LinkKind::Cable,
            Core::Gpsp => self
                .auto_link(stem)
                .is_some_and(|(cart, _)| crate::link_kind::link_carried(&cart.code, &cart.title)),
            // armGBA's netpacket link starts with gpSP's carried whitelist:
            // an unproven cart runs solo instead of announcing a game the
            // host would wait for forever.
            Core::Armgba => self.auto_link(stem).is_some_and(|(cart, _)| {
                crate::link_kind::armgba_link_carried(&cart.code, &cart.title)
            }),
            _ => false,
        }
    }

    /// The game in the slot cannot link: it runs solo while the session waits.
    pub fn note_solo_game(&mut self) {
        self.hud.toast(Toast::NoLink, self.now());
    }

    /// The peer said why it will not follow.
    pub fn link_refused(&mut self, reason: crate::cable::FollowRefusal) {
        crate::link_log::warn(format!("link: the peer refused ({reason:?})"));
        self.clear_follow();
        let fail = match reason {
            crate::cable::FollowRefusal::MissingRom => crate::link_start::LinkFail::PeerMissingRom,
            crate::cable::FollowRefusal::Declined => crate::link_start::LinkFail::PeerDeclined,
            crate::cable::FollowRefusal::Busy => crate::link_start::LinkFail::PeerBusy,
        };
        let role = self
            .link_client_id()
            .map_or(self.last_role, LinkRow::from_client_id);
        let now = self.now();
        self.game_menu = Some(GameMenu::Failed {
            role,
            fail,
            worked: now,
            since: now,
        });
    }

    pub fn link_client_id(&self) -> Option<u16> {
        self.link.as_ref().map(|s| s.client_id)
    }

    /// Whether a peer is *on the cable right now*, rather than merely having a
    /// session open. Solo play inside a session keeps rewind, states and
    /// cheats: only a paired game has to stay deterministic.
    pub fn link_paired(&self) -> bool {
        self.link.as_ref().is_some_and(|session| session.paired)
    }

    /// The session itself, for the pages that show who is on the other end.
    pub fn link_paired_now(&mut self, paired: bool) {
        if let Some(session) = &mut self.link {
            session.paired = paired;
        }
    }

    /// The peer took up this game: only the host needs telling, because the
    /// joiner just answered its own question.
    pub fn link_joined(&mut self) {
        if self.link_client_id() == Some(0) {
            self.hud.toast(Toast::LinkJoined, self.now());
        }
    }

    /// The host started a game and the peer has not arrived yet.
    /// The joiner just re-attached to the host's freshly restarted cart.
    pub fn link_restarted(&mut self) {
        if self.link_client_id() != Some(0) {
            self.hud.toast(Toast::HostRestarted, self.now());
        }
    }

    pub fn link_waiting_peer(&mut self) {
        if self.link_client_id() == Some(0) {
            self.hud.toast(Toast::LinkWaiting, self.now());
        }
    }

    pub fn may_rewind(&self) -> bool {
        self.state.rewind && !self.link_paired()
    }

    pub fn button_layout(&self) -> slot_store::ButtonLayout { self.state.button_layout }

    pub fn turbo(&self) -> bool {
        !self.state.button_layout.uses_xy() && self.state.turbo
    }

    pub fn records_rewind(&self) -> bool {
        self.state.rewind
    }

    /// The canvas this machine's core hands over: the Advance/Game Boy's
    /// 240x160, or a Famicom's 256x224. Everything picture-shaped downstream is
    /// a ratio of this — the picture rect, the source rect, the texture the
    /// compositor sizes — so it is answered in one place.
    /// The noisy diagnostic lines (`slot: input:`, `slot: toast:`) only go to
    /// `slot.log` when `Config/log_level.txt` says debug.  The low-volume ones
    /// (version at boot, a custom shortcut firing, a state being written) stay
    /// unconditional: they are the ones a bug report needs.
    pub fn debug_logging(&self) -> bool {
        self.root.as_deref().is_some_and(|root| {
            crate::diag::enabled(root, crate::linkcfg::LogLevel::Debug)
        })
    }

    /// A game is on screen right now.  Per-machine key maps only apply here;
    /// the shelf and the menus always use the fallback map.
    /// The phase as a short word, for the log lines only.
    fn phase_name(&self) -> &'static str {
        match self.phase {
            Phase::Shelf => "shelf",
            Phase::Inserting { .. } => "inserting",
            Phase::Playing { .. } => "playing",
            Phase::Polaroids { .. } => "polaroids",
            Phase::QuickMenu { .. } => "quick-menu",
            Phase::Arcade { .. } => "arcade",
            Phase::Service { .. } => "service",
            Phase::About => "about",
            Phase::SetClock { .. } => "clock",
            Phase::Doze { .. } => "doze",
            Phase::Ejecting { .. } => "ejecting",
        }
    }

    pub fn in_game(&self) -> bool {
        matches!(self.phase, Phase::Playing { .. })
    }

    /// The picture is a TATE (vertical) arcade board shown upright: the frame is
    /// turned into portrait and letterboxed, so the player does not have to turn
    /// the handheld.
    ///
    /// The core is the authority: FBNeo asks for rotation 1 or 3 for every
    /// vertical board at load, including the ones the DAT cannot describe
    /// (the shipped DAT carries no orientation at all).  The DAT's `vertical`
    /// flag only covers the window between starting a board and the core
    /// answering, and boards/carts the core never says anything about.
    pub fn tate(&self) -> bool {
        if !matches!(self.phase, Phase::Playing { .. } | Phase::Inserting { .. }) {
            return false;
        }
        if self.arcade_return.is_none() {
            return false;
        }
        match self.core_rotation {
            Some(1) | Some(3) => true,
            // The core answered "no turn" (0) or "180°" (2): its word wins over
            // a stale DAT row.
            Some(_) => false,
            None => self.arcade_play.as_ref().is_some_and(|play| play.vertical),
        }
    }

    /// 竖屏街机板：`false` 用逆时针把侧躺的画面转正（FBNeo 竖板默认方向，
    /// rotation 1），`true` 反过来转（rotation 3 的镜像竖板；也是手动开关）。
    ///
    /// 方向跟着核心走：rotation 3 是 FBNeo 对镜像竖板（`BDF_ORIENTATION_FLIPPED`）
    /// 的请求，要反过来转；用户设置 `tate_flip` 仍可手动再翻一次，用来纠正
    /// 核心/DAT 之外的情况。
    pub fn tate_flip(&self) -> bool {
        match self.core_rotation {
            Some(1) | Some(2) => self.state.tate_flip,
            Some(3) => !self.state.tate_flip,
            _ => self.state.tate_flip,
        }
    }

    /// The rotation the core reported at load, if it reported one.
    pub fn core_rotation(&self) -> Option<u32> {
        self.core_rotation
    }

    /// Hand the core's rotation request to the geometry.  Called by the session
    /// once per frame; `None` means "the core never asked".
    pub fn set_core_rotation(&mut self, rotation: Option<u32>) {
        self.core_rotation = rotation;
    }

    pub fn frame_size(&self) -> (u32, u32) {
        // A cabinet game keeps the arcade machine's own canvas even before the
        // session has switched `platform` over to it.
        let machine = if self.tate() {
            self.arcade_return
                .as_ref()
                .map_or(self.platform, |screen| screen.platform)
        } else {
            self.platform
        };
        let (w, h) = machine.frame();
        if self.tate() {
            (h, w)
        } else {
            (w, h)
        }
    }

    pub fn picture_rect(&self) -> [f32; 4] {
        if self.tate() {
            // The mask window is authored for the landscape canvas; a turned
            // picture keeps the whole frame instead of a misplaced bezel.
            return [0.0, 0.0, 1.0, 1.0];
        }
        // Arcade / NeoGeo canvases are the game picture; `platform.picture()`
        // is the PCB sticker size for the cabinet art, so using it here would
        // shrink the CRT effect to a patch in the middle of the frame.
        if matches!(self.platform, Platform::Arcade | Platform::Neogeo) {
            return [0.0, 0.0, 1.0, 1.0];
        }
        let (fw, fh) = self.frame_size();
        let (sw, sh) = (fw as f32, fh as f32);
        let (w, h) = self.platform.picture();
        let (x, y) = ((sw - w as f32) / 2.0, (sh - h as f32) / 2.0);
        [x / sw, y / sh, (x + w as f32) / sw, (y + h as f32) / sh]
    }

    pub fn may_load_state(&self) -> bool {
        !self.link_paired()
    }

    pub fn may_fast_forward(&self) -> bool {
        self.state.ff_speed != 0 && !self.link_paired()
    }

    pub fn end_link(&mut self) {
        crate::link_log::debug("end link requested");
        if let Some(mut starting) = self.starting.take() {
            crate::link_log::debug("end link: cancelling the pending listener");
            starting.cancel();
        }
        self.link = None;
        self.link_player = None;
        self.link_capacity = LinkCapacity::Two;
        self.room_started = false;
        self.room_rehost = false;
        self.link_transports.clear();
        if self.room_panel_open() {
            self.utility = None;
        }
        self.sync_link_badge();
        self.radio.ask(RadioJob::Down);
        self.radio.ask(RadioJob::Cool);
        self.wifi_activity_finished();
    }

    pub fn peer_lost(&mut self) {
        let lang = self.language;
        let first = self
            .link
            .as_ref()
            .is_some_and(|session| session.lost_at.is_none());
        let host = self.link_client_id() == Some(0);
        if first {
            crate::link_log::warn("peer lost");
            if host {
                // A host is not ended by a dropped joiner: it stays open for
                // the next player and only the passive badge changes.
                self.say_notice(slot_i18n::t(lang, "device.app.link.waiting_title"), slot_i18n::t(lang, "device.app.link.peer_left"));
            } else {
                self.say_notice(slot_i18n::t(lang, "device.app.link.dropped_title"), slot_i18n::t(lang, "device.app.link.dropped_detail"));
            }
        }
        if matches!(self.game_menu, Some(GameMenu::Linked { .. })) {
            self.game_menu = None;
        }
        let now = self.now();
        if let Some(session) = &mut self.link {
            session.lost_at.get_or_insert(now);
        }
        self.sync_link_badge();
    }

    /// A fresh transport replaced the one that went quiet.  The host session
    /// was never torn down, so the peer can continue from the host's current
    /// game without re-creating the room.
    /// A joiner whose peer vanished keeps the session alive for as long as the
    /// notice is on screen: a cable stall may heal, and then the same notice
    /// turns into "reconnected".  After that the room is gone and the console
    /// is solo again.  A host is never ended by a missing peer.
    fn expire_lost_link(&mut self) {
        let Some(session) = &self.link else {
            return;
        };
        if session.client_id == 0 {
            return;
        }
        let Some(lost) = session.lost_at else {
            return;
        };
        if self.now().saturating_sub(lost) < slot_ui::notice::NOTICE_MS {
            return;
        }
        crate::link_log::warn("link: the peer never came back; ending the session");
        self.end_link();
    }

    pub fn link_reconnected(&mut self) {
        let lang = self.language;
        if let Some(session) = &mut self.link {
            session.lost_at = None;
        }
        self.link_popup = None;
        self.say_notice(slot_i18n::t(lang, "device.app.link.resumed_title"), slot_i18n::t(lang, "device.app.link.resumed_detail"));
        self.sync_link_badge();
    }

    pub fn bios_mismatch(&mut self) {
        let lang = self.language;
        if !self.link_active() {
            return;
        }
        crate::link_log::warn("peer BIOS mismatch");
        let role = self
            .link_client_id()
            .map_or(self.last_role, LinkRow::from_client_id);
        self.end_link();
        self.say_notice(slot_i18n::t(lang, "device.app.link.dropped_title"), slot_i18n::t(lang, "device.app.link.bios_detail"));
        self.unplug(role);
    }

    pub fn peer_ended(&mut self) {
        let lang = self.language;
        if !self.link_active() {
            return;
        }
        if self.link_client_id() == Some(0) {
            // The joiner closed its side; keep the host room alive for the
            // next join rather than ending the host's own session.
            self.peer_lost();
            return;
        }
        crate::link_log::warn("peer ended the link");
        let role = self
            .link_client_id()
            .map_or(self.last_role, LinkRow::from_client_id);
        self.end_link();
        // A peer ending the link is more urgent than an achievement toast
        // that may have been queued during the same launch.
        if self.notice_kind() == Some(NoticeKind::Achievement) {
            self.notice = None;
        }
        self.say_notice(slot_i18n::t(lang, "device.app.link.dropped_title"), slot_i18n::t(lang, "device.app.link.ended_detail"));
        self.unplug(role);
    }

    /// The two ends turned out not to be the same game.
    ///
    /// Unlike a BIOS mismatch this one is worth a whole screen rather than a
    /// toast: nothing was played, and the reason — a different cart on the
    /// other device — is the one thing the player has to fix.
    pub fn game_mismatch(&mut self) {
        if !self.link_active() {
            return;
        }
        crate::link_log::warn("peer runs another game");
        let role = self
            .link_client_id()
            .map_or(self.last_role, LinkRow::from_client_id);
        // A session outlives the cart: a different game ends *this game's*
        // link, and both sides are free to pick again.
        if self.link_active() {
            self.link_game_ended();
            self.set_peer_game(None);
        } else {
            self.end_link();
        }
        let now = self.now();
        self.game_menu = Some(GameMenu::Failed {
            role,
            fail: crate::link_start::LinkFail::DifferentGame,
            worked: now,
            since: now,
        });
    }

    /// Same cart, different core: show the exact pair and the way out.
    ///
    /// The cable carries a core-specific state blob, so the pair must use the
    /// same core. This is still a hard failure, but the message says *why*
    /// instead of looking like a different game.
    pub fn core_mismatch(&mut self, own: Core, peer: Core) {
        let lang = self.language;
        if !self.link_active() {
            return;
        }
        crate::link_log::warn(format!(
            "peer runs another core: own={} peer={}",
            own.id(),
            peer.id()
        ));
        let role = self
            .link_client_id()
            .map_or(self.last_role, LinkRow::from_client_id);
        if self.link_active() {
            self.link_game_ended();
            self.set_peer_game(None);
        } else {
            self.end_link();
        }
        self.say_notice(
            slot_i18n::t(lang, "device.app.link.core_mismatch_title"),
            slot_i18n::t_args(
                lang,
                "device.app.link.core_mismatch_detail",
                &[("own", own.text()), ("peer", peer.text())],
            ),
        );
        let now = self.now();
        self.game_menu = Some(GameMenu::Failed {
            role,
            fail: crate::link_start::LinkFail::CoreMismatch,
            worked: now,
            since: now,
        });
    }

    pub fn link_badge(&self) -> LinkBadge {
        self.hud.link()
    }

    pub fn set_link_badge_faces(&mut self, faces: Vec<TexId>) {
        self.hud.set_link_faces(faces);
    }

    fn sync_link_badge(&mut self) {
        let badge = match &self.link {
            None => LinkBadge::Off,
            Some(s) => match (s.client_id == 0, s.lost_at.is_some()) {
                (true, false) => LinkBadge::Hosting,
                (false, false) => LinkBadge::Joined,
                (true, true) => LinkBadge::HostingLost,
                (false, true) => LinkBadge::JoinedLost,
            },
        };
        self.hud.set_link(badge);
    }

    pub fn take_sfx(&mut self) -> Option<Sfx> {
        self.sfx.take()
    }

    pub fn set_power(&mut self, mut power: Power) {
        power.set_backlight(self.state.brightness);
        self.headphones = power.headphones();
        self.hud.set_headphones(self.headphones);
        let secs = power.now();
        if secs < CLOCK_FLOOR {
            let build_epoch = crate::build_info::build_epoch();
            if build_epoch > 0 {
                power.set_clock(build_epoch);
            }
        }
        if matches!(self.phase, Phase::SetClock { .. }) {
            self.phase = clock_screen(power.now(), self.state.utc_offset_min, true);
        }
        self.power = Some(power);
        self.battery_at = self.now();
        self.charge_at = self.now();
        self.last_led = None;
    }

    pub fn set_rumble(&mut self, strength: u16) {
        if let Some(power) = &mut self.power {
            power.set_rumble(strength);
        }
    }

    pub fn rumble_enabled(&self) -> bool {
        self.state.rumble
    }

    pub fn ff_speed(&self) -> u8 {
        self.state.ff_speed
    }

    pub fn ff_sound(&self) -> bool {
        self.state.ff_sound
    }

    pub fn screen_shader(&self) -> Shader {
        match self.platform {
            Platform::Gba => self.state.shader_gba,
            // The Famicom shares the Game Boy's preset bucket: both are
            // non-Advance pictures, and the four presets that bucket carries
            // (off/grid/simpletex/four-pass) are the ones a 2x console frame
            // can actually take. A separate `shader_fc` field would be a second
            // place to drift for no visible gain — see `Shader::GB`.
            Platform::Gb | Platform::Gbc | Platform::Fc | Platform::Sfc | Platform::Md => {
                self.state.shader_gb
            }
            // TODO(phase 5): 街机的扫描线要按柜子的 CRT 单独一套预设；本阶段
            // 让它跟其它 2x 非 Advance 画面共用 Game Boy 那一桶。
            Platform::Arcade | Platform::Neogeo => self.state.shader_gb,
        }
    }

    pub fn colour_correction(&self) -> bool {
        self.state.colour_correction
    }

    pub fn powering_off(&self) -> bool {
        self.powering_off
    }

    pub fn ready_to_power_off(&self) -> bool {
        self.powering_off && self.now() >= self.act_at
    }

    pub fn ready_to_restart(&self) -> bool {
        self.restarting && self.now() >= self.act_at
    }

    pub fn shutting_down(&self) -> bool {
        self.powering_off || self.restarting || self.repairing
    }

    pub fn restarting(&self) -> bool {
        self.restarting
    }

    pub fn ready_to_repair(&self) -> bool {
        self.repairing && self.now() >= self.act_at
    }

    pub fn repairing(&self) -> bool {
        self.repairing
    }

    fn begin_repair(&mut self) {
        if self.power.is_none() {
            return;
        }
        self.power_menu = None;
        self.close_game_menu();
        self.repairing = true;
        self.act_at = self.now() + SHUTDOWN_SHOW_MS;
        self.set_led(LedState::Off);
    }

    pub fn repair(&mut self) {
        self.clear_run_marker();
        if let Some(power) = &mut self.power {
            power.repair_card();
        }
    }

    /// Forget the mid-game marker: this exit is on purpose.
    fn clear_run_marker(&mut self) {
        if let Some(root) = &self.root {
            linkcfg::clear_last_run(root);
        }
    }

    /// The marker the previous run left behind, if any (for tests and About).
    pub fn previous_run_note(&self) -> Option<&str> {
        self.previous_run_note.as_deref()
    }
    pub fn restart(&mut self) {
        self.clear_run_marker();
        self.remember_shelf();
        self.flush_playtime_now();
        self.cancel_shelf_sync();
        self.stop_web();
        self.settle_saves();
        if let Some(power) = &mut self.power {
            power.restart();
        }
    }

    pub fn power_menu(&self) -> Option<usize> {
        self.power_menu
    }

    pub fn core_picker(&self) -> Option<Core> {
        self.core_picker.as_ref().map(|p| p.seat())
    }

    pub fn core_picker_chip(&self) -> Option<Chip> {
        self.core_picker.as_ref().map(|p| p.chip(self.now()))
    }

    pub fn core_picker_layout(&self) -> Option<ThreeLayout> {
        self.core_picker.as_ref().and_then(|p| p.layout())
    }

    pub fn core_picker_active(&self) -> Option<Core> {
        self.core_picker.as_ref().map(|p| p.active())
    }

    pub fn game_menu_open(&self) -> bool {
        self.game_menu.is_some()
    }

    /// Drop only the seven-row in-game menu, leaving link/dialog state alone.
    /// Used when a MENU+key custom shortcut takes over the MENU press.
    pub fn dismiss_in_game_menu(&mut self) {
        if matches!(self.utility, Some((0, 0))) {
            self.utility = None;
        }
    }

    pub fn game_menu(&self) -> Option<GameMenu> {
        self.game_menu
    }

    pub fn take_link_transport(&mut self) -> Option<(u16, Box<dyn LinkChannel>)> {
        if self.link_transports.is_empty() {
            None
        } else {
            Some(self.link_transports.remove(0))
        }
    }

    /// Every accepted room wire, in the order the host accepted them.
    pub fn take_link_transports(&mut self) -> Vec<(u16, Box<dyn LinkChannel>)> {
        std::mem::take(&mut self.link_transports)
    }

    /// Hand a room wire to the app without a real socket.  The room host's
    /// listener and the tests both use this path.
    pub fn accept_room_wire(&mut self, seat: u8, wire: Box<dyn LinkChannel>) {
        self.room_peer_joined(seat, None);
        self.link_transports.push((seat as u16, wire));
        self.show_room_panel();
    }

    pub fn take_link_reload(&mut self) -> Option<(String, &'static str)> {
        self.link_reload.take()
    }

    pub fn link_player(&self) -> Option<u8> {
        self.link_player
    }

    pub fn link_capacity(&self) -> LinkCapacity {
        self.link_capacity
    }

    pub fn set_link_capacity(&mut self, capacity: LinkCapacity) {
        if let Some(session) = &mut self.link {
            session.capacity = capacity;
        }
        self.link_capacity = capacity;
    }

    pub fn room_started(&self) -> bool {
        self.room_started
    }

    /// The host pressed A on the room page.
    pub fn start_room(&mut self) {
        if self.link_client_id() == Some(0)
            && self.link_capacity.is_four()
            && self.room_all_ready()
        {
            self.room_started = true;
            if self.room_panel_open() {
                self.utility = None;
            }
        }
    }

    /// Whether this session should open the Famicom for four pads.
    pub fn link_four_player(&self) -> bool {
        self.link_capacity.is_four()
            && self.platform == Platform::Fc
            && self.core == Core::Nes
    }

    pub fn room_peers(&self) -> &[RoomPeerView] {
        self.link
            .as_ref()
            .map(|session| session.peers.as_slice())
            .unwrap_or(&[])
    }

    /// The host's own game identity, for comparing a peer's `GameStart` by
    /// machine/core/hash instead of the display name.
    fn host_game_start(&self) -> Option<crate::cable::GameStart> {
        let cart = self.seated_cart()?;
        Some(crate::cable::GameStart {
            platform: self.platform.index() as u8,
            core: self.core.index() as u8,
            rom: self.cart_hash(&cart.stem, &cart.rom),
            name: cart.stem.clone(),
        })
    }

    /// Host seats that pressed A, including P1.
    pub fn room_ready_count(&self) -> usize {
        1 + self.room_peers().iter().filter(|peer| peer.ready).count()
    }

    pub fn room_all_ready(&self) -> bool {
        !self.room_peers().is_empty() && self.room_peers().iter().all(|peer| peer.ready)
    }

    pub fn room_ready(&self) -> bool {
        self.room_ready
    }

    /// The host said the room is starting; the joiner may now leave the room
    /// page for the shared game screen.
    pub fn room_remote_start(&mut self) {
        self.room_started = true;
    }

    pub fn room_peer_ready(&mut self, seat: u8) {
        if let Some(peer) = self
            .link
            .as_mut()
            .and_then(|session| session.peers.iter_mut().find(|peer| peer.seat == seat))
        {
            peer.ready = true;
        }
    }

    fn set_room_ready(&mut self) {
        self.room_ready = true;
    }

    fn room_host_differs(&self) -> bool {
        if self.link_client_id() == Some(0) {
            return false;
        }
        match (self.peer_game(), self.host_game_start()) {
            (Some(host), Some(own)) => !own.agrees(host),
            _ => false,
        }
    }

    pub fn room_panel_open(&self) -> bool {
        matches!(self.utility, Some((ROOM_PANEL, _)))
    }

    pub fn close_room_panel(&mut self) {
        if self.room_panel_open() {
            self.utility = None;
        }
    }

    /// A joiner reached a room that had already started.
    pub fn room_late_join(&mut self) {
        self.close_room_panel();
        self.hud.toast(Toast::LinkEnded, self.now());
    }

    /// Show the four-card room page unless another menu is already open.
    pub fn show_room_panel(&mut self) {
        if self.link_active()
            && self.link_capacity.is_four()
            && self.utility.is_none()
            && matches!(self.phase, Phase::Playing { .. })
        {
            self.utility = Some((ROOM_PANEL, 0));
            self.room_selected = 0;
            self.room_kick = None;
        }
    }

    pub fn room_selected(&self) -> usize {
        self.room_selected
    }

    /// Host Y on a joiner card.
    pub fn room_kick_selected(&mut self) {
        if self.link_client_id() != Some(0) || self.room_selected == 0 {
            return;
        }
        let seat = self.room_selected as u8;
        if seat > 0 && self.room_peers().iter().any(|peer| peer.seat == seat) {
            self.room_kick = Some(seat);
        }
    }

    pub fn take_room_kick(&mut self) -> Option<u8> {
        self.room_kick.take()
    }

    pub fn take_room_rehost(&mut self) -> bool {
        std::mem::take(&mut self.room_rehost)
    }

    /// A joiner's room ended because the host changed cart.  Keep the link
    /// session and start a fresh join attempt; the host's listener was kept by
    /// its own rehost path.
    pub fn reconnect_room(&mut self) {
        self.room_started = false;
        self.room_kick = None;
        self.close_room_panel();
        if let Some(session) = &mut self.link {
            session.peers.clear();
        }
        self.set_link_capacity(LinkCapacity::Four);
        self.start_link(
            LinkStarter::spawn_transport(LinkRole::Join, link_port(), self.link_network),
            1,
        );
    }

    /// A roster announces the cart name truncated to 32 bytes, so a joiner
    /// cannot compare it byte-for-byte with its own full stem.
    fn same_announced_cart(own: &str, name: &str) -> bool {
        own == name || own.starts_with(name) || name.starts_with(own)
    }

    /// The four-card room page, when this is a four-pad room.
    pub fn room_panel_view(&self) -> Option<slot_ui::room_panel::RoomPanelView> {
        if !self.room_panel_open()
            || !self.link_capacity.is_four()
            || !self.link_active()
        {
            return None;
        }
        let lang = self.language;
        let host = self.link_client_id() == Some(0);
        let own = self.seated_cart().map(|cart| cart.stem.as_str());
        let host_game = self.peer_game().cloned();
        let identity = self.host_game_start();
        let host_mismatch = !host
            && host_game
                .as_ref()
                .is_some_and(|game| !identity.as_ref().is_some_and(|own| own.agrees(game)));
        let peers = self.room_peers();
        let connected = if host { peers.len() + 1 } else { 1 };
        let ready = self.room_ready_count();
        let own_seat = self.link_client_id().unwrap_or(1).clamp(1, 3) as u8;
        let own_card = if host { 1 } else { own_seat + 1 };
        let mut cards = Vec::with_capacity(4);
        for seat in 1..=4u8 {
            let empty = slot_ui::room_panel::RoomSeatView {
                seat,
                name: slot_i18n::t(lang, "device.app.link.room_panel.empty_name").to_string(),
                status: slot_i18n::t(lang, "device.app.link.room_panel.empty_status").to_string(),
                tag: String::new(),
                accent: false,
                state: slot_ui::room_panel::RoomSeatState::Empty,
            };
            let card = if seat == 1 {
                if host {
                    Some(slot_ui::room_panel::RoomSeatView {
                        seat,
                        name: slot_i18n::t(lang, "device.app.link.room_panel.own_name").to_string(),
                        status: slot_i18n::t(lang, "device.app.link.room_panel.host_status").to_string(),
                        tag: slot_i18n::t(lang, "device.app.link.room_panel.tag_own").to_string(),
                        accent: true,
                        state: slot_ui::room_panel::RoomSeatState::Ready,
                    })
                } else {
                    Some(slot_ui::room_panel::RoomSeatView {
                        seat,
                        name: self
                            .link_peer()
                            .map(str::to_string)
                            .unwrap_or_else(|| {
                                slot_i18n::t(lang, "device.app.link.room_panel.host_name").to_string()
                            }),
                        status: if host_mismatch {
                            slot_i18n::t(lang, "device.app.link.room_panel.mismatch").to_string()
                        } else {
                            slot_i18n::t(lang, "device.app.link.room_panel.ready").to_string()
                        },
                        tag: slot_i18n::t(lang, "device.app.link.room_panel.tag_host").to_string(),
                        accent: false,
                        state: if host_mismatch {
                            slot_ui::room_panel::RoomSeatState::Mismatch
                        } else {
                            slot_ui::room_panel::RoomSeatState::Ready
                        },
                    })
                }
            } else if !host && seat == own_card {
                Some(slot_ui::room_panel::RoomSeatView {
                    seat,
                    name: slot_i18n::t(lang, "device.app.link.room_panel.own_name").to_string(),
                    status: if self.room_ready {
                        slot_i18n::t(lang, "device.app.link.room_panel.ready").to_string()
                    } else {
                        slot_i18n::t(lang, "device.app.link.room_panel.not_ready").to_string()
                    },
                    tag: slot_i18n::t(lang, "device.app.link.room_panel.tag_own").to_string(),
                    accent: true,
                    state: if self.room_ready {
                        slot_ui::room_panel::RoomSeatState::Ready
                    } else {
                        slot_ui::room_panel::RoomSeatState::Loading
                    },
                })
            } else {
                let peer_seat = seat - 1;
                peers.iter().find(|peer| peer.seat == peer_seat).map(|peer| {
                    let game_name = peer
                        .game
                        .as_ref()
                        .map(|game| game.name.as_str())
                        .or(peer.game_name.as_deref());
                    let agrees = peer.game.as_ref().is_some_and(|game| {
                        identity.as_ref().is_some_and(|own| own.agrees(game))
                    }) || (peer.game.is_none()
                        && own
                            .zip(game_name)
                            .is_some_and(|(own, name)| Self::same_announced_cart(own, name)));
                    let (status, state) = if peer.ready {
                        (
                            slot_i18n::t(lang, "device.app.link.room_panel.ready").to_string(),
                            slot_ui::room_panel::RoomSeatState::Ready,
                        )
                    } else if game_name.is_some() && !agrees {
                        (
                            slot_i18n::t(lang, "device.app.link.room_panel.mismatch").to_string(),
                            slot_ui::room_panel::RoomSeatState::Mismatch,
                        )
                    } else if game_name.is_some() {
                        (
                            slot_i18n::t(lang, "device.app.link.room_panel.not_ready").to_string(),
                            slot_ui::room_panel::RoomSeatState::Loading,
                        )
                    } else {
                        (
                            slot_i18n::t(lang, "device.app.link.room_panel.loading").to_string(),
                            slot_ui::room_panel::RoomSeatState::Loading,
                        )
                    };
                    slot_ui::room_panel::RoomSeatView {
                        seat,
                        name: peer.name.clone().unwrap_or_else(|| {
                            slot_i18n::t_args(
                                lang,
                                "device.app.link.room_panel.player",
                                &[("seat", seat.to_string().as_str())],
                            )
                            .to_string()
                        }),
                        status,
                        tag: String::new(),
                        accent: false,
                        state,
                    }
                })
            };
            cards.push(card.unwrap_or(empty));
        }
        let subtitle = if host {
            slot_i18n::t_args(
                lang,
                "device.app.link.room_panel.subtitle_host",
                &[("n", connected.to_string().as_str())],
            )
        } else {
            slot_i18n::t_args(
                lang,
                "device.app.link.room_panel.subtitle_joiner",
                &[("seat", own_card.to_string().as_str())],
            )
        };
        let badge = if host {
            format!("{connected} / 4")
        } else {
            slot_i18n::t(lang, "device.app.link.room_panel.badge_joiner").to_string()
        };
        Some(slot_ui::room_panel::RoomPanelView {
            title: slot_i18n::t(lang, "device.app.link.room_panel.title").to_string(),
            subtitle,
            badge,
            badge_warm: host && connected < 4,
            cards,
            action: if host && self.room_all_ready() {
                slot_i18n::t_args(
                    lang,
                    "device.app.link.room_panel.action_host",
                    &[("n", ready.to_string().as_str())],
                )
                .to_string()
            } else if !host && host_mismatch {
                slot_i18n::t(lang, "device.app.link.room_panel.follow").to_string()
            } else if !host && !self.room_ready {
                slot_i18n::t(lang, "device.app.link.room_panel.action_ready").to_string()
            } else {
                String::new()
            },
            status: if host {
                if self.room_all_ready() {
                    slot_i18n::t_args(
                        lang,
                        "device.app.link.room_panel.status_host",
                        &[("n", ready.to_string().as_str())],
                    )
                    .to_string()
                } else {
                    slot_i18n::t(lang, "device.app.link.room_panel.waiting_ready").to_string()
                }
            } else if host_mismatch {
                let name = host_game
                    .as_ref()
                    .map(|game| game.name.as_str())
                    .unwrap_or("");
                slot_i18n::t_args(
                    lang,
                    "device.app.link.room_panel.mismatch_host",
                    &[("name", name)],
                )
                .to_string()
            } else {
                if self.room_ready {
                    slot_i18n::t(lang, "device.app.link.room_panel.status_joiner").to_string()
                } else {
                    slot_i18n::t(lang, "device.app.link.room_panel.status_not_ready").to_string()
                }
            },
            hint: if host {
                slot_i18n::t(lang, "device.app.link.room_panel.hint_host").to_string()
            } else {
                slot_i18n::t(lang, "device.app.link.room_panel.hint").to_string()
            },
            selected: self.room_selected.min(3),
        })
    }

    /// A host accepted a joiner for `seat`.
    pub fn room_peer_joined(&mut self, seat: u8, name: Option<&str>) {
        let Some(session) = &mut self.link else {
            return;
        };
        let name = name.map(str::trim).filter(|name| !name.is_empty()).map(str::to_string);
        match session.peers.iter_mut().find(|peer| peer.seat == seat) {
            Some(peer) => {
                if name.is_some() {
                    peer.name = name.clone();
                }
            }
            None => session.peers.push(RoomPeerView {
                seat,
                name: name.clone(),
                game: None,
                game_name: None,
                ready: false,
            }),
        }
        session.peers.sort_by_key(|peer| peer.seat);
        if session.peer.is_none() {
            session.peer = name;
        }
    }

    /// The joiner learned its seat and the host's room size.
    pub fn set_room_seat(&mut self, seat: u8, capacity: u8) {
        if let Some(session) = &mut self.link {
            session.client_id = seat as u16;
            session.capacity = if capacity >= 4 {
                LinkCapacity::Four
            } else {
                LinkCapacity::Two
            };
        }
        self.link_client_id_set(seat);
        self.link_capacity = if capacity >= 4 {
            LinkCapacity::Four
        } else {
            LinkCapacity::Two
        };
        if capacity >= 4 {
            self.room_ready = false;
            self.room_started = false;
            if self.link_active() && matches!(self.phase, Phase::Playing { .. }) {
                // The joiner's room page is the point of the seat handshake:
                // show it even if a stale link/utility panel was still open.
                self.utility = Some((ROOM_PANEL, 0));
                self.room_selected = 0;
                self.room_kick = None;
            }
        }
    }

    /// A peer announced its game (or stopped it).
    pub fn room_peer_game(
        &mut self,
        seat: u8,
        game: Option<crate::cable::GameStart>,
    ) {
        let Some(session) = &mut self.link else {
            return;
        };
        if let Some(peer) = session.peers.iter_mut().find(|peer| peer.seat == seat) {
            peer.game_name = game.as_ref().map(|game| game.name.clone());
            peer.game = game.clone();
        }
        if session.peer_game.is_none() || session.peers.first().is_some_and(|p| p.seat == seat) {
            session.peer_game = game;
        }
    }

    /// A host roster arrived on a joiner: fill the other seats.
    pub fn apply_room_roster(&mut self, entries: &[crate::cable::RoomRosterEntry]) {
        let Some(session) = &mut self.link else {
            return;
        };
        if session.client_id == 0 {
            return;
        }
        let own = session.client_id as u8;
        let previous: Vec<(u8, bool)> = session
            .peers
            .iter()
            .map(|peer| (peer.seat, peer.ready))
            .collect();
        session.peers = entries
            .iter()
            .filter(|entry| entry.seat != own)
            .map(|entry| RoomPeerView {
                seat: entry.seat,
                name: (!entry.name.is_empty()).then(|| entry.name.clone()),
                game: None,
                game_name: (!entry.game.is_empty()).then(|| entry.game.clone()),
                ready: previous
                    .iter()
                    .find(|(seat, _)| *seat == entry.seat)
                    .is_some_and(|(_, ready)| *ready),
            })
            .collect();
        session.peers.sort_by_key(|peer| peer.seat);
    }

    pub fn room_peer_lost(&mut self, seat: u8) {
        let now = self.now();
        if let Some(session) = &mut self.link {
            session.peers.retain(|peer| peer.seat != seat);
            if session.client_id == seat as u16 {
                session.lost_at = Some(now);
            }
        }
        self.sync_link_badge();
    }

    fn link_client_id_set(&mut self, seat: u8) {
        if let Some(session) = &mut self.link {
            session.client_id = seat as u16;
        }
    }

    /// The armGBA link this core open is for: a reload in flight names the
    /// port; otherwise a live session keeps the hardware it opened with.
    pub fn armgba_link(&self) -> Option<LinkKind> {
        if self.core != Core::Armgba {
            return None;
        }
        if let Some(reload) = &self.reload {
            return Some(reload.from);
        }
        if self.starting.is_some() || self.link_active() {
            return Some(self.link_hardware);
        }
        None
    }

    pub fn take_colour_correction(&mut self) -> Option<bool> {
        self.colour_pending.take()
    }

    pub fn gb_palette(&self) -> Option<GbPalette> {
        self.state.gb_palettes.then_some(self.state.gb_palette)
    }

    pub fn set_palette_live(&mut self, live: bool) {
        self.palette_live = live;
    }

    pub fn palette_live(&self) -> bool {
        self.palette_live
    }

    pub fn take_gb_palette(&mut self) -> Option<GbPalette> {
        self.palette_pending.take()
    }

    pub fn core(&self) -> Core {
        self.core
    }

    /// The machine the slot is holding. Read by the link path, which has to
    /// know whether two cores are being paired or one is being played by two
    /// pads.
    pub fn platform(&self) -> Platform {
        self.platform
    }

    /// Track the MENU press behind the "keep holding to leave" prompt.
    ///
    /// Armed only in game, and only when leaving is actually possible: on a
    /// card holding a single cart the eject is refused, so a progress bar
    /// there would be a promise the app cannot keep. The SELECT+MENU chord
    /// never arms either — that press was spent on the link screen before it
    /// could become a hold.
    fn track_hold_exit(&mut self, action: Action) {
        match action {
            Action::QuickMenu
                if matches!(self.phase, Phase::Playing { .. })
                    && !self.single_cart()
                    && !self.game_menu_open() =>
            {
                self.hold_exit = Some(self.now());
            }
            Action::MenuUp | Action::Eject => self.hold_exit = None,
            _ => {}
        }
    }

    /// How far into a held MENU the exit prompt is, once it is worth showing.
    ///
    /// `None` before the grace window — a plain tap must never flash the
    /// prompt — and outside the game or under a modal. The number is 0..=1
    /// across the hold that is left after the grace, i.e. the time the player
    /// still has to keep holding. The bar is drawn from this; the exit itself
    /// stays the gesture layer's `Eject` at one second.
    pub fn hold_exit(&self) -> Option<f32> {
        if !matches!(self.phase, Phase::Playing { .. })
            || self.power_menu.is_some()
            || self.upgrade_ui.is_some()
            || self.game_menu_open()
            || self.shutting_down()
        {
            return None;
        }
        let held = self.now().saturating_sub(self.hold_exit?);
        let span = slot_input::MENU_HOLD_MS
            .saturating_sub(HOLD_PROMPT_MS)
            .max(1);
        if held < HOLD_PROMPT_MS || span == 0 {
            return None;
        }
        Some(((held - HOLD_PROMPT_MS) as f32 / span as f32).min(1.0))
    }

    pub fn link_reload_done(&mut self) {
        let Some(reload) = self.reload.take() else {
            return;
        };
        if reload.fallback {
            self.link_choices.insert(reload.stem, reload.from);
            self.close_game_menu();
            return self.refuse();
        }
        if reload.cancelled {
            return self.close_game_menu();
        }
        let since = match self.game_menu {
            Some(GameMenu::Working { since, .. }) => since,
            _ => self.now(),
        };
        self.start_link_from(
            LinkStarter::spawn(reload.role.role(), link_port()),
            reload.role.client_id(),
            since,
        );
    }

    pub fn link_reload_failed(&mut self) {
        let Some(mut reload) = self.reload.take() else {
            return;
        };
        if !reload.fallback {
            self.link_reload = Some((reload.stem.clone(), reload.from_serial));
            reload.fallback = true;
            self.reload = Some(reload);
            return;
        }
        self.link_choices.insert(reload.stem, reload.from);
        self.refuse_seated();
    }

    fn open_cheats(&mut self) {
        if self.link_active() {
            self.cheat_rows.clear();
            self.cheat_key.clear();
            // The UI clears its rows here; push an empty code list so a core
            // that still has the old codes applied is cleared as well.
            self.cheat_pending = Some(Vec::new());
            self.utility = Some((1, 0));
            return;
        }
        let Some(stem)=self.seated().map(str::to_string) else {return};
        let key=format!("{}/{}/{}",self.platform.dir_name(),self.core.as_str(),stem);
        if self.cheat_key!=key {
            let root = self.root().map(Path::to_path_buf);
            let cart = self.seated_cart().cloned();
            let path = root.as_deref().zip(cart.as_ref()).and_then(|(root, cart)| {
                slot_store::cart_meta::cheat_path(root, cart, self.core.as_str())
            });
            let text = path.and_then(|path| std::fs::read_to_string(path).ok()).unwrap_or_default();
            self.cheat_rows=slot_store::cheats::parse(&text); self.cheat_key=key;
        }
        self.utility=Some((1,0));
    }
    fn playing_cart(&self) -> Option<&Cart> {
        let stem = self.state.cart.as_deref()?;
        let platform = self.state.cart_platform?;
        self.carts()
            .find(|cart| cart.platform == platform && cart.stem == stem)
    }

    fn game_menu_rows(&self) -> Vec<GameMenuRow> {
        GameMenuRow::ALL.to_vec()
    }

    /// The game menu lists all eight rows on one page; every other utility
    /// page keeps the six-row paging used by the shelf and link screens.
    pub fn utility_rows_per_page(&self) -> usize {
        match self.utility {
            Some((0, _)) => 7,
            Some((ACHIEVEMENTS_PAGE, _)) => 5,
            _ => 6,
        }
    }

    /// How a game shortcut is currently bound, including a user's remapping.
    fn shortcut_text(&self, shortcut: Shortcut) -> &'static str {
        let lang = self.language;
        self.shortcut_value(shortcut)
            .map(|value| value.text(self.language))
            .unwrap_or(slot_i18n::t(lang, "device.app.common.none"))
    }

    /// The in-game shortcut page.  Only controls that act on a running game
    /// are listed, and every remappable row reads the live binding instead of
    /// the factory text in `navigation::HELP`.
    fn game_help_rows(&self) -> Vec<String> {
        let lang = self.language;
        let mut rows = vec![
            slot_i18n::t(lang, "device.app.help.game_menu").to_string(),
            slot_i18n::t(lang, "device.app.help.exit").to_string(),
            slot_i18n::t(lang, "device.app.help.link").to_string(),
            slot_i18n::t(lang, "device.app.help.album").to_string(),
            slot_i18n::t(lang, "device.app.help.cheats").to_string(),
            slot_i18n::t_args(lang, "device.app.help.state_save", &[("keys", self.shortcut_text(Shortcut::SaveState))]),
            slot_i18n::t_args(lang, "device.app.help.state_load", &[("keys", self.shortcut_text(Shortcut::LoadState))]),
            slot_i18n::t_args(lang, "device.app.help.rewind", &[("keys", self.shortcut_text(Shortcut::Rewind))]),
            slot_i18n::t_args(
                lang,
                "device.app.help.fast_forward",
                &[("keys", self.shortcut_text(Shortcut::FastForward))],
            ),
            slot_i18n::t_args(lang, "device.app.help.brightness_up", &[("keys", self.shortcut_text(Shortcut::BrightnessUp))]),
            slot_i18n::t_args(lang, "device.app.help.brightness_down", &[("keys", self.shortcut_text(Shortcut::BrightnessDown))]),
            slot_i18n::t_args(
                lang,
                "device.app.help.blue_down",
                &[("keys", self.shortcut_text(Shortcut::BlueLightDown))],
            ),
            slot_i18n::t_args(
                lang,
                "device.app.help.blue_up",
                &[("keys", self.shortcut_text(Shortcut::BlueLightUp))],
            ),
            slot_i18n::t_args(
                lang,
                "device.app.help.colour",
                &[("keys", self.shortcut_text(Shortcut::ColorCorrection))],
            ),
            slot_i18n::t_args(
                lang,
                "device.app.help.palette_back",
                &[("keys", self.shortcut_text(Shortcut::PaletteBack))],
            ),
            slot_i18n::t_args(
                lang,
                "device.app.help.palette_next",
                &[("keys", self.shortcut_text(Shortcut::PaletteNext))],
            ),
            slot_i18n::t_args(
                lang,
                "device.app.help.shader_next",
                &[("keys", self.shortcut_text(Shortcut::ShaderNext))],
            ),
            slot_i18n::t_args(
                lang,
                "device.app.help.shader_back",
                &[("keys", self.shortcut_text(Shortcut::ShaderBack))],
            ),
        ];
        rows.push(slot_i18n::t(lang, "device.app.help.turbo").to_string());
        rows.push(slot_i18n::t(lang, "device.app.help.gb_video").to_string());
        rows.push(slot_i18n::t(lang, "device.app.help.sfc_video").to_string());
        rows.push(slot_i18n::t(lang, "device.app.help.md_video").to_string());
        rows.push(slot_i18n::t(lang, "device.app.help.volume").to_string());
        rows.push(slot_i18n::t(lang, "device.app.help.chord").to_string());
        rows
    }

    pub fn guide_open(&self) -> bool {
        self.guide.is_some()
    }

    pub fn guide_frame(&self) -> Option<GuideFrame> {
        let guide = self.guide.as_ref()?;
        Some(GuideFrame {
            title: guide.title.clone(),
            lines: guide.window(),
            image: guide.image(),
            section: guide.page,
            page: guide.page_number(),
            pages: guide.page_count(),
            scroll: guide.scroll,
            max_scroll: guide.max_scroll(),
        })
    }

    fn show_no_guide(&mut self) {
        self.utility = Some((GUIDE_MISSING, 3));
    }

    fn open_guide(&mut self) {
        let Some(cart) = self.playing_cart().cloned() else {
            return self.refuse();
        };
        let Some(root) = self.root.clone() else {
            return self.refuse();
        };
        let Some(path) = slot_store::cart_meta::guide_path(&root, &cart) else {
            self.show_no_guide();
            return;
        };
        let bytes = match std::fs::read(&path) {
            Ok(bytes) if bytes.len() <= crate::epub::MAX_BYTES => bytes,
            _ => {
                self.show_no_guide();
                return;
            }
        };
        let is_epub = path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("epub"))
            || crate::epub::is_epub(&bytes);
        let pages = if is_epub {
            match crate::epub::extract_blocks(&bytes) {
                Ok(blocks) => guide_epub_pages(blocks, self.language),
                Err(error) => {
                    eprintln!("slot: EPUB guide {}: {error}", path.display());
                    self.show_no_guide();
                    return;
                }
            }
        } else {
            guide_text_page(&decode_guide_text(&bytes)).into_iter().collect()
        };
        if pages.is_empty() {
            self.show_no_guide();
            return;
        }
        let title = if cart.title.is_empty() {
            cart.stem.clone()
        } else {
            cart.title.clone()
        };
        let mut guide = GuideView {
            title,
            pages,
            page: 0,
            scroll: 0,
            held: None,
        };
        // Resume where this game was left.  The position is written on close,
        // and a shorter guide (or a replaced one) clamps instead of overrunning.
        let saved = slot_store::cart_meta::read(&root, cart.platform, &cart.rom, &cart.stem)
            .and_then(|meta| meta.extra.get(GUIDE_PAGE_KEY).cloned());
        match saved {
            Some(serde_json::Value::Object(saved)) => {
                let page = saved.get("page").and_then(|page| page.as_u64()).unwrap_or(0);
                let scroll = saved.get("scroll").and_then(|scroll| scroll.as_u64()).unwrap_or(0);
                guide.seek(page as usize, scroll as usize);
            }
            Some(serde_json::Value::Number(number)) => {
                if let Some(screen) = number.as_u64() {
                    guide.seek_screen(screen as usize);
                }
            }
            _ => {}
        }
        self.utility = None;
        self.guide = Some(guide);
    }

    /// Write the reader's position into this game's card metadata.  One small
    /// row per close, never per turn, so the card is not written while reading.
    fn save_guide_position(&mut self, page: usize, scroll: usize) {
        let (Some(cart), Some(root)) = (self.playing_cart().cloned(), self.root.clone()) else {
            return;
        };
        let _ = slot_store::cart_meta::update(&root, &cart, |meta| {
            meta.extra.insert(
                GUIDE_PAGE_KEY.to_string(),
                serde_json::json!({"page": page, "scroll": scroll}),
            );
        });
    }

    fn guide_input(&mut self, action: Action) {
        let now = self.now();
        let Some(guide) = &mut self.guide else {
            return;
        };
        match action {
            Action::GbaDown(Btn::B) | Action::GameMenu | Action::QuickMenu => {
                let (page, scroll) = (guide.page, guide.scroll);
                self.guide = None;
                self.utility = Some((0, 0));
                self.save_guide_position(page, scroll);
            }
            // Start jumps back to the first line without losing the bookmark:
            // closing now stores the top, exactly like reading it again from
            // the beginning.
            Action::GbaDown(Btn::Start) => {
                guide.release();
                guide.to_top();
            }
            Action::GbaDown(Btn::Down) => {
                guide.release();
                guide.scroll_by(1);
                guide.hold(1, now);
            }
            Action::GbaDown(Btn::Up) => {
                guide.release();
                guide.scroll_by(-1);
                guide.hold(-1, now);
            }
            Action::GbaUp(Btn::Down) | Action::GbaUp(Btn::Up) => guide.release(),
            // Only the shoulder buttons turn pages: the D-pad is the slow
            // scroll and must never jump a screen.
            Action::GbaDown(Btn::L1) => {
                guide.release();
                guide.turn(false);
            }
            Action::GbaDown(Btn::R1) => {
                guide.release();
                guide.turn(true);
            }
            _ => guide.release(),
        }
    }

    /// Run the D-pad auto-repeat.  Called from the frame timers, not from
    /// input, so a held key keeps scrolling while the face is being rebuilt.
    fn guide_tick(&mut self) {
        let now = self.now();
        if let Some(guide) = &mut self.guide {
            guide.tick(now);
        }
    }

    fn utility_input(&mut self, action: Action) {
        let Some((kind, index)) = self.utility else {
            return;
        };
        if kind == ROOM_PANEL {
            match action {
                Action::GbaDown(Btn::Up) => {
                    self.room_selected = if self.room_selected >= 2 {
                        self.room_selected - 2
                    } else {
                        self.room_selected + 2
                    };
                }
                Action::GbaDown(Btn::Down) => {
                    self.room_selected = if self.room_selected < 2 {
                        self.room_selected + 2
                    } else {
                        self.room_selected - 2
                    };
                }
                Action::GbaDown(Btn::Left) => {
                    if self.room_selected % 2 == 1 {
                        self.room_selected -= 1;
                    }
                }
                Action::GbaDown(Btn::Right) => {
                    if self.room_selected % 2 == 0 {
                        self.room_selected += 1;
                    }
                }
                Action::GbaDown(Btn::Y) => self.room_kick_selected(),
                Action::GbaDown(Btn::A) if self.link_client_id() == Some(0) => {
                    self.start_room();
                }
                Action::GbaDown(Btn::A) if self.link_client_id().is_some() => {
                    if self.room_host_differs() {
                        self.room_follow_host();
                    } else {
                        self.set_room_ready();
                    }
                }
                Action::Eject => {
                    self.utility = None;
                    self.eject();
                }
                Action::GbaDown(Btn::B) | Action::GameMenu | Action::QuickMenu | Action::Polaroids => {
                    self.utility = None;
                }
                _ => {}
            }
            return;
        }
        if kind == SHORTCUT_CAPTURE {
            self.capture_shortcut_input(action);
            return;
        }
        if kind == SHORTCUT_CONFIRM {
            self.confirm_shortcut_input(action);
            return;
        }
        if kind == CONTROL_CAPTURE {
            self.capture_control_input(action);
            return;
        }
        if kind == CONTROL_CONFIRM {
            self.confirm_control_input(action);
            return;
        }
        if kind == SHORTCUT_CLEAR {
            match action {
                Action::GbaDown(Btn::A) => self.confirm_clear_shortcut(),
                Action::GbaDown(Btn::B) | Action::QuickMenu | Action::Polaroids => {
                    self.cancel_shortcut_capture()
                }
                _ => {}
            }
            return;
        }
        if action == Action::Eject && matches!(self.phase, Phase::Playing { .. }) {
            self.utility = None;
            self.eject();
            return;
        }
        if matches!(
            action,
            Action::GbaDown(Btn::B) | Action::QuickMenu | Action::Polaroids
        ) {
            // Leaving the join question with B is a "no", not a dismissal:
            // the session is waiting for an answer either way.
            match kind {
                4 => {
                    self.ask_declined();
                    return;
                }
                _ => {}
            }
            self.utility = if kind == 1
                || ((kind == 2
                    || kind == GAME_HELP
                    || kind == GUIDE_MISSING
                    || kind == ACHIEVEMENTS_PAGE)
                    && matches!(self.phase, Phase::Playing { .. }))
            {
                Some((0, 0))
            } else {
                None
            };
            return;
        }
        if self.utility_is_notice() {
            // A notice has nothing to choose: any of the usual dismiss keys
            // closes it, and the cursor never moves.
            if matches!(
                action,
                Action::GbaDown(Btn::A)
                    | Action::GbaDown(Btn::B)
                    | Action::GameMenu
                    | Action::QuickMenu
            ) {
                match kind {
                    5 => self.close_cart_transfer(),
                    _ => self.utility = Some((0, 0)),
                }
            }
            return;
        }
        let count = match kind {
            0 => self.game_menu_rows().len(),
            ACHIEVEMENTS_PAGE => self
                .game_ach_rows
                .as_ref()
                .map_or(crate::achievements::ACHIEVEMENTS.len(), Vec::len)
                .max(1),
            1 => self.cheat_rows.len().max(1),
            2 => slot_ui::navigation::help(self.language).len(),
            3 => self.link_admin().0.len().max(1),
            4 => 2,
            GAME_HELP => self.game_help_rows().len().max(1),
            GUIDE_MISSING => 4,
            14 => 2,
            _ => return,
        };
        if kind == 14
            && matches!(
                action,
                Action::GbaDown(Btn::B) | Action::GameMenu | Action::QuickMenu
            )
        {
            self.utility = None;
            return;
        }
        let page = self.utility_rows_per_page();
        let next = match action {
            Action::GbaDown(Btn::Up) => (index + count - 1) % count,
            Action::GbaDown(Btn::Down) => (index + 1) % count,
            Action::GbaDown(Btn::Left) if count > page => index.saturating_sub(page),
            Action::GbaDown(Btn::Right) if count > page => (index + page).min(count - 1),
            Action::GbaDown(Btn::Left) => index,
            Action::GbaDown(Btn::Right) => index,
            Action::GbaDown(Btn::A) => {
                self.utility_press(kind, index, count);
                return;
            }
            _ => index,
        };
        self.utility = Some((kind, next.min(count - 1)));
    }

    /// A on the open utility panel, for the kinds that own a page.
    fn utility_press(&mut self, kind: u8, index: usize, count: usize) {
        let index = index.min(count.saturating_sub(1));
        match kind {
            0 => match self.game_menu_rows().get(index) {
                Some(GameMenuRow::Album) => {
                    self.utility = None;
                    self.open_polaroids();
                }
                Some(GameMenuRow::Cheats) => self.open_cheats(),
                Some(GameMenuRow::Guide) => self.open_guide(),
                Some(GameMenuRow::Shortcuts) => self.utility = Some((GAME_HELP, 0)),
                Some(GameMenuRow::Link) => self.open_link_from_menu(),
                Some(GameMenuRow::Restart) => {
                    self.utility = None;
                    self.restart_game();
                }
                Some(GameMenuRow::Exit) => {
                    self.utility = None;
                    // The same path as holding MENU for a second: flush the
                    // battery save and the resume state first, then eject. A
                    // slip here costs a trip to the shelf, not the run — the
                    // cart is one A press from resuming.
                    self.eject();
                }
                None => self.utility = None,
            },
            1 => {
                if self.link_active() || self.cheat_rows.is_empty() {
                    return;
                }
                if self.core == Core::Gpsp
                    && self.cheat_rows.iter().filter(|c| c.enabled).count() >= 20
                    && self.cheat_rows.get(index).is_some_and(|c| !c.enabled)
                {
                    self.refuse();
                    return;
                }
                let Some(was_on) = self.cheat_rows.get(index).map(|cheat| cheat.enabled) else {
                    return;
                };
                if let Some(row) = self.cheat_rows.get_mut(index) {
                    row.enabled = !row.enabled;
                    self.cheat_pending = Some(
                        self.cheat_rows
                            .iter()
                            .filter(|c| c.enabled)
                            .map(|c| c.code.clone())
                            .collect(),
                    );
                }
                if !was_on {
                    // 金手指已经写进内存：这一局不再发成就。说一声，别悄悄吞掉。
                    self.cheats_used = true;
                    self.hud.toast(Toast::CheatsNoAchievements, self.now());
                }
            }
            3 => self.link_admin_press(index),
            14 => {
                let band = if index == 0 {
                    linkcfg::LinkBand::FiveGhz
                } else {
                    linkcfg::LinkBand::TwoPointFourGhz
                };
                self.set_link_band(band);
            }
            ACHIEVEMENTS_PAGE => {
                if let Some(rule) = self
                    .game_ach_rules
                    .as_ref()
                    .and_then(|rules| rules.get(index))
                {
                    self.say_notice(rule.title.clone(), rule.description.clone());
                }
            }
            GUIDE_MISSING => self.utility = Some((0, 0)),
            4 => {
                if index == 0 {
                    self.accept_follow();
                } else {
                    self.ask_declined();
                }
            }
            _ => {}
        }
    }

    /// The join question and the missing-cart question both expire the way a
    /// conflict popup does: the peer has been waiting, so no answer is a no.
    fn poll_follow_ask(&mut self) {
        let Some(ask) = &self.follow_ask else {
            return;
        };
        if self.now().saturating_sub(ask.since) >= FOLLOW_ASK_MS {
            self.ask_declined();
        }
    }
    /// The link page's live rows, and what pressing each one does.
    ///
    /// Everything the page says is a part of the session: who leads, who the
    /// other device is, and what each side is playing right now. The rows that
    /// act appear only while they can act, so A never lands on a dead option.
    fn link_admin(&self) -> (Vec<String>, Vec<LinkAdminRow>) {
        let lang = self.language;
        let mut rows = Vec::new();
        let mut kinds = Vec::new();
        let linked = self.link_active();
        let host = self.link_client_id() == Some(0);
        let peer = self.link_peer().map(str::to_string);
        let capacity = self.link_capacity;
        let peers = self.room_peers().to_vec();
        let own = if matches!(self.phase, Phase::Playing { .. }) {
            self.seated_cart().map(|cart| cart.stem.clone())
        } else {
            None
        };
        rows.push(match (linked, host) {
            (false, _) => slot_i18n::t(lang, "device.app.link.status_off").to_string(),
            (true, true) if capacity.is_four() => slot_i18n::t_args(
                lang,
                "device.app.link.room_status",
                &[("n", (peers.len() + 1).to_string().as_str())],
            ),
            (true, true) => peer
                .map(|peer| slot_i18n::t_args(lang, "device.app.link.host_peer", &[("peer", peer.as_str())]))
                .unwrap_or_else(|| slot_i18n::t(lang, "device.app.link.host_waiting").to_string()),
            (true, false) if capacity.is_four() => slot_i18n::t_args(
                lang,
                "device.app.link.room_you",
                &[("seat", self.link_client_id().unwrap_or(1).to_string().as_str())],
            ),
            (true, false) => peer
                .map(|peer| slot_i18n::t_args(lang, "device.app.link.joiner_host", &[("peer", peer.as_str())]))
                .unwrap_or_else(|| slot_i18n::t(lang, "device.app.link.joiner_waiting").to_string()),
        });
        kinds.push(LinkAdminRow::Status);
        if linked && capacity.is_four() && host {
            for seat in 1..4u8 {
                let row = peers
                    .iter()
                    .find(|peer| peer.seat == seat)
                    .map(|peer| {
                        let seat = seat.to_string();
                        peer.name.as_deref().map_or_else(
                            || slot_i18n::t_args(lang, "device.app.link.room_linked", &[("seat", seat.as_str())]),
                            |name| slot_i18n::t_args(lang, "device.app.link.room_seat", &[("seat", seat.as_str()), ("name", name)]),
                        )
                    })
                    .unwrap_or_else(|| {
                        slot_i18n::t_args(
                            lang,
                            "device.app.link.room_empty",
                            &[("seat", seat.to_string().as_str())],
                        )
                    });
                rows.push(row);
                kinds.push(LinkAdminRow::Status);
            }
        }
        rows.push(own.as_deref().map_or_else(
            || slot_i18n::t(lang, "device.app.link.own_none").to_string(),
            |name| slot_i18n::t_args(lang, "device.app.link.own_game", &[("name", name)]),
        ));
        kinds.push(LinkAdminRow::ThisGame);
        if linked {
            let peer_game = self.link.as_ref().and_then(|s| s.peer_game.clone());
            rows.push(match &peer_game {
                Some(game) if !game.name.is_empty() => slot_i18n::t_args(lang, "device.app.link.peer_game", &[("name", game.name.as_str())]),
                _ => slot_i18n::t(lang, "device.app.link.peer_none").to_string(),
            });
            kinds.push(LinkAdminRow::PeerGame);
            // A netpacket link (gpSP) keeps the socket but cannot hand the
            // host's progress over: say so where the carts are chosen.
            if !self.cable_session() {
                rows.push(slot_i18n::t(lang, "device.app.link.gpsp").to_string());
                kinds.push(LinkAdminRow::Status);
                rows.push(slot_i18n::t(lang, "device.app.link.gpsp_hint").to_string());
                kinds.push(LinkAdminRow::Status);
                if self.core == Core::Armgba {
                    rows.push(slot_i18n::t(lang, "device.app.link.armgba_build").to_string());
                    kinds.push(LinkAdminRow::Status);
                }
            }
            // The joiner's door back into the host's game, after it declined
            // or after the host changed carts.
            if !host {
                if let Some(game) = &peer_game {
                    let already = own.as_deref().is_some_and(|own| own == game.name);
                    if !already {                        rows.push(slot_i18n::t_args(lang, "device.app.link.join_game", &[("name", game.name.as_str())]));
                        kinds.push(LinkAdminRow::Follow);
                    }
                }
            }
            if capacity.is_four() && host && !self.room_started && self.room_all_ready() {
                let ready = self.room_ready_count();
                rows.push(slot_i18n::t_args(
                    lang,
                    "device.app.link.room_start",
                    &[("n", ready.to_string().as_str())],
                ));
                kinds.push(LinkAdminRow::StartRoom);
            }
            rows.push(slot_i18n::t(lang, "device.app.link.disconnect").to_string());
            kinds.push(LinkAdminRow::Stop);
        } else {
            rows.push(slot_i18n::t(lang, "device.app.link.start").to_string());
            kinds.push(LinkAdminRow::Start);
        }
        rows.push(slot_i18n::t(lang, "device.app.common.back").to_string());
        kinds.push(LinkAdminRow::Back);
        (rows, kinds)
    }

    fn open_link_admin(&mut self) {
        self.utility = Some((3, 0));
    }

    fn link_admin_press(&mut self, index: usize) {
        let (_, kinds) = self.link_admin();
        match kinds.get(index) {
            Some(LinkAdminRow::Start) => {
                self.utility = None;
                self.open_game_menu();
            }
            Some(LinkAdminRow::Follow) => {
                let Some(peer) = self.link.as_ref().and_then(|s| s.peer_game.clone()) else {
                    return;
                };
                match self.app_find_follow(&peer) {
                    Some(stem) => {
                        let core = peer.core;
                        self.ask_follow(&peer.name, &stem, core)
                    }
                    None => {
                        crate::link_log::warn(format!(
                            "link: no local cart for {:?}",
                            peer.name
                        ));
                        self.hud.toast(Toast::NoLink, self.now());
                    }
                }
            }
            Some(LinkAdminRow::StartRoom) => {
                self.start_room();
                self.utility = None;
            }
            Some(LinkAdminRow::Stop) => {
                // Ask before dropping a peer: the page opens the same question
                // the chord used to.
                self.utility = None;
                self.link_popup = Some(LinkPopup::EndLink);
            }
            Some(LinkAdminRow::Back) => self.utility = None,
            _ => {}
        }
    }

    /// True when the open panel is a notice, not a list: nothing on it is
    /// selectable, because every key already does the same thing.
    pub fn utility_is_notice(&self) -> bool {
        let Some((kind, _)) = self.utility else {
            return false;
        };
        kind == GUIDE_MISSING
            || (kind == 5
                && self
                    .transfer
                    .as_ref()
                    .is_some_and(|t| t.stage == TransferStage::Failed))
    }

    pub fn utility_text(&self) -> Option<(String, Vec<String>, usize)> {
        if self.power_menu.is_some() || self.shutting_down() {
            return None;
        }
        let (kind, index) = self.utility?;
        let lang = self.language;
        Some(match kind {
            ROOM_PANEL => (
                slot_i18n::t(lang, "device.app.link.room_panel.title").into(),
                Vec::new(),
                0,
            ),
            14 => (
                slot_i18n::t(lang, "device.app.link_band.title").into(),
                vec![
                    slot_i18n::t(lang, "device.app.link_band.five").into(),
                    slot_i18n::t(lang, "device.app.link_band.two").into(),
                ],
                index.min(1),
            ),
            5 => {
                let (title, rows, _) = self.transfer_rows();
                let selected = index.min(rows.len().saturating_sub(1));
                (title, rows, selected)
            }
            6 => (
                slot_i18n::t(lang, "device.app.confirm.leave_transfer").into(),
                vec![slot_i18n::t(lang, "device.app.confirm.leave_transfer_yes").into(), slot_i18n::t(lang, "device.app.confirm.leave_transfer_no").into()],
                index.min(1),
            ),
            7 => {
                let (title, rows, _) = self.transfer_rows();
                let selected = index.min(rows.len().saturating_sub(1));
                (title, rows, selected)
            }
            TRANSFER_CONTENT => (
                slot_i18n::t(lang, "device.app.transfer.content").into(),
                Vec::new(),
                index.min(2),
            ),
            10 => {
                let title = self
                    .shelf()
                    .carts
                    .get(self.shelf().index)
                    .map(|cart| {
                        let name = slot_ui::label_text(cart);
                        slot_i18n::t_args(lang, "device.app.confirm.delete_named", &[("name", name.as_str())])
                    })
                    .unwrap_or_else(|| slot_i18n::t(lang, "device.app.confirm.delete_cart").into());
                (
                    title,
                    vec![slot_i18n::t(lang, "device.app.confirm.delete").into(), slot_i18n::t(lang, "device.app.common.cancel").into()],
                    index.min(1),
                )
            }
            0 => {
                let rows = self.game_menu_rows();
                (
                    slot_i18n::t(lang, "device.app.menu.title").into(),
                    rows.iter()
                        .map(|row| row.label(lang).to_string())
                        .collect(),
                    index.min(rows.len().saturating_sub(1)),
                )
            }
            3 => {
                let (rows, _) = self.link_admin();
                let selected = index.min(rows.len().saturating_sub(1));
                (slot_i18n::t(lang, "device.app.link.admin").into(), rows, selected)
            }
            4 => {
                let name = self.follow_name().unwrap_or_default().to_string();
                (
                    slot_i18n::t_args(lang, "device.app.link.host_started", &[("name", name.as_str())]),
                    vec![slot_i18n::t(lang, "device.app.link.join_cart").to_string(), slot_i18n::t(lang, "device.app.common.cancel").to_string()],
                    index.min(1),
                )
            }
            CONTROL_CAPTURE => {
                let Some(capture) = self.control_capture.as_ref() else {
                    return None;
                };
                let name = capture.row.label(lang);
                let picked = capture
                    .picked
                    .map(|binding| {
                        slot_i18n::t_args(
                            lang,
                            "device.app.menu.control_picked",
                            &[("key", Self::binding_label(binding).as_str())],
                        )
                        .to_string()
                    })
                    .unwrap_or_else(|| slot_i18n::t(lang, "device.app.menu.control_none").to_string());
                (
                    slot_i18n::t_args(lang, "device.app.menu.setting_name", &[("name", name)]),
                    vec![
                        slot_i18n::t(lang, "device.app.menu.control_pick").to_string(),
                        picked,
                        slot_i18n::t(lang, "device.app.menu.control_finish").to_string(),
                    ],
                    0,
                )
            }
            CONTROL_CONFIRM => {
                let Some(capture) = self.control_capture.as_ref() else {
                    return None;
                };
                let name = capture.row.label(lang);
                let key = capture
                    .picked
                    .map(Self::binding_label)
                    .unwrap_or_default();
                (
                    slot_i18n::t_args(
                        lang,
                        "device.app.confirm.control_set",
                        &[("name", name), ("key", key.as_str())],
                    ),
                    vec![
                        slot_i18n::t(lang, "device.app.confirm.control_yes").to_string(),
                        slot_i18n::t(lang, "device.app.common.cancel").to_string(),
                    ],
                    index.min(1),
                )
            }
            SHORTCUT_CAPTURE => {
                let name = self
                    .shortcut_capture
                    .and_then(Self::shortcut_row_of)
                    .map(|row| row.label(lang))
                    .unwrap_or(slot_i18n::t(lang, "device.app.menu.shortcut_capture"));
                // The staged key is shown, not applied: M confirms first.
                let picked = self
                    .shortcut_picked
                    .map(|binding| {
                        slot_i18n::t_args(
                            lang,
                            "device.app.menu.control_picked",
                            &[("key", Self::binding_label(binding).as_str())],
                        )
                        .to_string()
                    })
                    .unwrap_or_else(|| slot_i18n::t(lang, "device.app.menu.press_chord").to_string());
                (
                    slot_i18n::t_args(lang, "device.app.menu.setting_name", &[("name", name)]),
                    vec![
                        slot_i18n::t(lang, "device.app.menu.press_key").to_string(),
                        picked,
                        slot_i18n::t(lang, "device.app.menu.press_end").to_string(),
                    ],
                    0,
                )
            }
            SHORTCUT_CONFIRM => {
                let name = self
                    .shortcut_capture
                    .and_then(Self::shortcut_row_of)
                    .map(|row| row.label(lang))
                    .unwrap_or(slot_i18n::t(lang, "device.app.menu.shortcut_capture"));
                let key = self
                    .shortcut_picked
                    .map(Self::binding_label)
                    .unwrap_or_default();
                (
                    slot_i18n::t_args(
                        lang,
                        "device.app.confirm.shortcut_set",
                        &[("name", name), ("key", key.as_str())],
                    ),
                    vec![
                        slot_i18n::t(lang, "device.app.confirm.control_yes").to_string(),
                        slot_i18n::t(lang, "device.app.common.cancel").to_string(),
                    ],
                    index.min(1),
                )
            }
            SHORTCUT_CLEAR => (
                slot_i18n::t(lang, "device.app.confirm.unbind").to_string(),
                vec![
                    slot_i18n::t(lang, "device.app.confirm.unbind_yes").to_string(),
                    slot_i18n::t(lang, "device.app.common.cancel").to_string(),
                ],
                index.min(1),
            ),
            1 => {
                let rows = if self.link_active() {
                    vec![slot_i18n::t(lang, "device.app.link.no_cheats").into()]
                } else if self.cheat_rows.is_empty() {
                    vec![slot_i18n::t(lang, "device.app.cheats.none").into()]
                } else {
                    self.cheat_rows
                        .iter()
                        .map(|c| {
                            format!("[{}] {}", if c.enabled { slot_i18n::t(lang, "device.app.common.on") } else { slot_i18n::t(lang, "device.app.common.off") }, c.description)
                        })
                        .collect()
                };
                let selected = index.min(rows.len().saturating_sub(1));
                (
                    slot_i18n::t_args(
                        lang,
                        "device.app.cheats.title",
                        &[
                            ("serial", self.core.text()),
                            ("extra", if self.core == Core::Gpsp {
                                slot_i18n::t(lang, "device.app.cheats.limit")
                            } else {
                                ""
                            }),
                        ],
                    ),
                    rows,
                    selected,
                )
            }
            2 => (
                slot_i18n::t(lang, "device.app.menu.shortcuts").into(),
                slot_ui::navigation::help(lang)
                    .iter()
                    .map(|s| s.to_string())
                    .collect(),
                index,
            ),
            GAME_HELP => {
                let rows = self.game_help_rows();
                let selected = index.min(rows.len().saturating_sub(1));
                (slot_i18n::t(lang, "device.app.menu.keys_title").into(), rows, selected)
            }
            ACHIEVEMENTS_PAGE => {
                let rows = self
                    .game_ach_rows
                    .clone()
                    .unwrap_or_else(|| crate::achievements::rows(lang, &self.achievements, &self.ach_totals));
                let selected = index.min(rows.len().saturating_sub(1));
                (
                    slot_i18n::t(lang, "device.app.achievement.title").into(),
                    rows,
                    selected,
                )
            }
            GUIDE_MISSING => (
                slot_i18n::t(lang, "device.app.guide.none_title").into(),
                vec![
                    slot_i18n::t(lang, "device.app.guide.none_body").to_string(),
                    slot_i18n::t(lang, "device.app.guide.none_web").to_string(),
                    slot_i18n::t(lang, "device.app.guide.none_ai").to_string(),
                ],
                0,
            ),
            _ => return None,
        })
    }

    pub fn navigation_visible(&self) -> bool {
        matches!(self.phase, Phase::Shelf)
            && self.power_menu.is_none()
            && !self.shutting_down()
            && self.core_picker.is_none()
            && self.game_menu.is_none()
            // The intro page owns the whole screen; the shelf's navigation
            // title would otherwise print the game name in white on the paper.
            && self.game_intro.is_none()
    }
    pub fn rom_title(&self) -> Option<&str> {
        if !self.navigation_visible() || !self.state.show_rom_title {
            return None;
        }
        // The receiver's shelf selection is still the local cart, so the
        // navigation title would otherwise keep showing the wrong name while
        // the incoming card is on screen.
        if let Some(name) = self
            .transfer
            .as_ref()
            .and_then(|transfer| transfer.incoming.as_ref())
            .map(|offer| offer.name.as_str())
        {
            return Some(name);
        }
        self.selected_stem()
    }
    pub fn selected_stem(&self) -> Option<&str> {
        self.shelf()
            .carts
            .get(self.shelf().index)
            .map(|c| c.stem.as_str())
    }

    pub fn battery(&self) -> Option<Battery> {
        self.battery
    }

    pub fn poweroff(&mut self) {
        self.clear_run_marker();
        self.flush_playtime_now();
        self.stop_web();
        self.settle_saves();
        if let Some(power) = &mut self.power {
            power.poweroff();
        }
    }

    pub fn apply(&mut self, action: Action) {
        self.last_input_at = self.now();
        // START and SELECT presses are the ones that keep getting mixed up in
        // reports: name them in the log with the phase they landed in.
        if matches!(action, Action::GbaDown(Btn::Start) | Action::GbaDown(Btn::Select))
            && self.debug_logging()
        {
            eprintln!(
                "slot: input: {action:?} in {} at {:.1} ms",
                self.phase_name(),
                crate::boot_time::ms()
            );
        }
        // The browser can edit `Games/` while the Web service is still up on
        // the device.  Pick that up before the first shelf key, so folder mode
        // never has to wait for a reboot (or for the service to be stopped).
        if self
            .web
            .as_ref()
            .is_some_and(|web| web.take_library_changed())
        {
            self.refresh_library_after_web();
        }
        // A notice is not a dialog: the press that dismisses it still does its
        // usual job, so play never stalls behind the card.  Achievement notices
        // stay for their full five seconds; only SELECT closes them early.
        if matches!(action, Action::GbaDown(_) | Action::Insert) {
            match self.notice_kind() {
                Some(NoticeKind::Achievement) => {
                    if action == Action::GbaDown(Btn::Select) {
                        self.clear_notice();
                    }
                }
                _ => self.clear_notice(),
            }
        }
        self.track_hold_exit(action);
        if self.power_menu.is_some() {
            match action {
                Action::LidClose => return self.doze(),
                Action::LidOpen => return self.wake(),
                _ => return self.power_menu_input(action),
            }
        }
        if self.upgrade_ui.is_some() {
            return self.upgrade_input(action);
        }
        if self.game_intro.is_some() {
            // The intro overlay otherwise swallows the system keys because its
            // input branch returns for every unmatched action.  Keep lid and
            // power handling active here, as it is on the shelf.
            match action {
                Action::LidClose => {
                    self.game_intro = None;
                    self.cart_delete_confirm = false;
                    return self.doze();
                }
                Action::LidOpen => return self.wake(),
                Action::PowerPress => {
                    if self.link_active() {
                        self.link_popup = None;
                        self.end_link();
                        return;
                    }
                    self.woke_on_press = matches!(self.phase, Phase::Doze { .. });
                    if self.woke_on_press {
                        self.wake();
                    }
                    return self.flush_resume();
                }
                Action::PowerTap => return self.power_press(),
                Action::PowerHold => return self.open_power_menu(),
                Action::PowerOff => return,
                _ => {}
            }
            if self.cart_delete_confirm {
                return self.cart_delete_confirm_input(action);
            }
            if matches!(self.utility, Some((ACHIEVEMENTS_PAGE, _))) {
                return self.utility_input(action);
            }
            if matches!(self.utility, Some((10, _))) {
                return self.intro_delete_input(action);
            }
            let (armed, cancelling) = self
                .game_intro
                .as_ref()
                .map(|intro| (intro.armed, intro.cancel.is_some()))
                .unwrap_or((false, false));
            if !armed {
                // Holding still: only releasing B (or backing out) cancels the
                // preview; scrolling and deleting wait for the full beat.
                if !cancelling
                    && matches!(action, Action::GbaUp(Btn::B) | Action::QuickMenu)
                {
                    self.cancel_game_intro();
                }
                return;
            }
            let intro = self.game_intro.as_mut().expect("intro checked");
            let closing = intro.closing.is_some();
            match action {
                Action::GbaDown(Btn::Down) if !closing => {
                    intro.scroll = (intro.scroll + 1).min(intro.max_scroll);
                }
                Action::GbaDown(Btn::Up) if !closing => {
                    intro.scroll = intro.scroll.saturating_sub(1);
                }
                Action::GbaDown(Btn::Y) if !closing => {
                    // Y is the easier key to reach; achievements are the
                    // frequent read-only action.
                    self.open_game_achievements();
                }
                Action::GbaDown(Btn::X) if !closing => {
                    // X keeps the destructive action off the main button, and
                    // the confirmation opens on Cancel so a double-press cannot
                    // delete the cart.
                    self.utility = Some((10, DELETE_CONFIRM_CANCEL));
                }
                Action::GbaDown(Btn::B) | Action::QuickMenu => {
                    self.close_game_intro();
                }
                _ => {}
            }
            return;
        }
        if self.sync_insert.is_some() {
            return;
        }
        if action == Action::GbaDown(Btn::Select) {
            let blocked = self
                .folder_anim
                .as_ref()
                .is_some_and(|anim| matches!(anim.kind, FolderAnimKind::Enter | FolderAnimKind::Leave));
            if self.folder_hold_allowed() && !blocked {
                self.folder_hold_since = Some(self.now());
                self.folder_hold_fade = None;
            }
        }
        if action == Action::GbaUp(Btn::Select) {
            self.release_folder_hold();
        }
        // SELECT+START is a core repair / picker chord: it must never be
        // mistaken for the folder hold that happens to be in progress.
        if action == Action::GbaDown(Btn::Start) && self.folder_hold_since.is_some() {
            self.cancel_folder_hold();
        }
        if action == Action::GbaDown(Btn::Select) {
            self.select_held = true;
        }
        if action == Action::GbaUp(Btn::Select) {
            self.select_held = false;
        }
        if action == Action::GbaDown(Btn::Start) && self.select_held {
            let read_only = self.card_read_only
                || self
                    .power
                    .as_ref()
                    .is_some_and(|power| power.card_read_only());
            if read_only {
                self.begin_repair();
                return;
            }
        }
        if matches!(self.phase, Phase::Shelf) && self.core_picker.is_none() {
            let physical = match action {
                Action::GbaDown(btn) => Some(btn),
                Action::RewindStart => Some(Btn::L2),
                Action::FfStart => Some(Btn::R2),
                _ => None,
            };
            if let Some(button) = physical {
                if let Some(carousel) = self.carousel_action_for(button) {
                    match carousel {
                        CarouselAction::PreviousShelf => {
                            if self.folder_mode {
                                self.switch_folder_group(-1);
                            } else {
                                self.switch_shelf(-1);
                            }
                        }
                        CarouselAction::NextShelf => {
                            if self.folder_mode {
                                self.switch_folder_group(1);
                            } else {
                                self.switch_shelf(1);
                            }
                        }
                        CarouselAction::Favorite => self.toggle_favorite(),
                        CarouselAction::Favorites => self.jump_to_favorites(),
                    }
                    return;
                }
            }
        }
        match action {
            Action::LidClose => return self.doze(),
            Action::LidOpen => return self.wake(),
            Action::PowerPress => {                if self.link_active() {
                    self.link_popup = None;
                    self.end_link();
                    return;
                }
                self.woke_on_press = matches!(self.phase, Phase::Doze { .. });
                if self.woke_on_press {
                    self.wake();
                }
                return self.flush_resume();
            }
            Action::PowerTap => return self.power_press(),
            Action::PowerHold => return self.open_power_menu(),
            Action::PowerOff => return,
            _ => {}
        }
        if let Phase::SetClock {
            picker, from_menu, ..
        } = &mut self.phase
        {
            match action {
                Action::GbaDown(Btn::Left) | Action::ShelfLeft => picker.left(),
                Action::GbaDown(Btn::Right) | Action::ShelfRight => picker.right(),
                Action::GbaDown(Btn::Up) => picker.up(),
                Action::GbaDown(Btn::Down) => picker.down(),
                Action::GbaDown(Btn::A) | Action::Insert => self.confirm_clock(),
                Action::GbaDown(Btn::B) if *from_menu => {
                    self.phase = Phase::QuickMenu {
                        row: QuickRow::DateTime,
                    }
                }
                _ => {}
            }
            return;
        }
        // The shelf sync overlay owns the pad while it is up: only the keys its
        // current state handles get through (project book §6.4).
        if !matches!(self.shelf_sync, ShelfSync::Idle) {
            return self.shelf_sync_input(action);
        }
        if self.search_results.is_some() {
            return self.search_results_input(action);
        }
        if self.keyboard.is_some() {
            return self.keyboard_input(action);
        }
        if self.web_popup.is_some() {
            return self.web_popup_input(action);
        }
        if self.link_popup.is_some() {
            return self.link_popup_input(action);
        }
        if self.transfer.is_some()
            || matches!(self.utility, Some((5 | 6 | 7 | TRANSFER_CONTENT, _)))
        {
            return self.transfer_input(action);
        }
        if self.wifi_ui.is_some() {
            return self.wifi_input(action);
        }
        if self.sync_ui.is_some() {
            return self.sync_storage_input(action);
        }
        if self.mods_ui.is_some() {
            return self.mods_input(action);
        }
        if self.guide.is_some() {
            return self.guide_input(action);
        }
        if self.utility.is_some() {
            return self.utility_input(action);
        }
        if self.adjust(action) {
            return;
        }
        match action {
            Action::GbaUp(Btn::Left) => self.shelf_mut().release_left(),
            Action::GbaUp(Btn::Right) => self.shelf_mut().release_right(),
            _ => {}
        }
        if self.game_menu.is_some() {
            return self.game_menu_input(action);
        }
        let now = self.now();
        match self.phase {
            Phase::Shelf => match action {
                // 柜子上只认 L1/R1 翻架 + A 进入。←/→ 在这一屏没有动作（和机台
                // 主界面一致，切换只走肩键），其余键 no-op，免得把"开搜索/翻字母/
                // 换专辑"这些卡带架动作套到柜子上。
                _ if self.shelves[self.shelf_at].0.is_cabinet() => match action {
                    Action::GbaDown(Btn::L1) | Action::ShelfLeft => self.switch_shelf(-1),
                    Action::GbaDown(Btn::R1) | Action::ShelfRight => self.switch_shelf(1),
                    Action::GbaUp(Btn::A) | Action::Insert => {
                        if let Some(platform) = self.shelves[self.shelf_at].0.cabinet() {
                            self.enter_arcade(platform);
                        }
                    }
                    _ => {}
                },
                Action::GbaDown(Btn::Start) if self.core_picker.is_none() => {
                    self.open_core_picker()
                }
                _ if self.core_picker.is_some() => self.core_picker_input(action),
                Action::GbaDown(Btn::B) if self.game_intro.is_none() => {
                    self.shelf_mut().release_hold();
                    self.play_held = None;
                    if matches!(self.shelf_sync, ShelfSync::Idle) {
                        self.open_game_intro();
                    }
                }
                Action::GbaDown(Btn::X) => {
                    self.shelf_mut().release_hold();
                    self.play_held = None;
                    self.open_game_search();
                }
                Action::GbaDown(Btn::Up) => self.jump_letter(-1),
                Action::GbaDown(Btn::Down) => self.jump_letter(1),
                Action::ShelfLeft | Action::GbaDown(Btn::Left) => self.shelf_mut().hold_left(now),
                Action::ShelfRight | Action::GbaDown(Btn::Right) => {
                    self.shelf_mut().hold_right(now)
                }
                Action::QuickMenu => self.open_quick_menu(),
                Action::GbaDown(Btn::A) => self.play_held = Some(now),
                Action::GbaUp(Btn::A) => {
                    if self.play_held.take().is_some() {
                        self.insert(false);
                    }
                }
                Action::Insert => self.insert(false),
                Action::FfStart if !self.link_active() => self.toggle_favorite(),

                Action::GbaDown(Btn::Y) => self.start_sync_hold(),
                Action::GbaDown(Btn::L1) => {
                    if self.folder_mode {
                        self.switch_folder_group(-1);
                    } else {
                        self.switch_shelf(-1);
                    }
                }
                Action::GbaDown(Btn::R1) => {
                    if self.folder_mode {
                        self.switch_folder_group(1);
                    } else {
                        self.switch_shelf(1);
                    }
                }
                _ => {}
            },
            // 主界面：所有键都在这里消化，绝不落到书架的翻架/启动/返回分支。
            Phase::Arcade { .. } => self.arcade_input(action),
            // 服务门：同样全部吞掉，不穿透。
            Phase::Service { .. } => self.service_input(action),
            Phase::Inserting { .. } if action == Action::Eject => self.eject(),
            Phase::Playing { .. } => match action {
                // START belongs to the game while one runs: the cabinet's service
                // door is only on the cabinet screen.  It used to answer with the
                // arcade-only 「设备运行中不能开门」 toast, which read as a mystery
                // popup in a card game.
                Action::GbaDown(Btn::L1) if self.shoulders_change_picture() => {
                    self.set_picture(VideoMode::Stretch)
                }
                Action::GbaDown(Btn::R1) if self.shoulders_change_picture() => {
                    self.set_picture(VideoMode::Actual)
                }
                Action::GbaDown(Btn::L2) if self.display_chord() => {
                    self.set_picture(VideoMode::Stretch)
                }
                Action::GbaDown(Btn::R2) if self.display_chord() => {
                    self.set_picture(VideoMode::Actual)
                }
                Action::Eject => self.eject(),
                Action::QuickMenu => {
                    self.utility=Some((0,0));
                }
                Action::GameMenu => self.game_menu_shortcut(),
                Action::Polaroids => self.open_polaroids(),
                Action::SaveState => self.save_state(),
                Action::LoadState => self.load_newest(),
                Action::RewindStart if !self.may_rewind() => self.refuse(),
                Action::FfStart if !self.may_fast_forward() => self.refuse(),
                _ => {}
            },
            Phase::Polaroids { .. } => match action {
                Action::ShelfLeft | Action::GbaDown(Btn::Left) => self.flick(Polaroids::left),
                Action::ShelfRight | Action::GbaDown(Btn::Right) => self.flick(Polaroids::right),
                Action::GbaDown(Btn::A) => self.load_selected(),
                Action::GbaDown(Btn::B) | Action::Polaroids => self.close_polaroids(),
                Action::GbaDown(Btn::X) => self.undo(self.now()),
                Action::GbaDown(Btn::Y) => self.delete_selected(),
                _ => {}
            },
            Phase::About => self.about_input(action),
            Phase::QuickMenu { row } => self.quick_menu_input(row, action),
            _ => {}
        }
    }

    fn open_quick_menu(&mut self) {
        self.phase = Phase::QuickMenu {
            row: QuickRow::MAIN[0],
        };
    }

    /// About owns B/M (back), a short A (thanks list) and a long A (debug).
    fn about_input(&mut self, action: Action) {
        if self.about_page == slot_ui::AboutPage::Thanks {
            if matches!(action, Action::GbaDown(Btn::B) | Action::QuickMenu) {
                self.about_page = slot_ui::AboutPage::Main;
            }
            return;
        }
        match action {
            Action::GbaDown(Btn::A) => self.about_hold = Some(self.now()),
            Action::GbaUp(Btn::A) => {
                let Some(since) = self.about_hold.take() else {
                    return;
                };
                let now = self.now();
                if now.saturating_sub(since) >= ABOUT_DEBUG_HOLD_MS {
                    self.enable_debug_logs(now);
                } else {
                    self.about_page = slot_ui::AboutPage::Thanks;
                }
            }
            Action::GbaDown(Btn::B) | Action::QuickMenu => {
                self.about_hold = None;
                self.about_page = slot_ui::AboutPage::Main;
                self.phase = Phase::QuickMenu {
                    row: QuickRow::About,
                };
            }
            _ => {}
        }
    }

    /// Called every frame while A may be held on the About page.
    fn poll_about_hold(&mut self) {
        let Some(since) = self.about_hold else {
            return;
        };
        if !matches!(self.phase, Phase::About) || self.about_page != slot_ui::AboutPage::Main {
            self.about_hold = None;
            return;
        }
        let now = self.now();
        if now.saturating_sub(since) < ABOUT_DEBUG_HOLD_MS {
            return;
        }
        self.about_hold = None;
        self.enable_debug_logs(now);
    }

    fn enable_debug_logs(&mut self, now: Millis) {
        let Some(root) = self.root.as_deref() else {
            self.hud.toast(Toast::LogDebugFailed, now);
            return;
        };
        match linkcfg::write_log_level(root, linkcfg::LogLevel::Debug) {
            Ok(()) => self.hud.toast(Toast::LogDebug, now),
            Err(error) => {
                eprintln!("slot: about: could not set debug log level: {error}");
                self.hud.toast(Toast::LogDebugFailed, now);
            }
        }
    }

    pub fn about_page(&self) -> slot_ui::AboutPage {
        self.about_page
    }

    fn open_system_upgrade(&mut self) {
        let Some(root) = self.root.clone() else {
            self.hud.toast(Toast::UpgradeFailed, self.now());
            return;
        };
        if self.card_read_only
            || self.power.as_ref().is_some_and(|power| power.card_read_only())
        {
            self.hud.toast(Toast::UpgradeFailed, self.now());
            return;
        }
        match crate::upgrade::staged(&root) {
            Ok(Some(status)) => {
                self.upgrade_ui = Some(UpgradeUi {
                    target: status.target,
                    state: UpgradeUiState::Confirm,
                });
            }
            Ok(None) => self.hud.toast(Toast::UpgradeNoPackage, self.now()),
            Err(error) => {
                eprintln!("slot: system upgrade: {error}");
                self.hud.toast(Toast::UpgradeFailed, self.now());
            }
        }
    }

    fn upgrade_input(&mut self, action: Action) {
        let Some(ui) = self.upgrade_ui.as_mut() else {
            return;
        };
        match &ui.state {
            UpgradeUiState::Confirm => match action {
                Action::GbaDown(Btn::A) | Action::Insert => {
                    let Some(root) = self.root.clone() else {
                        return;
                    };
                    match crate::upgrade::apply(&root) {
                        Ok(()) => {
                            ui.state = UpgradeUiState::Applying;
                        }
                        Err(error) => {
                            eprintln!("slot: system upgrade: {error}");
                            ui.state = UpgradeUiState::Failed(error);
                        }
                    }
                }
                Action::GbaDown(Btn::B) | Action::QuickMenu => {
                    self.upgrade_ui = None;
                }
                _ => {}
            },
            UpgradeUiState::Applying | UpgradeUiState::Rebooting => {}
            UpgradeUiState::Failed(_) => match action {
                Action::GbaDown(Btn::A)
                | Action::GbaDown(Btn::B)
                | Action::Insert
                | Action::QuickMenu => self.upgrade_ui = None,
                _ => {}
            },
        }
    }

    pub fn upgrade_ui(&self) -> Option<ModChoiceUi> {
        let lang = self.language;
        let ui = self.upgrade_ui.as_ref()?;
        let (title, body, options) = match &ui.state {
            UpgradeUiState::Confirm => (
                slot_i18n::t(lang, "device.app.upgrade.title"),
                if ui.target == slot_ui::PROJECT_VERSION {
                    slot_i18n::t_args(
                        lang,
                        "device.app.upgrade.confirm_same",
                        &[("version", slot_ui::PROJECT_VERSION)],
                    )
                } else {
                    slot_i18n::t_args(
                        lang,
                        "device.app.upgrade.confirm",
                        &[
                            ("from", slot_ui::PROJECT_VERSION),
                            ("to", ui.target.to_string().as_str()),
                        ],
                    )
                },
                vec![slot_i18n::t(lang, "device.app.upgrade.start").to_string()],
            ),
            UpgradeUiState::Applying => (
                slot_i18n::t(lang, "device.app.upgrade.running_title"),
                slot_i18n::t(lang, "device.app.upgrade.running_body").to_string(),
                Vec::new(),
            ),
            UpgradeUiState::Rebooting => (
                slot_i18n::t(lang, "device.app.upgrade.done_title"),
                slot_i18n::t(lang, "device.app.upgrade.done_body").to_string(),
                Vec::new(),
            ),
            UpgradeUiState::Failed(error) => {
                let detail: String = error
                    .replace(['\n', '\r'], " ")
                    .chars()
                    .take(240)
                    .collect();
                (
                    slot_i18n::t(lang, "device.app.upgrade.failed_title"),
                    slot_i18n::t_args(
                        lang,
                        "device.app.upgrade.failed_body",
                        &[("detail", detail.as_str())],
                    ),
                    vec![slot_i18n::t(lang, "device.app.common.back").to_string()],
                )
            }
        };
        Some(ModChoiceUi {
            title: title.to_string(),
            body,
            options,
            selected: 0,
        })
    }

    fn quick_menu_input(&mut self, row: QuickRow, action: Action) {
        let row = match action {
            Action::GbaDown(Btn::Up) => row.up(),
            Action::GbaDown(Btn::Down) => row.down(),
            Action::GbaDown(Btn::Left) => return self.change_setting(row, false),
            Action::GbaDown(Btn::Right) => return self.change_setting(row, true),
            Action::GbaDown(Btn::A) => return self.open_quick_row(row),
            Action::GbaDown(Btn::B) | Action::QuickMenu => {
                let mut resumed_cabinet = false;
                self.phase = match row.parent() {
                    Some(row) => Phase::QuickMenu { row },
                    None => match self.arcade_paused.take() {
                        // Only return to a cabinet whose pack is still there.
                        Some(screen) if self.hosted.contains(&screen.platform) => {
                            resumed_cabinet = true;
                            Phase::Arcade { screen }
                        }
                        _ => Phase::Shelf,
                    },
                };
                if resumed_cabinet {
                    // 菜单里可能装了包、改了库：快照的下标按 set 名落回最新列表。
                    self.reseat_arcade();
                }
                return;
            }
            _ => return,
        };
        self.phase = Phase::QuickMenu { row };
    }

    fn open_cart_transfer(&mut self) {
        if !matches!(self.phase, Phase::Shelf | Phase::QuickMenu { .. }) {
            self.hud.toast(Toast::NoLink, self.now());
            return;
        }
        // Stay on the quick-menu page we came from: the matching screen is a
        // dialog, and B / 返回 must land back on that page instead of dropping
        // the player onto the shelf.  Picking 创建 / 加入 moves to the shelf
        // itself (`start_transfer_match`), which is where the room lives.
        if matches!(self.phase, Phase::QuickMenu { .. }) {
            self.utility = Some((5, 0));
            self.transfer = None;
            return;
        }
        self.phase = Phase::Shelf;
        self.transfer = None;
        self.utility = Some((5, 0));
    }

    fn transfer_rows(&self) -> (String, Vec<String>, usize) {
        let lang = self.language;
        let Some(transfer) = &self.transfer else {
            return (
                slot_i18n::t(lang, "device.app.transfer.title").into(),
                vec![slot_i18n::t(lang, "device.app.transfer.create").into(), slot_i18n::t(lang, "device.app.transfer.join").into(), slot_i18n::t(lang, "device.app.common.back").into()],
                0,
            );
        };
        match transfer.stage {
            TransferStage::Connecting => (
                format!(
                    "{} · {}",
                    slot_i18n::t(lang, "device.app.transfer.title"),
                    self.transfer_role_label(transfer.host)
                ),
                vec![slot_i18n::t(lang, "device.app.transfer.matching").into(), slot_i18n::t(lang, "device.app.common.cancel").into()],
                0,
            ),
            TransferStage::OfferSent => (
                slot_i18n::t(lang, "device.app.transfer.waiting_title").into(),
                vec![slot_i18n::t(lang, "device.app.transfer.waiting").into(), slot_i18n::t(lang, "device.app.common.cancel").into()],
                0,
            ),
            TransferStage::Incoming => {
                let offer = transfer.incoming.as_ref();
                let name = offer.map(|offer| offer.name.clone()).unwrap_or_default();
                let mode = offer.map(|offer| offer.mode).unwrap_or_default();
                let (title, first) = match mode {
                    TransferMode::SaveOnly => (
                        slot_i18n::t_args(
                            lang,
                            "device.app.transfer.confirm_save",
                            &[("name", name.as_str())],
                        ),
                        slot_i18n::t(lang, "device.app.transfer.confirm_save_detail").into(),
                    ),
                    TransferMode::All => (
                        slot_i18n::t_args(
                            lang,
                            "device.app.transfer.confirm_all",
                            &[("name", name.as_str())],
                        ),
                        slot_i18n::t(lang, "device.app.transfer.confirm_all_detail").into(),
                    ),
                    TransferMode::CartOnly => (
                        slot_i18n::t_args(lang, "device.app.confirm.receive", &[("name", name.as_str())]),
                        slot_i18n::t(lang, "device.app.confirm.receive_yes").into(),
                    ),
                };
                (
                    title,
                    vec![first, slot_i18n::t(lang, "device.app.common.cancel").into()],
                    0,
                )
            }
            TransferStage::IncomingPartial => {
                let name = transfer
                    .incoming
                    .as_ref()
                    .map(|offer| offer.name.clone())
                    .unwrap_or_default();
                let labels: Vec<&str> = transfer
                    .parts
                    .iter()
                    .copied()
                    .map(crate::cart_transfer::asset_label)
                    .collect();
                let fields = labels.join("、");
                (
                    slot_i18n::t_args(lang, "device.app.transfer.confirm_parts", &[("name", name.as_str())]),
                    vec![
                        slot_i18n::t_args(
                            lang,
                            "device.app.transfer.confirm_parts_detail",
                            &[("fields", fields.as_str())],
                        ),
                        slot_i18n::t(lang, "device.app.common.cancel").into(),
                    ],
                    0,
                )
            }
            TransferStage::Failed => (
                slot_i18n::t(lang, "device.app.transfer.failed").into(),
                vec![transfer.error.clone().unwrap_or_else(|| slot_i18n::t(lang, "device.app.common.unknown_error").into())],
                0,
            ),
            _ => (slot_i18n::t(lang, "device.app.transfer.title").into(), Vec::new(), 0),
        }
    }

    fn start_transfer_match(&mut self, host: bool) {
        if !self.ensure_wifi_for_match() {
            return;
        }
        self.wifi_activity_started();
        self.phase = Phase::Shelf;
        let mode = self.transfer_content();
        self.transfer = Some(Transfer::start(host, link_port(), self.link_network, mode));
        self.utility = Some((5, 0));
        self.hud.toast(Toast::CartTransferWaiting, self.now());
    }

    /// What the transfer room sends.  Persisted so the choice survives a
    /// restart; an unset line reads as 仅卡带, which is what older builds did.
    pub fn transfer_content(&self) -> TransferMode {
        TransferMode::from_code(self.state.transfer_content)
    }

    fn set_transfer_content(&mut self, mode: TransferMode) {
        self.state.transfer_content = mode.code();
        if let Some(transfer) = &mut self.transfer {
            transfer.set_mode(mode);
        }
        self.persist();
    }

    /// The content panel is open, with the row the cursor is on.
    pub fn transfer_content_menu(&self) -> Option<usize> {
        match self.utility {
            Some((TRANSFER_CONTENT, index)) => Some(index),
            _ => None,
        }
    }

    fn transfer_content_index(&self) -> usize {
        match self.transfer_content() {
            TransferMode::CartOnly => 0,
            TransferMode::SaveOnly => 1,
            TransferMode::All => 2,
        }
    }

    fn content_at(index: usize) -> TransferMode {
        match index {
            1 => TransferMode::SaveOnly,
            2 => TransferMode::All,
            _ => TransferMode::CartOnly,
        }
    }

    /// Close the content panel: back to the transfer room when one is open,
    /// otherwise back to the create/join menu it was opened from.
    fn return_from_content(&self) -> Option<(u8, usize)> {
        if self.transfer.is_some() {
            None
        } else {
            Some((5, 0))
        }
    }

    fn begin_transfer_insert(&mut self, stem: String) {
        self.transfer_insert_at = Some(self.now());
        self.transfer_insert_stem = Some(stem);
        self.transfer_seated = true;
        self.transfer_eject_at = None;
        self.transfer_docket_at = None;
        self.transfer_done_at = None;
    }

    fn begin_transfer_eject(&mut self) {
        self.begin_transfer_eject_after(0);
    }

    fn begin_transfer_eject_after(&mut self, hold: Millis) {
        if self.transfer_seated && self.transfer_eject_at.is_none() {
            let now = self.now();
            // Let the normal insert animation finish first.  The visible hold
            // starts once the card is actually seated, then the eject curve
            // takes over; duplicate detection often arrives during the insert.
            let seated_at = self
                .transfer_insert_at
                .map(|at| at.saturating_add((INSERT_S * 1000.0) as Millis))
                .filter(|at| *at > now)
                .unwrap_or(now);
            self.transfer_eject_at = Some(seated_at.saturating_add(hold));
            if hold == 0 {
                self.transfer_insert_at = None;
            }
        }
    }

    fn transfer_card_seat(&self) -> Option<f32> {
        if !self.transfer_seated {
            return None;
        }
        let now = self.now();
        if let Some(at) = self.transfer_eject_at {
            if now < at {
                // Still inserting or in the 1s duplicate hold.
                return Some(
                    self.transfer_insert_at
                        .map(|insert| {
                            (now.saturating_sub(insert) as f32 / (SEATED_AT * 1000.0))
                                .clamp(0.0, 1.0)
                        })
                        .unwrap_or(1.0),
                );
            }
            return Some(
                (1.0 - (now.saturating_sub(at) as f32 / (EJECT_S * 1000.0))).clamp(0.0, 1.0),
            );
        }
        if let Some(at) = self.transfer_insert_at {
            return Some(
                (now.saturating_sub(at) as f32 / (SEATED_AT * 1000.0)).clamp(0.0, 1.0),
            );
        }
        Some(1.0)
    }

    fn close_cart_transfer(&mut self) {
        if self.transfer_leaving_at.is_some() {
            return;
        }
        // A matched room keeps its header for one beat so it can lift back
        // out.  The quick menu / connecting panels have no header to animate,
        // so they close at once and the black veil covers the swap.
        let room = self
            .transfer
            .as_ref()
            .is_some_and(|transfer| transfer.stage == TransferStage::Shelf);
        if room && self.transfer_header_at.is_some() {
            self.utility = None;
            self.transfer_leaving_at = Some(self.now());
            return;
        }
        self.finish_cart_transfer_close();
    }

    fn finish_cart_transfer_close(&mut self) {
        if let Some(transfer) = &mut self.transfer {
            transfer.cancel();
        }
        self.transfer = None;
        self.utility = None;
        self.transfer_insert_at = None;
        self.transfer_insert_stem = None;
        self.transfer_seated = false;
        self.transfer_eject_at = None;
        self.transfer_progress_started = None;
        self.transfer_done_pending = false;
        self.transfer_docket_at = None;
        self.transfer_done_at = None;
        self.transfer_faces = None;
        self.transfer_blank_face = None;
        self.transfer_header_at = None;
        self.transfer_leaving_at = None;
        // A close that never left the quick menu returns to its page (the
        // matching screen's B / 返回); a room close still lands on the shelf.
        if !matches!(self.phase, Phase::QuickMenu { .. }) {
            self.phase = Phase::Shelf;
        }
        self.radio.ask(RadioJob::Down);
        self.radio.ask(RadioJob::Cool);
        self.wifi_activity_finished();
    }

    fn transfer_input(&mut self, action: Action) {
        // The header's exit slide owns the screen; ignore keys until it ends.
        if self.transfer_leaving_at.is_some() {
            return;
        }
        let Some((kind, index)) = self.utility else {
            // Matched shelf: A selects the cartridge to send, M asks before
            // leaving the transfer room.
            let Some(stage) = self.transfer.as_ref().map(|transfer| transfer.stage.clone()) else {
                return;
            };
            let now = self.now();
            match action {
                Action::QuickMenu | Action::GameMenu => {
                    self.utility = Some((6, 0));
                }
                // Y picks what this transfer carries.  Only the room allows
                // it: once an offer is out, the choice is already on the wire.
                Action::GbaDown(Btn::Y) if stage == TransferStage::Shelf => {
                    self.utility = Some((TRANSFER_CONTENT, self.transfer_content_index()));
                }
                Action::GbaUp(Btn::Left) => self.shelf_mut().release_left(),
                Action::GbaUp(Btn::Right) => self.shelf_mut().release_right(),
                Action::ShelfLeft | Action::GbaDown(Btn::Left)
                    if stage == TransferStage::Shelf =>
                {
                    self.shelf_mut().hold_left(now)
                }
                Action::ShelfRight | Action::GbaDown(Btn::Right)
                    if stage == TransferStage::Shelf =>
                {
                    self.shelf_mut().hold_right(now)
                }
                Action::GbaDown(Btn::L1) if stage == TransferStage::Shelf => {
                    self.switch_shelf(-1)
                }
                Action::GbaDown(Btn::R1) if stage == TransferStage::Shelf => {
                    self.switch_shelf(1)
                }
                Action::GbaDown(Btn::Up) if stage == TransferStage::Shelf => {
                    self.jump_letter(-1)
                }
                Action::GbaDown(Btn::Down) if stage == TransferStage::Shelf => {
                    self.jump_letter(1)
                }
                Action::GbaDown(Btn::A)
                    if stage == TransferStage::Shelf && matches!(self.phase, Phase::Shelf) =>
                {
                    let Some(root) = self.root.clone() else {
                        return;
                    };
                    let Some(cart) = self.shelf().carts.get(self.shelf().index).cloned() else {
                        return;
                    };
                    let hash = self.cart_hash(&cart.stem, &cart.rom);
                    let Some(transfer) = self.transfer.as_mut() else {
                        return;
                    };
                    match transfer.select(&root, &cart, hash) {
                        Ok(()) => {
                            self.begin_transfer_insert(cart.stem.clone());
                            self.utility = None;
                            self.hud.toast(Toast::CartTransferWaiting, self.now());
                        }
                        Err(error) => {
                            self.hud.toast(Toast::CartTransferFailed, self.now());
                            crate::link_log::warn(format!("transfer: {error}"));
                        }
                    }
                }
                Action::GbaDown(Btn::B) if stage == TransferStage::OfferSent => {
                    if let Some(transfer) = self.transfer.as_mut() {
                        transfer.cancel_offer();
                    }
                    self.begin_transfer_eject();
                    self.utility = None;
                }
                _ => {}
            }
            return;
        };
        match kind {
            5 => {
                let (rows, count) = if self.transfer.is_none() {
                    (3usize, 3usize)
                } else {
                    (2usize, 2usize)
                };
                let index = index.min(count.saturating_sub(1));
                match action {
                    Action::GbaDown(Btn::Up) => {
                        self.utility = Some((5, (index + rows - 1) % rows));
                    }
                    Action::GbaDown(Btn::Down) => {
                        self.utility = Some((5, (index + 1) % rows));
                    }
                    Action::GbaDown(Btn::A) => {
                        if self.transfer.is_none() {
                            match index {
                                0 => self.start_transfer_match(true),
                                1 => self.start_transfer_match(false),
                                _ => self.close_cart_transfer(),
                            }
                        } else if index == 1 {
                            self.close_cart_transfer();
                        }
                    }
                    Action::GbaDown(Btn::Select) => self.switch_link_network(),
                    Action::GbaDown(Btn::Y) if self.transfer.is_none() => {
                        self.utility = Some((TRANSFER_CONTENT, self.transfer_content_index()));
                    }
                    Action::GbaDown(Btn::B) => self.close_cart_transfer(),
                    Action::QuickMenu => {
                        if self.transfer.is_some() {
                            self.utility = Some((6, 0));
                        } else {
                            self.close_cart_transfer();
                        }
                    }
                    _ => {}
                }
            }
            6 => match action {
                Action::GbaDown(Btn::Up) | Action::GbaDown(Btn::Down) => {
                    self.utility = Some((6, 1 - index.min(1)));
                }
                Action::GbaDown(Btn::A) => {
                    if index.min(1) == 0 {
                        self.close_cart_transfer();
                    } else {
                        self.utility = match self.transfer.as_ref().map(|t| t.stage.clone()) {
                            Some(TransferStage::Incoming | TransferStage::IncomingPartial) => Some((7, 0)),
                            Some(TransferStage::OfferSent) | Some(TransferStage::Connecting) => {
                                Some((5, 0))
                            }
                            _ => None,
                        };
                    }
                }
                Action::GbaDown(Btn::B) | Action::QuickMenu => {
                    self.utility = match self.transfer.as_ref().map(|t| t.stage.clone()) {
                        Some(TransferStage::Incoming | TransferStage::IncomingPartial) => Some((7, 0)),
                        Some(TransferStage::OfferSent) | Some(TransferStage::Connecting) => {
                            Some((5, 0))
                        }
                        _ => None,
                    };
                }
                _ => {}
            },
            7 => match action {
                Action::GbaDown(Btn::Up) | Action::GbaDown(Btn::Down) => {
                    self.utility = Some((7, 1 - index.min(1)));
                }
                Action::GbaDown(Btn::A) => {
                    if index.min(1) == 0 {
                        let Some(root) = self.root.clone() else {
                            return;
                        };
                        let Some(transfer) = &mut self.transfer else {
                            return;
                        };
                        let accepted = if transfer.stage == TransferStage::IncomingPartial {
                            transfer.accept_parts(&root)
                        } else {
                            transfer.accept(&root)
                        };
                        match accepted {
                            Ok(()) => {
                                if let Some(name) = self
                                    .transfer
                                    .as_ref()
                                    .and_then(|transfer| transfer.incoming.as_ref())
                                    .map(|offer| offer.name.clone())
                                {
                                    self.begin_transfer_insert(name);
                                }
                                self.utility = None;
                                self.hud.toast(Toast::CartTransferReceiving, self.now());
                            }
                            Err(error) => {
                                transfer.error = Some(error);
                                transfer.stage = TransferStage::Failed;
                                self.utility = Some((5, 0));
                            }
                        }
                    } else if let Some(transfer) = &mut self.transfer {
                        transfer.reject();
                        self.utility = None;
                    }
                }
                Action::GbaDown(Btn::B) => {
                    if let Some(transfer) = &mut self.transfer {
                        transfer.reject();
                    }
                    self.utility = None;
                }
                Action::QuickMenu => self.utility = Some((6, 0)),
                _ => {}
            },
            TRANSFER_CONTENT => match action {
                Action::GbaDown(Btn::Up) => {
                    self.utility = Some((TRANSFER_CONTENT, (index + 2) % 3));
                }
                Action::GbaDown(Btn::Down) => {
                    self.utility = Some((TRANSFER_CONTENT, (index + 1) % 3));
                }
                Action::GbaDown(Btn::A) => {
                    self.set_transfer_content(Self::content_at(index.min(2)));
                    self.utility = self.return_from_content();
                }
                Action::GbaDown(Btn::B) | Action::GbaDown(Btn::Y) | Action::QuickMenu => {
                    self.utility = self.return_from_content();
                }
                _ => {}
            },
            _ => {}
        }
    }

    /// The receiver checks only the boot-time ROM-hash index.  It never walks
    /// the card or hashes the whole library during the handshake.
    fn cached_rom_cart(&self, platform: Platform, hash: Digest) -> Option<&Cart> {
        let root = self.root.as_deref();
        self.shelves
            .iter()
            .flat_map(|(_, shelf)| shelf.carts.iter())
            .filter(|cart| cart.platform == platform)
            .find(|cart| {
                self.rom_index
                    .hash(&cart.rom)
                    .or_else(|| self.rom_hashes.get(&cart.stem).copied())
                    .or_else(|| {
                        let root = root?;
                        let meta = slot_store::cart_meta::read(
                            root,
                            cart.platform,
                            &cart.rom,
                            &cart.stem,
                        )?;
                        if !slot_store::cart_meta::stamp_matches(root, &meta) {
                            return None;
                        }
                        meta.sha256
                            .as_deref()
                            .and_then(rom_id::digest_from_hex)
                    })
                    == Some(hash)
            })
    }

    fn finish_transfer_done(&mut self, now: Millis, received: bool) {
        let received_target = if received {
            self.transfer.as_ref().and_then(|transfer| {
                transfer.incoming.as_ref().map(|offer| {
                    (
                        offer.platform,
                        transfer
                            .target_stem()
                            .map(str::to_string)
                            .unwrap_or_else(|| offer.name.clone()),
                    )
                })
            })
        } else {
            None
        };
        if received {
            self.reload_shelves();
        }
        if let Some((platform, stem)) = received_target {
            // Keep the player on the page where the new cartridge just
            // landed, selected, instead of silently appending it to a
            // different platform shelf.
            self.transfer_insert_stem = Some(stem.clone());
            self.reveal_received_cart(platform, &stem);
        }
        self.transfer_done_pending = false;
        self.transfer_progress_started = None;
        if received {
            if let Some(path) = self.transfer.as_ref().and_then(|t| t.backups.first()) {
                // A replaced save is one keystroke away from being recovered;
                // say where it went without blocking the room behind a modal.
                crate::link_log::warn(format!(
                    "transfer: 旧存档已备份到 {}",
                    path.display()
                ));
            }
        }
        self.hud.toast(Toast::CartTransferDone, now);
        self.utility = None;
        self.begin_transfer_eject();
    }

    fn poll_cart_transfer(&mut self) {
        let lang = self.language;
        let Some(root) = self.root.clone() else {
            return;
        };
        let now = self.now();
        let (before, mut after, done, received, mut duplicate_receiver, offer) = {
            let Some(transfer) = &mut self.transfer else {
                return;
            };
            let before = transfer.stage.clone();
            transfer.update(&root);
            let after = transfer.stage.clone();
            let done = transfer.take_done();
            (
                before,
                after,
                done,
                transfer.received,
                transfer.duplicate_receiver,
                transfer.incoming.clone(),
            )
        };
        if after == TransferStage::Incoming {
            if let Some(offer) = offer {
                // What this device still needs: side material it lacks, plus
                // every save kind the player asked to send.  A save-only offer
                // is useless without a local cartridge to seat it on.
                let local = if offer.hash != [0u8; 32] {
                    self.cached_rom_cart(offer.platform, offer.hash)
                        .map(|cart| (cart.stem.clone(), offer.parts_missing(&root, cart)))
                } else {
                    None
                };
                match (offer.mode, local) {
                    (TransferMode::SaveOnly, None) => {
                        if let Some(transfer) = &mut self.transfer {
                            transfer.fail_with(
                                slot_i18n::t(lang, "device.app.transfer.peer_no_cart"),
                            );
                        }
                        after = TransferStage::Failed;
                    }
                    (_, Some((stem, parts))) if !parts.is_empty() => {
                        if let Some(transfer) = &mut self.transfer {
                            transfer.offer_parts(stem, parts);
                        }
                        after = TransferStage::IncomingPartial;
                    }
                    (_, Some(_)) => {
                        // Same ROM and every offered part is already present:
                        // keep the old duplicate refusal.
                        if let Some(transfer) = &mut self.transfer {
                            transfer.mark_duplicate(true);
                        }
                        after = TransferStage::Duplicate;
                        duplicate_receiver = true;
                    }
                    _ => {}
                }
            }
        }
        if done {
            self.transfer_done_at.get_or_insert(now);
            let started = self
                .transfer_progress_started
                .get_or_insert(now)
                .to_owned();
            if now.saturating_sub(started) < TRANSFER_MIN_VISIBLE_MS {
                self.transfer_done_pending = true;
                self.utility = None;
                return;
            }
            self.finish_transfer_done(now, received);
            return;
        }
        if before == after {
            return;
        }
        match after {
            TransferStage::Shelf => {
                self.utility = None;
                self.transfer_progress_started = None;
                self.transfer_done_pending = false;
                self.begin_transfer_eject();
                self.hud.toast(Toast::CartTransferReady, now);
            }
            TransferStage::Incoming | TransferStage::IncomingPartial => {
                self.utility = Some((7, 0));
            }
            TransferStage::Sending | TransferStage::Receiving => {
                let visible_at = self
                    .transfer_insert_at
                    .map(|at| at.saturating_add((INSERT_S * 1000.0) as Millis))
                    .filter(|at| *at > now)
                    .unwrap_or(now);
                self.transfer_progress_started.get_or_insert(visible_at);
                self.utility = None;
                self.hud.toast(
                    if after == TransferStage::Sending {
                        Toast::CartTransferSending
                    } else {
                        Toast::CartTransferReceiving
                    },
                    now,
                );
            }
            TransferStage::Duplicate => {
                self.utility = None;
                if duplicate_receiver {
                    // The receiver has no card of its own in the slot.  It
                    // must go back to Shelf immediately, or the next offer is
                    // ignored and the sender is left on "waiting for peer".
                    self.transfer_progress_started = None;
                    self.transfer_done_pending = false;
                    if let Some(transfer) = &mut self.transfer {
                        transfer.reset_after_duplicate();
                    }
                } else {
                    self.begin_transfer_eject_after(TRANSFER_DUPLICATE_HOLD_MS);
                }
                self.hud.toast(
                    if duplicate_receiver {
                        Toast::CartTransferAlreadyOwned
                    } else {
                        Toast::CartTransferDuplicate
                    },
                    now,
                );
            }
            TransferStage::Failed => {
                let reason = self
                    .transfer
                    .as_ref()
                    .and_then(|transfer| transfer.error.clone())
                    .unwrap_or_else(|| slot_i18n::t(lang, "device.app.common.unknown_error").into());
                self.utility = None;
                self.begin_transfer_eject();
                self.say_notice(slot_i18n::t(lang, "device.app.transfer.failed"), reason);
            }
            TransferStage::Done => {
                self.transfer_done_at.get_or_insert(now);
            }
            _ => {}
        }
    }

    fn reveal_received_cart(&mut self, platform: Platform, stem: &str) {
        self.abandon_folder_mode();
        let Some(at) = self
            .shelves
            .iter()
            .position(|(rack, _)| rack.platform() == Some(platform))
        else {
            return;
        };
        self.shelf_at = at;
        if let Some(index) = self.shelves[at]
            .1
            .carts
            .iter()
            .position(|cart| cart.stem == stem)
        {
            self.shelves[at].1.select(index);
        }
        self.shelves[at].1.release_hold();
        self.shelves[at].1.snap_to_selection();
    }

    fn reload_shelves(&mut self) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let carts = match slot_store::scan_quiet(&root) {
            Ok(carts) => carts,
            Err(error) => {
                eprintln!("slot: library refresh: {error}");
                return;
            }
        };
        // Cards added or moved by the Web page may not have metadata rows yet.
        let _ = slot_store::cart_meta::ensure_all(&root, &carts);
        let folder_catalog = FolderCatalog::build(&root, &carts);

        let current = self.shelves[self.shelf_at].0.key();
        let selected = self.shelf().carts.get(self.shelf().index).cloned();
        let folder_mode = self.folder_mode;
        let folder_path = if folder_mode {
            self.current_group_path()
        } else {
            None
        };
        // Keep every rack's cursor where it was; a Web-side move should not
        // send the player back to the first cartridge of every platform.
        let mut cursors: Vec<(String, Option<(Platform, String)>)> = self
            .shelves
            .iter()
            .map(|(rack, shelf)| {
                let cursor = shelf
                    .carts
                    .get(shelf.index)
                    .map(|cart| (cart.platform, cart.stem.clone()));
                (rack.key(), cursor)
            })
            .collect();
        if folder_mode {
            if let Some(cart) = &selected {
                if let Some(entry) = cursors.iter_mut().find(|(key, _)| *key == current) {
                    entry.1 = Some((cart.platform, cart.stem.clone()));
                }
            }
        }

        // Drops the full shelves' and the folder view's covers together; the
        // rebuilt shelves request fresh ones through the normal face path.
        self.invalidate_cart_faces();
        self.folder_view = None;
        self.folder_mode = false;
        self.folder_anim = None;
        // 平台包可能刚被 Web 装上/卸掉、卡也可能被改过：重建书架这一步与
        // `resync_after_library_change` 共用同一份实现（生产路径与测试不再分叉）。
        self.resync_after_library_change(carts, folder_catalog, cursors);
        self.shelf_platform = slot_ui::Printed::default();
        self.slot_letter = None;
        self.shelf_named = None;
        self.name_pending = true;
        self.invalidate_shelf_playtime();

        if folder_mode {
            self.state.folder_mode = true;
            self.state.folder_path = folder_path;
            self.state.shelf = Some(current);
            self.state.shelf_cart = selected.as_ref().map(|cart| Recent {
                platform: cart.platform,
                stem: cart.stem.clone(),
            });
            self.restore_folder_mode();
            if !self.folder_mode && !self.state.folder_mode {
                // The move removed the last browsable folder; make sure the
                // next boot does not try to restore it again.
                self.persist();
            }
        }
        if !self.folder_mode && self.shelves[self.shelf_at].1.carts.is_empty() {
            // 柜子也是合法落点：它的架子恒空，但用户能停在上面按 A 进入。
            if let Some(next) = self
                .shelves
                .iter()
                .position(|(rack, shelf)| !shelf.carts.is_empty() || rack.is_cabinet())
            {
                self.shelf_at = next;
            }
        }
        // 主界面开着时，DAT / 筛选条 / 板列表都可能已经过期（刚装/卸了包）。
        if let Phase::Arcade { screen } = &self.phase {
            let platform = screen.platform;
            self.reload_arcade_catalog(platform);
            self.refresh_arcade_boards();
        }
    }

    pub fn transfer_preview_cart(&self) -> Option<Cart> {
        let transfer = self.transfer.as_ref()?;
        let offer = transfer.incoming.as_ref()?;
        Some(Cart {
            platform: offer.platform,
            // Keep the incoming title: the preview uses a generated label
            // because the sender's cover has not arrived yet.
            stem: offer.name.clone(),
            rom: PathBuf::new(),
            label: None,
            title: String::new(),
            code: String::new(),
            shell: offer.shell,
        model: Default::default(),
        front: None,
})
    }

    pub fn set_transfer_blank_face(&mut self, face: Option<(TexId, u32, u32)>) {
        self.transfer_blank_face = face;
    }

    fn draw_transfer_preview(&self, seat: f32, out: &mut Vec<Draw>) {
        let Some(transfer) = &self.transfer else {
            return;
        };
        let Some(offer) = &transfer.incoming else {
            return;
        };
        let cart = Cart {
            platform: offer.platform,
            stem: offer.name.clone(),
            rom: PathBuf::new(),
            label: None,
            title: String::new(),
            code: String::new(),
            shell: offer.shell,
        model: Default::default(),
        front: None,
};
        let (rest, scale) = self.shelf().selected_at();
        let kind = self.shelves[self.shelf_at].0.collection_kind();
        slot_ui::SlotChrome {
            cart: &cart,
            face: self.transfer_blank_face.map(|(tex, _, _)| tex),
            rest,
            scale,
            lift: self.transfer_preview_lift(cart.platform),
            seat,
            alert: None,
            dim: seat,
            screen: self.screen,
            game: false,
            plate: self.collection_slot_back(kind),
        }
        .draw(out);
    }


    /// The transfer card: a flat 560×344 sheet with a two-device link, the real
    /// bytes and the per-item checks. The card keeps the room dimmed and the
    /// cartridge in the slot.
    fn draw_cart_transfer(&self, out: &mut Vec<Draw>) {
        let Some(transfer) = &self.transfer else {
            return;
        };
        if !matches!(
            transfer.stage,
            TransferStage::OfferSent
                | TransferStage::Sending
                | TransferStage::Receiving
                | TransferStage::Done
        ) {
            return;
        }
        if self.transfer_insert_at.is_some() {
            return;
        }
        let Some(faces) = self.transfer_faces.as_ref() else {
            return;
        };
        let Some(docket) = faces.docket else {
            return;
        };
        let Some(view) = self.transfer_view() else {
            return;
        };
        let now = self.now();
        let open = self.transfer_docket_at.map_or(1.0, |start| {
            (now.saturating_sub(start) as f32 / 180.0).clamp(0.0, 1.0)
        });
        let close = self.transfer_eject_at.map_or(0.0, |start| {
            (now.saturating_sub(start) as f32 / 160.0).clamp(0.0, 1.0)
        });
        let alpha = (slot_ui::ease(open) * (1.0 - slot_ui::ease(close))).clamp(0.0, 1.0);
        let dy = 10.0 * (1.0 - slot_ui::ease(open)) + 8.0 * slot_ui::ease(close);
        let (dx, top) = slot_ui::transfer_docket::DOCKET_AT;
        let top = top + dy;

        out.push(Draw::Tex {
            x: dx,
            y: top,
            w: docket.w as f32,
            h: docket.h as f32,
            tex: docket.tex,
            alpha,
        });

        // The cartridge thumbnail: the incoming preview while receiving, the
        // local source face while sending.  The frame itself is baked.
        if let Some(tex) = self.transfer_thumb_face() {
            let (x, y, w, h) = slot_ui::transfer_docket::CARD_INNER;
            out.push(Draw::Tex {
                x,
                y: y + dy,
                w,
                h,
                tex,
                alpha,
            });
        }

        let accent = slot_ui::switch_style::accent();
        let accent = [
            accent[0] as f32 / 255.0,
            accent[1] as f32 / 255.0,
            accent[2] as f32 / 255.0,
            alpha,
        ];
        let edge = slot_ui::transfer_docket::PAPER_EDGE;
        let edge = [
            edge[0] as f32 / 255.0,
            edge[1] as f32 / 255.0,
            edge[2] as f32 / 255.0,
            alpha,
        ];
        let waiting = matches!(view.flow, TransferFlow::Waiting);

        if !waiting {
            if let Some(percent) = faces.percent.filter(|face| face.w > 0 && face.h > 0) {
                out.push(Draw::Tex {
                    x: slot_ui::transfer_docket::PERCENT_AT.0,
                    y: slot_ui::transfer_docket::PERCENT_AT.1 + dy,
                    w: percent.w as f32,
                    h: percent.h as f32,
                    tex: percent.tex,
                    alpha,
                });
            }
            if let Some(bytes) = faces.bytes.filter(|face| face.w > 0 && face.h > 0) {
                out.push(Draw::Tex {
                    x: slot_ui::transfer_docket::BYTES_AT.0,
                    y: slot_ui::transfer_docket::BYTES_AT.1 + dy,
                    w: bytes.w as f32,
                    h: bytes.h as f32,
                    tex: bytes.tex,
                    alpha,
                });
            }
            let (bx, by, bw, bh) = slot_ui::transfer_docket::BAR;
            let filled = bw * view.percent.min(100) as f32 / 100.0;
            if filled > 0.0 {
                out.push(Draw::Rect {
                    x: bx,
                    y: by + dy,
                    w: filled.max(2.0),
                    h: bh,
                    colour: accent,
                });
            }
        }

        // The link: a red direction arrow and one moving data dot.
        if !waiting {
            if let Some(art) = self.transfer_art {
                let arrow = if view.reverse {
                    art.arrow_left
                } else {
                    art.arrow_right
                };
                if arrow.w > 0 && arrow.h > 0 {
                    out.push(Draw::Tex {
                        x: slot_ui::transfer_docket::ARROW_CENTRE.0 - arrow.w as f32 / 2.0,
                        y: slot_ui::transfer_docket::ARROW_CENTRE.1 - arrow.h as f32 / 2.0 + dy,
                        w: arrow.w as f32,
                        h: arrow.h as f32,
                        tex: arrow.tex,
                        alpha,
                    });
                }
                if !matches!(view.flow, TransferFlow::Done) {
                    let phase = (now % 1_200) as f32 / 1_200.0;
                    let (x0, x1) = (
                        slot_ui::transfer_docket::LINK_X0,
                        slot_ui::transfer_docket::LINK_X1,
                    );
                    let x = if view.reverse {
                        x1 - (x1 - x0) * phase
                    } else {
                        x0 + (x1 - x0) * phase
                    };
                    let trail = if view.reverse { 4.0 } else { -4.0 };
                    let y = slot_ui::transfer_docket::LINK_Y;
                    out.push(Draw::Rect {
                        x: x + trail - 1.0,
                        y: y + dy - 0.5,
                        w: 2.0,
                        h: 1.0,
                        colour: [1.0, 1.0, 1.0, 0.35 * alpha],
                    });
                    out.push(Draw::Rect {
                        x: x - 2.0,
                        y: y + dy - 2.0,
                        w: 4.0,
                        h: 4.0,
                        colour: accent,
                    });
                }
            }
        }

        // Per-item checks / current dot / pending ring, plus the current item's
        // own 2 px progress bar.  The labels and sizes are baked in the card.
        let check = self.transfer_art.map(|art| art.check);
        let mut rows = [0usize; 2];
        for asset in &view.assets {
            let group = match asset.group {
                TransferAssetGroup::Cart => 0,
                TransferAssetGroup::Save => 1,
            };
            let index = rows[group];
            if index >= 4 {
                continue;
            }
            rows[group] += 1;
            let (x, right) = if group == 0 {
                (
                    slot_ui::transfer_docket::COL_L,
                    slot_ui::transfer_docket::COL_L_RIGHT,
                )
            } else {
                (
                    slot_ui::transfer_docket::COL_R,
                    slot_ui::transfer_docket::COL_R_RIGHT,
                )
            };
            let y = slot_ui::transfer_docket::ROW_Y[index]
                + slot_ui::transfer_docket::CHECK_DY
                + dy;
            if asset.progress >= 1000 {
                if let Some(check) = check.filter(|face| face.w > 0) {
                    out.push(Draw::Tex {
                        x,
                        y,
                        w: check.w as f32,
                        h: check.h as f32,
                        tex: check.tex,
                        alpha,
                    });
                }
                continue;
            }
            // A 10 px 1 px ring for both the current and the pending row.
            out.push(Draw::Rect {
                x,
                y,
                w: 10.0,
                h: 1.0,
                colour: edge,
            });
            out.push(Draw::Rect {
                x,
                y: y + 9.0,
                w: 10.0,
                h: 1.0,
                colour: edge,
            });
            out.push(Draw::Rect {
                x,
                y: y + 1.0,
                w: 1.0,
                h: 8.0,
                colour: edge,
            });
            out.push(Draw::Rect {
                x: x + 9.0,
                y: y + 1.0,
                w: 1.0,
                h: 8.0,
                colour: edge,
            });
            if asset.progress > 0 {
                out.push(Draw::Rect {
                    x: x + 3.0,
                    y: y + 3.0,
                    w: 4.0,
                    h: 4.0,
                    colour: accent,
                });
                let track_x = x + 16.0;
                let track_w = (right - track_x - slot_ui::transfer_docket::MINI_BAR_RIGHT)
                    .max(2.0);
                let track_y = y + slot_ui::transfer_docket::MINI_BAR_DY;
                out.push(Draw::Rect {
                    x: track_x,
                    y: track_y,
                    w: track_w,
                    h: 2.0,
                    colour: edge,
                });
                out.push(Draw::Rect {
                    x: track_x,
                    y: track_y,
                    w: (track_w * asset.progress as f32 / 1000.0).max(2.0),
                    h: 2.0,
                    colour: accent,
                });
            }
        }

        // Completion badge in the status row, to the right of the text.
        if matches!(view.flow, TransferFlow::Done) {
            if let Some(art) = self.transfer_art {
                let badge = art.badge;
                if badge.w > 0 && badge.h > 0 {
                    out.push(Draw::Tex {
                        x: slot_ui::transfer_docket::BADGE_CENTRE.0 - badge.w as f32 / 2.0,
                        y: slot_ui::transfer_docket::BADGE_CENTRE.1 - badge.h as f32 / 2.0 + dy,
                        w: badge.w as f32,
                        h: badge.h as f32,
                        tex: badge.tex,
                        alpha,
                    });
                }
            }
        }
    }

    /// The face of the cartridge shown in the transfer card: the incoming
    /// preview while receiving, otherwise the source cartridge on the shelf.
    fn transfer_thumb_face(&self) -> Option<TexId> {
        if let Some((tex, _, _)) = self.transfer_blank_face {
            return Some(tex);
        }
        let stem = self.transfer_insert_stem.as_deref()?;
        let (_, face) = self.shelf().find(stem)?;
        face
    }

    /// Build the achievement list for the cart currently under the cursor and
    /// open it as the shelf's secondary-menu page.
    fn open_game_achievements(&mut self) {
        let (rows, rules, view) = self.game_achievements();
        self.game_ach_rows = Some(rows);
        self.game_ach_rules = rules;
        self.game_ach_view = view;
        self.utility = Some((ACHIEVEMENTS_PAGE, 0));
    }

    fn game_achievements(
        &self,
    ) -> (
        Vec<String>,
        Option<Vec<crate::cheevos::Rule>>,
        Option<Vec<slot_ui::navigation::BadgeRow>>,
    ) {
        let lang = self.language;
        let none = vec![slot_i18n::t(lang, "device.app.achievement.none").to_string()];
        let Some(root) = &self.root else {
            return (none, None, None);
        };
        let Some(cart) = self.shelf().carts.get(self.shelf().index) else {
            return (none, None, None);
        };
        let platform = cart.platform.dir_name().to_string();
        let sha256 = crate::rom_id::digest_hex(&self.cart_hash(&cart.stem, &cart.rom));
        let mut rules = crate::common_achievements::rules(lang);
        let mut game_platform = platform.clone();
        let mut game_sha = sha256.clone();
        match crate::cheevos::load_for_game(root, &platform, &sha256, &cart.stem) {
            Ok(Some(set)) => {
                game_platform = set.game.platform.clone();
                game_sha = set.game.sha256.clone();
                rules.extend(set.rules);
            }
            Ok(None) => {}
            Err(error) => eprintln!("slot: achievements: {error}"),
        }
        let unlocks = crate::cheevos::load_unlocks(root, &game_platform, &game_sha);
        let badge_dir = root
            .join("linkSlot/Achievements/badges")
            .join(&game_platform)
            .join(&game_sha);
        let mut rows = Vec::with_capacity(rules.len());
        let mut view = Vec::with_capacity(rules.len());
        for rule in &rules {
            let unlocked = unlocks.unlocks.contains_key(&rule.id);
            rows.push(format!(
                "{} {}  +{}",
                if unlocked { "√" } else { "·" },
                rule.title,
                rule.points
            ));
            let badge = if rule.id.starts_with("builtin:") {
                crate::common_achievements::badge_rgba(&rule.id, 40)
            } else {
                rule.id
                    .rsplit(':')
                    .next()
                    .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()))
                    .and_then(|id| slot_ui::contain(&badge_dir.join(format!("{id}.png")), 40, 40))
            };
            view.push(slot_ui::navigation::BadgeRow {
                title: rule.title.clone(),
                subtitle: rule.description.clone(),
                points: format!("+{}", rule.points),
                unlocked,
                badge,
                progress: if rule.numeric >= crate::common_achievements::NUMERIC_BASE {
                    None
                } else {
                    self.ach_progress.get(&rule.numeric).copied()
                },
            });
        }
        (rows, Some(rules), Some(view))
    }

    /// Data for the custom icon list. Returns `None` when this is not the
    /// achievement page; the generic text panel remains the fallback.
    pub fn achievement_panel(
        &self,
    ) -> Option<(
        String,
        String,
        String,
        Vec<slot_ui::navigation::BadgeRow>,
        usize,
    )> {
        let (kind, index) = self.utility?;
        if kind != ACHIEVEMENTS_PAGE {
            return None;
        }
        let rows = self.game_ach_view.clone()?;
        let cart = self.shelf().carts.get(self.shelf().index)?;
        let lang = self.language;
        let summary = self.game_achievement_summary(cart, lang).0;
        Some((
            slot_i18n::t(lang, "device.app.achievement.title").to_string(),
            slot_ui::label_text(cart),
            summary,
            rows,
            index,
        ))
    }

    fn game_achievement_summary(&self, cart: &Cart, lang: slot_i18n::Language) -> (String, u32, u32) {
        let Some(root) = &self.root else {
            return (
                slot_i18n::t(lang, "device.app.achievement.none").to_string(),
                0,
                0,
            );
        };
        let platform = cart.platform.dir_name().to_string();
        let sha256 = crate::rom_id::digest_hex(&self.cart_hash(&cart.stem, &cart.rom));
        let mut rules = crate::common_achievements::rules(lang);
        let mut game_platform = platform.clone();
        let mut game_sha = sha256.clone();
        match crate::cheevos::load_for_game(root, &platform, &sha256, &cart.stem) {
            Ok(Some(set)) => {
                game_platform = set.game.platform.clone();
                game_sha = set.game.sha256.clone();
                rules.extend(set.rules);
            }
            Ok(None) => {}
            Err(error) => eprintln!("slot: achievements: {error}"),
        }
        let unlocks = crate::cheevos::load_unlocks(root, &game_platform, &game_sha);
        let total = rules.len() as u32;
        let done = rules
            .iter()
            .filter(|rule| unlocks.unlocks.contains_key(&rule.id))
            .count() as u32;
        let points: u32 = rules
            .iter()
            .filter(|rule| unlocks.unlocks.contains_key(&rule.id))
            .map(|rule| rule.points)
            .sum();
        let summary = slot_i18n::t_args(
            lang,
            "device.app.achievement.game_summary",
            &[
                ("unlocked", done.to_string().as_str()),
                ("total", total.to_string().as_str()),
                ("points", points.to_string().as_str()),
            ],
        );
        (summary, done, total)
    }

    /// The platform a 按键映射 row edits: `None` is the fallback map.
    fn control_platform_of(row: QuickRow) -> Option<Option<Platform>> {
        match row {
            QuickRow::ControlPlatformDefault => Some(None),
            QuickRow::ControlPlatformGba => Some(Some(Platform::Gba)),
            QuickRow::ControlPlatformGb => Some(Some(Platform::Gb)),
            QuickRow::ControlPlatformGbc => Some(Some(Platform::Gbc)),
            QuickRow::ControlPlatformFc => Some(Some(Platform::Fc)),
            QuickRow::ControlPlatformSfc => Some(Some(Platform::Sfc)),
            QuickRow::ControlPlatformMd => Some(Some(Platform::Md)),
            QuickRow::ControlPlatformArcade => Some(Some(Platform::Arcade)),
            QuickRow::ControlPlatformNeogeo => Some(Some(Platform::Neogeo)),
            _ => None,
        }
    }

    fn open_quick_row(&mut self, row: QuickRow) {
        // Opening 画面 itself only shows the display panel; the mask
        // directories are needed when the user actually enters 遮罩. Scanning
        // them here keeps an SD-card read off every 画面 press.
        if row == QuickRow::Masks {
            self.refresh_masks();
        }
        if let Some(shortcut) = Self::shortcut_row(row) {
            return self.begin_shortcut_capture(shortcut, row);
        }
        // 按键映射：A 打开捕获面板，按下哪个键就设成哪个键，M 结束。
        if let Some(button) = Self::control_row(row) {
            return self.begin_control_capture(row, button);
        }
        // 按键映射 → 机种 → (that platform's mapping page).
        if let Some(platform) = Self::control_platform_of(row) {
            self.controls_platform = platform;
            self.phase = Phase::QuickMenu {
                row: QuickRow::ControlUp,
            };
            return;
        }
        match row {
            // Handled above: they open the mapping page for their platform.
            QuickRow::ControlPlatformDefault
            | QuickRow::ControlPlatformGba
            | QuickRow::ControlPlatformGb
            | QuickRow::ControlPlatformGbc
            | QuickRow::ControlPlatformFc
            | QuickRow::ControlPlatformSfc
            | QuickRow::ControlPlatformMd
            | QuickRow::ControlPlatformArcade
            | QuickRow::ControlPlatformNeogeo => {}
            QuickRow::ControlReset => self.reset_controls(),
            // 竖屏方向：A 也翻一下，和左右键一样。
            QuickRow::TateFlip => {
                self.state.tate_flip = !self.state.tate_flip;
                self.persist();
            }
            QuickRow::DateTime => {
                self.phase = clock_screen(self.utc_secs(), self.state.utc_offset_min, true);
            }
            QuickRow::About => {
                self.phase = Phase::About;
                self.about_hold = None;
                self.about_page = slot_ui::AboutPage::Main;
            }
            QuickRow::SystemUpgrade => self.open_system_upgrade(),
            QuickRow::Mods => self.open_mods(),
            QuickRow::Shortcuts => self.utility=Some((2,0)),
            QuickRow::Network => {
                if let Some(row) = row.child() {
                    self.phase = Phase::QuickMenu { row };
                }
            }
            QuickRow::Wifi => self.open_wifi(),
            QuickRow::Web => self.open_web(),
            QuickRow::SyncStorage => self.open_sync_storage(),
            // 「云同步内容」只有左右三档，A 没有子页面（proposal §8.2）。
            QuickRow::SyncContent => {}
            QuickRow::CartTransfer => self.open_cart_transfer(),
            QuickRow::HotspotBand => self.open_link_band_menu(),
            QuickRow::DefaultLoad
            | QuickRow::DefaultSave
            | QuickRow::FcMask
            | QuickRow::GbMask
            | QuickRow::GbcMask
            | QuickRow::SfcMask => {}
            QuickRow::SplitLink => self.open_link_admin(),
            QuickRow::ShortcutReset => self.reset_shortcuts(),
            QuickRow::Screen
            | QuickRow::Shelf
            | QuickRow::ShelfLook
            | QuickRow::Theme
            | QuickRow::DisplayPanel
            | QuickRow::DisplayEffects
            | QuickRow::Masks
            | QuickRow::Game
            | QuickRow::ShelfKeys
            | QuickRow::ShortcutMap
            | QuickRow::ButtonLayout
            | QuickRow::ButtonSettings
            | QuickRow::SystemSettings
            | QuickRow::SaveSettings => {
                if let Some(row) = row.child() {
                    self.phase = Phase::QuickMenu { row };
                }
            }
            QuickRow::Recents
            | QuickRow::Turbo
            | QuickRow::RomTitle
            | QuickRow::FallbackCover
            | QuickRow::LidTimeout
            | QuickRow::Language
            | QuickRow::Rewind
            | QuickRow::FastForward
            | QuickRow::FastForwardSound
            | QuickRow::ColourCorrection
            | QuickRow::GbaShader
            | QuickRow::GbShader
            | QuickRow::GbPalettes
            | QuickRow::ShelfPrev
            | QuickRow::ShelfNext
            | QuickRow::ShelfFav
            | QuickRow::ShelfJump
            | QuickRow::ShortcutSaveState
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
            | QuickRow::ControlUp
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
            | QuickRow::Brightness
            | QuickRow::BlueLight
            | QuickRow::Rumble
            | QuickRow::LoadGba
            | QuickRow::SaveGba
            | QuickRow::LoadGb
            | QuickRow::SaveGb
            | QuickRow::LoadGbc
            | QuickRow::SaveGbc => {}
            QuickRow::ThemeDefault | QuickRow::ThemeWeb | QuickRow::ThemeWarm => {
                if let Some(preset) = Self::theme_choice(row) {
                    self.apply_theme(preset);
                }
            }
        }
    }

    const WIFI_ROWS: usize = 5;

    fn open_wifi(&mut self) {
        let lang = self.language;
        if self.link_active() {
            self.refuse();
            return;
        }
        self.keyboard = None;
        self.wifi_activity_started();
        let auto_off_minutes = self.wifi_auto_off_minutes;
        let Some(root) = self.root.clone() else {
            self.wifi_ui = Some(WifiUi {
                status: slot_i18n::t(lang, "device.app.power.no_card").into(),
                connected: None,
                error: Some(slot_i18n::t(lang, "device.app.power.no_card_root").into()),
                rows: Vec::new(),
                saved: Vec::new(),
                selected: 0,
                offset: 0,
                manual: true,
                connecting: None,
                job: None,
                status_job: None,
                radio_on: false,
                radio_known: false,
                radio_job: None,
                radio_pending: None,
                auto_off_minutes,
            });
            return;
        };
        self.wifi_auto_off_minutes = linkcfg::read(&root).wifi.auto_off_minutes;
        let auto_off_minutes = self.wifi_auto_off_minutes;
        let saved = linkcfg::read_saved_wifi(&root);
        crate::diag::write(
            &root,
            linkcfg::LogLevel::Info,
            "wifi",
            format!("page opened: saved={} auto_off={auto_off_minutes}m", saved.len()),
        );
        let rows = saved_wifi_rows(&saved);
        self.wifi_ui = Some(WifiUi {
            status: slot_i18n::t(lang, "device.app.wifi.reading").into(),
            connected: None,
            error: None,
            rows,
            saved,
            selected: 0,
            offset: 0,
            manual: true,
            connecting: None,
            // No scan until radio-status says the radio is on.
            job: None,
            status_job: Some(wifi_job::spawn_status(root.clone())),
            radio_on: false,
            radio_known: false,
            radio_job: Some(wifi_job::spawn_radio_status(root)),
            radio_pending: None,
            auto_off_minutes,
        });
    }

    fn open_sync_storage(&mut self) {
        let lang = self.language;
        if self.link_active() {
            self.refuse();
            return;
        }
        self.keyboard = None;
        let Some(root) = self.root.clone() else {
            self.sync_ui = Some(SyncUi {
                profiles: Vec::new(),
                active: String::new(),
                selected: 0,
                tested: None,
                testing_id: None,
                job: None,
                status: slot_i18n::t(lang, "device.app.power.no_card_root").into(),
                error: Some(slot_i18n::t(lang, "device.app.power.no_card_root").into()),
                switching: false,
                needs_setup: false,
            });
            return;
        };
        let config = linkcfg::read(&root);
        let configured = config
            .storages
            .iter()
            .any(|profile| !profile.url.trim().is_empty());
        let profiles = if configured {
            config.storages
        } else {
            Vec::new()
        };
        let selected = profiles
            .iter()
            .position(|profile| profile.id == config.active_storage)
            .unwrap_or(0);
        self.sync_ui = Some(SyncUi {
            profiles,
            active: config.active_storage,
            selected,
            tested: None,
            testing_id: None,
            job: None,
            status: if configured {
                slot_i18n::t(lang, "device.app.sync.pick_hint").into()
            } else {
                slot_i18n::t(lang, "device.app.sync.first_use").into()
            },
            error: None,
            switching: false,
            needs_setup: !configured,
        });
    }

    pub fn sync_test_ready(&self) -> bool {
        let Some(ui) = &self.sync_ui else {
            return false;
        };
        !ui.needs_setup
            && ui.job.is_none()
            && ui
                .profiles
                .get(ui.selected)
                .is_some_and(|profile| profile.id != ui.active)
    }

    pub fn sync_needs_setup(&self) -> bool {
        self.sync_ui
            .as_ref()
            .is_some_and(|ui| ui.needs_setup)
    }

    pub fn sync_can_switch(&self) -> bool {
        let Some(ui) = &self.sync_ui else {
            return false;
        };
        let Some(profile) = ui.profiles.get(ui.selected) else {
            return false;
        };
        !ui.needs_setup
            && ui.job.is_none()
            && profile.id != ui.active
            && ui.tested.as_deref() == Some(profile.id.as_str())
    }

    fn sync_storage_input(&mut self, action: Action) {
        let lang = self.language;
        if self.sync_needs_setup() {
            match action {
                Action::GbaDown(Btn::A) => {
                    self.sync_ui = None;
                    self.open_web();
                }
                Action::GbaDown(Btn::B) | Action::QuickMenu => {
                    self.sync_ui = None;
                }
                _ => {}
            }
            return;
        }
        let Some(ui) = self.sync_ui.as_ref() else {
            return;
        };
        if ui.job.is_some() {
            if matches!(action, Action::GbaDown(Btn::B) | Action::QuickMenu) {
                self.sync_ui = None;
            }
            return;
        }
        match action {
            Action::GbaDown(Btn::Up) if !ui.profiles.is_empty() => {
                let count = ui.profiles.len();
                if let Some(ui) = &mut self.sync_ui {
                    ui.selected = (ui.selected + count - 1) % count;
                    ui.tested = None;
                    ui.status = slot_i18n::t(lang, "device.app.sync.pick_hint").into();
                    ui.error = None;
                }
            }
            Action::GbaDown(Btn::Down) if !ui.profiles.is_empty() => {
                let count = ui.profiles.len();
                if let Some(ui) = &mut self.sync_ui {
                    ui.selected = (ui.selected + 1) % count;
                    ui.tested = None;
                    ui.status = slot_i18n::t(lang, "device.app.sync.pick_hint").into();
                    ui.error = None;
                }
            }
            Action::GbaDown(Btn::A) => self.start_sync_storage_test(),
            Action::GbaDown(Btn::X) => self.switch_sync_storage(),
            Action::GbaDown(Btn::B) | Action::QuickMenu => {
                self.sync_ui = None;
            }
            _ => {}
        }
    }

    fn start_sync_storage_test(&mut self) {
        let lang = self.language;
        if !self.sync_test_ready() {
            return;
        }
        let Some(root) = self.root.clone() else {
            return;
        };
        let Some(ui) = &self.sync_ui else {
            return;
        };
        let Some(profile) = ui.profiles.get(ui.selected) else {
            return;
        };
        let id = profile.id.clone();
        let name = profile.name.clone();
        if let Some(ui) = &mut self.sync_ui {
            ui.testing_id = Some(id.clone());
            ui.tested = None;
            ui.error = None;
            ui.status = slot_i18n::t_args(
                lang,
                "device.app.sync.testing",
                &[("name", name.as_str())],
            );
            ui.job = Some(crate::storage_test::spawn(root, id));
        }
    }

    fn switch_sync_storage(&mut self) {
        let lang = self.language;
        if !self.sync_can_switch() {
            return;
        }
        let Some(root) = self.root.clone() else {
            return;
        };
        let Some(ui) = &self.sync_ui else {
            return;
        };
        let Some(profile) = ui.profiles.get(ui.selected) else {
            return;
        };
        let id = profile.id.clone();
        let name = profile.name.clone();
        if let Some(ui) = &mut self.sync_ui {
            ui.switching = true;
            ui.error = None;
        }
        match linkcfg::activate_storage(&root, &id) {
            Ok(()) => {
                let config = linkcfg::read(&root);
                if let Some(ui) = &mut self.sync_ui {
                    ui.active = id;
                    ui.switching = false;
                    ui.tested = None;
                    ui.testing_id = None;
                    ui.profiles = config.storages;
                    ui.selected = ui
                        .profiles
                        .iter()
                        .position(|profile| profile.id == ui.active)
                        .unwrap_or(0);
                    ui.status = slot_i18n::t_args(
                        lang,
                        "device.app.sync.switched",
                        &[("name", name.as_str())],
                    );
                }
            }
            Err(message) => {
                if let Some(ui) = &mut self.sync_ui {
                    ui.switching = false;
                    ui.error = Some(slot_i18n::t_args(
                        lang,
                        "device.app.sync.switch_failed",
                        &[("message", message.as_str())],
                    ));
                }
            }
        }
    }

    /// The Web page writes `storages.toml`; keep an already-open device menu
    /// in sync instead of showing the profile that was active when it opened.
    fn refresh_sync_storage_from_disk(&mut self) {
        let lang = self.language;
        let Some(root) = self.root.clone() else {
            return;
        };
        let Some(ui) = self.sync_ui.as_mut() else {
            return;
        };
        if ui.switching || ui.job.is_some() {
            return;
        }
        let config = linkcfg::read(&root);
        if config.active_storage == ui.active && config.storages == ui.profiles {
            return;
        }
        let selected_id = ui.profiles.get(ui.selected).map(|profile| profile.id.clone());
        let selected_was_active = selected_id.as_deref() == Some(ui.active.as_str());
        ui.active = config.active_storage;
        ui.profiles = config.storages;
        let target = if selected_was_active {
            ui.active.clone()
        } else {
            selected_id.unwrap_or_else(|| ui.active.clone())
        };
        ui.selected = ui
            .profiles
            .iter()
            .position(|profile| profile.id == target)
            .unwrap_or(0);
        ui.tested = None;
        ui.testing_id = None;
        ui.status = slot_i18n::t(lang, "device.app.sync.updated").into();
    }

    fn poll_sync_storage(&mut self) {
        let lang = self.language;
        let Some(ui) = &mut self.sync_ui else {
            return;
        };
        let Some(job) = &ui.job else {
            return;
        };
        let Some(result) = job.try_recv() else {
            return;
        };
        let testing = ui.testing_id.take();
        ui.job = None;
        if result.ok {
            ui.error = None;
            ui.status = result.message;
            if let Some(id) = testing {
                ui.tested = Some(id);
            }
        } else {
            ui.tested = None;
            ui.error = Some(result.message);
            ui.status = slot_i18n::t(lang, "device.app.sync.test_failed").into();
        }
    }

    fn rescan_wifi(&mut self) {
        let lang = self.language;
        let Some(root) = self.root.clone() else {
            return;
        };
        let Some(ui) = self.wifi_ui.as_ref() else {
            return;
        };
        if ui.connecting.is_some() || ui.radio_job.is_some() || !ui.radio_known {
            return;
        }
        if !ui.radio_on {
            // Refreshing must work on a card that has never joined a network:
            // turn the radio on first; the radio job automatically scans once
            // it comes up.
            self.toggle_wifi_radio();
            return;
        }
        if let Some(ui) = &mut self.wifi_ui {
            ui.status = slot_i18n::t(lang, "device.app.wifi.scanning").into();
            ui.error = None;
            ui.job = Some(wifi_job::spawn_scan(root));
        }
    }

    fn wifi_scroll(&mut self) {
        if let Some(ui) = &mut self.wifi_ui {
            if ui.selected < 2 || ui.selected > ui.rows.len() + 1 {
                return;
            }
            let index = ui.selected - 2;
            if index < ui.offset {
                ui.offset = index;
            }
            if index >= ui.offset + Self::WIFI_ROWS {
                ui.offset = index + 1 - Self::WIFI_ROWS;
            }
        }
    }

    /// Open the installed-mod list from the level-1 quick menu.
    fn open_mods(&mut self) {
        let lang = self.language;
        self.keyboard = None;
        let Some(root) = self.root.clone() else {
            self.mods_ui = Some(ModsUi {
                rows: Vec::new(),
                selected: 0,
                offset: 0,
                error: Some(slot_i18n::t(lang, "device.app.power.no_card").to_string()),
            });
            return;
        };
        match slot_mods::list(&root) {
            Ok(rows) => {
                self.mods_ui = Some(ModsUi {
                    rows,
                    selected: 0,
                    offset: 0,
                    error: None,
                });
            }
            Err(error) => {
                self.mods_ui = Some(ModsUi {
                    rows: Vec::new(),
                    selected: 0,
                    offset: 0,
                    error: Some(error.message().to_string()),
                });
            }
        }
    }

    /// Keys while the mod list is open: ↑/↓ select, ←/→ move a mod's priority,
    /// A toggles, B/M returns.
    fn mods_input(&mut self, action: Action) {
        let count = self.mods_ui.as_ref().map_or(0, |ui| ui.rows.len());
        match action {
            Action::GbaDown(Btn::Up) if count > 0 => {
                if let Some(ui) = self.mods_ui.as_mut() {
                    ui.selected = (ui.selected + count - 1) % count;
                }
                self.mods_scroll();
            }
            Action::GbaDown(Btn::Down) if count > 0 => {
                if let Some(ui) = self.mods_ui.as_mut() {
                    ui.selected = (ui.selected + 1) % count;
                }
                self.mods_scroll();
            }
            Action::GbaDown(Btn::Left) => self.mods_reorder(-1),
            Action::GbaDown(Btn::Right) => self.mods_reorder(1),
            Action::GbaDown(Btn::A) => self.mods_press(),
            Action::GbaDown(Btn::B) | Action::QuickMenu => {
                self.mods_ui = None;
            }
            _ => {}
        }
    }

    /// The root to write a mod edit to, or a reason shown in the page.
    ///
    /// Every write in this page goes through here so read-only cards and live
    /// links refuse the same way, whether the edit is a toggle or a reorder.
    fn mods_edit_root(&mut self) -> Option<PathBuf> {
        let lang = self.language;
        if self.card_read_only
            || self
                .power
                .as_ref()
                .is_some_and(|power| power.card_read_only())
        {
            if let Some(ui) = self.mods_ui.as_mut() {
                ui.error = Some(slot_i18n::t(lang, "device.app.mods.read_only").to_string());
            }
            return None;
        }
        if self.link_active() {
            if let Some(ui) = self.mods_ui.as_mut() {
                ui.error = Some(slot_i18n::t(lang, "device.app.mods.linked").to_string());
            }
            return None;
        }
        match self.root.clone() {
            Some(root) => Some(root),
            None => {
                if let Some(ui) = self.mods_ui.as_mut() {
                    ui.error = Some(slot_i18n::t(lang, "device.app.power.no_card").to_string());
                }
                None
            }
        }
    }

    /// ←/→: move the selected mod one place in the priority queue.
    ///
    /// The list *is* the queue — the shelf long-press runs the top-most mod
    /// that asks for it — so a move rewrites the whole list in steps of
    /// [`slot_mods::ORDER_STEP`] rather than juggling two numbers. That keeps
    /// the manifests readable and immune to the ties every fresh install has
    /// (they all start at the default 100).
    fn mods_reorder(&mut self, step: i32) {
        let Some(root) = self.mods_edit_root() else {
            return;
        };
        let Some(ui) = self.mods_ui.as_mut() else {
            return;
        };
        let from = ui.selected;
        let to = if step < 0 {
            from.checked_sub(1)
        } else if from + 1 < ui.rows.len() {
            Some(from + 1)
        } else {
            None
        };
        let Some(to) = to else {
            return;
        };
        ui.rows.swap(from, to);
        ui.selected = to;
        let ids: Vec<String> = ui.rows.iter().map(|entry| entry.id.clone()).collect();
        let mut failure = None;
        for (at, id) in ids.iter().enumerate() {
            let order = slot_mods::ORDER_STEP * at as i32;
            if let Err(error) = slot_mods::set_order(&root, id, order) {
                failure = Some(error.message().to_string());
                break;
            }
        }
        // Re-read rather than trusting the local list: the manifests are the
        // truth, and a partial failure would otherwise lie about the order.
        if let Ok(rows) = slot_mods::list(&root) {
            if let Some(ui) = self.mods_ui.as_mut() {
                let keep = ui.selected;
                ui.rows = rows;
                ui.selected = keep.min(ui.rows.len().saturating_sub(1));
            }
        }
        if let Some(ui) = self.mods_ui.as_mut() {
            ui.error = failure;
        }
        self.mods_scroll();
    }

    fn mods_scroll(&mut self) {
        const VISIBLE: usize = 5;
        let Some(ui) = self.mods_ui.as_mut() else {
            return;
        };
        if ui.selected < ui.offset {
            ui.offset = ui.selected;
        } else if ui.selected >= ui.offset + VISIBLE {
            ui.offset = ui.selected + 1 - VISIBLE;
        }
        ui.offset = ui.offset.min(ui.rows.len().saturating_sub(VISIBLE));
    }

    fn mods_press(&mut self) {
        let Some(ui) = self.mods_ui.as_ref() else {
            return;
        };
        let Some((id, enabled)) = ui
            .rows
            .get(ui.selected)
            .map(|entry| (entry.id.clone(), entry.enabled))
        else {
            return;
        };
        let Some(root) = self.mods_edit_root() else {
            return;
        };
        match slot_mods::toggle_mod(&root, &id, !enabled) {
            Ok(detail) => {
                if let Some(ui) = self.mods_ui.as_mut() {
                    if let Some(row) = ui.rows.iter_mut().find(|row| row.id == detail.entry.id)
                    {
                        *row = detail.entry;
                    }
                    ui.error = None;
                }
            }
            Err(error) => {
                if let Some(ui) = self.mods_ui.as_mut() {
                    ui.error = Some(error.message().to_string());
                }
            }
        }
    }

    fn wifi_input(&mut self, action: Action) {
        let Some(ui) = self.wifi_ui.as_ref() else {
            return;
        };
        if ui.connecting.is_some() {
            return;
        }
        let count = if !ui.radio_known {
            1
        } else {
            2 + if ui.radio_on {
                ui.rows.len() + if ui.manual { 1 } else { 0 }
            } else {
                0
            }
        };
        match action {
            Action::GbaDown(Btn::Up) if count > 0 => {
                if let Some(ui) = &mut self.wifi_ui {
                    ui.selected = (ui.selected + count - 1) % count;
                }
                self.wifi_scroll();
            }
            Action::GbaDown(Btn::Down) if count > 0 => {
                if let Some(ui) = &mut self.wifi_ui {
                    ui.selected = (ui.selected + 1) % count;
                }
                self.wifi_scroll();
            }
            Action::GbaDown(Btn::Left) if ui.radio_known && ui.selected == 1 => {
                self.adjust_wifi_auto_off(false);
            }
            Action::GbaDown(Btn::Right) if ui.radio_known && ui.selected == 1 => {
                self.adjust_wifi_auto_off(true);
            }
            Action::GbaDown(Btn::A) => self.wifi_press(),
            Action::GbaDown(Btn::X) => self.edit_saved_wifi(),
            Action::GbaDown(Btn::Y) => self.rescan_wifi(),
            Action::GbaDown(Btn::B) | Action::QuickMenu => {
                self.wifi_ui = None;
                self.keyboard = None;
                self.wifi_activity_finished();
            }
            _ => {}
        }
    }

    fn wifi_press(&mut self) {
        let Some(ui) = self.wifi_ui.as_ref() else {
            return;
        };        if ui.selected == 0 {
            self.toggle_wifi_radio();
            return;
        }
        if ui.selected == 1 {
            self.adjust_wifi_auto_off(true);
            return;
        }
        if !ui.radio_on {
            return;
        }
        if ui.selected <= ui.rows.len() + 1 {
            let row = ui.rows[ui.selected - 2].clone();
            if row.saved {
                let Some(root) = self.root.as_deref() else {
                    return;
                };
                let psk = linkcfg::saved_wifi_password(root, &row.ssid).unwrap_or_default();
                self.wifi_start_connect(row.ssid, psk);
            } else if row.secured {
                self.open_wifi_password(row.ssid);
            } else {
                self.wifi_start_connect(row.ssid, String::new());
            }
        } else if ui.manual && ui.selected == ui.rows.len() + 2 {
            self.open_wifi_ssid();
        }
    }

    /// Let the user replace a stale saved password without deleting the entry.
    /// A saved network normally connects immediately; if the router password
    /// changed, association times out, so X opens a fresh password prompt for
    /// the highlighted saved SSID.
    fn edit_saved_wifi(&mut self) {
        let Some(ui) = self.wifi_ui.as_ref() else {
            return;
        };
        if ui.selected < 2 || ui.selected > ui.rows.len() + 1 {
            return;
        }
        let row = &ui.rows[ui.selected - 2];
        if !row.saved {
            return;
        }
        let ssid = row.ssid.clone();
        self.open_wifi_password(ssid);
    }

    fn adjust_wifi_auto_off(&mut self, right: bool) {
        let lang = self.language;
        let Some(ui) = self.wifi_ui.as_ref() else {
            return;
        };
        let next = linkcfg::next_auto_off(ui.auto_off_minutes, right);
        if next == ui.auto_off_minutes {
            return;
        }
        let Some(root) = self.root.clone() else {
            if let Some(ui) = &mut self.wifi_ui {
                ui.error = Some(slot_i18n::t(lang, "device.app.power.no_card_root").into());
            }
            return;
        };
        match linkcfg::write_wifi_auto_off(&root, next) {
            Ok(()) => {
                self.wifi_auto_off_minutes = next;
                self.wifi_idle.reset();
                if let Some(ui) = &mut self.wifi_ui {
                    ui.auto_off_minutes = next;
                    ui.status = slot_i18n::t_args(lang, "device.app.wifi.auto_off", &[("value", linkcfg::auto_off_label(next))]);
                    ui.error = None;
                }
            }
            Err(message) => {
                if let Some(ui) = &mut self.wifi_ui {
                    ui.error = Some(slot_i18n::t_args(
                        lang,
                        "device.app.wifi.auto_off_failed",
                        &[("message", &message)],
                    ));
                }
            }
        }
    }

    fn toggle_wifi_radio(&mut self) {
        let lang = self.language;
        let Some(root) = self.root.clone() else {
            return;
        };
        let Some(ui) = &mut self.wifi_ui else {
            return;
        };
        if !ui.radio_known || ui.radio_job.is_some() || ui.connecting.is_some() {
            return;
        }
        let on = !ui.radio_on;
        ui.radio_pending = Some(on);
        ui.error = None;
        ui.status = if on {
            slot_i18n::t(lang, "device.app.wifi.turning_on").into()
        } else {
            slot_i18n::t(lang, "device.app.wifi.turning_off").into()
        };
        if !on {
            if let Some(mut job) = ui.job.take() {
                job.cancel();
            }
            ui.rows.clear();
            ui.selected = ui.selected.min(1);
            ui.offset = 0;
        }
        ui.radio_job = Some(wifi_job::spawn_radio(root, on));
    }

    fn open_game_search(&mut self) {
        let lang = self.language;
        let folder = self
            .folder_mode
            .then(|| self.folder_display_label())
            .flatten();
        let index = if folder.is_some() {
            let shelf = self.shelf();
            crate::game_search::GameSearchIndex::build(
                shelf
                    .carts
                    .iter()
                    .enumerate()
                    .map(|(number, cart)| (FOLDER_VIEW_SHELF, number, cart.platform, cart)),
            )
        } else {
            crate::game_search::GameSearchIndex::build(
                self.shelves
                    .iter()
                    .enumerate()
                    .filter(|(_, (rack, _))| rack.platform().is_some())
                    .flat_map(|(shelf, (rack, shelf_carts))| {
                        let platform = rack.platform().unwrap_or_default();
                        shelf_carts
                            .carts
                            .iter()
                            .enumerate()
                            .map(move |(number, cart)| (shelf, number, platform, cart))
                    }),
            )
        };
        let title = match folder {
            Some(folder) => slot_i18n::t_args(
                lang,
                "device.app.folder.search",
                &[("folder", folder.as_str())],
            )
            .to_string(),
            None => slot_i18n::t(lang, "device.app.search.title").to_string(),
        };
        self.search_index = Some(index);
        self.search_results = None;
        self.keyboard = Some(KeyboardState {
            purpose: KeyboardPurpose::GameSearch,
            title,
            masked: false,
            text: String::new(),
            cursor: slot_ui::keyboard::Cursor::default(),
            bar: KeyboardBar::Search.hints(lang),
            bar_id: KeyboardBar::Search,
            error: None,
            composition: String::new(),
            candidates: Vec::new(),
            candidate_page: 0,
            candidate_pages: 1,
            candidate_selected: 0,
            candidate_focus: false,
        });
    }

    fn open_wifi_password(&mut self, ssid: String) {
        let lang = self.language;
        self.keyboard = Some(KeyboardState {
            purpose: KeyboardPurpose::WifiPassword { ssid: ssid.clone() },
            title: slot_i18n::t_args(lang, "device.app.wifi.password_title", &[("ssid", ssid.as_str())]),
            masked: true,
            text: String::new(),
            cursor: slot_ui::keyboard::Cursor::default(),
            bar: KeyboardBar::Password.hints(lang),
            bar_id: KeyboardBar::Password,
            error: None,
            composition: String::new(),
            candidates: Vec::new(),
            candidate_page: 0,
            candidate_pages: 1,
            candidate_selected: 0,
            candidate_focus: false,
        });
    }

    fn open_wifi_ssid(&mut self) {
        let lang = self.language;
        self.keyboard = Some(KeyboardState {
            purpose: KeyboardPurpose::WifiSsid,
            title: slot_i18n::t(lang, "device.app.wifi.ssid_title").into(),
            masked: false,
            text: String::new(),
            cursor: slot_ui::keyboard::Cursor::default(),
            bar: KeyboardBar::Ssid.hints(lang),
            bar_id: KeyboardBar::Ssid,
            error: None,
            composition: String::new(),
            candidates: Vec::new(),
            candidate_page: 0,
            candidate_pages: 1,
            candidate_selected: 0,
            candidate_focus: false,
        });
    }

    fn wifi_start_connect(&mut self, ssid: String, psk: String) {
        let lang = self.language;
        if self.link_active() {
            self.refuse();
            return;
        }
        let Some(ui) = self.wifi_ui.as_ref() else {
            return;
        };
        if !ui.radio_known || !ui.radio_on || ui.connecting.is_some() {
            return;
        }
        let Some(root) = self.root.clone() else {
            return;
        };
        self.keyboard = None;
        self.wifi_pending = Some((ssid.clone(), psk.clone()));
        if let Some(ui) = &mut self.wifi_ui {
            ui.connecting = Some(ssid.clone());
            ui.status = slot_i18n::t_args(lang, "device.app.wifi.connecting", &[("ssid", ssid.as_str())]);
            ui.error = None;
            crate::diag::write(
                &root,
                linkcfg::LogLevel::Debug,
                "wifi",
                format!("connect requested from UI: ssid={ssid:?}"),
            );
            ui.job = Some(wifi_job::spawn_connect(root, ssid, psk));
        }
    }

    fn game_search_input(&mut self, action: Action) {
        let lang = self.language;
        let Some(index) = self.search_index.as_ref() else {
            return;
        };
        let Some(kb) = self.keyboard.as_mut() else {
            return;
        };
        let mut run = false;
        match action {
            Action::GbaDown(Btn::Select) => {
                if kb.candidate_focus {
                    kb.candidate_focus = false;
                    kb.set_bar(KeyboardBar::Search, lang);
                } else if !kb.candidates.is_empty() && !kb.composition.is_empty() {
                    kb.candidate_focus = true;
                    kb.set_bar(KeyboardBar::SearchGrid, lang);
                }
            }
            Action::GbaDown(Btn::Up) if kb.candidate_focus => {
                let pages = kb.candidate_pages.max(1);
                kb.candidate_page = (kb.candidate_page + pages - 1) % pages;
                refresh_search_candidates(kb, index, lang);
            }
            Action::GbaDown(Btn::Down) if kb.candidate_focus => {
                let pages = kb.candidate_pages.max(1);
                kb.candidate_page = (kb.candidate_page + 1) % pages;
                refresh_search_candidates(kb, index, lang);
            }
            Action::GbaDown(Btn::Left) if kb.candidate_focus => {
                if !kb.candidates.is_empty() {
                    kb.candidate_selected =
                        (kb.candidate_selected + kb.candidates.len() - 1) % kb.candidates.len();
                }
            }
            Action::GbaDown(Btn::Right) if kb.candidate_focus => {
                if !kb.candidates.is_empty() {
                    kb.candidate_selected = (kb.candidate_selected + 1) % kb.candidates.len();
                }
            }
            Action::GbaDown(Btn::A) if kb.candidate_focus => {
                commit_search_candidate(kb, lang);
            }
            Action::GbaDown(Btn::B) if kb.candidate_focus => {
                kb.candidate_focus = false;
                kb.set_bar(KeyboardBar::Search, lang);
            }
            Action::GbaDown(Btn::Up) => kb.cursor = kb.cursor.up(),
            Action::GbaDown(Btn::Down) | Action::GbaDown(Btn::Left) | Action::GbaDown(Btn::Right) => {
                kb.cursor = match action {
                    Action::GbaDown(Btn::Down) => kb.cursor.down(),
                    Action::GbaDown(Btn::Left) => kb.cursor.left(),
                    _ => kb.cursor.right(),
                };
            }
            Action::GbaDown(Btn::Y) => kb.cursor = kb.cursor.cycle_layout(),
            Action::GbaDown(Btn::A) => match kb.cursor.key() {
                slot_ui::keyboard::Key::Char(c) => {
                    search_push(kb, c);
                    refresh_search_candidates(kb, index, lang);
                }
                slot_ui::keyboard::Key::Space => {
                    search_push(kb, ' ');
                    refresh_search_candidates(kb, index, lang);
                }
                slot_ui::keyboard::Key::Backspace => {
                    search_backspace(kb);
                    refresh_search_candidates(kb, index, lang);
                }
                slot_ui::keyboard::Key::Layout => kb.cursor = kb.cursor.cycle_layout(),
                slot_ui::keyboard::Key::Confirm => run = true,
                slot_ui::keyboard::Key::Cancel => {
                    self.keyboard = None;
                    self.search_index = None;
                    return;
                }
            },
            Action::GbaDown(Btn::B) => {
                search_backspace(kb);
                refresh_search_candidates(kb, index, lang);
            }
            Action::GbaDown(Btn::Start) => run = true,
            Action::GbaDown(Btn::X) | Action::QuickMenu => {
                self.close_game_search();
                return;
            }
            _ => {}
        }
        if run {
            self.search_confirm();
        }
    }

    fn search_confirm(&mut self) {
        let lang = self.language;
        let Some(mut kb) = self.keyboard.take() else {
            return;
        };
        if !kb.composition.is_empty() {
            if kb.candidates.is_empty() {
                kb.text.push_str(&kb.composition);
            } else {
                commit_search_candidate(&mut kb, lang);
            }
        }
        let query = kb.text.trim().to_string();
        if query.is_empty() {
            kb.error = Some(slot_i18n::t(lang, "device.app.search.prompt").into());
            kb.set_bar(KeyboardBar::Search, lang);
            self.keyboard = Some(kb);
            return;
        }
        let Some(index) = self.search_index.as_ref() else {
            self.keyboard = Some(kb);
            return;
        };
        let hits = index.hits(&query);
        if hits.is_empty() {
            kb.error = Some(slot_i18n::t(lang, "device.app.search.none").into());
            kb.set_bar(KeyboardBar::Search, lang);
            self.keyboard = Some(kb);
            return;
        }
        self.search_results = Some(SearchResults {
            query,
            hits,
            selected: 0,
            offset: 0,
        });
        self.keyboard = None;
    }

    fn search_results_input(&mut self, action: Action) {
        let lang = self.language;
        let Some(results) = self.search_results.as_mut() else {
            return;
        };
        match action {
            Action::GbaDown(Btn::Up) | Action::GbaDown(Btn::Down) => {
                if results.hits.is_empty() {
                    return;
                }
                let last = results.hits.len() - 1;
                results.selected = match action {
                    Action::GbaDown(Btn::Up) if results.selected == 0 => last,
                    Action::GbaDown(Btn::Up) => results.selected - 1,
                    _ if results.selected >= last => 0,
                    _ => results.selected + 1,
                };
                keep_search_result_visible(results);
            }
            Action::GbaDown(Btn::Left) | Action::GbaDown(Btn::Right) => {
                if results.hits.is_empty() {
                    return;
                }
                let page = SEARCH_ROWS;
                results.selected = match action {
                    Action::GbaDown(Btn::Left) => results.selected.saturating_sub(page),
                    _ => (results.selected + page).min(results.hits.len() - 1),
                };
                keep_search_result_visible(results);
            }
            Action::GbaDown(Btn::A) | Action::Insert => {
                let Some(hit) = results.hits.get(results.selected).cloned() else {
                    return;
                };
                self.search_results = None;
                self.search_index = None;
                self.select_search_hit(hit);
            }
            Action::GbaDown(Btn::B) => {
                let query = results.query.clone();
                self.search_results = None;
                self.search_index = None;
                self.open_game_search();
                if let Some(kb) = &mut self.keyboard {
                    kb.text = query;
                    kb.set_bar(KeyboardBar::Search, lang);
                }
            }
            Action::GbaDown(Btn::X) | Action::QuickMenu => {
                self.close_game_search();
            }
            _ => {}
        }
    }

    /// Leave the search UI and force the shelf's faces to be rebuilt.  X used
    /// to drop only `keyboard`/`search_index`; any stale held/name state could
    /// leave the shelf with no card face for a frame (a black-looking screen).
    fn close_game_search(&mut self) {
        self.keyboard = None;
        self.search_index = None;
        self.search_results = None;
        self.play_held = None;
        self.shelf_mut().release_hold();
        self.shelf_mut().snap_to_selection();
        self.name_pending = true;
        self.shelf_named = None;
        self.shelf_platform = slot_ui::Printed::default();
    }

    fn select_search_hit(&mut self, hit: crate::game_search::SearchHit) {
        if hit.shelf == FOLDER_VIEW_SHELF {
            if !self.folder_mode {
                return;
            }
            self.shelf_mut().release_hold();
            self.play_held = None;
            self.shelf_platform = slot_ui::Printed::default();
            self.slot_letter = None;
            self.shelf_named = None;
            self.name_pending = true;
            if hit.index < self.shelf().carts.len() {
                self.shelf_mut().select(hit.index);
            }
            return;
        }
        if hit.shelf >= self.shelves.len() {
            return;
        }
        self.shelf_mut().release_hold();
        self.play_held = None;
        self.shelf_at = hit.shelf;
        self.shelf_platform = slot_ui::Printed::default();
        self.slot_letter = None;
        self.shelf_named = None;
        self.name_pending = true;
        self.shelf_mut().select(hit.index);
    }

    fn keyboard_input(&mut self, action: Action) {
        let lang = self.language;
        if self
            .keyboard
            .as_ref()
            .is_some_and(|kb| matches!(kb.purpose, KeyboardPurpose::GameSearch))
        {
            return self.game_search_input(action);
        }
        let (mut confirm, mut cancel) = (false, false);
        if let Some(kb) = &mut self.keyboard {
            match action {
                Action::GbaDown(Btn::Up) => kb.cursor = kb.cursor.up(),
                Action::GbaDown(Btn::Down) => kb.cursor = kb.cursor.down(),
                Action::GbaDown(Btn::Left) => kb.cursor = kb.cursor.left(),
                Action::GbaDown(Btn::Right) => kb.cursor = kb.cursor.right(),
                Action::GbaDown(Btn::Y) => kb.cursor = kb.cursor.cycle_layout(),
                Action::GbaDown(Btn::A) => match kb.cursor.key() {
                    slot_ui::keyboard::Key::Char(c) => keyboard_push(kb, c, lang),
                    slot_ui::keyboard::Key::Space => keyboard_push(kb, ' ', lang),
                    slot_ui::keyboard::Key::Backspace => {
                        kb.text.pop();
                        kb.error = None;
                    }
                    slot_ui::keyboard::Key::Layout => kb.cursor = kb.cursor.cycle_layout(),
                    slot_ui::keyboard::Key::Confirm => confirm = true,
                    slot_ui::keyboard::Key::Cancel => cancel = true,
                },
                Action::GbaDown(Btn::B) => {
                    kb.text.pop();
                    kb.error = None;
                }
                Action::GbaDown(Btn::Start) => confirm = true,
                Action::GbaDown(Btn::X) | Action::QuickMenu => cancel = true,
                _ => {}
            }
        }
        if cancel {
            self.keyboard = None;
        }
        if confirm {
            self.keyboard_confirm();
        }
    }

    fn keyboard_confirm(&mut self) {
        let lang = self.language;
        let Some(mut kb) = self.keyboard.take() else {
            return;
        };
        match &kb.purpose {
            KeyboardPurpose::WifiSsid => {
                let ssid = kb.text.clone();
                if ssid.is_empty() {
                    kb.error = Some(slot_i18n::t(lang, "device.app.wifi.ssid_empty").into());
                    self.keyboard = Some(kb);
                    return;
                }
                if ssid.len() > 32 || ssid.chars().any(char::is_control) {
                    kb.error = Some(slot_i18n::t(lang, "device.app.wifi.ssid_length").into());
                    self.keyboard = Some(kb);
                    return;
                }
                self.open_wifi_password(ssid);
            }
            KeyboardPurpose::WifiPassword { ssid } => {
                let ssid = ssid.clone();
                let psk = kb.text.clone();
                if !psk.is_empty() && psk.chars().count() < 8 {
                    kb.error = Some(slot_i18n::t(lang, "device.app.wifi.password_short").into());
                    self.keyboard = Some(kb);
                    return;
                }
                if psk.chars().count() > 63
                    && !(psk.len() == 64 && psk.chars().all(|c| c.is_ascii_hexdigit()))
                {
                    kb.error = Some(slot_i18n::t(lang, "device.app.wifi.password_long").into());
                    self.keyboard = Some(kb);
                    return;
                }
                self.wifi_start_connect(ssid, psk);
            }
            KeyboardPurpose::GameSearch => {
                self.keyboard = Some(kb);
            }
        }
    }

    fn open_web(&mut self) {
        let lang = self.language;
        if self.web.is_some() || self.web_starting.is_some() {
            return;
        }
        self.wifi_activity_started();
        let Some(root) = self.root.clone() else {
            self.web_popup = Some(WebPopup::Failed {
                message: slot_i18n::t(lang, "device.app.power.no_card_root").into(),
            });
            return;
        };
        self.web_popup = Some(WebPopup::Starting);
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("slot-web-start".into())
            .spawn(move || {
                let _ = tx.send(WebServer::start(root));
            });
        match spawned {
            Ok(_) => self.web_starting = Some(rx),
            Err(e) => {
                let error = e.to_string();
                self.web_popup = Some(WebPopup::Failed {
                    message: slot_i18n::t_args(lang, "device.app.web.start_failed", &[("e", error.as_str())]),
                });
            }
        }
    }

    fn poll_web_start(&mut self) {
        let lang = self.language;
        let mut outcome: Option<Result<WebServer, String>> = None;
        if let Some(rx) = &self.web_starting {
            match rx.try_recv() {
                Ok(result) => outcome = Some(result),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    outcome = Some(Err(slot_i18n::t(lang, "device.app.web.thread_gone").into()))
                }
            }
        }
        let Some(result) = outcome else {
            return;
        };
        self.web_starting = None;
        let cancelled = std::mem::take(&mut self.web_cancel);
        if cancelled {
            if let Ok(mut server) = result {
                server.stop();
            }
            return;
        }
        match result {
            Ok(server) => {
                let url = server.url().to_string();
                server.set_writable(self.web_writable());
                self.web = Some(server);
                self.web_popup = Some(WebPopup::Started { url });
            }
            Err(message) => self.web_popup = Some(WebPopup::Failed { message }),
        }
    }

    /// Apply a `POST /api/clock` request with the live `Power`/state so the Web
    /// page does not race the app's own `slot.state` writer.
    fn poll_web_clock(&mut self) {
        let Some((utc, offset)) = self.web.as_ref().and_then(|web| web.take_clock_request()) else {
            return;
        };
        // 2020-01-01 .. 2100-01-01, the same sanity range as the API.
        if !(1_577_836_800..=4_102_444_800).contains(&utc) {
            return;
        }
        if !(slot_store::UTC_OFFSET_MIN..=slot_store::UTC_OFFSET_MAX).contains(&offset) {
            return;
        }
        if let Some(power) = &mut self.power {
            power.set_clock(utc);
        }
        self.state.utc_offset_min = offset;
        self.state.clock_set = true;
        self.timezone_explicit = true;
        if let Some(root) = self.root.as_deref() {
            let mut settings = linkcfg::read_clock_settings(root);
            settings.timezone_explicit = true;
            let _ = linkcfg::write_clock_settings(root, &settings);
        }
        self.persist();
        self.hud.toast(Toast::ClockSynced, self.now());
    }

    fn web_popup_input(&mut self, action: Action) {
        if matches!(&self.web_popup, Some(WebPopup::Starting)) {
            if matches!(
                action,
                Action::GbaDown(Btn::B) | Action::GbaDown(Btn::A) | Action::QuickMenu
            ) {
                self.web_cancel = true;
                self.web_popup = None;
            }
            return;
        }
        if matches!(
            action,
            Action::GbaDown(Btn::B) | Action::GbaDown(Btn::A) | Action::QuickMenu
        ) {
            self.stop_web();
        }
    }

    pub(crate) fn stop_web(&mut self) {
        // Do not lose a clock request queued in the last frame before closing.
        self.poll_web_clock();
        let library_changed = self
            .web
            .as_ref()
            .is_some_and(|web| web.take_library_changed());
        self.web_starting = None;
        self.web_cancel = false;
        self.web_popup = None;
        if let Some(mut server) = self.web.take() {
            server.stop();
        }
        self.wifi_activity_finished();
        self.invalidate_shelf_playtime();
        if library_changed {
            self.refresh_library_after_web();
        }
    }

    fn web_writable(&self) -> bool {
        self.state.cart.is_none()
            && !self.link_active()
            && matches!(self.shelf_sync, ShelfSync::Idle)
    }

    fn wifi_power_busy(&self) -> bool {
        self.wifi_ui.is_some()
            || self.web.is_some()
            || self.web_starting.is_some()
            || matches!(
                self.shelf_sync,
                ShelfSync::Holding { .. } | ShelfSync::Running { .. }
            )
            // Link play and link setup use the Wi-Fi/TCP transport too; an
            // active session or a Waiting/Host/Join menu must keep the radio
            // on just like cloud sync does.
            || self.link_active()
            || self.starting.is_some()
            || self.link_reload.is_some()
            || self.game_menu.is_some()
            || self.shutting_down()
    }

    fn wifi_auto_off_root(&self) -> Option<PathBuf> {
        let root = self.root.as_ref()?;
        root.join(crate::root::SYSTEM_SHELL)
            .join("slot-wifi.sh")
            .is_file()
            .then(|| root.clone())
    }

    /// Called when the user starts using Wi-Fi: cancel a pending auto-off and
    /// restart the idle countdown when the activity ends.
    fn wifi_activity_started(&mut self) {
        self.wifi_idle.reset();
        self.wifi_radio_poll_at = 0;
        self.wifi_off_retry_at = 0;
        if let Some(mut job) = self.wifi_off_job.take() {
            job.cancel();
        }
        if let Some(mut job) = self.wifi_radio_job.take() {
            job.cancel();
        }
    }

    fn wifi_activity_finished(&mut self) {
        self.wifi_idle.reset();
        self.wifi_radio_poll_at = 0;
        self.wifi_off_retry_at = 0;
    }

    /// Poll the radio state and the auto-off job. This runs from `timers`
    /// every frame; scripts are only spawned at most once per minute.
    fn poll_wifi_power(&mut self) {
        use crate::wifi_power::{IdleAction, OFF_RETRY_MS, RADIO_POLL_MS};

        let now = self.now();
        if let Some(mut job) = self.wifi_off_job.take() {
            if let Some(message) = job.try_recv() {
                match message {
                    WifiMsg::Radio(Ok(false)) => {
                        self.wifi_radio_on = Some(false);
                        self.wifi_idle.reset();
                        self.wifi_off_retry_at = 0;
                        self.wifi_radio_poll_at = now.saturating_add(RADIO_POLL_MS);
                    }
                    WifiMsg::Radio(Ok(true)) => {
                        self.wifi_radio_on = Some(true);
                        self.wifi_off_retry_at = now.saturating_add(OFF_RETRY_MS);
                    }
                    WifiMsg::Radio(Err(message)) => {
                        eprintln!("slot: wifi auto-off: {message}");
                        self.wifi_off_retry_at = now.saturating_add(OFF_RETRY_MS);
                    }
                    _ => {}
                }
            } else {
                self.wifi_off_job = Some(job);
            }
        }

        if self.wifi_auto_off_minutes == 0 {
            self.wifi_idle.reset();
            if let Some(mut job) = self.wifi_radio_job.take() {
                job.cancel();
            }
            return;
        }

        if let Some(mut job) = self.wifi_radio_job.take() {
            if let Some(message) = job.try_recv() {
                match message {
                    WifiMsg::Radio(Ok(on)) => {
                        self.wifi_radio_on = Some(on);
                        // A status poll is not user activity.  Resetting the
                        // idle timer here would keep the default 10-minute
                        // auto-off from ever firing (the poll runs every 60 s).
                        self.wifi_radio_poll_at = now.saturating_add(RADIO_POLL_MS);
                    }
                    WifiMsg::Radio(Err(message)) => {
                        eprintln!("slot: wifi radio status: {message}");
                        self.wifi_radio_poll_at = now.saturating_add(RADIO_POLL_MS);
                    }
                    _ => {}
                }
            } else {
                self.wifi_radio_job = Some(job);
            }
        }

        if self.wifi_power_busy() {
            self.wifi_idle.reset();
            return;
        }

        if now >= self.wifi_radio_poll_at && self.wifi_ui.is_none() {
            if let Some(root) = self.wifi_auto_off_root() {
                if self.wifi_radio_job.is_none() {
                    self.wifi_radio_job = Some(wifi_job::spawn_radio_status(root));
                    self.wifi_radio_poll_at = now.saturating_add(RADIO_POLL_MS);
                }
            } else {
                // No device script (host build, broken card): never guess.
                self.wifi_radio_on = None;
                self.wifi_idle.reset();
                self.wifi_radio_poll_at = now.saturating_add(RADIO_POLL_MS);
                return;
            }
        }

        let action = self.wifi_idle.tick(
            now,
            false,
            self.wifi_radio_on,
            self.wifi_auto_off_minutes,
        );
        if action == IdleAction::TurnOff
            && self.wifi_off_job.is_none()
            && now >= self.wifi_off_retry_at
        {
            if let Some(root) = self.wifi_auto_off_root() {
                if let Some(mut job) = self.wifi_radio_job.take() {
                    job.cancel();
                }
                self.wifi_off_job = Some(wifi_job::spawn_radio(root, false));
            } else {
                self.wifi_radio_on = None;
                self.wifi_idle.reset();
            }
        }
    }

    fn begin_clock_sync(&mut self) {
        let now = self.now();
        if self.clock_sync_job.is_some() || now < self.clock_sync_retry_at {
            return;
        }
        // Avoid spawning a second lookup while this one is in flight.
        self.clock_sync_retry_at = now.saturating_add(CLOCK_SYNC_RETRY_MS);
        self.clock_sync_job = Some(crate::network_time::spawn_clock());
    }

    fn poll_clock_sync(&mut self) {
        let lang = self.language;
        if self.clock_sync_job.is_none() && self.wifi_connected {
            self.begin_clock_sync();
        }
        let Some(receiver) = &self.clock_sync_job else {
            return;
        };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(slot_i18n::t(lang, "device.app.clock.thread_gone").into()),
        };
        self.clock_sync_job = None;
        match result {
            Ok(clock) => {
                if let Some(root) = self.root.as_deref() {
                    let settings = linkcfg::read_clock_settings(root);
                    self.timezone_explicit = settings.timezone_explicit;
                    self.force_network_time = settings.force_network_time;
                }
                if let Some(power) = &mut self.power {
                    power.set_clock(clock.utc);
                }
                // SNTP carries no timezone.  The IP lookup supplies one when
                // available; only apply it when the player never chose a zone,
                // or when the Web setting explicitly forces a full sync.
                self.state.utc_offset_min = network_clock_offset(
                    self.timezone_explicit,
                    self.force_network_time,
                    clock.offset_min,
                    self.state.utc_offset_min,
                );
                self.state.clock_set = true;
                self.clock_sync_retry_at = self.now().saturating_add(CLOCK_SYNC_REFRESH_MS);
                self.persist();
                self.hud.toast(Toast::NetworkTimeSynced, self.now());
            }
            Err(error) => {
                eprintln!("slot: network time sync: {error}");
                self.clock_sync_retry_at = self.now().saturating_add(CLOCK_SYNC_RETRY_MS);
            }
        }
    }

    fn poll_wifi(&mut self) {
        let lang = self.language;
        let mut persist: Option<(String, String)> = None;
        let root = self.root.clone();
        if let Some(ui) = &mut self.wifi_ui {
            if let Some(job) = &mut ui.radio_job {
                match job.try_recv() {
                    Some(WifiMsg::Radio(Ok(on))) => {
                        ui.radio_on = on;
                        ui.radio_known = true;
                        ui.radio_job = None;
                        ui.radio_pending = None;
                        ui.error = None;
                        self.wifi_radio_on = Some(on);
                        self.wifi_idle.reset();
                        self.wifi_off_retry_at = 0;
                        if on {
                            ui.status = slot_i18n::t(lang, "device.app.wifi.scanning").into();
                            if let Some(root) = root.clone() {
                                ui.job = Some(wifi_job::spawn_scan(root));
                            }
                        } else {
                            if let Some(mut job) = ui.job.take() {
                                job.cancel();
                            }
                            ui.rows.clear();
                            ui.connected = None;
                            ui.connecting = None;
                            ui.selected = ui.selected.min(1);
                            ui.offset = 0;
                            ui.status = slot_i18n::t(lang, "device.app.wifi.off").into();
                        }
                    }
                    Some(WifiMsg::Radio(Err(message))) => {
                        ui.radio_known = true;
                        ui.radio_job = None;
                        ui.radio_pending = None;
                        ui.error = Some(message);
                        ui.status = slot_i18n::t(lang, "device.app.wifi.toggle_failed").into();
                        self.wifi_radio_on = None;
                        self.wifi_idle.reset();
                    }
                    Some(_) => {}
                    None => {}
                }
            }
            if let Some(job) = &mut ui.status_job {
                match job.try_recv() {
                    Some(WifiMsg::Status(Ok(WifiStatus::Connected { ssid, ip }))) => {
                        if ui.radio_on || !ui.radio_known {
                            ui.connected = Some(format!("{ssid} · {ip}"));
                        }
                        ui.status_job = None;
                    }
                    Some(WifiMsg::Status(Ok(WifiStatus::Disconnected))) => {
                        ui.connected = None;
                        ui.status_job = None;
                    }
                    Some(WifiMsg::Status(Err(_))) => ui.status_job = None,
                    Some(_) => {}
                    None => {}
                }
            }
            if let Some(job) = &mut ui.job {
                match job.try_recv() {
                    Some(WifiMsg::Scan(Ok(rows))) => {
                        let scanned = rows
                            .into_iter()
                            .map(|n| slot_ui::network::WifiEntry {
                                ssid: n.ssid,
                                signal: n.signal,
                                secured: n.secured,
                                saved: false,
                            })
                            .collect();
                        ui.rows = merge_saved_wifi_rows(&ui.saved, scanned);
                        ui.selected = ui.selected.min(ui.rows.len() + 2);
                        if ui.selected < 2 && !ui.rows.is_empty() {
                            ui.selected = 2;
                        }
                        ui.offset = ui
                            .offset
                            .min(ui.rows.len().saturating_sub(Self::WIFI_ROWS));
                        ui.status = slot_i18n::t(lang, "device.app.wifi.pick").into();
                        ui.error = None;
                        ui.job = None;
                    }
                    Some(WifiMsg::Scan(Err(message))) => {
                        ui.status = slot_i18n::t(lang, "device.app.wifi.scan_failed").into();
                        ui.error = Some(message);
                        ui.job = None;
                    }
                    Some(WifiMsg::Connect(Ok(WifiStatus::Connected { ssid, ip }))) => {
                        ui.connected = Some(format!("{ssid} · {ip}"));
                        ui.connecting = None;
                        ui.status = slot_i18n::t(lang, "device.app.wifi.connected").into();
                        ui.error = None;
                        ui.job = None;
                        ui.radio_on = true;
                        self.wifi_radio_on = Some(true);
                        self.wifi_idle.reset();
                        if let Some((ssid, psk)) = self.wifi_pending.take() {
                            persist = Some((ssid, psk));
                        }
                        self.wifi_connected = true;
                        self.begin_clock_sync();
                    }
                    Some(WifiMsg::Connect(Ok(WifiStatus::Disconnected))) => {
                        ui.connecting = None;
                        ui.error = Some(slot_i18n::t(lang, "device.app.wifi.no_ip").into());
                        ui.job = None;
                    }
                    Some(WifiMsg::Connect(Err(message))) => {
                        ui.connecting = None;
                        ui.error = Some(slot_i18n::t_args(
                            lang,
                            "device.app.wifi.retry_password",
                            &[("message", &message)],
                        ));
                        ui.job = None;
                    }
                    Some(WifiMsg::Status(_)) | Some(WifiMsg::Radio(_)) => {}
                    None => {}
                }
            }
        }
        if let Some((ssid, psk)) = persist {
            if let Some(root) = self.root.clone() {
                match linkcfg::write_wifi(&root, &ssid, &psk) {
                    Ok(()) => {
                        if let Some(ui) = &mut self.wifi_ui {
                            ui.saved = linkcfg::read_saved_wifi(&root);
                            ui.rows = merge_saved_wifi_rows(&ui.saved, ui.rows.clone());
                        }
                    }
                    Err(message) => {
                        if let Some(ui) = &mut self.wifi_ui {
                            ui.error = Some(slot_i18n::t_args(lang, "device.app.wifi.save_failed", &[("message", message.as_str())]));
                        }
                    }
                }
            }
        }
        if let Some(web) = &self.web {
            web.set_writable(self.web_writable());
        }
    }

    /// Switch `[sync] mode` from the QuickMenu and save it immediately.
    fn change_sync_mode(&mut self, mode: linkcfg::SyncMode) {
        let Some(root) = self.root.clone() else {
            self.refuse();
            return;
        };
        match linkcfg::write_sync_mode(&root, mode) {
            Ok(()) => self.sync_mode = mode,
            Err(message) => {
                eprintln!("slot: 保存云同步内容失败：{message}");
                self.refuse();
            }
        }
    }

    fn theme_choice(row: QuickRow) -> Option<ThemePreset> {
        match row {
            QuickRow::ThemeDefault => Some(ThemePreset::Warm),
            QuickRow::ThemeWeb => Some(ThemePreset::Warm),
            QuickRow::ThemeWarm => Some(ThemePreset::Warm),
            _ => None,
        }
    }

    fn theme_value(&self, preset: ThemePreset) -> QuickValue {
        if self.theme_preset == preset {
            QuickValue::ThemeCurrent
        } else {
            QuickValue::ThemePick
        }
    }

    fn apply_theme(&mut self, preset: ThemePreset) {
        if preset == self.theme_preset {
            return;
        }
        self.theme_preset = preset;
        if let Some(root) = self.root.as_deref() {
            if let Err(error) = Theme::write_preset(root, preset) {
                eprintln!("slot: 保存主题失败：{error}");
            }
        }
        self.hud.toast(Toast::ThemeSaved, self.now());
    }

    fn change_setting(&mut self, row: QuickRow, right: bool) {
        if row == QuickRow::Theme {
            return;
        }
        if let Some(preset) = Self::theme_choice(row) {
            self.apply_theme(preset);
            return;
        }
        if row == QuickRow::SyncContent {
            let next = self.sync_mode.next(right);
            if next != self.sync_mode {
                self.change_sync_mode(next);
            }
            return;
        }
        if row == QuickRow::Language {
            // The language is not part of `state`, so it returns before the
            // `persist()` at the bottom of this function.
            self.cycle_language(right);
            return;
        }
        if let Some(action) = Self::carousel_action(row) {
            self.change_carousel(action, right);
            return;
        }
        if let Some(shortcut) = Self::shortcut_row(row) {
            self.change_shortcut(shortcut, right);
            return;
        }
        // 按键映射：现在只有 A 进捕获面板这一条路，左右不再轮换按键。
        if Self::control_row(row).is_some() {
            return;
        }
        if row == QuickRow::Brightness || row == QuickRow::BlueLight {
            let action = match (row, right) {
                (QuickRow::Brightness, true) => Action::BrightnessUp,
                (QuickRow::Brightness, false) => Action::BrightnessDown,
                (QuickRow::BlueLight, true) => Action::BlueLightUp,
                _ => Action::BlueLightDown,
            };
            self.adjust(action);
            self.persist();
            return;
        }
        if row == QuickRow::FallbackCover {
            // Kept as a compatibility row only; the shelf no longer uses
            // state screenshots as covers.
            return;
        }
        let s = &mut self.state;
        match row {
            // The platform rows only open a page; left/right has nothing to
            // change there.
            QuickRow::ControlPlatformDefault
            | QuickRow::ControlPlatformGba
            | QuickRow::ControlPlatformGb
            | QuickRow::ControlPlatformGbc
            | QuickRow::ControlPlatformFc
            | QuickRow::ControlPlatformSfc
            | QuickRow::ControlPlatformMd
            | QuickRow::ControlPlatformArcade
            | QuickRow::ControlPlatformNeogeo => {}
            QuickRow::ControlReset => {}
            QuickRow::FastForward => {
                let to = ff_next(s.ff_speed, right);
                if to == s.ff_speed {
                    return;
                }
                s.ff_speed = to;
            }
            QuickRow::FastForwardSound => s.ff_sound = !s.ff_sound,
            QuickRow::TateFlip => {
                self.state.tate_flip = !self.state.tate_flip;
                self.persist();
            }
            QuickRow::ColourCorrection => {
                s.colour_correction = !s.colour_correction;
                self.colour_pending = Some(s.colour_correction);
            }
            QuickRow::GbaShader => {
                let to = s.shader_gba.step(&Shader::GBA, right);
                if to == s.shader_gba {
                    return;
                }
                s.shader_gba = to;
            }
            QuickRow::GbShader => {
                let to = s.shader_gb.step(&Shader::GB, right);
                if to == s.shader_gb {
                    return;
                }
                s.shader_gb = to;
            }
            QuickRow::Rumble => s.rumble = !s.rumble,
            QuickRow::SaveSettings => {}
            QuickRow::FcMask => self.cycle_mask(Platform::Fc, right),
            QuickRow::GbMask => self.cycle_mask(Platform::Gb, right),
            QuickRow::GbcMask => self.cycle_mask(Platform::Gbc, right),
            QuickRow::SfcMask => self.cycle_mask(Platform::Sfc, right),
            QuickRow::DefaultLoad => s.toggle_resume_default(ResumeKind::Load),
            QuickRow::DefaultSave => s.toggle_resume_default(ResumeKind::Save),
            QuickRow::LoadGba => s.toggle_resume(Platform::Gba, ResumeKind::Load),
            QuickRow::SaveGba => s.toggle_resume(Platform::Gba, ResumeKind::Save),
            QuickRow::LoadGb => s.toggle_resume(Platform::Gb, ResumeKind::Load),
            QuickRow::SaveGb => s.toggle_resume(Platform::Gb, ResumeKind::Save),
            QuickRow::LoadGbc => s.toggle_resume(Platform::Gbc, ResumeKind::Load),
            QuickRow::SaveGbc => s.toggle_resume(Platform::Gbc, ResumeKind::Save),
            QuickRow::Recents => {
                s.show_recents = !s.show_recents;
                self.restock_recents();
            }
            QuickRow::RomTitle => s.show_rom_title = !s.show_rom_title,
            QuickRow::LidTimeout => { let choices=[3,10,30,0]; let i=choices.iter().position(|v|*v==s.lid_minutes).unwrap_or(0); s.lid_minutes=choices[(i+if right {1}else{3})%4]; },
            QuickRow::ButtonLayout => {}
            QuickRow::ControlPreset => {
                s.button_layout = s.button_layout.step(right);
                if s.button_layout.uses_xy() {
                    s.turbo = false;
                }
            }
            QuickRow::Turbo => {
                if s.button_layout.uses_xy() {
                    // 连发和「XY 替代 LR」互斥：以前这一行在替代布局下会把
                    // 开关静默写回 false（左右怎么按都没反应）。用户明确来
                    // 开连发时，就让出替代布局，保证这一行永远切得动。
                    s.button_layout = slot_store::ButtonLayout::Off;
                    s.turbo = true;
                } else {
                    s.turbo = !s.turbo;
                }
            }
            QuickRow::Rewind => s.rewind = !s.rewind,
            QuickRow::GbPalettes => {
                if !s.gb_palettes {
                    s.gb_palettes = true;
                    s.gb_palette = if right {
                        GbPalette::at(0)
                    } else {
                        GbPalette::at(GbPalette::COUNT - 1)
                    };
                } else if (right && s.gb_palette.index() + 1 >= GbPalette::COUNT)
                    || (!right && s.gb_palette.index() == 0)
                {
                    s.gb_palettes = false;
                } else {
                    s.gb_palette = if right {
                        s.gb_palette.next()
                    } else {
                        s.gb_palette.prev()
                    };
                }
            }
            QuickRow::Shortcuts | QuickRow::DateTime | QuickRow::Mods | QuickRow::ButtonSettings
            | QuickRow::SystemSettings | QuickRow::About | QuickRow::SystemUpgrade | QuickRow::Screen
            | QuickRow::Game | QuickRow::Network | QuickRow::ShelfKeys | QuickRow::ShortcutMap
            | QuickRow::Wifi | QuickRow::Web | QuickRow::SyncStorage | QuickRow::SyncContent
            | QuickRow::Brightness
            | QuickRow::BlueLight
            | QuickRow::FallbackCover
            | QuickRow::ShelfPrev | QuickRow::ShelfNext | QuickRow::ShelfFav | QuickRow::ShelfJump
            | QuickRow::ShortcutSaveState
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
            | QuickRow::ControlUp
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
            | QuickRow::CartTransfer
            | QuickRow::HotspotBand
            | QuickRow::SplitLink
            | QuickRow::Shelf
            | QuickRow::ShelfLook
            | QuickRow::DisplayPanel
            | QuickRow::DisplayEffects
            | QuickRow::Masks
            | QuickRow::ShortcutReset
            | QuickRow::Theme
            | QuickRow::ThemeDefault
            | QuickRow::ThemeWeb
            | QuickRow::ThemeWarm
            // Handled above: it writes `linkSlot/Config/language.txt`, not `slot.state`.
            | QuickRow::Language => return,
        }
        self.persist();
    }
    pub fn apply_at(&mut self, action: Action, now: Millis) {
        self.clock = now as f64;
        self.apply(action);
    }

    fn step_shader(&mut self, right: bool) {
        if !matches!(self.phase, Phase::Inserting { .. } | Phase::Playing { .. }) {
            return;
        }
        let (shader, choices) = match self.platform {
            Platform::Gba => (&mut self.state.shader_gba, &Shader::GBA[..]),
            // FC rides the Game Boy bucket — see `screen_shader` for why.
            Platform::Gb | Platform::Gbc | Platform::Fc | Platform::Sfc | Platform::Md => {
                (&mut self.state.shader_gb, &Shader::GB[..])
            }
            // 同上：街机 / NeoGeo 暂时共用 Game Boy 的预设桶。
            Platform::Arcade | Platform::Neogeo => {
                (&mut self.state.shader_gb, &Shader::GB[..])
            }
        };
        *shader = shader.step(choices, right);
        let said = match *shader {
            Shader::Off => Toast::ShaderOff,
            Shader::Lcd3x => Toast::ShaderLcd3x,
            Shader::Grid => Toast::ShaderGrid,
            Shader::Dot => Toast::ShaderDot,
            Shader::Simpletex => Toast::ShaderSimpletex,
            Shader::FourPass => Toast::ShaderFourPass,
        };
        self.persist();
        self.hud.toast(said, self.now());
    }

    fn adjust(&mut self, action: Action) -> bool {
        if action == Action::MuteToggle {
            self.mute_toggle();
            return true;
        }
        if let Action::ShaderNext | Action::ShaderPrev = action {
            self.step_shader(action == Action::ShaderNext);
            return true;
        }
        if let Action::PaletteNext | Action::PalettePrev = action {
            if self.palette_live && matches!(self.phase, Phase::Playing { .. }) {
                let to = match action {
                    Action::PalettePrev => self.state.gb_palette.prev(),
                    _ => self.state.gb_palette.next(),
                };
                self.state.gb_palette = to;
                self.palette_pending = Some(to);
                self.persist();
                self.hud.toast(Toast::Palette(to), self.now());
            }
            return true;
        }
        if action == Action::ColourCorrectionToggle {
            self.change_setting(QuickRow::ColourCorrection, true);
            let said = match self.state.colour_correction {
                true => Toast::ColourOn,
                false => Toast::ColourOff,
            };
            self.hud.toast(said, self.now());
            return true;
        }
        let s = &self.state;
        let (kind, value) = match action {
            Action::BrightnessUp => (HudKind::Brightness, up(s.brightness, 1, BRIGHTNESS_MAX)),
            Action::BrightnessDown => (HudKind::Brightness, s.brightness.saturating_sub(1)),
            Action::BlueLightUp => (HudKind::BlueLight, up(s.blue_light, 1, BLUE_LIGHT_MAX)),
            Action::BlueLightDown => (HudKind::BlueLight, s.blue_light.saturating_sub(1)),
            Action::VolumeUp => (HudKind::Volume, up(self.level(), VOLUME_STEP, VOLUME_MAX)),
            Action::VolumeDown => (HudKind::Volume, self.level().saturating_sub(VOLUME_STEP)),
            _ => return false,
        };
        if kind == HudKind::Volume {
            self.remember_volume();
        }
        let level = match kind {
            HudKind::Brightness => &mut self.state.brightness,
            HudKind::BlueLight => &mut self.state.blue_light,
            HudKind::Volume if self.headphones => &mut self.state.volume_hp,
            HudKind::Volume => &mut self.state.volume,
            HudKind::Rewind => return false,
        };
        let moved = *level != value;
        *level = value;
        let unmuted = kind == HudKind::Volume && std::mem::take(self.muted_mut());
        let (shown, now) = (self.hud_value(kind, value), self.now());
        self.hud.show(kind, shown, self.muted(), now);
        if let (HudKind::Brightness, Some(power)) = (kind, &mut self.power) {
            power.set_backlight(value);
        }
        if moved || unmuted {
            self.persist_soon();
        }
        true
    }

    fn remember_volume(&mut self) {
        if self.vol_before.len() == 2 {
            self.vol_before.remove(0);
        }
        self.vol_before
            .push((self.level(), self.muted(), self.now()));
    }

    fn mute_toggle(&mut self) {
        let now = self.now();
        if let Some((volume, muted, _)) = self
            .vol_before
            .iter()
            .find(|(_, _, at)| now.saturating_sub(*at) <= MUTE_CHORD_MS)
            .copied()
        {
            *self.level_mut() = volume;
            *self.muted_mut() = muted;
        }
        self.vol_before.clear();
        let muted = !self.muted();
        *self.muted_mut() = muted;
        self.hud
            .show(HudKind::Volume, self.output_volume(), muted, now);
        self.persist_soon();
    }

    fn hud_value(&self, kind: HudKind, value: u8) -> u8 {
        match kind {
            HudKind::Volume => self.output_volume(),
            _ => value,
        }
    }

    pub fn show_rewind(&mut self, fill: u8) {
        let now = self.now();
        self.hud.show(HudKind::Rewind, fill, false, now);
    }

    pub fn hide_rewind(&mut self) {
        self.hud.release_rewind();
    }

    pub fn set_ff(&mut self, ff: FfState) {
        self.hud.set_ff(ff);
    }

    pub fn ff_badge(&self) -> Option<Icon> {
        self.hud.badge()
    }

    pub fn blue_light(&self) -> u8 {
        self.state.blue_light
    }

    pub fn brightness(&self) -> u8 {
        self.state.brightness
    }

    pub fn volume(&self) -> u8 {
        self.level()
    }

    fn level(&self) -> u8 {
        if self.headphones {
            self.state.volume_hp
        } else {
            self.state.volume
        }
    }

    fn level_mut(&mut self) -> &mut u8 {
        if self.headphones {
            &mut self.state.volume_hp
        } else {
            &mut self.state.volume
        }
    }

    pub fn muted(&self) -> bool {
        if self.headphones {
            self.state.muted_hp
        } else {
            self.state.muted
        }
    }

    fn muted_mut(&mut self) -> &mut bool {
        if self.headphones {
            &mut self.state.muted_hp
        } else {
            &mut self.state.muted
        }
    }

    pub fn output_volume(&self) -> u8 {
        if self.muted() {
            0
        } else {
            self.level()
        }
    }

    pub fn hud_icon(&self) -> Icon {
        self.hud.glyph()
    }

    pub fn now(&self) -> Millis {
        self.clock as Millis
    }

    fn flick(&mut self, step: fn(&mut Polaroids)) {
        if let Some(p) = &mut self.polaroids {
            step(p);
        }
    }

    pub fn update(&mut self, dt: f32) {
        // 街机主界面的动画（插板 / attract 闪烁 / token）只在这里推进。
        if let Phase::Arcade { screen } = &mut self.phase {
            screen.tick(dt);
        }
        // 面板上投的币要补给核心（FBNeo 的投币输入就是 SELECT）。
        self.tick_arcade_coins();
        // 简介卡的内容跟着选中板走。
        self.sync_arcade_intro();
        // 街机界面记住机种/板：下次开机直接回到这里。
        if let Phase::Arcade { screen } = &self.phase {
            let key = (screen.platform, screen.index);
            if self.arcade_remembered != Some(key) {
                self.arcade_remembered = Some(key);
                self.remember_arcade();
            }
        }
        // 长按 B 到时间就切进简介框；松手不再触发（press / release 分离）。
        if let Some(at) = self.arcade_b_held {
            let now = self.now();
            let has_intro = self.arcade_has_intro();
            if has_intro
                && now.saturating_sub(at) >= ARCADE_INTRO_HOLD_MS
                && matches!(&self.phase, Phase::Arcade { screen } if !screen.intro_focus)
            {
                if let Phase::Arcade { screen } = &mut self.phase {
                    screen.intro_focus = true;
                    screen.intro_scroll = 0;
                }
                // 保留 `arcade_b_held`：这次长按的松手要被忽略（见上面的 Up 分支）。
            }
        }
        // 柜子不再单独占一页：停在柜子上就直接进街机主界面（快速菜单暂停时除外）。
        if self.arcade_paused.is_none() && matches!(self.phase, Phase::Shelf) {
            if let Some(platform) = self
                .shelves
                .get(self.shelf_at)
                .and_then(|(rack, _)| rack.cabinet())
            {
                self.enter_arcade(platform);
            }
        }
        self.achievement_tick();
        self.notice_tick();
        self.clock += dt as f64 * 1000.0;
        self.tick_folder_hold(self.now());
        self.tick_folder_anim(self.now());
        if self.front_deck.is_some() && self.core_picker.is_none() {
            self.close_front_deck();
        }
        self.update_front_deck();
        self.poll_language_file();
        self.rom_index.poll();
        self.persist_rom_sha_updates();
        // Never touch the card while a game, a menu panel, a link or recent
        // input owns it: the index is allowed to lag, the session is not.
        let idle = self.now().saturating_sub(self.last_input_at) >= 1500;
        self.rom_index.set_paused(
            self.link_active() || !matches!(self.phase, Phase::Shelf) || !idle,
        );
        self.accrue_playtime(dt);
        if self.name_pending && self.shelf_platform.face.is_some() {
            self.name_pending = false;
            self.shelf_named = Some(self.now());
        }
        self.timers();
        self.poll_link();
        self.expire_lost_link();
        self.poll_cart_transfer();
        if let Some(at) = self.transfer_insert_at {
            if self.now().saturating_sub(at) as f32 >= INSERT_S * 1000.0 {
                self.transfer_insert_at = None;
                self.transfer_docket_at = Some(self.now());
            }
        }
        if self.transfer_done_pending {
            let now = self.now();
            if let Some(started) = self.transfer_progress_started {
                if now.saturating_sub(started) >= TRANSFER_MIN_VISIBLE_MS {
                    let received = self.transfer.as_ref().is_some_and(|t| t.received);
                    self.finish_transfer_done(now, received);
                }
            }
        }
        if let Some(at) = self.transfer_eject_at {
            if self.now().saturating_sub(at) as f32 >= EJECT_S * 1000.0 {
                self.transfer_eject_at = None;
                self.transfer_insert_at = None;
                self.transfer_insert_stem = None;
                self.transfer_seated = false;
                self.transfer_progress_started = None;
                self.transfer_done_pending = false;
                self.transfer_docket_at = None;
                self.transfer_done_at = None;
                self.transfer_blank_face = None;
                if let Some(transfer) = &mut self.transfer {
                    if transfer.stage == TransferStage::Duplicate {
                        transfer.reset_after_duplicate();
                    } else if transfer.stage == TransferStage::Done {
                        transfer.reset_after_done();
                    }
                }
            }
        }
        self.poll_shelf_sync();
        let now = self.now();
        let mut drop_intro = false;
        let mut arm_intro = false;
        if let Some(intro) = &self.game_intro {
            if let Some(cancel) = intro.cancel {
                drop_intro = now.saturating_sub(cancel) >= INTRO_CANCEL_MS;
            } else if intro.closing.is_some_and(|since| now.saturating_sub(since) >= INTRO_CLOSE_MS) {
                drop_intro = true;
            } else if intro.closing.is_none()
                && !intro.armed
                && now.saturating_sub(intro.started) >= INTRO_OPEN_MS
            {
                arm_intro = true;
            }
        }
        if drop_intro {
            self.game_intro = None;
            self.utility = None;
        }
        if arm_intro {
            if let Some(intro) = &mut self.game_intro {
                intro.armed = true;
            }
        }
        let ready = self.core_faces_ready();
        if let Some(picker) = &mut self.core_picker {
            if picker.waiting() && (ready || picker.waited(now) >= FACES_WAIT_MS) {
                picker.start(now);
            }
        }
        if self.core_picker.as_ref().is_some_and(|p| p.finished(now)) {
            self.core_picker = None;
        }
        // The Web extension-pack page can add/remove a core while the picker is
        // open.  The options are a snapshot; when the card changes underneath,
        // close the page instead of drawing a chip that is already gone.
        let packs_changed = self.core_picker.as_ref().is_some_and(|picker| {
            let Some(root) = self.root.as_deref() else {
                return false;
            };
            let Some(cart) = self.shelf().carts.get(self.shelf().index) else {
                return false;
            };
            slot_store::available_options(root, cart.platform).as_slice() != picker.options()
        });
        if packs_changed {
            self.core_picker = None;
            self.hud.toast(Toast::PacksChanged, now);
        }
        if !self.on_shelf() {
            self.shelf_mut().release_hold();
        }
        let mut touched = false;
        let mut fresh_launch = false;
        let mut back_to_cabinet = false;
        let at = self.shelf_at;
        let next = match &mut self.phase {
            Phase::Shelf => {
                if let Some(view) = &mut self.folder_view {
                    view.shelf.tick(now);
                    view.shelf.update(dt);
                } else {
                    let shelf = &mut self.shelves[at].1;
                    shelf.tick(now);
                    shelf.update(dt);
                }
                None
            }
            Phase::Inserting {
                cart,
                t,
                core_ready,
                resumed,
                ..
            } => {
                let was = *t;
                *t += dt;
                let at = SEATED_AT - Sfx::Insert.lead();
                touched = !*resumed && was < at && *t >= at;
                let started = *t >= INSERT_S && *core_ready;
                if started {
                    fresh_launch = !*resumed;
                    // 新插进一局（不是开机续玩）：金手指的成就锁归零。
                    // 局内切换/重开核心不算新局，锁要一直留到这次插卡结束。
                    if fresh_launch {
                        self.cheats_used = false;
                    }
                    if self.arcade_return.is_some() {
                        self.arcade_play_at = now;
                        // 核心这会儿才真正起跑：面板上投过的币从现在开始补给它，
                        // 先等它过完开机自检（那时机器还不收币）。
                        self.arcade_coin_at = now.saturating_add(ARCADE_COIN_DELAY_MS);
                    }
                }
                started.then(|| Phase::Playing {
                    cart: std::mem::take(cart),
                })
            }
            Phase::Ejecting { t, .. } => {
                if self.screen <= 0.0 {
                    let was = *t;
                    *t += dt;
                    touched = was < 0.0 && *t >= 0.0;
                }
                if *t < EJECT_S {
                    None
                } else {
                    match self.arcade_return.take() {
                        // 从主界面 START 的游戏退出后回主界面（Main、无币），不是
                        // 书架——回到**出发那块板**（快照由 `arcade_start` 存下），
                        // 而不是光标回第 1 块的全新机台。下标在帧末按 set 名落回。
                        Some(screen) => {
                            back_to_cabinet = true;
                            Some(Phase::Arcade { screen })
                        }
                        None => Some(Phase::Shelf),
                    }
                }
            }
            _ => None,
        };
        if touched {
            self.sfx = Some(match self.phase {
                Phase::Ejecting { .. } => Sfx::Eject,
                _ => Sfx::Insert,
            });
        }
        if let Some(phase) = next {
            let returned_to_shelf =
                matches!(self.phase, Phase::Ejecting { .. }) && matches!(phase, Phase::Shelf);
            self.phase = phase;
            if back_to_cabinet {
                // 快照里的下标属于开局那一刻的板列表，按 set 名落回最新的那份。
                self.reseat_arcade();
            }
            if returned_to_shelf {
                // No fallback-cover refresh is needed; the default label is
                // independent of the exit screenshot.
            }
            self.refused_from = None;
            if matches!(self.phase, Phase::Arcade { .. } | Phase::Shelf) {
                self.arcade_return = None;
                self.arcade_play = None;
                // 机台断电：还没补完的币随这一局作废（不能带到下一块板）。
                self.arcade_coins = 0;
                self.arcade_coin_down = false;
            }
            let seated = match &self.phase {
                Phase::Playing { cart } => Some(cart.clone()),
                _ => None,
            };
            if seated.is_none() {
                self.link_loaded = None;
            }
            self.record_cart(seated);
            if fresh_launch {
                self.record_play_start();
            }
            // Following the host: the cart that has to go in is the peer's,
            // not the one that just came out.
            if returned_to_shelf {
                if let Some((stem, core)) = std::mem::take(&mut self.insert_after_eject) {
                    let platform = self.cart_platform(&stem).unwrap_or(self.platform);
                    if !self.seat_cart(&stem, platform, core) {
                        self.hud.toast(Toast::NoLink, self.now());
                    }
                }
            }
        }
        if self
            .sync_warmup
            .as_mut()
            .is_some_and(|warmup| warmup.finished())
        {
            self.sync_warmup = None;
        }
        let mut insert_sound = false;
        let mut insert_finished = false;
        if let Some(insert) = self.sync_insert.as_mut() {
            let elapsed = now.saturating_sub(insert.started) as f32 / 1000.0;
            if !insert.sounded && elapsed >= SYNC_SEAT_S {
                insert.sounded = true;
                insert_sound = true;
            }
            if elapsed >= SYNC_INSERT_S {
                insert_finished = true;
            }
        }
        if insert_sound {
            self.sfx = Some(Sfx::Insert);
        }
        if insert_finished {
            self.sync_insert = None;
        }
        self.try_launch_pending_sync(now);
        if self.sync_pending.is_some()
            && self.sync_insert.is_none()
            && self.sync_warmup.is_some()
            && matches!(self.shelf_sync, ShelfSync::Idle)
        {
            if self.sync_open_at.is_none() {
                self.sync_open_at = Some(now);
            }
            self.shelf_sync = ShelfSync::Connecting { since: now };
        }
        self.step_screen(dt);
    }

    fn start_sync_after_opening(&mut self, request: SyncRequest, now: Millis) {
        self.sync_pending = Some(request);
        let Some((index, platform, from)) = self.selected_cart_rect() else {
            self.try_launch_pending_sync(now);
            return;
        };
        let Some(face) = self.shelf().face(index) else {
            self.try_launch_pending_sync(now);
            return;
        };
        let (w, h) = slot_ui::seated_box(platform);
        self.start_sync_card_insert((face, w, h), Some(from), now);
    }

    fn try_launch_pending_sync(&mut self, now: Millis) -> bool {
        if self.sync_warmup.is_some()
            || self.sync_insert.is_some()
            || matches!(self.shelf_sync, ShelfSync::Swapping { .. })
        {
            return false;
        }
        let Some(request) = self.sync_pending.take() else {
            return false;
        };
        self.launch_sync_request(request, now);
        self.sync_pop_at = None;
        true
    }

    fn step_screen(&mut self, dt: f32) {
        let lit = matches!(self.phase, Phase::Playing { .. } | Phase::Polaroids { .. });
        let step = if lit {
            dt / POWER_ON_S
        } else {
            -dt / POWER_OFF_S
        };
        self.screen = (self.screen + step).clamp(0.0, 1.0);
        let docked = self.power_menu.is_none()
            && matches!(
                self.phase,
                Phase::Shelf | Phase::Inserting { .. } | Phase::Ejecting { .. }
            );
        let sliding = self.power_menu.is_none()
            && matches!(
                self.phase,
                Phase::Inserting { .. }
                    | Phase::Playing { .. }
                    | Phase::Polaroids { .. }
                    | Phase::Ejecting { .. }
            );
        let reach = if sliding { dt / POWER_ON_S } else { 1.0 };
        self.lift = match docked {
            true => (self.lift - reach).max(0.0),
            false => (self.lift + reach).min(1.0),
        };
    }

    pub fn frame_split(&self) -> Option<f32> {
        match (&self.phase, self.power_menu) {
            (Phase::QuickMenu { .. }, None) => Some(slot_ui::QUICK_SPLIT),
            _ => None,
        }
    }

    pub fn frame_lift(&self) -> f32 {
        self.lift
    }

    pub fn screen_power(&self) -> f32 {
        self.screen
    }

    pub fn set_game_ready(&mut self, ready: bool) {
        self.game_ready = ready;
    }

    pub fn game_ready(&self) -> bool {
        self.game_ready
    }

    pub fn game_visible(&self) -> bool {
        self.game_ready && self.screen > 0.0
    }

    pub fn tick_ms(&mut self, now: Millis) {
        self.clock = self.clock.max(now as f64);
        self.timers();
    }

    fn poll_upgrade(&mut self) {
        let lang = self.language;
        let Some(ui) = self.upgrade_ui.as_ref() else {
            return;
        };
        if !matches!(ui.state, UpgradeUiState::Applying | UpgradeUiState::Rebooting) {
            return;
        }
        let Some(root) = self.root.as_deref() else {
            return;
        };
        let status = crate::upgrade::read_status(root);
        if status.state == "failed" {
            let message = if status.message.is_empty() {
                slot_i18n::t(lang, "device.app.upgrade.write_failed").to_string()
            } else {
                status.message
            };
            if let Some(ui) = self.upgrade_ui.as_mut() {
                ui.state = UpgradeUiState::Failed(message);
            }
            return;
        }
        // The helper only stages files; the clean restart (stop web, unload
        // WiFi, settle saves, release logs, reboot) belongs to this process.
        if status.state == "rebooting" && !self.restarting && !self.powering_off {
            if let Some(ui) = self.upgrade_ui.as_mut() {
                ui.state = UpgradeUiState::Rebooting;
            }
            self.restarting = true;
            self.act_at = self.now() + SHUTDOWN_SHOW_MS;
            self.set_led(LedState::Off);
        }
    }

    fn timers(&mut self) {
        self.poll_follow_ask();
        self.play_hold();
        self.guide_tick();
        self.poll_transfer_header_anim();
        self.poll_about_hold();
        self.poll_wifi();
        self.poll_clock_sync();
        self.poll_sync_storage();
        if self.sync_ui.is_some() && self.now() >= self.sync_refresh_at {
            self.sync_refresh_at = self.now().saturating_add(1000);
            self.refresh_sync_storage_from_disk();
        }
        self.poll_upgrade();
        self.poll_web_start();
        if self.web.is_some() {
            self.poll_web_clock();
        }
        self.poll_wifi_power();
        self.poll_boot_mods();
        if let Some(result) = self.power.as_mut().and_then(|power| power.take_repair_result()) {
            let said = match result {
                RepairResult::Repaired => Toast::RepairDone,
                RepairResult::Clean => Toast::RepairClean,
                RepairResult::Failed => Toast::RepairFailed,
            };
            self.hud.toast(said, self.now());
        }
        self.refresh_shelf_playtime();
        let offer = self.undo_label();
        if let Some(p) = &mut self.polaroids {
            p.set_undo(offer);
        }
        if self.doze_expired() {
            self.on_doze_timeout();
        }
        if self.now() >= self.autosave_at {
            self.autosave();
        }
        if self.now() >= self.card_check_at {
            self.card_check_at = self.now() + CARD_CHECK_MS;
            self.card_read_only = self.power.as_ref().is_some_and(|p| p.card_read_only());
        }
        let failing = self.card_failing.load(Ordering::Relaxed) || self.card_read_only;
        if failing != self.hud.alarmed() {
            eprintln!(
                "slot: card: alarm {} (read-only {})",
                if failing { "on" } else { "off" },
                self.card_read_only
            );
        }
        self.hud.set_alarm(failing, self.now());
        if self.now() >= self.battery_at {
            self.battery_at = self.now() + BATTERY_POLL_MS;
            self.battery = self.power.as_ref().and_then(|p| p.battery());
            if let Some(b) = self.battery {
                self.on_battery(b);
            }
        }
        if self.now() >= self.headphones_at {
            self.headphones_at = self.now() + HEADPHONES_POLL_MS;
            let on = self.power.as_ref().is_some_and(|p| p.headphones());
            if on != self.headphones {
                self.headphones = on;
                self.hud.set_headphones(on);
                let now = self.now();
                self.hud
                    .show(HudKind::Volume, self.output_volume(), self.muted(), now);
            }
        }
        if self.now() >= self.charge_at {
            self.charge_at = self.now() + CHARGE_POLL_MS;
            if let (Some(power), Some(b)) = (self.power.as_ref(), self.battery.as_mut()) {
                b.charge = power.charge();
            }
            let state = self.led_state();
            self.set_led(state);
        }
        if self.now() >= self.wifi_at {
            self.wifi_at = self.now() + WIFI_POLL_MS;
            let connected = crate::wifi::connected();
            if connected && !self.wifi_connected {
                self.begin_clock_sync();
            }
            self.wifi_connected = connected;
        }
        if let Some(GameMenu::Linked {
            since,
            opened: false,
            ..
        }) = self.game_menu
        {
            if self.now().saturating_sub(since) >= LINKED_HOLD_MS {
                self.game_menu = None;
            }
        }
        if let Some(GameMenu::Unplug { since, .. }) = self.game_menu {
            if self.now().saturating_sub(since) >= UNPLUG_HOLD_MS {
                self.game_menu = None;
            }
        }
        if let Some(at) = self.link.as_ref().and_then(|s| s.lost_at) {
            if self.link_client_id() != Some(0) && self.now().saturating_sub(at) >= LINK_LOST_MS {
                self.end_link();
            }
        }
        // A joiner stays on the four-card room page until the host actually
        // starts.  Some input paths (notably A to become ready) used to clear
        // the utility slot, which dropped the joiner back to its own game
        // screen before the match existed.
        if self.link_client_id().is_some()
            && self.link_capacity.is_four()
            && self.link_active()
            && !self.room_started
            && matches!(self.phase, Phase::Playing { .. })
            && self.power_menu.is_none()
            && !self.shutting_down()
        {
            self.utility = Some((ROOM_PANEL, 0));
        }
    }

    pub fn led_state(&self) -> LedState {
        let Some(b) = self.battery else {
            return LedState::Running;
        };
        match b.charge {
            Charge::Charging => LedState::Charging,
            Charge::Full => LedState::Charged,
            _ if b.percent <= BATTERY_LOW => LedState::Low,
            _ => LedState::Running,
        }
    }

    fn set_led(&mut self, state: LedState) {
        if self.shutting_down() && state != LedState::Off {
            return;
        }
        if self.last_led == Some(state) {
            return;
        }
        self.last_led = Some(state);
        if let Some(power) = self.power.as_mut() {
            power.set_led(state);
        }
    }

    fn record_cart(&mut self, cart: Option<String>) {
        let platform = self.seated_cart().map(|c| c.platform);
        // 街机板只在主界面里"插着"，不是卡带：写进 `state.cart` 会让下次开机的
        // 续玩路径去书架里找一块根本不存在的卡带。
        let cart = match platform {
            Some(Platform::Arcade) | Some(Platform::Neogeo) => None,
            _ => cart,
        };
        if self.state.cart == cart && self.state.cart_platform == platform {
            return;
        }
        self.state.cart = cart;
        self.state.cart_platform = platform;
        self.persist();
    }

    fn playtime_counts(&self) -> bool {
        self.state.cart.is_some()
            && self.screen > 0.0
            && !matches!(
                self.phase,
                Phase::Doze { .. } | Phase::Inserting { .. } | Phase::Ejecting { .. }
            )
            && !self.powering_off
            && !self.restarting
            && !self.shutting_down()
    }

    /// 记录一次全新启动（休眠/断点续插不算）。时间取 RTC 的 UTC 秒。
    fn record_play_start(&mut self) {
        let Some(dir) = self.playtime_target() else {
            return;
        };
        let before = crate::playtime::read(&dir);
        let now = self.utc_secs().max(0) as u64;
        if let Err(error) = crate::playtime::record_start(&dir, now) {
            eprintln!("slot: playtime: {error}");
        }
        let after = crate::playtime::read(&dir);
        self.unlock_common_achievements(&after);
        self.achievement_init();
        if self.ach_ready {
            crate::achievements::add_launch(&mut self.ach_totals, before.total_seconds, before.plays);
            if let Some(root) = self.root.clone() {
                let _ = crate::achievements::save_totals(&root, &self.ach_totals);
            }
            self.ach_baseline = Some((dir, before.total_seconds, before.plays));
            self.achievement_evaluate();
        }
    }

    /// Evaluate achievements once the shelves are loaded. Runs at most once per
    /// boot; a missing root or empty shelf defers it to the next frame.
    fn achievement_init(&mut self) {
        if self.ach_ready {
            return;
        }
        let Some(root) = self.root.clone() else {
            return;
        };
        if self.shelves.is_empty() {
            return;
        }
        let (carts, platforms) = self.shelf_achievement_counts();
        self.achievements = crate::achievements::load_unlocks(&root);
        self.ach_totals = crate::achievements::refresh_totals(&root, carts, platforms);
        self.ach_ready = true;
        self.achievement_evaluate();
    }

    fn achievement_tick(&mut self) {
        if !self.ach_ready {
            self.achievement_init();
        }
        self.poll_cloud_merged();
        if self.ach_notices.front().is_some() && self.notice_view().is_none() {
            if let Some((title, detail, badge)) = self.ach_notices.pop_front() {
                self.say_achievement_notice(title, detail, badge);
            }
        }
    }

    /// Announce unlocks that another device merged into the cloud copy.
    /// `linkslot sync` leaves a small marker file; it is consumed once.
    fn poll_cloud_merged(&mut self) {
        let now = self.now();
        if now.saturating_sub(self.cloud_merged_checked) < 1000 {
            return;
        }
        self.cloud_merged_checked = now;
        let Some(root) = self.root.clone() else {
            return;
        };
        let path = root.join("linkSlot/Achievements/cloud-merged.json");
        let Ok(bytes) = std::fs::read(&path) else {
            return;
        };
        let _ = std::fs::remove_file(&path);
        let Ok(doc) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return;
        };
        let Some(entries) = doc.get("entries").and_then(|value| value.as_array()) else {
            return;
        };
        for entry in entries {
            let platform = entry.get("platform").and_then(|value| value.as_str()).unwrap_or_default();
            let sha = entry.get("sha256").and_then(|value| value.as_str()).unwrap_or_default();
            let Some(ids) = entry.get("ids").and_then(|value| value.as_array()) else {
                continue;
            };
            let Ok(Some(set)) = crate::cheevos::load_for_sha(&root, platform, sha) else {
                continue;
            };
            for id in ids.iter().filter_map(|value| value.as_str()) {
                if let Some(rule) = set.rules.iter().find(|rule| rule.id == id) {
                    let badge = crate::cheevos::badge_rgba(&root, &set.game, rule, 44);
                    self.queue_achievement_notice(
                        "云端成就",
                        format!("{} · +{}", rule.title, rule.points),
                        badge,
                    );
                }
            }
        }
    }

    /// Unlock every newly reached achievement, write the file, queue the
    /// notices. A failed write means no notice and a retry next evaluation.
    fn achievement_evaluate(&mut self) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let reached = crate::achievements::evaluate(&self.achievements, &self.ach_totals);
        if reached.is_empty() {
            return;
        }
        let now = self.utc_secs().max(0) as u64;
        match crate::achievements::unlock(&root, &mut self.achievements, &reached, now) {
            Ok(newly) => {
                let title = slot_i18n::t(self.language, "device.app.achievement.unlocked").to_string();
                for achievement in newly {
                    let name = slot_i18n::t(self.language, achievement.name_key);
                    self.ach_notices.push_back((
                        title.clone(),
                        format!("{name} · +{}", achievement.points),
                        None,
                    ));
                }
            }
            Err(error) => eprintln!("slot: achievements: {error}"),
        }
    }

    /// Add the just-flushed playtime delta for the current game and re-evaluate.
    fn achievement_on_playtime(&mut self, dir: &Path) {
        let current = crate::playtime::read(dir);
        self.unlock_common_achievements(&current);
        if !self.ach_ready {
            return;
        }
        let Some((baseline_dir, seconds_before, _plays_before)) = self.ach_baseline.clone() else {
            return;
        };
        if baseline_dir != dir {
            return;
        }
        let now_playtime = current;
        crate::achievements::add_playtime(
            &mut self.ach_totals,
            seconds_before,
            now_playtime.total_seconds,
        );
        self.ach_baseline = Some((
            baseline_dir,
            now_playtime.total_seconds,
            now_playtime.plays,
        ));
        if let Some(root) = self.root.clone() {
            let _ = crate::achievements::save_totals(&root, &self.ach_totals);
        }
        self.achievement_evaluate();
    }

    /// 这一局用过金手指吗？用过就不发成就：rcheevos 的解锁与内置按游戏成就都算。
    ///
    /// 设备级的全局成就（用了多久、多少张卡）不受影响——那些不是"玩出来"的。
    pub(crate) fn achievements_locked(&self) -> bool {
        self.cheats_used
    }

    /// Evaluate the built-in per-ROM achievements from this game's playtime.
    /// These use the same per-game unlock file as RA achievements, so cloud
    /// union sync and rename/SHA identity keep working unchanged.
    fn unlock_common_achievements(&mut self, playtime: &crate::playtime::Playtime) {
        // 金手指开过的这一局不算数。
        if self.achievements_locked() {
            return;
        }
        let Some(root) = self.root.clone() else {
            return;
        };
        let Some(cart) = self.playing_cart().cloned() else {
            return;
        };
        let platform = cart.platform.dir_name().to_string();
        let sha256 = crate::rom_id::digest_hex(&self.cart_hash(&cart.stem, &cart.rom));
        let mut unlocks = crate::cheevos::load_unlocks(&root, &platform, &sha256);
        let now = self.utc_secs().max(0) as u64;
        let mut newly = Vec::new();
        for definition in crate::common_achievements::DEFINITIONS {
            if crate::common_achievements::reached(definition, playtime)
                && !unlocks.unlocks.contains_key(definition.id)
            {
                unlocks.unlocks.insert(definition.id.to_string(), now);
                newly.push(definition);
            }
        }
        if newly.is_empty() {
            return;
        }
        unlocks.schema = crate::cheevos::SCHEMA;
        unlocks.platform = platform;
        unlocks.sha256 = sha256;
        unlocks.updated_at = now;
        if let Err(error) = crate::cheevos::save_unlocks(&root, &unlocks) {
            eprintln!("slot: common achievements: {error}");
            return;
        }
        for definition in newly {
            let rule = crate::common_achievements::rules(self.language)
                .into_iter()
                .find(|rule| rule.id == definition.id);
            let Some(rule) = rule else {
                continue;
            };
            self.queue_achievement_notice(
                rule.title,
                format!("{} · +{}", rule.description, rule.points),
                crate::common_achievements::badge_rgba(definition.id, 44),
            );
        }
    }

    /// Saves are written on eject; rescan the count and re-evaluate then.
    fn achievement_refresh_saves(&mut self) {
        if !self.ach_ready {
            return;
        }
        let Some(root) = self.root.clone() else {
            return;
        };
        self.ach_totals.saves = crate::achievements::count_saves(&root);
        let _ = crate::achievements::save_totals(&root, &self.ach_totals);
        self.achievement_evaluate();
    }

    fn shelf_achievement_counts(&self) -> (u64, u8) {
        let mut carts = 0u64;
        let mut platforms = 0u8;
        for (rack, shelf) in &self.shelves {
            if rack.platform().is_some() {
                let count = shelf.carts.len() as u64;
                if count > 0 {
                    platforms = platforms.saturating_add(1);
                }
                carts = carts.saturating_add(count);
            }
        }
        (carts, platforms)
    }

    fn playtime_target(&self) -> Option<PathBuf> {
        let root = self.root.as_ref()?;
        let stem = self.state.cart.as_deref()?;
        let platform = self.state.cart_platform.unwrap_or(self.platform);
        Some(
            root.join("States")
                .join(platform.dir_name())
                .join(self.core.as_str())
                .join(stem),
        )
    }

    fn accrue_playtime(&mut self, dt: f32) {
        if self.playtime_counts() {
            if self.playtime_dir.is_none() {
                self.playtime_dir = self.playtime_target();
            }
            let millis = (dt.max(0.0).min(1.0) * 1000.0) as u64;
            self.playtime_ms = self.playtime_ms.saturating_add(millis);
            if self.playtime_ms >= 30_000 {
                self.flush_playtime(false);
            }
        } else if self.playtime_ms > 0 {
            self.flush_playtime(true);
        } else {
            self.playtime_dir = None;
        }
    }

    /// Read the selected cartridge's merged playtime lazily. The key check
    /// keeps this off the FAT32 path until the selection/invalidation changes.
    fn refresh_shelf_playtime(&mut self) {
        if !matches!(self.phase, Phase::Shelf) {
            self.shelf_playtime_text.clear();
            self.shelf_playtime_compact.clear();
            self.shelf_playtime_key = None;
            return;
        }
        let Some(stem) = self.selected_stem().map(str::to_string) else {
            self.shelf_playtime_text.clear();
            self.shelf_playtime_compact.clear();
            self.shelf_playtime_key = None;
            return;
        };
        let Some(platform) = self.shelf().carts.get(self.shelf().index).map(|c| c.platform) else {
            self.shelf_playtime_text.clear();
            self.shelf_playtime_compact.clear();
            self.shelf_playtime_key = None;
            return;
        };
        let key = (stem.clone(), platform);
        if self.shelf_playtime_key.as_ref() == Some(&key) {
            return;
        }
        self.shelf_playtime_key = Some(key);
        let seconds = self
            .root
            .as_ref()
            .map(|root| {
                let core = slot_store::core_for_platform(root, &stem, platform);
                let unit_dir = root
                    .join("States")
                    .join(platform.dir_name())
                    .join(core.as_str())
                    .join(&stem);
                let playtime = crate::playtime::read(&unit_dir);
                playtime.total_seconds.max(playtime.seconds)
            })
            .unwrap_or(0);
        self.shelf_playtime_compact = crate::playtime::format_duration(seconds).unwrap_or_default();
        self.shelf_playtime_text = crate::playtime::format_duration(seconds)
            .map(|duration| {
                slot_i18n::t_args(
                    self.language,
                    "device.app.power.playtime",
                    &[("duration", duration.as_str())],
                )
            })
            .unwrap_or_default();
    }

    fn invalidate_shelf_playtime(&mut self) {
        self.shelf_playtime_key = None;
    }

    /// Write the accumulated seconds to `playtime.json`. `all` also drops the
    /// sub-second remainder (used when play stops); periodic flushes keep it.
    fn flush_playtime(&mut self, all: bool) {
        let secs = self.playtime_ms / 1000;
        let mut written_dir = None;
        if secs > 0 {
            if let Some(dir) = self.playtime_dir.clone() {
                if let Err(error) = crate::playtime::add(&dir, secs) {
                    eprintln!("slot: playtime: {error}");
                } else {
                    written_dir = Some(dir);
                }
            }
        }
        if let Some(dir) = written_dir {
            self.achievement_on_playtime(&dir);
        }
        if all {
            self.playtime_ms = 0;
            self.playtime_dir = None;
        } else {
            self.playtime_ms %= 1000;
        }
    }

    pub(crate) fn flush_playtime_now(&mut self) {
        self.flush_playtime(true);
        self.invalidate_shelf_playtime();
        self.achievement_refresh_saves();
    }

    fn persist(&self) {
        let Some(root) = &self.root else {
            return;
        };
        self.state_writer.flush();
        let written = write_slot_state(root, &self.state);
        if let Err(e) = &written {
            eprintln!("slot: slot.state: {e}");
        }
        self.card_failing.store(written.is_err(), Ordering::Relaxed);
    }

    fn persist_soon(&self) {
        if let Some(root) = &self.root {
            self.state_writer.save(root, &self.state);
        }
    }

    pub fn flush_state(&self) {
        self.state_writer.flush();
    }

    pub fn on_core_ready(&mut self) {
        let Phase::Inserting {
            cart, core_ready, ..
        } = &mut self.phase
        else {
            return;
        };
        *core_ready = true;
        let cart = cart.clone();
        self.retire_refused_resume(&cart);
    }

    fn retire_refused_resume(&mut self, stem: &str) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        if snapshot.resume_trusted() {
            return;
        }
        if !self.named_core {
            return;
        }
        let Some(root) = &self.root else {
            return;
        };
        if let Some(h) = self.pending_save.take() {
            let _ = h.join();
        }
        let ring = StateRing::new(root, self.platform, self.core, stem);
        match ring.retire_resume(&format_stamp(self.wall_secs())) {
            Ok(Some(to)) => eprintln!(
                "slot: resume: {} refused this state, moved it to {}",
                self.core.as_str(),
                to.display()
            ),
            Ok(None) => {}
            Err(e) => eprintln!("slot: resume: could not move the refused state aside: {e}"),
        }
    }

    pub fn on_core_failed(&mut self) {
        // 街机：回到 attract 并在 CRT 上留一行"核心缺失"，不弹出书架/eject 动画。
        // 用的是开局那份快照——失败的那块板仍然停在高亮位，换核心后直接再 START。
        if let Some(mut screen) = self.arcade_return.take() {
            screen.note_core_missing();
            screen.stage = crate::arcade::Stage::Attract {
                // 核心没起来：面板上投过的币原数退回，再按 START 时会重新补给核心。
                credits: self.arcade_coins,
                coin_t: 0.0,
                coin_anim: 0.0,
                blink: 0.0,
            };
            self.arcade_coins = 0;
            self.arcade_coin_down = false;
            eprintln!("slot: arcade: core missing, back to attract");
            self.phase = Phase::Arcade { screen };
            self.reseat_arcade();
            return;
        }
        let caught = self.seat();
        let Phase::Inserting { cart, .. } = &mut self.phase else {
            return;
        };
        let cart = std::mem::take(cart);
        self.refuse_out(cart, caught);
    }

    fn refuse_out(&mut self, cart: String, caught: f32) {
        let t = (1.0 - caught) * EJECT_S;
        self.phase = Phase::Ejecting { cart, t };
        self.refused_from = Some(t);
    }

    pub fn refuse(&mut self) {
        self.refusal = Some(Refusal::started(self.now()));
    }

    pub fn refusal_active(&self, now: Millis) -> bool {
        self.refusal.is_some_and(|r| r.active(now))
    }

    pub fn seat(&self) -> f32 {
        match &self.phase {
            Phase::Shelf => 0.0,
            Phase::Inserting { t, resumed, .. } => {
                if *resumed {
                    1.0
                } else {
                    (t / SEATED_AT).clamp(0.0, 1.0)
                }
            }
            Phase::Ejecting { t, .. } => 1.0 - (t / EJECT_S).clamp(0.0, 1.0),
            _ => 1.0,
        }
    }

    pub fn draw(&self, out: &mut Vec<Draw>) {
        if let Some(index) = self.power_menu {
            self.draw_power_menu(index, out);
            return;
        }
        if self.game_intro.is_some() {
            self.draw_intro_scene(out);
            // Keep transient feedback (for example a failed delete) visible on
            // the intro, where the general HUD pass below is not reached.
            if self.hud.toast_visible(self.now()) {
                self.hud.draw(out);
            }
            // The confirmation lives above the intro, and the intro branch
            // returns before the general overlay section below.
            self.draw_cart_delete_confirm(out);
            return;
        }
        if self.shutting_down() {
            out.push(Draw::Rect {
                x: 0.0,
                y: 0.0,
                w: OUT_W as f32,
                h: OUT_H as f32,
                colour: [0.0, 0.0, 0.0, 1.0],
            });
            let which = if self.repairing {
                PowerChoice::Repair
            } else if self.restarting {
                PowerChoice::Restart
            } else {
                PowerChoice::PowerOff
            };
            if let Some((tex, w, h)) = self.shutdown_faces.get(which.index()).copied() {
                out.push(Draw::Tex {
                    x: ((OUT_W - w) / 2) as f32,
                    y: ((OUT_H - h) / 2) as f32,
                    w: w as f32,
                    h: h as f32,
                    tex,
                    alpha: 1.0,
                });
            }
            return;
        }
        match &self.phase {
            Phase::SetClock {
                picker, from_menu, ..
            } => {
                let (line, hint) = match self.clock_faces {
                    Some((line, hint)) => (Some(line), Some(hint)),
                    None => (None, None),
                };
                let back = self
                    .quick_menu_faces
                    .as_ref()
                    .filter(|_| *from_menu)
                    .map(|f| f.legend[0]);
                picker.draw(line, hint, back, self.language, out);
                return;
            }
            Phase::QuickMenu { row } => {
                QuickMenu {
                    row: *row,
                    values: QuickRow::ALL.map(|r| self.quick_value(r)),
                    clock: self.quick_clock_faces,
                    fc_mask_value: self.fc_mask_value,
                    gb_mask_value: self.gb_mask_value,
                    gbc_mask_value: self.gbc_mask_value,
                    sfc_mask_value: self.sfc_mask_value,
                    mods_value: self.quick_mods_faces,
                    version_value: self.quick_version_faces,
                    chord_values: self.quick_chord_values.clone(),
                    platform_chip: self.quick_platform_chip(),
                    faces: self.quick_menu_faces.as_ref(),
                }
                .draw(out);
                StatusBar {
                    clock: self.shelf_clock,
                    battery: self.battery,
                    percent: self.battery_percent,
                    bolt: self.bolt,
                    wifi: self.wifi_face,
                    wifi_on: self.wifi_connected,
                }
                .draw_compact(out);
            }
            Phase::Arcade { .. } => self.draw_arcade(out),
            Phase::Service { state } => self.draw_service(state, out),
            Phase::Shelf => {
                let accent = self.shelves[self.shelf_at].0.accent();
                let kind = self.shelves[self.shelf_at].0.collection_kind();
                let plate = self.collection_slot_back(kind);
                // The transfer room keeps its card over the shelf; the whole
                // row drops below it so a tall cart cannot rise into the card.
                let room_lift = self.transfer_shelf_lift();
                // An uploaded per-machine backdrop (or a wallpaper) goes on top
                // of the console ground; with nothing uploaded the flat ground
                // stays exactly as it was.  The cabinet racks (Arcade / NeoGeo)
                // keep the flat stage: they have no backdrop slot of their own.
                let cabinet = self.shelves[self.shelf_at].0.cabinet();
                match self.collection_backdrop(kind).filter(|_| cabinet.is_none()) {
                    Some(tex) => draw_backdrop(
                        Some(tex),
                        None,
                        accent,
                        kind,
                        self.collection_overlay(kind),
                        out,
                    ),
                    None => self.draw_flat_shelf_ground(out),
                }
                // 柜子不是卡带架：它没有卡带行，本阶段先画一块占位面板（4b 换成
                // `slot_ui::cabinet` 的小柜）。
                if let Some(platform) = cabinet {
                    self.draw_cabinet_placeholder(accent, platform, out);
                    StatusBar {
                        clock: self.shelf_clock,
                        battery: self.battery,
                        percent: self.battery_percent,
                        bolt: self.bolt,
                        wifi: self.wifi_face,
                        wifi_on: self.wifi_connected,
                    }
                    .draw(out);
                    if !self.core_picker_shown().is_some()
                        && self.game_menu.is_none()
                        && self.utility.is_none()
                        && !self.transfer_seated
                    {
                        draw_shelf_legend(&self.cabinet_legend.0, &self.cabinet_legend.1, out);
                    }
                    return;
                }
                match (self.core_picker_shown(), self.selected_stem()) {
                    (Some(picker), Some(stem)) => {
                        let open = ease(picker.openness(self.now()));
                        let dim = 1.0 + (CORE_PICKER_DIM - 1.0) * open;
                        self.shelf().draw_row_lifted(
                            Some(stem),
                            0.0,
                            CORE_PICKER_RECEDE * open,
                            dim,
                            room_lift,
                            out,
                        );
                        draw_empty_slot_with(plate, out);
                    }
                    _ if self.transfer_seated => {
                        // A clean, slightly dim ground keeps the card, stream
                        // and percentage readable over a busy shelf.
                        out.push(Draw::Rect {
                            x: 0.0,
                            y: 0.0,
                            w: OUT_W as f32,
                            h: OUT_H as f32,
                            colour: [0.015, 0.025, 0.045, 0.62],
                        });
                        let seat = self.transfer_card_seat().unwrap_or(1.0);
                        // `incoming` identifies the receiving side even if a
                        // state transition happens before/after `received` is
                        // set.  Once the received cart has been reloaded on
                        // Done, use the real shelf card again.
                        let preview = self.transfer.as_ref().is_some_and(|transfer| {
                            transfer.incoming.is_some()
                                && (transfer.stage != TransferStage::Done
                                    || self.transfer_done_pending)
                        });
                        if preview {
                            // Always use the offer's title and shell while the
                            // receiver is still receiving.  A same-named local
                            // cart must not be mistaken for the incoming card.
                            self.draw_transfer_preview(seat, out);
                        } else if let Some(stem) = self
                            .transfer_insert_stem
                            .as_deref()
                            .filter(|stem| self.shelf().find(stem).is_some())
                        {
                            self.shelf()
                                .draw_row_lifted(Some(stem), 0.0, seat, 0.55, room_lift, out);
                            self.chrome_at(stem, seat, seat, out);
                        } else {
                            self.draw_transfer_preview(seat, out);
                        }
                    }
                    _ => {
                        let swapping = (self.sync_hold_capability
                            && self.auto_cloud_card.is_some()
                            && matches!(
                                self.shelf_sync,
                                ShelfSync::Holding { .. } | ShelfSync::Unholding { .. }
                            ))
                            || (self.sync_swap_card.is_some()
                                && matches!(self.shelf_sync, ShelfSync::Swapping { .. }));
                        let opening = matches!(
                            self.shelf_sync,
                            ShelfSync::Holding { .. }
                                | ShelfSync::Opening { .. }
                                | ShelfSync::Unholding { .. }
                        );
                        let card_away =
                            self.sync_insert.is_some() || self.sync_card.is_some();
                        let hidden = if swapping || opening || card_away {
                            self.selected_stem()
                        } else {
                            None
                        };
                        // The sheet is deliberately see-through; dim the shelf
                        // cards behind it so the ghost stays quiet.
                        let shelf_dim = if matches!(
                            &self.shelf_sync,
                            ShelfSync::Running { .. }
                                | ShelfSync::Connecting { .. }
                                | ShelfSync::Settling { .. }
                        ) {
                            0.35
                        } else {
                            1.0
                        };
                        self.shelf().draw_row_lifted(
                            hidden,
                            self.shelf_shake(),
                            0.0,
                            shelf_dim,
                            room_lift,
                            out,
                        );
                        if hidden.is_none() {
                            self.draw_favorite_star(out);
                        }
                        if self.sync_insert.is_some() {
                            // Same sandwich as the normal launch: plastic back,
                            // nameplate, the incoming network cartridge, then
                            // the plastic front.  Without this the slot itself
                            // disappears during the sync insert.
                            slot_ui::draw_slot_back_layer(out);
                            slot_ui::draw_slot_plate(plate, 1.0, out);
                            self.draw_sync_insert(out);
                            slot_ui::draw_slot_front_layer(out);
                        } else {
                            draw_empty_slot_with(plate, out);
                            // A nameplate carries the rack's name itself
                            // (built-in plates and upstream's slot_back art
                            // both do); fall back to printed text without one.
                            if plate.is_none() {
                                draw_slot_name(
                                    self.shelf_platform,
                                    self.slot_name_alpha(),
                                    out,
                                );
                            }
                        }
                    }
                }
                // The sync sheet owns the whole screen; its semi-transparent
                // background should show the shelf, not a half-cut clock and
                // battery strip above the panel.
                let sheet_up = matches!(
                    &self.shelf_sync,
                    ShelfSync::Running { .. }
                        | ShelfSync::Connecting { .. }
                        | ShelfSync::Settling { .. }
                );
                if !sheet_up {
                    StatusBar {
                        clock: self.shelf_clock,
                        battery: self.battery,
                        percent: self.battery_percent,
                        bolt: self.bolt,
                        wifi: self.wifi_face,
                        wifi_on: self.wifi_connected,
                    }
                    .draw(out);
                }
                self.draw_shelf_sync(out);
                // Legend keys only work while the shelf owns the pad; overlays
                // draw their own hints.
                let covered = self.core_picker_shown().is_some()
                    || self.game_menu.is_some()
                    || self.utility.is_some()
                    || self.keyboard.is_some()
                    || self.search_results.is_some()
                    || self.sync_insert.is_some()
                    || self.transfer_view().is_some()
                    || !matches!(self.shelf_sync, ShelfSync::Idle);
                if !covered {
                    // In the transfer room the row sits low enough to meet the
                    // slot; its playtime plate would land on the cartridge.
                    if self.transfer.is_none() {
                        self.draw_shelf_playtime(out);
                    }
                    // The room has its own keys: A sends the selected cart and
                    // M leaves.  The shelf's Y/X/B hints would be dead there.
                    let legend = if self.transfer.is_some() {
                        &self.transfer_legend
                    } else {
                        &self.shelf_legend
                    };
                    draw_shelf_legend(&legend.0, &legend.1, out);
                }
            }
            Phase::About => {
                draw_about(self.about_face, out);
                self.hud.draw(out);
                return;
            }
            Phase::Inserting {
                cart, resumed, t, ..
            } => {
                // 街机不是卡带：不画"卡带滑入 + 机种牌"，只做 180ms 的黑场 +
                // 顶部一条 accent 闪（等价于 CRT 消磁），然后交给 `chrome` 起亮。
                if self.arcade_return.is_some() {
                    // 和街机界面同一支红强调（原来是机种青绿，和新的纸白柜不搭）。
                    let accent = slot_ui::switch_style::accent();
                    let elapsed = *t;
                    let open = ease(self.seat());
                    out.push(Draw::Rect {
                        x: 0.0,
                        y: 0.0,
                        w: OUT_W as f32,
                        h: OUT_H as f32,
                        colour: [0.0, 0.0, 0.0, 1.0],
                    });
                    out.push(Draw::Rect {
                        x: 0.0,
                        y: 0.0,
                        w: OUT_W as f32,
                        h: 3.0,
                        colour: [
                            accent[0] as f32 / 255.0,
                            accent[1] as f32 / 255.0,
                            accent[2] as f32 / 255.0,
                            open,
                        ],
                    });
                    // 载入条：核心装 ROM 的时候这里是唯一反馈。
                    // 进度是"爬升"的（0.73 s 内到 95%），核心就绪那一刻相位直接
                    // 换到 Playing，所以不会停在 95%；流光表示它还在干活。
                    let track = slot_ui::cabinet::Rect::new(180.0, 296.0, 360.0, 6.0);
                    let track_colour = switch_colour(slot_ui::switch_style::surface_border());
                    out.push(Draw::Rect {
                        x: track.x,
                        y: track.y,
                        w: track.w,
                        h: track.h,
                        colour: track_colour,
                    });
                    let fill = ((elapsed / crate::app::INSERT_S) * 0.95).clamp(0.0, 0.95);
                    let accent_f = [
                        accent[0] as f32 / 255.0,
                        accent[1] as f32 / 255.0,
                        accent[2] as f32 / 255.0,
                        1.0,
                    ];
                    if fill > 0.0 {
                        out.push(Draw::Rect {
                            x: track.x,
                            y: track.y,
                            w: track.w * fill,
                            h: track.h,
                            colour: accent_f,
                        });
                        // 流光：沿已填充部分来回扫，证明没有卡死。
                        let span = track.w * fill;
                        let sweep = 56.0_f32;
                        if span > sweep {
                            let travel = (span - sweep).max(1.0);
                            let phase = (self.now() as f32 / 900.0).fract();
                            let x = track.x + (phase * travel).min(travel);
                            out.push(Draw::Rect {
                                x,
                                y: track.y,
                                w: sweep,
                                h: track.h,
                                colour: [1.0, 1.0, 1.0, 0.22],
                            });
                        }
                    }
                    if let Some((tex, w, h)) = self.arcade_faces.loading {
                        out.push(Draw::Tex {
                            x: track.x + (track.w - w as f32) / 2.0,
                            y: track.y - h as f32 - 12.0,
                            w: w as f32,
                            h: h as f32,
                            tex,
                            alpha: 1.0,
                        });
                    }
                    self.hud.draw(out);
                    return;
                }
                if !resumed {
                    let accent = self.shelves[self.shelf_at].0.accent();
                    let kind = self.shelves[self.shelf_at].0.collection_kind();
                    draw_backdrop(
                        self.collection_backdrop(kind),
                        self.shelf_backdrop,
                        accent,
                        kind,
                        self.collection_overlay(kind),
                        out,
                    );
                    self.shelf()
                        .draw_row(Some(cart), 0.0, self.seat(), 1.0, out);
                }
                self.chrome(cart, self.seat(), out);
            }
            Phase::Ejecting { cart, .. } => {
                let accent = self.shelves[self.shelf_at].0.accent();
                let kind = self.shelves[self.shelf_at].0.collection_kind();
                draw_backdrop(
                    self.collection_backdrop(kind),
                    self.shelf_backdrop,
                    accent,
                    kind,
                    self.collection_overlay(kind),
                    out,
                );
                self.shelf()
                    .draw_row(Some(cart), 0.0, self.seat(), 1.0, out);
                self.chrome(cart, self.seat(), out);
            }
            Phase::Playing { cart } if self.screen < 1.0 => self.chrome(cart, 0.0, out),
            Phase::Playing { .. } => {
                self.push_game(out);
                if self.arcade_playing() {
                    self.draw_arcade_plaque(out);
                }
            }
            Phase::Polaroids { .. } => {
                self.push_game(out);
                if let Some(p) = &self.polaroids {
                    p.draw(
                        self.battery,
                        self.battery_percent,
                        self.bolt,
                        self.shelf_clock,
                        out,
                    );
                }
            }
            Phase::Doze { .. } => {
                out.push(Draw::Rect {
                    x: 0.0,
                    y: 0.0,
                    w: OUT_W as f32,
                    h: OUT_H as f32,
                    colour: [0.0, 0.0, 0.0, 1.0],
                });
                return;
            }
        }
        if let Some(picker) = self.core_picker_shown() {
            self.draw_core_picker(&picker, out);
        }
        if self.front_deck.is_some() {
            self.draw_front_deck(out);
        }
        if let Some(menu) = self.game_menu {
            self.draw_game_menu(menu, out);
        }
        self.draw_cart_transfer(out);
        self.hud.draw(out);
        if self.link_popup_open() {
            if let Some((tex, _, _)) = self.link_confirm_face {
                out.push(Draw::Tex {
                    x: 0.0,
                    y: 0.0,
                    w: OUT_W as f32,
                    h: OUT_H as f32,
                    tex,
                    alpha: 1.0,
                });
            }
        }
        if self.cart_delete_confirm {
            self.draw_cart_delete_confirm(out);
        }
    }

    fn draw_cart_delete_confirm(&self, out: &mut Vec<Draw>) {
        if !self.cart_delete_confirm {
            return;
        }
        if let Some((tex, _, _)) = self.cart_delete_face {
            out.push(Draw::Tex {
                x: 0.0,
                y: 0.0,
                w: OUT_W as f32,
                h: OUT_H as f32,
                tex,
                alpha: 1.0,
            });
        }
    }

    pub fn screen_shake(&self) -> f32 {
        self.shake_at(self.now())
    }

    pub fn shake_at(&self, now: Millis) -> f32 {
        self.shake_when(matches!(self.phase, Phase::Playing { .. }), now)
    }

    pub fn shelf_shake(&self) -> f32 {
        self.shake_when(self.on_shelf() && self.core_picker.is_none(), self.now())
    }

    fn shake_when(&self, mine: bool, now: Millis) -> f32 {
        if !mine {
            return 0.0;
        }
        self.refusal.map_or(0.0, |r| r.offset(now))
    }

    fn push_game(&self, out: &mut Vec<Draw>) {
        if self.game_visible() {
            out.push(Draw::Game);
        }
        // The selected machine's mask sits directly on the picture: menus and
        // toasts are pushed later, so they stay readable on top of it.
        if self.game_visible() && self.mask_wanted() {
            if let Some(tex) = self.fc_mask_face {
                out.push(Draw::Tex {
                    x: 0.0,
                    y: 0.0,
                    w: OUT_W as f32,
                    h: OUT_H as f32,
                    tex,
                    alpha: 1.0,
                });
            }
        }
    }

    fn chrome(&self, stem: &str, dim: f32, out: &mut Vec<Draw>) {
        self.chrome_at(stem, dim, self.seat(), out);
    }

    fn chrome_at(&self, stem: &str, dim: f32, seat: f32, out: &mut Vec<Draw>) {
        let Some((cart, face)) = self.shelf().find(stem) else {
            return;
        };
        let alpha = self.alert_alpha();
        let (rest, scale) = self.shelf().selected_at();
        let kind = self.shelves[self.shelf_at].0.collection_kind();
        SlotChrome {
            cart,
            face,
            rest,
            scale,
            lift: self.transfer_shelf_lift(),
            seat,
            alert: self.alert_face.filter(|_| alpha > 0.0).map(|t| (t, alpha)),
            dim,
            screen: self.screen,
            game: self.game_ready,
            plate: self.collection_slot_back(kind),
        }
        .draw(out);
    }

    pub fn alert_visible(&self) -> bool {
        self.alert_alpha() > 0.0
    }

    pub fn alert_alpha(&self) -> f32 {
        let (Some(from), Phase::Ejecting { t, .. }) = (self.refused_from, &self.phase) else {
            return 0.0;
        };
        let span = EJECT_S - from;
        if span <= 0.0 {
            return 0.0;
        }
        let u = ((t - from) / span).clamp(0.0, 1.0);
        ((ALERT_GONE - u) / (ALERT_GONE - ALERT_HOLD)).clamp(0.0, 1.0)
    }

    pub fn set_alert_face(&mut self, face: TexId) {
        self.alert_face = Some(face);
    }

    pub fn set_shutdown_faces(&mut self, faces: Vec<(TexId, u32, u32)>) {
        self.shutdown_faces = faces;
    }

    pub fn set_power_menu_faces(
        &mut self,
        cards: [(TexId, u32, u32); 2],
        labels: Vec<[(TexId, u32, u32); 2]>,
        icons: Vec<[(TexId, u32, u32); 2]>,
        title: (TexId, u32, u32),
    ) {
        self.power_cards = Some(cards);
        self.power_labels = labels;
        self.power_icons = icons;
        self.power_title = Some(title);
    }

    pub fn set_power_panel_face(&mut self, panel: (TexId, u32, u32)) {
        self.power_panel = Some(panel);
    }

    pub fn set_core_picker_title(&mut self, tex: TexId, w: u32, h: u32) {
        self.core_picker_title = Some((tex, w, h));
    }

    pub fn set_core_board_faces(&mut self, board: TexId, lid: TexId) {
        self.core_board_face = Some(board);
        self.core_lid_face = Some(lid);
        self.core_faces_stem = self.selected_stem().map(str::to_string);
    }

    pub fn set_core_tray_face(&mut self, tray: TexId) {
        self.core_tray_face = Some(tray);
    }

    pub fn set_core_tray_label(&mut self, label: (TexId, u32, u32)) {
        self.core_tray_label = Some(label);
    }

    pub fn set_core_highlight_face(&mut self, face: TexId) {
        self.core_highlight_face = Some(face);
    }

    pub fn set_core_selection_glow(&mut self, face: TexId) {
        self.core_selection_glow = Some(face);
    }

    pub fn set_core_selection_caret(&mut self, face: TexId) {
        self.core_selection_caret = Some(face);
    }

    pub fn set_core_running_face(&mut self, face: (TexId, u32, u32)) {
        self.core_running_face = Some(face);
    }

    pub fn set_network_face(&mut self, face: TexId) {
        self.network_face = Some(face);
    }

    pub fn set_network_face_off(&mut self, face: TexId) {
        self.network_face_off = Some(face);
    }

    /// Drop any in-flight swap so reopening the picker starts from a still
    /// chip instead of sliding in from a stale face.
    pub fn clear_sync_picker_swap(&mut self) {
        self.sync_picker_prev = None;
        self.sync_picker_swap = None;
    }

    /// Publish the new picker face together with the one it replaces so the
    /// chip can slide instead of snapping.
    pub fn set_sync_picker_faces(
        &mut self,
        face: TexId,
        previous: Option<TexId>,
        lit: Option<TexId>,
    ) {
        let changed = self.sync_picker_face != Some(face);
        self.sync_picker_face = Some(face);
        if lit.is_some() {
            self.sync_picker_face_lit = lit;
        }
        if changed && previous.is_some() {
            self.sync_picker_prev = previous;
            self.sync_picker_swap = Some(self.now());
        }
    }

    /// The manual mod path has no cloud card; its running state is the
    /// persistent 378x40 small status row in the top stack.
    pub fn mods_running_active(&self) -> bool {
        matches!(
            &self.shelf_sync,
            ShelfSync::Running { request, .. }
                if request.mode != SyncRequestMode::Cloud && request.ui.is_none()
        )
    }

    /// The settled 378x40 small result line.
    pub fn sync_result_active(&self) -> bool {
        matches!(self.shelf_sync, ShelfSync::Result { .. })
    }

    pub fn sync_small_active(&self) -> bool {
        self.sync_result_active() || self.mods_running_active()
    }

    pub fn sync_result_face(&self) -> Option<SyncFace> {
        self.sync_faces.result
    }

    pub fn sync_status_face(&self) -> Option<SyncFace> {
        self.sync_faces.status
    }

    pub fn sync_picker_open(&self) -> bool {
        self.sync_picker.is_some()
    }

    pub fn sync_highlight_open(&self) -> bool {
        matches!(
            self.shelf_sync,
            ShelfSync::Holding { .. }
                | ShelfSync::Unholding { .. }
                | ShelfSync::Opening { .. }
        )
    }

    /// Name shown on the GBA cloud-sync module.
    pub fn network_label(&self) -> String {
        let lang = self.language;
        self.sync_mods
            .get(self.sync_mod_index)
            .map(|choice| choice.name.clone())
            .unwrap_or_else(|| slot_i18n::t(lang, "device.app.shelf.cloud").to_string())
    }

    /// Optional chip cover shipped by the selected sync mod.
    pub fn sync_cover_path(&self) -> Option<PathBuf> {
        let choice = self.sync_mods.get(self.sync_mod_index)?;
        if choice.cloud {
            return None;
        }
        let root = self.root.as_ref()?;
        let path = root.join("linkSlot/mods").join(&choice.mod_id).join("sync-chip.png");
        path.is_file().then_some(path)
    }

    fn open_sync_picker(&mut self) {
        if self.sync_picker.is_some() || self.sync_mods.is_empty() {
            return;
        }
        self.sync_picker = Some(SyncPicker {
            original: self.sync_mod_index,
            since: self.now(),
        });
    }

    fn sync_picker_input(&mut self, action: Action) {
        match action {
            Action::GbaDown(Btn::Up) => self.step_sync_mod(-1),
            Action::GbaDown(Btn::Down) => self.step_sync_mod(1),
            Action::GbaDown(Btn::A) => self.sync_picker = None,
            Action::GbaDown(Btn::B) => {
                if let Some(picker) = self.sync_picker.take() {
                    self.sync_mod_index = picker.original;
                }
            }
            _ => {}
        }
    }

    fn selected_sync_pick(&self) -> Option<SyncPick> {
        let choice = self.sync_mods.get(self.sync_mod_index)?;
        if choice.cloud {
            return None;
        }
        Some(SyncPick::Mod {
            mod_id: choice.mod_id.clone(),
            action_id: choice.action_id.clone(),
            ui: choice.ui.clone(),
        })
    }

    pub fn set_core_part_faces(
        &mut self,
        sockets: Vec<TexId>,
        chips: Vec<Vec<TexId>>,
        blanks: Vec<TexId>,
        shadow: TexId,
    ) {
        self.core_socket_faces = sockets;
        self.core_chip_faces = chips;
        self.core_blank_chip_faces = blanks;
        self.core_chip_shadow_face = Some(shadow);
    }

    pub fn set_core_legend_faces(&mut self, faces: Vec<(TexId, u32)>) {
        self.core_legend_faces = faces;
    }

    pub fn set_link_menu_faces(&mut self, faces: Vec<(TexId, u32, u32)>) {
        self.link_menu_faces = faces;
    }

    pub fn set_link_capacity_faces(&mut self, faces: Vec<(TexId, u32, u32)>) {
        self.link_capacity_faces = faces;
    }

    pub fn set_link_mode_faces(&mut self, faces: Vec<(TexId, u32, u32)>) {
        self.link_mode_faces = faces;
    }

    pub fn set_link_band_faces(&mut self, faces: Vec<(TexId, u32, u32)>) {
        self.link_band_faces = faces;
    }

    pub fn set_link_band_blocks(&mut self, faces: Vec<(TexId, u32, u32)>) {
        self.link_band_blocks = faces;
    }

    pub fn set_link_linked_face(&mut self, face: (TexId, u32, u32)) {
        self.link_linked_face = Some(face);
    }

    pub fn set_link_dialog_faces(&mut self, confirm: (TexId, u32, u32)) {
        self.link_confirm_face = Some(confirm);
    }

    pub fn set_cart_delete_face(&mut self, face: (TexId, u32, u32)) {
        self.cart_delete_face = Some(face);
    }

    pub fn link_popup_open(&self) -> bool {
        self.link_popup.is_some()
    }

    /// Show the non-blocking notice.  A second one replaces the first: two
    /// stacked cards under the bar would be harder to read than either alone.
    pub fn say_notice(&mut self, title: impl Into<String>, detail: impl Into<String>) {
        let title = title.into();
        let detail = detail.into();
        if self.notice_kind() == Some(NoticeKind::Achievement) && self.notice_view().is_some() {
            if self.deferred_notices.len() >= 8 {
                self.deferred_notices.pop_front();
            }
            self.deferred_notices.push_back((title, detail));
            return;
        }
        self.notice = Some((title, detail, self.now(), NoticeKind::Info, None));
    }

    /// Queue an achievement notice; the current one is never replaced.
    pub(crate) fn queue_achievement_notice(
        &mut self,
        title: impl Into<String>,
        detail: impl Into<String>,
        badge: Option<Vec<u8>>,
    ) {
        self.ach_notices.push_back((title.into(), detail.into(), badge));
    }

    fn notice_tick(&mut self) {
        if self.notice_view().is_some() || !self.ach_notices.is_empty() {
            return;
        }
        let Some((title, detail)) = self.deferred_notices.pop_front() else {
            return;
        };
        self.notice = Some((title, detail, self.now(), NoticeKind::Info, None));
    }

    /// 成就解锁通知：完整显示 5 秒，只允许 SELECT 提前关闭。
    pub(crate) fn say_achievement_notice(
        &mut self,
        title: impl Into<String>,
        detail: impl Into<String>,
        badge: Option<Vec<u8>>,
    ) {
        self.notice = Some((
            title.into(),
            detail.into(),
            self.now(),
            NoticeKind::Achievement,
            badge,
        ));
    }

    fn notice_kind(&self) -> Option<NoticeKind> {
        self.notice.as_ref().map(|(_, _, _, kind, _)| *kind)
    }

    /// `(title, detail, shown_at)` while the notice is still on screen.
    pub fn notice_view(&self) -> Option<(&str, &str, Millis)> {
        let (title, detail, shown, _kind, _badge) = self.notice.as_ref()?;
        if self.now().saturating_sub(*shown) >= slot_ui::notice::NOTICE_MS {
            return None;
        }
        Some((title.as_str(), detail.as_str(), *shown))
    }

    /// 当前通知的徽章 RGBA（成就通知才有）。
    pub fn notice_badge(&self) -> Option<&[u8]> {
        self.notice
            .as_ref()
            .and_then(|(_, _, _, _, badge)| badge.as_deref())
    }

    pub fn clear_notice(&mut self) {
        self.notice = None;
    }

    /// Update the measured progress shown on the achievement page.
    pub fn set_achievement_progress(&mut self, progress: Vec<(u32, u32, u32)>) {
        // 这一局用过金手指：进度条也别再往前走，不然只涨不亮更像坏了。
        if self.achievements_locked() {
            return;
        }
        let mut map = std::collections::HashMap::with_capacity(progress.len());
        for (numeric, value, target) in progress {
            if target > 0 {
                map.insert(numeric, (value.min(target), target));
            }
        }
        if let (Some(rules), Some(view)) = (&self.game_ach_rules, &mut self.game_ach_view) {
            for (rule, row) in rules.iter().zip(view.iter_mut()) {
                // Built-in per-ROM rules are not in the rcheevos runtime map.
                if rule.numeric >= crate::common_achievements::NUMERIC_BASE {
                    continue;
                }
                row.progress = map.get(&rule.numeric).copied();
            }
        }
        self.ach_progress = map;
    }

    pub fn set_link_step_faces(&mut self, faces: Vec<(TexId, u32, u32)>) {
        self.link_step_faces = faces;
    }

    pub fn set_link_fail_faces(&mut self, faces: Vec<(TexId, u32, u32)>) {
        self.link_fail_faces = faces;
    }

    pub fn set_link_legend_faces(&mut self, faces: Vec<(TexId, u32)>) {
        self.link_legend_faces = faces;
    }

    pub fn set_link_sprites(&mut self, sprites: LinkSprites) {
        self.link_sprites = Some(sprites);
    }

    pub fn link_sprites_ready(&self) -> bool {
        self.link_sprites.is_some()
    }

    pub fn link_sprites(&self) -> Option<&crate::link_screen::LinkSprites> {
        self.link_sprites.as_ref()
    }

    /// The shelf behind the intro: the selected cart is hidden and drawn by
    /// the animation itself, so the rack must stay on screen underneath it.
    fn draw_intro_scene(&self, out: &mut Vec<Draw>) {
        let accent = self.shelves[self.shelf_at].0.accent();
        let kind = self.shelves[self.shelf_at].0.collection_kind();
        let plate = self.collection_slot_back(kind);
        self.draw_flat_shelf_ground(out);
        let Some(intro) = &self.game_intro else {
            return;
        };
        let now = self.now();
        let progress = |elapsed: Millis| (elapsed as f32 / INTRO_OPEN_MS as f32).min(1.0);
        let p = if let Some(cancel) = intro.cancel {
            let at_cancel = progress(cancel.saturating_sub(intro.started));
            at_cancel
                * (1.0
                    - ease((now.saturating_sub(cancel) as f32 / INTRO_CANCEL_MS as f32).min(1.0)))
        } else if let Some(since) = intro.closing {
            let at_close = progress(since.saturating_sub(intro.started));
            at_close
                * (1.0 - ease((now.saturating_sub(since) as f32 / INTRO_CLOSE_MS as f32).min(1.0)))
        } else {
            progress(now.saturating_sub(intro.started))
        };

        let ant_end = INTRO_ANTICIPATION_MS as f32 / INTRO_OPEN_MS as f32;
        let cart_end =
            (INTRO_ANTICIPATION_MS + INTRO_CART_PULL_MS) as f32 / INTRO_OPEN_MS as f32;
        let page_end = (INTRO_ANTICIPATION_MS
            + INTRO_CART_PULL_MS
            + INTRO_PAGE_EMERGE_MS) as f32
            / INTRO_OPEN_MS as f32;

        let hidden = self.selected_stem();
        self.shelf()
            .draw_row(hidden.as_deref(), 0.0, 0.0, 1.0, out);
        draw_empty_slot_with(plate, out);
        let cart = self
            .selected_cart_rect()
            .map(|(_, _, rect)| rect)
            .unwrap_or((
                (OUT_W as f32 - INTRO_PLATE_W) / 2.0,
                (OUT_H as f32 - INTRO_PLATE_H) / 2.0,
                1.0,
                1.0,
            ));
        let slot_x = cart.0 + cart.2 / 2.0;
        let slot_y = cart.1 + cart.3;
        out.push(Draw::Rect {
            x: 0.0,
            y: 0.0,
            w: OUT_W as f32,
            h: OUT_H as f32,
            colour: [0.0, 0.0, 0.0, 0.72 * ease((p / 0.62).min(1.0))],
        });
        if !intro.armed && intro.cancel.is_none() && intro.closing.is_none() {
            let bar_w = 150.0;
            let bar_h = 6.0;
            let bx = cart.0 + (cart.2 - bar_w) / 2.0;
            let by = cart.1 + cart.3 + 10.0;
            let fade = (p * 8.0).min(1.0);
            out.push(Draw::Rect {
                x: bx,
                y: by,
                w: bar_w,
                h: bar_h,
                colour: [0.02, 0.03, 0.05, 0.55 * fade],
            });
            out.push(Draw::Rect {
                x: bx,
                y: by,
                w: bar_w * p,
                h: bar_h,
                colour: [
                    accent[0] as f32 / 255.0,
                    accent[1] as f32 / 255.0,
                    accent[2] as f32 / 255.0,
                    fade,
                ],
            });
        }

        let plate_x = (OUT_W as f32 - INTRO_PLATE_W) / 2.0;
        let plate_y = (OUT_H as f32 - INTRO_PLATE_H) / 2.0;

        if let Some(since) = intro.closing {
            let close = ease(((now.saturating_sub(since) as f32) / INTRO_CLOSE_MS as f32).min(1.0));
            // Page returns into the slot first, then the cartridge seats.
            let page_back = (1.0 - (close / 0.72).min(1.0)).clamp(0.0, 1.0);
            if page_back > 0.0 && intro.faces.is_some() {
                let mut card = Vec::new();
                self.push_intro_card(intro, &mut card);
                let rect = intro_emerge_rect(cart, plate_x, plate_y, page_back);
                out.extend(transform_intro_draws(card, rect, page_back));
            }
            let seat = ease(((close - 0.55) / 0.45).clamp(0.0, 1.0));
            if close >= 0.55 {
                let left = cart.0 + 26.0 * (1.0 - seat);
                let down = cart.1 + 20.0 * (1.0 - seat);
                out.push(Draw::Rect {
                    x: left + 6.0,
                    y: down + 10.0,
                    w: cart.2,
                    h: cart.3,
                    colour: [0.0, 0.0, 0.0, 0.35 * seat],
                });
                if let Some(tex) = self.shelf().face(self.shelf().index) {
                    out.push(Draw::Tex {
                        x: left,
                        y: down,
                        w: cart.2,
                        h: cart.3,
                        tex,
                        alpha: seat,
                    });
                }
            }
            // A short accent pulse at the moment the cartridge is back home.
            if close > 0.86 {
                let glow = ((close - 0.86) / 0.14).min(1.0);
                out.push(Draw::Rect {
                    x: slot_x - 56.0,
                    y: slot_y - 2.0,
                    w: 112.0,
                    h: 2.0,
                    colour: [
                        accent[0] as f32 / 255.0,
                        accent[1] as f32 / 255.0,
                        accent[2] as f32 / 255.0,
                        glow,
                    ],
                });
            }
            return;
        }

        if p < ant_end {
            self.draw_intro_cart(cart, 1.0, 0.0, 0.0, 1.0, out);
            return;
        }
        if p < cart_end {
            let t = ease(((p - ant_end) / (cart_end - ant_end)).min(1.0));
            self.draw_intro_cart(cart, 1.0 + 0.16 * t, 0.0, -18.0 * t, 1.0, out);
            return;
        }

        // Pull a narrow edge out of the slot, then let the same page grow to
        // the full card.  The bottom edge starts at the slot mouth; the card
        // is not slid in from the bottom of the screen.
        let t = ease(((p - cart_end) / (page_end - cart_end).max(0.001)).min(1.0));
        let page_alpha = (0.20 + 0.80 * (t / 0.55).min(1.0)).min(1.0);
        let cart_alpha = (1.0 - 0.90 * t).max(0.0);
        // Slot lip: visible while the page is still being pulled out.
        self.draw_intro_slot_lip(slot_x, slot_y, accent, (1.0 - t).max(0.0), out);
        self.draw_intro_cart(cart, 1.16, 26.0 * t, -18.0 + 22.0 * t, cart_alpha, out);
        if intro.faces.is_some() {
            let mut card = Vec::new();
            self.push_intro_card(intro, &mut card);
            let rect = intro_emerge_rect(cart, plate_x, plate_y, t);
            out.extend(transform_intro_draws(card, rect, page_alpha));
        }
    }

    fn draw_intro_slot_lip(
        &self,
        slot_x: f32,
        slot_y: f32,
        accent: [u8; 3],
        alpha: f32,
        out: &mut Vec<Draw>,
    ) {
        if alpha <= 0.0 {
            return;
        }
        out.push(Draw::Rect {
            x: slot_x - 58.0,
            y: slot_y - 3.0,
            w: 116.0,
            h: 2.0,
            colour: [
                accent[0] as f32 / 255.0,
                accent[1] as f32 / 255.0,
                accent[2] as f32 / 255.0,
                alpha,
            ],
        });
        out.push(Draw::Rect {
            x: slot_x - 68.0,
            y: slot_y + 1.0,
            w: 136.0,
            h: 10.0,
            colour: [0.0, 0.0, 0.0, 0.22 * alpha],
        });
    }

    /// The selected cartridge, still showing its front face. It is scaled and
    /// slid as one rigid object; it never flips or changes texture.
    fn draw_intro_cart(
        &self,
        cart: (f32, f32, f32, f32),
        scale: f32,
        dx: f32,
        dy: f32,
        alpha: f32,
        out: &mut Vec<Draw>,
    ) {
        let Some(tex) = self.shelf().face(self.shelf().index) else {
            return;
        };
        let (x, y, w, h) = cart;
        let width = w * scale;
        let height = h * scale;
        let left = x + (w - width) / 2.0 + dx;
        let top = y + (h - height) / 2.0 + dy;
        out.push(Draw::Rect {
            x: left + 6.0,
            y: top + 10.0,
            w: width,
            h: height,
            colour: [0.0, 0.0, 0.0, 0.35 * alpha],
        });
        out.push(Draw::Tex {
            x: left,
            y: top,
            w: width,
            h: height,
            tex,
            alpha,
        });
    }
    /// The card contents, without the dim veil, so the emergence can transform them.
    fn push_intro_card(&self, intro: &GameIntro, out: &mut Vec<Draw>) {
        let Some(faces) = &intro.faces else {
            return;
        };
        let plate_x = (OUT_W as f32 - INTRO_PLATE_W) / 2.0;
        let plate_y = (OUT_H as f32 - INTRO_PLATE_H) / 2.0;
        let (plate, pw, ph) = faces.plate;
        out.push(Draw::Tex {
            x: plate_x,
            y: plate_y,
            w: pw as f32,
            h: ph as f32,
            tex: plate,
            alpha: 1.0,
        });
        // Title bar: the game name printed on the dark panel, then a hairline.
        let (title_tex, title_w, title_h) = faces.title;
        out.push(Draw::Tex {
            x: plate_x + 32.0,
            y: plate_y + 14.0,
            w: title_w as f32,
            h: title_h as f32,
            tex: title_tex,
            alpha: 1.0,
        });
        out.push(Draw::Rect {
            x: plate_x + 32.0,
            y: plate_y + 56.0,
            w: INTRO_PLATE_W - 64.0,
            h: 1.0,
            colour: [
                INTRO_PANEL_EDGE[0] as f32 / 255.0,
                INTRO_PANEL_EDGE[1] as f32 / 255.0,
                INTRO_PANEL_EDGE[2] as f32 / 255.0,
                0.90,
            ],
        });
        let top = plate_y + 72.0;
        let mut body_x = plate_x + 32.0;
        let mut has_media = false;
        if let Some(video) = &faces.video {
            let total: u64 = video.frames.iter().map(|(_, ms)| *ms as u64).sum();
            if total > 0 && video.width > 0 && video.height > 0 {
                let at = self.now().saturating_sub(intro.started) % total;
                let mut acc = 0u64;
                let mut frame = video.frames[0].0;
                for (tex, ms) in &video.frames {
                    acc += *ms as u64;
                    if at < acc {
                        frame = *tex;
                        break;
                    }
                }
                let scale = (260.0 / video.width as f32)
                    .min(260.0 / video.height as f32);
                let w = video.width as f32 * scale;
                let h = video.height as f32 * scale;
                let x = plate_x + 28.0 + (260.0 - w) / 2.0;
                let y = top + (260.0 - h) / 2.0;
                push_media_frame(out, x, y, w, h);
                out.push(Draw::Tex {
                    x,
                    y,
                    w,
                    h,
                    tex: frame,
                    alpha: 1.0,
                });
                body_x = plate_x + 312.0;
                has_media = true;
            }
        }
        if !has_media {
            if let Some((cover, cw, ch)) = faces.cover {
                let x = plate_x + 28.0;
                push_media_frame(out, x, top, cw as f32, ch as f32);
                out.push(Draw::Tex {
                    x,
                    y: top,
                    w: cw as f32,
                    h: ch as f32,
                    tex: cover,
                    alpha: 1.0,
                });
                body_x = x + cw as f32 + 24.0;
            }
        }
        let (body, bw, bh) = faces.body;
        if bw > 0 && bh > 0 {
            out.push(Draw::Tex {
                x: body_x,
                y: top,
                w: bw as f32,
                h: bh as f32,
                tex: body,
                alpha: 1.0,
            });
        }
        if let Some((tex, w, h)) = faces.stats {
            out.push(Draw::Tex {
                x: plate_x + 32.0,
                y: plate_y + 326.0,
                w: w as f32,
                h: h as f32,
                tex,
                alpha: 1.0,
            });
        }
        if let Some((tex, w, h)) = faces.achievements {
            out.push(Draw::Tex {
                x: plate_x + 32.0,
                y: plate_y + 346.0,
                w: w as f32,
                h: h as f32,
                tex,
                alpha: 1.0,
            });
        }
        if intro.ach_total > 0 {
            let bar_w = 240.0;
            let bar_x = plate_x + 32.0;
            let bar_y = plate_y + 366.0;
            out.push(Draw::Rect {
                x: bar_x,
                y: bar_y,
                w: bar_w,
                h: 8.0,
                colour: [
                    INTRO_TRACK[0] as f32 / 255.0,
                    INTRO_TRACK[1] as f32 / 255.0,
                    INTRO_TRACK[2] as f32 / 255.0,
                    1.0,
                ],
            });
            let done = intro.ach_done.min(intro.ach_total) as f32 / intro.ach_total as f32;
            out.push(Draw::Rect {
                x: bar_x,
                y: bar_y,
                w: bar_w * done,
                h: 8.0,
                colour: [
                    slot_ui::switch_style::accent()[0] as f32 / 255.0,
                    slot_ui::switch_style::accent()[1] as f32 / 255.0,
                    slot_ui::switch_style::accent()[2] as f32 / 255.0,
                    1.0,
                ],
            });
        }
        if intro.armed && intro.max_scroll > 0 {
            let track_x = plate_x + INTRO_PLATE_W - 16.0;
            let track_y = top;
            let track_h = 270.0;
            out.push(Draw::Rect {
                x: track_x,
                y: track_y,
                w: 3.0,
                h: track_h,
                colour: [1.0, 1.0, 1.0, 0.10],
            });
            let thumb_h = (track_h / (intro.max_scroll as f32 + 1.0)).max(24.0);
            let progress = intro.scroll as f32 / intro.max_scroll as f32;
            let thumb_y = track_y + (track_h - thumb_h) * progress;
            out.push(Draw::Rect {
                x: track_x - 1.0,
                y: thumb_y,
                w: 5.0,
                h: thumb_h,
                colour: [1.0, 1.0, 1.0, 0.55],
            });
        }
        if !intro.armed {
            return;
        }
        let hints = [faces.hint, faces.hint_delete, faces.hint_achievements];
        let total_w: f32 = hints.iter().map(|(_, w, _)| *w as f32 + 14.0).sum();
        let mut hint_x = plate_x + (INTRO_PLATE_W - total_w) / 2.0;
        for (tex, w, h) in hints {
            if w == 0 || h == 0 {
                continue;
            }
            out.push(Draw::Tex {
                x: hint_x,
                y: plate_y + INTRO_PLATE_H - 28.0,
                w: w as f32,
                h: h as f32,
                tex,
                alpha: 1.0,
            });
            hint_x += w as f32 + 14.0;
        }
    }

    /// The long-press Y chooser: a shelf-style row of network cards
    /// modules over the dimmed shelf. Left/right rolls the row; a two-choice
    /// row stops at its edges and bumps the dialog toward the rejected side.
        /// The chosen cloud card travelling from the picker into the shelf's slot.
    /// It is drawn before the slot front so the plastic swallows it at the end.
    fn cloud_insert_travel(seat: f32) -> f32 {
        const CATCH_IN: f32 = 0.42;
        const CATCH_OUT: f32 = 0.62;
        const CATCH: f32 = 0.82;
        const CREEP: f32 = 0.03;
        let seat = seat.clamp(0.0, 1.0);
        if seat < CATCH_IN {
            CATCH * ease(seat / CATCH_IN)
        } else if seat < CATCH_OUT {
            CATCH + CREEP * (seat - CATCH_IN) / (CATCH_OUT - CATCH_IN)
        } else {
            let caught = CATCH + CREEP;
            caught + (1.0 - caught) * ease((seat - CATCH_OUT) / (1.0 - CATCH_OUT))
        }
    }

    /// The network cartridge leaves the slot after the sync screen has
    /// collapsed. It travels back to its original shelf position, so the
    /// hidden shelf card can reappear exactly where it lands.
    fn draw_sync_eject(&self, started: Millis, out: &mut Vec<Draw>) {
        let Some((tex, cw, ch)) = self.sync_card else {
            return;
        };
        if cw == 0 || ch == 0 {
            return;
        }
        let Some((_, _, (x0, y0, w0, h0))) = self.selected_cart_rect() else {
            return;
        };
        let elapsed = self.now().saturating_sub(started) as f32 / 1000.0;
        let t = (elapsed / EJECT_S).clamp(0.0, 1.0);
        let e = ease(t);
        let (sw, sh) = slot_ui::seated_box(self.platform);
        let (x1, y1) = (
            (OUT_W as f32 - sw as f32) / 2.0,
            OUT_H as f32 - slot_ui::MOUTH_H + 6.0,
        );
        let x = x1 + (x0 - x1) * e;
        let y = y1 + (y0 - y1) * e;
        let w = sw as f32 + (w0 - sw as f32) * e;
        let h = sh as f32 + (h0 - sh as f32) * e;

        // The veil dims the shelf behind the slot; it has to leave with the
        // card, otherwise the frame after the eject jumps back to full
        // brightness and reads as a flash.
        let veil = (1.0 - slot_ui::ease(((t - 0.55) / 0.45).clamp(0.0, 1.0))) * 0.28;
        if veil > 0.001 {
            out.push(Draw::Rect {
                x: 0.0,
                y: 0.0,
                w: OUT_W as f32,
                h: OUT_H as f32,
                colour: [0.0, 0.0, 0.0, veil],
            });
        }
        let kind = self.shelves[self.shelf_at].0.collection_kind();
        slot_ui::draw_slot_back_layer(out);
        slot_ui::draw_slot_plate(self.collection_slot_back(kind), 1.0, out);
        out.push(Draw::Tex {
            x,
            y,
            w,
            h,
            tex,
            alpha: 1.0,
        });
        slot_ui::draw_slot_front_layer(out);
    }

    fn draw_sync_insert(&self, out: &mut Vec<Draw>) {
        let Some(insert) = &self.sync_insert else {
            return;
        };
        if insert.w == 0 || insert.h == 0 {
            return;
        }
        let elapsed = self.now().saturating_sub(insert.started) as f32 / 1000.0;
        let seat_t = (elapsed / SYNC_SEAT_S).clamp(0.0, 1.0);
        let e = Self::cloud_insert_travel(seat_t);
        let (x0, y0, w0, h0) = if let Some(from) = insert.from {
            from
        } else {
            let aspect = insert.h as f32 / insert.w as f32;
            let h0 = 196.0 - 18.0;
            let w0 = h0 / aspect;
            let x0 = (OUT_W as f32 - w0) / 2.0;
            let y0 = 70.0 + 92.0 + (196.0 - h0) / 2.0;
            (x0, y0, w0, h0)
        };
        let (seated_w, seated_h) = slot_ui::seated_box(self.platform);
        let fit = (seated_w as f32 / w0).min(seated_h as f32 / h0);
        let w1 = w0 * fit;
        let h1 = h0 * fit;
        let x1 = (OUT_W as f32 - w1) / 2.0;
        let y1 = OUT_H as f32 - slot_ui::MOUTH_H + 8.0;
        let (x, y) = (x0 + (x1 - x0) * e, y0 + (y1 - y0) * e);
        let (w, h) = (w0 + (w1 - w0) * e, h0 + (h1 - h0) * e);
        if let Some(shadow) = insert.shadow {
            out.push(Draw::Tex {
                x: x + (w - w * 0.96) / 2.0,
                y: y + 8.0,
                w: w * 0.96,
                h: h * 0.96,
                tex: shadow,
                alpha: 0.45,
            });
        }
        out.push(Draw::Tex {
            x,
            y,
            w,
            h,
            tex: insert.tex,
            alpha: 1.0,
        });
    }

    fn draw_power_menu(&self, index: usize, out: &mut Vec<Draw>) {
        out.push(Draw::Rect {
            x: 0.0,
            y: 0.0,
            w: OUT_W as f32,
            h: OUT_H as f32,
            colour: switch_colour(slot_ui::switch_style::bg()),
        });
        out.push(Draw::Rect {
            x: 0.0,
            y: 0.0,
            w: OUT_W as f32,
            h: OUT_H as f32,
            colour: [0.0, 0.0, 0.0, 0.44],
        });
        let panel_x = (OUT_W as f32 - slot_ui::POWER_PANEL_W as f32) / 2.0;
        let panel_y = 92.0;
        if let Some((tex, w, h)) = self.power_panel {
            out.push(Draw::Tex {
                x: panel_x,
                y: panel_y,
                w: w as f32,
                h: h as f32,
                tex,
                alpha: 1.0,
            });
        }
        if let Some((tex, w, h)) = self.power_title {
            out.push(Draw::Tex {
                x: panel_x + 24.0,
                y: 108.0,
                w: w as f32,
                h: h as f32,
                tex,
                alpha: 1.0,
            });
        }
        let Some(cards) = self.power_cards else {
            return;
        };
        let (_, card_w, card_h) = cards[0];
        let card_x = (OUT_W as f32 - card_w as f32) / 2.0;
        for choice in PowerChoice::ALL {
            let selected = choice.index() == index;
            let (tex, w, h) = cards[selected as usize];
            let y = 170.0 + 64.0 * choice.index() as f32;
            if selected {
                out.push(Draw::Tex {
                    x: card_x,
                    y,
                    w: w as f32,
                    h: h as f32,
                    tex,
                    alpha: 1.0,
                });
                out.push(Draw::Rect {
                    x: card_x - 8.0,
                    y: y + 14.0,
                    w: 3.0,
                    h: 26.0,
                    colour: switch_colour([
                        slot_ui::switch_style::accent()[0],
                        slot_ui::switch_style::accent()[1],
                        slot_ui::switch_style::accent()[2],
                        255,
                    ]),
                });
            }
            if let Some(&(icon, iw, ih)) = self.power_icons.get(choice.index()).map(|f| &f[selected as usize]) {
                out.push(Draw::Tex {
                    x: card_x + 24.0,
                    y: y + (card_h as f32 - ih as f32) / 2.0,
                    w: iw as f32,
                    h: ih as f32,
                    tex: icon,
                    alpha: 1.0,
                });
            }
            if let Some(&(label, lw, lh)) = self.power_labels.get(choice.index()).map(|f| &f[selected as usize]) {
                out.push(Draw::Tex {
                    x: card_x + 86.0,
                    y: y + (card_h as f32 - lh as f32) / 2.0,
                    w: lw as f32,
                    h: lh as f32,
                    tex: label,
                    alpha: 1.0,
                });
            }
        }
    }

    fn core_picker_shown(&self) -> Option<&CorePicker> {
        self.core_picker.as_ref().filter(|p| !p.waiting())
    }

    fn draw_front_deck(&self, out: &mut Vec<Draw>) {
        let Some(deck) = self.front_deck.as_ref() else {
            return;
        };
        out.push(Draw::Rect {
            x: 0.0,
            y: 0.0,
            w: OUT_W as f32,
            h: OUT_H as f32,
            colour: [0.0, 0.0, 0.0, 190.0 / 255.0],
        });
        out.push(Draw::Rect {
            x: 28.0,
            y: 40.0,
            w: OUT_W as f32 - 56.0,
            h: 1.0,
            colour: switch_colour(slot_ui::switch_style::surface_border()),
        });
        if let Some((tex, w, h)) = self.front_deck_title {
            out.push(Draw::Tex {
                x: 32.0,
                y: 48.0,
                w: w as f32,
                h: h as f32,
                tex,
                alpha: 1.0,
            });
        }
        if let Some((tex, w, h)) = self.front_deck_counter {
            out.push(Draw::Tex {
                x: OUT_W as f32 - 32.0 - w as f32,
                y: 54.0,
                w: w as f32,
                h: h as f32,
                tex,
                alpha: 0.9,
            });
        }

        let count = deck.count();
        let mut order: Vec<usize> = (0..count).collect();
        order.sort_by(|a, b| {
            let da = signed_deck_offset(*a, deck.scroll, count).abs();
            let db = signed_deck_offset(*b, deck.scroll, count).abs();
            db.partial_cmp(&da).unwrap_or(std::cmp::Ordering::Equal)
        });
        // Keep every cartridge within the same stage box.  Native face sizes
        // differ (GBA is wide, GB is tall), and using them directly made the
        // tall machines collide with the footer.
        let stage_w = 276.0;
        let stage_h = 228.0;
        let mut selected_rect: Option<(f32, f32, f32, f32)> = None;
        for index in order {
            let Some((tex, w, h)) = self.front_deck_texs.get(index).copied() else {
                continue;
            };
            if w == 0 || h == 0 {
                continue;
            }
            let offset = signed_deck_offset(index, deck.scroll, count);
            let distance = offset.abs().min(3.0);
            let selected = index == deck.selected;
            let fit = (stage_w / w as f32).min(stage_h / h as f32);
            let scale = fit * (1.0 - 0.20 * distance);
            let alpha = 1.0 - 0.15 * distance;
            let card_w = w as f32 * scale;
            let card_h = h as f32 * scale;
            let step = if count >= 6 { 128.0 } else { 148.0 };
            let x = OUT_W as f32 / 2.0 + offset * step - card_w / 2.0;
            let y = 220.0 - card_h / 2.0 + distance * 18.0;
            if selected {
                selected_rect = Some((x, y, card_w, card_h));
            }
            out.push(Draw::Tex {
                x,
                y,
                w: card_w,
                h: card_h,
                tex,
                alpha,
            });
        }

        // The frontmost cartridge is, by definition, the selection: no extra
        // frame or underline is needed.  Its name and position counter carry
        // the information instead.
        if let Some((_, y, _, h)) = selected_rect {
            if let Some((tex, w, nh)) = self.front_deck_names.get(deck.selected).copied() {
                let name_y = (y + h + 10.0).min(OUT_H as f32 - 112.0);
                out.push(Draw::Tex {
                    x: (OUT_W as f32 - w as f32) / 2.0,
                    y: name_y,
                    w: w as f32,
                    h: nh as f32,
                    tex,
                    alpha: 1.0,
                });
            }
            // A calm page indicator sits between the name and the controls.
            let dot_y = OUT_H as f32 - 100.0;
            let dot_width = |active: bool| if active { 22.0 } else { 6.0 };
            let dots_total = (0..count).map(|index| dot_width(index == deck.selected)).sum::<f32>()
                + 6.0 * count.saturating_sub(1) as f32;
            let mut dot_x = (OUT_W as f32 - dots_total) / 2.0;
            for index in 0..count {
                let active = index == deck.selected;
                let width = dot_width(active);
                out.push(Draw::Rect {
                    x: dot_x,
                    y: dot_y,
                    w: width,
                    h: 6.0,
                    colour: if active {
                        [0.96, 0.96, 0.95, 1.0]
                    } else {
                        [0.36, 0.36, 0.40, 1.0]
                    },
                });
                dot_x += width + 6.0;
            }
        }

        // The controls sit directly on the dimmed shelf; no old black plate.
        let bar_y = OUT_H as f32 - 50.0;
        if !self.front_deck_controls.is_empty() {
            let scale = 1.45;
            let gap = 14.0;
            let total: f32 = self
                .front_deck_controls
                .iter()
                .map(|(_, w)| w.saturating_sub(4) as f32 * scale)
                .sum::<f32>()
                + gap * self.front_deck_controls.len().saturating_sub(1) as f32;
            let mut x = (OUT_W as f32 - total) / 2.0;
            let y = bar_y + (50.0 - 24.0 * scale) / 2.0;
            for (tex, w) in &self.front_deck_controls {
                let w = w.saturating_sub(4) as f32 * scale;
                out.push(Draw::Tex {
                    x: x.round(),
                    y,
                    w,
                    h: 24.0 * scale,
                    tex: *tex,
                    alpha: 0.95,
                });
                x += w + gap;
            }
        }
    }

    /// One chip on the 3-core picker, at a board-space anchor (body top-left).
    #[allow(clippy::too_many_arguments)]
    fn draw_picker_chip(
        &self,
        out: &mut Vec<Draw>,
        platform: Platform,
        board: Placed,
        core: Core,
        u: f32,
        v: f32,
        turn: f32,
        alpha: f32,
        lift: f32,
        shake: f32,
    ) {
        let zoom = board_zoom(board);
        let core_zoom = zoom * slot_ui::core_chip_scale(platform);
        if lift > 0.0 {
            if let Some(tex) = self.core_chip_shadow_face {
                let (cx, cy) = on_board_for(
                    platform,
                    board,
                    u + 19.0 * slot_ui::core_chip_scale(platform),
                    v + 29.4 * slot_ui::core_chip_scale(platform),
                );
                let (w, h) = (SHADOW_W as f32 * core_zoom, SHADOW_H as f32 * core_zoom);
                out.push(Draw::Tex {
                    x: cx - w / 2.0,
                    y: cy - h / 2.0,
                    w,
                    h,
                    tex,
                    alpha: 0.6 * lift * alpha.min(1.0),
                });
            }
        }
        let Some(tex) = self
            .core_chip_faces
            .get(platform.index())
            .and_then(|row| row.get(core.index()))
            .copied()
        else {
            return;
        };
        let (x, y) = on_board_for(platform, board, u, v - HOP_LIFT * lift);
        let body = Placed {
            x: x + shake,
            y,
            w: CHIP_W as f32 * core_zoom,
            h: CHIP_H as f32 * core_zoom,
        };
        let at = grown(body, TURN_PAD as f32 * zoom);
        out.push(Draw::Turned {
            x: at.x.round(),
            y: at.y.round(),
            w: at.w,
            h: at.h,
            tex,
            alpha,
            turn,
        });
    }

    fn draw_picker_highlight(
        &self,
        out: &mut Vec<Draw>,
        platform: Platform,
        board: Placed,
        u: f32,
        v: f32,
        alpha: f32,
    ) {
        let Some(tex) = self.core_highlight_face else {
            return;
        };
        let zoom = board_zoom(board);
        let (x, y) = on_board_for(platform, board, u, v);
        out.push(Draw::Tex {
            x: (x - 8.0 * zoom).round(),
            y: (y - 8.0 * zoom).round(),
            w: 75.0 * zoom,
            h: 57.0 * zoom,
            tex,
            alpha,
        });
    }

    fn draw_picker_glow(
        &self,
        out: &mut Vec<Draw>,
        platform: Platform,
        board: Placed,
        u: f32,
        v: f32,
        alpha: f32,
    ) {
        let Some(tex) = self.core_selection_glow else {
            return;
        };
        let zoom = board_zoom(board);
        let core_zoom = zoom * slot_ui::core_chip_scale(platform);
        let (x, y) = on_board_for(platform, board, u, v);
        let cx = x + CHIP_W as f32 * core_zoom / 2.0;
        let cy = y + CHIP_H as f32 * core_zoom / 2.0;
        let (w, h) = (100.0 * zoom, 76.0 * zoom);
        out.push(Draw::Tex {
            x: (cx - w / 2.0).round(),
            y: (cy - h / 2.0).round(),
            w,
            h,
            tex,
            alpha,
        });
    }

    fn draw_picker_caret(
        &self,
        out: &mut Vec<Draw>,
        platform: Platform,
        board: Placed,
        u: f32,
        v: f32,
        alpha: f32,
    ) {
        let Some(tex) = self.core_selection_caret else {
            return;
        };
        let zoom = board_zoom(board);
        let core_zoom = zoom * slot_ui::core_chip_scale(platform);
        let (x, y) = on_board_for(platform, board, u, v);
        let w = 16.0 * zoom;
        let h = 10.0 * zoom;
        out.push(Draw::Tex {
            x: (x + CHIP_W as f32 * core_zoom / 2.0 - w / 2.0).round(),
            y: (y - 14.0 * zoom).round(),
            w,
            h,
            tex,
            alpha,
        });
    }

    fn draw_picker_running(
        &self,
        out: &mut Vec<Draw>,
        platform: Platform,
        board: Placed,
        u: f32,
        v: f32,
        alpha: f32,
    ) {
        let Some((tex, w, h)) = self.core_running_face else {
            return;
        };
        let zoom = board_zoom(board);
        let (x, y) = on_board_for(platform, board, u + 52.0 / 1.55, v + 2.0 / 1.548);
        out.push(Draw::Tex {
            x: x.round(),
            y: y.round(),
            w: w as f32 * zoom,
            h: h as f32 * zoom,
            tex,
            alpha,
        });
    }

    fn draw_core_picker(&self, picker: &CorePicker, out: &mut Vec<Draw>) {
        out.push(Draw::Rect {
            x: 0.0,
            y: 0.0,
            w: OUT_W as f32,
            h: OUT_H as f32,
            colour: switch_colour(slot_ui::switch_style::bg()),
        });
        out.push(Draw::Rect {
            x: 28.0,
            y: 40.0,
            w: OUT_W as f32 - 56.0,
            h: 1.0,
            colour: switch_colour(slot_ui::switch_style::surface_border()),
        });
        if let Some((tex, w, h)) = self.core_picker_title {
            out.push(Draw::Tex {
                x: 32.0,
                y: 48.0,
                w: w as f32,
                h: h as f32,
                tex,
                alpha: 1.0,
            });
        }
        let platform = self
            .shelf()
            .carts
            .get(self.shelf().index)
            .map(|cart| cart.platform)
            .unwrap_or(Platform::Gba);
        let options = picker.options();
        let single = options.len() <= 1;
        let three = picker.is_three();
        let now = self.now();
        let progress = picker.openness(now);
        let lift = lift_of(progress);
        let (rest, scale) = self.shelf().selected_at();
        let shelf = self
            .selected_cart_rect()
            .map(|(_, _, (x, y, w, h))| Placed { x, y, w, h })
            .unwrap_or_else(|| shelf_cart_at(rest, scale));
        let board = board_from_for(platform, shelf, progress);
        // The spare core lives in a strip to the right of the board, so the
        // board no longer has to make room underneath.  The strip arrives a
        // beat after the board: it fades in and slides over from the right.
        let strip = if three { picker.tray_reveal(now) } else { 1.0 };
        let strip_dx = (1.0 - strip) * 18.0;
        let strip_du = strip_dx * slot_ui::board_units(platform).0 / board.w.max(1.0);
        let zoom = board_zoom(board);
        let core_zoom = zoom * slot_ui::core_chip_scale(platform);
        let ready = self.core_faces_ready();

        if ready {
            if let Some(tex) = self.core_board_face {
                out.push(Draw::Tex {
                    x: board.x,
                    y: board.y,
                    w: board.w,
                    h: board.h,
                    tex,
                    alpha: 1.0,
                });
            }
            if let Some(tex) = self.network_face {
                let (u, v) = slot_ui::network_spot(platform);
                let (x, y) = on_board_for(platform, board, u, v);
                let network_zoom =
                    board.w / slot_ui::board_size(platform).0 as f32;
                out.push(Draw::Tex {
                    x: x.round(),
                    y: y.round(),
                    w: slot_ui::NETWORK_W as f32 * network_zoom,
                    h: slot_ui::NETWORK_H as f32 * network_zoom,
                    tex,
                    alpha: 1.0,
                });
            }
            if three && strip > 0.001 {
                if let Some(tex) = self.core_tray_face {
                    let (u, v) = (slot_ui::TRAY_PLATE_U, slot_ui::TRAY_PLATE_V);
                    let (x, y) = on_board_for(platform, board, u, v);
                    let x = x + strip_dx;
                    let (pw, ph) = (
                        slot_ui::TRAY_PLATE_W * zoom,
                        slot_ui::TRAY_PLATE_H * zoom,
                    );
                    out.push(Draw::Tex {
                        x: x.round(),
                        y: y.round(),
                        w: pw,
                        h: ph,
                        tex,
                        alpha: strip,
                    });
                    // The strip is portrait: the label sits centred at its top
                    // and the powered lamp at its foot.
                    if let Some((tex, w, h)) = self.core_tray_label {
                        let label_w = w as f32 * zoom;
                        out.push(Draw::Tex {
                            x: (x + (pw - label_w) / 2.0).round(),
                            y: (y + 9.0 * zoom).round(),
                            w: label_w,
                            h: h as f32 * zoom,
                            tex,
                            alpha: strip,
                        });
                    }
                    out.push(Draw::Rect {
                        x: (x + pw / 2.0 - 2.0 * zoom).round(),
                        y: (y + ph - 16.0 * zoom).round(),
                        w: 4.0 * zoom,
                        h: 4.0 * zoom,
                        colour: [0.18, 0.83, 0.69, strip],
                    });
                }
            }
            if three {
                let layout = picker.layout().expect("three-core picker without a layout");
                let seats = [layout.slot1, layout.slot2, layout.tray];
                for (position, core) in seats.iter().enumerate() {
                    let Some(tex) = self.core_socket_faces.get(core.index()).copied() else {
                        continue;
                    };
                    let Some((socket_u, socket_v)) =
                        slot_ui::core_slot(platform, 3, position)
                    else {
                        continue;
                    };
                    let (x, y) = on_board_for(platform, board, socket_u, socket_v);
                    // The spare socket rides in with the strip.
                    let tray_seat = position == 2;
                    out.push(Draw::Tex {
                        x: (x + if tray_seat { strip_dx } else { 0.0 }).round(),
                        y: y.round(),
                        w: SOCKET_W as f32 * core_zoom,
                        h: SOCKET_H as f32 * core_zoom,
                        tex,
                        alpha: if tray_seat { strip } else { 1.0 },
                    });
                }

                let selected = picker.selected_pos();
                let shake = picker.chip(now).shake;
                // The selected chip is physically picked up 5px; the other two
                // are dimmed so the rim/caret/glow are not competing with three
                // full-brightness chips.
                let select_lift = 5.0 / 1.55;
                let select_lift_norm = select_lift / slot_ui::HOP_LIFT;
                let breath = 0.78
                    + 0.22
                        * (0.5
                            + 0.5
                                * (((now % 1400) as f32 / 1400.0
                                    * std::f32::consts::TAU)
                                    .sin()));
                if let Some(q) = picker.swap_progress(now) {
                    let (u0, v0) = slot_ui::core_chip(platform, 0).unwrap();
                    self.draw_picker_chip(
                        out, platform, board, layout.slot1, u0, v0, 0.0, 0.45, 0.0, 0.0,
                    );
                    let (from_u, from_v) = slot_ui::core_chip(platform, 2).unwrap();
                    let (to_u, to_v) = slot_ui::core_chip(platform, 1).unwrap();
                    let e = ease(q);
                    let arc = (std::f32::consts::PI * q).sin();
                    let incoming_u = from_u + (to_u - from_u) * e;
                    let incoming_v = from_v + (to_v - from_v) * e;
                    self.draw_picker_chip(
                        out,
                        platform,
                        board,
                        layout.slot2,
                        incoming_u,
                        incoming_v,
                        slot_ui::CHIP_TIP * arc,
                        1.0,
                        arc,
                        0.0,
                    );
                    let outgoing_u = to_u + (from_u - to_u) * e;
                    let outgoing_v = to_v + (from_v - to_v) * e;
                    self.draw_picker_chip(
                        out,
                        platform,
                        board,
                        layout.tray,
                        outgoing_u,
                        outgoing_v,
                        -slot_ui::CHIP_TIP * arc,
                        1.0,
                        arc,
                        0.0,
                    );
                } else {
                    // Underglow behind the selected chip/socket first.
                    if let Some((u, v)) = slot_ui::core_chip(platform, selected) {
                        self.draw_picker_glow(out, platform, board, u, v, lift * breath);
                    }
                    for (position, core) in seats.iter().enumerate() {
                        let Some((u, v)) = slot_ui::core_chip(platform, position) else {
                            continue;
                        };
                        let is_selected = position == selected;
                        let tray_seat = position == 2;
                        let seat_alpha = if tray_seat { strip } else { 1.0 };
                        let alpha = if is_selected { 1.0 } else { 0.45 };
                        let chip_lift = if is_selected { select_lift_norm } else { 0.0 };
                        let chip_shake = if is_selected { shake } else { 0.0 };
                        self.draw_picker_chip(
                            out,
                            platform,
                            board,
                            *core,
                            u + if tray_seat { strip_du } else { 0.0 },
                            v,
                            0.0,
                            alpha * seat_alpha,
                            chip_lift,
                            chip_shake,
                        );
                    }
                    if let Some((u, v)) = slot_ui::core_chip(platform, selected) {
                        let lifted_v = v - select_lift;
                        let tray_seat = selected == 2;
                        let seat_alpha = if tray_seat { strip } else { 1.0 };
                        let u = u + if tray_seat { strip_du } else { 0.0 };
                        self.draw_picker_highlight(
                            out,
                            platform,
                            board,
                            u,
                            lifted_v,
                            lift * breath * seat_alpha,
                        );
                        self.draw_picker_caret(
                            out,
                            platform,
                            board,
                            u,
                            lifted_v,
                            lift * breath * seat_alpha,
                        );
                    }
                    let active = picker.active();
                    if let Some(position) = seats.iter().position(|core| *core == active) {
                        if let Some((u, v)) = slot_ui::core_chip(platform, position) {
                            let run_v = if position == selected {
                                v - select_lift
                            } else {
                                v
                            };
                            let tray_seat = position == 2;
                            self.draw_picker_running(
                                out,
                                platform,
                                board,
                                u + if tray_seat { strip_du } else { 0.0 },
                                run_v,
                                lift * if tray_seat { strip } else { 1.0 },
                            );
                        }
                    }
                }
            } else {
                let single_spot = if single {
                    Some(slot_ui::single_core_spot(platform))
                } else {
                    None
                };
                for (position, core) in options.iter().enumerate() {
                    let Some(tex) = self.core_socket_faces.get(core.index()).copied() else {
                        continue;
                    };
                    let (socket_u, socket_v) =
                        match slot_ui::core_slot(platform, options.len(), position) {
                            Some((u, v)) => (u, v),
                            None => match single_spot {
                                Some((u, v, _, _)) => (u, v),
                                None => (
                                    SOCKET_U.get(position).copied().unwrap_or(SOCKET_U[0]),
                                    SOCKET_V,
                                ),
                            },
                        };
                    let (x, y) = on_board_for(platform, board, socket_u, socket_v);
                    out.push(Draw::Tex {
                        x: x.round(),
                        y: y.round(),
                        w: SOCKET_W as f32 * core_zoom,
                        h: SOCKET_H as f32 * core_zoom,
                        tex,
                        alpha: 1.0,
                    });
                }

                let chip = picker.chip(now);
                let (u, chip_v) = match single_spot {
                    Some((_, _, u, v)) => (u, v),
                    None => slot_ui::chip_place(platform, options.len(), chip.across).unwrap_or((
                        CHIP_U[0] + (CHIP_U[1] - CHIP_U[0]) * chip.across,
                        CHIP_V,
                    )),
                };
                if chip.lift > 0.0 {
                    if let Some(tex) = self.core_chip_shadow_face {
                        let (cx, cy) = on_board_for(platform, board, u + 19.0 * slot_ui::core_chip_scale(platform), chip_v + 29.4 * slot_ui::core_chip_scale(platform));
                        let (w, h) = (SHADOW_W as f32 * core_zoom, SHADOW_H as f32 * core_zoom);
                        out.push(Draw::Tex {
                            x: cx - w / 2.0,
                            y: cy - h / 2.0,
                            w,
                            h,
                            tex,
                            alpha: 0.6 * chip.lift * lift,
                        });
                    }
                }
                let face = match chip.seated {
                    Some(core) => self
                        .core_chip_faces
                        .get(platform.index())
                        .and_then(|row| row.get(core.index()))
                        .copied(),
                    None => self.core_blank_chip_faces.get(platform.index()).copied(),
                };
                if let Some(tex) = face {
                    let (x, y) = on_board_for(platform, board, u, chip_v - HOP_LIFT * chip.lift);
                    let body = Placed {
                        x: x + chip.shake,
                        y,
                        w: CHIP_W as f32 * core_zoom,
                        h: CHIP_H as f32 * core_zoom,
                    };
                    let at = grown(body, TURN_PAD as f32 * zoom);
                    out.push(Draw::Turned {
                        x: at.x.round(),
                        y: at.y.round(),
                        w: at.w,
                        h: at.h,
                        tex,
                        alpha: 1.0,
                        turn: chip.tip,
                    });
                }
            }
        }

        if let Some(tex) = self.core_chip_shadow_face {
            let (lid, _) = lid_from_for(platform, shelf, progress);
            let k = lid.w / lid_at(1.0).0.w;
            let (w, h) = (LID_SHADOW_W * k, LID_SHADOW_H * k);
            out.push(Draw::Tex {
                x: lid.x + (lid.w - w) / 2.0,
                y: lid.y + lid.h + LID_SHADOW_DROP * k - h / 2.0,
                w,
                h,
                tex,
                alpha: LID_SHADOW_ALPHA * lift,
            });
        }

        if ready {
            if let Some(tex) = self.core_lid_face {
                let (lid, turn) = lid_from_for(platform, shelf, progress);
                let at = grown(lid, TURN_PAD as f32 * lid.w / CART_W as f32);
                out.push(Draw::Turned {
                    x: at.x,
                    y: at.y,
                    w: at.w,
                    h: at.h,
                    tex,
                    alpha: 1.0,
                    turn,
                });
            }
        } else if let Some((_, Some(tex))) = self
            .selected_stem()
            .and_then(|stem| self.shelf().find(stem))
        {
            let (lid, turn) = lid_from_for(platform, shelf, progress);
            out.push(Draw::Turned {
                x: lid.x,
                y: lid.y,
                w: lid.w,
                h: lid.h,
                tex,
                alpha: 1.0,
                turn,
            });
        }

        let faces = &self.core_legend_faces;
        // The spare strip no longer takes the band under the board.
        let legend_y = CORE_LEGEND_Y;
        if faces.len() >= 3 {
            let cancel = faces[0];
            let swap = if three {
                faces.get(6).copied().unwrap_or(faces[1])
            } else {
                faces[1]
            };
            let choose = if three && picker.selected_pos() == 2 {
                faces.get(7).copied().unwrap_or(faces[2])
            } else {
                faces[2]
            };
            let right = BOARD_X + BOARD_W as f32;
            let seen = |w: u32| w.saturating_sub(HINT_EDGE) as f32;
            let mut hints = vec![(cancel.0, cancel.1, BOARD_X)];
            if !single {
                hints.push((swap.0, swap.1, (OUT_W as f32 - seen(swap.1)) / 2.0));
                hints.push((choose.0, choose.1, right - seen(choose.1)));
            }
            for (tex, w, x) in hints {
                out.push(Draw::Tex {
                    x: x.round(),
                    y: legend_y,
                    w: w as f32,
                    h: HINT_H as f32,
                    tex,
                    alpha: lift,
                });
            }
            // Y sync and X fronts live on their own row so the core controls
            // keep the board's corners.  Both are always present.
            let extras: Vec<(TexId, u32)> = faces.get(3..=4).unwrap_or(&[]).to_vec();
            if !extras.is_empty() {
                let total: f32 = extras.iter().map(|(_, w)| seen(*w)).sum::<f32>()
                    + 18.0 * extras.len().saturating_sub(1) as f32;
                let mut x = ((OUT_W as f32 - total) / 2.0).round();
                for (tex, w) in extras {
                    out.push(Draw::Tex {
                        x,
                        y: legend_y - 26.0,
                        w: w as f32,
                        h: HINT_H as f32,
                        tex,
                        alpha: lift,
                    });
                    x += seen(w) + 18.0;
                }
            }
        }
        if let Some(picker) = self.sync_picker {
            self.draw_sync_picker(picker, out);
        }
    }

    /// The Y-key foreground: the network chip grows to the centre and the
    /// player cycles its mod with up/down, confirming with A or cancelling
    /// with B.
    fn draw_sync_picker(&self, picker: SyncPicker, out: &mut Vec<Draw>) {
        let elapsed = self.now().saturating_sub(picker.since) as f32 / 1000.0;
        let lift = ease((elapsed / SYNC_PICKER_ZOOM_S).clamp(0.0, 1.0));
        out.push(Draw::Rect {
            x: 0.0,
            y: 0.0,
            w: OUT_W as f32,
            h: OUT_H as f32,
            colour: [0.01, 0.02, 0.03, 0.78 * lift],
        });

        let target_w = (OUT_W as f32 - 180.0).min(360.0);
        let target_h = target_w * slot_ui::NETWORK_H as f32 / slot_ui::NETWORK_W as f32;
        let w = target_w * (0.72 + 0.28 * lift);
        let h = target_h * (0.72 + 0.28 * lift);
        let x = (OUT_W as f32 - w) / 2.0;
        let y = 188.0 - h / 2.0 + 42.0;
        // A vertical switch slides the outgoing chip out and the incoming one
        // in, both in the direction the user pressed.
        let (swap, dir) = match self.sync_picker_swap {
            Some(since) => (
                ((self.now().saturating_sub(since) as f32 / 1000.0) / SYNC_SWAP_S)
                    .clamp(0.0, 1.0),
                self.sync_picker_dir,
            ),
            None => (1.0, 1.0),
        };
        if swap < 1.0 {
            if let (Some(prev), Some(cur)) = (self.sync_picker_prev, self.sync_picker_face) {
                let give = ease(swap);
                let slide = 26.0 * (1.0 - give);
                out.push(Draw::Tex {
                    x: x.round(),
                    y: (y - dir * slide).round(),
                    w: (w * (1.0 - 0.05 * give)).round(),
                    h: (h * (1.0 - 0.05 * give)).round(),
                    tex: prev,
                    alpha: lift * (1.0 - give),
                });
                out.push(Draw::Tex {
                    x: x.round(),
                    y: (y + dir * slide * 0.6).round(),
                    w: w.round(),
                    h: h.round(),
                    tex: cur,
                    alpha: lift * give,
                });
            } else if let Some(tex) = self.sync_picker_face_lit.or(self.sync_picker_face).or(self.network_face) {
                out.push(Draw::Tex {
                    x: x.round(),
                    y: y.round(),
                    w: w.round(),
                    h: h.round(),
                    tex,
                    alpha: lift,
                });
            }
        } else if let Some(tex) = self.sync_picker_face_lit.or(self.sync_picker_face).or(self.network_face) {
            out.push(Draw::Tex {
                x: x.round(),
                y: y.round(),
                w: w.round(),
                h: h.round(),
                tex,
                alpha: lift,
            });
        }

        let faces = &self.core_legend_faces;
        if faces.len() >= 3 {
            let cancel = faces[0];
            let choose = faces[2];
            let vertical = faces.get(4).or_else(|| faces.get(1)).copied();
            let seen = |width: u32| width.saturating_sub(HINT_EDGE) as f32;
            out.push(Draw::Tex {
                x: 44.0,
                y: CORE_LEGEND_Y,
                w: cancel.1 as f32,
                h: HINT_H as f32,
                tex: cancel.0,
                alpha: lift,
            });
            if let Some((tex, width)) = vertical {
                out.push(Draw::Tex {
                    x: ((OUT_W as f32 - seen(width)) / 2.0).round(),
                    y: CORE_LEGEND_Y,
                    w: width as f32,
                    h: HINT_H as f32,
                    tex,
                    alpha: lift,
                });
            }
            out.push(Draw::Tex {
                x: (OUT_W as f32 - seen(choose.1) - 44.0).round(),
                y: CORE_LEGEND_Y,
                w: choose.1 as f32,
                h: HINT_H as f32,
                tex: choose.0,
                alpha: lift,
            });
        }
    }

    fn draw_game_menu(&self, menu: GameMenu, out: &mut Vec<Draw>) {
        out.push(Draw::Rect {
            x: 0.0,
            y: 0.0,
            w: OUT_W as f32,
            h: OUT_H as f32,
            colour: switch_colour(slot_ui::switch_style::bg()),
        });
        out.push(Draw::Rect {
            x: 0.0,
            y: 0.0,
            w: OUT_W as f32,
            h: 96.0,
            colour: switch_colour(slot_ui::switch_style::bg_top()),
        });
        out.push(Draw::Rect {
            x: 48.0,
            y: 22.0,
            w: 5.0,
            h: 30.0,
            colour: switch_colour([
                slot_ui::switch_style::accent()[0],
                slot_ui::switch_style::accent()[1],
                slot_ui::switch_style::accent()[2],
                255,
            ]),
        });
        // A short mode chip at the top-left, just right of the accent bar.
        let mode_index = if self.platform == Platform::Gba {
            match self.link_hardware {
                LinkKind::Cable => Some(2),
                LinkKind::Wireless => Some(3),
            }
        } else {
            match self.link_network {
                LinkTransport::Hotspot => Some(0),
                LinkTransport::Wifi => Some(1),
            }
        };
        if let Some((tex, w, h)) = mode_index
            .and_then(|index| self.link_mode_faces.get(index))
            .copied()
        {
            // No chip frame: a short label whose bottom sits on the accent
            // rule's bottom edge (y=52) and whose height matches the rule.
            if h > 0 {
                let label_h = 30.0;
                let label_w = w as f32 * label_h / h as f32;
                out.push(Draw::Tex {
                    x: 64.0,
                    y: 52.0 - label_h,
                    w: label_w,
                    h: label_h,
                    tex,
                    alpha: 1.0,
                });
                if self.single_machine_link() && self.link_network == LinkTransport::Hotspot {
                    let band_index = usize::from(self.link_band == linkcfg::LinkBand::TwoPointFourGhz);
                    if let Some((band_tex, band_w, band_h)) = self.link_band_faces.get(band_index).copied() {
                        if band_h > 0 {
                            let bw = band_w as f32 * label_h / band_h as f32;
                            let x = 64.0 + label_w + 14.0;
                            if let Some((block, block_w, block_h)) =
                                self.link_band_blocks.get(band_index).copied()
                            {
                                out.push(Draw::Tex {
                                    x,
                                    y: 22.0,
                                    w: block_w as f32,
                                    h: block_h as f32,
                                    tex: block,
                                    alpha: 1.0,
                                });
                            }
                            out.push(Draw::Tex { x: x + 8.0, y: 22.0, w: bw, h: 30.0, tex: band_tex, alpha: 1.0 });
                        }
                    }
                }
            }
        }
        if let Some(sprites) = &self.link_sprites {
            crate::link_screen::draw_link_art_transport(
                menu,
                self.link_hardware,
                self.link_network,
                self.single_machine_link(),
                self.now(),
                sprites,
                out,
            );
        }
        if matches!(menu, GameMenu::Pick(LinkRow::Host))
            && self.platform == Platform::Fc
            && self.core == Core::Nes
        {
            if let Some((tex, w, h)) = self
                .link_capacity_faces
                .get(self.link_capacity.is_four() as usize)
                .copied()
            {
                out.push(Draw::Tex {
                    x: ((OUT_W as f32 - w as f32) / 2.0).round(),
                    y: 2.0,
                    w: w as f32,
                    h: h as f32,
                    tex,
                    alpha: 1.0,
                });
            }
        }
        let line = match menu {
            GameMenu::Pick(role) => self.link_menu_faces.get(role.index()).copied(),
            GameMenu::Working { step, .. } => self
                .link_step_faces
                .get(step.shown(self.radio.warmed()).index())
                .copied(),
            GameMenu::Linked { .. } => self.link_linked_face,
            GameMenu::Failed { fail, .. } => fail
                .shown()
                .and_then(|i| self.link_fail_faces.get(i).copied()),
            GameMenu::Unplug { .. } => None,
        };
        if let Some((tex, w, h)) = line {
            out.push(Draw::Tex {
                x: ((OUT_W as f32 - w as f32) / 2.0).round(),
                // Centre the 24px line face on the 22px arrow pair.
                y: LINK_TEXT_Y,
                w: w as f32,
                h: h as f32,
                tex,
                alpha: 1.0,
            });
        }
        let switchable = self.single_machine_link()
            || self.seated().is_some_and(|stem| self.link_switchable(stem));
        let keys: &[LinkLegend] = match menu {
            GameMenu::Pick(LinkRow::Host)
                if switchable && self.platform == Platform::Fc && self.core == Core::Nes =>
            {
                &[
                    LinkLegend::Cancel,
                    LinkLegend::Mode,
                    LinkLegend::Swap,
                    LinkLegend::Capacity,
                    LinkLegend::Link,
                ]
            }
            GameMenu::Pick(_) if switchable => &[
                LinkLegend::Cancel,
                LinkLegend::Mode,
                LinkLegend::Swap,
                LinkLegend::Link,
            ],
            GameMenu::Pick(LinkRow::Host)
                if self.platform == Platform::Fc && self.core == Core::Nes =>
            {
                &[
                    LinkLegend::Cancel,
                    LinkLegend::Swap,
                    LinkLegend::Capacity,
                    LinkLegend::Link,
                ]
            }
            GameMenu::Pick(_) => &[LinkLegend::Cancel, LinkLegend::Swap, LinkLegend::Link],
            GameMenu::Working { .. } => &[LinkLegend::Cancel],
            GameMenu::Linked { opened: true, .. } => &[LinkLegend::Back, LinkLegend::EndLink],
            GameMenu::Linked { .. } => &[],
            GameMenu::Failed { .. } => &[LinkLegend::Ok],
            GameMenu::Unplug { .. } => &[],
        };
        let faces: Vec<(TexId, u32)> = keys
            .iter()
            .filter_map(|k| self.link_legend_faces.get(k.index()).copied())
            .collect();
        let seen = |w: u32| w.saturating_sub(HINT_EDGE) as f32;
        let total: f32 = faces.iter().map(|(_, w)| seen(*w)).sum::<f32>()
            + LINK_LEGEND_GAP * faces.len().saturating_sub(1) as f32;
        let mut x = ((OUT_W as f32 - total) / 2.0).round();
        for (tex, w) in faces {
            out.push(Draw::Tex {
                x,
                y: LINK_LEGEND_Y,
                w: w as f32,
                h: HINT_H as f32,
                tex,
                alpha: 1.0,
            });
            x += (seen(w) + LINK_LEGEND_GAP).round();
        }
    }

    fn auto_link(&self, stem: &str) -> Option<(&Cart, LinkKind)> {
        let cart = self
            .shelf()
            .carts
            .iter()
            .find(|c| c.stem == stem)
            .or_else(|| self.carts().find(|c| c.stem == stem))?;
        let auto = link_kind(&cart.code, &cart.title, slot_store::header_clean(&cart.rom));
        Some((cart, auto))
    }

    fn on_shelf(&self) -> bool {
        matches!(self.phase, Phase::Shelf)
    }

    pub fn browsed_rom(&self) -> Option<&std::path::Path> {
        if !self.on_shelf() {
            return None;
        }
        let shelf = self.shelf();
        shelf.carts.get(shelf.index).map(|c| c.rom.as_path())
    }

    fn insert(&mut self, force_clean: bool) {
        if !self.on_shelf() {
            return;
        }
        if self.web.as_ref().is_some_and(|web| web.busy()) {
            self.refuse();
            return;
        }
        self.utility=None; self.cheat_key.clear(); self.cheat_rows.clear(); self.cheat_pending=None;
        let at = self.shelf().index;
        let Some(cart) = self.shelf_mut().carts.get_mut(at).map(|c| {
            c.read_header();
            c.stem.clone()
        }) else {
            return;
        };
        eprintln!(
            "slot: launch: insert {cart} at {:.1} ms",
            crate::boot_time::ms()
        );
        self.play_held = None;
        self.refusal = None;
        self.refused_from = None;
        let platform = self.shelf().carts[at].platform;
        // A long A press means "start from the beginning" and overrides the
        // per-platform switch; a tap / boot insert follows the switch.
        let clean = force_clean || !self.state.resume(platform, ResumeKind::Load);
        self.remember_shelf();
        self.remember_played(platform, &cart);
        self.phase = Phase::Inserting {
            cart,
            t: 0.0,
            core_ready: false,
            resumed: false,
            clean,
        };
    }

    pub fn starting_clean(&self) -> bool {
        self.restart_clean || matches!(self.phase, Phase::Inserting { clean: true, .. })
    }

    pub fn on_core_restarted(&mut self) {
        self.restart_clean = false;
    }

    pub fn on_restart_failed(&mut self) {
        self.restart_clean = false;
    }

    fn play_hold(&mut self) {
        let Some(at) = self.play_held else {
            return;
        };
        // A long Y press owns the pad: never launch a cart under the overlay.
        if !self.on_shelf() || !matches!(self.shelf_sync, ShelfSync::Idle) {
            self.play_held = None;
            return;
        }
        if self.now().saturating_sub(at) >= PLAY_HOLD_MS {
            self.insert(true);
        }
    }

    fn eject(&mut self) {
        self.eject_inner(false);
    }

    /// 「重新开始游戏」: reset the running core in place, without ejecting or
    /// re-inserting the cartridge and without leaving the game page.
    fn restart_game(&mut self) {
        let Some(cart) = self.seated().map(str::to_string) else {
            return;
        };
        if !matches!(self.phase, Phase::Playing { .. }) {
            return;
        }
        crate::link_log::debug("restart the seated cart in place");
        self.utility = None;
        self.close_game_menu();
        // Persist the run exactly as an exit would, then let the session drop
        // the old core.  The phase stays Playing, so the shelf/insert animation
        // never runs; the fresh core simply takes over under the same page.
        self.flush_eject(&cart);
        self.flush_playtime_now();
        self.pending = None;
        self.refusal = None;
        self.refused_from = None;
        self.restart_clean = true;
        self.restart_pending = true;
    }

    /// One-shot: the session takes it when it drops the core of a restart.
    pub fn take_restart_pending(&mut self) -> bool {
        std::mem::take(&mut self.restart_pending)
    }

    fn eject_inner(&mut self, allow_single: bool) {
        if self.single_cart() && !allow_single {
            return self.refuse();
        }
        self.flush_playtime_now();
        self.cancel_shelf_sync();
        let cart = match &mut self.phase {
            Phase::Playing { cart } | Phase::Inserting { cart, .. } => std::mem::take(cart),
            _ => return,
        };
        self.utility=None; self.cheat_key.clear(); self.cheat_rows.clear(); self.cheat_pending=None;
        // A manual eject cancels a pending in-place restart before it can leak
        // its clean flag into the next cartridge.
        self.restart_clean = false;
        self.restart_pending = false;
        // The old fallback-cover refresh is gone; the default label is baked
        // into the cart face and does not depend on the exit screenshot.
        // A host room lives with the current game.  A follow switch is the one
        // eject that keeps it: the peer is deliberately moving this side into
        // the host's next cart.
        if self.link_active() && self.insert_after_eject.is_none() {
            if self.link_capacity.is_four() && self.link_client_id() == Some(0) {
                // The host is leaving this cart, not the room.  Drop the room
                // runtime but keep the listener alive; the joiners will come
                // back when the next cart is running.
                self.room_rehost = true;
                self.room_started = false;
                self.room_kick = None;
                self.close_room_panel();
                if let Some(session) = &mut self.link {
                    session.peers.clear();
                }
            } else {
                self.end_link();
            }
        }
        self.close_game_menu();
        self.flush_eject(&cart);
        self.pending = None;
        self.refusal = None;
        self.refused_from = None;
        self.phase = Phase::Ejecting {
            cart,
            t: -EJECT_HOLD_S,
        };
    }

    /// Drop the resume state when this platform opted out of automatic
    /// saving. The battery save is never filtered here.
    fn resume_wanted(&self, state: Option<Vec<u8>>) -> Option<Vec<u8>> {
        state.filter(|_| self.state.resume(self.platform, ResumeKind::Save))
    }

    fn flush_eject(&mut self, stem: &str) {
        self.settle_saves();
        let (Some(root), Some(snapshot)) = (&self.root, &self.snapshot) else {
            return;
        };
        let Some(state) = snapshot.state() else {
            eprintln!("slot: eject: the core gave up no state");
            return;
        };
        let (state, sav) = trusted_write(snapshot.as_ref(), state, "eject");
        let state = self.resume_wanted(state);
        let thumb = snapshot.thumb();
        match persist::eject_with_thumb(
            root,
            self.platform,
            self.core,
            stem,
            state.as_deref(),
            sav.as_deref(),
            thumb.as_deref(),
        ) {
            Ok(()) => {
                self.state.cart = None;
                self.state.cart_platform = None;
                self.card_failing.store(false, Ordering::Relaxed);
            }
            Err(e) => {
                eprintln!("slot: eject: {e}");
                self.card_failing.store(true, Ordering::Relaxed);
            }
        }
    }

    fn doze(&mut self) {
        self.flush_playtime_now();
        self.utility = None;
        self.game_intro = None;
        self.cart_delete_confirm = false;
        self.stop_web();
        self.cancel_shelf_sync();
        if self.link_active() {
            self.end_link();
        }
        self.close_game_menu();
        self.core_picker = None;
        if matches!(self.phase, Phase::Doze { .. }) {
            return;
        }
        self.state_writer.flush();
        self.flush_resume();
        let cart = match &mut self.phase {
            Phase::Playing { cart } | Phase::Polaroids { cart } => Some(std::mem::take(cart)),
            _ => None,
        };
        self.polaroids = None;
        self.phase = Phase::Doze { cart };
        self.dozed_at = self.now();
        self.radio.ask(RadioJob::Cool);
        if let Some(power) = &mut self.power {
            power.on_close();
        }
    }

    fn wake(&mut self) {
        let Phase::Doze { cart } = &mut self.phase else {
            return;
        };
        self.phase = match cart.take() {
            Some(cart) => Phase::Playing { cart },
            None => Phase::Shelf,
        };
        if let Some(power) = &mut self.power {
            power.on_open();
        }
    }

    pub fn on_doze_timeout(&mut self) {
        if !matches!(self.phase, Phase::Doze { .. }) {
            return;
        }
        self.begin_power_off();
    }

    fn power_press(&mut self) {
        if std::mem::take(&mut self.woke_on_press) {
            return;
        }
        match self.phase {
            Phase::Doze { .. } => self.wake(),
            _ => self.doze(),
        }
    }

    fn open_power_menu(&mut self) {
        if self.power_menu.is_some() {
            return;
        }
        if self.link_active() {
            return self.refuse();
        }
        self.cancel_shelf_sync();
        self.flush_resume();
        self.power_menu = Some(0);
    }

    fn power_menu_input(&mut self, action: Action) {
        let Some(index) = self.power_menu else {
            return;
        };
        let last = PowerChoice::ALL.len() - 1;
        match action {
            Action::GbaDown(Btn::Up) => {
                self.power_menu = Some(if index == 0 { last } else { index - 1 })
            }
            Action::GbaDown(Btn::Down) => {
                self.power_menu = Some(if index >= last { 0 } else { index + 1 })
            }
            Action::GbaDown(Btn::B) => self.power_menu = None,
            Action::GbaDown(Btn::A) => {
                self.power_menu = None;
                self.close_game_menu();
                match PowerChoice::ALL[index] {
                    PowerChoice::Restart => {
                        self.restarting = true;
                        self.act_at = self.now() + SHUTDOWN_SHOW_MS;
                        self.set_led(LedState::Off);
                    }
                    PowerChoice::PowerOff => self.begin_power_off(),
                    PowerChoice::Repair => self.begin_repair(),
                }
            }
            _ => {}
        }
    }

    fn refresh_sync_mods(&mut self) {
        let lang = self.language;
        let Some(root) = self.root.clone() else {
            self.sync_mods = vec![cloud_sync_choice(lang)];
            self.sync_mod_index = 0;
            return;
        };
        let current = self.sync_mods.get(self.sync_mod_index).cloned();
        let mut choices = vec![cloud_sync_choice(lang)];
        if let Ok(rows) = slot_mods::list(&root) {
            for row in rows {
                if !row.enabled || row.error.is_some() {
                    continue;
                }
                let Ok(detail) = slot_mods::read_mod(&root, &row.id) else {
                    continue;
                };
                // New mod actions opt into the cloud animation with
                // `ui.animation = "cloud_sync"`.  Older manual actions have no
                // `ui` at all: they were selectable before that field existed
                // and must stay selectable, using the generic mods screen.
                let action = detail
                    .actions
                    .iter()
                    .find(|action| {
                        action.enabled
                            && action.timing == Some(slot_mods::Timing::Manual)
                            && action
                                .ui
                                .as_ref()
                                .is_some_and(|ui| ui.animation == "cloud_sync")
                    })
                    .or_else(|| {
                        detail.actions.iter().find(|action| {
                            action.enabled
                                && action.timing == Some(slot_mods::Timing::Manual)
                                && action.ui.is_none()
                                && action.capabilities.iter().any(|capability| {
                                    matches!(
                                        capability.as_str(),
                                        "fs:saves"
                                            | "fs:states"
                                            | "webdav:read"
                                            | "webdav:write"
                                            | "net:base_url"
                                    )
                                })
                        })
                    });
                if let Some(action) = action {
                    choices.push(SyncModChoice {
                        cloud: false,
                        name: short_sync_name(&row.id, &row.name),
                        mod_id: row.id,
                        action_id: action.id.clone(),
                        ui: action.ui.clone(),
                    });
                }
            }
        }
        self.sync_mods = choices;
        if let Some(current) = current {
            if let Some(index) = self
                .sync_mods
                .iter()
                .position(|choice| choice.name == current.name)
            {
                self.sync_mod_index = index;
            } else {
                self.sync_mod_index = 0;
            }
        } else {
            self.sync_mod_index = 0;
        }
    }

    fn step_sync_mod(&mut self, delta: isize) {
        if self.sync_mods.len() < 2 {
            return;
        }
        let len = self.sync_mods.len() as isize;
        let next = (self.sync_mod_index as isize + delta).rem_euclid(len);
        self.sync_mod_index = next as usize;
        self.sync_picker_dir = if delta < 0 { -1.0 } else { 1.0 };
    }

    fn open_front_deck(&mut self) {
        if self.front_deck.is_some() {
            return;
        }
        let (Some(root), Some(cart)) = (
            self.root.clone(),
            self.shelf().carts.get(self.shelf().index).cloned(),
        ) else {
            return;
        };
        let manifest = slot_store::fronts::load(&root, cart.platform, &cart.stem);
        let faces: Vec<_> = manifest
            .map(|manifest| {
                manifest
                    .faces
                    .into_iter()
                    .filter(|face| slot_store::fronts::compatible(&face.model, cart.model))
                    .collect()
            })
            .unwrap_or_default();
        let selected = slot_store::cart_meta::read(&root, cart.platform, &cart.rom, &cart.stem)
            .and_then(|meta| slot_store::fronts::selected_id(&meta).map(str::to_string))
            .and_then(|id| faces.iter().position(|face| face.id == id).map(|i| i + 1))
            .unwrap_or(0);
        self.front_deck = Some(FrontDeck {
            root,
            cart,
            faces,
            selected,
            scroll: selected as f32,
            velocity: 0.0,
            held: None,
        });
    }

    fn close_front_deck(&mut self) {
        self.front_deck = None;
        self.front_deck_texs.clear();
        self.front_deck_title = None;
        self.front_deck_controls.clear();
        self.front_deck_names.clear();
        self.front_deck_counter = None;
    }

    fn front_deck_input(&mut self, action: Action) {
        let now = self.now();
        let Some(deck) = &mut self.front_deck else {
            return;
        };
        match action {
            Action::GbaDown(Btn::Left) | Action::ShelfLeft => {
                deck.step(-1);
                deck.held = Some((-1, now + 400));
            }
            Action::GbaDown(Btn::Right) | Action::ShelfRight => {
                deck.step(1);
                deck.held = Some((1, now + 400));
            }
            Action::GbaUp(Btn::Left) | Action::GbaUp(Btn::Right) => {
                deck.held = None;
            }
            Action::GbaDown(Btn::A) => self.apply_front_deck(),
            Action::GbaDown(Btn::B) | Action::GbaDown(Btn::X) => self.close_front_deck(),
            _ => {}
        }
    }

    fn apply_front_deck(&mut self) {
        let Some(deck) = &self.front_deck else {
            return;
        };
        let cart = deck.cart.clone();
        let is_default = deck.selected == 0;
        let face = if is_default {
            None
        } else {
            deck.faces.get(deck.selected - 1)
        };
        if !is_default && face.is_none() {
            self.close_front_deck();
            return;
        }
        let face_path = face.map(|face| {
            slot_store::fronts::face_dir(&deck.root, deck.cart.platform, &deck.cart.stem)
                .join(&face.file)
        });
        let id = face.map(|face| face.id.clone());
        if slot_store::cart_meta::update(&deck.root, &cart, |meta| match &id {
            Some(id) => {
                meta.extra
                    .insert("front_face".to_string(), serde_json::Value::String(id.clone()));
            }
            None => {
                meta.extra.remove("front_face");
            }
        })
        .is_ok()
        {
            if let Some(selected) = self.shelves[self.shelf_at]
                .1
                .carts
                .iter_mut()
                .find(|item| item.rom == cart.rom)
            {
                selected.front = face_path;
            }
            self.invalidate_cart_faces();
        }
        self.close_front_deck();
    }

    fn update_front_deck(&mut self) {
        let now = self.now();
        let Some(deck) = &mut self.front_deck else {
            return;
        };
        if let Some((direction, next)) = deck.held {
            if now >= next {
                deck.step(direction);
                deck.held = Some((direction, now + 85));
            }
        }
        let target = deck.selected as f32;
        let dt = 1.0 / 60.0;
        let spring = 16.0;
        let damping = 2.0 * spring;
        let accel = (target - deck.scroll) * spring * spring - damping * deck.velocity;
        deck.velocity += accel * dt;
        deck.scroll += deck.velocity * dt;
        if (target - deck.scroll).abs() < 0.001 && deck.velocity.abs() < 0.01 {
            deck.scroll = target;
            deck.velocity = 0.0;
        }
    }

    /// Test/diagnostic view of the front carousel: (option count, selected).
    pub fn front_deck_status(&self) -> Option<(usize, usize)> {
        self.front_deck
            .as_ref()
            .map(|deck| (deck.count(), deck.selected))
    }

    /// Display names for the front deck, default shell first.
    pub(crate) fn front_deck_names(&self) -> Option<Vec<String>> {
        let deck = self.front_deck.as_ref()?;
        let mut names = Vec::with_capacity(deck.count());
        names.push(
            slot_i18n::t(self.language, "device.app.front_deck.default").to_string(),
        );
        names.extend(deck.faces.iter().map(|face| face.name.clone()));
        Some(names)
    }

    /// Cart clones for the frontend face builder.  The first entry is always
    /// the untouched default shell; the rest carry one custom variant each.
    pub(crate) fn front_deck_carts(&self) -> Option<Vec<Cart>> {
        let deck = self.front_deck.as_ref()?;
        let dir = slot_store::fronts::face_dir(&deck.root, deck.cart.platform, &deck.cart.stem);
        let mut carts = Vec::with_capacity(deck.count());
        let mut default = deck.cart.clone();
        default.front = None;
        carts.push(default);
        carts.extend(deck.faces.iter().map(|face| {
            let mut cart = deck.cart.clone();
            cart.front = Some(dir.join(&face.file));
            cart
        }));
        Some(carts)
    }

    pub(crate) fn set_front_deck_faces(&mut self, faces: Vec<(TexId, u32, u32)>) {
        self.front_deck_texs = faces;
    }

    pub(crate) fn set_front_deck_texts(
        &mut self,
        title: Option<(TexId, u32, u32)>,
        controls: Vec<(TexId, u32)>,
        names: Vec<(TexId, u32, u32)>,
        counter: Option<(TexId, u32, u32)>,
    ) {
        self.front_deck_title = title;
        self.front_deck_controls = controls;
        self.front_deck_names = names;
        self.front_deck_counter = counter;
    }

    fn open_core_picker(&mut self) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let Some(cart) = self.shelf().carts.get(self.shelf().index).cloned() else {
            return;
        };
        self.sync_picker = None;
        // Opening the PCB is the one moment where a disabled/uninstalled mod
        // is removed from the chip and the default cloud route is restored.
        self.refresh_sync_mods();
        let options = slot_store::available_options(&root, cart.platform);
        let now = self.now();
        let seat = slot_store::core_for_platform(&root, &cart.stem, cart.platform);
        let mut picker = if options.len() > 2 && cart.platform == Platform::Gba {
            let alt = slot_store::tray_alt(&root, cart.platform)
                .filter(|core| options.contains(core))
                .or_else(|| options.contains(&Core::Gpsp).then_some(Core::Gpsp));
            CorePicker::open_three(seat, options, alt, now)
        } else {
            CorePicker::open(seat, options, now)
        };
        if self.core_faces_ready() {
            picker.start(now);
        }
        self.core_picker = Some(picker);
        self.shelf_mut().release_hold();
        self.play_held = None;
    }

    pub fn core_faces_ready(&self) -> bool {
        self.core_faces_stem
            .as_deref()
            .is_some_and(|stem| self.selected_stem() == Some(stem))
    }

    fn core_picker_input(&mut self, action: Action) {
        if self.front_deck.is_some() {
            self.front_deck_input(action);
            return;
        }
        if self.sync_picker.is_some() {
            self.sync_picker_input(action);
            return;
        }
        if action == Action::GbaDown(Btn::X) {
            self.open_front_deck();
            return;
        }
        if action == Action::GbaDown(Btn::Y) {
            self.open_sync_picker();
            return;
        }
        let press = match action {
            Action::GbaDown(Btn::Left) | Action::ShelfLeft => Press::Left,
            Action::GbaDown(Btn::Right) | Action::ShelfRight => Press::Right,
            Action::GbaDown(Btn::A) => Press::Keep,
            Action::GbaDown(Btn::B) => Press::Back,
            _ => return,
        };
        let now = self.now();
        let Some(picker) = &mut self.core_picker else {
            return;
        };
        let outcome = picker.press(press, now);
        if let Outcome::Write(core) = outcome {
            let Some(root) = self.root.clone() else {
                return;
            };
            // A pack can be removed through the Web while this page is open:
            // never write a core whose .so is no longer on the card.
            if !core.is_available(&root) {
                self.core_picker = None;
                self.hud.toast(Toast::CoreMissing, now);
                return;
            }
            self.write_core(core);
            if let Some(cart) = self.shelf().carts.get(self.shelf().index) {
                if cart.platform == Platform::Gba && core != Core::Mgba {
                    if let Err(error) = slot_store::write_tray_alt(&root, cart.platform, core) {
                        eprintln!("slot: core: could not write core_tray.txt: {error}");
                    }
                }
            }
        }
    }

    /// 「联机」in the in-game menu: the same door SELECT+M opens.
    ///
    /// Only the panel has to go first, so the link screen is not drawn under a
    /// menu that still owns the input. A link that is already running opens its
    /// own page: ending it is a deliberate second step there (断开联机 asks
    /// first), never the first thing a stray A does.
    fn open_link_from_menu(&mut self) {
        self.disable_cheats_for_link();
        self.utility = None;
        if self.link_active() {
            self.open_link_admin();
            return;
        }
        self.open_game_menu();
    }

    fn open_game_menu(&mut self) {
        if self.game_menu.is_some() {
            return;
        }
        if self.link_active() {
            if self.single_machine_link() {
                self.open_link_admin();
                return;
            }
            return self.refuse();
        }
        self.wifi_activity_started();
        if self.single_machine_link() {
            // A Famicom, Super Famicom or Mega Drive has no link hardware to
            // choose between — no cable, no wireless adapter — so the hotspot
            // is the only transport and the two ends play one console with
            // two pads. `LinkKind::Cable` here only picks which of the two
            // link screens is drawn.
            //
            // Checked before the Advance/Game Boy branch on purpose: that one
            // asks the *cart* whether it carries a link, and an FC/SFC/MD cart
            // carries nothing to ask about.
            self.link_hardware = LinkKind::Cable;
            self.radio.ask(RadioJob::Warm);
            self.game_menu = Some(GameMenu::Pick(self.last_role));
            return;
        }
        if self.core == Core::Mgba {
            // mGBA links over the cable only. A wireless override left over
            // from another core would keep this screen shut with no way back,
            // so drop it first and let the cart's own hardware speak.
            if let Some(stem) = self.seated().map(str::to_string) {
                if self.link_mode(&stem).0 == LinkKind::Wireless
                    && self.link_choices.remove(&stem).is_some()
                {
                    crate::link_log::debug(format!(
                        "link: dropped an mGBA wireless override for {stem:?}"
                    ));
                }
            }
            let wireless = self
                .seated()
                .is_some_and(|stem| self.link_mode(stem).0 == LinkKind::Wireless);
            if wireless {
                self.hud.toast(Toast::NeedsGpsp, self.now());
                return;
            }
            self.link_hardware = LinkKind::Cable;
            self.radio.ask(RadioJob::Warm);
            self.game_menu = Some(GameMenu::Pick(self.last_role));
            return;
        }
        if self.core == Core::Armgba {
            // armGBA carries a two-player session over libretro's netpacket
            // interface (Link Mode Separate): the cable, or the Wireless
            // Adapter. Its netpacket implementation starts from gpSP's
            // carried whitelist, so an unproven cart is refused before a
            // session can start waiting for a reply that never comes.
            if self.platform != Platform::Gba {
                self.hud.toast(Toast::NoLink, self.now());
                return;
            }
            let carried = self
                .seated()
                .and_then(|stem| self.auto_link(stem))
                .is_some_and(|(cart, _)| {
                    crate::link_kind::armgba_link_carried(&cart.code, &cart.title)
                });
            if !carried {
                self.hud.toast(Toast::NoLink, self.now());
                return;
            }
            self.link_hardware = self
                .seated()
                .map_or(LinkKind::Cable, |stem| self.link_mode(stem).0);
            self.radio.ask(RadioJob::Warm);
            self.game_menu = Some(GameMenu::Pick(self.last_role));
            return;
        }
        if self.platform != Platform::Gba {
            self.hud.toast(Toast::NoLink, self.now());
            return;
        }
        let carried = self
            .seated()
            .and_then(|stem| self.auto_link(stem))
            .is_some_and(|(cart, _)| link_carried(&cart.code, &cart.title));
        if !carried {
            self.hud.toast(Toast::NoLink, self.now());
            return;
        }
        if self.core != Core::Gpsp {
            self.hud.toast(Toast::NeedsGpsp, self.now());
            return;
        }
        let hardware = self
            .seated()
            .map_or(LinkKind::Cable, |stem| self.link_mode(stem).0);
        self.link_hardware = hardware;
        self.radio.ask(RadioJob::Warm);
        self.game_menu = Some(GameMenu::Pick(self.last_role));
    }

    fn game_menu_shortcut(&mut self) {
        // SELECT+M is the link shortcut, not the seven-row in-game menu (M).
        // Cheats cannot stay on while linked, so clear them once here and tell
        // the player instead of changing the state silently.
        self.disable_cheats_for_link();
        if self.link_active() {
            // Same door as the in-game 「联机」 row: the session page for a
            // Famicom link, the end-of-link question for the Advance's cable.
            return self.open_link_from_menu();
        }
        let Some(client_id) = self.link_client_id() else {
            return self.open_game_menu();
        };
        let now = self.now();
        self.game_menu = Some(GameMenu::Linked {
            role: LinkRow::from_client_id(client_id),
            worked: now,
            since: now,
            opened: true,
        });
    }

    /// SELECT+M is the link shortcut; cheats cannot stay on while linked.
    fn disable_cheats_for_link(&mut self) {
        if !self.cheat_rows.iter().any(|cheat| cheat.enabled) {
            return;
        }
        for cheat in &mut self.cheat_rows {
            cheat.enabled = false;
        }
        self.cheat_pending = Some(Vec::new());
        let lang = self.language;
        self.say_notice(
            slot_i18n::t(lang, "device.app.cheats.cleared_title"),
            slot_i18n::t(lang, "device.app.cheats.cleared_detail"),
        );
    }

    fn end_link_from_menu(&mut self) {
        let role = self
            .link_client_id()
            .map_or(self.last_role, LinkRow::from_client_id);
        self.end_link();
        self.hud.toast(Toast::LinkEnded, self.now());
        self.unplug(role);
    }

    fn unplug(&mut self, role: LinkRow) {
        self.game_menu = Some(GameMenu::Unplug {
            role,
            since: self.now(),
        });
    }

    pub fn set_radio_jobs(&mut self, jobs: Box<dyn RadioJobs>) {
        self.radio = jobs;
    }

    // ---- main-shelf sync (project book §4.0, §5.5, §6) --------------------

    pub fn set_sync_launcher(&mut self, launcher: Box<dyn SyncLauncher>) {
        self.sync_launcher = launcher;
    }

    pub fn set_polaroid_empty_face(&mut self, tex: TexId, w: u32, h: u32) {
        if let Some(p) = &mut self.polaroids {
            p.set_empty_face(tex, w, h);
        }
    }

    /// The generated sync-stage art, uploaded once at boot.
    pub fn set_sync_art(&mut self, art: SyncArt) {
        self.sync_art = Some(art);
    }

    /// The text faces the frontend rasterised from [`App::sync_texts`].
    pub fn set_sync_text_faces(&mut self, faces: SyncFaces) {
        self.sync_faces = faces;
    }

    /// True while the shelf sync overlay owns the pad and the screen.
    pub fn shelf_sync_active(&self) -> bool {
        !matches!(self.shelf_sync, ShelfSync::Idle)
    }

    pub fn shelf_sync(&self) -> &ShelfSync {
        &self.shelf_sync
    }

    /// True while the sync sheet owns the screen.  The sheet prints the game
    /// title itself, so the shelf must stop drawing its own copy.
    pub fn sync_sheet_up(&self) -> bool {
        match &self.shelf_sync {
            ShelfSync::Running { request, .. } => {
                request.mode == SyncRequestMode::Cloud || request.ui.is_some()
            }
            ShelfSync::Settling { .. } | ShelfSync::Connecting { .. } => true,
            _ => false,
        }
    }

    /// The strings the overlay needs, rebuilt from the state machine.  The
    /// frontend compares this value every frame and only re-rasterises text
    /// faces when it changes.
    pub fn sync_texts(&self) -> SyncTexts {
        let lang = self.language;
        // Idle/opening/holding frames do not draw the sheet; do not build five
        // i18n strings for them on every frame.
        if !matches!(
            &self.shelf_sync,
            ShelfSync::Running { .. }
                | ShelfSync::Settling { .. }
                | ShelfSync::Connecting { .. }
                | ShelfSync::Ejecting { .. }
                | ShelfSync::Result { .. }
        ) {
            return SyncTexts::default();
        }
        match &self.shelf_sync {
            ShelfSync::Running {
                stage,
                request,
                progress,
                progress_label,
                direction,
                ..
            } => {
                let manual = request.mode == SyncRequestMode::Mods;
                let show_cloud = request.ui.as_ref().map_or(true, |ui| ui.show_cloud);
                let subtitle_direction =
                    (*direction).or_else(|| Self::ui_direction(request.ui.as_ref()));
                SyncTexts {
                    title: Self::sync_title(lang, request.ui.as_ref()),
                    subtitle: self.sync_subtitle(lang, manual, subtitle_direction, false),
                    banner: stage.map_or_else(
                        || {
                            if manual {
                                slot_i18n::t(lang, "device.app.sync.running").to_string()
                            } else {
                                slot_i18n::t(lang, "device.app.sync.preparing").to_string()
                            }
                        },
                        |stage| stage.line().to_string(),
                    ),
                    rail: Self::sync_rail_labels(lang, show_cloud),
                    progress_left: if manual {
                        progress_label
                            .clone()
                            .filter(|label| !label.trim().is_empty())
                            .unwrap_or_else(|| {
                                stage.map_or_else(
                                    || slot_i18n::t(lang, "device.app.sync.running").to_string(),
                                    |stage| stage.line().to_string(),
                                )
                            })
                    } else {
                        sync_stage_step(*stage)
                            .map(|step| Self::sync_stage_counter(lang, step))
                            .unwrap_or_default()
                    },
                    progress_right: if manual {
                        progress
                            .map(|value| {
                                format!("{}%", (value.clamp(0.0, 1.0) * 100.0).round() as u32)
                            })
                            .unwrap_or_default()
                    } else {
                        String::new()
                    },
                    completion_hint: String::new(),
                }
            }
            // The conflict pages are full-screen faces; they own their copy.
            ShelfSync::Conflict { .. } => SyncTexts::default(),
            ShelfSync::Settling {
                text,
                ui,
                manual,
                direction,
                noop,
                ..
            } => {
                let show_cloud = ui.as_ref().map_or(true, |ui| ui.show_cloud);
                let subtitle_direction =
                    direction.or_else(|| Self::ui_direction(ui.as_ref()));
                SyncTexts {
                    title: Self::sync_title(lang, ui.as_ref()),
                    subtitle: self.sync_subtitle(lang, *manual, subtitle_direction, true),
                    banner: text.clone(),
                    rail: Self::sync_rail_labels(lang, show_cloud),
                    progress_left: if *noop {
                        slot_i18n::t(lang, "device.app.sync.latest").to_string()
                    } else {
                        Self::sync_stage_counter(lang, 5)
                    },
                    progress_right: String::new(),
                    completion_hint: slot_i18n::t(lang, "device.app.sync.rail.done").to_string(),
                }
            }
            ShelfSync::Result { text, .. } => SyncTexts {
                banner: text.clone(),
                ..SyncTexts::default()
            },
            ShelfSync::Connecting { .. } => SyncTexts {
                title: slot_i18n::t(lang, "device.app.sync.title").to_string(),
                subtitle: self.sync_subtitle(lang, false, None, false),
                banner: slot_i18n::t(lang, "device.app.sync.connecting").to_string(),
                rail: Self::sync_rail_labels(lang, true),
                progress_left: Self::sync_stage_counter(lang, 1),
                ..SyncTexts::default()
            },
            ShelfSync::Ejecting { text, .. } => SyncTexts {
                banner: text.clone(),
                progress_left: slot_i18n::t(lang, "device.app.sync.done").to_string(),
                ..SyncTexts::default()
            },
            ShelfSync::Idle
            | ShelfSync::Holding { .. }
            | ShelfSync::Opening { .. }
            | ShelfSync::Unholding { .. }
            | ShelfSync::Swapping { .. }
            | ShelfSync::Choice { .. } => SyncTexts::default(),
        }
    }

    /// The direction a manual mod declared, used until the CLI reports one.
    fn ui_direction(ui: Option<&slot_mods::ActionUi>) -> Option<Direction> {
        ui.and_then(|ui| ui.direction.as_deref())
            .and_then(Direction::parse)
    }

    /// The sheet's title: the mod's declare title, or the built-in cloud title.
    fn sync_title(lang: Language, ui: Option<&slot_mods::ActionUi>) -> String {
        match ui {
            Some(ui) if ui.animation == "cloud_sync" => {
                let title = ui.title.trim();
                if title.is_empty() {
                    slot_i18n::t(lang, "device.app.cheats.syncing").to_string()
                } else {
                    title.to_string()
                }
            }
            _ => slot_i18n::t(lang, "device.app.sync.title").to_string(),
        }
    }

    /// `《游戏名》`, plus the direction or the completion suffix when known.
    fn sync_subtitle(
        &self,
        lang: Language,
        manual: bool,
        direction: Option<Direction>,
        settled: bool,
    ) -> String {
        let Some(cart) = self.shelf().carts.get(self.shelf().index) else {
            return String::new();
        };
        let game = slot_ui::label_text(cart);
        let game = game.trim();
        if game.is_empty() {
            return String::new();
        }
        let key = if manual {
            "device.app.sync.subtitle_manual"
        } else {
            "device.app.sync.subtitle"
        };
        let base = slot_i18n::t_args(lang, key, &[("game", game)]);
        let suffix = if settled {
            Some(slot_i18n::t(lang, "device.app.sync.rail.done").to_string())
        } else {
            direction.map(|direction| match direction {
                Direction::Upload => {
                    slot_i18n::t(lang, "device.app.sync.direction_upload").to_string()
                }
                Direction::Download => {
                    slot_i18n::t(lang, "device.app.sync.direction_download").to_string()
                }
            })
        };
        match suffix {
            Some(suffix) if !suffix.is_empty() => format!("{base} · {suffix}"),
            _ => base,
        }
    }

    fn sync_rail_labels(lang: Language, show_cloud: bool) -> [String; 5] {
        [
            slot_i18n::t(lang, "device.app.sync.rail.network").to_string(),
            slot_i18n::t(
                lang,
                if show_cloud {
                    "device.app.sync.rail.cloud"
                } else {
                    "device.app.sync.rail.connect"
                },
            )
            .to_string(),
            slot_i18n::t(lang, "device.app.sync.rail.transfer").to_string(),
            slot_i18n::t(lang, "device.app.sync.rail.verify").to_string(),
            slot_i18n::t(lang, "device.app.sync.rail.done").to_string(),
        ]
    }

    fn sync_stage_counter(lang: Language, step: u8) -> String {
        slot_i18n::t_args(
            lang,
            "device.app.sync.stage",
            &[("step", step.to_string().as_str())],
        )
    }

    /// Y went down on the shelf: arm the long-press timer.
    fn start_sync_hold(&mut self) {
        if !matches!(self.shelf_sync, ShelfSync::Idle) || !matches!(self.phase, Phase::Shelf) {
            return;
        }
        self.wifi_activity_started();
        if self.web.as_ref().is_some_and(|web| web.busy()) {
            self.refuse();
            return;
        }
        if self.selected_stem().is_none() {
            return;
        }
        // The hold starts the PCB opening animation; only then fall back to
        // the cloud chip if the selected mod is no longer available.
        self.refresh_sync_mods();
        self.sync_hold_capability = self
            .root
            .as_deref()
            .is_some_and(|root| self.cloud_is_the_only_sync(root));
        self.shelf_mut().release_hold();
        self.play_held = None;
        self.sync_open_at = None;
        self.sync_close_at = None;
        self.sync_swap_card = None;
        self.sync_card = None;
        self.shelf_sync = ShelfSync::Holding {
            since: self.now(),
        };
    }

    /// Keys while the overlay is up.  Only the handles documented in §6.4 get
    /// through; everything else is frozen until the overlay is back to Idle
    /// (A/M/X/START/L1/R1/SELECT then keep their old shelf meaning).
    fn shelf_sync_input(&mut self, action: Action) {
        if let ShelfSync::Holding { since } = &self.shelf_sync {
            let since = *since;
            if action == Action::GbaUp(Btn::Y) {
                let elapsed = self.now().saturating_sub(since);
                if elapsed >= SYNC_HOLD_MS {
                    self.begin_sync(None);
                } else {
                    let from = (elapsed as f32 / OPEN_MS as f32).clamp(0.0, 1.0);
                    self.shelf_sync = ShelfSync::Unholding {
                        since: self.now(),
                        from,
                        preview: sync_preview_at(elapsed),
                    };
                    self.wifi_activity_finished();
                }
            }
            return;
        }
        if matches!(
            self.shelf_sync,
            ShelfSync::Opening { .. } | ShelfSync::Unholding { .. } | ShelfSync::Swapping { .. }
        ) {
            return;
        }
        if matches!(self.shelf_sync, ShelfSync::Choice { .. }) {
            self.choice_input(action);
            return;
        }
        if matches!(self.shelf_sync, ShelfSync::Running { .. }) {
            if action == Action::GbaDown(Btn::B) {
                self.cancel_with_banner();
            }
            return;
        }
        if matches!(self.shelf_sync, ShelfSync::Conflict { .. }) {
            self.conflict_input(action);
            return;
        }
        if matches!(self.shelf_sync, ShelfSync::Connecting { .. }) {
            if action == Action::GbaDown(Btn::B) {
                self.sync_pending = None;
                self.sync_warmup = None;
                // The network card may already be in the slot at this stage.
                self.sync_insert = None;
                self.sync_card = None;
                self.shelf_sync = ShelfSync::Idle;
                self.wifi_activity_finished();
            }
            return;
        }
        if matches!(self.shelf_sync, ShelfSync::Ejecting { .. }) {
            return;
        }
        if matches!(self.shelf_sync, ShelfSync::Settling { .. }) {
            if !matches!(action, Action::GbaUp(_)) {
                // Dismissing the settle beat early must still take the network
                // cartridge out of the slot: leaving `sync_card` behind hides
                // the game card for the rest of the session.
                let now = self.now();
                let text = match &self.shelf_sync {
                    ShelfSync::Settling { text, .. } => text.clone(),
                    _ => String::new(),
                };
                self.sync_insert = None;
                if self.sync_card.is_some() {
                    self.shelf_sync = ShelfSync::Ejecting { since: now, text };
                } else {
                    self.shelf_sync = ShelfSync::Idle;
                }
            }
            return;
        }
        if matches!(self.shelf_sync, ShelfSync::Result { .. }) {
            // Any fresh press dismisses the result banner early.
            if !matches!(action, Action::GbaUp(_)) {
                self.shelf_sync = ShelfSync::Idle;
            }
        }
    }

    /// Keys while a generic mod choice is up: ↑/↓ (and ←/→) move, A confirms,
    /// B cancels the whole manual run.
    fn choice_input(&mut self, action: Action) {
        let lang = self.language;
        let ShelfSync::Choice {
            request,
            mut state,
        } = std::mem::replace(&mut self.shelf_sync, ShelfSync::Idle)
        else {
            return;
        };
        match action {
            Action::GbaDown(Btn::Up)
            | Action::GbaDown(Btn::Left)
            | Action::ShelfLeft => {
                state.previous();
                self.shelf_sync = ShelfSync::Choice { request, state };
            }
            Action::GbaDown(Btn::Down)
            | Action::GbaDown(Btn::Right)
            | Action::ShelfRight => {
                state.next();
                self.shelf_sync = ShelfSync::Choice { request, state };
            }
            Action::GbaDown(Btn::A) | Action::Insert => {
                let Some(option) = state
                    .request
                    .options
                    .get(state.selected)
                    .map(|option| option.id.clone())
                else {
                    self.shelf_sync = ShelfSync::Choice { request, state };
                    return;
                };
                let request = request.with_choice(state.request.key.clone(), option);
                self.launch_choice(request);
            }
            Action::GbaDown(Btn::B) => {
                let fallback = match state.request.kind {
                    slot_mods::ChoiceKind::Choice => None,
                    slot_mods::ChoiceKind::Confirm => Some("no"),
                    slot_mods::ChoiceKind::Message => Some("ok"),
                };
                if let Some(option) = fallback.filter(|option| {
                    state
                        .request
                        .options
                        .iter()
                        .any(|candidate| candidate.id == *option)
                }) {
                    let request =
                        request.with_choice(state.request.key.clone(), option.to_string());
                    self.launch_choice(request);
                } else {
                    self.wifi_activity_finished();
                    let now = self.now();
                    self.show_sync_result(slot_i18n::t(lang, "device.app.common.cancelled"), now);
                }
            }
            _ => self.shelf_sync = ShelfSync::Choice { request, state },
        }
    }

    /// Relaunch `mods run` with the accumulated `--choice` answers.
    fn launch_choice(&mut self, request: SyncRequest) {
        let now = self.now();
        self.sync_pop_at = None;
        if let Some(reason) = self.sync_refusal() {
            self.wifi_activity_finished();
            self.show_sync_failure(reason);
            return;
        }
        let run = self.sync_launcher.launch(request.clone());
        self.wifi_activity_started();
        self.shelf_mut().release_hold();
        self.play_held = None;
        self.shelf_sync = ShelfSync::Running {
            run,
            request,
            started: now,
            stage: None,
            direction: None,
            conflict: None,
            progress: None,
            progress_label: None,
        };
    }

    /// The UI data for the generic manual-mod choice modal.
    pub fn mod_choice_ui(&self) -> Option<ModChoiceUi> {
        let ShelfSync::Choice { state, .. } = &self.shelf_sync else {
            return None;
        };
        Some(ModChoiceUi {
            title: state.request.title.clone(),
            body: state.request.body.clone(),
            options: state
                .request
                .options
                .iter()
                .map(|option| option.label.clone())
                .collect(),
            selected: state.selected,
        })
    }

    // ---- multi-page conflict (project book §7) --------------------------

    /// Keys while the conflict pages are up: ←/→ pages, ↑/↓ direction, A
    /// confirms the page, B abandons the remaining units.
    fn conflict_input(&mut self, action: Action) {
        let lang = self.language;
        let ShelfSync::Conflict { mut state } =
            std::mem::replace(&mut self.shelf_sync, ShelfSync::Idle)
        else {
            return;
        };
        match action {
            Action::GbaDown(Btn::Left) | Action::ShelfLeft => {
                state.prev_page();
                state.notice = None;
                self.shelf_sync = ShelfSync::Conflict { state };
            }
            Action::GbaDown(Btn::Right) | Action::ShelfRight => {
                state.next_page();
                state.notice = None;
                self.shelf_sync = ShelfSync::Conflict { state };
            }
            Action::GbaDown(Btn::Up) | Action::GbaDown(Btn::Down) => {
                if !state.page_locked() {
                    let next = state.direction().other();
                    state.set_direction(next);
                    state.error = None;
                    state.notice = None;
                }
                self.shelf_sync = ShelfSync::Conflict { state };
            }
            Action::GbaDown(Btn::A) | Action::Insert => {
                if state.page_locked() {
                    state.notice = Some(slot_i18n::t(lang, "device.app.sync.check").to_string());
                    self.shelf_sync = ShelfSync::Conflict { state };
                } else {
                    self.launch_conflict_sync(state);
                }
            }
            Action::GbaDown(Btn::B) => self.abandon_conflict(state),
            _ => self.shelf_sync = ShelfSync::Conflict { state },
        }
    }

    /// Launch the CLI for the current conflict page; the conflict state rides
    /// along in the run and is resumed by [`Self::finish_conflict_stage`].
    fn launch_conflict_sync(&mut self, mut state: ConflictState) {
        let lang = self.language;
        self.sync_pop_at = None;
        let (units, direction, pending) = if state.page == ConflictPage::All {
            let targets: Vec<UnitKind> = if state.retry.is_empty() {
                state.units.iter().map(|unit| unit.kind).collect()
            } else {
                state.retry.clone()
            };
            (
                targets.clone(),
                state.all_choice,
                ConflictPending::Both(targets),
            )
        } else {
            let kind = state.page.unit().unwrap_or(UnitKind::State);
            (vec![kind], state.direction(), ConflictPending::Unit(kind))
        };
        let now = self.now();
        let Some((root, stem, platform, emulator)) = self.sync_target() else {
            state.error = Some(slot_i18n::t(lang, "device.app.sync.no_card").to_string());
            self.shelf_sync = ShelfSync::Conflict { state };
            return;
        };
        if let Some(reason) = self.sync_refusal() {
            state.error = Some(reason.to_string());
            self.shelf_sync = ShelfSync::Conflict { state };
            return;
        }
        let mut request = SyncRequest::new(platform.dir_name(), emulator.as_str(), stem, root);
        if units.len() == 1 {
            request = request.with_only(units[0]);
        }
        let mut resolve = ResolveSpec::default();
        let mut expect = ExpectedVersions::default();
        for kind in &units {
            match kind {
                UnitKind::State => resolve.state = Some(direction.direction()),
                UnitKind::Sav => resolve.sav = Some(direction.direction()),
            }
            if let Some(version) = state.unit(*kind).and_then(|unit| unit.info.cloud.version) {
                match kind {
                    UnitKind::State => expect.state = Some(version),
                    UnitKind::Sav => expect.sav = Some(version),
                }
            }
        }
        state.pending = Some(pending);
        state.error = None;
        state.notice = None;
        state.since = now;
        request = request.with_resolve(resolve).with_expect(expect);
        let run = self.sync_launcher.launch(request.clone());
        self.wifi_activity_started();
        self.shelf_mut().release_hold();
        self.play_held = None;
        self.shelf_sync = ShelfSync::Running {
            run,
            request,
            started: now,
            stage: None,
            direction: None,
            conflict: Some(state),
            progress: None,
            progress_label: None,
        };
    }

    /// B on a conflict page: drop the remaining units, keeping the ones that
    /// were already synced (project book §7.9).
    fn abandon_conflict(&mut self, state: ConflictState) {
        let lang = self.language;
        let remaining: Vec<&str> = state
            .units
            .iter()
            .filter(|unit| !state.is_locked(unit.kind))
            .map(|unit| unit_label(lang, unit.kind))
            .collect();
        if remaining.is_empty() {
            self.shelf_sync = ShelfSync::Idle;
        } else {
            let items = remaining.join("、");
            self.show_sync_failure(
                slot_i18n::t_args(lang, "device.app.sync.item_failed", &[("item", items.as_str())]),
            );
        }
    }

    /// Fold one finished conflict CLI run back into the pages.
    fn finish_conflict_stage(&mut self, mut state: ConflictState, outcome: SyncOutcome, now: Millis) {
        let lang = self.language;
        let pending = state.pending.take();
        match outcome.result {
            SyncResult::Ok | SyncResult::Noop => {
                let mut finished = true;
                if let Some(ConflictPending::Unit(kind)) = pending {
                    state.lock(kind);
                    finished = state.all_locked();
                    if !finished {
                        if let Some(page) = state.next_focus_page() {
                            state.page = page;
                            state.notice = None;
                            state.since = now;
                        } else {
                            finished = true;
                        }
                    }
                }
                if finished {
                    self.show_sync_result(success_text(&outcome, lang), now);
                } else {
                    state.error = None;
                    self.shelf_sync = ShelfSync::Conflict { state };
                }
            }
            SyncResult::Partial => {
                state.retry = state
                    .units
                    .iter()
                    .map(|unit| unit.kind)
                    .filter(|kind| {
                        !matches!(
                            outcome.unit_result(*kind),
                            Some(SyncResult::Ok | SyncResult::Noop)
                        )
                    })
                    .collect();
                state.error = Some(partial_text(&outcome, lang));
                self.shelf_sync = ShelfSync::Conflict { state };
            }
            SyncResult::Conflict => {
                if let Some(fresh) = ConflictState::from_outcome(&outcome, now) {
                    self.shelf_sync = ShelfSync::Conflict { state: fresh };
                } else {
                    state.error = Some(outcome.conflict_line().to_string());
                    self.shelf_sync = ShelfSync::Conflict { state };
                }
            }
            SyncResult::Choice => {
                state.error = Some(slot_i18n::t(lang, "device.app.sync.unexpected_choice").to_string());
                self.shelf_sync = ShelfSync::Conflict { state };
            }
            SyncResult::Error => {
                if outcome.changed.is_some() || outcome.error.as_deref() == Some("changed-since") {
                    state.apply_changed_since(&outcome, now, lang);
                } else {
                    state.error = Some(failure_text(&outcome, lang));
                    if let Some(ConflictPending::Both(units)) = pending {
                        state.retry = units;
                    }
                }
                self.shelf_sync = ShelfSync::Conflict { state };
            }
        }
    }

    /// The UI data for the conflict pages; the frontend renders the opaque
    /// faces from it and caches by equality.
    pub fn conflict_ui(&self) -> Option<ConflictUi> {
        match &self.shelf_sync {
            ShelfSync::Conflict { state } => Some(state.to_ui(false, self.language)),
            _ => None,
        }
    }

    /// Launch `linkSlot sync`, optionally resolving a conflict direction.
    ///
    /// The network chip on the cartridge chooses the sync method. The old
    /// multi-card chooser is deliberately bypassed for the long-press gesture.
    fn begin_sync(&mut self, resolve: Option<Resolve>) {
        let lang = self.language;
        if !matches!(
            self.shelf_sync,
            ShelfSync::Holding { .. } | ShelfSync::Conflict { .. }
        ) {
            return;
        }
        let now = self.now();
        let Some((root, stem, platform, emulator)) = self.sync_target() else {
            self.refuse();
            self.show_sync_failure(slot_i18n::t(lang, "device.app.sync.no_card"));
            return;
        };
        if let Some(reason) = self.sync_refusal() {
            self.refuse();
            self.show_sync_failure(reason);
            return;
        }
        // A conflict resolution always means the cloud; normal long-presses
        // use whatever the cartridge's network chip currently shows.
        let request = if resolve.is_some() {
            let request = SyncRequest::new(platform.dir_name(), emulator.as_str(), stem, root);
            self.cloud_only(request, resolve)
        } else {
            match self.selected_sync_pick() {
                Some(SyncPick::Mod {
                    mod_id,
                    action_id,
                    ui,
                }) => SyncRequest::manual_for(
                    platform.dir_name(),
                    emulator.as_str(),
                    stem,
                    root,
                    mod_id,
                    action_id,
                )
                .with_ui(ui),
                _ => {
                    let request =
                        SyncRequest::new(platform.dir_name(), emulator.as_str(), stem, root);
                    self.cloud_only(request, None)
                }
            }
        };
        self.wifi_activity_started();
        self.shelf_mut().release_hold();
        self.play_held = None;
        self.shelf_sync = ShelfSync::Opening { since: now, request };
    }

    /// `[sync] mode` restricts a long-press Y cloud sync to one unit; the CLI's
    /// `--only` flag overrides a config the CLI itself may not know yet.
    fn cloud_only(&self, mut request: SyncRequest, resolve: Option<Resolve>) -> SyncRequest {
        let only = match self.sync_mode {
            linkcfg::SyncMode::All => None,
            linkcfg::SyncMode::State => Some(UnitKind::State),
            linkcfg::SyncMode::Sav => Some(UnitKind::Sav),
        };
        if let Some(kind) = only {
            request = request.with_only(kind);
        }
        if let Some(resolve) = resolve {
            request = request.resolved(resolve);
        }
        request
    }

    /// True when the long press has no alternative but the cloud: one card on
    /// the picker means the built-in sync is the only destination.
    fn cloud_is_the_only_sync(&self, root: &Path) -> bool {
        let Ok(entries) = slot_mods::list(root) else {
            return true;
        };
        for entry in entries {
            if !entry.enabled || entry.error.is_some() {
                continue;
            }
            let Ok(detail) = slot_mods::read_mod(root, &entry.id) else {
                continue;
            };
            if detail.actions.iter().any(|action| {
                action.enabled
                    && action.error.is_none()
                    && action.timing == Some(slot_mods::Timing::Manual)
            }) {
                return false;
            }
        }
        true
    }

        pub fn auto_cloud_card(&self) -> Option<(TexId, u32, u32)> {
        self.auto_cloud_card
    }

    pub fn set_auto_cloud_card(&mut self, face: (TexId, u32, u32)) {
        if self.auto_cloud_card.is_none() {
            self.auto_cloud_card = Some(face);
        }
    }

        /// The role/mode artwork for the cartridge-transfer menu. The generic
    /// utility panel is text-only, so the frontend overlays this small
    /// thumbnail at the top-right; moving Host/Join changes the picture.
    pub fn transfer_mode_art(&self) -> Option<(TexId, u32, u32)> {
        if self.transfer.is_some() {
            return None;
        }
        let (host, transport) = match self.utility {
            Some((5, index)) if index < 2 => (index == 0, self.link_network),
            _ => return None,
        };
        let sprites = self.link_sprites.as_ref()?;
        let sprite = match (transport, host) {
            (LinkTransport::Hotspot, true) => sprites.hotspot_host,
            (LinkTransport::Hotspot, false) => sprites.hotspot_join,
            (LinkTransport::Wifi, true) => sprites.wifi_host,
            (LinkTransport::Wifi, false) => sprites.wifi_join,
        };
        Some((sprite.tex, sprite.w, sprite.h))
    }

    pub fn transfer_menu_open(&self) -> bool {
        self.transfer.is_none() && matches!(self.utility, Some((5, index)) if index < 3)
    }

    /// The side word shown next to the mode name while matching and in the
    /// room.  "主机 / 副机" is the same wording the link screens use.
    fn transfer_role_label(&self, host: bool) -> &'static str {
        let key = if host {
            "device.app.transfer.role_host"
        } else {
            "device.app.transfer.role_join"
        };
        slot_i18n::t(self.language, key)
    }

    /// The top-centre header for a matched transfer room.  The matching and
    /// progress screens own the whole panel and say the role themselves, so
    /// this is only for the shelf the user is left on between cartridges.
    pub fn transfer_header(&self) -> Option<TransferHeader> {
        let transfer = self.transfer.as_ref()?;
        // A failed match has no room left to label; the failure notice owns
        // that moment and the player leaves the mode from there.
        if transfer.stage == TransferStage::Failed {
            return None;
        }
        if !self.navigation_visible() || self.utility.is_some() || self.transfer_view().is_some() {
            return None;
        }
        Some(TransferHeader {
            host: transfer.host,
            game: self.rom_title().map(str::to_string),
            language: self.language,
            content: transfer.mode,
        })
    }

    /// True while a transient HUD toast owns the top strip ("connected",
    /// "they already own this cart", …).  The transfer header yields to it so
    /// those messages are never painted over.
    pub fn hud_toast_visible(&self) -> bool {
        self.hud.toast_visible(self.now())
    }

    /// The toast currently on screen and its fade alpha.  The frontend draws it
    /// in the top notification layer, over the shelf/room headings.
    pub fn hud_toast_view(&self) -> Option<(Toast, f32)> {
        self.hud.toast_view(self.now())
    }

    /// The uploaded face for a toast, if the boot face pass supplied it.
    pub fn hud_toast_face(&self, toast: Toast) -> Option<TexId> {
        self.hud.toast_face(toast)
    }

    /// Layout of the top notification stack.  Every notification/HUD row shares
    /// the same top area; the priority order is alarm, notice/achievement,
    /// toast, then the volume/brightness/rewind bar.
    fn top_stack(&self) -> TopStack {
        let now = self.now();
        let mut y = slot_ui::TOAST_TOP;
        let mut stack = TopStack::default();
        if self.hud.alarmed() {
            stack.alarm = Some(y);
            y += slot_ui::notice::NOTICE_H + TOP_STACK_GAP;
        }
        if self.notice_view().is_some() {
            stack.notice = Some(y);
            y += slot_ui::notice::NOTICE_H + TOP_STACK_GAP;
        }
        if self.hud.toast_view(now).is_some() || self.sync_small_active() {
            stack.toast = Some(y);
            y += slot_ui::toast_box(Toast::StateSaved).1 as f32 + TOP_STACK_GAP;
        }
        if self.hud.bar_alpha(now).is_some() {
            stack.bar = Some(y);
        }
        stack
    }

    /// Top edge of the notice/achievement card, when one is on screen.
    pub fn notice_top(&self) -> Option<f32> {
        self.top_stack().notice
    }

    /// Top edge of the transient toast, when one is on screen.
    pub fn toast_top(&self) -> Option<f32> {
        self.top_stack().toast
    }

    /// True while any row of the top notification stack is on screen.  The
    /// shelf/folder/room headings step aside so their edges cannot peek out
    /// around the stack.
    pub fn top_notification_up(&self) -> bool {
        let stack = self.top_stack();
        stack.alarm.is_some()
            || stack.notice.is_some()
            || stack.toast.is_some()
            || stack.bar.is_some()
    }

    /// Blit the app-owned rows (alarm, control bar) of the top stack.  The
    /// frontend calls this right after the notice/toast so all four rows share
    /// one layer above the headings and menus.
    pub fn draw_top_hud(&self, out: &mut Vec<Draw>) {
        let stack = self.top_stack();
        let now = self.now();
        if let Some(y) = stack.alarm {
            self.hud.draw_alarm_at(y, out);
        }
        if let Some(y) = stack.bar {
            if let Some(alpha) = self.hud.bar_alpha(now) {
                self.hud.draw_bar_at(alpha, y, out);
            }
        }
    }

    /// The room header's vertical offset: negative while it drops in from
    /// above or lifts back out, zero at rest.  The frontend adds it to the
    /// header's normal y ([`TRANSFER_HEADER_Y`]).
    pub fn transfer_header_offset(&self) -> f32 {
        if let Some(at) = self.transfer_leaving_at {
            let t = (self.now().saturating_sub(at) as f32 / HEADER_SLIDE_MS as f32)
                .clamp(0.0, 1.0);
            return -ease(t) * HEADER_SLIDE_PX;
        }
        let Some(at) = self.transfer_header_at else {
            return 0.0;
        };
        let t = (self.now().saturating_sub(at) as f32 / HEADER_SLIDE_MS as f32)
            .clamp(0.0, 1.0);
        -(1.0 - ease(t)) * HEADER_SLIDE_PX
    }

    /// How much of the room's shelf drop has landed.  The shelf follows the
    /// header's own slide: zero while the card is still off-screen (or a toast
    /// covers it), one at rest, and back to zero as the card lifts out.
    fn transfer_header_reveal(&self) -> f32 {
        let Some(at) = self.transfer_header_at else {
            return 0.0;
        };
        let now = self.now();
        let span = HEADER_SLIDE_MS as f32;
        let enter = ease(((now.saturating_sub(at)) as f32 / span).clamp(0.0, 1.0));
        let leave = self.transfer_leaving_at.map_or(0.0, |left| {
            ease(((now.saturating_sub(left)) as f32 / span).clamp(0.0, 1.0))
        });
        enter * (1.0 - leave)
    }

    /// The screen height the room card needs above a full-size cartridge.
    fn transfer_header_clear(&self) -> f32 {
        TRANSFER_HEADER_Y + slot_ui::navigation::TRANSFER_HEADER_H + TRANSFER_HEADER_GAP
    }

    /// How far the room's shelf row sits below its normal resting pose.  Tall
    /// cassettes (GB, FC, SFC, MD) are centred high enough to meet the room card
    /// and its game chip; dropping the whole row keeps every platform clear and
    /// keeps the row's own alignment.  A mixed rack (recents / favourites) uses
    /// the tallest cassette's drop so scrolling never moves the row.
    fn transfer_shelf_lift(&self) -> f32 {
        if !matches!(self.phase, Phase::Shelf) || self.transfer.is_none() {
            return 0.0;
        }
        let clear = self.transfer_header_clear();
        let drop = match self.shelves[self.shelf_at].0.platform() {
            Some(platform) => slot_ui::drop_to_clear(platform, clear),
            None => Platform::ALL
                .iter()
                .map(|platform| slot_ui::drop_to_clear(*platform, clear))
                .fold(0.0_f32, f32::max),
        };
        drop * self.transfer_header_reveal()
    }

    /// The lift for a cartridge that is not on the shelf row (the receiving
    /// side's blank preview): it follows the offer's own platform.
    fn transfer_preview_lift(&self, platform: Platform) -> f32 {
        if !matches!(self.phase, Phase::Shelf) || self.transfer.is_none() {
            return 0.0;
        }
        slot_ui::drop_to_clear(platform, self.transfer_header_clear())
            * self.transfer_header_reveal()
    }

    /// Arm the room header's drop-in once it is actually drawable (after any
    /// "connected" toast), and finish an exit slide when its beat is over.
    fn poll_transfer_header_anim(&mut self) {
        let now = self.now();
        if self.transfer.is_none() {
            // The room is gone; the next one starts its own drop-in.
            self.transfer_header_at = None;
        } else if self.transfer_header().is_some() && !self.top_notification_up() {
            // A panel, the progress screen or a top notification row may cover
            // the header for a while; keep the original stamp so it does not
            // re-slide after every cartridge.
            self.transfer_header_at.get_or_insert(now);
        }
        if let Some(at) = self.transfer_leaving_at {
            if now.saturating_sub(at) >= HEADER_SLIDE_MS {
                self.finish_cart_transfer_close();
            }
        }
    }

    pub fn transfer_network_label(&self, lang: slot_i18n::Language) -> &'static str {
        match self.link_network {
            LinkTransport::Hotspot => slot_i18n::t(lang, "device.app.transfer.mode_hotspot"),
            LinkTransport::Wifi => slot_i18n::t(lang, "device.app.transfer.mode_wifi"),
        }
    }

    pub fn transfer_view(&self) -> Option<TransferView> {
        let lang = self.language;
        let transfer = self.transfer.as_ref()?;
        let flow = match transfer.stage {
            TransferStage::OfferSent => TransferFlow::Waiting,
            TransferStage::Sending => TransferFlow::Sending,
            TransferStage::Receiving => TransferFlow::Receiving,
            TransferStage::Done => TransferFlow::Done,
            _ => return None,
        };
        let reverse = matches!(transfer.stage, TransferStage::Receiving)
            || (matches!(transfer.stage, TransferStage::Done) && transfer.received);
        let percent = if transfer.stage == TransferStage::Done {
            100
        } else {
            (transfer.progress.clamp(0.0, 1.0) * 100.0).round() as u32
        };
        let (bytes_done, bytes_total) = transfer.view_bytes();
        let preview = self.transfer_preview_cart();
        let source = self
            .transfer_insert_stem
            .as_deref()
            .and_then(|stem| self.shelf().find(stem))
            .map(|(cart, _)| cart.clone());
        let (game, platform) = preview
            .map(|cart| (cart.stem, cart.platform))
            .or_else(|| source.map(|cart| (cart.stem, cart.platform)))
            .unwrap_or_else(|| (String::new(), self.platform));
        let partial = transfer.parts_only;
        let content = if partial {
            slot_i18n::t(lang, "device.app.transfer.docket.content_partial").to_string()
        } else {
            match transfer.mode {
                TransferMode::CartOnly => {
                    slot_i18n::t(lang, "device.app.transfer.content_cart").to_string()
                }
                TransferMode::SaveOnly => {
                    slot_i18n::t(lang, "device.app.transfer.content_save").to_string()
                }
                TransferMode::All => {
                    slot_i18n::t(lang, "device.app.transfer.content_all").to_string()
                }
            }
        };
        let status = match flow {
            TransferFlow::Waiting => {
                slot_i18n::t(lang, "device.app.transfer.docket.waiting").to_string()
            }
            TransferFlow::Sending if partial => {
                slot_i18n::t(lang, "device.app.transfer.docket.partial_send").to_string()
            }
            TransferFlow::Sending => {
                slot_i18n::t(lang, "device.app.transfer.docket.sending").to_string()
            }
            TransferFlow::Receiving if partial => {
                slot_i18n::t(lang, "device.app.transfer.docket.partial_recv").to_string()
            }
            TransferFlow::Receiving => {
                slot_i18n::t(lang, "device.app.transfer.docket.receiving").to_string()
            }
            TransferFlow::Done => {
                slot_i18n::t(lang, "device.app.transfer.docket.done").to_string()
            }
        };
        let partial_note = if partial {
            if reverse {
                slot_i18n::t(lang, "device.app.transfer.docket.partial_note").to_string()
            } else {
                slot_i18n::t(lang, "device.app.transfer.docket.partial_note_peer").to_string()
            }
        } else {
            String::new()
        };
        let network = self.transfer_network_label(lang);
        let footer_hint = match flow {
            TransferFlow::Waiting => format!(
                "{network} · {}",
                slot_i18n::t(lang, "device.app.transfer.docket.hint_wait")
            ),
            TransferFlow::Done => {
                slot_i18n::t(lang, "device.app.transfer.docket.hint_done").to_string()
            }
            _ => format!(
                "{network} · {}",
                slot_i18n::t(lang, "device.app.transfer.docket.hint_transfer")
            ),
        };
        let assets = transfer
            .view_assets()
            .into_iter()
            .map(|asset| TransferAssetView {
                label: Self::transfer_asset_label(lang, asset.kind).to_string(),
                group: if asset.kind <= 3 {
                    TransferAssetGroup::Cart
                } else {
                    TransferAssetGroup::Save
                },
                size: asset.size,
                progress: asset.progress,
            })
            .collect();
        let platform_line = format!(
            "{} · {}",
            platform.dir_name().to_ascii_uppercase(),
            transfer_size_text(bytes_total)
        );
        let role_local = format!(
            "{} · {}",
            slot_i18n::t(lang, "device.app.transfer.docket.role_local"),
            self.transfer_role_label(transfer.host)
        );
        let role_peer = format!(
            "{} · {}",
            slot_i18n::t(lang, "device.app.transfer.docket.role_peer"),
            self.transfer_role_label(!transfer.host)
        );
        Some(TransferView {
            percent,
            flow,
            reverse,
            host: transfer.host,
            partial,
            game,
            platform,
            bytes_done,
            bytes_total,
            assets,
            title: slot_i18n::t(lang, "device.app.transfer.docket.title").to_string(),
            status,
            content,
            platform_line,
            role_local,
            role_peer,
            group_cart: slot_i18n::t(lang, "device.app.transfer.docket.group_cart").to_string(),
            group_save: slot_i18n::t(lang, "device.app.transfer.docket.group_save").to_string(),
            not_included: slot_i18n::t(lang, "device.app.transfer.docket.not_included").to_string(),
            partial_note,
            waiting_line: slot_i18n::t(lang, "device.app.transfer.docket.waiting_hint").to_string(),
            waiting_after: slot_i18n::t(lang, "device.app.transfer.docket.waiting_after").to_string(),
            footer_hint,
        })
    }

    fn transfer_asset_label(lang: Language, kind: u8) -> &'static str {
        match kind {
            0 => slot_i18n::t(lang, "device.app.transfer.asset.rom"),
            1 => slot_i18n::t(lang, "device.app.transfer.asset.cover"),
            2 => slot_i18n::t(lang, "device.app.transfer.asset.intro"),
            3 => slot_i18n::t(lang, "device.app.transfer.asset.video"),
            4 => slot_i18n::t(lang, "device.app.transfer.asset.sav"),
            5 => slot_i18n::t(lang, "device.app.transfer.asset.state"),
            6 => slot_i18n::t(lang, "device.app.transfer.asset.thumb"),
            _ => slot_i18n::t(lang, "device.app.transfer.asset.other"),
        }
    }

    pub fn set_transfer_faces(&mut self, faces: TransferFaces) {
        self.transfer_faces = Some(faces);
    }

    pub fn set_transfer_art(&mut self, art: TransferArt) {
        self.transfer_art = Some(art);
    }

    pub fn game_intro(&self) -> Option<&GameIntro> {
        self.game_intro.as_ref()
    }

    /// The frontend rasterised the back label (paper, title, summary).
    pub fn set_game_intro_back(&mut self, back: (TexId, u32, u32)) {
        if let Some(intro) = self.game_intro.as_mut() {
            intro.back = Some(back);
        }
    }

    /// B was released: either play the preview backwards, or, once the manual
    /// is at least half out, commit and let the opening finish on its own.
    fn cancel_game_intro(&mut self) {
        let now = self.now();
        if let Some(intro) = self.game_intro.as_mut() {
            if intro.cancel.is_none() && intro.closing.is_none() && !intro.armed {
                if now.saturating_sub(intro.started) >= INTRO_COMMIT_MS {
                    intro.armed = true;
                } else {
                    intro.cancel = Some(now);
                }
            }
        }
    }

    /// Start the reverse animation instead of dropping the card at once.
    fn close_game_intro(&mut self) {
        self.cart_delete_confirm = false;
        let now = self.now();
        if let Some(intro) = self.game_intro.as_mut() {
            if intro.closing.is_none() {
                intro.closing = Some(now);
            }
        }
    }

    pub fn set_game_intro_faces(&mut self, faces: GameIntroFaces) {
        if let Some(intro) = self.game_intro.as_mut() {
            intro.faces = Some(faces);
        }
    }

    /// The frontend wrapped the full description; let the D-pad clamp to it.
    pub fn set_game_intro_scroll(&mut self, max_scroll: usize) {
        if let Some(intro) = self.game_intro.as_mut() {
            intro.max_scroll = max_scroll;
            intro.scroll = intro.scroll.min(max_scroll);
        }
    }

    /// Replace the body texture after the player scrolled one line.
    pub fn set_game_intro_body(&mut self, body: (TexId, u32, u32), scroll: usize) {
        if let Some(faces) = self.game_intro.as_mut().and_then(|intro| intro.faces.as_mut()) {
            faces.body = body;
            faces.body_scroll = scroll;
        }
    }

    pub fn set_game_intro_video(&mut self, video: IntroVideoFaces) {
        let now = self.now();
        if let Some(intro) = self.game_intro.as_mut() {
            if let Some(faces) = intro.faces.as_mut() {
                faces.video = Some(video);
                intro.started = now;
            }
        }
    }

    fn intro_delete_input(&mut self, action: Action) {
        let index = self
            .utility
            .map(|(_, index)| index)
            .unwrap_or(DELETE_CONFIRM_CANCEL)
            .min(1);
        match action {
            Action::GbaDown(Btn::Up) | Action::GbaDown(Btn::Down) => {
                self.utility = Some((10, 1 - index));
            }
            Action::GbaDown(Btn::A) if index == 0 => {
                // The row page is the first confirmation; the modal below is
                // the second, so a single A on Delete cannot remove the card.
                self.utility = None;
                self.cart_delete_confirm = true;
            }
            Action::GbaDown(Btn::A) | Action::GbaDown(Btn::B) | Action::QuickMenu => {
                self.utility = None;
            }
            _ => {}
        }
    }

    fn cart_delete_confirm_input(&mut self, action: Action) {
        match action {
            Action::GbaDown(Btn::A) | Action::Insert => {
                self.cart_delete_confirm = false;
                self.delete_current_cart();
            }
            Action::GbaDown(Btn::B) | Action::QuickMenu => {
                self.cart_delete_confirm = false;
            }
            _ => {}
        }
    }

    fn delete_current_cart(&mut self) {
        self.cart_delete_confirm = false;
        let Some(root) = self.root.clone() else {
            return;
        };
        let Some(cart) = self.shelf().carts.get(self.shelf().index).cloned() else {
            return;
        };
        if self.card_read_only
            || self
                .power
                .as_ref()
                .is_some_and(|power| power.card_read_only())
        {
            self.hud.toast(Toast::CartDeleteFailed, self.now());
            return;
        }
        let _ = slot_store::cart_meta::remove(&root, &cart);
        let assets = [
            cart.label.clone(),
            slot_store::cart_meta::intro_path(&root, &cart),
            slot_store::cart_meta::video_path(&root, &cart),
        ];
        let mut failed = false;
        for path in assets.into_iter().flatten() {
            if let Err(error) = std::fs::remove_file(path) {
                if error.kind() != std::io::ErrorKind::NotFound {
                    failed = true;
                }
            }
        }
        if let Err(error) = std::fs::remove_file(&cart.rom) {
            if error.kind() != std::io::ErrorKind::NotFound {
                failed = true;
            }
        }
        if failed {
            self.hud.toast(Toast::CartDeleteFailed, self.now());
            return;
        }
        self.game_intro = None;
        self.utility = None;
        self.reload_shelves();
        self.hud.toast(Toast::CartDeleted, self.now());
    }

    fn open_game_intro(&mut self) {
        self.cart_delete_confirm = false;
        let lang = self.language;
        if !matches!(self.phase, Phase::Shelf) {
            return;
        }
        let Some(cart) = self.shelf().carts.get(self.shelf().index).cloned() else {
            return;
        };
        let now = self.now();
        let shell = slot_ui::shell_for(&cart).colour;
        let title = slot_ui::label_text(&cart);
        let cover = cart.label.clone();
        let mut description = slot_i18n::t(lang, "device.app.guide.no_intro").to_string();
        self.achievement_init();
        let (achievements, ach_done, ach_total) = self.game_achievement_summary(&cart, lang);
        let mut stats = slot_i18n::t(lang, "device.app.intro.stats_never").to_string();
        let mut demo = None;
        if let Some(root) = self.root.clone() {
            if let Some(text_path) = slot_store::cart_meta::intro_path(&root, &cart) {
                if let Ok(text) = std::fs::read_to_string(text_path) {
                    let text = text.trim();
                    if !text.is_empty() {
                        description = text.chars().take(4000).collect();
                    }
                }
            }
            demo = slot_store::cart_meta::video_path(&root, &cart);
            let states = root.join("States").join(cart.platform.dir_name());
            let (plays, last_played_at) = crate::playtime::game_stats(&states, &cart.stem);
            if plays > 0 || last_played_at > 0 {
                let plays_text = plays.to_string();
                stats = match crate::playtime::format_datetime(
                    last_played_at,
                    i32::from(self.state.utc_offset_min),
                ) {
                    Some(when) => slot_i18n::t_args(
                        lang,
                        "device.app.intro.stats",
                        &[("plays", plays_text.as_str()), ("when", when.as_str())],
                    ),
                    None => slot_i18n::t_args(
                        lang,
                        "device.app.intro.stats_no_time",
                        &[("plays", plays_text.as_str())],
                    ),
                };
            }
        }
        self.game_intro = Some(GameIntro {
            platform: cart.platform,
            shell,
            title,
            description,
            stats,
            achievements,
            ach_done,
            ach_total,
            cover,
            demo,
            started: now,
            closing: None,
            armed: false,
            cancel: None,
            back: None,
            faces: None,
            scroll: 0,
            max_scroll: 0,
        });
    }

            fn launch_sync_request(&mut self, request: SyncRequest, now: Millis) {
        self.sync_pop_at = None;
        if self.sync_open_at.is_none() {
            self.sync_open_at = Some(now);
        }
        self.sync_close_at = None;
        let run = self.sync_launcher.launch(request.clone());
        self.shelf_mut().release_hold();
        self.play_held = None;
        self.shelf_sync = ShelfSync::Running {
            run,
            request,
            started: now,
            stage: None,
            direction: None,
            conflict: None,
            progress: None,
            progress_label: None,
        };
    }

    fn start_sync_card_insert(
        &mut self,
        card: (TexId, u32, u32),
        from: Option<SyncRect>,
        now: Millis,
    ) {
        self.sync_card = Some(card);
        self.sync_swap_card = None;
        self.sync_insert = Some(SyncInsert {
            tex: card.0,
            w: card.1,
            h: card.2,
            shadow: None,
            from,
            started: now,
            sounded: false,
        });
        self.shelf_sync = ShelfSync::Idle;
        self.shelf_mut().release_hold();
        self.play_held = None;
    }

    /// Where the highlighted cart's sync unit lives.
    fn sync_target(&self) -> Option<(PathBuf, String, Platform, Core)> {
        let cart = self.shelf().carts.get(self.shelf().index)?;
        let root = self.root.clone()?;
        let core = slot_store::core_for_platform(&root, &cart.stem, cart.platform);
        Some((root, cart.stem.clone(), cart.platform, core))
    }

    fn sync_refusal(&self) -> Option<&'static str> {
        let lang = self.language;
        if self.link_active() {
            return Some(slot_i18n::t(lang, "device.app.link.no_sync"));
        }
        if self.card_read_only || self.power.as_ref().is_some_and(|p| p.card_read_only()) {
            return Some(slot_i18n::t(lang, "device.app.error.read_only"));
        }
        if self.selected_stem().is_none() {
            return Some(slot_i18n::t(lang, "device.app.error.no_cart"));
        }
        None
    }

    fn show_sync_result(&mut self, text: impl Into<String>, now: Millis) {
        self.show_sync_result_with(text, now);
    }

    fn show_sync_result_with(&mut self, text: impl Into<String>, now: Millis) {
        self.sync_card = None;
        self.sync_open_at = None;
        self.sync_close_at = None;
        self.shelf_sync = ShelfSync::Result {
            text: text.into(),
            until: now + SYNC_RESULT_MS,
        };
    }

    /// A failed sync is an error: it takes the large 480x82 Info/error card,
    /// not the small 378x40 result line. The shelf is left clean.
    fn show_sync_failure(&mut self, reason: impl Into<String>) {
        self.sync_card = None;
        self.sync_open_at = None;
        self.sync_close_at = None;
        let lang = self.language;
        self.say_notice(slot_i18n::t(lang, "device.app.sync.failed"), reason);
        self.shelf_sync = ShelfSync::Idle;
        self.wifi_activity_finished();
    }

    /// B: stop the CLI and leave a short slot_i18n::t(lang, "device.app.common.cancelled") banner (§6.5).
    fn cancel_with_banner(&mut self) {
        let lang = self.language;
        let previous = std::mem::replace(&mut self.shelf_sync, ShelfSync::Idle);
        match previous {
            ShelfSync::Running { mut run, .. } => {
                run.cancel();
                let now = self.now();
                if self.sync_card.is_some() {
                    // The cartridge is already in the slot: eject it through
                    // the normal path instead of leaving the shelf card hidden.
                    self.shelf_sync = ShelfSync::Ejecting {
                        since: now,
                        text: slot_i18n::t(lang, "device.app.common.cancelled").to_string(),
                    };
                } else {
                    self.shelf_sync = ShelfSync::Result {
                        text: slot_i18n::t(lang, "device.app.common.cancelled").to_string(),
                        until: now + SYNC_CANCEL_MS,
                    };
                }
            }
            ShelfSync::Choice { .. } => {
                let now = self.now();
                self.shelf_sync = ShelfSync::Result {
                    text: slot_i18n::t(lang, "device.app.common.cancelled").to_string(),
                    until: now + SYNC_CANCEL_MS,
                };
            }
            _ => {}
        }
        self.wifi_activity_finished();
    }

    /// Kill any running sync: lid close, power menu, shutdown, restart, link.
    /// The CLI's "meta last + backups" design keeps the card intact (§5.4).
    pub fn cancel_shelf_sync(&mut self) {
        let previous = std::mem::replace(&mut self.shelf_sync, ShelfSync::Idle);
        match previous {
            ShelfSync::Running { mut run, .. } => run.cancel(),
            ShelfSync::Choice { .. } => {}
            _ => {}
        }
        self.sync_insert = None;
        self.sync_card = None;
        self.sync_pending = None;
        self.cancel_boot_mods();
        self.wifi_activity_finished();
    }

    fn cancel_boot_mods(&mut self) {
        if let Some(mut job) = self.boot_job.take() {
            job.run.cancel();
            eprintln!(
                "slot: boot mods: cancelled {}/{}",
                job.action.mod_id, job.action.action_id
            );
        }
        if let Some(schedule) = self.boot_mods.as_mut() {
            schedule.abandon_in_flight();
        }
    }

    /// The background scheduler must not touch the card while a game, sync or
    /// link session owns it.  It also waits for the first usable UI state after
    /// the boot/clock screen.
    fn boot_mods_ready(&self) -> bool {
        let Some(root) = &self.root else {
            return false;
        };
        if !root.join("System/linkSlot/shell/linkslot.sh").is_file() {
            return false;
        }
        if self.powering_off
            || self.restarting
            || self.repairing
            || self.shutting_down()
            || self.power_menu.is_some()
        {
            return false;
        }
        if self.shelf_sync_active() || self.link_active() {
            return false;
        }
        if self.card_read_only
            || self
                .power
                .as_ref()
                .is_some_and(|power| power.card_read_only())
        {
            return false;
        }
        !matches!(
            self.phase,
            Phase::Playing { .. }
                | Phase::Inserting { .. }
                | Phase::Ejecting { .. }
                | Phase::Polaroids { .. }
                | Phase::SetClock { .. }
                | Phase::Doze { .. }
        )
    }

    /// Poll one `after_boot` child at a time and launch the next due action.
    /// This never paints the sync overlay and never blocks the frame.
    fn poll_boot_mods(&mut self) {
        let lang = self.language;
        let now = self.now();
        if let Some(mut job) = self.boot_job.take() {
            let mut finished = None;
            loop {
                match job.run.poll() {
                    None => break,
                    Some(SyncUpdate::Stage(_)) | Some(SyncUpdate::Direction(_)) | Some(SyncUpdate::Progress(_)) | Some(SyncUpdate::ProgressLabel(_)) => {}
                    Some(SyncUpdate::Finished(outcome)) => {
                        finished = Some(outcome);
                        break;
                    }
                }
            }
            if finished.is_none() {
                if job.run.exited() {
                    finished = Some(SyncOutcome::error(slot_i18n::t(lang, "device.app.mods.boot_exited")));
                } else if now.saturating_sub(job.started) >= SYNC_TIMEOUT_MS {
                    job.run.cancel();
                    finished = Some(SyncOutcome::error(slot_i18n::t(lang, "device.app.mods.boot_timeout")));
                }
            }
            if let Some(outcome) = finished {
                let ok = matches!(outcome.result, SyncResult::Ok | SyncResult::Noop);
                eprintln!(
                    "slot: boot mods: {}/{} {}: {}",
                    job.action.mod_id,
                    job.action.action_id,
                    if ok { "ok" } else { "failed" },
                    outcome.detail.as_deref().unwrap_or("")
                );
                if let Some(schedule) = self.boot_mods.as_mut() {
                    schedule.finish(&job.action, ok, now);
                }
            } else {
                self.boot_job = Some(job);
                return;
            }
        }

        if !self.boot_mods_ready() {
            return;
        }
        let Some(action) = self
            .boot_mods
            .as_ref()
            .and_then(|schedule| schedule.next_due(now))
        else {
            return;
        };
        let Some(root) = self.root.clone() else {
            return;
        };
        if let Some(schedule) = self.boot_mods.as_mut() {
            schedule.start(&action);
        }
        eprintln!(
            "slot: boot mods: launching {}/{} (+{} min)",
            action.mod_id, action.action_id, action.delay_minutes
        );
        let request = SyncRequest::boot(root, action.mod_id.clone(), action.action_id.clone());
        let run = self.sync_launcher.launch(request);
        self.boot_job = Some(BootJob {
            run,
            action,
            started: now,
        });
    }

    /// Called every frame from `update`: advances the long-press timer, polls
    /// the child process and expires banners.  Never blocks.
    fn poll_shelf_sync(&mut self) {
        let lang = self.language;
        let now = self.now();
        match &self.shelf_sync {
            ShelfSync::Holding { since } if now.saturating_sub(*since) >= SYNC_HOLD_MS => {
                self.begin_sync(None);
                return;
            }
            ShelfSync::Opening { since, request }
                if now.saturating_sub(*since) >= (SYNC_OPENING_S * 1000.0) as Millis =>
            {
                let request = request.clone();
                self.start_sync_after_opening(request, now);
                return;
            }
            ShelfSync::Unholding { since, .. }
                if now.saturating_sub(*since) >= CLOSE_MS =>
            {
                self.shelf_sync = ShelfSync::Idle;
                return;
            }
            ShelfSync::Swapping { since, card } if now.saturating_sub(*since) >= (SYNC_SWAP_S * 1000.0) as Millis => {
                let card = *card;
                let from = self.selected_cart_rect().map(|(_, _, rect)| rect);
                self.start_sync_card_insert(card, from, now);
                return;
            }
            ShelfSync::Settling { until, text, .. } if now >= *until => {
                let text = text.clone();
                if self.sync_card.is_some() {
                    self.shelf_sync = ShelfSync::Ejecting { since: now, text };
                } else {
                    self.show_sync_result(text, now);
                }
                return;
            }
            ShelfSync::Ejecting { since, .. }
                if now.saturating_sub(*since) >= (EJECT_S * 1000.0) as Millis =>
            {
                let text = match &self.shelf_sync {
                    ShelfSync::Ejecting { text, .. } => text.clone(),
                    _ => String::new(),
                };
                self.sync_card = None;
                self.show_sync_result_with(text, now);
                return;
            }
            ShelfSync::Result { until, .. } if now >= *until => {
                self.shelf_sync = ShelfSync::Idle;
                return;
            }
            ShelfSync::Running { .. } => {}
            _ => return,
        }
        let mut finished = None;
        let mut timed_out = false;
        let mut exited = false;
        {
            let ShelfSync::Running {
                run,
                stage,
                direction,
                progress,
                progress_label,
                started,
                ..
            } = &mut self.shelf_sync
            else {
                return;
            };
            loop {
                match run.poll() {
                    None => break,
                    Some(SyncUpdate::Stage(next)) => *stage = Some(next),
                    Some(SyncUpdate::Direction(next)) => *direction = Some(next),
                    Some(SyncUpdate::Progress(next)) => *progress = Some(next),
                    Some(SyncUpdate::ProgressLabel(next)) => *progress_label = Some(next),
                    Some(SyncUpdate::Finished(outcome)) => {
                        finished = Some(outcome);
                        break;
                    }
                }
            }
            if finished.is_none() {
                if run.exited() {
                    exited = true;
                } else if now.saturating_sub(*started) >= SYNC_TIMEOUT_MS {
                    timed_out = true;
                }
            }
        }
        if timed_out {
            if let ShelfSync::Running { run, .. } = &mut self.shelf_sync {
                run.cancel();
            }
            self.show_sync_failure(slot_i18n::t(lang, "device.app.sync.timeout"));
        } else if exited {
            self.wifi_activity_finished();
            self.show_sync_failure(slot_i18n::t(lang, "device.app.sync.exited"));
        } else if let Some(outcome) = finished {
            self.finish_shelf_sync(outcome, now);
        }
    }

    fn finish_shelf_sync(&mut self, outcome: SyncOutcome, now: Millis) {
        let lang = self.language;
        self.wifi_activity_finished();
        self.invalidate_shelf_playtime();
        // Manual mods report their own single-line reason; the cloud error
        // categories (slot_i18n::t(lang, "device.app.error.config") etc.) would hide it.
        let was_mods = matches!(
            &self.shelf_sync,
            ShelfSync::Running { request, .. } if request.mode == SyncRequestMode::Mods
        );
        let mods_wrote = was_mods && outcome.result == SyncResult::Ok;
        // A per-page conflict sync resumes its pages with locks preserved.
        let previous = std::mem::replace(&mut self.shelf_sync, ShelfSync::Idle);
        let (previous_request, previous_conflict) = match previous {
            ShelfSync::Running {
                request, conflict, ..
            } => (Some(request), conflict),
            _ => (None, None),
        };
        if let Some(state) = previous_conflict {
            self.finish_conflict_stage(state, outcome, now);
            return;
        }
        // Cloud syncs and manual mods that opted into the cloud-sync animation
        // get the same settle beat.  A mod without `ui` keeps its old quiet
        // result banner.
        let settle_ui = previous_request
            .as_ref()
            .and_then(|request| request.ui.clone());
        let cloud = previous_request
            .as_ref()
            .is_some_and(|request| request.mode == SyncRequestMode::Cloud);
        let ui_mod = was_mods && settle_ui.is_some();
        if cloud || ui_mod {
            let settled = match outcome.result {
                SyncResult::Ok => Some(false),
                SyncResult::Noop => Some(true),
                _ => None,
            };
            if let Some(noop) = settled {
                let text = if cloud {
                    if noop {
                        slot_i18n::t(lang, "device.app.common.up_to_date").to_string()
                    } else {
                        match (outcome.direction, outcome.version) {
                            (Some(Direction::Download), Some(version)) => {
                                slot_i18n::t_args(
                                    lang,
                                    "device.app.sync.pulled",
                                    &[("version", version.to_string().as_str())],
                                )
                            }
                            (Some(Direction::Upload), Some(version)) => {
                                slot_i18n::t_args(
                                    lang,
                                    "device.app.sync.pushed",
                                    &[("version", version.to_string().as_str())],
                                )
                            }
                            _ => outcome.banner_text(),
                        }
                    }
                } else if noop {
                    outcome.detail.clone().unwrap_or_else(|| {
                        slot_i18n::t(lang, "device.app.common.up_to_date").to_string()
                    })
                } else {
                    outcome
                        .detail
                        .clone()
                        .unwrap_or_else(|| outcome.banner_text())
                };
                if mods_wrote {
                    self.refresh_library_after_web();
                }
                self.sync_close_at = Some(now);
                self.shelf_sync = ShelfSync::Settling {
                    until: now + SYNC_SETTLE_MS,
                    text,
                    direction: outcome.direction,
                    noop,
                    only: previous_request.as_ref().and_then(|request| request.only),
                    ui: settle_ui,
                    manual: was_mods,
                };
                return;
            }
        }
        match outcome.result {
            SyncResult::Choice => {
                let (Some(request), Some(mut choice)) = (previous_request, outcome.choice.clone())
                else {
                    self.show_sync_failure(slot_i18n::t(lang, "device.app.sync.bad_choice"));
                    return;
                };
                if request.mode != SyncRequestMode::Mods {
                    self.show_sync_failure(slot_i18n::t(lang, "device.app.sync.unexpected_choice"));
                    return;
                }
                // Name the mod in the title: with two bridges installed, a bare
                // "存档冲突" would not say whose conflict this page resolves.
                if let (Some(root), Some(mod_id)) =
                    (self.root.as_deref(), request.boot_mod.as_deref())
                {
                    if let Ok(detail) = slot_mods::read_mod(root, mod_id) {
                        let name = detail.entry.name.trim();
                        if !name.is_empty() && !choice.title.contains(name) {
                            choice.title = format!("{name} · {}", choice.title);
                        }
                    }
                }
                self.shelf_sync = ShelfSync::Choice {
                    request,
                    state: ModChoiceState::new(choice),
                };
            }
            SyncResult::Conflict => {
                if let Some(state) = ConflictState::from_outcome(&outcome, now) {
                    self.shelf_sync = ShelfSync::Conflict { state };
                } else {
                    let text = outcome.conflict_line().to_string();
                    self.show_sync_result(text, now);
                }
            }
            SyncResult::Ok => {
                let text = if was_mods {
                    outcome
                        .detail
                        .clone()
                        .unwrap_or_else(|| outcome.banner_text())
                } else {
                    match (outcome.direction, outcome.version) {
                        (Some(Direction::Download), Some(version)) => {
                            slot_i18n::t_args(
                                lang,
                                "device.app.sync.pulled",
                                &[("version", version.to_string().as_str())],
                            )
                        }
                        (Some(Direction::Upload), Some(version)) => {
                            slot_i18n::t_args(
                                lang,
                                "device.app.sync.pushed",
                                &[("version", version.to_string().as_str())],
                            )
                        }
                        _ => outcome.banner_text(),
                    }
                };
                self.show_sync_result(text, now);
            }
            SyncResult::Noop => {
                let text = if was_mods {
                    outcome
                        .detail
                        .clone()
                        .unwrap_or_else(|| slot_i18n::t(lang, "device.app.common.up_to_date").to_string())
                } else {
                    slot_i18n::t(lang, "device.app.common.up_to_date").to_string()
                };
                self.show_sync_result(text, now);
            }
            SyncResult::Partial => {
                // One unit transferred; the CLI detail already says which one
                // failed, so show it as the banner (T18 will add the retry
                // state for the failed unit).
                let text = outcome
                    .detail
                    .clone()
                    .or_else(|| outcome.error_line().map(str::to_string))
                    .unwrap_or_else(|| slot_i18n::t(lang, "device.app.sync.partial").to_string());
                self.show_sync_result(text, now);
            }
            SyncResult::Error => {
                // `net` covers both "Wi-Fi not connected" and "Wi-Fi is up
                // but the WebDAV host is unreachable".  Show the CLI's actual
                // detail so the banner does not blame Wi-Fi for a sleeping
                // NAS; fall back to the category label when there is none.
                let text = if was_mods {
                    outcome
                        .detail
                        .clone()
                        .or_else(|| outcome.error_line().map(str::to_string))
                        .unwrap_or_else(|| slot_i18n::t(lang, "device.app.sync.failed").to_string())
                } else {
                    match outcome.error.as_deref() {
                        Some("net") => {
                            let detail = outcome.detail.clone().unwrap_or_default();
                            // LinkError appends a generic hint after the actual
                            // reason. Keep the reason (e.g. the unreachable WebDAV
                            // host) and drop the "；网络未连接，请检查..." tail.
                            let reason = detail
                                .split(slot_i18n::t(lang, "device.app.sync.offline_suffix"))
                                .next()
                                .unwrap_or(detail.as_str())
                                .trim();
                            if reason.is_empty() {
                                outcome
                                    .error_line()
                                    .unwrap_or(slot_i18n::t(lang, "device.app.sync.offline"))
                                    .to_string()
                            } else {
                                reason.to_string()
                            }
                        }
                        _ => outcome.error_line().unwrap_or(slot_i18n::t(lang, "device.app.sync.failed")).to_string(),
                    }
                };
                self.show_sync_failure(text);
            }
        }
        if mods_wrote {
            // A manual mod may have written Labels/Guides; rebuild the shelf
            // and label caches now so its result is visible this session.
            self.refresh_library_after_web();
        }
    }

    /// Start the attach-and-insert beat using the real selected game cart.
    /// The selected cart's screen rectangle, matching `Shelf::draw_row`.
    fn selected_cart_rect(&self) -> Option<(usize, Platform, SyncRect)> {
        let cart = self.shelf().carts.get(self.shelf().index)?;
        let lift = self.transfer_shelf_lift();
        let (x, y, w, h) = self.shelf().selected_rect_lifted(lift)?;
        Some((self.shelf().index, cart.platform, (x, y, w, h)))
    }

    /// The visible gold star's top-left and diameter for the selected cart.
    /// The badge anchors to the printable label's top-right corner, six pixels
    /// in at the cart's displayed size, and shrinks with the shelf's spring.
    fn favorite_star_spot(
        platform: Platform,
        model: CartModel,
        (x, y, w, h): (f32, f32, f32, f32),
    ) -> Option<(f32, f32, f32)> {
        // `label_rect` is in the face art's own pixels.  The shelf draws the
        // whole face into `cart_box`, and the Famicom box is only 85% of its
        // art (`FC_DISPLAY`), so the label needs the face scale — scaling it by
        // the display box put the star past the label, on the Famicom shell.
        let (face_w, face_h) = slot_ui::front_size(platform, model);
        let (box_w, box_h) = slot_ui::cart_box(platform);
        if face_w == 0 || face_h == 0 || box_w == 0 || box_h == 0 {
            return None;
        }
        let face_x = w / face_w as f32;
        let face_y = h / face_h as f32;
        // The badge's own size stays in displayed cart pixels: 30 px at 1:1
        // (26 on the SFC's shorter label), six px in from the label's edge.
        let display = w / box_w as f32;
        let (label_x, label_y, label_w, _) = slot_ui::label_rect(platform, model);
        let label_right = x + (label_x + label_w) as f32 * face_x;
        let label_top = y + label_y as f32 * face_y;
        let visible = if platform == Platform::Sfc {
            26.0
        } else {
            30.0
        } * display;
        let inset = 6.0 * display;
        Some((label_right - inset - visible, label_top + inset, visible))
    }

    fn draw_favorite_star(&self, out: &mut Vec<Draw>) {
        let Some((index, platform, (x, y, w, h))) = self.selected_cart_rect() else {
            return;
        };
        let Some(stem) = self.selected_stem() else {
            return;
        };
        if !self.state.is_favorite(platform, stem) {
            return;
        }
        let Some(cart) = self.shelf().carts.get(index) else {
            return;
        };
        let Some((star_x, star_y, visible)) =
            Self::favorite_star_spot(platform, cart.model, (x, y, w, h))
        else {
            return;
        };
        let Some((tex, face_w, face_h)) = self.favorite_star else {
            return;
        };
        if face_w == 0 || face_h == 0 {
            return;
        }
        // The face carries transparent rim/shadow padding around the gold
        // star; draw it larger and offset so the visible star lands exactly
        // on `star_x/star_y`.
        let draw = visible / slot_ui::FAVORITE_STAR_INK_RATIO;
        let pad = (draw - visible) / 2.0;
        out.push(Draw::Tex {
            x: star_x - pad + self.shelf_shake(),
            y: star_y - pad,
            w: draw,
            h: draw,
            tex,
            alpha: 1.0,
        });
    }

    /// 书架里"停在柜子上"时画的小柜子（`slot_ui::cabinet::draw_mini_cabinet`）。
    ///
    /// 槽位尺度：宽 180、贴到书架基线；呼吸灯用一个 1.6 s 的三角波，和机种牌
    /// 的节拍一致。书架里没有主界面那几张文字纹理，所以 marquee / CRT 只画背光。
    fn draw_cabinet_placeholder(&self, accent: [u8; 3], platform: Platform, out: &mut Vec<Draw>) {
        // 比原来大一圈：书架上的柜子要能一眼认出是街机柜，而不是一块立着的箱子。
        let rect = slot_ui::cabinet::Rect::new(252.0, 132.0, 216.0, 272.0);
        let phase = (self.now() % 1600) as f32 / 1600.0;
        let glow = 1.0 - (phase * 2.0 - 1.0).abs();
        // 落在舞台上的影子：柜子下面是空的就会像悬在半空。
        out.push(Draw::Rect {
            x: rect.x - 10.0,
            y: rect.bottom() - 4.0,
            w: rect.w + 20.0,
            h: 14.0,
            colour: [0.0, 0.0, 0.0, 0.30],
        });
        out.push(Draw::Rect {
            x: rect.x + 6.0,
            y: rect.bottom() + 10.0,
            w: rect.w - 12.0,
            h: 3.0,
            colour: [0.0, 0.0, 0.0, 0.18],
        });
        let index = usize::from(platform == Platform::Neogeo);
        let skin = slot_ui::cabinet::Skin {
            accent: [
                accent[0] as f32 / 255.0,
                accent[1] as f32 / 255.0,
                accent[2] as f32 / 255.0,
                1.0,
            ],
            marquee: self.cabinet_marquee[index].map(|(tex, _, _)| tex),
            crt: None,
            glow,
            style: slot_ui::cabinet::CabinetStyle::paper(),
            kind: if platform == Platform::Neogeo {
                slot_ui::cabinet::CabinetKind::Neogeo
            } else {
                slot_ui::cabinet::CabinetKind::Arcade
            },
        };
        slot_ui::cabinet::draw_mini_cabinet(out, rect, &skin);
    }

    /// 街机 / NeoGeo 主界面：顶栏 + 左柜预览 + 右侧 JAMMA PCB 架 + 信息卡 + 底栏。
    ///
    /// 布局（720×480）：顶栏 `0..44`，左柜 `20..330 × 56..432`，右栏
    /// `348..712`（标题 `56..80`、PCB `84..286`、信息卡 `296..428`），底栏
    /// `440..480`。所有坐标都是常量，不随内容变化——滚动只换 PCB 的内容，不换槽位。
    /// 服务门：左侧竖排页面名（当前页高亮），右侧正文行 + 只读说明 + 确认框。
    ///
    /// 文字全部来自 `frontend::sync_service` 上传的纹理；这里只做排版，**不画任何
    /// 可点控件**（DIP / 核心页的"不支持"就是一行灰字）。
    fn draw_service(&self, state: &crate::service::ServiceState, out: &mut Vec<Draw>) {
        // Same console accent as the arcade screen it is opened from.
        let accent = slot_ui::switch_style::accent();
        let accent = [
            accent[0] as f32 / 255.0,
            accent[1] as f32 / 255.0,
            accent[2] as f32 / 255.0,
            1.0,
        ];
        out.push(Draw::Rect {
            x: 0.0,
            y: 0.0,
            w: OUT_W as f32,
            h: OUT_H as f32,
            colour: [0.03, 0.035, 0.045, 1.0],
        });
        out.push(Draw::Rect {
            x: 0.0,
            y: 0.0,
            w: OUT_W as f32,
            h: 2.0,
            colour: accent,
        });
        // 顶栏：页标题 + "PCB 仍在 JAMMA" 的说明（设计稿 §8.4 要求文字即可）。
        if let Some((tex, w, h)) = self.service_faces.title {
            out.push(Draw::Tex {
                x: 24.0,
                y: 16.0,
                w: w as f32,
                h: h as f32,
                tex,
                alpha: 1.0,
            });
        }
        out.push(Draw::Rect {
            x: 24.0,
            y: 44.0,
            w: 672.0,
            h: 1.0,
            colour: [0.16, 0.17, 0.20, 1.0],
        });
        // 左侧页面指示（五页，当前页 accent 底）。
        let mut y = 56.0;
        for page in crate::service::SERVICE_PAGES {
            let selected = page == state.page;
            out.push(Draw::Rect {
                x: 24.0,
                y,
                w: 8.0,
                h: 12.0,
                colour: if selected {
                    accent
                } else {
                    [0.14, 0.15, 0.18, 1.0]
                },
            });
            y += 20.0;
        }
        // 正文：每行一张纹理；有焦点页的第一行用 accent 左侧条标记。
        let mut row_y = 56.0;
        for (index, (tex, w, h)) in self.service_faces.rows.iter().enumerate() {
            let focused = state.rows() > 0 && index == state.focus && state.confirm.is_none();
            if focused {
                out.push(Draw::Rect {
                    x: 44.0,
                    y: row_y - 2.0,
                    w: 3.0,
                    h: *h as f32 + 4.0,
                    colour: accent,
                });
            }
            out.push(Draw::Tex {
                x: 54.0,
                y: row_y,
                w: *w as f32,
                h: *h as f32,
                tex: *tex,
                alpha: 1.0,
            });
            row_y += *h as f32 + 10.0;
        }
        // 只读说明（灰字，比正文低一行）。
        if let Some((tex, w, h)) = self.service_faces.note {
            out.push(Draw::Tex {
                x: 54.0,
                y: (row_y + 8.0).min(OUT_H as f32 - 60.0),
                w: w as f32,
                h: h as f32,
                tex,
                alpha: 0.7,
            });
        }
        // 确认框：三行，当前选项 accent 底。
        if state.confirm.is_some() {
            let box_rect = (232.0f32, 168.0f32, 256.0f32, 132.0f32);
            out.push(Draw::Rect {
                x: box_rect.0,
                y: box_rect.1,
                w: box_rect.2,
                h: box_rect.3,
                colour: [0.06, 0.065, 0.08, 0.98],
            });
            out.push(Draw::Rect {
                x: box_rect.0,
                y: box_rect.1,
                w: box_rect.2,
                h: 2.0,
                colour: accent,
            });
            let mut choice_y = box_rect.1 + 16.0;
            for (index, (tex, w, h)) in self.service_faces.confirm.iter().enumerate() {
                let selected = index == state.focus;
                if selected {
                    out.push(Draw::Rect {
                        x: box_rect.0 + 12.0,
                        y: choice_y - 3.0,
                        w: box_rect.2 - 24.0,
                        h: *h as f32 + 6.0,
                        colour: [accent[0] * 0.45, accent[1] * 0.45, accent[2] * 0.45, 1.0],
                    });
                }
                out.push(Draw::Tex {
                    x: box_rect.0 + 20.0,
                    y: choice_y,
                    w: *w as f32,
                    h: *h as f32,
                    tex: *tex,
                    alpha: 1.0,
                });
                choice_y += *h as f32 + 14.0;
            }
        }
        draw_shelf_legend(&self.service_legend.0, &self.service_legend.1, out);
    }

/// 投币动画：金币翻转入槽 → 火花环 + 槽口闪亮 → 门框余光 → 「+1」。
    ///
    /// `coin` 是投币门（[`slot_ui::cabinet::preview_parts`] 给的），`coin_anim`
    /// 是 [`crate::arcade::COIN_ANIM_SECS`] 的倒数计时。整段只画在门的附近，
    /// 不碰 CRT 和网格。
    fn draw_coin_fx(
        out: &mut Vec<Draw>,
        coin: slot_ui::cabinet::Rect,
        coin_anim: f32,
        faces: &ArcadeFaces,
    ) {
        if coin_anim <= 0.0 {
            return;
        }
        let p = 1.0 - (coin_anim / crate::arcade::COIN_ANIM_SECS).clamp(0.0, 1.0);
        // 落在右侧投币口（门中线上那个槽）。
        let slot = slot_ui::cabinet::Rect::new(
            coin.x + coin.w * 0.44,
            coin.y + coin.h * 0.42,
            coin.w * 0.10,
            coin.h * 0.46,
        );
        let (cx, cy) = (slot.x + slot.w * 0.5, slot.y + slot.h * 0.5);
        if p < 0.30 {
            // 加速下落 + 横向挤压（侧看翻转）+ 淡入。
            let k = p / 0.30;
            let from = coin.y - 37.0;
            let y = from + (cy - from) * k * k;
            let squeeze = 0.28 + 0.72 * (k * 6.9).cos().abs();
            let alpha = (0.3 + k * 2.4).min(1.0);
            if let Some((tex, _, _)) = faces.coin {
                let size = 20.0;
                out.push(Draw::Tex {
                    x: cx - size * squeeze * 0.5,
                    y: y - size * 0.5,
                    w: size * squeeze,
                    h: size,
                    tex,
                    alpha,
                });
            }
            // 落点提示：槽口先亮一点，告诉玩家币要掉在哪里。
            out.push(Draw::Rect {
                x: slot.x - 1.0,
                y: slot.y - 1.0,
                w: slot.w + 2.0,
                h: slot.h + 2.0,
                colour: [1.0, 0.84, 0.50, 0.10 + 0.18 * k],
            });
        } else if p < 0.38 {
            // 入槽：两层火花环外扩 + 槽口闪白（0.08 s 内做完）。
            let k = (p - 0.30) / 0.08;
            if let Some((tex, _, _)) = faces.coin_ring {
                for (r, a) in [
                    (9.0 + 26.0 * k, 0.80 * (1.0 - k)),
                    (6.0 + 15.0 * k, 0.92 * (1.0 - k)),
                ] {
                    let size = 2.0 * r / slot_ui::cabinet::COIN_RING_RADIUS;
                    out.push(Draw::Tex {
                        x: cx - size * 0.5,
                        y: cy - size * 0.5,
                        w: size,
                        h: size,
                        tex,
                        alpha: a,
                    });
                }
            }
            out.push(Draw::Rect {
                x: slot.x - 1.0,
                y: slot.y - 1.0,
                w: slot.w + 2.0,
                h: slot.h + 2.0,
                colour: [1.0, 0.96, 0.80, 0.94 * (1.0 - k)],
            });
        } else if p < 0.56 {
            // 投币门整圈走一道金光，再淡出。
            let k = (p - 0.38) / 0.18;
            let a = 0.78 * (1.0 - k);
            for (x, y, w, h) in [
                (coin.x - 1.0, coin.y - 1.0, coin.w + 2.0, 1.6),
                (
                    coin.x - 1.0,
                    coin.bottom(),
                    coin.w + 2.0,
                    1.6,
                ),
                (coin.x - 1.0, coin.y - 1.0, 1.6, coin.h + 2.0),
                (
                    coin.right(),
                    coin.y - 1.0,
                    1.6,
                    coin.h + 2.0,
                ),
            ] {
                out.push(Draw::Rect {
                    x,
                    y,
                    w,
                    h,
                    colour: [1.0, 0.84, 0.50, a],
                });
            }
            if let Some((tex, _, _)) = faces.coin_ring {
                // 半径封顶在柜体里：再大就漏出柜子下沿了。
                let r = 30.0 + 7.0 * k;
                let size = 2.0 * r / slot_ui::cabinet::COIN_RING_RADIUS;
                out.push(Draw::Tex {
                    x: cx - size * 0.5,
                    y: cy - size * 0.5,
                    w: size,
                    h: size,
                    tex,
                    alpha: 0.31 * (1.0 - k),
                });
            }
        } else {
            // 收尾：门框余光淡掉，「+1」从槽口上浮。
            let k = (p - 0.56) / 0.44;
            out.push(Draw::Rect {
                x: coin.x - 1.0,
                y: coin.y - 1.0,
                w: coin.w + 2.0,
                h: 1.4,
                colour: [1.0, 0.84, 0.50, 0.18 * (1.0 - k)],
            });
            out.push(Draw::Rect {
                x: coin.x - 1.0,
                y: coin.bottom(),
                w: coin.w + 2.0,
                h: 1.4,
                colour: [1.0, 0.84, 0.50, 0.18 * (1.0 - k)],
            });
            if let Some((tex, w, h)) = faces.coin_plus {
                let y = slot.y - 3.0 - 18.0 * k;
                out.push(Draw::Tex {
                    x: cx - w as f32 * 0.5,
                    y: y - h as f32,
                    w: w as f32,
                    h: h as f32,
                    tex,
                    alpha: 0.96 * (1.0 - k * 0.8),
                });
            }
        }
    }

    fn draw_arcade(&self, out: &mut Vec<Draw>) {
        let Phase::Arcade { screen } = &self.phase else {
            return;
        };
        // The arcade screen uses the console's own accent (the alert red) and
        // ground instead of the coin-op teal: one palette for the whole UI.
        let accent = slot_ui::switch_style::accent();
        let accent_f = [
            accent[0] as f32 / 255.0,
            accent[1] as f32 / 255.0,
            accent[2] as f32 / 255.0,
            1.0,
        ];
        let bg = switch_colour(slot_ui::switch_style::bg());
        let surface = switch_colour(slot_ui::switch_style::surface());
        let border = switch_colour(slot_ui::switch_style::surface_border());
        let selected = switch_colour(slot_ui::switch_style::selected());

        // 底色 + 顶部一条 accent 光带 + 顶栏下的一条发丝线。
        out.push(Draw::Rect {
            x: 0.0,
            y: 0.0,
            w: OUT_W as f32,
            h: OUT_H as f32,
            colour: bg,
        });
        out.push(Draw::Rect {
            x: 0.0,
            y: 0.0,
            w: OUT_W as f32,
            h: 2.0,
            colour: accent_f,
        });
        out.push(Draw::Rect {
            x: 0.0,
            y: 44.0,
            w: OUT_W as f32,
            h: 1.0,
            colour: border,
        });

        // 顶栏：标题 + 右侧筛选 chip。
        if let Some((tex, w, h)) = self.arcade_faces.header {
            out.push(Draw::Tex {
                x: 20.0,
                y: 12.0,
                w: w as f32,
                h: h as f32,
                tex,
                alpha: 1.0,
            });
        }
        let active_chip = self
            .arcade_view()
            .map(|view| view.filter_index)
            .unwrap_or(0);
        let lit_labels: std::collections::HashMap<usize, (TexId, u32, u32)> = self
            .arcade_faces
            .filters_lit
            .iter()
            .map(|(index, tex, w, h)| (*index, (*tex, *w, *h)))
            .collect();
        let mut chip_x = OUT_W as f32 - 20.0;
        for (index, tex, w, h) in self.arcade_faces.filters.iter().rev() {
            let width = *w as f32 + 16.0;
            chip_x -= width;
            let lit = *index == active_chip;
            // 未选中：surface 胶囊；当前项：奶油胶囊 + 深色字，和菜单里
            // 被选中那一行是同一套「奶油块 + 深字」。
            out.push(Draw::Rect {
                x: chip_x,
                y: 10.0,
                w: width,
                h: *h as f32 + 6.0,
                colour: if lit { selected } else { surface },
            });
            out.push(Draw::Rect {
                x: chip_x,
                y: 10.0,
                w: width,
                h: 1.0,
                colour: if lit {
                    [1.0, 1.0, 1.0, 0.55]
                } else {
                    border
                },
            });
            let face = if lit {
                lit_labels.get(index).copied().unwrap_or((*tex, *w, *h))
            } else {
                (*tex, *w, *h)
            };
            out.push(Draw::Tex {
                x: chip_x + 8.0,
                y: 13.0,
                w: face.1 as f32,
                h: face.2 as f32,
                tex: face.0,
                alpha: if lit { 1.0 } else { 0.9 },
            });
            chip_x -= 6.0;
        }

        // 左侧：柜内预览（marquee = 选中板标题，CRT = attract 占位）。
        let kind = if screen.platform == Platform::Neogeo {
            slot_ui::cabinet::CabinetKind::Neogeo
        } else {
            slot_ui::cabinet::CabinetKind::Arcade
        };
        let phase = (self.now() % 1600) as f32 / 1600.0;
        let glow = 1.0 - (phase * 2.0 - 1.0).abs();
        let skin = slot_ui::cabinet::Skin {
            accent: accent_f,
            marquee: self.arcade_faces.marquee.map(|(tex, _, _)| tex),
            crt: self.arcade_faces.crt.map(|(tex, _, _)| tex),
            glow,
            style: slot_ui::cabinet::CabinetStyle::paper(),
            kind,
        };
        let cabinet = slot_ui::cabinet::Rect::new(20.0, 56.0, 310.0, 376.0);
        slot_ui::cabinet::draw_cabinet_preview(
            out,
            cabinet,
            &skin,
            6,
            None,
            self.arcade_faces.geometry.map(|(tex, _, _)| tex),
        );
        // 柜内覆盖层：插板消磁 / attract 的 INSERT COIN、CREDIT、FREE PLAY、token。
        let parts = slot_ui::cabinet::preview_parts(cabinet, kind);
        match screen.stage {
            crate::arcade::Stage::Inserting { t } => {
                // 消磁：CRT 上一层白光，亮度随动画衰减到 0。
                let p = (t / crate::arcade::INSERT_SECS).clamp(0.0, 1.0);
                out.push(Draw::Rect {
                    x: parts.screen.x,
                    y: parts.screen.y,
                    w: parts.screen.w,
                    h: parts.screen.h,
                    colour: [1.0, 1.0, 1.0, (1.0 - p) * 0.6],
                });
                // marquee：待机条纹淡出、标题淡入（两条矩形交叉）。
                out.push(Draw::Rect {
                    x: parts.marquee.x,
                    y: parts.marquee.y,
                    w: parts.marquee.w,
                    h: parts.marquee.h,
                    colour: [accent_f[0], accent_f[1], accent_f[2], 1.0 - p],
                });
                if let Some((tex, w, h)) = self.arcade_faces.marquee {
                    out.push(Draw::Tex {
                        x: parts.marquee.x + 4.0,
                        y: parts.marquee.y + (parts.marquee.h - h as f32) / 2.0,
                        w: w as f32,
                        h: h as f32,
                        tex,
                        alpha: p,
                    });
                }
            }
            crate::arcade::Stage::Attract {
                credits,
                coin_anim,
                blink,
                ..
            } => {
                // CRT 里闪烁的 INSERT COIN（1 Hz 方波：<0.5s 亮）。
                // CRT 上的字一律压一块 45% 黑底：封面亮的时候（比如红色标题
                // 条）白字会被吃掉，街机 OSD 本来就是"带黑边的字"。
                let osd = |out: &mut Vec<Draw>, x: f32, y: f32, w: f32, h: f32| {
                    out.push(Draw::Rect {
                        x: x - 6.0,
                        y: y - 3.0,
                        w: w + 12.0,
                        h: h + 6.0,
                        colour: [0.0, 0.0, 0.0, 0.45],
                    });
                };
                if let Some((tex, w, h)) = self.arcade_faces.insert_coin {
                    let on = if blink < 0.5 { 1.0 } else { 0.0 };
                    let x = parts.screen.x + (parts.screen.w - w as f32) / 2.0;
                    let y = parts.screen.y + parts.screen.h * 0.62;
                    if on > 0.0 {
                        osd(out, x, y, w as f32, h as f32);
                    }
                    out.push(Draw::Tex {
                        x,
                        y,
                        w: w as f32,
                        h: h as f32,
                        tex,
                        alpha: on,
                    });
                }
                // 左下 CREDIT，右上 FREE PLAY。
                if credits > 0 {
                    if let Some((tex, w, h)) = self.arcade_faces.credit {
                        // 投币成功的那一刻放大 1.18× 再回弹（锚在左下，往上长）。
                        let pop = credit_pop(coin_anim);
                        let (bw, bh) = (w as f32 * pop, h as f32 * pop);
                        let x = parts.screen.x + 6.0;
                        let base = parts.screen.bottom() - h as f32 - 6.0;
                        let y = base - (bh - h as f32);
                        osd(out, x, y, bw, bh);
                        out.push(Draw::Tex {
                            x,
                            y,
                            w: bw,
                            h: bh,
                            tex,
                            alpha: 1.0,
                        });
                    }
                }
                if self.arcade_view().map(|view| view.free_play).unwrap_or(false) {
                    if let Some((tex, w, h)) = self.arcade_faces.free_play {
                        let (x, y) = (
                            parts.screen.right() - w as f32 - 6.0,
                            parts.screen.y + 6.0,
                        );
                        osd(out, x, y, w as f32, h as f32);
                        out.push(Draw::Tex {
                            x,
                            y,
                            w: w as f32,
                            h: h as f32,
                            tex,
                            alpha: 0.9,
                        });
                    }
                }
                Self::draw_coin_fx(out, parts.coin, coin_anim, &self.arcade_faces);
            }
            crate::arcade::Stage::Main
            | crate::arcade::Stage::Dock { .. }
            | crate::arcade::Stage::Undock { .. } => {}
        }

        // 右侧：封面网格（柜子作背景，选中的游戏直接落进下方卡槽）。
        if let Some((tex, w, h)) = self.arcade_faces.rack {
            out.push(Draw::Tex {
                x: 348.0,
                y: 56.0,
                w: w as f32,
                h: h as f32,
                tex,
                alpha: 0.9,
            });
        }
        let area = slot_ui::cabinet::Rect::new(348.0, 84.0, 364.0, 226.0);
        let len = self.arcade_boards.len();
        let page = crate::arcade::grid_window(screen.index, len);
        let stage = screen.stage();
        // 卡带是否已经离开网格（在槽里 / 正在下落 / 正在升出 / 通电 / 待机）。
        let cart_out = !matches!(stage, crate::arcade::ArcadeStage::Main);
        let cards: Vec<(usize, slot_ui::cabinet::Rect)> = slot_ui::cabinet::grid_rects(
            area,
            page.clone(),
            len,
            crate::arcade::GRID_COLS,
            crate::arcade::GRID_ROWS,
        )
        .into_iter()
        .map(|(board, cell)| {
            // 竖着放的卡带：格子横向居中，卡片比格子窄，封面才能保持方形。
            let card_w = crate::arcade::GRID_CARD_W;
            (
                board,
                slot_ui::cabinet::Rect::new(
                    cell.x + (cell.w - card_w) / 2.0,
                    cell.y,
                    card_w,
                    cell.h,
                ),
            )
        })
        .collect();
        let selected_rect = cards
            .iter()
            .find(|(board, _)| *board == screen.index)
            .map(|(_, rect)| *rect);
        let selected_slot = screen.index.saturating_sub(page.start);
        let selected_face = self
            .arcade_faces
            .grid
            .iter()
            .find(|card| card.slot == selected_slot);
        let selected_cover = selected_face.and_then(|card| card.cover).map(|(tex, _, _)| tex);
        let selected_title = selected_face.and_then(|card| card.title).map(|(tex, _, _)| tex);
        for (slot, (board, rect)) in cards.iter().enumerate() {
            let face = self.arcade_faces.grid.iter().find(|card| card.slot == slot);
            let cover = face.and_then(|card| card.cover).map(|(tex, _, _)| tex);
            let title = face.and_then(|card| card.title).map(|(tex, _, _)| tex);
            let selected = *board == screen.index;
            if cart_out && selected {
                // 卡带已经离开这一格：留一个空位轮廓。
                slot_ui::cabinet::draw_empty_slot(out, *rect);
            } else if selected {
                // 选中框：先铺一圈呼吸的外发光，再把卡片向外撑 2px，配上
                // `draw_grid_card` 里的双线描边和四角刻度——足够显眼。
                // Warm 主题的 accent 是暗黄铜，直接画框会糊在深灰里，提亮后再用。
                let selection = [
                    (accent_f[0] * 1.7 + 0.12).min(1.0),
                    (accent_f[1] * 1.7 + 0.12).min(1.0),
                    (accent_f[2] * 1.7 + 0.12).min(1.0),
                    1.0,
                ];
                let pulse = 0.34
                    + 0.14
                        * ((self.now() as f32 / 700.0) * std::f32::consts::TAU).sin();
                out.push(Draw::Rect {
                    x: rect.x - 4.0,
                    y: rect.y - 4.0,
                    w: rect.w + 8.0,
                    h: rect.h + 8.0,
                    colour: [selection[0], selection[1], selection[2], pulse.max(0.12)],
                });
                slot_ui::cabinet::draw_grid_card(
                    out,
                    rect.inset(-2.0),
                    cover,
                    title,
                    true,
                    selection,
                    surface,
                    border,
                );
            } else {
                slot_ui::cabinet::draw_grid_card(
                    out, *rect, cover, title, selected, accent_f, surface, border,
                );
            }
        }
        // 落槽 / 升出的卡带：画在信息卡之前（下层），卡片上沿自然裁掉
        // 进入槽内的部分；金手指先消失，最后只剩顶边。
        let card = slot_ui::cabinet::Rect::new(348.0, 320.0, 364.0, 108.0);
        let seat_y = card.y - slot_ui::cabinet::SEAT_LIP;
        let seat_x = selected_rect.map(|from| card.x + (card.w - from.w) / 2.0);
        if let (Some(from), Some(seat_x)) = (selected_rect, seat_x) {
            // 落槽：架位 → 槽口；退卡：槽口 → 架位。两个方向别用同一个插值
            // （否则取消时卡带会反向"插进去"）。
            let fly = match screen.stage {
                crate::arcade::Stage::Dock { t } => {
                    let p = (t / crate::arcade::DOCK_SECS).clamp(0.0, 1.0);
                    let eased = slot_ui::ease(p);
                    Some((
                        from.x + (seat_x - from.x) * eased,
                        from.y + (seat_y - from.y) * eased,
                    ))
                }
                crate::arcade::Stage::Undock { t } => {
                    let p = (t / crate::arcade::UNDOCK_SECS).clamp(0.0, 1.0);
                    let eased = slot_ui::ease(p);
                    Some((
                        seat_x + (from.x - seat_x) * eased,
                        seat_y + (from.y - seat_y) * eased,
                    ))
                }
                _ => None,
            };
            if let Some((x, y)) = fly {
                let rect = slot_ui::cabinet::Rect::new(x, y, from.w, from.h);
                slot_ui::cabinet::draw_grid_card(
                    out,
                    rect,
                    selected_cover,
                    selected_title,
                    true,
                    accent_f,
                    surface,
                    border,
                );
            }
        }

        // 信息卡 = JAMMA 插槽卡。
        let led = match stage {
            crate::arcade::ArcadeStage::Main => slot_ui::cabinet::SlotLed::Empty,
            crate::arcade::ArcadeStage::Dock => slot_ui::cabinet::SlotLed::Busy,
            crate::arcade::ArcadeStage::Undock => slot_ui::cabinet::SlotLed::Empty,
            _ => slot_ui::cabinet::SlotLed::Seated,
        };
        let mouth = slot_ui::cabinet::draw_slot_card(out, card, led, accent_f, surface, border);
        if let Some((tex, w, h)) = self.arcade_faces.slot {
            out.push(Draw::Tex {
                x: mouth.x + 14.0,
                y: mouth.y + (mouth.h - h as f32) / 2.0,
                w: w as f32,
                h: h as f32,
                tex,
                alpha: 0.9,
            });
        }
        // 落定后槽口外只露卡带顶边（标签 + 金手指反光线）。
        if matches!(
            stage,
            crate::arcade::ArcadeStage::Inserting | crate::arcade::ArcadeStage::Attract
        ) {
            if let (Some(from), Some(seat_x)) = (selected_rect, seat_x) {
                slot_ui::cabinet::draw_seated_cart(
                    out,
                    slot_ui::cabinet::Rect::new(seat_x, seat_y, from.w, slot_ui::cabinet::SEAT_LIP),
                    self.arcade_faces.seat_label.map(|(tex, _, _)| tex),
                );
            }
        }
        // 内容淡入/淡出：落槽 280–340ms 淡入，退卡前 80ms 淡出。
        let content_alpha = match screen.stage {
            crate::arcade::Stage::Dock { t } => ((t - 0.28) / 0.06).clamp(0.0, 1.0),
            crate::arcade::Stage::Undock { t } => (1.0 - t / 0.08).clamp(0.0, 1.0),
            _ => 1.0,
        };
        if cart_out {
            // 已插入：标题 / 机板·年份·人数·方向 / SET / BIOS 红字。
            if content_alpha > 0.01 {
                let mut y = card.y + slot_ui::cabinet::SLOT_MOUTH_H + 8.0;
                for face in [self.arcade_faces.title, self.arcade_faces.meta] {
                    if let Some((tex, w, h)) = face {
                        out.push(Draw::Tex {
                            x: card.x + 12.0,
                            y,
                            w: w as f32,
                            h: h as f32,
                            tex,
                            alpha: content_alpha,
                        });
                        y += h as f32 + 6.0;
                    }
                }
                for (face, step) in [
                    (self.arcade_faces.geometry, 4.0),
                    (self.arcade_faces.set, 6.0),
                    (self.arcade_faces.bios, 4.0),
                    (self.arcade_faces.core_missing, 4.0),
                ] {
                    if let Some((tex, w, h)) = face {
                        out.push(Draw::Tex {
                            x: card.x + 12.0,
                            y,
                            w: w as f32,
                            h: h as f32,
                            tex,
                            alpha: content_alpha,
                        });
                        y += h as f32 + step;
                    }
                }
            }
        } else {
            // Main：有简介就显示选中的板子的简介（长按 B 进入逐行滚动）；
            // 没有简介就还是 NO CARTRIDGE + 两句提示。
            let has_intro = self.arcade_has_intro();
            if !has_intro {
                let mut y = card.y + slot_ui::cabinet::SLOT_MOUTH_H + 10.0;
                for (face, alpha) in [
                    (self.arcade_faces.no_cartridge, 0.85),
                    (self.arcade_faces.dock_hint, 0.7),
                ] {
                    if let Some((tex, w, h)) = face {
                        out.push(Draw::Tex {
                            x: card.x + 12.0,
                            y,
                            w: w as f32,
                            h: h as f32,
                            tex,
                            alpha,
                        });
                        y += h as f32 + 6.0;
                    }
                }
            } else {
                if let Some((tex, w, h)) = self.arcade_faces.intro {
                    out.push(Draw::Tex {
                        x: card.x + 12.0,
                        y: card.y + slot_ui::cabinet::SLOT_MOUTH_H + 8.0,
                        w: w as f32,
                        h: h as f32,
                        tex,
                        alpha: 0.92,
                    });
                }
                // 长按 B 的反馈：卡片四边按顺时针描亮（加粗进度环，随进度轻微
                // 脉动）+ 卡片提亮；走满就切进简介框。
                if !screen.intro_focus {
                    if let Some(at) = self.arcade_b_held {
                        let elapsed = self.now().saturating_sub(at);
                        let progress =
                            (elapsed as f32 / ARCADE_INTRO_HOLD_MS as f32).clamp(0.0, 1.0);
                        out.push(Draw::Rect {
                            x: card.x,
                            y: card.y,
                            w: card.w,
                            h: card.h,
                            colour: [1.0, 1.0, 1.0, 0.03 + 0.09 * progress],
                        });
                        // 脉动只改透明度（约 4 个周期），不闪、不跳。
                        let pulse =
                            0.84 + 0.16 * (0.5 + 0.5 * (progress * std::f32::consts::TAU * 4.0).sin());
                        let edge = [accent_f[0], accent_f[1], accent_f[2], 0.95 * pulse];
                        let thickness = 3.0;
                        let mut left = (card.w + card.h) * 2.0 * progress;
                        for (x, y, w, h) in [
                            (card.x, card.y, card.w, thickness),
                            (card.right() - thickness, card.y, thickness, card.h),
                            (card.x, card.bottom() - thickness, card.w, thickness),
                            (card.x, card.y, thickness, card.h),
                        ] {
                            if left <= 0.0 {
                                break;
                            }
                            let vertical = h > w;
                            let length = if vertical { h } else { w };
                            let fill = length.min(left);
                            out.push(Draw::Rect {
                                x,
                                y,
                                w: if vertical { w } else { fill },
                                h: if vertical { fill } else { h },
                                colour: edge,
                            });
                            left -= fill;
                        }
                    }
                }
            }
            // 简介框聚焦：整体轻提亮 + 一圈 accent 描边（压在内容上面）。
            if screen.intro_focus {
                out.push(Draw::Rect {
                    x: card.x,
                    y: card.y,
                    w: card.w,
                    h: card.h,
                    colour: [1.0, 1.0, 1.0, 0.05],
                });
                for (x, y, w, h) in [
                    (card.x, card.y, card.w, 3.0),
                    (card.x, card.bottom() - 3.0, card.w, 3.0),
                    (card.x, card.y, 3.0, card.h),
                    (card.right() - 3.0, card.y, 3.0, card.h),
                ] {
                    out.push(Draw::Rect {
                        x,
                        y,
                        w,
                        h,
                        colour: [accent_f[0], accent_f[1], accent_f[2], 0.95],
                    });
                }
            }
        }

        if self.core_picker_shown().is_none() && self.game_menu.is_none() && self.utility.is_none()
        {
            // 底栏随阶段变：Main 是 PCB 架的键（进简介后只剩 ↑↓/B），
            // Attract 是投币/开始，Inserting 不画。
            let legend = match stage {
                crate::arcade::ArcadeStage::Main => {
                    if screen.intro_focus {
                        Some(&self.arcade_intro_legend)
                    } else {
                        Some(&self.arcade_legend)
                    }
                }
                crate::arcade::ArcadeStage::Attract => Some(&self.arcade_attract_legend),
                crate::arcade::ArcadeStage::Dock
                | crate::arcade::ArcadeStage::Undock
                | crate::arcade::ArcadeStage::Inserting => None,
            };
            if let Some(legend) = legend {
                draw_shelf_legend(&legend.0, &legend.1, out);
            }
        }
    }

    #[allow(dead_code)]
    fn draw_flat_shelf_ground(&self, out: &mut Vec<Draw>) {
        let bg = [0x1b as f32 / 255.0, 0x1b as f32 / 255.0, 0x1e as f32 / 255.0, 1.0];
        let stage = [0x20 as f32 / 255.0, 0x20 as f32 / 255.0, 0x24 as f32 / 255.0, 1.0];
        let line = [0x2a as f32 / 255.0, 0x2a as f32 / 255.0, 0x30 as f32 / 255.0, 1.0];
        out.push(Draw::Rect { x: 0.0, y: 0.0, w: OUT_W as f32, h: OUT_H as f32, colour: bg });
        out.push(Draw::Rect { x: 0.0, y: 92.0, w: OUT_W as f32, h: 273.0, colour: stage });
        out.push(Draw::Rect { x: 0.0, y: 92.0, w: OUT_W as f32, h: 1.0, colour: line });
        out.push(Draw::Rect { x: 0.0, y: 364.0, w: OUT_W as f32, h: 1.0, colour: line });
    }

    fn slot_name_alpha(&self) -> f32 {
        let Some(at) = self.shelf_named else {
            return 0.0;
        };
        let t = self.now().saturating_sub(at);
        let level = if t < SLOT_NAME_IN_MS {
            t as f32 / SLOT_NAME_IN_MS as f32
        } else if t < SLOT_NAME_IN_MS + SLOT_NAME_HOLD_MS {
            1.0
        } else {
            let out = t - SLOT_NAME_IN_MS - SLOT_NAME_HOLD_MS;
            1.0 - (out as f32 / SLOT_NAME_OUT_MS as f32).min(1.0)
        };
        SLOT_NAME_ALPHA * ease(level)
    }

    fn draw_shelf_playtime(&self, out: &mut Vec<Draw>) {
        let Some((_, _, (cart_x, cart_y, cart_w, cart_h))) = self.selected_cart_rect() else {
            return;
        };
        let Some((tex, face_w, face_h)) = self.shelf_playtime_face else {
            return;
        };
        if self.shelf_playtime_text.is_empty() || face_w == 0 || face_h == 0 {
            return;
        }
        let (x, y, w, h) = slot_ui::playtime_plate(
            (cart_x, cart_y, cart_w, cart_h),
            (face_w, face_h),
        );
        out.push(Draw::Tex {
            x: x + (w - face_w as f32) / 2.0,
            y: y + (h - face_h as f32) / 2.0,
            w: face_w as f32,
            h: face_h as f32,
            tex,
            alpha: 1.0,
        });
    }

    fn draw_shelf_sync(&self, out: &mut Vec<Draw>) {
        match &self.shelf_sync {
            ShelfSync::Idle => {}
            ShelfSync::Holding { since } => {
                self.draw_sync_holding(*since, out);
            }
            ShelfSync::Opening { since, .. } => self.draw_sync_opening(*since, out),
            ShelfSync::Unholding {
                since,
                from,
                preview,
            } => {
                let t = (self
                    .now()
                    .saturating_sub(*since) as f32
                    / CLOSE_MS as f32)
                    .clamp(0.0, 1.0);
                let open = (*from - t).max(0.0);
                self.draw_sync_pcb(open, out);
                let zoom = *preview * (1.0 - t);
                if zoom > 0.01 {
                    self.draw_sync_highlight(zoom, 1.0, *preview, 0.0, out);
                }
            }
            ShelfSync::Swapping { since, .. } => {
                let t = (self
                    .now()
                    .saturating_sub(*since) as f32
                    / (SYNC_SWAP_S * 1000.0))
                    .clamp(0.0, 1.0);
                self.draw_hold_swap(ease(t), out);
            }
            ShelfSync::Running {
                started,
                direction,
                stage,
                request,
                ..
            } if request.mode == SyncRequestMode::Cloud || request.ui.is_some() => {
                self.draw_sync_running(
                    *started,
                    *direction,
                    *stage,
                    request.ui.as_ref(),
                    out,
                )
            }
            // Mods report their own stages and have no cloud direction or save
            // units.  Their status is the persistent 378x40 small row in the
            // top notification stack, so the shelf itself is not dimmed.
            ShelfSync::Running { .. } => {}
            ShelfSync::Settling {
                direction,
                noop,
                ui,
                ..
            } => self.draw_sync_settled(*direction, *noop, ui.as_ref(), out),
            ShelfSync::Conflict { .. } => {}
            ShelfSync::Choice { .. } => {}
            ShelfSync::Connecting { since } => self.draw_sync_anim(
                *since,
                None,
                Some(SyncStage::Net),
                None,
                false,
                false,
                out,
            ),
            ShelfSync::Ejecting { since, .. } => self.draw_sync_eject(*since, out),
            // The result is a 378x40 small notification drawn by the frontend
            // in the top stack; the shelf below is left clean.
            ShelfSync::Result { .. } => {}
        }
    }

    /// The selected game card recedes and the cloud card comes forward.
    /// `t` is 0 at the resting stack and 1 with the cloud card in front.
    fn draw_hold_swap(&self, t: f32, out: &mut Vec<Draw>) {
        let t = t.clamp(0.0, 1.0);
        if t <= 0.001 {
            return;
        }
        if !self.sync_hold_capability && self.sync_swap_card.is_none() {
            return;
        }
        let Some((tex, cw, ch)) = self.sync_swap_card.or(self.auto_cloud_card) else {
            return;
        };
        let Some((index, _, (x, y, w, h))) = self.selected_cart_rect() else {
            return;
        };
        // Game card recedes left/up and dims.
        if let Some(game) = self.shelf().face(index) {
            let gw = w * (1.0 - 0.05 * t);
            let gh = h * (1.0 - 0.05 * t);
            out.push(Draw::Tex {
                x: x - 14.0 * t + (w - gw) / 2.0,
                y: y - 6.0 * t + (h - gh) / 2.0,
                w: gw,
                h: gh,
                tex: game,
                alpha: 1.0 - 0.58 * t,
            });
        }
        // Cloud card comes from behind and lands on the same footprint.
        let cw_f = w * 0.97;
        let ch_f = cw_f * ch as f32 / cw as f32;
        let cx = x + (w - cw_f) / 2.0 + 10.0 * (1.0 - t);
        let cy = y + (h - ch_f) / 2.0 - 8.0 * (1.0 - t);
        out.push(Draw::Tex {
            x: cx,
            y: cy,
            w: cw_f,
            h: ch_f,
            tex,
            alpha: ease(t),
        });
    }

    /// Draw the cartridge using the same board/lid geometry as START.
    /// `open` is 0 (closed) to 1 (PCB fully out); `glow` lights the network chip.
    fn draw_sync_pcb(&self, open: f32, out: &mut Vec<Draw>) {
        let Some((index, platform, (x, y, w, h))) = self.selected_cart_rect() else {
            return;
        };
        let open = open.clamp(0.0, 1.0);
        let shelf = Placed { x, y, w, h };
        let board = slot_ui::board_from_for(platform, shelf, open);
        let (lid, turn) = slot_ui::lid_from_for(platform, shelf, open);
        out.push(Draw::Rect {
            x: 0.0,
            y: 0.0,
            w: OUT_W as f32,
            h: OUT_H as f32,
            colour: [0.01, 0.02, 0.03, 0.52],
        });

        if self.core_faces_ready() {
            if let Some(tex) = self.core_board_face {
                out.push(Draw::Tex {
                    x: board.x.round(),
                    y: board.y.round(),
                    w: board.w.round(),
                    h: board.h.round(),
                    tex,
                    alpha: open.clamp(0.0, 1.0),
                });
            }
        } else if let Some(game) = self.shelf().face(index) {
            out.push(Draw::Tex {
                x,
                y,
                w,
                h,
                tex: game,
                alpha: 1.0,
            });
        }

        if let Some(tex) = self.network_face_off.or(self.network_face) {
            let (u, v) = slot_ui::network_spot(platform);
            let (x, y) = slot_ui::on_board_for(platform, board, u, v);
            let zoom = board.w / slot_ui::board_size(platform).0 as f32;
            let w = slot_ui::NETWORK_W as f32 * zoom;
            let h = slot_ui::NETWORK_H as f32 * zoom;
            out.push(Draw::Tex {
                x: x.round(),
                y: y.round(),
                w: w.round(),
                h: h.round(),
                tex,
                alpha: open.clamp(0.0, 1.0),
            });
        }

        if self.core_faces_ready() {
            if let Some(tex) = self.core_lid_face {
                out.push(Draw::Turned {
                    x: lid.x,
                    y: lid.y,
                    w: lid.w,
                    h: lid.h,
                    tex,
                    alpha: 1.0,
                    turn,
                });
            }
        }
    }

    /// Antenna rings that travel outward from the package edge and brighten
    /// as they go, so a held Y reads as the chip powering up.
    fn draw_signal_rings(
        &self,
        chip_x: f32,
        chip_y: f32,
        chip_w: f32,
        pulse: f32,
        strength: f32,
        out: &mut Vec<Draw>,
    ) {
        if strength <= 0.01 || pulse < 0.0 {
            return;
        }
        let cx = chip_x + chip_w / 2.0;
        let base = chip_y + 4.0;
        let min_r = 16.0;
        let max_r = chip_w * 0.30;
        for i in 0..3 {
            let t = (pulse * 1.15 + i as f32 / 3.0).fract();
            let r = min_r + (max_r - min_r) * t;
            // Farther out is brighter: the wave gains energy as it leaves.
            let bright = strength * (0.10 + 0.90 * t.powf(1.4));
            let thick = 1.3 + 1.7 * t;
            let mut angle = 202.0_f32;
            while angle <= 338.0 {
                let rad = angle.to_radians();
                let px = cx + r * rad.cos() - thick / 2.0;
                let py = base + r * rad.sin() * 0.50 - thick / 2.0;
                out.push(Draw::Rect {
                    x: px,
                    y: py,
                    w: thick,
                    h: thick,
                    colour: [0.42, 0.98, 0.72, bright.max(0.0).min(1.0)],
                });
                angle += 4.0;
            }
        }
    }

    /// Draw the enlarged sync chip. `led` is 0 when unlit; it flashes once
    /// while the preview is opening and stays lit while the chip is shown.
    fn draw_sync_highlight(
        &self,
        zoom: f32,
        led: f32,
        pulse: f32,
        strength: f32,
        out: &mut Vec<Draw>,
    ) {
        let Some((_, platform, (x, y, w, h))) = self.selected_cart_rect() else {
            return;
        };
        if zoom <= 0.01 {
            return;
        }
        let shelf = Placed { x, y, w, h };
        let board = slot_ui::board_from_for(platform, shelf, 1.0);
        let (u, v) = slot_ui::network_spot(platform);
        let (small_x, small_y) = slot_ui::on_board_for(platform, board, u, v);
        let board_zoom = board.w / slot_ui::board_size(platform).0 as f32;
        let small_w = slot_ui::NETWORK_W as f32 * board_zoom;
        let small_h = slot_ui::NETWORK_H as f32 * board_zoom;
        let target_w = 360.0;
        let target_h = target_w * slot_ui::NETWORK_H as f32 / slot_ui::NETWORK_W as f32;
        let chip_w = small_w + (target_w - small_w) * zoom;
        let chip_h = small_h + (target_h - small_h) * zoom;
        let small_cx = small_x + small_w / 2.0;
        let small_cy = small_y + small_h / 2.0;
        let cx = small_cx + (OUT_W as f32 / 2.0 - small_cx) * zoom;
        let cy = small_cy + (200.0 - small_cy) * zoom;
        let chip_x = cx - chip_w / 2.0;
        let chip_y = cy - chip_h / 2.0 - 10.0 * zoom;

        out.push(Draw::Rect {
            x: 0.0,
            y: 0.0,
            w: OUT_W as f32,
            h: OUT_H as f32,
            colour: [0.01, 0.02, 0.03, 0.48 * zoom],
        });
        if let Some(shadow) = self.core_chip_shadow_face {
            out.push(Draw::Tex {
                x: (chip_x + chip_w * 0.04).round(),
                y: (chip_y + chip_h * 0.58).round(),
                w: (chip_w * 0.92).round(),
                h: (chip_h * 0.52).round(),
                tex: shadow,
                alpha: 0.48 * zoom,
            });
        }
        // The pin-1 lamp switches on `SYNC_ZOOM_SHARE` into the preview and
        // fades up over `SYNC_MARK_FADE_S`, like a real indicator.
        let zoom_done = SYNC_ZOOM_SHARE * SYNC_PREVIEW_MS as f32 / 1000.0;
        let mark_level = ((pulse - zoom_done) / SYNC_MARK_FADE_S).clamp(0.0, 1.0);
        let face = self.sync_picker_face.or(self.network_face);
        if let Some(tex) = face {
            out.push(Draw::Tex {
                x: chip_x.round(),
                y: chip_y.round(),
                w: chip_w.round(),
                h: chip_h.round(),
                tex,
                alpha: zoom,
            });
            // Lamp cells on the enlarged face: pin-1 at (8.6, 15.6) and the
            // status LED at (12.6, 15.6), each 2 units across.
            let unit_w = chip_w / slot_ui::NETWORK_W as f32;
            let unit_h = chip_h / slot_ui::NETWORK_H as f32;
            let cell = (2.0 * unit_w).max(2.0);
            let lamp = |out: &mut Vec<Draw>, dx: f32, w: f32, colour: [f32; 4]| {
                out.push(Draw::Rect {
                    x: chip_x + dx * unit_w,
                    y: chip_y + 15.6 * unit_h,
                    w,
                    h: cell,
                    colour,
                });
            };
            if led > 0.01 {
                lamp(out, 11.6, cell * 3.0, [0.35, 1.0, 0.55, 0.40 * led]);
                lamp(out, 12.6, cell, [0.55, 1.0, 0.65, 0.95 * led]);
            }
            if mark_level > 0.01 {
                // Only the cell fades: a halo rectangle would read as a grey
                // patch on the face while it ramps up.
                lamp(
                    out,
                    8.6,
                    cell,
                    [0.36, 0.91, 0.61, mark_level],
                );
            }
        }

        self.draw_signal_rings(chip_x, chip_y, chip_w, pulse, strength * zoom, out);

    }

    /// After the long press is accepted: the chip preview is already open.
    /// Keep it on screen briefly, shrink it back, close the PCB, then insert.
    fn draw_sync_opening(&self, since: Millis, out: &mut Vec<Draw>) {
        let elapsed = self.now().saturating_sub(since) as f32 / 1000.0;
        let t = (elapsed / SYNC_OPENING_S).clamp(0.0, 1.0);
        let fall = ease(((t - 0.35) / 0.30).clamp(0.0, 1.0));
        let zoom = 1.0 - fall;
        let close = ((t - 0.65) / 0.32).clamp(0.0, 1.0);
        self.draw_sync_pcb(1.0 - close, out);
        if zoom > 0.01 {
            self.draw_sync_highlight(
                zoom,
                1.0,
                elapsed + SYNC_PREVIEW_MS as f32 / 1000.0,
                zoom,
                out,
            );
        }
    }

    /// The cart frame + progress bar while Y is held.
    fn draw_sync_holding(&self, since: Millis, out: &mut Vec<Draw>) {
        let Some((_, _, (_, y, _, h))) = self.selected_cart_rect() else {
            return;
        };
        let elapsed_ms = self.now().saturating_sub(since);
        let elapsed = elapsed_ms as f32;
        let progress = (elapsed / SYNC_HOLD_MS as f32).clamp(0.0, 1.0);
        let open = (elapsed / OPEN_MS as f32).clamp(0.0, 1.0);
        let preview = sync_preview_at(elapsed_ms);
        // The zoom finishes at 75% of the preview window, leaving a short beat
        // with the chip fully open before the threshold lands.
        let zoom = ease((preview / SYNC_ZOOM_SHARE).clamp(0.0, 1.0));
        // The status LED on the right is on for the whole hold; the pin-1 mark
        // on the left only lights once the chip has reached the front.
        let led = 1.0;
        self.draw_sync_pcb(open, out);
        if zoom > 0.01 {
            let since_preview =
                elapsed_ms.saturating_sub(SYNC_HOLD_MS.saturating_sub(SYNC_PREVIEW_MS));
            self.draw_sync_highlight(
                zoom,
                led,
                since_preview as f32 / 1000.0,
                zoom,
                out,
            );
        }
        let bx = (OUT_W as f32 - SYNC_HOLD_BAR_W) / 2.0;
        let by = (y + h + 14.0).min(OUT_H as f32 - 58.0 - SYNC_HOLD_BAR_H - 4.0);
        out.push(Draw::Rect {
            x: bx,
            y: by,
            w: SYNC_HOLD_BAR_W,
            h: SYNC_HOLD_BAR_H,
            colour: [0.0, 0.0, 0.0, 0.6],
        });
        if progress > 0.0 {
            out.push(Draw::Rect {
                x: bx,
                y: by,
                w: SYNC_HOLD_BAR_W * progress,
                h: SYNC_HOLD_BAR_H,
                colour: SYNC_CYAN,
            });
        }
    }

    /// The transfer animation: dim mask, cart cycling towards/away from the
    /// cloud, direction arrow and the stage line.
    /// The transfer animation: the docked game card, the cloud sticker card,
    /// one short lane, the five-stage rail and the final stamp.
    fn draw_sync_running(
        &self,
        started: Millis,
        direction: Option<Direction>,
        stage: Option<SyncStage>,
        ui: Option<&slot_mods::ActionUi>,
        out: &mut Vec<Draw>,
    ) {
        // A manual mod that only reports `mods` (or no stage at all) still
        // moves bytes; show the transfer lane rather than an idle wait disc.
        let stage = match stage {
            None | Some(SyncStage::Mods) if ui.is_some() => Some(SyncStage::Upload),
            other => other,
        };
        self.draw_sync_anim(started, direction, stage, ui, false, false, out);
    }

    fn draw_sync_settled(
        &self,
        direction: Option<Direction>,
        noop: bool,
        ui: Option<&slot_mods::ActionUi>,
        out: &mut Vec<Draw>,
    ) {
        // The settle beat starts one `SYNC_SETTLE_MS` before its deadline;
        // that gives the ring-closing / check / seal animation its own clock.
        let started = match &self.shelf_sync {
            ShelfSync::Settling { until, .. } => until.saturating_sub(SYNC_SETTLE_MS),
            _ => self.now(),
        };
        self.draw_sync_anim(
            started,
            direction,
            Some(SyncStage::Commit),
            ui,
            true,
            noop,
            out,
        );
    }

    /// The source cartridge's box on the sync stage.  The box is a GBA-shaped
    /// footprint; every platform keeps its own aspect inside it and its foot
    /// stays on the dock's lip instead of being stretched.
    #[allow(dead_code)]
    fn sync_stage_cart(aspect: f32) -> (f32, f32, f32, f32) {
        let (x0, y0, w0, h0) = SYNC_STAGE_BOX;
        let h = (w0 / aspect.max(0.01)).min(h0);
        let w = h * aspect;
        (x0 + (w0 - w) / 2.0, y0 + h0 - h, w, h)
    }

    /// The sync bench: an opaque sheet with the game card in a dock, the cloud
    /// sticker card, a short transfer lane and the stage rail.  The old
    /// neon-grid stage lived in its own visual world; this one uses the same
    /// charcoal / paper / red-accent vocabulary as the rest of the menus.
    /// Sync Ring: a centred card, a five-stage ring around the cloud, one
    /// status line, five stage labels and a single key hint.  The ring is the
    /// only progress indicator; red marks the current segment, the direction
    /// arrow and the completion seal.
    fn draw_sync_anim(
        &self,
        started: Millis,
        direction: Option<Direction>,
        stage: Option<SyncStage>,
        ui: Option<&slot_mods::ActionUi>,
        settled: bool,
        noop: bool,
        out: &mut Vec<Draw>,
    ) {
        let now = self.now();
        out.push(Draw::Rect {
            x: 0.0,
            y: 0.0,
            w: OUT_W as f32,
            h: OUT_H as f32,
            colour: SYNC_PAGE_BG,
        });
        let Some(art) = self.sync_art.as_ref() else {
            return;
        };
        let faces = &self.sync_faces;
        let open = self.sync_open_at.map_or(1.0, |start| {
            (now.saturating_sub(start) as f32 / (SYNC_FADE_S * 1000.0)).clamp(0.0, 1.0)
        });
        let open_e = slot_ui::ease(open);
        let accent = slot_ui::switch_style::accent();
        let edge = slot_ui::switch_style::surface_border();
        // The stage that is live now: 0..=4 while running, 5 once settled.
        let step = sync_stage_step(stage).unwrap_or(0).min(5) as usize;
        let completed = if settled { 5 } else { step.saturating_sub(1) };
        let settle_e = if settled {
            slot_ui::ease(((now.saturating_sub(started) as f32) / 420.0).clamp(0.0, 1.0))
        } else {
            0.0
        };
        out.push(Draw::Tex {
            x: 100.0,
            y: 40.0,
            w: art.card.w as f32,
            h: art.card.h as f32,
            tex: art.card.tex,
            alpha: open_e,
        });
        // The project's red header spine and a 1 px divider.
        out.push(Draw::Rect {
            x: 124.0,
            y: 54.0,
            w: 3.0,
            h: 26.0,
            colour: [
                accent[0] as f32 / 255.0,
                accent[1] as f32 / 255.0,
                accent[2] as f32 / 255.0,
                open_e,
            ],
        });
        out.push(Draw::Rect {
            x: 124.0,
            y: 110.0,
            w: 472.0,
            h: 1.0,
            colour: [
                edge[0] as f32 / 255.0,
                edge[1] as f32 / 255.0,
                edge[2] as f32 / 255.0,
                0.9 * open_e,
            ],
        });
        if let Some(face) = faces.title.filter(|f| f.w > 0 && f.h > 0) {
            out.push(Draw::Tex {
                x: 136.0,
                y: 50.0,
                w: face.w as f32,
                h: face.h as f32,
                tex: face.tex,
                alpha: open_e,
            });
        }
        if let Some(face) = faces.subtitle.filter(|f| f.w > 0 && f.h > 0) {
            out.push(Draw::Tex {
                x: 137.0,
                y: 88.0,
                w: face.w as f32,
                h: face.h as f32,
                tex: face.tex,
                alpha: 0.78 * open_e,
            });
        }
        // The five-stage ring.  Completion closes it into one white circle:
        // the last segmented face fades out under the closed face.
        let ring = art.ring[completed.min(5)];
        if settled {
            let close = slot_ui::ease((settle_e / 0.55).min(1.0));
            if close < 0.999 {
                let open_ring = art.ring[4];
                if open_ring.w > 0 {
                    out.push(Draw::Tex {
                        x: 360.0 - open_ring.w as f32 / 2.0,
                        y: 216.0 - open_ring.h as f32 / 2.0,
                        w: open_ring.w as f32,
                        h: open_ring.h as f32,
                        tex: open_ring.tex,
                        alpha: (1.0 - close) * open_e,
                    });
                }
            }
            if ring.w > 0 && ring.h > 0 {
                out.push(Draw::Tex {
                    x: 360.0 - ring.w as f32 / 2.0,
                    y: 216.0 - ring.h as f32 / 2.0,
                    w: ring.w as f32,
                    h: ring.h as f32,
                    tex: ring.tex,
                    alpha: close * open_e,
                });
            }
        } else if ring.w > 0 && ring.h > 0 {
            out.push(Draw::Tex {
                x: 360.0 - ring.w as f32 / 2.0,
                y: 216.0 - ring.h as f32 / 2.0,
                w: ring.w as f32,
                h: ring.h as f32,
                tex: ring.tex,
                alpha: open_e,
            });
        }
        // The red head dot travels inside the current segment; on Verify it
        // waits at the end so the scan has a clear target.
        if !settled && completed < 5 {
            let phase = if matches!(stage, Some(SyncStage::Verify)) {
                0.8
            } else {
                let t = (now.saturating_sub(started) % 1_200) as f32 / 1_200.0;
                0.5 + 0.3 * (t * std::f32::consts::TAU).sin()
            };
            let start = 270.0 + completed as f32 * 72.0 + 3.0;
            let end = 270.0 + (completed as f32 + 1.0) * 72.0 - 3.0;
            let angle = (start + (end - start) * phase).to_radians();
            let x = 360.0 + 88.0 * angle.cos();
            let y = 216.0 + 88.0 * angle.sin();
            if art.head.w > 0 && art.head.h > 0 {
                out.push(Draw::Tex {
                    x: x - art.head.w as f32 / 2.0,
                    y: y - art.head.h as f32 / 2.0,
                    w: art.head.w as f32,
                    h: art.head.h as f32,
                    tex: art.head.tex,
                    alpha: open_e,
                });
            }
        }
        // Cloud (or the manual mod's target), then the completion check.
        let show_cloud = ui.map_or(true, |ui| ui.show_cloud);
        let glyph = if show_cloud { art.cloud } else { art.target };
        // The cloud breathes a little while the sync is live; the completion
        // crossfade owns the alpha once the settle beat starts.
        let breath = if settled {
            1.0
        } else {
            let t = (now.saturating_sub(started) as f32 / 1_200.0) * std::f32::consts::TAU;
            0.9 + 0.1 * (t.sin() * 0.5 + 0.5)
        };
        let cloud_alpha = (1.0 - settle_e) * open_e * breath;
        if cloud_alpha > 0.001 && glyph.w > 0 && glyph.h > 0 {
            out.push(Draw::Tex {
                x: 360.0 - glyph.w as f32 / 2.0,
                y: 216.0 - glyph.h as f32 / 2.0,
                w: glyph.w as f32,
                h: glyph.h as f32,
                tex: glyph.tex,
                alpha: cloud_alpha,
            });
        }
        if settled {
            if settle_e > 0.001 && art.check.w > 0 {
                out.push(Draw::Tex {
                    x: 360.0 - art.check.w as f32 / 2.0,
                    y: 216.0 - art.check.h as f32 / 2.0,
                    w: art.check.w as f32,
                    h: art.check.h as f32,
                    tex: art.check.tex,
                    alpha: settle_e * open_e,
                });
            }
            if !noop {
                let seal_e = slot_ui::ease(((settle_e - 0.35) / 0.65).clamp(0.0, 1.0));
                if seal_e > 0.001 && art.seal.w > 0 {
                    let scale = 1.2 - 0.2 * seal_e;
                    let w = art.seal.w as f32 * scale;
                    let h = art.seal.h as f32 * scale;
                    out.push(Draw::Tex {
                        x: 440.0 - w / 2.0,
                        y: 162.0 - h / 2.0,
                        w,
                        h,
                        tex: art.seal.tex,
                        alpha: seal_e * open_e,
                    });
                }
            }
        }
        // Direction: one arrow by the cloud, only once the direction is known.
        if !settled {
            if let Some(direction) = direction {
                if matches!(
                    stage,
                    Some(SyncStage::Upload | SyncStage::Download | SyncStage::Verify)
                ) {
                    let (arrow, arrow_y) = match direction {
                        Direction::Upload => (art.arrow_up, 178.0),
                        Direction::Download => (art.arrow_down, 254.0),
                    };
                    if arrow.w > 0 && arrow.h > 0 {
                        out.push(Draw::Tex {
                            x: 360.0 - arrow.w as f32 / 2.0,
                            y: arrow_y - arrow.h as f32 / 2.0,
                            w: arrow.w as f32,
                            h: arrow.h as f32,
                            tex: arrow.tex,
                            alpha: 0.9 * open_e,
                        });
                    }
                }
            }
        }
        // The verify scan pulses in place; it is one 1 px radial line.
        if !settled && matches!(stage, Some(SyncStage::Verify)) && art.scan.w > 0 {
            let t = (now.saturating_sub(started) % 600) as f32 / 600.0;
            let pulse = 0.35 + 0.65 * (1.0 - (t * 2.0 - 1.0).abs());
            out.push(Draw::Tex {
                x: 360.0 - art.scan.w as f32 / 2.0,
                y: 216.0 - art.scan.h as f32 / 2.0,
                w: art.scan.w as f32,
                h: art.scan.h as f32,
                tex: art.scan.tex,
                alpha: pulse * open_e,
            });
        }
        // The single status line, centred under the ring.
        if let Some(face) = faces.banner.filter(|f| f.w > 0 && f.h > 0) {
            out.push(Draw::Tex {
                x: 360.0 - face.w as f32 / 2.0,
                y: 321.0 - face.h as f32 / 2.0,
                w: face.w as f32,
                h: face.h as f32,
                tex: face.tex,
                alpha: open_e,
            });
        }
        // The five stage labels: done dim, current white, later faint.
        let labels_x = [208.0, 284.0, 360.0, 436.0, 512.0];
        for (index, x) in labels_x.iter().enumerate() {
            let alpha = if settled || index < completed {
                0.6
            } else if index == completed {
                1.0
            } else {
                0.36
            };
            if let Some(face) = faces.rail_labels[index].filter(|f| f.w > 0 && f.h > 0) {
                out.push(Draw::Tex {
                    x: x - face.w as f32 / 2.0,
                    y: 358.0 - face.h as f32 / 2.0,
                    w: face.w as f32,
                    h: face.h as f32,
                    tex: face.tex,
                    alpha: alpha * open_e,
                });
            }
        }
        // Footer: the stage counter or a manual mod's file count on the left,
        // the one key hint that can actually do something on the right.
        if let Some(face) = faces.progress_left.filter(|f| f.w > 0 && f.h > 0) {
            out.push(Draw::Tex {
                x: 124.0,
                y: 396.0,
                w: face.w as f32,
                h: face.h as f32,
                tex: face.tex,
                alpha: 0.6 * open_e,
            });
        }
        // The key hint owns the bottom-right corner; a mod's percentage sits to
        // its left instead of under it (both are one line now).
        let hint = if settled {
            if noop {
                faces.return_hint
            } else {
                faces.completion_hint
            }
        } else {
            faces.cancel_hint
        }
        .filter(|f| f.w > 0 && f.h > 0);
        let hint_x = hint.map_or(596.0, |f| 596.0 - f.w as f32);
        if let Some(face) = faces.progress_right.filter(|f| f.w > 0 && f.h > 0) {
            out.push(Draw::Tex {
                x: hint_x - 14.0 - face.w as f32,
                y: 396.0,
                w: face.w as f32,
                h: face.h as f32,
                tex: face.tex,
                alpha: 0.7 * open_e,
            });
        }
        if let Some(face) = hint {
            out.push(Draw::Tex {
                x: hint_x,
                y: 394.0,
                w: face.w as f32,
                h: face.h as f32,
                tex: face.tex,
                alpha: open_e,
            });
        }
    }

    fn link_popup_input(&mut self, action: Action) {
        let Some(popup) = self.link_popup else {
            return;
        };
        let LinkPopup::EndLink = popup;
        match action {
            Action::GbaDown(Btn::A) => {
                self.link_popup = None;
                self.end_link_from_menu();
            }
            Action::GbaDown(Btn::B) | Action::GameMenu | Action::QuickMenu => {
                self.link_popup = None;
            }
            _ => {}
        }
    }

    fn game_menu_input(&mut self, action: Action) {
        let Some(menu) = self.game_menu else {
            return;
        };
        match menu {
            GameMenu::Pick(role) => match action {
                Action::GbaDown(Btn::Left) | Action::GbaDown(Btn::Right) => {
                    self.last_role = role.other();
                    self.game_menu = Some(GameMenu::Pick(role.other()));
                }
                Action::GbaDown(Btn::Select) => {
                    if self.single_machine_link() {
                        self.switch_link_network();
                    } else {
                        self.switch_hardware();
                    }
                }
                Action::GbaDown(Btn::X)
                    if role == LinkRow::Host
                        && self.platform == Platform::Fc
                        && self.core == Core::Nes =>
                {
                    let capacity = if self.link_capacity.is_four() {
                        LinkCapacity::Two
                    } else {
                        LinkCapacity::Four
                    };
                    self.set_link_capacity(capacity);
                    crate::link_log::debug(format!("link capacity={capacity:?}"));
                }
                Action::GbaDown(Btn::A) => self.pick_link(role),
                Action::GbaDown(Btn::B) | Action::GameMenu => self.close_game_menu(),
                _ => {}
            },
            GameMenu::Working { .. } => {
                if action == Action::GbaDown(Btn::B) {
                    if let Some(starting) = &mut self.starting {
                        starting.cancel();
                    }
                    if let Some(reload) = &mut self.reload {
                        reload.cancelled = true;
                    }
                }
            }
            GameMenu::Linked { opened: true, .. } => match action {
                Action::GbaDown(Btn::A) => self.end_link_from_menu(),
                Action::GbaDown(Btn::B) | Action::GameMenu => self.close_game_menu(),
                _ => {}
            },
            GameMenu::Linked { .. } => {}
            GameMenu::Failed { .. } => {
                if matches!(
                    action,
                    Action::GbaDown(Btn::A) | Action::GbaDown(Btn::B) | Action::GameMenu
                ) {
                    self.close_game_menu();
                }
            }
            GameMenu::Unplug { .. } => {}
        }
    }

    pub fn start_link(&mut self, starter: LinkStarter, client_id: u16) {
        self.start_link_from(starter, client_id, self.now());
    }

    fn start_link_from(&mut self, starter: LinkStarter, client_id: u16, since: Millis) {
        crate::link_log::debug(format!(
            "begin client_id={client_id} role={:?} since={since}",
            LinkRow::from_client_id(client_id)
        ));
        self.link_popup = None;
        self.wifi_activity_started();
        // A host is a host the moment it asks to create the session, not only
        // once the first joiner's TCP handshake completes.  The listener may
        // still be warming up, but the session (and the hotspot) stays up while
        // the host plays the current game.
        if client_id == 0 && !self.link_active() {
            self.begin_link(0);
            self.link_paired_now(false);
        }
        if let Some(mut old) = self.starting.replace(LinkStarting::Pair {
            starter,
            client_id,
        }) {
            crate::link_log::debug(format!(
                "replacing an unfinished link starter client_id={client_id}"
            ));
            old.cancel();
        }
        self.game_menu = Some(GameMenu::Working {
            role: LinkRow::from_client_id(client_id),
            step: LinkStep::Radio,
            since,
        });
    }

    /// Keep a live host listening after the peer vanishes.  The session itself
    /// is never rebuilt: only the TCP listener is re-armed, so a later joiner
    /// finds the same host game.
    pub fn ensure_host_waiting(&mut self) {
        if self.link_client_id() != Some(0) || !self.link_active() || self.starting.is_some() {
            return;
        }
        crate::link_log::debug("host: re-arming the listener");
        let network = if self.single_machine_link() {
            self.link_network
        } else {
            LinkTransport::Hotspot
        };
        if self.link_capacity.is_four() && self.single_machine_link() {
            self.starting = Some(LinkStarting::Room {
                starter: RoomStarter::spawn(link_port(), network),
                capacity: 4,
            });
        } else {
            self.starting = Some(LinkStarting::Pair {
                starter: LinkStarter::spawn_transport(LinkRole::Host, link_port(), network),
                client_id: 0,
            });
        }
    }

    fn start_room_from(&mut self, starter: RoomStarter, capacity: u8, since: Millis) {
        crate::link_log::debug(format!("begin room capacity={capacity} since={since}"));
        self.link_popup = None;
        self.wifi_activity_started();
        self.set_link_capacity(LinkCapacity::Four);
        if !self.link_active() {
            self.begin_link(0);
            self.link_paired_now(false);
        }
        if let Some(mut old) = self.starting.replace(LinkStarting::Room {
            starter,
            capacity,
        }) {
            old.cancel();
        }
        self.game_menu = Some(GameMenu::Working {
            role: LinkRow::Host,
            step: LinkStep::Radio,
            since,
        });
    }

    pub fn link_band_menu_open(&self) -> bool {
        matches!(self.utility, Some((14, _)))
    }

    /// `(cursor, active, five_supported)`: where the picker's cursor is, which
    /// band is actually saved, and whether the radio can do 5 GHz.
    pub fn link_band_state(&self) -> (usize, usize, bool) {
        let active = usize::from(self.link_band == linkcfg::LinkBand::TwoPointFourGhz);
        let cursor = match self.utility {
            Some((14, index)) => index.min(1),
            _ => active,
        };
        (cursor, active, self.five_ghz_supported)
    }

    fn open_link_band_menu(&mut self) {
        if self.link_active() || self.transfer.is_some() {
            return self.refuse();
        }
        self.five_ghz_supported = linkcfg::five_ghz_supported();
        if !self.five_ghz_supported && self.link_band == linkcfg::LinkBand::FiveGhz {
            self.link_band = linkcfg::LinkBand::TwoPointFourGhz;
            crate::link_radio::set_hotspot_freq(self.link_band.frequency());
            if let Some(root) = self.root.as_deref() {
                let _ = linkcfg::write_link_band(root, self.link_band);
            }
        }
        let selected = usize::from(self.link_band == linkcfg::LinkBand::TwoPointFourGhz);
        self.utility = Some((14, selected));
    }

    fn set_link_band(&mut self, band: linkcfg::LinkBand) {
        if band == linkcfg::LinkBand::FiveGhz && !self.five_ghz_supported {
            return self.refuse();
        }
        self.link_band = band;
        crate::link_radio::set_hotspot_freq(band.frequency());
        if let Some(root) = self.root.as_deref() {
            let _ = linkcfg::write_link_band(root, band);
        }
        self.utility = None;
    }

    fn switch_link_network(&mut self) {
        if self.link_active() || self.transfer.is_some() {
            return self.refuse();
        }
        self.link_network = self.link_network.other();
        crate::link_log::debug(format!("switch link network to {:?}", self.link_network));
    }

    /// Wi-Fi mode can be selected offline; only starting a match needs a
    /// connection. Explain it with the normal notice card: no forced jump to
    /// Wi-Fi settings and no link animation.
    fn ensure_wifi_for_match(&mut self) -> bool {
        if self.link_network == LinkTransport::Wifi
            && !self.wifi_connected
            && cfg!(feature = "device")
        {
            let lang = self.language;
            self.say_notice(
                slot_i18n::t(lang, "device.app.wifi.need_title"),
                slot_i18n::t(lang, "device.app.wifi.need_detail"),
            );
            return false;
        }
        true
    }

    fn switch_hardware(&mut self) {
        let Some(stem) = self.seated().map(str::to_string) else {
            return;
        };
        if !self.link_switchable(&stem) {
            return self.refuse();
        }
        let other = self.link_hardware.other();
        crate::link_log::debug(format!(
            "switch link hardware stem={stem:?} from={:?} to={other:?}",
            self.link_hardware
        ));
        self.link_hardware = other;
        self.link_choices.insert(stem, other);
    }

    fn link_switchable(&self, stem: &str) -> bool {
        // Only the Advance has two link hardwares to pick between. A Famicom
        // has neither, and a Game Boy's serial line is the cable whatever the
        // cart would name — so neither offers the choice.
        if self.platform != Platform::Gba {
            return false;
        }
        // mGBA's link mode carries the cable only; offering the switch there
        // used to strand the cart on a wireless choice the session then
        // refused to announce (both ends connected and never linked).
        if self.core == Core::Mgba {
            return false;
        }
        self.auto_link(stem).is_some_and(|(cart, auto)| {
            serial_option(self.link_hardware.other(), auto, &cart.code, &cart.title)
                != serial_option(self.link_hardware, auto, &cart.code, &cart.title)
        })
    }

    fn pick_link(&mut self, role: LinkRow) {
        if !self.ensure_wifi_for_match() {
            return;
        }
        self.wifi_activity_started();
        // The single-machine path (FC/SFC/MD) first: its link is a session.
        // There is no core option to seed and no serial line to name, so the
        // seated cart is not part of the decision at all. (The session is
        // opened from the in-game link menu; the shelf has no link entry any
        // more.)
        if self.single_machine_link() {
            self.link_player = Some(role.client_id() as u8);
            crate::link_log::debug(format!(
                "request role={role:?} single-machine session port={} seated={:?} wifi_connected={}",
                link_port(),
                self.seated(),
                self.wifi_connected
            ));
            if role == LinkRow::Host && self.link_four_player() {
                return self.start_room_from(
                    RoomStarter::spawn(link_port(), self.link_network),
                    4,
                    self.now(),
                );
            }
            return self.start_link(
                LinkStarter::spawn_transport(role.role(), link_port(), self.link_network),
                role.client_id(),
            );
        }
        let Some(stem) = self.seated().map(str::to_string) else {
            // An mGBA session can open before any cart: the next insert opens
            // its core in link mode, so there is nothing to reload now. gpSP
            // needs a cart first, because its serial option is per game.
            if self.core == Core::Mgba {
                self.link_player = Some(role.client_id() as u8);
                crate::link_log::debug(format!(
                    "request role={role:?} mGBA session with no cart port={}",
                    link_port()
                ));
                return self.start_link(
                    LinkStarter::spawn(role.role(), link_port()),
                    role.client_id(),
                );
            }
            return;
        };
        let loaded = self.link_loaded.unwrap_or("auto");
        let (kind, serial) = self.link_mode(&stem);
        crate::link_log::debug(format!(
            "request role={role:?} stem={stem:?} core={:?} kind={kind:?} serial={serial:?} loaded={loaded:?} port={} wifi_connected={}",
            self.core,
            link_port(),
            self.wifi_connected
        ));
        if self.core == Core::Mgba {
            if kind == LinkKind::Wireless {
                // mGBA's link mode carries the cable only. The menu no longer
                // offers the switch, but a stale choice must never start a
                // session whose game cannot announce itself.
                self.hud.toast(Toast::NeedsGpsp, self.now());
                return;
            }
            let player = role.client_id() as u8;
            if self.link_player == Some(player) {
                return self.start_link(
                    LinkStarter::spawn(role.role(), link_port()),
                    role.client_id(),
                );
            }
            if self.snapshot.as_ref().is_some_and(|s| !s.resume_trusted()) {
                return self.refuse();
            }
            self.link_player = Some(player);
            self.link_reload = Some((stem.clone(), loaded));
            self.reload = Some(Reload {
                stem,
                role,
                cancelled: false,
                from: self.link_hardware,
                from_serial: loaded,
                fallback: false,
            });
            self.game_menu = Some(GameMenu::Working {
                role,
                step: LinkStep::Radio,
                since: self.now(),
            });
            return;
        }
        if self.core == Core::Armgba {
            // armGBA reads Link Mode and the port at load (changing either
            // restarts the console), so the cart comes up again with the
            // netpacket link already on. The link itself starts after the
            // reload, and `attach_link` hands the socket to the core.
            self.link_hardware = kind;
            crate::link_log::debug(
                "armGBA: both ends must run the same build (armGBA link 3)",
            );
            let port = crate::link_kind::armgba_port(kind);
            if loaded == port {
                // This core is already open on the same netpacket port: no
                // second restart, just start the cable.
                return self.start_link(
                    LinkStarter::spawn(role.role(), link_port()),
                    role.client_id(),
                );
            }
            if self.snapshot.as_ref().is_some_and(|s| !s.resume_trusted()) {
                return self.refuse();
            }
            self.link_reload = Some((stem.clone(), port));
            self.reload = Some(Reload {
                stem,
                role,
                cancelled: false,
                from: kind,
                from_serial: loaded,
                fallback: false,
            });
            self.game_menu = Some(GameMenu::Working {
                role,
                step: LinkStep::Radio,
                since: self.now(),
            });
            return;
        }
        if serial == loaded {
            return self.start_link(
                LinkStarter::spawn(role.role(), link_port()),
                role.client_id(),
            );
        }
        if self.snapshot.as_ref().is_some_and(|s| !s.resume_trusted()) {
            return self.refuse();
        }
        self.link_reload = Some((stem.clone(), serial));
        self.reload = Some(Reload {
            stem,
            role,
            cancelled: false,
            from: self.link_hardware.other(),
            from_serial: loaded,
            fallback: false,
        });
        self.game_menu = Some(GameMenu::Working {
            role,
            step: LinkStep::Radio,
            since: self.now(),
        });
    }

    fn refuse_seated(&mut self) {
        self.close_game_menu();
        self.pending = None;
        let caught = self.seat();
        let cart = match &mut self.phase {
            Phase::Playing { cart } => Some(std::mem::take(cart)),
            Phase::Doze { cart } => {
                *cart = None;
                None
            }
            _ => None,
        };
        if let Some(cart) = cart {
            self.refuse_out(cart, caught);
        }
    }

    fn close_game_menu(&mut self) {
        if self.game_menu.is_some() || self.starting.is_some() {
            crate::link_log::debug(format!(
                "close game menu link_active={} starting={}",
                self.link_active(),
                self.starting.is_some()
            ));
        }
        self.game_menu = None;
        if let Some(mut starting) = self.starting.take() {
            starting.cancel();
        }
        if !self.link_active() {
            self.radio.ask(RadioJob::Cool);
        }
        let uncollected =
            self.link_reload.is_some() && self.reload.as_ref().is_some_and(|r| !r.fallback);
        if uncollected {
            self.link_reload = None;
            self.reload = None;
        } else if let Some(reload) = &mut self.reload {
            reload.cancelled = true;
        }
        if !self.link_active() {
            self.wifi_activity_finished();
        }
    }

    fn working_role(&self, client_id: u16) -> (LinkRow, Millis) {
        match self.game_menu {
            Some(GameMenu::Working { role, since, .. }) => (role, since),
            _ => (LinkRow::from_client_id(client_id), self.now()),
        }
    }

    fn poll_link(&mut self) {
        if self.power_menu.is_some() {
            return;
        }
        let Some(mut starting) = self.starting.take() else {
            return;
        };
        match &mut starting {
            LinkStarting::Pair { starter, client_id } => {
                let client_id = *client_id;
                match starter.poll() {
                    None => self.starting = Some(starting),
                    Some(LinkProgress::At(step)) => {
                        crate::link_log::debug(format!("progress step={step:?}"));
                        if let Some(GameMenu::Working { role, since, .. }) = self.game_menu {
                            self.game_menu = Some(GameMenu::Working { role, step, since });
                        }
                        self.starting = Some(starting);
                    }
                    Some(LinkProgress::Ready(link)) => {
                        crate::link_log::debug(format!(
                            "transport established client_id={client_id}"
                        ));
                        let host_ready = client_id == 0 && self.link_active();
                        let (role, worked) = self.working_role(client_id);
                        self.game_menu = Some(GameMenu::Linked {
                            role,
                            worked,
                            since: self.now(),
                            opened: false,
                        });
                        if host_ready {
                            self.link_reconnected();
                        } else {
                            self.begin_link(client_id);
                        }
                        self.link_transports.push((client_id, Box::new(link)));
                    }
                    Some(LinkProgress::Failed(LinkFail::Cancelled)) => {
                        crate::link_log::debug("progress cancelled");
                        // Cancelling the search must close the room too; leaving the
                        // link session alive makes ensure_host_waiting rebuild the
                        // hotspot and start another listener on the next frame.
                        self.end_link();
                        self.game_menu = None;
                    }
                    Some(LinkProgress::Failed(fail)) => {
                        crate::link_log::warn(format!(
                            "progress failed client_id={client_id} fail={fail:?}"
                        ));
                        if client_id == 0 && self.link_active() {
                            // The host did not see a joiner (or the listener hit a
                            // transient radio error).  The session is still open, so
                            // keep the host badge and arm the next listener instead of
                            // showing a dead "failed" page.
                            let (role, worked) = self.working_role(0);
                            self.game_menu = Some(GameMenu::Linked {
                                role,
                                worked,
                                since: self.now(),
                                opened: false,
                            });
                            self.ensure_host_waiting();
                            return;
                        }
                        let (role, worked) = self.working_role(client_id);
                        self.game_menu = Some(GameMenu::Failed {
                            role,
                            fail,
                            worked,
                            since: self.now(),
                        });
                    }
                }
            }
            LinkStarting::Room { starter, capacity } => {
                let capacity = *capacity;
                match starter.poll() {
                    None => self.starting = Some(starting),
                    Some(RoomProgress::At(step)) => {
                        crate::link_log::debug(format!("room progress step={step:?}"));
                        if let Some(GameMenu::Working { role, since, .. }) = self.game_menu {
                            self.game_menu = Some(GameMenu::Working { role, step, since });
                        }
                        self.starting = Some(starting);
                    }
                    Some(RoomProgress::Bound(_addr)) => {
                        self.starting = Some(starting);
                    }
                    Some(RoomProgress::Peer(seat, mut link)) => {
                        crate::link_log::debug(format!("room peer seat={seat}"));
                        if self.room_started {
                            link.send(
                                NETPACKET_RELIABLE,
                                &crate::cable::seat_packet(seat, LinkCapacity::Four.count()),
                            );
                            link.send(NETPACKET_RELIABLE, &crate::cable::room_end_packet());
                            self.starting = Some(starting);
                            return;
                        }
                        if !self.link_active() {
                            self.set_link_capacity(LinkCapacity::Four);
                            self.begin_link(0);
                        }
                        link.send(
                            NETPACKET_RELIABLE,
                            &crate::cable::seat_packet(seat, LinkCapacity::Four.count()),
                        );
                        self.room_peer_joined(seat, None);
                        self.link_transports.push((seat as u16, Box::new(link)));
                        self.show_room_panel();
                        self.game_menu = Some(GameMenu::Linked {
                            role: LinkRow::Host,
                            worked: self.now(),
                            since: self.now(),
                            opened: false,
                        });
                        let _ = capacity;
                        self.starting = Some(starting);
                    }
                    Some(RoomProgress::Failed(fail)) => {
                        crate::link_log::warn(format!("room host failed: {fail:?}"));
                        self.game_menu = Some(GameMenu::Failed {
                            role: LinkRow::Host,
                            fail,
                            worked: self.now(),
                            since: self.now(),
                        });
                    }
                }
            }
        }
    }

    fn write_core(&self, core: Core) {
        let (Some(root), Some(cart)) = (
            self.root.clone(),
            self.shelf().carts.get(self.shelf().index),
        ) else {
            return;
        };
        if let Err(e) = slot_store::write_selected_core(&root, &cart.stem, core) {
            eprintln!("slot: core: could not write selected_core.txt: {e}");
        }
    }

    fn begin_power_off(&mut self) {
        if self.powering_off {
            return;
        }
        self.remember_shelf();
        self.flush_playtime_now();
        self.cancel_shelf_sync();
        self.link_popup = None;
        if self.transfer.is_some() {
            self.finish_cart_transfer_close();
        }
        if self.link_active() {
            self.end_link();
        }
        self.close_game_menu();
        self.powering_off = true;
        self.act_at = self.now() + SHUTDOWN_SHOW_MS;
        self.set_led(LedState::Off);
    }

    pub fn on_battery(&mut self, b: Battery) {
        if b.percent > BATTERY_CRITICAL || self.powering_off {
            return;
        }
        if matches!(b.charge, Charge::Charging | Charge::Full) {
            return;
        }
        self.flush_resume();
        self.begin_power_off();
    }

    fn doze_expired(&self) -> bool {
        if self.link_active() {
            return false;
        }
        let (Phase::Doze { .. }, Some(_power)) = (&self.phase, &self.power) else {
            return false;
        };
        slot_store::cheats::lid_expired(self.state.lid_minutes, self.now().saturating_sub(self.dozed_at))
    }

    pub fn settle_saves(&mut self) {
        self.state_writer.flush();
        if let Some(h) = self.pending_save.take() {
            let _ = h.join();
        }
    }

    fn autosave(&mut self) {
        self.autosave_at = self.now() + AUTOSAVE_MS;
        self.settle_saves();
        let (Some(root), Some(snapshot), Some(cart)) = (&self.root, &self.snapshot, self.seated())
        else {
            return;
        };
        let Some(state) = snapshot.state() else {
            eprintln!("slot: autosave: the core gave up no state");
            return;
        };
        let (state, sav) = trusted_write(snapshot.as_ref(), state, "autosave");
        let state = self.resume_wanted(state);
        let thumb = snapshot.thumb();
        let (root, platform, core, cart) =
            (root.clone(), self.platform, self.core, cart.to_owned());
        let failing = self.card_failing.clone();
        let write = move || {
            let written = persist::flush_with_thumb(
                &root,
                platform,
                core,
                &cart,
                state.as_deref(),
                sav.as_deref(),
                thumb.as_deref(),
            );
            if let Err(e) = &written {
                eprintln!("slot: autosave: {e}");
            }
            failing.store(written.is_err(), Ordering::Relaxed);
        };
        match std::thread::Builder::new()
            .name("slot-autosave".into())
            .spawn(write)
        {
            Ok(h) => self.pending_save = Some(h),
            Err(e) => eprintln!("slot: autosave: no writer thread: {e}"),
        }
    }

    pub fn flush_resume(&mut self) {
        self.settle_saves();
        self.autosave_at = self.now() + AUTOSAVE_MS;
        let (Some(root), Some(snapshot), Some(cart)) = (&self.root, &self.snapshot, self.seated())
        else {
            return;
        };
        let Some(state) = snapshot.state() else {
            eprintln!("slot: flush: the core gave up no state");
            return;
        };
        let (state, sav) = trusted_write(snapshot.as_ref(), state, "flush");
        let state = self.resume_wanted(state);
        let thumb = snapshot.thumb();
        let written = persist::flush_with_thumb(
            root,
            self.platform,
            self.core,
            cart,
            state.as_deref(),
            sav.as_deref(),
            thumb.as_deref(),
        );
        if let Err(e) = &written {
            eprintln!("slot: flush: {e}");
        }
        self.card_failing.store(written.is_err(), Ordering::Relaxed);
    }

    fn ring(&self) -> Option<StateRing> {
        let (Some(root), Some(cart)) = (&self.root, self.seated()) else {
            return None;
        };
        Some(StateRing::new(root, self.platform, self.core, cart))
    }

    fn seated(&self) -> Option<&str> {
        match &self.phase {
            Phase::Playing { cart } | Phase::Polaroids { cart } => Some(cart),
            _ => None,
        }
    }

    fn entries(&self) -> Vec<StateEntry> {
        self.ring().and_then(|r| r.list().ok()).unwrap_or_default()
    }

    fn open_polaroids(&mut self) {
        if self.link_active() {
            return self.refuse();
        }
        let entries = self.entries();
        // An empty album still opens: it shows the local empty state.
        let Phase::Playing { cart } = &mut self.phase else {
            return;
        };
        let cart = std::mem::take(cart);
        let mut p = Polaroids::new(entries, self.language);
        p.set_undo(self.undo_label());
        self.polaroids = Some(p);
        self.phase = Phase::Polaroids { cart };
        self.push_hint_faces();
    }

    fn close_polaroids(&mut self) {
        let Phase::Polaroids { cart } = &mut self.phase else {
            return;
        };
        let cart = std::mem::take(cart);
        self.polaroids = None;
        self.phase = Phase::Playing { cart };
    }

    fn load_selected(&mut self) {
        if self.polaroids.as_ref().is_some_and(|p| p.is_empty()) {
            return;
        }
        let state = self
            .polaroids
            .as_ref()
            .and_then(|p| p.selected())
            .map(|e| e.state.clone());
        let refused = state.map(|state| self.load_file(&state)) == Some(false);
        if !refused {
            self.close_polaroids();
        }
    }

    fn delete_selected(&mut self) {
        let stamp = self
            .polaroids
            .as_ref()
            .and_then(|p| p.selected())
            .map(|e| e.stamp.clone());
        let (Some(stamp), Some(ring)) = (stamp, self.ring()) else {
            return;
        };
        if let Err(e) = ring.remove(&stamp) {
            eprintln!("slot: delete: {e}");
            return;
        }
        if self.undo_targets(&stamp) {
            self.pending = None;
        }
        let Some(p) = &mut self.polaroids else {
            return;
        };
        p.remove_selected();
        if p.is_empty() {
            self.close_polaroids();
        }
    }

    fn undo_targets(&self, stamp: &str) -> bool {
        match self.pending.as_ref() {
            Some((PendingUndo::Save { stamp: pending, .. }, _)) => pending == stamp,
            _ => false,
        }
    }

    fn load_newest(&mut self) {
        let Some(newest) = self.entries().first().map(|e| e.state.clone()) else {
            return self.refuse();
        };
        self.load_file(&newest);
    }

    pub fn load_file(&mut self, state: &Path) -> bool {
        if !self.may_load_state() {
            self.refuse();
            return false;
        }
        let Some(snapshot) = &self.snapshot else {
            return false;
        };
        let bytes = match std::fs::read(state) {
            Ok(bytes) => bytes,
            Err(e) => {
                eprintln!("slot: load: {e}");
                return false;
            }
        };
        let prior = snapshot.state();
        snapshot.load(bytes);
        self.hud.toast(Toast::StateLoaded, self.now());
        if let Some(prior) = prior {
            self.pending = Some((PendingUndo::Load { prior }, self.now()));
        }
        true
    }

    fn save_state(&mut self) {
        let (Some(ring), Some(snapshot)) = (self.ring(), &self.snapshot) else {
            return;
        };
        if !snapshot.resume_trusted() {
            eprintln!("slot: save: the core refused the resume it was given, not pushing a state");
            return self.refuse();
        }
        let Some(state) = snapshot.state() else {
            eprintln!("slot: save: the core gave up no state");
            return;
        };
        let thumb = snapshot.thumb().unwrap_or_default();
        let stamp = free_stamp(&ring, self.wall_secs());
        let evicted = doomed(&ring);
        if let Err(e) = ring.push(&state, &thumb, &stamp) {
            eprintln!("slot: save: {e}");
            return;
        }
        // Only tell the player it is saved once the ring can list it back.  A
        // toast that outlives a failed or misdirected write is worse than no
        // toast at all.
        let listed = ring
            .list()
            .map(|entries| entries.iter().any(|entry| entry.stamp == stamp))
            .unwrap_or(false);
        if !listed {
            eprintln!(
                "slot: save: wrote {stamp} but the ring does not list it ({} bytes -> {})",
                state.len(),
                ring.dir().display()
            );
            self.refuse();
            return;
        }
        eprintln!(
            "slot: save: {} bytes as {stamp} -> {}",
            state.len(),
            ring.dir().display()
        );
        self.hud.toast(Toast::StateSaved, self.now());
        self.pending = Some((PendingUndo::Save { stamp, evicted }, self.now()));
    }

    pub fn undo_available(&self, now: Millis) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|(_, at)| now.saturating_sub(*at) <= UNDO_GRACE_MS)
    }

    pub fn undo_label(&self) -> Option<&'static str> {
        let lang = self.language;
        if !self.undo_available(self.now()) {
            return None;
        }
        match self.pending.as_ref()?.0 {
            PendingUndo::Save { .. } => Some(slot_i18n::t(lang, "device.app.cheats.undo_save")),
            PendingUndo::Load { .. } => Some(slot_i18n::t(lang, "device.app.cheats.undo_load")),
        }
    }

    pub fn set_legend_faces(&mut self, faces: Vec<TexId>) {
        self.legend_faces = faces;
        self.push_hint_faces();
    }

    pub fn set_undo_face(&mut self, face: Option<TexId>) {
        self.undo_face = face;
        self.push_hint_faces();
    }

    fn push_hint_faces(&mut self) {
        let mut faces = self.legend_faces.clone();
        faces.extend(self.undo_face);
        if let Some(p) = &mut self.polaroids {
            p.set_hint_faces(faces);
        }
    }

    pub fn set_icon_faces(&mut self, faces: Vec<TexId>) {
        self.hud.set_icons(faces);
    }

    pub fn set_toast_faces(&mut self, faces: Vec<TexId>) {
        self.hud.set_toasts(faces);
    }

    pub fn set_hud_panel_face(&mut self, tex: TexId) {
        self.hud.set_panel(tex);
    }

    /// The four control-bar labels and the 0..=100 value faces.
    pub fn set_hud_labels(&mut self, labels: Vec<(TexId, u32, u32)>) {
        self.hud.set_labels(labels);
    }

    pub fn set_hud_value_faces(&mut self, values: Vec<(TexId, u32, u32)>) {
        self.hud.set_value_faces(values);
    }

    pub fn set_hud_alarm_face(&mut self, tex: TexId) {
        self.hud.set_alarm_face(tex);
    }

    pub fn toast(&self) -> Option<Toast> {
        self.hud.said(self.now())
    }

    /// A cart asked for a core that is no longer on the card (for example an
    /// extension pack removed from the Web page); the launch fell back.
    pub(crate) fn note_missing_core(&mut self) {
        self.hud.toast(Toast::CoreMissing, self.now());
    }

    pub fn card_alarm(&self) -> bool {
        self.hud.alarmed()
    }

    pub fn undo(&mut self, now: Millis) {
        if !self.undo_available(now) {
            self.pending = None;
            return;
        }
        if matches!(&self.pending, Some((PendingUndo::Load { .. }, _))) && !self.may_load_state() {
            return self.refuse();
        }
        let Some((what, _)) = self.pending.take() else {
            return;
        };
        match what {
            PendingUndo::Save { stamp, evicted } => self.undo_save(&stamp, evicted),
            PendingUndo::Load { prior } => {
                if let Some(snapshot) = &self.snapshot {
                    snapshot.load(prior);
                }
            }
        }
        self.close_polaroids();
    }

    fn undo_save(&self, stamp: &str, evicted: Option<(String, Vec<u8>, Vec<u8>)>) {
        let Some(ring) = self.ring() else {
            return;
        };
        if let Err(e) = ring.remove(stamp) {
            eprintln!("slot: undo: {e}");
            return;
        }
        let Some((stamp, state, thumb)) = evicted else {
            return;
        };
        if let Err(e) = ring.push(&state, &thumb, &stamp) {
            eprintln!("slot: undo: {e}");
        }
    }

    pub fn polaroid_entries(&self) -> &[StateEntry] {
        match &self.polaroids {
            Some(p) => &p.entries,
            None => &[],
        }
    }

    pub fn set_polaroid_faces(&mut self, faces: Vec<TexId>) {
        if let Some(p) = &mut self.polaroids {
            p.set_faces(faces);
        }
    }

    pub fn polaroid_stamp(&self) -> Option<&str> {
        self.polaroids
            .as_ref()
            .and_then(|p| p.selected())
            .map(|e| e.stamp.as_str())
    }

    pub fn polaroid_title(&self, now: &str) -> String {
        self.polaroids
            .as_ref()
            .map_or_else(String::new, |p| p.title(now))
    }

    pub fn set_polaroid_title_face(&mut self, face: TexId) {
        if let Some(p) = &mut self.polaroids {
            p.set_title_face(Some(face));
        }
    }
}

/// One conflict line in the project-book format:
/// `云端 v7 · RG34XX-A · 10-22 21:03 · 1 个文件`.
fn version_info_line(side: &str, info: &VersionInfo, lang: Language) -> String {
    let mut parts = Vec::new();
    if let Some(version) = info.version {
        parts.push(format!("v{version}"));
    }
    if let Some(device) = &info.device {
        if !device.is_empty() {
            parts.push(device.clone());
        }
    }
    if let Some(updated) = &info.updated {
        let stamp = short_stamp(updated);
        if !stamp.is_empty() {
            parts.push(stamp);
        }
    }
    if let Some(files) = info.files {
        let files = files.to_string();
        parts.push(slot_i18n::t_args(
            lang,
            "device.app.sync.file_count",
            &[("files", files.as_str())],
        ));
    }
    if parts.is_empty() {
        slot_i18n::t(lang, "device.app.sync.side_unknown").to_string()
    } else {
        format!("{side} {}", parts.join(" · "))
    }
}

/// `2026-10-20T10:00:00Z` → `10-20 10:00` (the device shows local time strings
/// only; the CLI stamps are already the reader's timezone).
fn short_stamp(stamp: &str) -> String {
    let stamp = stamp.trim();
    let Some((date, time)) = stamp.split_once('T') else {
        return stamp.to_string();
    };
    let mut fields = date.split('-');
    let (Some(_year), Some(month), Some(day)) = (fields.next(), fields.next(), fields.next()) else {
        return stamp.to_string();
    };
    let hhmm = time.get(0..5).unwrap_or(time);
    format!("{month}-{day} {hhmm}")
}

/// The success banner for one or two units (appendix A:
/// `已同步：即时 v13 / 电池 v9`).
fn success_text(outcome: &SyncOutcome, lang: Language) -> String {
    let mut parts = Vec::new();
    for kind in UnitKind::ALL {
        if let Some(unit) = outcome.unit(kind) {
            if matches!(unit.result, Some(SyncResult::Ok | SyncResult::Noop)) {
                if let Some(version) = unit.version {
                    parts.push(format!("{} v{version}", unit_short(lang, kind)));
                }
            }
        }
    }
    if parts.is_empty() {
        outcome.banner_text()
    } else {
        let items = parts.join(" / ");
        slot_i18n::t_args(
            lang,
            "device.app.sync.done_items",
            &[("items", items.as_str())],
        )
    }
}

/// `即时存档已同步，电池存档失败：<原因>` (appendix A).  Falls back to the
/// CLI's own detail when the two unit results are not both available.
fn partial_text(outcome: &SyncOutcome, lang: Language) -> String {
    let ok = UnitKind::ALL
        .into_iter()
        .find(|kind| matches!(outcome.unit_result(*kind), Some(SyncResult::Ok | SyncResult::Noop)));
    let failed = UnitKind::ALL.into_iter().find(|kind| {
        outcome.unit(*kind).is_some()
            && !matches!(
                outcome.unit_result(*kind),
                Some(SyncResult::Ok | SyncResult::Noop)
            )
    });
    match (ok, failed) {
        (Some(ok), Some(failed)) => {
            let reason = outcome
                .unit(failed)
                .and_then(|unit| unit.error.as_deref())
                .map(|error| unit_error_text(error, lang))
                .or_else(|| outcome.detail.clone())
                .unwrap_or_else(|| slot_i18n::t(lang, "device.app.common.unknown_reason").to_string());
            slot_i18n::t_args(
                lang,
                "device.app.sync.result",
                &[
                    ("ok", unit_label(lang, ok)),
                    ("failed", unit_label(lang, failed)),
                    ("reason", reason.as_str()),
                ],
            )
        }
        _ => outcome
            .detail
            .clone()
            .unwrap_or_else(|| outcome.banner_text()),
    }
}

fn unit_label(lang: Language, kind: UnitKind) -> &'static str {
    match kind {
        UnitKind::State => slot_i18n::t(lang, "device.app.sync.unit_state"),
        UnitKind::Sav => slot_i18n::t(lang, "device.app.sync.unit_sav"),
    }
}

fn unit_short(lang: Language, kind: UnitKind) -> &'static str {
    match kind {
        UnitKind::State => slot_i18n::t(lang, "device.app.sync.unit_state_short"),
        UnitKind::Sav => slot_i18n::t(lang, "device.app.sync.unit_sav_short"),
    }
}

/// A readable failure line for the conflict page.
fn failure_text(outcome: &SyncOutcome, lang: Language) -> String {
    outcome
        .detail
        .clone()
        .or_else(|| outcome.error_line().map(str::to_string))
        .unwrap_or_else(|| slot_i18n::t(lang, "device.app.sync.failed").to_string())
}

/// Chinese wording for a per-unit `LINKSLOT_*_ERROR` category.
fn unit_error_text(error: &str, lang: Language) -> String {
    match error {
        "net" => slot_i18n::t(lang, "device.app.sync.offline").to_string(),
        "auth" => slot_i18n::t(lang, "device.app.error.auth").to_string(),
        "cert" => slot_i18n::t(lang, "device.app.error.certificate").to_string(),
        "clock" => slot_i18n::t(lang, "device.app.error.clock").to_string(),
        "server" => slot_i18n::t(lang, "device.app.error.server").to_string(),
        "config" => slot_i18n::t(lang, "device.app.error.config").to_string(),
        "fs" => slot_i18n::t(lang, "device.app.error.card_io").to_string(),
        "verify" => slot_i18n::t(lang, "device.app.error.checksum").to_string(),
        "timeout" => slot_i18n::t(lang, "device.app.sync.timeout").to_string(),
        "busy" => slot_i18n::t(lang, "device.app.error.busy").to_string(),
        "changed-since" => slot_i18n::t(lang, "device.app.error.cloud_moved").to_string(),
        other => other.to_string(),
    }
}

fn keyboard_push(kb: &mut KeyboardState, c: char, lang: Language) {
    if c.is_control() {
        return;
    }
    match &kb.purpose {
        KeyboardPurpose::WifiSsid => {
            if kb.text.len() + c.len_utf8() > 32 {
                kb.error = Some(slot_i18n::t(lang, "device.app.wifi.ssid_max").into());
                return;
            }
        }
        KeyboardPurpose::WifiPassword { .. } => {
            if kb.text.chars().count() >= 64 {
                kb.error = Some(slot_i18n::t(lang, "device.app.wifi.password_long").into());
                return;
            }
        }
        KeyboardPurpose::GameSearch => {
            search_push(kb, c);
            return;
        }
    }
    kb.text.push(c);
    kb.error = None;
}



fn search_push(kb: &mut KeyboardState, c: char) {
    if kb.composition.chars().count() >= 64 {
        return;
    }
    if c.is_ascii_alphanumeric() || c == ' ' {
        kb.composition.push(c.to_ascii_lowercase());
        kb.error = None;
        kb.candidate_page = 0;
        kb.candidate_focus = false;
    }
}

fn search_backspace(kb: &mut KeyboardState) {
    if !kb.composition.is_empty() {
        kb.composition.pop();
    } else {
        kb.text.pop();
    }
    kb.candidate_page = 0;
    kb.candidate_focus = false;
    kb.error = None;
}

fn refresh_search_candidates(
    kb: &mut KeyboardState,
    index: &crate::game_search::GameSearchIndex,
    lang: Language,
) {
    if kb.composition.is_empty() {
        kb.candidates.clear();
        kb.candidate_page = 0;
        kb.candidate_pages = 1;
        kb.candidate_selected = 0;
        kb.candidate_focus = false;
        kb.set_bar(KeyboardBar::Search, lang);
        return;
    }
    let page = index.candidates(&kb.composition, kb.candidate_page, 8);
    kb.candidates = page.items;
    kb.candidate_page = page.page;
    kb.candidate_pages = page.pages;
    kb.candidate_selected = kb.candidate_selected.min(kb.candidates.len().saturating_sub(1));
    kb.error = None;
}

fn commit_search_candidate(kb: &mut KeyboardState, lang: Language) {
    let Some(candidate) = kb.candidates.get(kb.candidate_selected).cloned() else {
        return;
    };
    kb.text.push_str(&candidate);
    kb.composition.clear();
    kb.candidates.clear();
    kb.candidate_page = 0;
    kb.candidate_pages = 1;
    kb.candidate_selected = 0;
    kb.candidate_focus = false;
    kb.error = None;
    kb.set_bar(KeyboardBar::Search, lang);
}

fn keep_search_result_visible(results: &mut SearchResults) {
    if results.selected < results.offset {
        results.offset = results.selected;
    }
    if results.selected >= results.offset + SEARCH_ROWS {
        results.offset = results.selected + 1 - SEARCH_ROWS;
    }
}

/// Human byte size for the transfer docket.
fn transfer_size_text(bytes: u64) -> String {
    if bytes >= 1_000_000 {
        format!("{:.1} MB", bytes as f64 / 1_000_000.0)
    } else if bytes >= 1_000 {
        format!("{} KB", (bytes as f64 / 1_000.0).round() as u64)
    } else {
        format!("{bytes} B")
    }
}

/// Which of the five stage-rail nodes is live.
fn sync_stage_step(stage: Option<SyncStage>) -> Option<u8> {
    match stage {
        Some(SyncStage::Net) => Some(1),
        Some(SyncStage::Connect) => Some(2),
        Some(SyncStage::Upload | SyncStage::Download) => Some(3),
        Some(SyncStage::Verify) => Some(4),
        Some(SyncStage::Commit) => Some(5),
        _ => None,
    }
}

fn trusted_write(
    snapshot: &dyn Snapshot,
    state: Vec<u8>,
    verb: &str,
) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    let state = if snapshot.resume_trusted() {
        Some(state)
    } else {
        eprintln!(
            "slot: {verb}: the core refused the resume it was given, not overwriting the saved one"
        );
        None
    };
    let sav = snapshot.save_ram();
    let sav = if snapshot.save_ram_trusted() {
        sav
    } else {
        if sav.is_some() {
            eprintln!(
                "slot: {verb}: the core refused the save ram it was given, not overwriting the saved one"
            );
        }
        None
    };
    (state, sav)
}

fn up(level: u8, step: u8, max: u8) -> u8 {
    level.saturating_add(step).min(max)
}

fn saved_wifi_rows(saved: &[crate::linkcfg::SavedWifi]) -> Vec<slot_ui::network::WifiEntry> {
    saved
        .iter()
        .map(|network| slot_ui::network::WifiEntry {
            ssid: network.ssid.clone(),
            signal: 0,
            secured: network.password_set,
            saved: true,
        })
        .collect()
}

fn merge_saved_wifi_rows(
    saved: &[crate::linkcfg::SavedWifi],
    scanned: Vec<slot_ui::network::WifiEntry>,
) -> Vec<slot_ui::network::WifiEntry> {
    let mut rows = saved_wifi_rows(saved);
    for row in scanned {
        if let Some(existing) = rows.iter_mut().find(|saved| saved.ssid == row.ssid) {
            existing.signal = row.signal;
            existing.secured = row.secured;
            existing.saved = true;
        } else {
            rows.push(row);
        }
    }
    rows
}

fn btn_device(btn: Btn) -> Option<Device> {
    Some(match btn {
        Btn::Up => Device::Up,
        Btn::Down => Device::Down,
        Btn::Left => Device::Left,
        Btn::Right => Device::Right,
        Btn::A => Device::A,
        Btn::B => Device::B,
        Btn::X => Device::X,
        Btn::Y => Device::Y,
        Btn::L1 => Device::L1,
        Btn::R1 => Device::R1,
        Btn::L2 => Device::L2,
        Btn::R2 => Device::R2,
        Btn::Select => Device::Select,
        Btn::Start => Device::Start,
        _ => return None,
    })
}

/// Every mask for one machine, by file name, sorted the way a person expects
/// (case-insensitive): `Overlay/FC/FC01.png`, `Overlay/GB/GB01.png`, ...
fn scan_masks(root: &std::path::Path, directory: &str) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(root.join("Overlay").join(directory)) else {
        return Vec::new();
    };
    let mut masks: Vec<String> = entries
        .flatten()
        .filter(|entry| entry.path().is_file())
        .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
        .filter(|name| name.to_ascii_lowercase().ends_with(".png"))
        .collect();
    masks.sort_by_key(|name| name.to_ascii_lowercase());
    masks
}

/// Resolve the saved file name against the files currently on the card. The
/// legacy empty value means "on" and selects the first file.
fn resolve_mask_index(files: &[String], saved: Option<&str>) -> usize {
    match saved {
        None => 0,
        Some(name) if name.is_empty() => {
            if files.is_empty() {
                0
            } else {
                1
            }
        }
        Some(name) => files
            .iter()
            .position(|file| file.eq_ignore_ascii_case(name))
            .map_or(0, |at| at + 1),
    }
}
fn app_device_btn(device: Device) -> Btn {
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

fn shader_value(shader: Shader) -> QuickValue {    match shader {
        Shader::Off => QuickValue::Off,
        Shader::Lcd3x => QuickValue::Lcd3x,
        Shader::Grid => QuickValue::Grid,
        Shader::Dot => QuickValue::Dot,
        Shader::Simpletex => QuickValue::Simpletex,
        Shader::FourPass => QuickValue::FourPass,
    }
}

fn sync_mode_value(mode: linkcfg::SyncMode) -> QuickValue {
    match mode {
        linkcfg::SyncMode::All => QuickValue::SyncAll,
        linkcfg::SyncMode::State => QuickValue::SyncState,
        linkcfg::SyncMode::Sav => QuickValue::SyncSav,
    }
}

fn ff_next(from: u8, right: bool) -> u8 {
    let n = FF_SPEEDS.len();
    let at = FF_SPEEDS.iter().position(|&v| v == from).unwrap_or(0);
    FF_SPEEDS[if right {
        (at + 1) % n
    } else {
        (at + n - 1) % n
    }]
}

fn clock_screen(utc: i64, offset_min: i16, from_menu: bool) -> Phase {
    let mut picker = ClockPicker::local(utc, offset_min);
    if !from_menu {
        picker = picker.without_offset();
    }
    Phase::SetClock {
        picker,
        seed: utc - utc.rem_euclid(60),
        from_menu,
    }
}

fn decode_guide_text(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        // Guides made on Chinese Windows are commonly GBK.  GBK is a
        // superset of GB2312 and the decoder is lossy only for invalid bytes.
        Err(_) => encoding_rs::GBK.decode(bytes).0.into_owned(),
    };
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\0', "")
}

fn system_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn doomed(ring: &StateRing) -> Option<(String, Vec<u8>, Vec<u8>)> {
    let entries = ring.list().ok()?;
    let oldest = entries.get(RING_MAX - 1)?;
    let (state, thumb) = ring.read(&oldest.stamp).ok()?;
    Some((oldest.stamp.clone(), state, thumb))
}

fn free_stamp(ring: &StateRing, now: i64) -> String {
    let taken: Vec<String> = ring
        .list()
        .map(|l| l.into_iter().map(|e| e.stamp).collect())
        .unwrap_or_default();
    let mut secs = now;
    let mut stamp = format_stamp(secs);
    while taken.contains(&stamp) {
        secs += 1;
        stamp = format_stamp(secs);
    }
    stamp
}

fn switch_colour(c: [u8; 4]) -> [f32; 4] {
    [
        c[0] as f32 / 255.0,
        c[1] as f32 / 255.0,
        c[2] as f32 / 255.0,
        c[3] as f32 / 255.0,
    ]
}

#[cfg(test)]
mod web_refresh_tests {
    use super::*;

    #[test]
    fn gbk_guides_are_decoded_before_wrapping() {
        let (bytes, _, _) = encoding_rs::GBK.encode("中文攻略");
        assert_eq!(decode_guide_text(&bytes), "中文攻略");
    }

    fn txt_guide(root: &Path) {
        std::fs::create_dir_all(root.join("Games/GBA")).unwrap();
        std::fs::create_dir_all(root.join("Guides/GBA")).unwrap();
        std::fs::write(root.join("Games/GBA/Game.gba"), b"rom").unwrap();
        std::fs::write(
            root.join("Guides/GBA/Game.txt"),
            (0..40)
                .map(|line| format!("攻略第 {line} 行\n"))
                .collect::<String>(),
        )
        .unwrap();
    }

    fn playing_app(root: &Path) -> App {
        let carts = slot_store::scan_quiet(root).unwrap();
        let mut app = App::new(carts);
        app.root = Some(root.to_path_buf());
        app.state.cart = Some("Game".to_string());
        app.state.cart_platform = Some(Platform::Gba);
        app.phase = Phase::Playing {
            cart: "Game".to_string(),
        };
        app
    }

    #[test]
    fn a_txt_guide_scrolls_by_line_and_turns_by_screen() {
        let dir = tempfile::tempdir().unwrap();
        txt_guide(dir.path());
        let mut app = playing_app(dir.path());

        app.open_guide();
        let frame = app.guide_frame().expect("guide opened");
        assert_eq!(frame.lines.len(), slot_ui::guide::visible_lines());
        assert_eq!((frame.scroll, frame.page, frame.section), (0, 0, 0));
        assert!(frame.max_scroll > 0, "the fixture is too short to scroll");

        app.guide_input(Action::GbaDown(Btn::Down));
        assert_eq!(app.guide_frame().unwrap().scroll, 1, "Down did not move a line");
        app.guide_input(Action::GbaDown(Btn::Up));
        assert_eq!(app.guide_frame().unwrap().scroll, 0, "Up did not move a line");
        app.guide_input(Action::GbaDown(Btn::L1));
        assert_eq!(app.guide_frame().unwrap().scroll, 0, "L left the first screen");
        app.guide_input(Action::GbaDown(Btn::R1));
        assert_eq!(
            app.guide_frame().unwrap().scroll,
            slot_ui::guide::visible_lines(),
            "R did not turn a whole screen"
        );
        app.guide_input(Action::GbaDown(Btn::A));
        assert_eq!(
            app.guide_frame().unwrap().scroll,
            slot_ui::guide::visible_lines(),
            "A must not turn pages any more"
        );
        app.guide_input(Action::GbaDown(Btn::Start));
        assert_eq!(app.guide_frame().unwrap().scroll, 0, "Start did not rewind");

        app.guide_input(Action::GbaDown(Btn::B));
        assert!(!app.guide_open());
        assert_eq!(app.utility, Some((0, 0)));
    }

    #[test]
    fn holding_a_dpad_key_keeps_scrolling() {
        let dir = tempfile::tempdir().unwrap();
        txt_guide(dir.path());
        let mut app = playing_app(dir.path());
        app.open_guide();

        app.apply_at(Action::GbaDown(Btn::Down), 1_000);
        assert_eq!(app.guide_frame().unwrap().scroll, 1);
        app.tick_ms(1_300);
        assert_eq!(
            app.guide_frame().unwrap().scroll,
            1,
            "the repeat fired before its delay"
        );
        app.tick_ms(1_400);
        assert_eq!(app.guide_frame().unwrap().scroll, 2);
        app.tick_ms(1_600);
        assert_eq!(app.guide_frame().unwrap().scroll, 3);

        app.apply_at(Action::GbaUp(Btn::Down), 1_610);
        app.tick_ms(2_500);
        assert_eq!(
            app.guide_frame().unwrap().scroll,
            3,
            "the repeat outlived the release"
        );
    }

    #[test]
    fn the_guide_bookmark_remembers_the_line_and_the_old_page_number() {
        let dir = tempfile::tempdir().unwrap();
        txt_guide(dir.path());
        let mut app = playing_app(dir.path());

        app.open_guide();
        app.guide_input(Action::GbaDown(Btn::Down));
        app.guide_input(Action::GbaDown(Btn::Down));
        app.guide_input(Action::GbaDown(Btn::B));

        app.open_guide();
        let resumed = app.guide_frame().expect("guide reopened");
        assert_eq!((resumed.page, resumed.scroll), (0, 2), "the line was lost");

        // A bookmark from the fixed-page reader is still a page number.
        let root = dir.path();
        let carts = slot_store::scan_quiet(root).unwrap();
        let cart = &carts[0];
        slot_store::cart_meta::update(root, cart, |meta| {
            meta.extra
                .insert(GUIDE_PAGE_KEY.to_string(), serde_json::json!(1));
        })
        .unwrap();
        app.open_guide();
        let resumed = app.guide_frame().expect("guide reopened at the old page");
        assert_eq!(
            resumed.scroll,
            slot_ui::guide::visible_lines(),
            "an old page number did not land on that screen"
        );
    }

    #[test]
    fn an_epub_guide_opens_through_the_same_reader() {
        use std::io::{Cursor, Write};

        let body = (0..40)
            .map(|line| format!("<p>第一章第 {line} 段</p>"))
            .collect::<String>();
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        for (name, data) in [
            (
                "META-INF/container.xml",
                r#"<?xml version="1.0"?><container><rootfiles><rootfile full-path="OEBPS/content.opf"/></rootfiles></container>"#.to_string(),
            ),
            (
                "OEBPS/content.opf",
                r#"<?xml version="1.0"?><package><manifest><item id="one" href="chapter.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="one"/></spine></package>"#.to_string(),
            ),
            (
                "OEBPS/chapter.xhtml",
                format!("<html><body><h1>第一章</h1>{body}<img src=\"pic.png\" /></body></html>"),
            ),
        ] {
            zip.start_file(name, options).unwrap();
            zip.write_all(data.as_bytes()).unwrap();
        }
        zip.start_file("OEBPS/pic.png", options).unwrap();
        zip.write_all(include_bytes!("../../slot-ui/assets/lettering_gba.png"))
            .unwrap();
        let epub = zip.finish().unwrap().into_inner();

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("Games/GBA")).unwrap();
        std::fs::create_dir_all(root.join("Guides/GBA")).unwrap();
        std::fs::write(root.join("Games/GBA/Game.gba"), b"rom").unwrap();
        std::fs::write(root.join("Guides/GBA/Game.epub"), epub).unwrap();
        let carts = slot_store::scan_quiet(root).unwrap();
        let mut app = App::new(carts);
        app.root = Some(root.to_path_buf());
        app.state.cart = Some("Game".to_string());
        app.state.cart_platform = Some(Platform::Gba);
        app.phase = Phase::Playing {
            cart: "Game".to_string(),
        };

        app.open_guide();
        let frame = app.guide_frame().expect("EPUB guide opened");
        assert!(frame.lines.iter().any(|line| line.contains("第一章")));
        assert_eq!(frame.page, 0);
        assert!(frame.pages > 1, "the EPUB has no second screen: {}", frame.pages);
        let mut found_image = false;
        for _ in 0..=frame.pages {
            if app.guide_frame().is_some_and(|frame| frame.image.is_some()) {
                found_image = true;
                break;
            }
            app.guide_input(Action::GbaDown(Btn::R1));
        }
        assert!(found_image, "EPUB image page was not built");
    }

    #[test]
    fn a_web_cover_reaches_every_shelf_copy_of_the_cart() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("Games/GBA")).unwrap();
        let rom = root.join("Games/GBA/宝可梦.gba");
        std::fs::write(&rom, b"rom").unwrap();
        let carts = slot_store::scan_quiet(root).unwrap();
        let mut app = App::new(carts);
        app.root = Some(root.to_path_buf());
        assert!(app
            .shelves
            .iter()
            .flat_map(|(_, shelf)| shelf.carts.iter())
            .all(|cart| cart.label.is_none()));

        std::fs::create_dir_all(root.join("Labels/GBA")).unwrap();
        let label = root.join("Labels/GBA/宝可梦.png");
        std::fs::write(&label, b"new label").unwrap();
        app.refresh_library_after_web();

        let copies: Vec<_> = app
            .shelves
            .iter()
            .flat_map(|(_, shelf)| shelf.carts.iter())
            .filter(|cart| cart.rom == rom)
            .collect();
        assert!(!copies.is_empty());
        for cart in copies {
            assert_eq!(cart.label.as_deref(), Some(label.as_path()));
        }
        assert_eq!(app.face_generation, 1);
    }
}

#[cfg(test)]
mod sync_stage_tests {
    use super::*;

    /// The sync stage slot is GBA-shaped; every cartridge has to keep its own
    /// aspect inside it, or an FC cassette looks stretched.
    #[test]
    fn every_cartridge_keeps_its_own_shape_on_the_sync_stage() {
        for (platform, aspect) in [
            (Platform::Gba, 360.0 / 202.0),
            (Platform::Gb, 240.0 / 276.0),
            (Platform::Gbc, 240.0 / 276.0),
            (Platform::Fc, 360.0 / 299.0),
        ] {
            let (x, y, w, h) = App::sync_stage_cart(aspect);
            assert!(
                (w / h - aspect).abs() < 0.01,
                "{platform:?} cart aspect on the sync stage is {}",
                w / h
            );
            assert!(
                (y + h - 290.0).abs() < 0.5,
                "{platform:?} cart foot left the dock"
            );
            assert!(
                x >= 102.0 && x + w <= 102.0 + 196.0 + 0.5,
                "{platform:?} cart left its stage box"
            );
        }
    }

    #[test]
    fn the_stage_rail_follows_the_cli_stage() {
        assert_eq!(sync_stage_step(None), None);
        assert_eq!(sync_stage_step(Some(SyncStage::Net)), Some(1));
        assert_eq!(sync_stage_step(Some(SyncStage::Connect)), Some(2));
        assert_eq!(sync_stage_step(Some(SyncStage::Upload)), Some(3));
        assert_eq!(sync_stage_step(Some(SyncStage::Download)), Some(3));
        assert_eq!(sync_stage_step(Some(SyncStage::Verify)), Some(4));
        assert_eq!(sync_stage_step(Some(SyncStage::Commit)), Some(5));
    }
}

#[cfg(test)]
mod power_curve_tests {
    /// The shared power-on curve: the picture starts over-bright and settles
    /// exactly on the canvas.
    #[test]
    fn the_flash_settles_before_the_window_is_full() {
        assert!(slot_gfx::screen_brightness(0.0) > 1.4);
        assert_eq!(slot_gfx::screen_brightness(1.0), 1.0);
    }
}

#[cfg(test)]
mod clock_sync_tests {
    use super::*;

    #[test]
    fn a_detected_zone_fills_an_unset_timezone() {
        assert_eq!(
            network_clock_offset(false, false, Some(-300), 480),
            -300
        );
    }

    #[test]
    fn an_explicit_timezone_is_not_overwritten_by_default() {
        assert_eq!(
            network_clock_offset(true, false, Some(-300), 480),
            480
        );
    }

    #[test]
    fn the_force_switch_overrides_an_explicit_timezone() {
        assert_eq!(
            network_clock_offset(true, true, Some(60), 480),
            60
        );
    }

    #[test]
    fn a_failed_zone_lookup_keeps_the_beijing_default_for_unset() {
        assert_eq!(
            network_clock_offset(false, false, None, 0),
            DEFAULT_UTC_OFFSET_MIN
        );
    }
}

/// The 系统 → 语言 row and the file behind it.
#[cfg(test)]
mod language_tests {
    use super::*;

    fn app_at(root: &Path) -> App {
        std::fs::create_dir_all(root.join("Games/GBA")).unwrap();
        let carts = slot_store::scan_quiet(root).unwrap();
        let mut app = App::new(carts);
        app.root = Some(root.to_path_buf());
        app
    }

    #[test]
    fn the_language_row_switches_wraps_and_writes_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_at(dir.path());
        assert_eq!(app.language(), Language::ZhCn);
        assert_eq!(
            app.quick_value(QuickRow::Language),
            Some(QuickValue::LanguageZh)
        );

        app.change_setting(QuickRow::Language, true);
        assert_eq!(app.language(), Language::EnUs);
        assert_eq!(
            app.quick_value(QuickRow::Language),
            Some(QuickValue::LanguageEn)
        );
        assert_eq!(slot_store::read_language(dir.path()), Language::EnUs);

        // Right again wraps to the other language rather than sticking.
        app.change_setting(QuickRow::Language, true);
        assert_eq!(app.language(), Language::ZhCn);
        assert_eq!(slot_store::read_language(dir.path()), Language::ZhCn);

        app.change_setting(QuickRow::Language, false);
        assert_eq!(app.language(), Language::EnUs);
    }

    #[test]
    fn the_switch_is_announced_in_the_new_language() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_at(dir.path());
        app.change_setting(QuickRow::Language, true);
        let (title, detail, _) = app.notice_view().expect("a notice confirms the change");
        assert_eq!(title, "Language");
        assert_eq!(detail, "Switched to English");
    }

    #[test]
    fn a_read_only_card_keeps_the_choice_in_memory_and_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_at(dir.path());
        // A *directory* where the language file belongs makes the write fail.
        std::fs::create_dir_all(dir.path().join("linkSlot/Config/language.txt")).unwrap();

        app.change_setting(QuickRow::Language, true);
        assert_eq!(app.language(), Language::EnUs, "the menu still switches");
        assert_eq!(
            slot_store::read_language(dir.path()),
            Language::ZhCn,
            "nothing reached the card, so the next boot is Chinese again"
        );
        let (_, detail, _) = app.notice_view().expect("a notice explains it");
        assert!(detail.contains("Not saved"), "{detail}");
    }

    #[test]
    fn a_language_written_by_the_web_page_is_picked_up_without_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_at(dir.path());
        assert_eq!(app.language(), Language::ZhCn);

        slot_store::write_language(dir.path(), Language::EnUs).unwrap();
        assert_eq!(app.language(), Language::ZhCn, "the device has not looked yet");

        app.clock = 5_000.0;
        app.poll_language_file();
        assert_eq!(app.language(), Language::EnUs);

        // A second poll with no further change must not thrash.
        app.clock = 6_000.0;
        app.poll_language_file();
        assert_eq!(app.language(), Language::EnUs);
    }

    #[test]
    fn the_poll_is_throttled_to_once_a_second() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_at(dir.path());
        slot_store::write_language(dir.path(), Language::EnUs).unwrap();
        app.clock = 5_000.0;
        app.poll_language_file();
        assert_eq!(app.language(), Language::EnUs);

        // Back to Chinese on the card, but the poll refuses to look yet.
        slot_store::write_language(dir.path(), Language::ZhCn).unwrap();
        app.clock = 5_500.0;
        app.poll_language_file();
        assert_eq!(app.language(), Language::EnUs, "under a second: no look");
        app.clock = 6_000.0;
        app.poll_language_file();
        assert_eq!(app.language(), Language::ZhCn, "a second later: reloaded");
    }

    #[test]
    fn an_edit_that_keeps_the_timestamp_is_still_picked_up() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_at(dir.path());
        let path = dir.path().join("linkSlot/Config/language.txt");
        slot_store::write_language(dir.path(), Language::EnUs).unwrap();
        app.clock = 5_000.0;
        app.poll_language_file();
        assert_eq!(app.language(), Language::EnUs);

        // Rewrite the content and put the old stamp back.  This is exactly what
        // an exFAT/FAT32 card does when two writes land inside one tick, and it
        // is why the poll compares the code instead of the mtime.
        let stamp = std::fs::metadata(&path).unwrap().modified().unwrap();
        slot_store::write_language(dir.path(), Language::ZhCn).unwrap();
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(stamp).unwrap();
        drop(file);
        assert_eq!(
            std::fs::metadata(&path).unwrap().modified().unwrap(),
            stamp,
            "the test needs the timestamp to actually stay put"
        );

        app.clock = 6_000.0;
        app.poll_language_file();
        assert_eq!(
            app.language(),
            Language::ZhCn,
            "a same-stamp edit must still change the menu"
        );
    }

    #[test]
    fn a_deleted_language_file_leaves_the_menu_alone() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = app_at(dir.path());
        slot_store::write_language(dir.path(), Language::EnUs).unwrap();
        app.clock = 5_000.0;
        app.poll_language_file();
        assert_eq!(app.language(), Language::EnUs);

        std::fs::remove_file(dir.path().join("linkSlot/Config/language.txt")).unwrap();
        app.clock = 9_000.0;
        app.poll_language_file();
        assert_eq!(
            app.language(),
            Language::EnUs,
            "a card that lost the file must not flip the menu mid-session"
        );
    }
}
#[cfg(test)]
mod notice_tests {
    use super::*;

    fn app() -> App {
        App::new(Vec::new())
    }

    #[test]
    fn an_ordinary_notice_dismisses_on_any_button() {
        let mut app = app();
        app.say_notice("saved", "ok");
        app.apply(Action::GbaDown(Btn::A));
        assert!(app.notice_view().is_none());
    }

    #[test]
    fn an_achievement_notice_carries_its_badge() {
        let mut app = app();
        app.say_achievement_notice("初入丛林", "+5", Some(vec![1, 2, 3, 4]));
        assert_eq!(app.notice_badge(), Some(&[1, 2, 3, 4][..]));

        app.apply(Action::GbaDown(Btn::A));
        assert_eq!(app.notice_badge(), Some(&[1, 2, 3, 4][..]));
    }

    #[test]
    fn an_ordinary_notice_waits_for_the_achievement_notice() {
        let mut app = app();
        app.say_achievement_notice("初入丛林", "+5", None);
        app.say_notice("同步完成", "已拉取版本 7");
        let (title, _, _) = app.notice_view().expect("the achievement notice is still there");
        assert_eq!(title, "初入丛林");

        app.apply(Action::GbaDown(Btn::Select));
        app.notice_tick();
        let (title, _, _) = app.notice_view().expect("the deferred notice appeared");
        assert_eq!(title, "同步完成");
    }

    #[test]
    fn a_second_achievement_notice_waits_for_the_first() {
        let mut app = app();
        app.say_achievement_notice("初入丛林", "+5", None);
        app.queue_achievement_notice("第二个成就", "+3", None);

        app.apply(Action::GbaDown(Btn::Select));
        app.achievement_tick();
        let (title, _, _) = app.notice_view().expect("the queued achievement appeared");
        assert_eq!(title, "第二个成就");
    }

    #[test]
    fn an_achievement_notice_ignores_buttons_except_select() {
        let mut app = app();
        app.say_achievement_notice("初入丛林", "+5", None);
        assert_eq!(app.notice_kind(), Some(NoticeKind::Achievement));

        app.apply(Action::GbaDown(Btn::A));
        assert!(
            app.notice_view().is_some(),
            "a normal button dismissed the achievement notice"
        );
        app.apply(Action::Insert);
        assert!(
            app.notice_view().is_some(),
            "insert dismissed the achievement notice"
        );
        app.apply(Action::GbaDown(Btn::Select));
        assert!(
            app.notice_view().is_none(),
            "select did not dismiss the achievement notice"
        );
    }

    #[test]
    fn clearing_cheats_for_link_announces_it() {
        let mut app = app();
        app.cheat_rows = vec![slot_store::cheats::Cheat {
            description: "无限命".into(),
            code: "00".into(),
            enabled: true,
        }];
        app.cheat_pending = Some(vec!["00".into()]);

        app.disable_cheats_for_link();

        assert!(!app.cheat_rows[0].enabled);
        assert_eq!(app.cheat_pending, Some(Vec::new()));
        assert_eq!(app.notice_kind(), Some(NoticeKind::Info));
        let (title, detail, _) = app.notice_view().expect("no notice after clearing cheats");
        assert!(!title.is_empty());
        assert!(!detail.is_empty());
    }

    #[test]
    fn clearing_nothing_does_not_show_a_cheat_notice() {
        let mut app = app();
        app.disable_cheats_for_link();
        assert!(app.notice_view().is_none());
    }

    #[test]
    fn a_menu_shortcut_dismisses_only_the_in_game_menu() {
        let mut app = app();
        app.utility = Some((0, 0));
        app.dismiss_in_game_menu();
        assert!(app.utility.is_none());

        app.utility = Some((1, 0));
        app.dismiss_in_game_menu();
        assert_eq!(app.utility, Some((1, 0)), "an unrelated overlay was closed");
    }

    #[test]
    fn the_desktop_host_starts_on_lan_link_without_device_wifi() {
        let mut app = app();
        if cfg!(feature = "device") {
            assert_eq!(app.link_network, LinkTransport::Hotspot);
        } else {
            assert_eq!(app.link_network, LinkTransport::Wifi);
            assert!(!app.wifi_connected);
            assert!(
                app.ensure_wifi_for_match(),
                "the desktop host was blocked by the device Wi-Fi gate"
            );
        }
    }

    /// 金手指一开就锁成就，而且**锁一局**：不是只锁"还开着"的那几帧。
    #[test]
    fn turning_a_cheat_on_locks_the_achievements_for_the_run() {
        let mut app = app();
        app.cheat_rows = vec![slot_store::cheats::Cheat {
            description: "无限命".into(),
            code: "00".into(),
            enabled: false,
        }];
        assert!(!app.achievements_locked(), "还没开就已经锁上了");

        app.utility_press(1, 0, 1);

        assert!(app.cheat_rows[0].enabled, "A 没把金手指打开");
        assert_eq!(app.cheat_pending, Some(vec!["00".into()]), "代码没交给核心");
        assert!(app.achievements_locked(), "开了金手指还发成就");
        assert_eq!(
            app.toast(),
            Some(Toast::CheatsNoAchievements),
            "没告诉玩家这一局没有成就"
        );

        // 关掉也不算"没作弊过"：这一局的内存已经被改过了。
        app.utility_press(1, 0, 1);
        assert!(!app.cheat_rows[0].enabled);
        assert!(app.achievements_locked(), "关掉金手指就把锁解了");
    }
}

#[cfg(test)]
mod cheat_achievement_tests {
    use super::*;

    fn cart(stem: &str) -> Cart {
        Cart {
            platform: Platform::Gba,
            stem: stem.to_string(),
            rom: PathBuf::from(format!("Games/GBA/{stem}.gba")),
            label: None,
            title: stem.to_uppercase(),
            code: String::new(),
            shell: None,
            model: Default::default(),
            front: None,
        }
    }

    /// 内置的按游戏成就（玩够时长那批）也不能在被金手指污染的一局里发。
    #[test]
    fn a_cheated_run_does_not_unlock_the_built_in_achievements() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("Games/GBA")).unwrap();
        std::fs::write(root.join("Games/GBA/test.gba"), b"rom").unwrap();

        let mut app = App::new(vec![cart("test")]);
        app.root = Some(root.to_path_buf());
        app.shelves = shelves_of(app.library.clone(), &app.state, &app.hosted);
        app.state.cart = Some("test".into());
        app.state.cart_platform = Some(Platform::Gba);

        let playtime = crate::playtime::Playtime {
            total_seconds: 60 * 60 * 10,
            plays: 40,
            ..Default::default()
        };

        app.cheats_used = true;
        app.unlock_common_achievements(&playtime);
        assert!(app.ach_notices.is_empty(), "用了金手指还发成就");

        // 反证：没锁的时候这块板本来会发。少了这半条，用例可能根本没走到解锁。
        app.cheats_used = false;
        app.unlock_common_achievements(&playtime);
        assert!(
            !app.ach_notices.is_empty(),
            "这条用例的夹具本身没走到解锁，反证不成立"
        );
    }

    /// 重新插一局（不是开机续玩）就把锁解开：上一局的账不带到下一局。
    #[test]
    fn a_fresh_insert_clears_the_cheat_lock() {
        let mut app = App::new(vec![cart("test")]);
        app.hosted = vec![Platform::Gba];
        app.shelves = shelves_of(app.library.clone(), &app.state, &app.hosted);
        app.cheats_used = true;

        app.insert(false);
        assert!(app.achievements_locked(), "插卡还没起核心就把锁解了");
        if let Phase::Inserting { core_ready, .. } = &mut app.phase {
            *core_ready = true;
        }
        for _ in 0..60 {
            app.update(1.0 / 60.0);
            if matches!(app.phase, Phase::Playing { .. }) {
                break;
            }
        }

        assert!(matches!(app.phase, Phase::Playing { .. }), "游戏没起来");
        assert!(
            !app.achievements_locked(),
            "新的一局还带着上一局的金手指锁"
        );
    }
}
#[cfg(test)]
mod achievement_progress_tests {
    use super::*;

    fn rule(numeric: u32) -> crate::cheevos::Rule {
        crate::cheevos::Rule {
            numeric,
            id: format!("ra:{numeric}"),
            title: "测试成就".into(),
            description: "desc".into(),
            points: 5,
            condition: "0xH00bc=1".into(),
        }
    }

    fn row() -> slot_ui::navigation::BadgeRow {
        slot_ui::navigation::BadgeRow {
            title: "测试成就".into(),
            subtitle: "desc".into(),
            points: "+5".into(),
            unlocked: false,
            badge: None,
            progress: None,
        }
    }

    #[test]
    fn measured_progress_reaches_the_page_rows() {
        let mut app = App::new(Vec::new());
        app.game_ach_rules = Some(vec![rule(1)]);
        app.game_ach_view = Some(vec![row()]);

        app.set_achievement_progress(vec![(1, 37, 100), (2, 5, 0)]);
        assert_eq!(
            app.game_ach_view.as_ref().unwrap()[0].progress,
            Some((37, 100))
        );

        app.set_achievement_progress(vec![(1, 5, 0)]);
        assert_eq!(app.game_ach_view.as_ref().unwrap()[0].progress, None);
    }
}
#[cfg(test)]
mod cloud_notice_tests {
    use super::*;

    #[test]
    fn cloud_merged_marker_queues_a_notice() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let sha = "a".repeat(64);
        let defs = root.join("linkSlot/Achievements/defs/FC");
        std::fs::create_dir_all(&defs).unwrap();
        std::fs::write(
            defs.join("Test.json"),
            serde_json::json!({
                "schema": 1,
                "game": {"platform": "FC", "sha256": sha, "title": "Contra"},
                "achievements": [{
                    "id": "ra:1",
                    "title": "初入丛林",
                    "description": "通过第 1 关",
                    "points": 5,
                    "engine": "rcheevos",
                    "condition": "0xH00bc=1"
                }]
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            root.join("linkSlot/Achievements/cloud-merged.json"),
            serde_json::json!({
                "schema": 1,
                "entries": [{"platform": "FC", "sha256": sha, "ids": ["ra:1"]}]
            })
            .to_string(),
        )
        .unwrap();

        let mut app = App::new(Vec::new());
        app.root = Some(root.to_path_buf());
        app.clock = 2_000.0;
        app.poll_cloud_merged();

        assert_eq!(app.ach_notices.len(), 1);
        assert!(!root.join("linkSlot/Achievements/cloud-merged.json").exists());
    }
}
#[cfg(test)]
mod folder_tests {
    use super::*;

    fn cart(stem: &str, folder: &str) -> Cart {
        Cart {
            platform: Platform::Gba,
            stem: stem.to_string(),
            rom: PathBuf::from(if folder.is_empty() {
                format!("Games/GBA/{stem}.gba")
            } else {
                format!("Games/GBA/{folder}/{stem}.gba")
            }),
            label: None,
            title: stem.to_uppercase(),
            code: String::new(),
            shell: None,
            model: Default::default(),
            front: None,
        }
    }

    fn library() -> Vec<Cart> {
        vec![
            cart("阿拉丁", "动作"),
            cart("龙珠", ""),
            cart("合金弹头", "动作/横版"),
            cart("黄金太阳", "角色扮演"),
            cart("耀西岛", "动作"),
        ]
    }

    fn enter(app: &mut App) {
        app.apply_at(Action::GbaDown(Btn::Select), 0);
        app.update(1.01);
        assert!(app.folder_mode());
    }

    #[test]
    fn entering_moves_the_visible_covers_into_the_folder_view() {
        let mut app = App::new(library());
        let faces: Vec<TexId> = (0..4).map(|i| TexId::from_raw(600 + i)).collect();
        app.set_faces(faces.clone());
        let gba = app.rack_at(Platform::Gba).unwrap();
        assert_eq!(app.shelves[gba].1.face(0), Some(faces[0]));

        enter(&mut app);
        let view = app.folder_view.as_ref().expect("no folder view");
        assert_eq!(view.shelf.face(0), Some(faces[0]), "the selected cover moved");
        assert_eq!(app.shelves[gba].1.face(0), None, "the full shelf kept a copy");
        let free = app.take_invalidated_faces();
        assert!(free.contains(&faces[1]), "龙珠's cover was not freed");
        assert!(free.contains(&faces[2]), "合金弹头's cover was not freed");
        assert!(free.contains(&faces[3]), "黄金太阳's cover was not freed");

        app.leave_folder_mode();
        assert_eq!(
            app.shelves[gba].1.face(0),
            Some(faces[0]),
            "the cover did not come back to the full shelf"
        );
    }

    #[test]
    fn a_group_switch_frees_the_covers_of_the_group_it_leaves() {
        let mut app = App::new(library());
        let faces: Vec<TexId> = (0..4).map(|i| TexId::from_raw(700 + i)).collect();
        app.set_faces(faces.clone());
        enter(&mut app);
        app.take_invalidated_faces();
        app.update(0.6);

        app.switch_folder_group(1); // 动作 -> 动作/横版
        let view = app.folder_view.as_ref().unwrap();
        assert_eq!(view.shelf.carts[0].stem, "合金弹头");
        assert!(view.shelf.face(0).is_none(), "the new group reused a cover");
        assert!(
            app.take_invalidated_faces().contains(&faces[0]),
            "the old group's cover leaked"
        );
    }

    #[test]
    fn search_indexes_only_the_current_folder() {
        let mut app = App::new(library());
        enter(&mut app);
        app.open_game_search();
        let index = app.search_index.as_ref().expect("no search index");
        assert_eq!(index.hits("阿拉丁").len(), 1);
        assert!(index.hits("龙珠").is_empty(), "the root cart leaked in");
        assert!(index.hits("合金弹头").is_empty(), "a nested cart leaked in");
        assert_eq!(
            app.keyboard.as_ref().unwrap().title,
            slot_i18n::t_args(
                Language::ZhCn,
                "device.app.folder.search",
                &[("folder", "动作")]
            )
        );
    }

    #[test]
    fn a_search_hit_selects_inside_the_folder_view() {
        let mut app = App::new(library());
        enter(&mut app);
        assert_eq!(app.folder_header().unwrap().folder, "动作");
        assert_eq!(app.selected_stem(), Some("阿拉丁"));

        app.select_search_hit(crate::game_search::SearchHit {
            shelf: FOLDER_VIEW_SHELF,
            index: 1,
            platform: Platform::Gba,
            label: "耀西岛".into(),
        });
        assert_eq!(app.selected_stem(), Some("耀西岛"));
        assert!(app.folder_mode(), "a search hit closed folder mode");
    }

    #[test]
    fn a_web_move_into_a_new_folder_rebuilds_the_catalog_without_reboot() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let games = root.join("Games/GBA");
        std::fs::create_dir_all(&games).unwrap();
        std::fs::write(games.join("Game.gba"), b"rom").unwrap();
        let carts = slot_store::scan_quiet(root).unwrap();
        let mut app = App::new(carts);
        app.root = Some(root.to_path_buf());
        assert!(!app.folder_mode());

        // The Web file manager moves the only ROM into a new folder.
        let folder = games.join("动作");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::rename(games.join("Game.gba"), folder.join("Game.gba")).unwrap();
        app.refresh_library_after_web();

        app.apply_at(Action::GbaDown(Btn::Select), 0);
        app.update(1.01);
        assert!(
            app.folder_mode(),
            "the Web move left folder mode unavailable until a reboot"
        );
        assert_eq!(app.folder_header().unwrap().folder, "动作");
        assert_eq!(app.selected_stem(), Some("Game"));
    }

    #[test]
    fn a_web_move_that_empties_the_browsed_folder_leaves_folder_mode() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let games = root.join("Games/GBA");
        let folder = games.join("动作");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("Game.gba"), b"rom").unwrap();
        let carts = slot_store::scan_quiet(root).unwrap();
        let mut app = App::new(carts);
        app.root = Some(root.to_path_buf());
        enter(&mut app);
        assert_eq!(app.folder_header().unwrap().folder, "动作");

        std::fs::rename(folder.join("Game.gba"), games.join("Game.gba")).unwrap();
        app.refresh_library_after_web();
        assert!(
            !app.folder_mode(),
            "folder mode survived a library with no folders left"
        );
        assert!(!app.state.folder_mode);
    }

    #[test]
    fn the_folder_enter_and_leave_use_the_header_slide() {
        let mut app = App::new(library());
        enter(&mut app);
        let anim = app.folder_animation().expect("no enter animation");
        assert_eq!(anim.kind, FolderAnimKind::Enter);
        app.update(0.6);
        assert!(app.folder_animation().is_none(), "the enter animation stuck");

        app.switch_folder_group(1);
        let anim = app.folder_animation().expect("no group animation");
        assert_eq!(anim.kind, FolderAnimKind::Group);
        assert_eq!(anim.direction, 1);
        app.update(0.13);
        assert!(app.folder_animation().is_none(), "the group animation stuck");

        app.leave_folder_mode();
        let anim = app.folder_animation().expect("no leave animation");
        assert_eq!(anim.kind, FolderAnimKind::Leave);
        app.update(0.6);
        assert!(app.folder_animation().is_none(), "the leave animation stuck");
    }
}

#[cfg(test)]
mod intro_tests {
    use super::*;

    #[test]
    fn the_delete_confirmation_defaults_to_cancel() {
        assert_eq!(DELETE_CONFIRM_CANCEL, 1);
        let mut app = App::new(Vec::new());
        app.utility = Some((10, DELETE_CONFIRM_CANCEL));
        app.intro_delete_input(Action::GbaDown(Btn::A));
        assert!(app.utility.is_none(), "A on the default row must cancel");
    }

    #[test]
    fn the_delete_confirmation_is_drawn_over_the_intro() {
        let cart = Cart {
            platform: Platform::Gba,
            stem: "Test".into(),
            rom: PathBuf::from("Games/GBA/Test.gba"),
            label: None,
            title: "TEST".into(),
            code: String::new(),
            shell: None,
            model: Default::default(),
            front: None,
        };
        let mut app = App::new(vec![cart]);
        app.open_game_intro();
        assert!(app.game_intro.is_some(), "intro did not open");

        let face = TexId::from_raw(4242);
        app.cart_delete_face = Some((face, 720, 480));
        app.cart_delete_confirm = true;
        let mut out = Vec::new();
        app.draw(&mut out);
        assert!(
            out.iter().any(
                |draw| matches!(draw, Draw::Tex { tex, .. } if *tex == face)
            ),
            "the second delete confirmation was not drawn"
        );
    }

    #[test]
    fn the_emerging_page_starts_as_a_sliver_at_the_slot() {
        let cart = (200.0, 250.0, 180.0, 120.0);
        let (_x, y, w, h) = intro_emerge_rect(cart, 40.0, 30.0, 0.0);
        assert!((w - 120.0).abs() < 0.01, "w {w}");
        assert!((h - 8.0).abs() < 0.01, "h {h}");
        assert!((y - 362.0).abs() < 0.01, "y {y}");
        let (x, y, w, h) = intro_emerge_rect(cart, 40.0, 30.0, 1.0);
        assert!((x - 40.0).abs() < 0.01, "x {x}");
        assert!((y - 30.0).abs() < 0.01, "y {y}");
        assert!((w - INTRO_PLATE_W).abs() < 0.01, "w {w}");
        assert!((h - INTRO_PLATE_H).abs() < 0.01, "h {h}");
    }
}

#[cfg(test)]
mod transfer_header_tests {
    use super::*;

    #[test]
    fn the_transfer_room_shows_its_side_on_the_shelf() {
        let mut app = App::new(Vec::new());
        app.phase = Phase::Shelf;
        app.transfer = Some(Transfer::stub(true, TransferStage::Shelf));
        let header = app.transfer_header().expect("no transfer header");
        assert!(header.host);
        assert_eq!(header.language, app.language);

        app.transfer = Some(Transfer::stub(false, TransferStage::Shelf));
        assert!(!app.transfer_header().expect("no joiner header").host);

        // The matching panel and the progress screen carry their own header.
        app.utility = Some((5, 0));
        assert!(
            app.transfer_header().is_none(),
            "the matching panel kept the shelf header"
        );
        app.utility = None;
        app.transfer = Some(Transfer::stub(true, TransferStage::Sending));
        assert!(
            app.transfer_header().is_none(),
            "the progress screen kept the shelf header"
        );
        app.transfer = Some(Transfer::stub(true, TransferStage::Failed));
        assert!(
            app.transfer_header().is_none(),
            "a failed room kept the shelf header"
        );
    }

    #[test]
    fn the_transfer_sides_are_labelled_in_every_language() {
        let mut app = App::new(Vec::new());
        app.language = Language::ZhCn;
        assert_eq!(app.transfer_role_label(true), "主机");
        assert_eq!(app.transfer_role_label(false), "副机");
        app.language = Language::EnUs;
        assert_eq!(app.transfer_role_label(true), "Host");
        assert_eq!(app.transfer_role_label(false), "Joiner");
    }

    #[test]
    fn a_hud_toast_holds_the_top_strip_away_from_the_transfer_header() {
        let mut app = App::new(Vec::new());
        app.phase = Phase::Shelf;
        app.transfer = Some(Transfer::stub(true, TransferStage::Shelf));
        assert!(app.transfer_header().is_some(), "the room header disappeared");
        assert!(!app.hud_toast_visible());

        let now = app.now();
        app.hud.toast(Toast::CartTransferReady, now);
        assert!(app.hud_toast_visible(), "the toast was not visible");
        assert!(
            app.transfer_header().is_some(),
            "the header state must stay for the frame after the toast"
        );

        app.tick_ms(now.saturating_add(2_000));
        assert!(!app.hud_toast_visible(), "the toast outlived its window");
    }

    #[test]
    fn the_room_header_drops_in_and_lifts_out() {
        let mut app = App::new(Vec::new());
        app.phase = Phase::Shelf;
        app.transfer = Some(Transfer::stub(true, TransferStage::Shelf));
        let now = app.now();
        app.tick_ms(now);
        assert!(
            app.transfer_header_offset() <= -80.0,
            "the header did not start above the screen"
        );
        app.tick_ms(now.saturating_add(HEADER_SLIDE_MS + 50));
        assert_eq!(app.transfer_header_offset(), 0.0, "the header never landed");

        app.close_cart_transfer();
        assert!(
            app.transfer.is_some(),
            "the room closed before the header lifted"
        );
        let left = app.now();
        app.tick_ms(left.saturating_add(HEADER_SLIDE_MS / 2));
        let rising = app.transfer_header_offset();
        assert!(rising < -10.0, "the header did not lift: {rising}");
        app.tick_ms(left.saturating_add(HEADER_SLIDE_MS + 50));
        assert!(app.transfer.is_none(), "the room never closed");
    }

    fn fc_cart() -> Cart {
        Cart {
            platform: Platform::Fc,
            stem: "Mario".into(),
            rom: "Games/FC/Mario.nes".into(),
            label: None,
            code: String::new(),
            shell: None,
            title: "MARIO".into(),
            model: Default::default(),
            front: None,
        }
    }

    #[test]
    fn a_transfer_room_drops_the_tall_carts_below_its_header() {
        let mut app = App::new(vec![fc_cart()]);
        app.phase = Phase::Shelf;
        app.transfer = Some(Transfer::stub(true, TransferStage::Shelf));
        let now = app.now();
        app.tick_ms(now);
        assert_eq!(
            app.transfer_shelf_lift(),
            0.0,
            "the row dropped before the room header came down"
        );

        app.tick_ms(now.saturating_add(HEADER_SLIDE_MS + 50));
        let lift = app.transfer_shelf_lift();
        assert!(lift > 0.0, "the room kept the FC cassette in its header");
        let (_, _, (_, top, _, _)) = app.selected_cart_rect().expect("no selected cart");
        let header_bottom = TRANSFER_HEADER_Y + slot_ui::navigation::TRANSFER_HEADER_H;
        assert!(
            top >= header_bottom,
            "the FC cassette at {top} still meets the header ending at {header_bottom}"
        );
    }

    #[test]
    fn the_room_shelf_rises_when_the_header_lifts_out() {
        let mut app = App::new(vec![fc_cart()]);
        app.phase = Phase::Shelf;
        app.transfer = Some(Transfer::stub(true, TransferStage::Shelf));
        let now = app.now();
        app.tick_ms(now);
        app.tick_ms(now.saturating_add(HEADER_SLIDE_MS + 50));
        let landed = app.transfer_shelf_lift();
        assert!(landed > 0.0, "the room never dropped its shelf");

        app.close_cart_transfer();
        let left = app.now();
        app.tick_ms(left.saturating_add(HEADER_SLIDE_MS / 2));
        let rising = app.transfer_shelf_lift();
        assert!(
            rising < landed && rising > 0.0,
            "the shelf jumped instead of following the lifting header: {rising} against {landed}"
        );
        app.tick_ms(left.saturating_add(HEADER_SLIDE_MS + 50));
        assert!(app.transfer.is_none(), "the room never closed");
        assert_eq!(
            app.transfer_shelf_lift(),
            0.0,
            "the shelf stayed down after the room closed"
        );
    }
}

#[cfg(test)]
mod transfer_docket_tests {
    use super::*;

    #[test]
    fn the_docket_view_names_the_direction_and_the_sides() {
        let mut app = App::new(Vec::new());
        app.phase = Phase::Shelf;
        app.language = Language::ZhCn;
        app.transfer = Some(Transfer::stub(true, TransferStage::Sending));
        let view = app.transfer_view().expect("no docket view");
        assert_eq!(view.flow, TransferFlow::Sending);
        assert!(!view.reverse);
        assert_eq!(view.role_local, "本机 · 主机");
        assert_eq!(view.role_peer, "对方 · 副机");
        assert_eq!(view.group_cart, "卡带");
        assert_eq!(view.group_save, "存档");
        assert!(!view.status.is_empty());
        assert_eq!(view.footer_hint.split(" · ").next(), Some("同一 Wi-Fi"));

        app.transfer = Some(Transfer::stub(false, TransferStage::Receiving));
        let view = app.transfer_view().expect("no receiving view");
        assert_eq!(view.flow, TransferFlow::Receiving);
        assert!(view.reverse);
        assert_eq!(view.role_local, "本机 · 副机");
        assert_eq!(view.role_peer, "对方 · 主机");

        app.transfer.as_mut().unwrap().stage = TransferStage::Done;
        app.transfer.as_mut().unwrap().received = true;
        let view = app.transfer_view().expect("no done view");
        assert_eq!(view.flow, TransferFlow::Done);
        assert_eq!(view.percent, 100);
        assert!(view.reverse);
        assert_eq!(view.content, "仅卡带");

        app.language = Language::EnUs;
        app.transfer = Some(Transfer::stub(true, TransferStage::Sending));
        let view = app.transfer_view().expect("no English view");
        assert_eq!(view.role_local, "This device · Host");
        assert_eq!(view.role_peer, "Other device · Joiner");
        assert_eq!(view.group_cart, "Cartridge");
        assert!(view.status.contains("Sending"), "{}", view.status);
    }

    #[test]
    fn the_size_text_uses_kb_and_mb() {
        assert_eq!(transfer_size_text(0), "0 B");
        assert_eq!(transfer_size_text(999), "999 B");
        assert_eq!(transfer_size_text(1_000), "1 KB");
        assert_eq!(transfer_size_text(568_000), "568 KB");
        assert_eq!(transfer_size_text(8_914_752), "8.9 MB");
    }

    #[test]
    fn the_asset_labels_are_player_facing() {
        assert_eq!(App::transfer_asset_label(Language::ZhCn, 0), "游戏本体");
        assert_eq!(App::transfer_asset_label(Language::ZhCn, 1), "封面");
        assert_eq!(App::transfer_asset_label(Language::ZhCn, 2), "介绍");
        assert_eq!(App::transfer_asset_label(Language::ZhCn, 3), "视频");
        assert_eq!(App::transfer_asset_label(Language::ZhCn, 4), "电池存档");
        assert_eq!(App::transfer_asset_label(Language::ZhCn, 5), "即时存档");
        assert_eq!(App::transfer_asset_label(Language::ZhCn, 6), "缩略图");
        assert_eq!(App::transfer_asset_label(Language::EnUs, 4), "Battery save");
        assert_eq!(App::transfer_asset_label(Language::EnUs, 5), "Save state");
    }
}

#[cfg(test)]
mod favorite_star_tests {
    use super::*;

    #[test]
    fn the_star_sits_on_every_platforms_label_corner() {
        let cases = [
            (Platform::Gba, CartModel::Famicom, 30.0),
            (Platform::Gb, CartModel::Famicom, 30.0),
            (Platform::Gbc, CartModel::Famicom, 30.0),
            (Platform::Fc, CartModel::Famicom, 30.0),
            (Platform::Fc, CartModel::Nes, 30.0),
            (Platform::Sfc, CartModel::Famicom, 26.0),
            (Platform::Md, CartModel::Famicom, 30.0),
        ];
        for (platform, model, want) in cases {
            let (fw, fh) = slot_ui::cart_box(platform);
            let (face_w, face_h) = slot_ui::front_size(platform, model);
            let (x, y) = (100.0, 50.0);
            let (star_x, star_y, size) =
                App::favorite_star_spot(platform, model, (x, y, fw as f32, fh as f32))
                    .unwrap_or_else(|| panic!("no star spot for {platform:?}"));
            let (lx, ly, lw, lh) = slot_ui::label_rect(platform, model);
            // The face art fills the cart box; the Famicom box is 85% of its
            // art, so the label's art pixels shrink with it.
            let label_right = x + (lx + lw) as f32 * fw as f32 / face_w as f32;
            let label_top = y + ly as f32 * fh as f32 / face_h as f32;
            let label_bottom = label_top + lh as f32 * fh as f32 / face_h as f32;
            assert!(
                (label_right - (star_x + size) - 6.0).abs() < 0.01,
                "{platform:?}: the star is not 6 px from the label's right edge"
            );
            assert!(
                (star_y - label_top - 6.0).abs() < 0.01,
                "{platform:?}: the star is not 6 px below the label's top edge"
            );
            assert!(
                (size - want).abs() < 0.01,
                "{platform:?}: the star is {size} px, expected {want}"
            );
            let label_left = x + lx as f32 * fw as f32 / face_w as f32;
            assert!(
                star_x >= label_left,
                "{platform:?}: the star left the label"
            );
            assert!(
                star_x + size <= label_right,
                "{platform:?}: the star left the label"
            );
            assert!(star_y >= label_top, "{platform:?}: the star left the label");
            assert!(
                star_y + size <= label_bottom,
                "{platform:?}: the star left the label"
            );
        }
    }

    #[test]
    fn the_star_follows_the_shelf_scale() {
        let (fw, fh) = slot_ui::cart_box(Platform::Gba);
        let (_, _, full) = App::favorite_star_spot(
            Platform::Gba,
            CartModel::Famicom,
            (0.0, 0.0, fw as f32, fh as f32),
        )
        .expect("no full-size star");
        let (_, _, half) = App::favorite_star_spot(
            Platform::Gba,
            CartModel::Famicom,
            (0.0, 0.0, fw as f32 / 2.0, fh as f32 / 2.0),
        )
        .expect("no half-size star");
        assert!((full - 2.0 * half).abs() < 0.01);
    }
}

#[cfg(test)]
mod arcade_tests {
    use super::*;

    fn cart(platform: Platform, stem: &str) -> Cart {
        Cart {
            platform,
            stem: stem.to_string(),
            rom: PathBuf::from(format!("Games/{}/{stem}.zip", platform.dir_name())),
            label: None,
            title: stem.to_uppercase(),
            code: String::new(),
            shell: None,
            model: Default::default(),
            front: None,
        }
    }

    fn selectable(shelves: &[(Rack, Shelf)]) -> Vec<bool> {
        shelves
            .iter()
            .map(|(rack, shelf)| !shelf.carts.is_empty() || rack.is_cabinet())
            .collect()
    }

    #[test]
    fn cabinets_only_exist_when_the_pack_is_active() {
        let carts = vec![cart(Platform::Gba, "emerald"), cart(Platform::Arcade, "sf2")];

        let dormant = shelves_of(carts.clone(), &SlotState::default(), &[]);
        assert_eq!(dormant.len(), 8, "没装包时只有 Recents/Favorites + 六台");
        assert!(
            dormant.iter().all(|(rack, _)| !rack.is_cabinet()),
            "没装包不该出现空柜"
        );

        let hosted = [Platform::Arcade, Platform::Neogeo];
        let active = shelves_of(carts, &SlotState::default(), &hosted);
        assert_eq!(active.len(), 10);
        assert_eq!(active[8].0.cabinet(), Some(Platform::Arcade), "柜子追加在末尾");
        assert_eq!(active[9].0.cabinet(), Some(Platform::Neogeo));
        assert!(
            active[8].1.carts.is_empty() && active[9].1.carts.is_empty(),
            "柜子的架子恒空"
        );
        // 街机卡带不落在任何卡带架里：它们只通过主界面出现。
        assert!(
            active
                .iter()
                .filter(|(rack, _)| !rack.is_cabinet())
                .all(|(_, shelf)| shelf.carts.iter().all(|c| c.platform != Platform::Arcade)),
            "街机卡带被塞进了卡带架"
        );
        // 柜子的 key 不与平台架冲突，否则 reload 会把光标挪走。
        assert_eq!(active[8].0.key(), "cabinet-arcade");
        assert_ne!(active[8].0.key(), Rack::Of(Platform::Arcade).key());
    }

    #[test]
    fn the_shelf_ring_reaches_the_cabinets() {
        let carts = vec![cart(Platform::Gba, "emerald")];
        let hosted = [Platform::Arcade, Platform::Neogeo];
        let shelves = shelves_of(carts, &SlotState::default(), &hosted);
        let flags = selectable(&shelves);
        let n = shelves.len() as i32;

        // GBA 架（2）往前走：跳过空的 FC/SFC/MD，直接进 Arcade 柜子。
        assert_eq!(ring_step(shelves.len(), 2, 1, &flags), Some(8));
        assert_eq!(ring_step(shelves.len(), 8, 1, &flags), Some(9), "Arcade → NeoGeo");
        assert_eq!(ring_step(shelves.len(), 9, 1, &flags), Some(2), "NeoGeo 绕回 GBA");
        assert_eq!(ring_step(shelves.len(), 2, -1, &flags), Some(9), "往回走先进柜子");

        // 转一圈回到原地。
        assert_eq!(ring_step(shelves.len(), 2, n, &flags), Some(2));
        assert_eq!(ring_step(shelves.len(), 2, -n, &flags), Some(2));

        // 全不可选（新卡、没有游戏、没装包）：不 panic，返回 None。
        assert_eq!(ring_step(3, 0, 1, &[false, false, false]), None);
        assert_eq!(ring_step(0, 0, 1, &[]), None);
    }

    #[test]
    fn a_cursor_on_an_uninstalled_cabinet_falls_back_to_the_nearest_rack() {
        let carts = vec![cart(Platform::Gba, "emerald")];
        let after = shelves_of(carts, &SlotState::default(), &[]);
        assert_eq!(after.len(), 8);

        // 卸载前光标停在柜子（下标 8）上：夹到末尾后按"往前找最近的"回落到 GBA。
        assert_eq!(reconcile_shelf_at(&after, 8.min(after.len() - 1)), 2);
        // 原位可选就不动。
        assert_eq!(reconcile_shelf_at(&after, 2), 2);
        // 前面的都不可选时往**后**找。
        assert_eq!(reconcile_shelf_at(&after, 0), 2);
        // 全空：回 0，不 panic。
        let empty = shelves_of(Vec::new(), &SlotState::default(), &[]);
        assert_eq!(reconcile_shelf_at(&empty, 5), 0);
        assert_eq!(reconcile_shelf_at(&[], 0), 0);
    }
}

#[cfg(test)]
mod arcade_resync_tests {
    use super::*;

    fn cart(platform: Platform, stem: &str) -> Cart {
        Cart {
            platform,
            stem: stem.to_string(),
            rom: PathBuf::from(format!("Games/{}/{stem}.zip", platform.dir_name())),
            label: None,
            title: stem.to_uppercase(),
            code: String::new(),
            shell: None,
            model: Default::default(),
            front: None,
        }
    }

    /// Web 页面在浏览主界面时卸载平台包：柜子从书架消失的同时，主界面必须退出。
    ///
    /// 不 panic 只说明状态没崩；这条验的是"用户不会滞留在一个不存在的主机上"，
    /// 而且 `refresh_arcade_boards()` 不再对着一台没有平台的空列表画界面。
    #[test]
    fn uninstalling_the_pack_while_the_arcade_screen_is_open_returns_to_the_shelf() {
        let mut app = App::new(vec![
            cart(Platform::Gba, "emerald"),
            cart(Platform::Arcade, "sf2"),
        ]);
        // 模拟"包已装好"：hosted 有两台，书架 10 架，主界面开着 Arcade。
        app.hosted = vec![Platform::Arcade, Platform::Neogeo];
        app.shelves = shelves_of(app.library.clone(), &app.state, &app.hosted);
        app.shelf_at = 8;
        app.phase = Phase::Arcade {
            screen: crate::arcade::ArcadeScreen::new(Platform::Arcade),
        };
        assert_eq!(app.shelves.len(), 10);

        // 卸载：没有 root 时 `hosted_now()` 就是空，正好等价于"记录消失"。
        let carts = app.library.clone();
        let catalog = FolderCatalog::build_from_paths(&carts);
        app.resync_after_library_change(carts, catalog, Vec::new());

        assert!(
            matches!(app.phase, Phase::Shelf),
            "平台包卸载后主界面还开着：{:?}",
            app.phase
        );
        assert_eq!(app.shelves.len(), 8, "柜子应当从书架消失");
        assert!(
            app.arcade_boards.is_empty(),
            "退出主界面后不该留着板列表缓存"
        );
        // 光标从柜子（8，越界）回落到最近的可选架（GBA=2），不 panic。
        assert_eq!(app.shelves[app.shelf_at].0.platform(), Some(Platform::Gba));
    }

    /// 没有 `root` 时"柜子列表"恒为空：一次 resync 会把主界面关掉，且**不会**
    /// 在后台偷偷恢复——重装平台包后要用户自己按 A 重新进入。
    #[test]
    fn a_resync_without_a_root_closes_the_screen_and_does_not_reopen_it() {
        let mut app = App::new(vec![
            cart(Platform::Gba, "emerald"),
            cart(Platform::Arcade, "sf2"),
        ]);
        app.hosted = vec![Platform::Arcade];
        app.shelves = shelves_of(app.library.clone(), &app.state, &app.hosted);
        app.phase = Phase::Arcade {
            screen: crate::arcade::ArcadeScreen::new(Platform::Arcade),
        };

        let carts = app.library.clone();
        let catalog = FolderCatalog::build_from_paths(&carts);
        app.resync_after_library_change(carts, catalog, Vec::new());
        // 没有 root ⇒ hosted_now() 为空，这里等价于"刚被卸载"，因此回到书架。
        assert!(matches!(app.phase, Phase::Shelf));

        // 再装回来：主界面需要用户重新按 A 进入（不在后台偷偷恢复）。
        app.hosted = vec![Platform::Arcade];
        app.shelves = shelves_of(app.library.clone(), &app.state, &app.hosted);
        assert_eq!(app.shelves.last().unwrap().0.cabinet(), Some(Platform::Arcade));
    }
}

#[cfg(test)]
mod shelf_neighbour_tests {
    use super::*;

    fn cart(platform: Platform, stem: &str) -> Cart {
        Cart {
            platform,
            stem: stem.to_string(),
            rom: PathBuf::from(format!("Games/{}/{stem}.zip", platform.dir_name())),
            label: None,
            title: stem.to_uppercase(),
            code: String::new(),
            shell: None,
            model: Default::default(),
            front: None,
        }
    }

    /// 环上只有一个可选架时，"换架"必须是 no-op。
    ///
    /// 回归：`ring_step` 的整圈那一步会让 `next_shelf(±1)` 回到自己，于是
    /// `neighbour_shelves()` 把自己当邻居（同一批贴纸被要两遍），
    /// `switch_shelf` 还会因为"移动到自己"重播机种牌动画。
    #[test]
    fn a_single_selectable_rack_does_not_become_its_own_neighbour() {
        let mut app = App::new(vec![cart(Platform::Gba, "emerald")]);
        let selectable = app
            .shelves
            .iter()
            .filter(|(rack, shelf)| !shelf.carts.is_empty() || rack.is_cabinet())
            .count();
        assert_eq!(selectable, 1, "夹具前提：只有一个可选架");

        assert_eq!(app.next_shelf(1), None, "只有一个可选架时不该换到自己");
        assert_eq!(app.next_shelf(-1), None);

        let at = app.shelf_at;
        app.switch_shelf(1);
        assert_eq!(app.shelf_at, at, "switch_shelf 不该移动");
    }

    /// 两台可选架时仍然正常换架（别把修复做过头）。
    #[test]
    fn two_selectable_racks_still_switch() {
        let mut app = App::new(vec![
            cart(Platform::Gba, "emerald"),
            cart(Platform::Fc, "mario"),
        ]);
        let at = app.shelf_at;
        let to = app.next_shelf(1).expect("两台可选架必须能换");
        assert_ne!(to, at);
        app.switch_shelf(1);
        assert_eq!(app.shelf_at, to);
    }
}

#[cfg(test)]
mod arcade_launch_tests {
    use super::*;

    fn cart(platform: Platform, stem: &str) -> Cart {
        Cart {
            platform,
            stem: stem.to_string(),
            rom: PathBuf::from(format!("Games/{}/{stem}.zip", platform.dir_name())),
            label: None,
            title: stem.to_uppercase(),
            code: String::new(),
            shell: None,
            model: Default::default(),
            front: None,
        }
    }

    /// 街机 START 走的是卡带那条 `Inserting` 管线，并记住来源平台。
    #[test]
    fn starting_from_attract_enters_the_insert_pipeline() {
        let mut app = App::new(vec![cart(Platform::Gba, "emerald"), cart(Platform::Arcade, "sf2")]);
        app.hosted = vec![Platform::Arcade];
        app.shelves = shelves_of(app.library.clone(), &app.state, &app.hosted);
        app.arcade_boards = vec![cart(Platform::Arcade, "sf2")];
        let mut screen = crate::arcade::ArcadeScreen::new(Platform::Arcade);
        screen.stage = crate::arcade::Stage::Attract {
            credits: 0,
            coin_t: 0.0,
            coin_anim: 0.0,
            blink: 0.0,
        };
        app.phase = Phase::Arcade { screen };

        app.arcade_start();

        match &app.phase {
            Phase::Inserting { cart, core_ready, .. } => {
                assert_eq!(cart, "sf2");
                assert!(!core_ready, "核心由 session 打开后再回调");
            }
            other => panic!("应当进入 Inserting，实际 {other:?}"),
        }
        assert_eq!(app.arcade_return(), Some(Platform::Arcade));
        assert_eq!(app.state.cart, None, "街机不能污染卡带续玩指针");
    }

    /// 缺核心：留在 attract 并记一行"核心缺失"，不 eject 回书架；板还是那块。
    #[test]
    fn a_missing_core_does_not_enter_playing() {
        let mut app = App::new(vec![
            cart(Platform::Arcade, "sf2"),
            cart(Platform::Arcade, "dino"),
        ]);
        app.hosted = vec![Platform::Arcade];
        app.arcade_catalog = Some(slot_store::arcade_dat::Catalog::empty(Platform::Arcade));
        app.arcade_boards = app.library.clone();
        let mut screen = crate::arcade::ArcadeScreen::new(Platform::Arcade);
        screen.index = 1;
        screen.stage = crate::arcade::Stage::Attract {
            credits: 0,
            coin_t: 0.0,
            coin_anim: 0.0,
            blink: 0.0,
        };
        app.phase = Phase::Arcade { screen };
        app.arcade_start();
        assert!(matches!(app.phase, Phase::Inserting { .. }));

        // session 开核心失败时回调这个。
        app.on_core_failed();

        match &app.phase {
            Phase::Arcade { screen } => {
                assert_eq!(screen.stage(), crate::arcade::ArcadeStage::Attract);
                assert!(screen.core_missing, "CRT 上要挂一行红字");
                assert_eq!(screen.credits(), 0);
                assert_eq!(screen.index, 1, "失败的那块板要留在高亮位");
                assert_eq!(app.arcade_boards[screen.index].stem, "dino");
            }
            other => panic!("应当回到 attract，实际 {other:?}"),
        }
        assert_eq!(app.arcade_return, None);
        assert!(!matches!(app.phase, Phase::Playing { .. }));
    }

    /// 退出游戏回主界面 Main（不是书架），credits 清零、书架光标不动。
    #[test]
    fn leaving_the_game_returns_to_main_with_no_credits() {
        let mut app = App::new(vec![cart(Platform::Gba, "emerald"), cart(Platform::Arcade, "sf2")]);
        app.hosted = vec![Platform::Arcade];
        app.shelves = shelves_of(app.library.clone(), &app.state, &app.hosted);
        app.shelf_at = 8; // 停在 Arcade 柜子上
        app.arcade_boards = vec![cart(Platform::Arcade, "sf2")];
        let mut screen = crate::arcade::ArcadeScreen::new(Platform::Arcade);
        screen.stage = crate::arcade::Stage::Attract {
            credits: 2,
            coin_t: 0.0,
            coin_anim: 0.0,
            blink: 0.0,
        };
        app.phase = Phase::Arcade { screen };
        app.arcade_start();
        let shelf_before = app.shelf_at;

        // 直接把它当成"已经在跑"的游戏，然后走 eject。
        app.phase = Phase::Playing {
            cart: "sf2".to_string(),
        };
        // 单卡库会被 `eject()` 的"至少留一张卡"守卫拒绝，测试里直接放行。
        app.eject_inner(true);
        // 推进到 eject 动画结束。
        for _ in 0..240 {
            app.update(1.0 / 60.0);
            if !matches!(app.phase, Phase::Ejecting { .. }) {
                break;
            }
        }

        match &app.phase {
            Phase::Arcade { screen } => {
                assert_eq!(screen.stage(), crate::arcade::ArcadeStage::Main);
                assert_eq!(screen.credits(), 0, "回 Main 时币要清零");
            }
            other => panic!("应当回到主界面，实际 {other:?}"),
        }
        assert_eq!(app.shelf_at, shelf_before, "书架光标不该动");
        assert_eq!(app.arcade_return, None);
    }

    /// 退出游戏回到**出发那块板**：机种、筛选、光标都跟着快照回来，
    /// 卡槽是空的、币清零——不是光标回第 1 块的全新机台。
    #[test]
    fn leaving_the_game_lands_back_on_the_board_you_played() {
        use slot_store::arcade_dat::{Catalog, Entry};

        let entry = |set: &str, system: &str| Entry {
            set: set.to_string(),
            title: set.to_uppercase(),
            system: system.to_string(),
            year: "1993".to_string(),
            players: 2,
            orientation: Default::default(),
            parent: String::new(),
            is_bios: false,
        };
        let mut app = App::new(vec![
            cart(Platform::Arcade, "sf2"),
            cart(Platform::Arcade, "dino"),
            cart(Platform::Arcade, "ffight"),
        ]);
        app.hosted = vec![Platform::Arcade];
        app.shelves = shelves_of(app.library.clone(), &app.state, &app.hosted);
        app.shelf_at = 8; // 停在 Arcade 柜子上
        app.arcade_catalog = Some(Catalog::from_entries(
            Platform::Arcade,
            vec![
                entry("sf2", "CPS-1"),
                entry("dino", "CPS-1"),
                entry("ffight", "CPS-2"),
            ],
        ));
        app.arcade_systems = vec!["CPS-1".to_string(), "CPS-2".to_string()];
        // 筛选 CPS-1 下的两块板，光标停在 dino（第 2 块）。
        app.arcade_boards = vec![
            cart(Platform::Arcade, "sf2"),
            cart(Platform::Arcade, "dino"),
        ];
        let mut screen = crate::arcade::ArcadeScreen::new(Platform::Arcade);
        screen.filter = crate::arcade::ArcadeFilter::System("CPS-1".into());
        screen.index = 1;
        screen.stage = crate::arcade::Stage::Attract {
            credits: 1,
            coin_t: 0.0,
            coin_anim: 0.0,
            blink: 0.0,
        };
        app.phase = Phase::Arcade { screen };
        app.arcade_start();
        // 开局那一刻的快照：出发那块板 + 那个筛选。
        assert_eq!(app.arcade_return.as_ref().map(|s| s.index), Some(1));
        assert_eq!(
            app.arcade_return.as_ref().map(|s| s.filter.clone()),
            Some(crate::arcade::ArcadeFilter::System("CPS-1".into()))
        );

        app.phase = Phase::Playing {
            cart: "dino".to_string(),
        };
        app.eject_inner(true);
        for _ in 0..240 {
            app.update(1.0 / 60.0);
            if !matches!(app.phase, Phase::Ejecting { .. }) {
                break;
            }
        }

        match &app.phase {
            Phase::Arcade { screen } => {
                assert_eq!(screen.stage(), crate::arcade::ArcadeStage::Main);
                assert_eq!(
                    screen.filter,
                    crate::arcade::ArcadeFilter::System("CPS-1".into()),
                    "筛选要留着"
                );
                assert_eq!(screen.index, 1, "光标该停在刚玩那块板");
                assert_eq!(app.arcade_boards[screen.index].stem, "dino");
                assert_eq!(screen.credits(), 0, "回 Main 时币要清零");
            }
            other => panic!("应当回到出发那块板的机台界面，实际 {other:?}"),
        }
        assert_eq!(app.arcade_return, None);
    }

    /// 柜面上投的币（`Attract` 的 `credits`）要在开局后交给核心。
    fn panel_with_coins(credits: u8) -> App {
        let mut app = App::new(vec![cart(Platform::Arcade, "sf2")]);
        app.hosted = vec![Platform::Arcade];
        app.arcade_boards = vec![cart(Platform::Arcade, "sf2")];
        let mut screen = crate::arcade::ArcadeScreen::new(Platform::Arcade);
        // 非 FREE PLAY：START 会扣掉一枚，模拟"投币机器"。
        screen.free_play = false;
        screen.stage = crate::arcade::Stage::Attract {
            credits,
            coin_t: 0.0,
            coin_anim: 0.0,
            blink: 0.0,
        };
        app.phase = Phase::Arcade { screen };
        app
    }

    /// 面板上的币不能只停在柜子的 `CREDIT n` 上：核心根本不知道玩家投过钱。
    /// FBNeo 的投币输入是 SELECT，所以开局后要按脉冲逐枚补给游戏。
    #[test]
    fn the_coins_inserted_on_the_panel_reach_the_core() {
        let mut app = panel_with_coins(2);
        app.arcade_start();
        assert_eq!(app.arcade_coins_pending(), 2, "面板上的两枚币要记下来");
        assert!(matches!(app.phase, Phase::Inserting { .. }));
        // 生产中由 `session` 在核心就绪时回调；这里直接放它进 Playing。
        if let Phase::Inserting { core_ready, .. } = &mut app.phase {
            *core_ready = true;
        }

        let mut edges: Vec<Millis> = Vec::new();
        let mut was_down = false;
        for _ in 0..240 {
            app.update(1.0 / 60.0);
            let down = app.arcade_coin_down();
            if down && !was_down {
                edges.push(app.now());
            }
            was_down = down;
        }

        assert!(matches!(app.phase, Phase::Playing { .. }), "游戏没起来");
        assert_eq!(edges.len(), 2, "两枚币应当各补一次 SELECT：{edges:?}");
        assert_eq!(app.arcade_coins_pending(), 0, "补完就没欠账了");
        assert!(!app.arcade_coin_down(), "补完之后 SELECT 要松开");
        assert!(
            edges[1] - edges[0] >= ARCADE_COIN_GAP_MS,
            "两枚币之间要留空隙，别连成一个长按：{edges:?}"
        );
        assert!(
            edges[0] >= ARCADE_COIN_DELAY_MS,
            "第一枚别投得太早，核心还在开机自检：{edges:?}"
        );
    }

    /// 核心没起来：面板上投过的币原数退回，别让玩家白投。
    #[test]
    fn a_core_failure_gives_the_panel_credit_back() {
        let mut app = panel_with_coins(2);
        app.arcade_start();
        app.on_core_failed();

        match &app.phase {
            Phase::Arcade { screen } => {
                assert_eq!(screen.stage(), crate::arcade::ArcadeStage::Attract);
                assert_eq!(screen.credits(), 2, "两枚币要退回柜面");
            }
            other => panic!("应当回到 attract，实际 {other:?}"),
        }
        assert_eq!(app.arcade_coins_pending(), 0, "退回之后就不该再补发");
        assert!(!app.arcade_coin_down());
    }

    /// 投币动画只画在投币门附近：整段不越出柜体，也不碰 CRT 与网格。
    #[test]
    fn the_coin_animation_stays_around_the_coin_door() {
        let parts = slot_ui::cabinet::preview_parts(
            slot_ui::cabinet::Rect::new(20.0, 56.0, 310.0, 376.0),
            slot_ui::cabinet::CabinetKind::Arcade,
        );
        let faces = ArcadeFaces {
            coin: Some((TexId::from_raw(1), 24, 24)),
            coin_ring: Some((TexId::from_raw(2), 48, 48)),
            coin_plus: Some((TexId::from_raw(3), 20, 12)),
            ..Default::default()
        };
        let mut seen_coin = false;
        let mut seen_ring = false;
        let mut seen_plus = false;
        for step in 0..=60 {
            let anim = crate::arcade::COIN_ANIM_SECS * (1.0 - step as f32 / 60.0);
            let mut out = Vec::new();
            App::draw_coin_fx(&mut out, parts.coin, anim, &faces);
            for draw in &out {
                let (x, y, w, h) = match *draw {
                    Draw::Rect { x, y, w, h, .. } | Draw::Tex { x, y, w, h, .. } => (x, y, w, h),
                    _ => continue,
                };
                let ring = matches!(*draw, Draw::Tex { tex, .. } if tex == TexId::from_raw(2));
                match *draw {
                    Draw::Tex { tex, .. } if tex == TexId::from_raw(1) => seen_coin = true,
                    Draw::Tex { tex, .. } if tex == TexId::from_raw(2) => seen_ring = true,
                    Draw::Tex { tex, .. } if tex == TexId::from_raw(3) => seen_plus = true,
                    _ => {}
                }
                // 光环贴图四边有留白：按可见半径（COIN_RING_RADIUS）折回去再判。
                let (cx, cy) = (x + w / 2.0, y + h / 2.0);
                let (hw, hh) = if ring {
                    let r = w * slot_ui::cabinet::COIN_RING_RADIUS / 2.0;
                    (r, r)
                } else {
                    (w / 2.0, h / 2.0)
                };
                assert!(
                    cx - hw >= parts.body.x && cx + hw <= parts.body.right(),
                    "投币特效横向越出柜体：{draw:?}"
                );
                assert!(
                    cy - hh >= parts.body.y && cy + hh <= parts.body.bottom(),
                    "投币特效纵向越出柜体：{draw:?}"
                );
                assert!(
                    cy - hh >= parts.screen.bottom(),
                    "投币特效盖到 CRT 了：{draw:?}"
                );
            }
        }
        assert!(seen_coin, "没有画金币");
        assert!(seen_ring, "没有画火花环");
        assert!(seen_plus, "没有画「+1」");
        // 计时为 0 时什么都不画。
        let mut out = Vec::new();
        App::draw_coin_fx(&mut out, parts.coin, 0.0, &faces);
        assert!(out.is_empty(), "动画结束后不该留下任何绘制");
    }

    /// 信息卡必须是"插槽卡"：顶部有槽口，咬合时 LED 绿、槽口里有卡带顶边 +
    /// 金手指反光线；空槽时 LED 灰、没有卡带顶边。
    #[test]
    fn the_info_card_draws_a_slot_with_a_seated_cart() {
        fn slot_app(stage: crate::arcade::Stage) -> App {
            let mut app = App::new(vec![cart(Platform::Arcade, "dino")]);
            app.arcade_boards = vec![cart(Platform::Arcade, "dino")];
            let mut screen = crate::arcade::ArcadeScreen::new(Platform::Arcade);
            screen.stage = stage;
            app.phase = Phase::Arcade { screen };
            app
        }
        let is_rect = |draw: &Draw, x: f32, y: f32, w: f32, h: f32| {
            matches!(draw, Draw::Rect { x: rx, y: ry, w: rw, h: rh, .. }
                if (*rx - x).abs() < 0.5
                    && (*ry - y).abs() < 0.5
                    && (*rw - w).abs() < 0.5
                    && (*rh - h).abs() < 0.5)
        };
        let led_green = |draw: &Draw| {
            matches!(draw, Draw::Rect { w, h, colour, .. }
                if *w <= 5.0 && *h <= 5.0 && colour[0] < 0.45 && colour[1] > 0.75 && colour[2] > 0.4)
        };
        let led_dim = |draw: &Draw| {
            matches!(draw, Draw::Rect { w, h, colour, .. }
                if *w <= 5.0 && *h <= 5.0 && colour[2] >= colour[0] && colour[0] < 0.35 && colour[1] < 0.35)
        };
        // 咬合条 = 卡带顶边（13px 高），不是架位上 PCB 的金手指。
        let seated_lip = |draw: &Draw| {
            matches!(draw, Draw::Rect { y, h, .. }
                if (*y - 307.0).abs() < 0.5 && (*h - 13.0).abs() < 0.5)
        };

        // 咬合：槽口 + 绿 LED + 咬合条（就绪态 = attract）。
        let docked = slot_app(crate::arcade::Stage::Attract {
            credits: 0,
            coin_t: 0.0,
            coin_anim: 0.0,
            blink: 0.0,
        });
        let mut out = Vec::new();
        docked.draw_arcade(&mut out);
        assert!(
            out.iter().any(|draw| is_rect(draw, 356.0, 320.0, 348.0, 20.0)),
            "信息卡顶部没有槽口"
        );
        assert!(out.iter().any(led_green), "咬合时 LED 应是绿色");
        assert!(
            out.iter().any(seated_lip),
            "槽口里没有卡带顶边（咬合条）"
        );

        // 空槽：灰 LED、没有咬合条。
        let empty = slot_app(crate::arcade::Stage::Main);
        let mut out = Vec::new();
        empty.draw_arcade(&mut out);
        assert!(
            out.iter().any(|draw| is_rect(draw, 356.0, 320.0, 348.0, 20.0)),
            "空槽时槽口也该在"
        );
        assert!(out.iter().any(led_dim), "空槽时 LED 应是灰色");
        assert!(
            !out.iter().any(seated_lip),
            "空槽里不该有卡带顶边（咬合条）"
        );
    }
}

#[cfg(test)]
mod notification_stack_tests {
    use super::*;

    fn stacked_app() -> App {
        let mut app = App::new(Vec::new());
        app.phase = Phase::Shelf;
        let now = app.now();
        app.hud.set_alarm(true, now);
        app.say_notice("同步完成", "已拉取版本 7");
        app.hud.toast(Toast::StateSaved, now);
        app.hud.show(HudKind::Volume, 50, false, now);
        app
    }

    #[test]
    fn the_top_stack_orders_alarm_notice_toast_bar() {
        let app = stacked_app();
        let alarm_h = slot_ui::notice::NOTICE_H;
        let notice_h = slot_ui::notice::NOTICE_H;
        let toast_h = slot_ui::toast_box(Toast::StateSaved).1 as f32;
        let alarm_y = slot_ui::TOAST_TOP;
        let notice_y = alarm_y + alarm_h + 8.0;
        let toast_y = notice_y + notice_h + 8.0;
        let bar_y = toast_y + toast_h + 8.0;

        assert_eq!(app.notice_top(), Some(notice_y));
        assert_eq!(app.toast_top(), Some(toast_y));
        assert!(app.top_notification_up());

        let mut out = Vec::new();
        app.draw_top_hud(&mut out);
        assert!(
            out.iter()
                .any(|d| matches!(*d, Draw::Rect { y, .. } if (y - alarm_y).abs() < 0.01)),
            "the alarm is not in the top row"
        );
        assert!(
            out.iter()
                .any(|d| matches!(*d, Draw::Rect { y, .. } if (y - bar_y).abs() < 0.01)),
            "the control bar is not under the toast row"
        );
    }

    #[test]
    fn a_lone_toast_starts_at_the_top() {
        let mut app = App::new(Vec::new());
        app.phase = Phase::Shelf;
        let now = app.now();
        app.hud.toast(Toast::StateSaved, now);
        assert_eq!(app.toast_top(), Some(slot_ui::TOAST_TOP));
        assert_eq!(app.notice_top(), None);
        assert!(app.top_notification_up());
    }

    #[test]
    fn a_plain_shelf_has_no_top_stack() {
        let mut app = App::new(Vec::new());
        app.phase = Phase::Shelf;
        assert!(!app.top_notification_up());
        assert_eq!(app.notice_top(), None);
        assert_eq!(app.toast_top(), None);
    }
}

#[cfg(test)]
mod transfer_nav_tests {
    use super::*;

    fn cart(platform: Platform, stem: &str) -> Cart {
        Cart {
            platform,
            stem: stem.to_string(),
            rom: PathBuf::from(format!("Games/{}/{stem}.zip", platform.dir_name())),
            label: None,
            title: stem.to_uppercase(),
            code: String::new(),
            shell: None,
            model: Default::default(),
            front: None,
        }
    }

    /// The matching screen is a dialog over the quick menu: opening it must not
    /// drop the page, and B / 返回 must come back to that page rather than to
    /// the shelf.
    #[test]
    fn closing_the_matching_screen_returns_to_the_quick_menu_page() {
        let mut app = App::new(vec![cart(Platform::Gba, "emerald")]);
        app.phase = Phase::QuickMenu {
            row: QuickRow::CartTransfer,
        };
        app.open_cart_transfer();
        assert!(app.transfer_menu_open(), "the matching dialog did not open");
        assert!(
            matches!(app.phase, Phase::QuickMenu { .. }),
            "opening the dialog left the quick menu: {:?}",
            app.phase
        );

        app.close_cart_transfer();
        assert!(!app.transfer_menu_open(), "the dialog stayed up");
        assert!(
            matches!(app.phase, Phase::QuickMenu { .. }),
            "closing the dialog did not return to the menu: {:?}",
            app.phase
        );
    }

    /// The same dialog opened from the shelf still closes onto the shelf.
    #[test]
    fn a_shelf_matching_screen_still_closes_to_the_shelf() {
        let mut app = App::new(vec![cart(Platform::Gba, "emerald")]);
        app.phase = Phase::Shelf;
        app.open_cart_transfer();
        assert!(app.transfer_menu_open());
        assert!(matches!(app.phase, Phase::Shelf));
        app.close_cart_transfer();
        assert!(matches!(app.phase, Phase::Shelf));
    }
}

#[cfg(test)]
mod control_platform_tests {
    use super::*;

    #[test]
    fn a_platform_row_opens_the_mapping_page_for_that_platform() {
        let mut app = App::new(Vec::new());
        app.phase = Phase::QuickMenu {
            row: QuickRow::ButtonLayout,
        };
        app.open_quick_row(QuickRow::ControlPlatformGba);
        assert_eq!(app.controls_platform, Some(Platform::Gba));
        assert!(
            matches!(app.phase, Phase::QuickMenu { row } if QuickRow::CONTROLS.contains(&row)),
            "the platform row did not open the mapping page: {:?}",
            app.phase
        );
    }

    #[test]
    fn the_default_entry_edits_the_fallback_map() {
        let mut app = App::new(Vec::new());
        app.controls_platform = Some(Platform::Gb);
        app.open_quick_row(QuickRow::ControlPlatformDefault);
        assert_eq!(app.controls_platform, None);
    }

    #[test]
    fn editing_one_platform_leaves_the_others_on_their_own_map() {
        let mut app = App::new(Vec::new());
        let original = app.controls.game(GameButton::A);

        app.controls_platform = Some(Platform::Gba);
        // A on the row opens the capture panel; Y is staged, M ends the capture
        // and A confirms, which is the same path the device takes.
        app.begin_control_capture(QuickRow::ControlA, GameButton::A);
        app.capture_control_input(Action::GbaDown(Btn::Y));
        app.capture_control_input(Action::QuickMenu);
        app.confirm_control_input(Action::GbaDown(Btn::A));
        let gba = app.controls.game_for(Platform::Gba, GameButton::A);
        assert_ne!(gba, original, "the GBA row did not change");
        assert_eq!(
            app.controls.game_for(Platform::Fc, GameButton::A),
            original,
            "the Famicom map picked up the GBA edit"
        );
        // The untouched GBA rows came from the fallback map.
        assert_eq!(
            app.controls.game_for(Platform::Gba, GameButton::B),
            app.controls.game(GameButton::B)
        );
        // The fallback map itself is untouched.
        assert_eq!(app.controls.game(GameButton::A), original);
    }

    #[test]
    fn b_on_the_mapping_page_steps_back_to_the_platform_list() {
        let mut app = App::new(Vec::new());
        app.controls_platform = Some(Platform::Gba);
        app.phase = Phase::QuickMenu {
            row: QuickRow::ControlUp,
        };
        app.quick_menu_input(QuickRow::ControlUp, Action::GbaDown(Btn::B));
        assert!(
            matches!(app.phase, Phase::QuickMenu { row } if QuickRow::CONTROL_PLATFORMS.contains(&row)),
            "B did not return to the 机种 list: {:?}",
            app.phase
        );
    }
}

#[cfg(test)]
mod arcade_key_tests {
    use super::*;

    fn cart(platform: Platform, stem: &str) -> Cart {
        Cart {
            platform,
            stem: stem.to_string(),
            rom: PathBuf::from(format!("Games/{}/{stem}.zip", platform.dir_name())),
            label: None,
            title: stem.to_uppercase(),
            code: String::new(),
            shell: None,
            model: Default::default(),
            front: None,
        }
    }

    fn cabinet_app() -> App {
        let mut app = App::new(vec![cart(Platform::Gba, "emerald")]);
        app.hosted = vec![Platform::Arcade];
        app.arcade_boards = vec![
            cart(Platform::Arcade, "sf2"),
            cart(Platform::Arcade, "dino"),
            cart(Platform::Arcade, "ffight"),
        ];
        app.phase = Phase::Arcade {
            screen: crate::arcade::ArcadeScreen::new(Platform::Arcade),
        };
        app
    }

    fn board_index(app: &App) -> usize {
        match &app.phase {
            Phase::Arcade { screen } => screen.index,
            other => panic!("not on the cabinet screen: {other:?}"),
        }
    }

    #[test]
    fn the_xy_shoulder_layout_never_eats_real_x_y_buttons() {
        use slot_store::{ButtonLayout, Platform};

        let mut app = App::new(Vec::new());
        app.state.button_layout = ButtonLayout::XyShoulders;
        // Machines without X/Y keep the shortcut...
        for platform in [Platform::Gba, Platform::Gb, Platform::Gbc, Platform::Fc] {
            assert_eq!(
                app.button_layout_for(platform),
                ButtonLayout::XyShoulders,
                "{platform:?} lost its XY-as-LR switch"
            );
        }
        // ...and the ones that own X/Y ignore it, so the face buttons stay put.
        for platform in [Platform::Sfc, Platform::Md, Platform::Arcade, Platform::Neogeo] {
            assert_eq!(
                app.button_layout_for(platform),
                ButtonLayout::Off,
                "{platform:?} had its X/Y swallowed by the shoulder layout"
            );
        }
        // A shoulder swap is still allowed on those machines.
        app.state.button_layout = ButtonLayout::Both;
        assert_eq!(
            app.button_layout_for(Platform::Sfc),
            ButtonLayout::Off,
            "the XY half of Both leaked onto the Super Famicom"
        );
    }

    #[test]
    fn the_noisy_diagnostic_lines_follow_the_log_level_file() {
        use crate::linkcfg::LogLevel;

        let d = tempfile::tempdir().expect("tempdir");
        let mut app = App::new(Vec::new());
        // No card root yet: the device sets it before the first key.
        assert!(!app.debug_logging(), "debug logging was on without a card");

        app.root = Some(d.path().to_path_buf());
        // The default level is info, so the noisy lines stay quiet...
        crate::linkcfg::write_log_level(d.path(), LogLevel::Info).expect("write level");
        assert!(!app.debug_logging(), "info still printed the noisy lines");
        // ...and debug turns them on.
        crate::linkcfg::write_log_level(d.path(), LogLevel::Debug).expect("write level");
        assert!(app.debug_logging(), "debug did not enable the noisy lines");
    }

    #[test]
    fn a_vertical_board_is_turned_into_portrait_while_it_runs() {
        use slot_store::arcade_dat::{Catalog, Entry, Orientation};

        let entry = |set: &str, orientation| Entry {
            set: set.to_string(),
            title: set.to_uppercase(),
            system: "CPS2".to_string(),
            year: "1993".to_string(),
            players: 2,
            orientation,
            parent: String::new(),
            is_bios: false,
        };
        let mut app = cabinet_app();
        app.set_platform(Platform::Arcade);
        app.arcade_catalog = Some(Catalog::from_entries(
            Platform::Arcade,
            vec![
                entry("sf2", Orientation::Horizontal),
                entry("dino", Orientation::Vertical),
                entry("ffight", Orientation::Horizontal),
            ],
        ));

        // Landscape board: the canvas stays as the machine defines it.
        assert_eq!(app.frame_size(), (384, 224));
        assert!(!app.tate());

        // Move to the vertical board and start it.
        app.arcade_input(Action::GbaDown(Btn::Right));
        let view = app.arcade_view().expect("no arcade view");
        assert!(view.vertical, "the DAT says dino is vertical");
        if let Phase::Arcade { screen } = &mut app.phase {
            screen.free_play = true;
            screen.stage = crate::arcade::Stage::Attract {
                credits: 0,
                coin_t: 0.0,
                coin_anim: 0.0,
                blink: 0.0,
            };
        }
        app.arcade_input(Action::GbaDown(Btn::Start));
        assert!(
            matches!(app.phase, Phase::Inserting { .. }),
            "START did not launch the board"
        );

        // The running picture is portrait and needs no bezel mask.
        assert!(app.tate(), "a vertical board is not in TATE mode");
        assert_eq!(app.frame_size(), (224, 384), "the canvas was not turned");
        assert_eq!(app.picture_rect(), [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(
            app.source_rect(),
            [0.0, 0.0, 1.0, 1.0],
            "the landscape crop table sliced the turned picture"
        );
    }

    /// Start the board at `index` straight from the cabinet: FREE PLAY, attract,
    /// START.  Leaves the app in `Inserting` with `arcade_return` set.
    fn launch_board(app: &mut App, index: usize) {
        if let Phase::Arcade { screen } = &mut app.phase {
            screen.index = index;
            screen.free_play = true;
            screen.stage = crate::arcade::Stage::Attract {
                credits: 0,
                coin_t: 0.0,
                coin_anim: 0.0,
                blink: 0.0,
            };
        }
        app.arcade_input(Action::GbaDown(Btn::Start));
        assert!(
            matches!(app.phase, Phase::Inserting { .. }),
            "START did not launch the board"
        );
    }

    /// A catalog where every board is horizontal: the shipped platform pack's
    /// DAT really carries no orientation, so this is the production case.
    fn horizontal_catalog() -> slot_store::arcade_dat::Catalog {
        use slot_store::arcade_dat::{Catalog, Entry, Orientation};

        let entry = |set: &str| Entry {
            set: set.to_string(),
            title: set.to_uppercase(),
            system: "CPS2".to_string(),
            year: "1993".to_string(),
            players: 2,
            orientation: Orientation::Horizontal,
            parent: String::new(),
            is_bios: false,
        };
        Catalog::from_entries(
            Platform::Arcade,
            vec![entry("sf2"), entry("dino"), entry("ffight")],
        )
    }

    #[test]
    fn the_core_rotation_turns_a_board_the_dat_calls_horizontal() {
        let mut app = cabinet_app();
        app.set_platform(Platform::Arcade);
        app.arcade_catalog = Some(horizontal_catalog());
        launch_board(&mut app, 0);

        // The core has not answered yet: the DAT says horizontal, so no TATE.
        assert_eq!(app.core_rotation(), None);
        assert!(!app.tate());

        // FBNeo asks for a TATE turn at load.  This is the only signal the
        // shipped pack can give: its DAT has no orientation field at all.
        app.set_core_rotation(Some(1));
        assert!(app.tate(), "the core's TATE request was ignored");
        assert_eq!(app.frame_size(), (224, 384), "the canvas was not turned");
        assert_eq!(app.picture_rect(), [0.0, 0.0, 1.0, 1.0]);
        assert!(
            !app.tate_flip(),
            "rotation 1 is the forward turn, not the mirrored one"
        );

        // A mirrored board asks for 3, which is the other turn.
        app.set_core_rotation(Some(3));
        assert!(app.tate());
        assert!(
            app.tate_flip(),
            "rotation 3 must turn the picture the other way"
        );
        app.state.tate_flip = true;
        assert!(
            !app.tate_flip(),
            "the manual 竖屏方向 switch still has the last word"
        );

        // A core that explicitly says "no turn" overrules a stale DAT row.
        app.set_core_rotation(Some(0));
        assert!(!app.tate(), "rotation 0 must win over the DAT");
        assert_eq!(app.frame_size(), (384, 224));
    }

    #[test]
    fn a_core_that_never_asked_leaves_the_dat_in_charge() {
        use slot_store::arcade_dat::{Catalog, Entry, Orientation};

        let entry = |set: &str, orientation| Entry {
            set: set.to_string(),
            title: set.to_uppercase(),
            system: "CPS2".to_string(),
            year: "1993".to_string(),
            players: 2,
            orientation,
            parent: String::new(),
            is_bios: false,
        };
        let mut app = cabinet_app();
        app.set_platform(Platform::Arcade);
        app.arcade_catalog = Some(Catalog::from_entries(
            Platform::Arcade,
            vec![
                entry("sf2", Orientation::Horizontal),
                entry("dino", Orientation::Vertical),
                entry("ffight", Orientation::Horizontal),
            ],
        ));
        launch_board(&mut app, 1);

        // A core without rotation support (or one that never asks) keeps the
        // DAT's answer alive.
        assert_eq!(app.core_rotation(), None);
        assert!(app.tate(), "a vertical DAT row must still turn the picture");

        // But once such a core says "no turn", the DAT is ignored.
        app.set_core_rotation(Some(0));
        assert!(!app.tate());
    }

    #[test]
    fn a_horizontal_arcade_board_keeps_the_landscape_canvas() {
        use slot_store::arcade_dat::{Catalog, Entry, Orientation};

        let mut app = cabinet_app();
        app.set_platform(Platform::Arcade);
        app.arcade_catalog = Some(Catalog::from_entries(
            Platform::Arcade,
            vec![Entry {
                set: "sf2".to_string(),
                title: "SF2".to_string(),
                system: "CPS2".to_string(),
                year: "1993".to_string(),
                players: 2,
                orientation: Orientation::Horizontal,
                parent: String::new(),
                is_bios: false,
            }],
        ));
        app.arcade_input(Action::GbaDown(Btn::R1));
        app.arcade_input(Action::GbaDown(Btn::R1));
        if let Phase::Arcade { screen } = &mut app.phase {
            screen.index = 0;
            screen.free_play = true;
            screen.stage = crate::arcade::Stage::Attract {
                credits: 0,
                coin_t: 0.0,
                coin_anim: 0.0,
                blink: 0.0,
            };
        }
        app.arcade_input(Action::GbaDown(Btn::Start));
        assert!(!app.tate(), "a landscape board entered TATE mode");
        assert_eq!(app.frame_size(), (384, 224));
    }

    #[test]
    fn the_cabinet_rack_switches_only_on_the_shoulders() {
        let mut app = App::new(vec![cart(Platform::Gba, "emerald")]);
        app.hosted = vec![Platform::Arcade];
        app.shelves = shelves_of(app.library.clone(), &app.state, &app.hosted);
        let cabinet = app
            .shelves
            .iter()
            .position(|(rack, _)| rack.is_cabinet())
            .expect("no cabinet rack");
        app.shelf_at = cabinet;
        let at = |app: &App| app.shelf_at;

        // Left/Right used to walk the ring from the cabinet; now they do nothing.
        app.apply(Action::GbaDown(Btn::Left));
        app.apply(Action::GbaUp(Btn::Left));
        assert_eq!(at(&app), cabinet, "Left moved off the cabinet rack");
        app.apply(Action::GbaDown(Btn::Right));
        app.apply(Action::GbaUp(Btn::Right));
        assert_eq!(at(&app), cabinet, "Right moved off the cabinet rack");

        // The shoulders still switch racks.
        app.apply(Action::GbaDown(Btn::L1));
        assert_ne!(at(&app), cabinet, "L1 did not switch racks");
    }

    #[test]
    fn left_right_move_one_and_the_shoulders_switch_machine() {
        let mut app = cabinet_app();
        assert_eq!(board_index(&app), 0);

        // ←/→ 选游戏，一次一格。
        app.arcade_input(Action::GbaDown(Btn::Right));
        assert_eq!(board_index(&app), 1, "→ did not move the selection");
        app.arcade_input(Action::GbaDown(Btn::Left));
        assert_eq!(board_index(&app), 0, "← did not move the selection back");

        // ↑/↓ 换行：一次跨 GRID_COLS（3）格；5 块板时 0 + 3 = 3。
        app.arcade_boards.push(cart(Platform::Arcade, "extra1"));
        app.arcade_boards.push(cart(Platform::Arcade, "extra2"));
        app.arcade_input(Action::GbaDown(Btn::Down));
        assert_eq!(board_index(&app), 3, "↓ did not move a row");
        app.arcade_input(Action::GbaDown(Btn::Up));
        assert_eq!(board_index(&app), 0, "↑ did not move a row back");

        // L1/R1：和书架一致——切到相邻机种；相邻是另一台柜子时直接进那台街机。
        let mut app = cabinet_app();
        app.hosted = vec![Platform::Arcade, Platform::Neogeo];
        app.library.push(cart(Platform::Neogeo, "mslug"));
        app.shelves = shelves_of(app.library.clone(), &app.state, &app.hosted);
        app.shelf_at = app
            .shelves
            .iter()
            .position(|(rack, _)| rack.cabinet() == Some(Platform::Arcade))
            .expect("the arcade cabinet rack");
        app.arcade_input(Action::GbaDown(Btn::R1));
        match &app.phase {
            Phase::Arcade { screen } => assert_eq!(screen.platform, Platform::Neogeo),
            other => panic!("R1 did not switch to the other cabinet: {other:?}"),
        }
        app.arcade_input(Action::GbaDown(Btn::L1));
        match &app.phase {
            Phase::Arcade { screen } => assert_eq!(screen.platform, Platform::Arcade),
            other => panic!("L1 did not switch back: {other:?}"),
        }
    }

    /// 切到柜子这一架时不再显示柜子页，直接进街机主界面。
    #[test]
    fn switching_to_a_cabinet_opens_the_arcade_screen() {
        let mut app = cabinet_app();
        app.hosted = vec![Platform::Arcade];
        app.shelves = shelves_of(app.library.clone(), &app.state, &app.hosted);
        app.phase = Phase::Shelf;
        app.shelf_at = app
            .shelves
            .iter()
            .position(|(rack, _)| rack.platform() == Some(Platform::Gba))
            .expect("the GBA rack");
        let cabinet = app
            .shelves
            .iter()
            .position(|(rack, _)| rack.is_cabinet())
            .expect("the arcade cabinet rack");

        app.switch_shelf(1);

        assert_eq!(app.shelf_at, cabinet, "did not land on the cabinet rack");
        assert!(
            matches!(app.phase, Phase::Arcade { .. }),
            "the cabinet shelf page showed instead of the arcade screen: {:?}",
            app.phase
        );
    }

    /// 空槽里 B 不再退出街机：换机种走 L1/R1（柜子页已经不再单独显示）。
    #[test]
    fn b_does_nothing_on_the_empty_arcade_screen() {
        let mut app = cabinet_app();
        app.hosted = vec![Platform::Arcade];
        app.shelves = shelves_of(app.library.clone(), &app.state, &app.hosted);
        app.shelf_at = app
            .shelves
            .iter()
            .position(|(rack, _)| rack.cabinet() == Some(Platform::Arcade))
            .expect("the arcade cabinet rack");
        app.phase = Phase::Arcade {
            screen: crate::arcade::ArcadeScreen::new(Platform::Arcade),
        };
        app.arcade_input(Action::GbaUp(Btn::B));
        assert!(
            matches!(app.phase, Phase::Arcade { .. }),
            "B left the arcade: {:?}",
            app.phase
        );
    }

    /// 没有简介的板：长按 B 什么也不会发生，所以按下就要说一句，不能闷着。
    #[test]
    fn b_says_so_when_the_board_has_no_intro() {
        let mut app = cabinet_app();
        // 简介已经读出来了，只是空：`arcade_intro` 是 `Some` + 零行。
        app.arcade_intro = Some((Platform::Arcade, 0, Vec::new()));

        app.arcade_input(Action::GbaDown(Btn::B));

        assert_eq!(app.toast(), Some(Toast::NoIntro), "长按 B 在无简介的板上没有反馈");
        assert!(
            app.arcade_b_held.is_none(),
            "没有简介就别开始计时，进度条会骗人"
        );
        app.arcade_input(Action::GbaUp(Btn::B));
        assert_eq!(app.toast(), Some(Toast::NoIntro), "松手不该把提示吃掉");
    }

    /// 有简介的板照旧：按下开始计时，不弹提示。
    #[test]
    fn b_starts_the_hold_when_the_board_has_an_intro() {
        let mut app = cabinet_app();
        app.arcade_intro = Some((Platform::Arcade, 0, vec!["第一行".to_string()]));

        app.arcade_input(Action::GbaDown(Btn::B));

        assert!(app.arcade_b_held.is_some(), "有简介时长按 B 要开始计时");
        assert_eq!(app.toast(), None, "有简介还弹'没有简介'");
    }

    /// CRT 视频：卡上 `Info/Arcade/<stem>.mp4` 存在就播，否则退回封面。
    #[test]
    fn the_arcade_crt_video_comes_from_the_selected_board() {
        let card = tempfile::tempdir().expect("tempdir");
        let root = card.path();
        std::fs::create_dir_all(root.join("Info/Arcade")).unwrap();
        std::fs::write(root.join("Info/Arcade/sf2.mp4"), b"fake mp4").unwrap();
        let mut app = cabinet_app();
        app.root = Some(root.to_path_buf());
        app.arcade_boards = vec![cart(Platform::Arcade, "sf2")];
        app.phase = Phase::Arcade {
            screen: crate::arcade::ArcadeScreen::new(Platform::Arcade),
        };
        assert_eq!(
            app.arcade_video_path(),
            Some(root.join("Info/Arcade/sf2.mp4"))
        );
        // 不在街机相位时没有视频。
        app.phase = Phase::Shelf;
        assert_eq!(app.arcade_video_path(), None);
    }

    #[test]
    fn m_opens_the_menu_over_the_cabinet_and_returns_to_it() {
        let mut app = cabinet_app();
        app.arcade_input(Action::GbaDown(Btn::Right));
        assert_eq!(board_index(&app), 1);

        app.arcade_input(Action::QuickMenu);
        assert!(
            matches!(app.phase, Phase::QuickMenu { .. }),
            "M did not open the menu on the cabinet screen: {:?}",
            app.phase
        );
        assert!(app.arcade_paused.is_some(), "the cabinet screen was not kept");

        app.quick_menu_input(QuickRow::MAIN[0], Action::GbaDown(Btn::B));
        assert!(
            matches!(app.phase, Phase::Arcade { .. }),
            "closing the menu dropped out of the cabinet: {:?}",
            app.phase
        );
        assert_eq!(board_index(&app), 1, "the board selection was lost");
    }

    #[test]
    fn the_attract_labels_sit_on_their_own_scrims() {
        let mut app = cabinet_app();
        if let Phase::Arcade { screen } = &mut app.phase {
            screen.free_play = true;
            screen.stage = crate::arcade::Stage::Attract {
                credits: 2,
                coin_t: 0.0,
                coin_anim: 0.0,
                blink: 0.1,
            };
        }
        app.arcade_faces.insert_coin = Some((TexId::from_raw(70), 180, 20));
        app.arcade_faces.credit = Some((TexId::from_raw(71), 120, 14));
        app.arcade_faces.free_play = Some((TexId::from_raw(72), 90, 12));

        let mut out = Vec::new();
        app.draw_arcade(&mut out);
        let scrims = out
            .iter()
            .filter(|draw| match draw {
                Draw::Rect { colour, .. } => {
                    (colour[0]).abs() < 0.01
                        && (colour[1]).abs() < 0.01
                        && (colour[2]).abs() < 0.01
                        && (colour[3] - 0.45).abs() < 0.01
                }
                _ => false,
            })
            .count();
        assert_eq!(scrims, 3, "each attract label needs its own scrim: {scrims}");
    }

    #[test]
    fn the_cabinet_crt_follows_the_selected_board() {
        let d = tempfile::tempdir().expect("tempdir");
        // The convention is Labels/<platform.dir_name()>/<stem>.png.
        let labels = d.path().join("Labels").join(Platform::Arcade.dir_name());
        std::fs::create_dir_all(&labels).expect("labels dir");
        let cover = labels.join("dino.png");
        std::fs::write(&cover, b"not really a png").expect("cover");

        let mut app = cabinet_app();
        app.root = Some(d.path().to_path_buf());
        // The first board (sf2) has no artwork: the placeholder stays.
        assert_eq!(app.arcade_cover_path(), None);
        // Moving to dino picks up its label art.
        app.arcade_input(Action::GbaDown(Btn::Right));
        assert_eq!(board_index(&app), 1);
        assert_eq!(app.arcade_cover_path(), Some(cover));
        // Without a card there is nothing to read.
        app.root = None;
        assert_eq!(app.arcade_cover_path(), None);
    }

    #[test]
    fn a_cabinet_launch_shows_a_loading_bar_until_the_core_is_ready() {
        let mut app = cabinet_app();
        app.arcade_play = Some(ArcadePlay {            title: "DINO".to_string(),
            meta: "CPS1 · 1993".to_string(),
            free_play: false,
            vertical: false,
        });
        app.arcade_return = Some(crate::arcade::ArcadeScreen::new(Platform::Arcade));
        app.arcade_faces.loading = Some((TexId::from_raw(80), 200, 18));

        let frame = |app: &mut App| {
            let mut out = Vec::new();
            app.draw(&mut out);
            out
        };
        let fill_at = |out: &[Draw]| {
            out.iter()
                .filter_map(|draw| match draw {
                    // The track itself is 360 wide; the fill is what grows.
                    Draw::Rect { w, h, .. } if (*h - 6.0).abs() < 0.01 && *w < 359.0 => Some(*w),
                    _ => None,
                })
                .next()
        };

        app.phase = Phase::Inserting {
            cart: "dino".to_string(),
            t: 0.20,
            core_ready: false,
            resumed: false,
            clean: false,
        };
        let out = frame(&mut app);
        assert!(
            out.iter()
                .any(|draw| matches!(draw, Draw::Tex { tex, .. } if *tex == TexId::from_raw(80))),
            "the loading label was not drawn"
        );
        let early = fill_at(&out).expect("no loading track");
        assert!(early > 0.0 && early < 360.0, "fill {early} is not partial");

        // A slower core (still loading past INSERT_S) keeps filling to ~95 %.
        app.phase = Phase::Inserting {
            cart: "dino".to_string(),
            t: 2.0,
            core_ready: false,
            resumed: false,
            clean: false,
        };
        let out = frame(&mut app);
        let late = fill_at(&out).expect("no loading track");
        assert!(late > early, "the bar did not grow: {early} -> {late}");
        assert!(late < 360.0, "the bar must not claim to be finished");

        // A cartridge insert has its own feedback and no loading bar.
        app.arcade_return = None;
        app.phase = Phase::Inserting {
            cart: "dino".to_string(),
            t: 0.20,
            core_ready: false,
            resumed: false,
            clean: false,
        };
        let out = frame(&mut app);
        assert!(
            !out.iter()
                .any(|draw| matches!(draw, Draw::Tex { tex, .. } if *tex == TexId::from_raw(80))),
            "the arcade loading bar leaked into a cart insert"
        );
    }

    #[test]
    fn an_uploaded_backdrop_reaches_the_shelf() {
        let mut app = App::new(vec![cart(Platform::Gba, "emerald")]);
        app.shelves = shelves_of(app.library.clone(), &app.state, &[]);
        app.shelf_at = 0;
        let tex = TexId::from_raw(91);

        let full_screen_tex = |app: &App| {
            let mut out = Vec::new();
            app.draw(&mut out);
            out.iter().any(|draw| {
                matches!(draw, Draw::Tex { tex: id, w, h, .. }
                    if *id == tex && (*w - OUT_W as f32).abs() < 0.01 && (*h - OUT_H as f32).abs() < 0.01)
            })
        };

        // Nothing uploaded: the console ground, no full-screen texture.
        assert!(!full_screen_tex(&app), "the shelf drew a backdrop nobody set");

        // A per-machine backdrop is drawn over the ground.  The shelf at this
        // index owns the kind, so use that one (index 0 is the recents rack).
        let kind = app.shelves[app.shelf_at].0.collection_kind();
        app.set_collection_backdrop(kind, Some(tex));
        assert!(
            full_screen_tex(&app),
            "the uploaded backdrop never reached the shelf"
        );

        // Removing it falls back to the flat ground again.
        app.set_collection_backdrop(kind, None);
        assert!(!full_screen_tex(&app), "the removed backdrop still draws");
    }

    #[test]
    fn the_arcade_plaque_only_shows_while_a_cabinet_game_runs() {
        let mut app = cabinet_app();
        assert!(app.arcade_plaque().is_none(), "no game is running yet");

        app.arcade_play = Some(ArcadePlay {            title: "DINO".to_string(),
            meta: "CPS1 · 1993".to_string(),
            free_play: true,
            vertical: false,
        });
        app.arcade_return = Some(crate::arcade::ArcadeScreen::new(Platform::Arcade));
        app.phase = Phase::Playing {
            cart: "dino".to_string(),
        };
        app.screen = 1.0;
        assert_eq!(
            app.arcade_plaque(),
            Some(("DINO".to_string(), "CPS1 · 1993 · FREE PLAY".to_string()))
        );

        // Inserting (before the game is up) and a cartridge game have no plaque.
        app.phase = Phase::Inserting {
            cart: "dino".to_string(),
            t: 0.1,
            core_ready: false,
            resumed: false,
            clean: false,
        };
        assert!(app.arcade_plaque().is_none());
        app.phase = Phase::Playing {
            cart: "dino".to_string(),
        };
        app.arcade_return = None;
        assert!(app.arcade_plaque().is_none(), "a cart game drew the plaque");
    }

    #[test]
    fn the_arcade_plaque_leaves_after_its_two_and_a_bit_seconds() {
        let mut app = cabinet_app();
        app.arcade_play = Some(ArcadePlay {            title: "DINO".to_string(),
            meta: "CPS1 · 1993".to_string(),
            free_play: false,
            vertical: false,
        });
        app.arcade_return = Some(crate::arcade::ArcadeScreen::new(Platform::Arcade));
        app.phase = Phase::Playing {
            cart: "dino".to_string(),
        };
        app.screen = 1.0;
        app.arcade_faces.plaque_title = Some((TexId::from_raw(90), 200, 18));
        app.arcade_faces.plaque_meta = Some((TexId::from_raw(91), 200, 18));

        let opaque_rects = |app: &App| {
            let mut out = Vec::new();
            app.draw(&mut out);
            out.iter()
                .filter(|draw| match draw {
                    Draw::Rect { colour, .. } => colour[3] > 0.05,
                    _ => false,
                })
                .count()
        };

        app.arcade_play_at = app.now();
        app.update(0.30);
        let up = opaque_rects(&app);
        assert!(up >= 6, "the plaque did not draw: {up} rects");

        // Past the window (2.6 s) nothing is left.
        app.update(2.5);
        let gone = opaque_rects(&app);
        assert_eq!(gone, 0, "the plaque outlived its timer: {gone} rects");
    }

    #[test]
    fn the_grid_names_the_current_page() {
        let mut app = cabinet_app();
        let view = app.arcade_view().expect("no arcade view");
        assert_eq!(view.titles, ["SF2", "DINO", "FFIGHT"]);
        assert_eq!(view.index, 0);

        // Four boards still fit on the first page of eight.
        app.arcade_boards.push(cart(Platform::Arcade, "1944"));
        app.arcade_input(Action::GbaDown(Btn::Right));
        app.arcade_input(Action::GbaDown(Btn::Right));
        let view = app.arcade_view().expect("no arcade view");
        assert_eq!(view.index, 2);
        assert_eq!(view.titles, ["SF2", "DINO", "FFIGHT", "1944"]);
        assert_eq!(view.count, 4);
    }

    #[test]
    fn the_grid_pages_six_at_a_time() {
        let mut app = cabinet_app();
        for n in 4..=11 {
            app.arcade_boards.push(cart(Platform::Arcade, &format!("b{n}")));
        }
        assert_eq!(app.arcade_boards.len(), 11);

        // 一页 6 张：右键翻过第 6 格时页跟随选中项。
        for _ in 0..6 {
            app.arcade_input(Action::GbaDown(Btn::Right));
        }
        let view = app.arcade_view().expect("no arcade view");
        assert_eq!(view.index, 6);
        assert_eq!(view.titles.len(), 5, "page 2 holds the last five");
        assert_eq!(view.titles[0], "B7");

        for _ in 0..6 {
            app.arcade_input(Action::GbaDown(Btn::Left));
        }
        let view = app.arcade_view().expect("no arcade view");
        assert_eq!(view.index, 0);
        assert_eq!(view.titles.len(), 6, "page 1 holds six");
    }

    #[test]
    fn the_menu_closes_to_the_shelf_when_the_pack_vanished() {
        let mut app = cabinet_app();
        app.arcade_input(Action::QuickMenu);
        assert!(matches!(app.phase, Phase::QuickMenu { .. }));

        // The platform pack is uninstalled while the menu is open.
        app.hosted.clear();
        app.quick_menu_input(QuickRow::MAIN[0], Action::GbaDown(Btn::B));
        assert!(
            matches!(app.phase, Phase::Shelf),
            "a cabinet with no pack came back: {:?}",
            app.phase
        );
    }
}

#[cfg(test)]
mod turbo_row_tests {
    use super::*;

    /// 用户反馈：按键页的「连发按键（GBA）」在左右切换时没有反应。
    /// 根因是「XY 替代 LR」会把连发遮成 off，旧的开关逻辑又拒绝写 true。
    #[test]
    fn the_turbo_row_still_switches_when_xy_takes_the_shoulders() {
        let mut app = App::new(Vec::new());
        app.state.button_layout = slot_store::ButtonLayout::XyShoulders;
        app.state.turbo = false;
        assert!(!app.turbo(), "the XY layout masks turbo");

        // 左右切一次：让出 XY 替代布局，打开连发。
        app.change_setting(QuickRow::Turbo, true);
        assert_eq!(
            app.state.button_layout,
            slot_store::ButtonLayout::Off,
            "turbo did not clear the XY layout"
        );
        assert!(app.state.turbo);
        assert!(app.turbo(), "the row still reads OFF after enabling");

        // 再切一次：关闭。
        app.change_setting(QuickRow::Turbo, true);
        assert!(!app.state.turbo);
        assert!(!app.turbo());
    }

    /// 反方向也要成立：打开 XY 替代 LR 时连发自动关闭。
    #[test]
    fn the_xy_layout_still_turns_turbo_off() {
        let mut app = App::new(Vec::new());
        app.state.turbo = true;
        app.change_setting(QuickRow::ControlPreset, true); // Off → SwapShoulders
        app.change_setting(QuickRow::ControlPreset, true); // → XyShoulders
        assert_eq!(app.state.button_layout, slot_store::ButtonLayout::XyShoulders);
        assert!(!app.state.turbo, "XY替代LR 应当自动关掉连发");
    }
}
