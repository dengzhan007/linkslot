use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use slot_gfx::{Compositor, Draw, ScreenEffect, TexId};

const PAPER: &[u8] = include_bytes!("../assets/paper.png");
use slot_i18n::Language;
use slot_input::{InputSource, Millis, SourceEvent, SourceId};
use slot_power::{Platform, Power};
use slot_store::{format_stamp, Platform as CartPlatform};
use slot_ui::{
    about_face, about_thanks_face, arrows_hint_face, badge_face, bezel_face, cart_shadow, cart_shadow_for,
    chip_face_for,
    cart_face, chip_shadow_face, gb_cart_shadow, hhmm, hint_face, icon_face,
    large_word_face, menu_face,
    photo_face, quick_background_face, quick_caret_face_state, quick_card_face, quick_icon_face,
    quick_label_face_state,
    quick_legend_faces, quick_number_face, quick_page_meta_face, quick_title_face,
    quick_title_text_face, quick_value_face,
    rebuild_count_face, rebuild_title_face,
    set_clock_hint_face, socket_face, status_face, title_face, toast_face,
    wallpaper_face,
    word_face, AboutFields, AboutPage, CartFace, GbShell, Icon, LinkBadge,
    PowerChoice, QuickMenuFaces, QuickRow, QuickValue, RebuildScreen, Toast, UndoFace, ALERT_PX,
    BOLT_PX,
    HUD_ICON_PX,
};

use crate::app::{
    App, GameIntroFaces, GameMenu, LinkRow, Phase, SyncFace, SyncFaces, SyncTexts, TransferFaces,
};
use crate::build_info::Build;
use crate::bt_job::BtKind;
use crate::cart_faces::CartFaces;
use crate::face_builder::FaceBuilder;
use crate::label_cache::{self, Rebuild};
use crate::link_art_builder::LinkArtBuilder;
use crate::link_screen::{LinkSprites, Sprite};
use crate::link_start::{LinkFail, LinkStep};
use crate::session::Session;
use crate::wallpaper;

const DOZE_TIMEOUT: Duration = Duration::from_secs(180);

const ALERT_INK: [u8; 3] = [0xf0, 0xb4, 0x3c];

/// The shelf-sync overlay text sizes, in 720x480 pixels.
const SYNC_TITLE_PX: f32 = 26.0;
const SYNC_TITLE_MAX_W: f32 = 420.0;
const SYNC_SUBTITLE_PX: f32 = 15.0;
const SYNC_SUBTITLE_MAX_W: f32 = 420.0;
const SYNC_BANNER_PX: f32 = 24.0;
const SYNC_BANNER_MAX_W: f32 = 460.0;
const SYNC_RAIL_PX: f32 = 16.0;
const SYNC_RAIL_MAX_W: f32 = 68.0;
const SYNC_FOOTER_PX: f32 = 13.0;
const SYNC_FOOTER_MAX_W: f32 = 400.0;
const SYNC_PERCENT_PX: f32 = 15.0;
const SYNC_PERCENT_MAX_W: f32 = 56.0;

/// Which language the baked [`UiFaces`] belong to, and which build is in
/// flight.
///
/// Switching the language has to re-rasterise every quick-menu label, value,
/// title, icon tile and legend hint; that takes long enough to be worth a
/// background thread, which in turn needs a rule for "a second switch arrived
/// while the first build was still running".  That rule lives here rather than
/// in the render loop so it can be tested without a GL context.
#[derive(Default)]
pub struct FacesLang {
    /// The language the textures currently on screen were built for.
    baked: Option<Language>,
    /// `(language, generation)` of the build the worker thread is running.
    building: Option<(Language, u64)>,
    /// Bumped once per scheduled build, so a late result can be recognised.
    generation: u64,
}

impl FacesLang {
    pub fn baked(&self) -> Option<Language> {
        self.baked
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn is_building(&self) -> bool {
        self.building.is_some()
    }

    /// Asks for a build of `lang`, returning its generation when one is needed.
    ///
    /// `None` means "nothing to do": either the textures already match, or a
    /// build is already running.  The second case is what keeps twenty quick
    /// left/right presses down to a single rebuild — the build that is running
    /// finishes in some language, and the next call notices the mismatch and
    /// schedules exactly one more.
    pub fn want(&mut self, lang: Language) -> Option<u64> {
        if self.building.is_some() || self.baked == Some(lang) {
            return None;
        }
        Some(self.begin(lang))
    }

    /// Records a build that is about to start, unconditionally.
    pub fn begin(&mut self, lang: Language) -> u64 {
        self.generation += 1;
        self.building = Some((lang, self.generation));
        self.generation
    }

    /// The worker went away without answering; allow the next frame to retry.
    pub fn abandon(&mut self) {
        self.building = None;
    }

    /// A worker finished.  Returns `false` when the result is stale and the
    /// faces should be dropped rather than shown.
    pub fn finish(&mut self, generation: u64) -> bool {
        let Some((lang, wanted)) = self.building else {
            return false;
        };
        if wanted != generation {
            return false;
        }
        self.building = None;
        self.baked = Some(lang);
        true
    }

    /// The textures were built on this thread because the worker could not be
    /// spawned, so there is nothing in flight any more.
    pub fn baked_now(&mut self, lang: Language) {
        self.building = None;
        self.baked = Some(lang);
    }
}

/// CPU-side rasterised/decoded RGBA buffers for the initial shelf frame.
/// Built before the EGL surface opens (e.g. while the boot animation is
/// playing) so `upload_boot_faces` only pays for `glTexImage2D`.
/// Tiny subset of menu textures needed to open the power menu immediately on
/// frame 1 without waiting for the full background `UiFaces` rasterisation.
struct PrebakedPowerFaces {
    shutdown: Vec<UndoFace>,
    power_cards: [UndoFace; 2],
    power_labels: Vec<[UndoFace; 2]>,
    power_icons: Vec<[CartFace; 2]>,
    power_title: UndoFace,
    power_panel: UndoFace,
}

impl PrebakedPowerFaces {
    fn build(lang: Language) -> Self {
        Self {
            shutdown: PowerChoice::ALL
                .iter()
                .map(|c| {
                    menu_face(match c {
                        PowerChoice::Restart => slot_i18n::t(lang, "device.app.power.restarting"),
                        PowerChoice::PowerOff => {
                            slot_i18n::t(lang, "device.app.power.powering_off")
                        }
                    })
                })
                .collect(),
            power_cards: [false, true].map(slot_ui::power_card_face),
            power_labels: PowerChoice::ALL
                .iter()
                .map(|c| [false, true].map(|lit| slot_ui::power_label_face(*c, lit, lang)))
                .collect(),
            power_icons: PowerChoice::ALL
                .iter()
                .map(|c| [false, true].map(|lit| slot_ui::power_icon_face(*c, lit, lang)))
                .collect(),
            power_title: slot_ui::power_title_face(lang),
            power_panel: slot_ui::power_panel_face(),
        }
    }

    fn upload(self, app: &mut App, compositor: &mut Compositor) {
        let mut up = |f: UndoFace| (compositor.create_texture(f.w, f.h, &f.rgba), f.w, f.h);
        let lines = self.shutdown.into_iter().map(&mut up).collect();
        let power_cards = self.power_cards.map(&mut up);
        let power_labels = self
            .power_labels
            .into_iter()
            .map(|v| v.map(&mut up))
            .collect();
        let power_icons = self
            .power_icons
            .into_iter()
            .map(|v| {
                v.map(|f| {
                    up(UndoFace {
                        rgba: f.rgba,
                        w: f.w,
                        h: f.h,
                    })
                })
            })
            .collect();
        let power_title = up(self.power_title);
        let power_panel = up(self.power_panel);
        app.set_shutdown_faces(lines);
        app.set_power_menu_faces(power_cards, power_labels, power_icons, power_title);
        app.set_power_panel_face(power_panel);
    }
}

struct PrebakedBootFaces {
    canvas: slot_ui::Canvas,
    lang: Language,
    paper: Option<(u32, Vec<u8>)>,
    icons: Vec<CartFace>,
    alert: CartFace,
    hint: UndoFace,
    cart_shadow: CartFace,
    gb_notched: CartFace,
    gb_rounded: CartFace,
    platform_shadows: Vec<(slot_store::Platform, slot_store::CartModel, CartFace)>,
    bolt: CartFace,
    star: UndoFace,
    wifi: CartFace,
    bt: CartFace,
    backdrop: UndoFace,
    vignette: UndoFace,
    wallpaper: Option<Vec<u8>>,
}

struct EarlyPrebakePartA {
    wallpaper: Option<Vec<u8>>,
    ink: [u8; 3],
    icons: Vec<CartFace>,
    alert: CartFace,
    bolt: CartFace,
    star: UndoFace,
    wifi: CartFace,
    bt: CartFace,
    wall_ms: f64,
    hud_ms: f64,
}

struct EarlyPrebakePartB {
    vignette: UndoFace,
    paper: Option<(u32, Vec<u8>)>,
    cart_shadow: CartFace,
    gb_notched: CartFace,
    gb_rounded: CartFace,
    backdrop: UndoFace,
    ms: f64,
}

/// Pure-canvas/root boot textures pre-baked on two background threads while the
/// main thread runs `DevicePlatform::new`, `Session::boot_with`, and
/// `DeviceInput::open`, overlapping ~250 ms of single-threaded startup.
pub struct EarlyBootPrebake {
    canvas: slot_ui::Canvas,
    part_a: Option<std::thread::JoinHandle<EarlyPrebakePartA>>,
    part_b: Option<std::thread::JoinHandle<EarlyPrebakePartB>>,
}

impl EarlyBootPrebake {
    pub fn spawn(root: PathBuf, canvas: slot_ui::Canvas, seed: u64) -> Self {
        let part_a = std::thread::Builder::new()
            .name("slot-prebake-a".into())
            .spawn(move || {
                slot_ui::set_canvas(canvas);
                let t_wall = Instant::now();
                let picked = crate::theme_pack::active(&root)
                    .and_then(|pack| pack.wallpaper())
                    .or_else(|| wallpaper::pick(&root, seed));
                let wallpaper = picked
                    .as_deref()
                    .and_then(wallpaper_face)
                    .or_else(|| Some(slot_ui::cabinet_wallpaper_face().rgba));
                let wall_ms = t_wall.elapsed().as_secs_f64() * 1000.0;
                let t_hud = Instant::now();
                let ink = slot_ui::switch_style::ink();
                let icons = Icon::ALL
                    .iter()
                    .map(|i| icon_face(*i, HUD_ICON_PX, ink))
                    .collect();
                let alert = icon_face(Icon::Alert, ALERT_PX, ALERT_INK);
                let bolt = icon_face(Icon::Charging, BOLT_PX, ink);
                let star = slot_ui::favorite_star_face();
                let wifi = slot_ui::wifi_face(slot_ui::WIFI_PX, ink);
                let bt = slot_ui::bt_face(slot_ui::BT_PX, ink);
                let hud_ms = t_hud.elapsed().as_secs_f64() * 1000.0;
                EarlyPrebakePartA {
                    wallpaper,
                    ink,
                    icons,
                    alert,
                    bolt,
                    star,
                    wifi,
                    bt,
                    wall_ms,
                    hud_ms,
                }
            })
            .ok();
        let part_b = std::thread::Builder::new()
            .name("slot-prebake-b".into())
            .spawn(move || {
                slot_ui::set_canvas(canvas);
                let t0 = Instant::now();
                let vignette = slot_ui::wallpaper_vignette_face();
                let paper = Frontend::decode_paper();
                let cart_shadow = cart_shadow();
                let gb_notched = gb_cart_shadow(GbShell::Notched);
                let gb_rounded = gb_cart_shadow(GbShell::Rounded);
                let backdrop = slot_ui::shelf_backdrop_face();
                let ms = t0.elapsed().as_secs_f64() * 1000.0;
                EarlyPrebakePartB {
                    vignette,
                    paper,
                    cart_shadow,
                    gb_notched,
                    gb_rounded,
                    backdrop,
                    ms,
                }
            })
            .ok();
        Self {
            canvas,
            part_a,
            part_b,
        }
    }
}

/// Duration of the shelf title / generated-label title fade-in.
pub const TITLE_FADE: Duration = Duration::from_millis(200);
/// Incoming title glint sweeps the text during this part of the landing fade,
/// then fades out over the remaining 40 ms.
pub const TITLE_GLINT: Duration = Duration::from_millis(160);
/// Vertical settle distance of the incoming title during a Waiting fade.
pub const TITLE_RISE_PX: f32 = 3.0;

/// Ease-out cubic for the 200 ms title reveal: 0 -> 0, 100 ms -> 0.875, 200 ms -> 1.
pub fn title_fade_alpha(elapsed: Duration) -> f32 {
    let t = (elapsed.as_secs_f32() / TITLE_FADE.as_secs_f32()).clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Frame of the 1.40 s / 25 fps warm-gold skeleton loop to draw at `elapsed`.
pub fn skeleton_frame_at(elapsed: Duration) -> u32 {
    let frame_ms = slot_ui::SHELF_SKELETON_FRAME_MS as u64;
    ((elapsed.as_millis() as u64 / frame_ms) % slot_ui::SHELF_SKELETON_FRAMES as u64) as u32
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevealOrigin {
    Waiting,
    Fallback,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevealTarget {
    Full,
    Fallback,
}

/// Pure title reveal state machine, shared by the top shelf title and the
/// generated cart labels.  Default `Complete` keeps every old caller/test on
/// the pre-existing immediate-title behaviour; the boot loops explicitly call
/// `begin_wait()` to show the skeleton until the full face is ready.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum TitleReveal {
    #[default]
    Complete,
    Waiting,
    Fading {
        started: Instant,
        origin: RevealOrigin,
        target: RevealTarget,
    },
    Fallback,
}

impl TitleReveal {
    /// Enter the waiting state (boot only).  Repeated calls are no-ops.
    pub fn begin_wait(&mut self) -> bool {
        if !matches!(self, TitleReveal::Complete) {
            return false;
        }
        *self = TitleReveal::Waiting;
        true
    }

    /// The full face became ready: fade from Waiting or upgrade from Fallback.
    /// Returns true only when a new fade actually starts.
    pub fn begin_full(&mut self, now: Instant) -> bool {
        match *self {
            TitleReveal::Waiting => {
                *self = TitleReveal::Fading {
                    started: now,
                    origin: RevealOrigin::Waiting,
                    target: RevealTarget::Full,
                };
                true
            }
            TitleReveal::Fallback => {
                *self = TitleReveal::Fading {
                    started: now,
                    origin: RevealOrigin::Fallback,
                    target: RevealTarget::Full,
                };
                true
            }
            TitleReveal::Fading {
                target: RevealTarget::Fallback,
                ..
            } => {
                *self = TitleReveal::Fading {
                    started: now,
                    origin: RevealOrigin::Fallback,
                    target: RevealTarget::Full,
                };
                true
            }
            TitleReveal::Complete | TitleReveal::Fading { .. } => false,
        }
    }

    /// The embedded-face fallback starts fading in (once, only from Waiting).
    pub fn begin_fallback(&mut self, now: Instant) -> bool {
        if !matches!(self, TitleReveal::Waiting) {
            return false;
        }
        *self = TitleReveal::Fading {
            started: now,
            origin: RevealOrigin::Waiting,
            target: RevealTarget::Fallback,
        };
        true
    }

    /// Promote a finished fade to Complete/Fallback.  Returns the target when
    /// the state settled on this call.
    pub fn settle(&mut self, now: Instant) -> Option<RevealTarget> {
        let TitleReveal::Fading {
            started, target, ..
        } = *self
        else {
            return None;
        };
        if now.saturating_duration_since(started) < TITLE_FADE {
            return None;
        }
        *self = match target {
            RevealTarget::Full => TitleReveal::Complete,
            RevealTarget::Fallback => TitleReveal::Fallback,
        };
        Some(target)
    }

    /// Immediately finish an in-flight fade (used on user interaction so the
    /// transition wins no fights with selection/insert/menu input).
    pub fn snap(&mut self) -> bool {
        let TitleReveal::Fading { target, .. } = *self else {
            return false;
        };
        *self = match target {
            RevealTarget::Full => TitleReveal::Complete,
            RevealTarget::Fallback => TitleReveal::Fallback,
        };
        true
    }

    /// Incoming title alpha (0 in Waiting).  Outgoing fallback alpha is
    /// `1 - prev_alpha`; the skeleton is `1 - incoming` while fading from
    /// Waiting.
    pub fn alpha_at(&self, now: Instant) -> f32 {
        match *self {
            TitleReveal::Complete | TitleReveal::Fallback => 1.0,
            TitleReveal::Waiting => 0.0,
            TitleReveal::Fading { started, .. } => {
                title_fade_alpha(now.saturating_duration_since(started))
            }
        }
    }

    /// Outgoing fallback-title alpha during a Fallback -> Full upgrade fade.
    pub fn prev_alpha_at(&self, now: Instant) -> f32 {
        match *self {
            TitleReveal::Fading {
                started,
                origin: RevealOrigin::Fallback,
                ..
            } => 1.0 - title_fade_alpha(now.saturating_duration_since(started)),
            _ => 0.0,
        }
    }

    /// Skeleton alpha. Waiting shows it at 1.0; a fade from Waiting makes it
    /// exit faster than the incoming title (`(1 - alpha)^2`).
    pub fn skeleton_at(&self, now: Instant) -> f32 {
        match *self {
            TitleReveal::Waiting => 1.0,
            TitleReveal::Fading {
                started,
                origin: RevealOrigin::Waiting,
                ..
            } => {
                let remaining = 1.0 - title_fade_alpha(now.saturating_duration_since(started));
                remaining * remaining
            }
            _ => 0.0,
        }
    }

    /// Pixels the incoming title is still below its final baseline. It settles
    /// from +3 px to 0 during a Waiting fade and stays put for upgrades.
    pub fn title_rise_at(&self, now: Instant) -> f32 {
        match *self {
            TitleReveal::Waiting => TITLE_RISE_PX,
            TitleReveal::Fading {
                started,
                origin: RevealOrigin::Waiting,
                ..
            } => TITLE_RISE_PX * (1.0 - title_fade_alpha(now.saturating_duration_since(started))),
            _ => 0.0,
        }
    }

    /// Gold landing glint `(phase, strength)` for the incoming Full title.
    /// Phase moves 0 -> 1 over 160 ms; strength then fades to zero by 200 ms.
    pub fn title_glint_at(&self, now: Instant) -> Option<(f32, f32)> {
        let TitleReveal::Fading {
            started,
            target: RevealTarget::Full,
            ..
        } = *self
        else {
            return None;
        };
        let elapsed = now.saturating_duration_since(started);
        let seconds = elapsed.as_secs_f32();
        let phase = (seconds / TITLE_GLINT.as_secs_f32()).clamp(0.0, 1.0);
        let strength = if elapsed <= TITLE_GLINT {
            1.0
        } else {
            let tail = (TITLE_FADE - TITLE_GLINT).as_secs_f32();
            (1.0 - (seconds - TITLE_GLINT.as_secs_f32()) / tail).clamp(0.0, 1.0)
        };
        (strength > 0.001).then_some((phase, strength))
    }

    pub fn is_waiting(&self) -> bool {
        matches!(self, TitleReveal::Waiting)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CartFaceFade {
    Idle,
    Pending,
    Fading { started: Instant },
}

pub struct Frontend {
    prebaked_boot: Option<PrebakedBootFaces>,
    ui_faces_armed: bool,
    utility_tex: Option<TexId>,
    /// 游戏内「着色器 / 帧混合」黑框浮层贴图与上次绘制时的状态。
    shader_panel_tex: Option<TexId>,
    shader_panel_shown: Option<(usize, &'static str, &'static str, Language)>,
    notice_tex: Option<TexId>,
    notice_shown: Option<(String, String, Option<u64>, Language)>,
    /// The last HUD toast that was painted; a change logs `slot: toast: …` so a
    /// report of "it says saved but nothing was written" names the toast.
    toast_logged: Option<slot_ui::Toast>,
    /// Picture-freeze probe: the last sampled frame signature and how many frames
    /// have repeated it.  A game that is paused stops changing the picture, but so
    /// do title screens and menus, so this only *measures* before anything claims
    /// a pause.
    freeze_signature: u64,
    freeze_frames: u32,
    freeze_logged: bool,
    /// One-shot first-paint trace. Marks stay in boot_time's in-memory buffer
    /// until the first UI frame is on screen, so they add no SD writes to the
    /// startup critical path. Later frames pay only one boolean check.
    boot_paint_traced: bool,
    boot_paint_tracing: bool,
    /// Hash of the last game frame handed to the compositor, so a host trace
    /// can tell "the core never gave us a new picture" from "the compositor
    /// kept drawing an old one".
    source_hash: u64,
    utility_shown: Option<(
        String,
        Vec<String>,
        usize,
        bool,
        bool,
        Option<String>,
        Option<(usize, usize, bool)>,
        Option<(usize, usize)>,
        Option<slot_ui::room_panel::RoomPanelView>,
        Option<slot_ui::link_status::LinkStatusView>,
    )>,
    /// Whether the current in-game menu opening has queued its overlay draw.
    /// Reset whenever the utility layer is hidden or rebuilt.
    game_menu_presented: bool,
    /// Detail from the first game-menu draw queued this opening; device_app
    /// logs it as `render-menu-presented` only after `surface.swap()` succeeds.
    pending_menu_present: Option<String>,
    guide_tex: Option<TexId>,
    /// Title, block index, first visible line and scroll range of the face.
    guide_shown: Option<(String, usize, usize, usize)>,
    /// The top-stack exit status plate, cached per language; only its slim
    /// accent fill is painted per frame.
    exit_status_tex: Option<TexId>,
    exit_status_lang: Option<slot_i18n::Language>,
    nav_title: Option<TexId>,
    nav_title_shown: String,
    shelf_title_tex: Option<TexId>,
    shelf_title_shown: Option<(String, bool)>,
    /// Outgoing fallback-font title retained only during a Fallback -> Full fade.
    shelf_title_prev_tex: Option<TexId>,
    shelf_title_prev_shown: Option<(String, bool)>,
    /// Cached skeleton face per layout: index 0 = normal 58 px, 1 = compact 24 px.
    shelf_skeleton_tex: [Option<TexId>; 2],
    /// Animation frame currently resident in each cached skeleton texture.
    shelf_skeleton_frame: [Option<u32>; 2],
    /// First time the waiting skeleton was actually drawn (the 1.40 s loop
    /// starts when the user first sees it, not when the process booted).
    skeleton_started: Option<Instant>,
    title_reveal: TitleReveal,
    cart_face_fade: CartFaceFade,
    quick_special_open: bool,
    quick_special_key: Option<(slot_i18n::Language, usize, String)>,
    quick_title_tex: Option<TexId>,
    quick_title_key: Option<(slot_i18n::Language, String)>,
    quick_mods_texs: [Option<TexId>; 2],
    /// Chords drawn on the mapping rows: one texture pair per row.
    quick_chord_texs: Vec<[Option<TexId>; 2]>,
    /// The chord texts those textures were built from.
    quick_chord_key: Option<(Language, Vec<Option<String>>)>,
    quick_version_texs: [Option<TexId>; 2],
    folder_tex: Option<TexId>,
    folder_shown: Option<crate::app::FolderHeader>,
    folder_prev_tex: Option<TexId>,
    folder_prev_shown: Option<crate::app::FolderHeader>,
    /// The transfer room's top-centre card, swapped in for the shelf title.
    transfer_header_tex: Option<TexId>,
    transfer_header_shown: Option<crate::app::TransferHeader>,
    folder_hold_tex: Option<TexId>,
    folder_hold_lang: Option<slot_i18n::Language>,
    session: Session,
    start: Instant,
    last: Instant,
    draws: Vec<Draw>,
    polaroid_texes: Vec<TexId>,
    title_tex: Option<TexId>,
    faces: FaceBuilder,
    cart_faces: CartFaces,
    rebuild: Option<Rebuild>,
    stale_check: Option<std::sync::mpsc::Receiver<Vec<slot_store::Cart>>>,
    label_check_started: bool,
    ui_faces: Option<std::sync::mpsc::Receiver<(u64, UiFaces)>>,
    /// Finished worker result waiting for a frame that is safe to stall on GPU
    /// uploads.  A live MENU press/open menu always renders first.
    ui_faces_ready: Option<(Language, UiFaces)>,
    ui_faces_deferred_logged: bool,
    /// The menu/link/collection art is rasterised off the boot path; the main
    /// thread only uploads it once the worker is done.
    deferred: Option<std::sync::mpsc::Receiver<DeferredFaces>>,
    /// Which language the on-screen menu textures are in.
    faces_lang: FacesLang,
    rebuild_faces: RebuildFaces,
    link_art: Option<LinkArtBuilder>,
    link_art_done: bool,
    power_faces_ready: bool,
    core_asked: Option<String>,
    core_board_tex: Option<TexId>,
    core_lid_tex: Option<TexId>,
    core_built: Option<String>,
    core_picker_title_tex: Option<TexId>,
    core_picker_title_lang: Option<Language>,
    front_deck_shown: Option<String>,
    front_deck_texs: Vec<(TexId, u32, u32)>,
    front_deck_title: Option<(TexId, u32, u32)>,
    front_deck_controls: Vec<(TexId, u32)>,
    front_deck_names: Vec<(TexId, u32, u32)>,
    front_deck_names_key: Option<String>,
    front_deck_counter: Option<(TexId, u32, u32)>,
    front_deck_counter_key: Option<String>,
    front_deck_lang: Option<Language>,
    core_network_tex: Option<TexId>,
    core_network_shown: Option<String>,
    /// CPU-baked first network/sync chip faces. Building these synchronously
    /// cost ~264 ms inside the first shelf paint on the H700, although the
    /// resting shelf never draws them. The worker bakes them off the first
    /// frame; the main thread only uploads them once ready.
    network_chip_preload: Option<(String, std::sync::mpsc::Receiver<NetworkChipFaces>)>,
    network_chip_preload_tried: bool,
    core_gba_sync_tex: Option<TexId>,
    core_fc_sync_tex: Option<TexId>,
    core_md_sync_tex: Option<TexId>,
    sync_picker_tex: Option<TexId>,
    sync_picker_tex_alt: Option<TexId>,
    sync_picker_tex_lit: Option<TexId>,
    sync_picker_slot: bool,
    sync_picker_shown: Option<String>,
    /// The active machine's screen overlay, uploaded from its Overlay folder.
    fc_mask_tex: Option<TexId>,
    /// Which `dir/name` the texture holds, so a platform or selection change
    /// reloads it.
    fc_mask_tex_name: Option<String>,
    /// Set once when the overlay is missing, so the log is not spammed.
    fc_mask_missing: bool,
    /// 当前 `fc_mask_tex_name` 那张遮罩的自定义画面窗口（画布像素、左上原点）。
    /// 只在遮罩重载时读 sidecar；`None` = 自动居中。`!wanted` 时不清理：
    /// 否则重选同一张遮罩（纹理缓存命中、不走重载分支）会丢窗口。
    mask_window: Option<[f32; 4]>,
    /// The menu rows' value faces (file names) and the names they show.
    fc_mask_value_tex: Option<TexId>,
    fc_mask_value_shown: Option<String>,
    gb_mask_value_tex: Option<TexId>,
    gb_mask_value_shown: Option<String>,
    gbc_mask_value_tex: Option<TexId>,
    gbc_mask_value_shown: Option<String>,
    sfc_mask_value_tex: Option<TexId>,
    sfc_mask_value_shown: Option<String>,
    gba_mask_value_tex: Option<TexId>,
    gba_mask_value_shown: Option<String>,
    md_mask_value_tex: Option<TexId>,
    md_mask_value_shown: Option<String>,
    arcade_mask_value_tex: Option<TexId>,
    arcade_mask_value_shown: Option<String>,
    neogeo_mask_value_tex: Option<TexId>,
    neogeo_mask_value_shown: Option<String>,
    bgm_track_value_tex: Option<[(TexId, u32, u32); 2]>,
    bgm_track_value_shown: Option<String>,
    switch_sfx_value_tex: Option<[(TexId, u32, u32); 2]>,
    switch_sfx_value_shown: Option<String>,
    cart_sfx_value_tex: Option<[(TexId, u32, u32); 2]>,
    cart_sfx_value_shown: Option<String>,
    bgm_marquee_faces: Option<[slot_ui::UndoFace; 2]>,
    bgm_marquee_since: std::time::Instant,
    bgm_marquee_shift: usize,
    bgm_marquee_scratch: Vec<u8>,
    undo_tex: Option<TexId>,
    switcher: Switcher,
    clocks: Clocks,
    about: AboutFace,
    quick_clock: QuickClock,
    sync_texts: SyncTextCache,
    wifi_tex: Option<TexId>,
    wifi_shown: Option<String>,
    bt_tex: Option<TexId>,
    bt_shown: Option<String>,
    controllers_tex: Option<TexId>,
    controllers_shown: Option<String>,
    sync_tex: Option<TexId>,
    sync_shown: Option<String>,
    mods_tex: Option<TexId>,
    mods_shown: Option<String>,
    web_tex: Option<TexId>,
    web_shown: Option<(u8, String, usize)>,
    keyboard_panel_tex: Option<TexId>,
    keyboard_panel_size: (u32, u32),
    keyboard_panel_shown: Option<(usize, String, crate::app::KeyboardBar, Language)>,
    keyboard_selection_tex: Option<TexId>,
    keyboard_selection_shown: Option<(usize, usize, usize, Language)>,
    keyboard_input_tex: Option<TexId>,
    keyboard_input_size: (u32, u32),
    keyboard_input_shown: Option<(String, bool, Option<String>)>,
    search_candidate_tex: Option<TexId>,
    search_candidate_shown: Option<(String, Vec<String>, usize, usize, usize, Language)>,
    search_results_tex: Option<TexId>,
    hud_panel_tex: Option<TexId>,
    search_results_shown: Option<(String, usize, usize, Vec<(CartPlatform, String)>, Language)>,
    /// Opaque full-screen textures for the multi-page conflict overlay; the
    /// key is the app's conflict view (page/direction/locks/versions/error).
    conflict_tex: Option<TexId>,
    conflict_shown: Option<slot_ui::conflict::ConflictView>,
    /// Translucent full-screen modal for a manual mod's `mods.choose`.
    mod_choice_tex: Option<TexId>,
    mod_choice_shown: Option<(slot_ui::mod_choice::ModChoiceView, Language)>,
    /// Full-screen system-upgrade confirmation/progress modal.
    upgrade_tex: Option<TexId>,
    upgrade_shown: Option<(slot_ui::mod_choice::ModChoiceView, Language)>,
    ons_install_tex: Option<TexId>,
    ons_install_shown: Option<slot_ui::ons_install::OnsInstallView>,
    apps_tex: Option<TexId>,
    apps_shown: Option<slot_ui::app_cart::AppShelfView>,
    /// 应用架专用键帽图例（随换架键位 / 空货架 / 语言变化重新上传）。
    app_legend_texs: Vec<TexId>,
    app_legend_shown: Option<slot_ui::app_cart::AppLegendKey>,
    /// 应用架顶部动态通知条（启动失败等）的贴图与文案缓存键。
    app_notice_tex: Option<TexId>,
    app_notice_shown: Option<String>,
    intro_video: Option<IntroVideoJob>,
    /// Every GL texture owned by the current intro card.  Deleted together
    /// when the card closes, so opening videos repeatedly cannot grow the
    /// compositor's texture vector without bound.
    intro_texs: Vec<TexId>,
    /// 街机主界面 CRT 里的介绍视频（与弹出介绍页的 `intro_video` 分开）。
    arcade_video: Option<ArcadeVideoJob>,
    /// 当前正在播的视频路径；`None` = CRT 用封面。
    arcade_video_path: Option<PathBuf>,
    /// `sync_arcade` 里按当前选中卡带算出来的视频路径（视图变了才重算）。
    arcade_video_wanted: Option<PathBuf>,
    /// 上一次重查视频文件的时间（Web 上传不会改视图，得每秒自己看一眼）。
    arcade_video_checked: Option<Instant>,
    /// 视频帧纹理；播放时每帧原地更新，CRT 直接画这一张。
    arcade_video_face: Option<(TexId, u32, u32)>,
    transfer_docket: Option<SyncFace>,
    transfer_docket_key: Option<String>,
    transfer_percent: Option<SyncFace>,
    transfer_bytes: Option<SyncFace>,
    transfer_dynamic_key: Option<(u32, u64, u64, bool)>,
    transfer_blank_tex: Option<TexId>,
    transfer_blank_key: Option<String>,
    /// 主界面的文字纹理：与 `ArcadeView` 配套，视图不变就不重建。
    arcade_shown: Option<crate::app::ArcadeView>,
    /// Scratch buffer for the turned TATE frame (kept so we do not allocate a
    /// portrait copy every frame).
    tate_frame: Vec<u8>,
    /// 游戏中机台小牌的纹理（街机相位的 `arcade_texs` 在 Playing 里已被释放）。
    arcade_plaque_title: Option<TexId>,
    arcade_plaque_meta: Option<TexId>,
    arcade_plaque_shown: Option<String>,
    /// 载入条那行字的纹理与缓存键。
    arcade_loading_tex: Option<TexId>,
    arcade_loading_shown: Option<String>,
    arcade_texs: Vec<TexId>,
    /// 投币特效的三张贴图（金币 / 火花环 / 「+1」），整个街机相位共用一套，
    /// 不随 `ArcadeView` 变化重建。
    arcade_fx: Option<(TexId, u32, u32, TexId, u32, u32, TexId, u32, u32)>,
    /// 封面网格的封面纹理 LRU 缓存（路径 → 纹理 + 尺寸 + 访问序号），最多保留
    /// 48 张，来回翻页零解码；离开街机相位时统一释放。
    arcade_cover_cache: HashMap<PathBuf, (TexId, u32, u32, u64)>,
    /// CRT 封面大图 LRU 缓存（最多 24 张），左右切换机台不重复解码 PNG。
    arcade_crt_cache: HashMap<PathBuf, (TexId, u32, u32, u64)>,
    /// 街机页文字贴图 LRU 缓存（最多 96 张），移动光标不重烘未变文字。
    arcade_text_cache: HashMap<(String, u32, u32, u32, [u8; 3], bool), (TexId, u32, u32, u64)>,
    /// X 筛选弹窗整页背景贴图缓存，仅在筛选条/计数/预览文案变化时重烘。
    arcade_modal_cache: Option<(String, (TexId, u32, u32))>,
    arcade_cache_tick: u64,
    /// 服务门的文字纹理（同样按视图签名重建）。
    service_shown: Option<crate::app::ServiceView>,
    service_texs: Vec<TexId>,
}

struct IntroVideoJob {
    demo: PathBuf,
    events: Receiver<crate::intro_video::VideoEvent>,
    /// The one texture reused for every decoded frame.  Avoids creating a
    /// separate GL texture for all 300 frames of a clip.
    texture: Option<TexId>,
    next_frame: Option<Instant>,
}

/// 街机 CRT 玻璃贴图尺寸（4:3，和介绍视频一致）：封面和视频帧都烘成这个
/// 尺寸，上屏时铺满、不留黑边。
const ARCADE_CRT_W: u32 = 320;
const ARCADE_CRT_H: u32 = 240;

/// 街机主界面 CRT 的介绍视频：解码在后台线程里流式吐帧，前台按
/// `duration_ms` 节拍原地更新一张纹理；播完自动从头循环。
struct ArcadeVideoJob {
    events: Receiver<crate::intro_video::VideoEvent>,
    next_frame: Option<Instant>,
    /// 本轮已经收到多少帧；一帧都没收到（解码失败）就不再重试，免得空转。
    frames: u32,
}

/// The rasterised shelf-sync strings, re-uploaded only when the app's text
/// changes (the state machine rebuilds it every frame).
#[derive(Default)]
struct SyncTextCache {
    texts: Option<SyncTexts>,
    title: Option<TexId>,
    subtitle: Option<TexId>,
    banner: Option<TexId>,
    result: Option<TexId>,
    status: Option<TexId>,
    rail_labels: [Option<TexId>; 5],
    progress_left: Option<TexId>,
    progress_right: Option<TexId>,
    completion_hint: Option<SyncFace>,
    return_hint: Option<SyncFace>,
    cancel_hint: Option<SyncFace>,
    cancel_lang: Option<Language>,
}

#[derive(Default)]
struct RebuildFaces {
    title: Option<(TexId, u32, u32)>,
    count: Option<TexId>,
    count_size: (u32, u32),
    shown: Option<usize>,
}

#[derive(Default)]
struct QuickClock {
    dim: Option<TexId>,
    lit: Option<TexId>,
    shown: String,
}

#[derive(Default)]
struct AboutFace {
    tex: Option<TexId>,
    key: Option<(String, String, bool, AboutPage, String)>,
}

#[derive(Default)]
struct Clocks {
    line: Option<TexId>,
    hint: Option<TexId>,
    shelf: Option<TexId>,
    picked: Option<String>,
    shown: String,
    battery: String,
    battery_tex: Option<TexId>,
    platform: (String, [u8; 3]),
    platform_tex: Option<TexId>,
    playtime: String,
    playtime_tex: Option<TexId>,
}

#[derive(Default)]
struct Switcher {
    open: bool,
    titled: Option<String>,
    empty: Option<TexId>,
}

impl Frontend {
    pub fn boot(platform: Box<dyn Platform>) -> Self {
        Self::boot_with(platform, crate::audio::opened_sink())
    }

    pub fn boot_with(platform: Box<dyn Platform>, sink: Box<dyn crate::audio::AudioSink>) -> Self {
        Self::boot_with_options(platform, sink, false)
    }

    pub fn boot_with_options(
        platform: Box<dyn Platform>,
        sink: Box<dyn crate::audio::AudioSink>,
        defer_label_check: bool,
    ) -> Self {
        let now = Instant::now();
        let audio_control = sink.control();
        let cart_faces = CartFaces::spawn(platform.root().to_path_buf());
        crate::boot_time::mark("cart workers");
        let mut session = Session::boot_with(platform.root().to_path_buf(), sink);
        session.app_mut().set_audio_control(audio_control);
        crate::boot_time::mark("session");
        let stale_check = if defer_label_check {
            None
        } else {
            Self::check_labels(platform.root(), session.app().carts().cloned().collect())
        };
        let label_check_started = !defer_label_check;
        session
            .app_mut()
            .set_power(Power::new(platform, DOZE_TIMEOUT));
        Frontend {
            prebaked_boot: None,
            ui_faces_armed: false,
            utility_tex: None, toast_logged: None,
            shader_panel_tex: None, shader_panel_shown: None,
            freeze_signature: 0, freeze_frames: 0, freeze_logged: false, source_hash: 0, utility_shown: None,
            boot_paint_traced: false, boot_paint_tracing: false,
            game_menu_presented: false, pending_menu_present: None,
            notice_tex: None, notice_shown: None,
            guide_tex: None, guide_shown: None,
            exit_status_tex: None,
            exit_status_lang: None,
            nav_title: None, nav_title_shown: String::new(),
            shelf_title_tex: None, shelf_title_shown: None,
            shelf_title_prev_tex: None, shelf_title_prev_shown: None,
            shelf_skeleton_tex: [None; 2],
            shelf_skeleton_frame: [None; 2],
            skeleton_started: None,
            title_reveal: TitleReveal::default(),
            cart_face_fade: CartFaceFade::Idle,
            quick_special_open: false, quick_special_key: None,
            quick_title_tex: None, quick_title_key: None,
            quick_mods_texs: [None; 2], quick_version_texs: [None; 2],
            quick_chord_texs: Vec::new(), quick_chord_key: None,
            folder_tex: None, folder_shown: None,
            folder_prev_tex: None, folder_prev_shown: None,
            transfer_header_tex: None, transfer_header_shown: None,
            folder_hold_tex: None, folder_hold_lang: None,
            session,
            start: now,
            last: now,
            draws: Vec::new(),
            polaroid_texes: Vec::new(),
            title_tex: None,
            faces: FaceBuilder::spawn(),
            cart_faces,
            rebuild: None,
            stale_check,
            label_check_started,
            ui_faces: None,
            ui_faces_ready: None,
            ui_faces_deferred_logged: false,
            deferred: None,
            faces_lang: FacesLang::default(),
            rebuild_faces: RebuildFaces::default(),
            link_art: None,
            link_art_done: false,
            power_faces_ready: false,
            core_asked: None,
            core_board_tex: None,
            core_lid_tex: None,
            core_built: None,
            core_picker_title_tex: None,
            core_picker_title_lang: None,
            front_deck_shown: None,
            front_deck_texs: Vec::new(),
            front_deck_title: None,
            front_deck_controls: Vec::new(),
            front_deck_names: Vec::new(),
            front_deck_names_key: None,
            front_deck_counter: None,
            front_deck_counter_key: None,
            front_deck_lang: None,
            core_network_tex: None,
            core_network_shown: None,
            network_chip_preload: None,
            network_chip_preload_tried: false,
            core_gba_sync_tex: None,
            core_fc_sync_tex: None,
            core_md_sync_tex: None,
            sync_picker_tex: None,
            sync_picker_tex_alt: None,
            sync_picker_tex_lit: None,
            sync_picker_slot: false,
            sync_picker_shown: None,
            fc_mask_tex: None,
            fc_mask_tex_name: None,
            fc_mask_missing: false,
            mask_window: None,
            fc_mask_value_tex: None,
            fc_mask_value_shown: None,
            gb_mask_value_tex: None,
            gb_mask_value_shown: None,
            gbc_mask_value_tex: None,
            gbc_mask_value_shown: None,
            sfc_mask_value_tex: None,
            sfc_mask_value_shown: None,
            gba_mask_value_tex: None,
            gba_mask_value_shown: None,
            md_mask_value_tex: None,
            md_mask_value_shown: None,
            arcade_mask_value_tex: None,
            arcade_mask_value_shown: None,
            neogeo_mask_value_tex: None,
            neogeo_mask_value_shown: None,
            bgm_track_value_tex: None,
            bgm_track_value_shown: None,
            switch_sfx_value_tex: None,
            switch_sfx_value_shown: None,
            cart_sfx_value_tex: None,
            cart_sfx_value_shown: None,
            bgm_marquee_faces: None,
            bgm_marquee_since: std::time::Instant::now(),
            bgm_marquee_shift: usize::MAX,
            bgm_marquee_scratch: Vec::new(),
            undo_tex: None,
            switcher: Switcher::default(),
            clocks: Clocks::default(),
            about: AboutFace::default(),
            quick_clock: QuickClock::default(),
            sync_texts: SyncTextCache::default(),
            wifi_tex: None,
            wifi_shown: None,
            bt_tex: None,
            bt_shown: None,
            controllers_tex: None,
            controllers_shown: None,
            sync_tex: None,
            sync_shown: None,
            mods_tex: None,
            mods_shown: None,
            web_tex: None,
            web_shown: None,
            keyboard_panel_tex: None,
            keyboard_panel_size: (0, 0),
            keyboard_panel_shown: None,
            keyboard_selection_tex: None,
            keyboard_selection_shown: None,
            keyboard_input_tex: None,
            keyboard_input_size: (0, 0),
            keyboard_input_shown: None,
            search_candidate_tex: None,
            search_candidate_shown: None,
            search_results_tex: None,
            hud_panel_tex: None,
            search_results_shown: None,
            conflict_tex: None,
            conflict_shown: None,
            mod_choice_tex: None,
            mod_choice_shown: None,
            upgrade_tex: None,
            upgrade_shown: None,
            ons_install_tex: None,
            ons_install_shown: None,
            apps_tex: None,
            apps_shown: None,
            app_legend_texs: Vec::new(),
            app_legend_shown: None,
            app_notice_tex: None,
            app_notice_shown: None,
            intro_video: None,
            intro_texs: Vec::new(),
            arcade_video: None,
            arcade_video_path: None,
            arcade_video_wanted: None,
            arcade_video_checked: None,
            arcade_video_face: None,
            transfer_docket: None,
            transfer_docket_key: None,
            transfer_percent: None,
            transfer_bytes: None,
            transfer_dynamic_key: None,
            transfer_blank_tex: None,
            transfer_blank_key: None,
            arcade_shown: None,
            tate_frame: Vec::new(),
            arcade_plaque_title: None,
            arcade_plaque_meta: None,
            arcade_plaque_shown: None,
            arcade_loading_tex: None,
            arcade_loading_shown: None,
            arcade_texs: Vec::new(),
            arcade_fx: None,
            arcade_cover_cache: HashMap::new(),
            arcade_crt_cache: HashMap::new(),
            arcade_text_cache: HashMap::new(),
            arcade_modal_cache: None,
            arcade_cache_tick: 0,
            service_shown: None,
            service_texs: Vec::new(),
        }
    }

    fn decode_paper() -> Option<(u32, Vec<u8>)> {
        let mut dec = png::Decoder::new(std::io::Cursor::new(PAPER));
        dec.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = dec.read_info().ok()?;
        let mut buf = vec![0u8; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buf).ok()?;
        if info.color_type != png::ColorType::Grayscale || info.width != info.height {
            return None;
        }
        buf.truncate(info.buffer_size());
        Some((info.width, buf))
    }

    fn upload_paper(compositor: &mut Compositor) {
        if let Some((width, buf)) = Self::decode_paper() {
            compositor.set_paper(width, &buf);
        }
    }

    /// The transfer menu's generic panel is text-only; overlay the role art
    /// selected by the current Host/Join row and hotspot/Wi-Fi mode.
    /// The transfer-mode left panel reuses the live link animation.  The menu
    /// face leaves a transparent viewport; these draw ops sit underneath it, so
    /// anything outside the viewport is hidden by the opaque face.
    fn draw_transfer_anim(&mut self, selected: usize) {
        // The menu face leaves this viewport transparent so the live link art
        // can show through.  Paint an opaque stage first: the shelf behind the
        // menu must never become the animation's background.
        self.draws.push(Draw::Rect {
            x: 40.0,
            y: 164.0,
            w: 308.0,
            h: 194.0,
            colour: [0x14 as f32 / 255.0, 0x14 as f32 / 255.0, 0x18 as f32 / 255.0, 1.0],
        });
        let app = self.session.app();
        let Some(sprites) = app.link_sprites().copied() else {
            return;
        };
        let role = if selected == 1 { LinkRow::Join } else { LinkRow::Host };
        let now = app.now();
        let menu = GameMenu::Working {
            role,
            step: LinkStep::Radio,
            since: now.saturating_sub(900),
        };
        let mut art = Vec::new();
        // Transfer mode is always a network session: use the Wi-Fi/hotspot
        // art rather than the GBA cable/adapter art.  Passing `true` selects
        // the transport-specific single-machine composition here.
        crate::link_screen::draw_link_art_transport(
            menu,
            app.link_kind(),
            app.link_transport(),
            true,
            now,
            &sprites,
            &mut art,
        );
        let (tx, ty, tw, th) = (40.0, 164.0, 308.0, 194.0);
        let crop: (f32, f32, f32, f32) = (168.0, 120.0, 384.0, 232.0);
        let scale: f32 = (tw / crop.2).min(th / crop.3);
        let ox = tx + (tw - crop.2 * scale) / 2.0;
        let oy = ty + (th - crop.3 * scale) / 2.0;
        let map = |x: f32, y: f32| ((x - crop.0) * scale + ox, (y - crop.1) * scale + oy);
        for op in art {
            match op {
                Draw::Rect { x, y, w, h, colour } => {
                    let left = x.max(crop.0);
                    let top = y.max(crop.1);
                    let right = (x + w).min(crop.0 + crop.2);
                    let bottom = (y + h).min(crop.1 + crop.3);
                    if right <= left || bottom <= top {
                        continue;
                    }
                    let (mx, my) = map(left, top);
                    self.draws.push(Draw::Rect {
                        x: mx,
                        y: my,
                        w: (right - left) * scale,
                        h: (bottom - top) * scale,
                        colour,
                    });
                }
                Draw::Tex { x, y, w, h, tex, alpha } => {
                    let (mx, my) = map(x, y);
                    self.draws.push(Draw::Tex {
                        x: mx,
                        y: my,
                        w: w * scale,
                        h: h * scale,
                        tex,
                        alpha,
                    });
                }
                Draw::Turned { x, y, w, h, tex, alpha, turn } => {
                    let (mx, my) = map(x, y);
                    self.draws.push(Draw::Turned {
                        x: mx,
                        y: my,
                        w: w * scale,
                        h: h * scale,
                        tex,
                        alpha,
                        turn,
                    });
                }
                Draw::Game | Draw::Glow | Draw::Shot { .. } => {}
            }
        }
    }

    fn draw_guide(&mut self, compositor: &mut Compositor) {
        let Some(frame) = self.session.app().guide_frame() else {
            self.guide_shown = None;
            return;
        };
        let key = (
            frame.title.clone(),
            frame.section,
            frame.scroll,
            frame.max_scroll,
        );
        if self.guide_shown.as_ref() != Some(&key) {
            let lang = self.session.app().language();
            let face = if let Some(image) = &frame.image {
                slot_ui::guide::image_face(
                    &frame.title,
                    &image.rgba,
                    image.width,
                    image.height,
                    frame.page,
                    frame.pages,
                    lang,
                )
            } else {
                slot_ui::guide::page_face(
                    &frame.title,
                    &frame.lines,
                    frame.scroll,
                    frame.max_scroll,
                    frame.page,
                    frame.pages,
                    lang,
                )
            };
            upload(compositor, &mut self.guide_tex, face);
            self.guide_shown = Some(key);
        }
        if let Some(tex) = self.guide_tex {
            self.draws.push(Draw::Tex {
                x: 0.0,
                y: 0.0,
                w: slot_ui::out_w() as f32,
                h: slot_ui::out_h() as f32,
                tex,
                alpha: 1.0,
            });
        }
    }

    /// Chord rows on the mapping page read `A+B`, which is runtime text: build a
    /// face pair for each row that carries a chord and hand them to the menu.
    /// Count frames whose picture has not changed, for the debug log only.
    ///
    /// A paused game repeats its picture, but so do title screens, menus and
    /// dialogue boxes: this measures how often that happens and for how long, so a
    /// real "the game looks paused" hint can be designed from data instead of
    /// guesswork.
    fn probe_freeze(&mut self, frame: &[u8]) {
        if !self.session.app().debug_logging() {
            return;
        }
        let signature = frame_signature(frame);
        if signature == self.freeze_signature {
            self.freeze_frames = self.freeze_frames.saturating_add(1);
            if self.freeze_frames == 120 && !self.freeze_logged {
                self.freeze_logged = true;
                let cart = self
                    .session
                    .app()
                    .seated_cart()
                    .map(|cart| cart.stem.as_str())
                    .unwrap_or("");
                eprintln!(
                    "slot: freeze: {} frames identical in {} at {:.1} ms",
                    self.freeze_frames,
                    cart,
                    crate::boot_time::ms()
                );
            }
        } else {
            if self.freeze_logged {
                eprintln!(
                    "slot: freeze: over after {} frames in {} at {:.1} ms",
                    self.freeze_frames,
                    self.session
                        .app()
                        .seated_cart()
                        .map(|cart| cart.stem.as_str())
                        .unwrap_or(""),
                    crate::boot_time::ms()
                );
            }
            self.freeze_signature = signature;
            self.freeze_frames = 0;
            self.freeze_logged = false;
        }
    }

    fn sync_quick_chords(&mut self, compositor: &mut Compositor) {
        let app = self.session.app();
        if app.quick_menu().is_none() {
            self.quick_chord_key = None;
            return;
        }
        let lang = app.language();
        let texts: Vec<Option<String>> = QuickRow::ALL
            .iter()
            .map(|row| app.control_chord_text(*row))
            .collect();
        let key = (lang, texts.clone());
        if self.quick_chord_key.as_ref() == Some(&key) {
            return;
        }
        if self.quick_chord_texs.len() != QuickRow::ALL.len() {
            self.quick_chord_texs = vec![[None, None]; QuickRow::ALL.len()];
        }
        let mut faces: Vec<Option<[(TexId, u32, u32); 2]>> = vec![None; QuickRow::ALL.len()];
        for (index, text) in texts.iter().enumerate() {
            let Some(text) = text else {
                continue;
            };
            let dim = slot_ui::quick_value_face(text, false);
            let lit = slot_ui::quick_value_face(text, true);
            let dim_size = (dim.w, dim.h);
            let lit_size = (lit.w, lit.h);
            let dim_tex = upload(compositor, &mut self.quick_chord_texs[index][0], dim);
            let lit_tex = upload(compositor, &mut self.quick_chord_texs[index][1], lit);
            faces[index] = Some([
                (dim_tex, dim_size.0, dim_size.1),
                (lit_tex, lit_size.0, lit_size.1),
            ]);
        }
        self.session.app_mut().set_quick_chord_values(faces);
        self.quick_chord_key = Some(key);
    }

    fn sync_quick_specials(&mut self, compositor: &mut Compositor) {
        if self.session.app().quick_menu().is_none() {
            self.quick_special_open = false;
            return;
        }
        let lang = self.session.app().language();
        let count = self.session.app().quick_mods_count();
        let version = format!("v{}", crate::build_info::Build::current().version);
        let key = (lang, count, version.clone());
        if self.quick_special_open && self.quick_special_key.as_ref() == Some(&key) {
            return;
        }
        let mods_text = slot_i18n::t_args(
            lang,
            "device.quick.value.mods",
            &[("count", &count.to_string())],
        )
        .to_string();
        let mods_dim = slot_ui::quick_value_face(&mods_text, false);
        let mods_lit = slot_ui::quick_value_face(&mods_text, true);
        let version_dim = slot_ui::quick_value_face(&version, false);
        let version_lit = slot_ui::quick_value_face(&version, true);
        let mods_dim_size = (mods_dim.w, mods_dim.h);
        let mods_lit_size = (mods_lit.w, mods_lit.h);
        let version_dim_size = (version_dim.w, version_dim.h);
        let version_lit_size = (version_lit.w, version_lit.h);
        let mods_faces = [
            (
                upload(compositor, &mut self.quick_mods_texs[0], mods_dim),
                mods_dim_size.0,
                mods_dim_size.1,
            ),
            (
                upload(compositor, &mut self.quick_mods_texs[1], mods_lit),
                mods_lit_size.0,
                mods_lit_size.1,
            ),
        ];
        let version_faces = [
            (
                upload(compositor, &mut self.quick_version_texs[0], version_dim),
                version_dim_size.0,
                version_dim_size.1,
            ),
            (
                upload(compositor, &mut self.quick_version_texs[1], version_lit),
                version_lit_size.0,
                version_lit_size.1,
            ),
        ];
        self.session
            .app_mut()
            .set_quick_special_values(mods_faces, version_faces);
        self.quick_special_open = true;
        self.quick_special_key = Some(key);
    }

    fn sync_quick_title(&mut self, compositor: &mut Compositor) {
        let app = self.session.app();
        let lang = app.language();
        let title = app.controller_mapping_title();
        let key = (lang, title.clone().unwrap_or_default());
        if self.quick_title_key.as_ref() == Some(&key) {
            return;
        }
        let face = title.map(|title| {
            let face = quick_title_text_face(&title);
            let size = (face.w, face.h);
            let tex = upload(compositor, &mut self.quick_title_tex, face);
            (tex, size.0, size.1)
        });
        self.session
            .app_mut()
            .set_quick_title_override(face);
        self.quick_title_key = Some(key);
    }

    fn sync_front_deck(&mut self, compositor: &mut Compositor) {
        let lang = self.session.app().language();
        let carts = self.session.app().front_deck_carts();
        let Some(carts) = carts else {
            if self.front_deck_shown.take().is_some() {
                for tex in self.front_deck_texs.drain(..) {
                    compositor.delete_texture(tex.0);
                }
                if let Some((tex, _, _)) = self.front_deck_title.take() {
                    compositor.delete_texture(tex);
                }
                for (tex, _) in self.front_deck_controls.drain(..) {
                    compositor.delete_texture(tex);
                }
                for (tex, _, _) in self.front_deck_names.drain(..) {
                    compositor.delete_texture(tex);
                }
                if let Some((tex, _, _)) = self.front_deck_counter.take() {
                    compositor.delete_texture(tex);
                }
                self.session.app_mut().set_front_deck_faces(Vec::new());
                self.session
                    .app_mut()
                    .set_front_deck_texts(None, Vec::new(), Vec::new(), None);
                self.front_deck_lang = None;
                self.front_deck_names_key = None;
                self.front_deck_counter_key = None;
            }
            return;
        };
        let mut key = String::new();
        for cart in &carts {
            key.push_str(&cart.stem);
            key.push('|');
            if let Some(front) = &cart.front {
                key.push_str(&front.to_string_lossy());
            }
            key.push(';');
        }
        if self.front_deck_shown.as_deref() != Some(key.as_str()) {
            for tex in self.front_deck_texs.drain(..) {
                compositor.delete_texture(tex.0);
            }
            let mut texs = Vec::new();
            for cart in &carts {
                let face = slot_ui::cart_face(cart);
                let tex = compositor.create_texture(face.w, face.h, &face.rgba);
                texs.push((tex, face.w, face.h));
            }
            self.front_deck_texs = texs;
            self.session
                .app_mut()
                .set_front_deck_faces(self.front_deck_texs.clone());
            self.front_deck_shown = Some(key);
        }

        if self.front_deck_lang != Some(lang) {
            if let Some((old, _, _)) = self.front_deck_title.take() {
                compositor.delete_texture(old);
            }
            for (old, _) in self.front_deck_controls.drain(..) {
                compositor.delete_texture(old);
            }
            let ink = [0xf6, 0xe9, 0xcf];
            let title = large_word_face(
                slot_i18n::t(lang, "device.app.front_deck.title"),
                30.0,
                ink,
            );
            let title_size = (title.w, title.h);
            let title = compositor.create_texture(title.w, title.h, &title.rgba);
            self.front_deck_title = Some((title, title_size.0, title_size.1));
            let controls = [
                ("B", "device.app.common.back"),
                ("← →", "device.app.core.switch"),
                ("A", "device.app.front_deck.apply"),
                ("X", "device.app.front_deck.close"),
            ]
            .into_iter()
            .map(|(key, text)| {
                let face = hint_face(key, slot_i18n::t(lang, text));
                let tex = compositor.create_texture(face.w, face.h, &face.rgba);
                (tex, face.w)
            })
            .collect();
            self.front_deck_controls = controls;
            self.front_deck_lang = Some(lang);
            self.front_deck_names_key = None;
        }

        let names = self
            .session
            .app()
            .front_deck_names()
            .unwrap_or_default();
        let names_key = format!("{lang:?}|{}", names.join("\u{1f}"));
        if self.front_deck_names_key.as_deref() != Some(names_key.as_str()) {
            for (old, _, _) in self.front_deck_names.drain(..) {
                compositor.delete_texture(old);
            }
            for name in &names {
                let face = large_word_face(name, 21.0, [0xf6, 0xe9, 0xcf]);
                let tex = compositor.create_texture(face.w, face.h, &face.rgba);
                self.front_deck_names.push((tex, face.w, face.h));
            }
            self.front_deck_names_key = Some(names_key);
        }

        if let Some((count, selected)) = self.session.app().front_deck_status() {
            let counter = format!("{} / {}", selected + 1, count);
            if self.front_deck_counter_key.as_deref() != Some(counter.as_str()) {
                if let Some((old, _, _)) = self.front_deck_counter.take() {
                    compositor.delete_texture(old);
                }
                let face = large_word_face(&counter, 22.0, [0xf6, 0xe9, 0xcf]);
                let size = (face.w, face.h);
                let tex = compositor.create_texture(face.w, face.h, &face.rgba);
                self.front_deck_counter = Some((tex, size.0, size.1));
                self.front_deck_counter_key = Some(counter);
            }
        }

        self.session.app_mut().set_front_deck_texts(
            self.front_deck_title,
            self.front_deck_controls.clone(),
            self.front_deck_names.clone(),
            self.front_deck_counter,
        );
    }

    pub fn upload_faces(&mut self, compositor: &mut Compositor) {
        self.upload_boot_faces(compositor);
        self.upload_deferred_faces(compositor);
        if let Some((generation, faces)) = self.ui_faces.take().and_then(|rx| rx.recv().ok()) {
            self.faces_lang.finish(generation);
            self.place_ui_faces(compositor, faces);
        }
    }

    fn reset_utility_presentation(
        &mut self,
        reason: &str,
        texture_dropped: bool,
        texture_retained: bool,
        gl_name_before: Option<u32>,
        gl_name_after: Option<u32>,
    ) {
        self.utility_shown = None;
        let presented = self.game_menu_presented;
        self.game_menu_presented = false;
        self.pending_menu_present = None;
        if presented && crate::menu_diag::enabled() {
            crate::menu_diag::log(
                "render-menu-clear",
                format!(
                    "reason={reason} texture_dropped={texture_dropped} texture_retained={texture_retained} gl_name_before={} gl_name_after={} presented_before=true",
                    gl_name_text(gl_name_before),
                    gl_name_text(gl_name_after),
                ),
            );
        }
    }

    /// Hide the utility layer while keeping its GL texture allocated.  Only the
    /// presentation key is invalidated, so the next opening must recompose and
    /// upload, but it updates the existing texture instead of creating one.
    fn hide_utility_overlay(&mut self, compositor: &Compositor, reason: &str) {
        let name = self
            .utility_tex
            .and_then(|id| compositor.texture_name(id));
        let retained = self.utility_tex.is_some();
        self.reset_utility_presentation(reason, false, retained, name, name);
    }

    /// Font replacement invalidates pixel content: release the retained GL
    /// texture once so the next menu rebuilds it with the new glyph atlas.
    fn drop_utility_overlay(&mut self, compositor: &mut Compositor, reason: &str) {
        let before = self
            .utility_tex
            .and_then(|id| compositor.texture_name(id));
        let dropped = if let Some(tex) = self.utility_tex.take() {
            compositor.delete_texture(tex);
            true
        } else {
            false
        };
        self.reset_utility_presentation(reason, dropped, false, before, None);
    }

    /// Upload the freshly rasterised utility overlay.  A live retained texture
    /// always takes the update path.  The very first allocation is primed with
    /// an immediate second upload of the same RGBA: on H700 the first upload of
    /// a new utility texture was observed on screen only after a later update.
    /// The diagnostics bracket each GL call and fingerprint the exact pixels.
    fn upload_utility_overlay(&mut self, compositor: &mut Compositor, face: &slot_ui::UndoFace) {
        // Only the in-game menu is the subject of the GL trace; notices and
        // other utility panels retain the low-overhead update path.
        let digest = (self.session.app().utility_is_game_menu() && crate::menu_diag::enabled())
            .then(|| face_digest(&face.rgba));
        let (w, h) = (face.w, face.h);
        match self.utility_tex {
            Some(id) => {
                let Some(digest) = digest else {
                    compositor.update_texture(id, w, h, &face.rgba);
                    return;
                };
                let before = compositor.texture_name(id);
                let _ = compositor.take_gl_errors();
                compositor.update_texture(id, w, h, &face.rgba);
                let errors = compositor.take_gl_errors();
                let after = compositor.texture_name(id);
                log_utility_upload("update", w, h, digest, before, after, &errors);
            }
            None => {
                let Some(digest) = digest else {
                    let id = compositor.create_texture(w, h, &face.rgba);
                    self.utility_tex = Some(id);
                    compositor.update_texture(id, w, h, &face.rgba);
                    return;
                };
                let _ = compositor.take_gl_errors();
                let id = compositor.create_texture(w, h, &face.rgba);
                self.utility_tex = Some(id);
                let errors = compositor.take_gl_errors();
                let after_create = compositor.texture_name(id);
                log_utility_upload("create", w, h, digest, None, after_create, &errors);

                let _ = compositor.take_gl_errors();
                compositor.update_texture(id, w, h, &face.rgba);
                let errors = compositor.take_gl_errors();
                let after_prime = compositor.texture_name(id);
                log_utility_upload(
                    "prime-update",
                    w,
                    h,
                    digest,
                    after_create,
                    after_prime,
                    &errors,
                );
            }
        }
    }

    /// Detail for the device loop to log after the frame carrying a newly
    /// opened in-game menu has actually been submitted to `surface.swap()`.
    pub fn take_pending_menu_present(&mut self) -> Option<String> {
        self.pending_menu_present.take()
    }

    /// Current title reveal state (for tests/diagnostics).
    pub fn title_reveal(&self) -> TitleReveal {
        self.title_reveal
    }

    /// Normal boot: hide the dynamic title and generated cart-label titles
    /// until the card's full face is ready (or the fallback timeout fires).
    /// Explicit rather than automatic so old callers/tests stay `Complete`.
    pub fn begin_title_wait(&mut self) {
        if self.title_reveal.begin_wait() {
            self.skeleton_started = None;
            self.session
                .app_mut()
                .begin_cart_label_rebuild(slot_ui::LabelTitleMode::Hidden, false);
            crate::boot_time::mark("title wait");
        }
    }

    /// The full-face worker failed or timed out: fade the embedded subset
    /// title/labels in immediately instead of keeping the skeleton forever.
    pub fn begin_title_fallback(&mut self, now: Instant) -> bool {
        if !self.title_reveal.begin_fallback(now) {
            return false;
        }
        if !matches!(self.cart_face_fade, CartFaceFade::Idle) {
            self.finish_cart_face_fade();
        }
        self.session
            .app_mut()
            .begin_cart_label_rebuild(slot_ui::LabelTitleMode::Full, true);
        self.cart_face_fade = CartFaceFade::Pending;
        crate::boot_time::mark("title fallback");
        true
    }

    /// Enter the pending cart-face crossfade after a mode/font rebuild round.
    fn begin_cart_face_fade(&mut self, mode: slot_ui::LabelTitleMode) {
        if !matches!(self.cart_face_fade, CartFaceFade::Idle) {
            self.finish_cart_face_fade();
        }
        self.session
            .app_mut()
            .begin_cart_label_rebuild(mode, true);
        self.cart_face_fade = CartFaceFade::Pending;
    }

    /// Finish the cart-face overlap now: promote the incoming face to base and
    /// return the old placeholder/fallback textures to the cart-face pool.
    fn finish_cart_face_fade(&mut self) {
        let old = self.session.app_mut().finish_cart_overlay_transition();
        if !old.is_empty() {
            self.cart_faces.recycle(old);
        }
        self.session.app_mut().set_cart_overlay_alpha(1.0);
        self.cart_face_fade = CartFaceFade::Idle;
    }

    /// Advance the generated-label crossfade.  The global 200 ms clock starts
    /// only once every on-screen held face has its incoming overlay ready, so
    /// all visible labels begin and finish together; missing faces keep their
    /// placeholder until then.
    fn step_cart_face_fade(&mut self, now: Instant) {
        match self.cart_face_fade {
            CartFaceFade::Idle => {}
            CartFaceFade::Pending => {
                if self.cart_faces.overlay_transition_ready(self.session.app()) {
                    if self.session.app().has_cart_face_overlays() {
                        self.cart_face_fade = CartFaceFade::Fading { started: now };
                        self.session.app_mut().set_cart_overlay_alpha(0.0);
                        crate::boot_time::mark("cart title fade start");
                    } else {
                        self.session.app_mut().end_cart_overlay_staging();
                        self.cart_face_fade = CartFaceFade::Idle;
                    }
                }
            }
            CartFaceFade::Fading { started } => {
                let alpha = title_fade_alpha(now.saturating_duration_since(started));
                self.session.app_mut().set_cart_overlay_alpha(alpha);
                if alpha >= 1.0 {
                    self.finish_cart_face_fade();
                    crate::boot_time::mark("cart title fade end");
                }
            }
        }
    }

    /// User input during a reveal fade completes the transition immediately:
    /// operations take priority and no stale overlay may survive a selection,
    /// page turn, cart insert or menu open.
    fn interrupt_reveal(&mut self) {
        if self.title_reveal.snap() {
            crate::boot_time::mark("title fade interrupted");
        }
        if !matches!(self.cart_face_fade, CartFaceFade::Idle) {
            self.finish_cart_face_fade();
            crate::boot_time::mark("cart title fade interrupted");
        }
    }

    /// The card's full face finished loading after boot: drop the cached text
    /// textures so they are rasterised again with it, and coordinate the title
    /// and generated cart-label reveal.  Default `Complete` state keeps the old
    /// immediate rebuild/invalidation path.
    pub fn on_font_changed(&mut self, compositor: &mut Compositor) {
        fn drop_tex(compositor: &mut Compositor, tex: &mut Option<TexId>) {
            if let Some(tex) = tex.take() {
                compositor.delete_texture(tex);
            }
        }
        let now = Instant::now();
        // A fallback fade still in flight is superseded by the real full face:
        // snap to Fallback so the subset title becomes the outgoing layer.
        if matches!(
            self.title_reveal,
            TitleReveal::Fading {
                target: RevealTarget::Fallback,
                ..
            }
        ) {
            self.title_reveal.snap();
        }
        let from_fallback = matches!(self.title_reveal, TitleReveal::Fallback);
        if !matches!(self.cart_face_fade, CartFaceFade::Idle) {
            self.finish_cart_face_fade();
        }
        self.drop_utility_overlay(compositor, "font-changed");
        drop_tex(compositor, &mut self.notice_tex);
        self.notice_shown = None;
        drop_tex(compositor, &mut self.guide_tex);
        self.guide_shown = None;
        drop_tex(compositor, &mut self.exit_status_tex);
        self.exit_status_lang = None;
        drop_tex(compositor, &mut self.nav_title);
        self.nav_title_shown.clear();
        if from_fallback {
            drop_tex(compositor, &mut self.shelf_title_prev_tex);
            self.shelf_title_prev_tex = self.shelf_title_tex.take();
            self.shelf_title_prev_shown = self.shelf_title_shown.take();
        } else {
            drop_tex(compositor, &mut self.shelf_title_tex);
            self.shelf_title_shown = None;
        }
        for tex in &mut self.quick_mods_texs {
            drop_tex(compositor, tex);
        }
        for pair in &mut self.quick_chord_texs {
            for tex in pair {
                drop_tex(compositor, tex);
            }
        }
        for tex in &mut self.quick_version_texs {
            drop_tex(compositor, tex);
        }
        drop_tex(compositor, &mut self.folder_tex);
        self.folder_shown = None;
        drop_tex(compositor, &mut self.folder_prev_tex);
        self.folder_prev_shown = None;
        drop_tex(compositor, &mut self.transfer_header_tex);
        self.transfer_header_shown = None;
        drop_tex(compositor, &mut self.folder_hold_tex);
        self.folder_hold_lang = None;
        for tex in self.polaroid_texes.drain(..) {
            compositor.delete_texture(tex);
        }
        drop_tex(compositor, &mut self.title_tex);
        // The board face carries the ROM-name marking, so the full font makes
        // it stale — but dropping the texture here left the app's cached
        // `core_board_face` id pointing at a deleted texture (the PCB went
        // black), and the sync's `core_built` key then skipped the rebuild.
        // Keep the current textures alive and forget the keys so
        // `sync_core_picker` uploads the new faces in place.
        self.core_asked = None;
        self.core_built = None;
        drop_tex(compositor, &mut self.core_picker_title_tex);
        self.core_picker_title_lang = None;
        for (tex, _, _) in self.front_deck_texs.drain(..) {
            compositor.delete_texture(tex);
        }
        if let Some((tex, _, _)) = self.front_deck_title.take() {
            compositor.delete_texture(tex);
        }
        self.front_deck_shown = None;
        for (_, (id, _, _, _)) in self.arcade_text_cache.drain() {
            compositor.delete_texture(id);
        }
        if let Some((_, (id, _, _))) = self.arcade_modal_cache.take() {
            compositor.delete_texture(id);
        }
        self.arcade_shown = None;
        if matches!(
            self.title_reveal,
            TitleReveal::Waiting | TitleReveal::Fallback
        ) && self.title_reveal.begin_full(now)
        {
            self.begin_cart_face_fade(slot_ui::LabelTitleMode::Full);
            crate::boot_time::mark(if from_fallback {
                "title fade start (upgrade)"
            } else {
                "title fade start"
            });
        } else if matches!(
            self.title_reveal,
            TitleReveal::Complete | TitleReveal::Fading { .. }
        ) {
            // Default (pre-reveal) callers keep the immediate invalidation path.
            self.session.app_mut().invalidate_cart_faces();
        }
        crate::boot_time::mark("font switched");
    }

    /// The backing plates the shelf needs.  The classic shells are always
    /// uploaded; the 66SLOT mouldings are opt-in per game, so only the models
    /// the library actually uses are baked (a card that never picked one pays
    /// nothing at boot).
    fn platform_shadow_pairs(&self) -> Vec<(slot_store::Platform, slot_store::CartModel)> {
        use slot_store::{CartModel, Platform};
        let mut pairs = Vec::new();
        for cart in self.session.app().carts() {
            // 街机 / NeoGeo 借 MD 的卡面，背板也只做一份。
            let platform = match cart.platform {
                Platform::Arcade | Platform::Neogeo => Platform::Md,
                other => other,
            };
            let pair = (platform, cart.model);
            if !pairs.contains(&pair) {
                pairs.push(pair);
            }
        }
        if pairs.is_empty() {
            pairs.push((Platform::Gba, CartModel::default()));
        }
        pairs
    }

    /// Subset of `platform_shadow_pairs` needed by the currently active shelf
    /// at boot.  Other platforms' shadows are filled in right after frame 1
    /// via `upload_deferred_faces` -> `ensure_platform_shadows`.
    fn initial_platform_shadow_pairs(&self) -> Vec<(slot_store::Platform, slot_store::CartModel)> {
        use slot_store::{CartModel, Platform};
        let active = match self.session.app().platform() {
            Platform::Arcade | Platform::Neogeo => Platform::Md,
            other => other,
        };
        let mut pairs = Vec::new();
        for cart in self.session.app().carts() {
            let platform = match cart.platform {
                Platform::Arcade | Platform::Neogeo => Platform::Md,
                other => other,
            };
            if platform != active {
                continue;
            }
            let pair = (platform, cart.model);
            if !pairs.contains(&pair) {
                pairs.push(pair);
            }
        }
        if pairs.is_empty() {
            pairs.push((active, CartModel::default()));
        }
        pairs
    }

    /// Bake the missing backing plates.  Called after boot and again whenever
    /// the shelf is rebuilt, so a game that just switched to 66SLOT on the Web
    /// gets its own silhouette the next time the card refreshes.
    pub fn ensure_platform_shadows(&mut self, compositor: &mut Compositor) {
        use slot_store::Platform;
        for (platform, model) in self.platform_shadow_pairs() {
            if self
                .session
                .app()
                .platform_shadows()
                .iter()
                .any(|(p, m, _)| *p == platform && *m == model)
            {
                continue;
            }
            let s = cart_shadow_for(platform, model);
            let tex = compositor.create_texture(s.w, s.h, &s.rgba);
            self.session
                .app_mut()
                .set_platform_cart_shadow(platform, model, tex);
            if platform == Platform::Md {
                self.session
                    .app_mut()
                    .set_platform_cart_shadow(Platform::Arcade, model, tex);
                self.session
                    .app_mut()
                    .set_platform_cart_shadow(Platform::Neogeo, model, tex);
            }
        }
    }

    /// Pre-bake the pure-CPU boot textures (paper, HUD icons/shadows, backdrop,
    /// vignette, and wallpaper PNG decode) before an OpenGL context exists.
    /// Requires `slot_ui::set_canvas(...)` to have been called for the target
    /// panel; if the actual surface canvas differs later, `upload_boot_faces`
    /// discards the cache and bakes live.
    /// Kick off on-screen cart face baking on the cart worker pool as early as
    /// possible on normal shelf boots so it overlaps with input init and
    /// boot-face prebaking / cache loading.
    pub fn prefetch_cart_faces(&mut self) {
        if self.rebuild.is_none() {
            self.cart_faces.prefetch(self.session.app());
        }
    }

    pub fn prebake_boot_faces(&mut self) {
        self.prebake_boot_faces_with(None);
    }

    pub fn prebake_boot_faces_with(&mut self, early: Option<EarlyBootPrebake>) {
        crate::boot_time::mark("boot faces prebake start");
        // Ensure on-screen cart face baking is running on the cart worker pool
        // (idempotent if `prefetch_cart_faces` already started it earlier).
        self.prefetch_cart_faces();
        let canvas = slot_ui::canvas();
        let lang = self.session.app().language();
        let ink = slot_ui::switch_style::ink();
        let shadow_pairs = self.initial_platform_shadow_pairs();
        self.session.app_mut().reload_wallpaper_effects();
        if let Some(early) = early.filter(|e| e.canvas == canvas) {
            if let (Some(ha), Some(hb)) = (early.part_a, early.part_b) {
                let t_tail = Instant::now();
                let (platform_shadows, hint, joined) = std::thread::scope(|s| {
                    let h_pshd = s.spawn(|| {
                        slot_ui::set_canvas(canvas);
                        shadow_pairs
                            .iter()
                            .copied()
                            .map(|(platform, model)| {
                                (platform, model, cart_shadow_for(platform, model))
                            })
                            .collect::<Vec<_>>()
                    });
                    let hint = set_clock_hint_face(lang);
                    let t_join = Instant::now();
                    let a = ha.join().ok();
                    let b = hb.join().ok();
                    let join_ms = t_join.elapsed().as_secs_f64() * 1000.0;
                    let platform_shadows = h_pshd.join().expect("prebake platform shadows");
                    (platform_shadows, hint, (a, b, join_ms))
                });
                if let (Some(mut a), Some(b), join_ms) = joined {
                    if a.ink != ink {
                        a.icons = Icon::ALL
                            .iter()
                            .map(|i| icon_face(*i, HUD_ICON_PX, ink))
                            .collect();
                        a.bolt = icon_face(Icon::Charging, BOLT_PX, ink);
                        a.wifi = slot_ui::wifi_face(slot_ui::WIFI_PX, ink);
                        a.bt = slot_ui::bt_face(slot_ui::BT_PX, ink);
                    }
                    let tail_ms = t_tail.elapsed().as_secs_f64() * 1000.0;
                    eprintln!(
                        "slot: prebake: early tail={tail_ms:.1}ms join={join_ms:.1}ms (bg wall={:.1}ms hud={:.1}ms b={:.1}ms)",
                        a.wall_ms, a.hud_ms, b.ms
                    );
                    self.prebaked_boot = Some(PrebakedBootFaces {
                        canvas,
                        lang,
                        paper: b.paper,
                        icons: a.icons,
                        alert: a.alert,
                        hint,
                        cart_shadow: b.cart_shadow,
                        gb_notched: b.gb_notched,
                        gb_rounded: b.gb_rounded,
                        platform_shadows,
                        bolt: a.bolt,
                        star: a.star,
                        wifi: a.wifi,
                        bt: a.bt,
                        backdrop: b.backdrop,
                        vignette: b.vignette,
                        wallpaper: a.wallpaper,
                    });
                    crate::boot_time::mark("boot faces prebake done");
                    return;
                }
            }
        }
        let app = self.session.app();
        let seed = app.wall_secs().unsigned_abs();
        let root = app.root().map(Path::to_path_buf);
        let picked = root
            .as_deref()
            .and_then(|root| crate::theme_pack::active(root).and_then(|pack| pack.wallpaper()))
            .or_else(|| root.as_deref().and_then(|root| wallpaper::pick(root, seed)));
        // Parallelize independent CPU face bakes across cores (H700 has 4).
        // Power menu faces are no longer prebaked here: `UiFaces` builds them
        // right after frame 1, and `compose_inner` lazily builds them on demand
        // if the user opens the power menu before `UiFaces` lands.
        let (
            (wallpaper, wall_ms),
            (backdrop, bg_ms),
            (vignette, paper, vig_ms),
            (cart_shadow, gb_notched, gb_rounded, platform_shadows, shd_ms),
            (icons, alert, hint, bolt, star, wifi, bt, hud_ms),
        ) = std::thread::scope(|s| {
            let h_wall = s.spawn(|| {
                let t0 = Instant::now();
                // No theme-pack / `Wallpapers/` image: the built-in cabinet scene is
                // baked here too, otherwise the pre-baked boot path would boot to the
                // flat ground and never reach `upload_wallpaper`'s fallback.
                let rgba = picked
                    .as_deref()
                    .and_then(wallpaper_face)
                    .or_else(|| Some(slot_ui::cabinet_wallpaper_face().rgba));
                (rgba, t0.elapsed().as_secs_f64() * 1000.0)
            });
            let h_bg = s.spawn(|| {
                let t0 = Instant::now();
                let backdrop = slot_ui::shelf_backdrop_face();
                (backdrop, t0.elapsed().as_secs_f64() * 1000.0)
            });
            let h_vig = s.spawn(|| {
                let t0 = Instant::now();
                let vignette = slot_ui::wallpaper_vignette_face();
                let paper = Self::decode_paper();
                (vignette, paper, t0.elapsed().as_secs_f64() * 1000.0)
            });
            let h_shadows = s.spawn(|| {
                let t0 = Instant::now();
                let cart_shadow = cart_shadow();
                let gb_notched = gb_cart_shadow(GbShell::Notched);
                let gb_rounded = gb_cart_shadow(GbShell::Rounded);
                let platform_shadows = shadow_pairs
                    .into_iter()
                    .map(|(platform, model)| (platform, model, cart_shadow_for(platform, model)))
                    .collect();
                (
                    cart_shadow,
                    gb_notched,
                    gb_rounded,
                    platform_shadows,
                    t0.elapsed().as_secs_f64() * 1000.0,
                )
            });
            let t_hud = Instant::now();
            let icons = Icon::ALL
                .iter()
                .map(|i| icon_face(*i, HUD_ICON_PX, ink))
                .collect();
            let alert = icon_face(Icon::Alert, ALERT_PX, ALERT_INK);
            let hint = set_clock_hint_face(lang);
            let bolt = icon_face(Icon::Charging, BOLT_PX, ink);
            let star = slot_ui::favorite_star_face();
            let wifi = slot_ui::wifi_face(slot_ui::WIFI_PX, ink);
            let bt = slot_ui::bt_face(slot_ui::BT_PX, ink);
            let hud_ms = t_hud.elapsed().as_secs_f64() * 1000.0;
            (
                h_wall.join().expect("prebake wallpaper"),
                h_bg.join().expect("prebake backdrop"),
                h_vig.join().expect("prebake vignette"),
                h_shadows.join().expect("prebake shadows"),
                (icons, alert, hint, bolt, star, wifi, bt, hud_ms),
            )
        });
        eprintln!(
            "slot: prebake: wall={wall_ms:.1}ms bg={bg_ms:.1}ms vig+paper={vig_ms:.1}ms shd={shd_ms:.1}ms hud={hud_ms:.1}ms"
        );
        self.prebaked_boot = Some(PrebakedBootFaces {
            canvas,
            lang,
            paper,
            icons,
            alert,
            hint,
            cart_shadow,
            gb_notched,
            gb_rounded,
            platform_shadows,
            bolt,
            star,
            wifi,
            bt,
            backdrop,
            vignette,
            wallpaper,
        });
    }

    /// Lightweight signature of the early CPU shelf frame so the pre-EGL
    /// interactive loop only re-composites when D-pad selection or title changes.
    pub fn early_frame_key(&self) -> (Option<String>, Option<String>) {
        (
            self.session.app().selected_stem().map(str::to_string),
            self.session.app().shelf_game_title_text(),
        )
    }

    /// Composite a CPU-only RGBA shelf frame from [`PrebakedBootFaces`] plus
    /// the currently selected cartridge and game title for early DRM dumb
    /// buffer display before Panfrost/EGL is ready.
    pub fn compose_early_frame(&self, dst_w: u32, dst_h: u32, out_rgba: &mut Vec<u8>) -> bool {
        let Some(pre) = self.prebaked_boot.as_ref() else {
            return false;
        };
        let dw = dst_w as usize;
        let dh = dst_h as usize;
        let len = dw * dh * 4;
        if len == 0 {
            return false;
        }
        out_rgba.resize(len, 0);
        if let Some(wp) = pre.wallpaper.as_deref() {
            if wp.len() == len {
                out_rgba.copy_from_slice(wp);
            } else {
                for px in out_rgba.chunks_exact_mut(4) {
                    px.copy_from_slice(&[0x14, 0x16, 0x1a, 0xff]);
                }
            }
        } else {
            for px in out_rgba.chunks_exact_mut(4) {
                px.copy_from_slice(&[0x14, 0x16, 0x1a, 0xff]);
            }
        }

        fn blend_over(
            dst: &mut [u8],
            dw: usize,
            dh: usize,
            src: &[u8],
            sw: usize,
            sh: usize,
            ox: i32,
            oy: i32,
        ) {
            if sw == 0 || sh == 0 || src.len() < sw * sh * 4 {
                return;
            }
            let x0 = ox.max(0) as usize;
            let y0 = oy.max(0) as usize;
            let x1 = (ox + sw as i32).min(dw as i32).max(0) as usize;
            let y1 = (oy + sh as i32).min(dh as i32).max(0) as usize;
            if x0 >= x1 || y0 >= y1 {
                return;
            }
            for y in y0..y1 {
                let sy = (y as i32 - oy) as usize;
                let srow = &src[sy * sw * 4..(sy + 1) * sw * 4];
                let drow = &mut dst[y * dw * 4..(y + 1) * dw * 4];
                for x in x0..x1 {
                    let sx = (x as i32 - ox) as usize;
                    let so = sx * 4;
                    let a = srow[so + 3] as u32;
                    if a == 0 {
                        continue;
                    }
                    let doff = x * 4;
                    if a == 255 {
                        drow[doff] = srow[so];
                        drow[doff + 1] = srow[so + 1];
                        drow[doff + 2] = srow[so + 2];
                        drow[doff + 3] = 0xff;
                    } else {
                        let inv = 255 - a;
                        drow[doff] = ((srow[so] as u32 * a + drow[doff] as u32 * inv + 127) / 255) as u8;
                        drow[doff + 1] =
                            ((srow[so + 1] as u32 * a + drow[doff + 1] as u32 * inv + 127) / 255)
                                as u8;
                        drow[doff + 2] =
                            ((srow[so + 2] as u32 * a + drow[doff + 2] as u32 * inv + 127) / 255)
                                as u8;
                        drow[doff + 3] = 0xff;
                    }
                }
            }
        }

        blend_over(
            out_rgba,
            dw,
            dh,
            &pre.vignette.rgba,
            pre.vignette.w as usize,
            pre.vignette.h as usize,
            0,
            0,
        );
        blend_over(
            out_rgba,
            dw,
            dh,
            &pre.backdrop.rgba,
            pre.backdrop.w as usize,
            pre.backdrop.h as usize,
            0,
            0,
        );

        if let Some(cart) = self.session.app().selected_cart() {
            let face = cart_face(cart);
            let cx = (dst_w as i32 - face.w as i32) / 2;
            let cy = ((dst_h as i32 - face.h as i32) / 2 + 20).max(120);
            let sx = (dst_w as i32 - pre.cart_shadow.w as i32) / 2;
            let sy = cy + (face.h as i32 - pre.cart_shadow.h as i32) / 2 + 6;
            blend_over(
                out_rgba,
                dw,
                dh,
                &pre.cart_shadow.rgba,
                pre.cart_shadow.w as usize,
                pre.cart_shadow.h as usize,
                sx,
                sy,
            );
            blend_over(
                out_rgba,
                dw,
                dh,
                &face.rgba,
                face.w as usize,
                face.h as usize,
                cx,
                cy,
            );
        }

        if let Some(title) = self.session.app().shelf_game_title_text() {
            let compact = self.session.app().shelf_title_compact();
            let face = if compact {
                slot_ui::shelf_game_title_compact(&title)
            } else {
                slot_ui::shelf_game_title_face(&title, "")
            };
            let tx = (dst_w as i32 - face.w as i32) / 2;
            let ty = if compact { 36 } else { 64 };
            blend_over(
                out_rgba,
                dw,
                dh,
                &face.rgba,
                face.w as usize,
                face.h as usize,
                tx,
                ty,
            );
        }
        true
    }

    pub fn upload_boot_faces(&mut self, compositor: &mut Compositor) {
        crate::boot_time::mark("boot faces start");
        let lang = self.session.app().language();
        // The menu/link/collection face bake only needs the language and
        // canvas; it does not consume any prebaked boot texture. Start it
        // before the boot-face uploads so the menu worker overlaps the main
        // thread's texture uploads.
        let generation = self.faces_lang.begin(lang);
        let early_ui_faces = self.spawn_ui_faces(lang, generation);
        if early_ui_faces.is_some() {
            crate::boot_time::mark("ui face build started");
        }
        let pre = self
            .prebaked_boot
            .take()
            .filter(|p| p.canvas == slot_ui::canvas() && p.lang == lang);
        if let Some(p) = pre.as_ref() {
            if let Some((width, ref buf)) = p.paper {
                compositor.set_paper(width, buf);
            }
        } else {
            Self::upload_paper(compositor);
        }
        crate::boot_time::mark("paper");
        if self.rebuild.is_none() {
            crate::boot_time::mark("cart sync start");
            self.cart_faces.sync(self.session.app_mut(), compositor);
        }
        crate::boot_time::mark("cart faces");
        match early_ui_faces {
            Some(rx) => self.ui_faces = Some(rx),
            None => {
                // No worker thread: build here so the menu still gets labels.
                let faces = build_ui_faces(lang, slot_ui::canvas());
                self.faces_lang.baked_now(lang);
                self.place_ui_faces(compositor, faces);
                crate::boot_time::mark("ui face build started");
            }
        }
        if let Some(p) = pre.as_ref() {
            use slot_store::Platform;
            let icons = p
                .icons
                .iter()
                .map(|f| compositor.create_texture(f.w, f.h, &f.rgba))
                .collect();
            self.session.app_mut().set_icon_faces(icons);
            let alert = compositor.create_texture(p.alert.w, p.alert.h, &p.alert.rgba);
            self.session.app_mut().set_alert_face(alert);
            let legend = legend_faces(
                compositor,
                &[
                    ("B", slot_i18n::t(lang, "device.app.common.back")),
                    ("Y", slot_i18n::t(lang, "device.app.common.delete")),
                    ("A", slot_i18n::t(lang, "device.app.common.load")),
                ],
            );
            self.session.app_mut().set_legend_faces(legend);
            self.clocks.hint = Some(compositor.create_texture(p.hint.w, p.hint.h, &p.hint.rgba));
            let id = compositor.create_texture(
                p.cart_shadow.w,
                p.cart_shadow.h,
                &p.cart_shadow.rgba,
            );
            self.session.app_mut().set_cart_shadow(id);
            let notched =
                compositor.create_texture(p.gb_notched.w, p.gb_notched.h, &p.gb_notched.rgba);
            let rounded =
                compositor.create_texture(p.gb_rounded.w, p.gb_rounded.h, &p.gb_rounded.rgba);
            self.session.app_mut().set_gb_cart_shadows(notched, rounded);
            for (platform, model, s) in &p.platform_shadows {
                let tex = compositor.create_texture(s.w, s.h, &s.rgba);
                self.session
                    .app_mut()
                    .set_platform_cart_shadow(*platform, *model, tex);
                if *platform == Platform::Md {
                    self.session
                        .app_mut()
                        .set_platform_cart_shadow(Platform::Arcade, *model, tex);
                    self.session
                        .app_mut()
                        .set_platform_cart_shadow(Platform::Neogeo, *model, tex);
                }
            }
            // Remaining non-initial platform shadows are filled in right after
            // frame 1 by `upload_deferred_faces`.
            let bolt_id = compositor.create_texture(p.bolt.w, p.bolt.h, &p.bolt.rgba);
            self.session.app_mut().set_bolt_face(bolt_id);
            let star_id = compositor.create_texture(p.star.w, p.star.h, &p.star.rgba);
            self.session
                .app_mut()
                .set_favorite_star(star_id, p.star.w, p.star.h);
            let wifi_id = compositor.create_texture(p.wifi.w, p.wifi.h, &p.wifi.rgba);
            self.session
                .app_mut()
                .set_wifi_face(wifi_id, p.wifi.w, p.wifi.h);
            let bt_id = compositor.create_texture(p.bt.w, p.bt.h, &p.bt.rgba);
            self.session.app_mut().set_bt_face(bt_id, p.bt.w, p.bt.h);
        } else {
            let icons = Icon::ALL
                .iter()
                .map(|i| {
                    let f = icon_face(*i, HUD_ICON_PX, slot_ui::switch_style::ink());
                    compositor.create_texture(f.w, f.h, &f.rgba)
                })
                .collect();
            self.session.app_mut().set_icon_faces(icons);
            let alert = icon_face(Icon::Alert, ALERT_PX, ALERT_INK);
            let alert = compositor.create_texture(alert.w, alert.h, &alert.rgba);
            self.session.app_mut().set_alert_face(alert);
            let legend = legend_faces(
                compositor,
                &[
                    ("B", slot_i18n::t(lang, "device.app.common.back")),
                    ("Y", slot_i18n::t(lang, "device.app.common.delete")),
                    ("A", slot_i18n::t(lang, "device.app.common.load")),
                ],
            );
            self.session.app_mut().set_legend_faces(legend);
            let hint = set_clock_hint_face(lang);
            self.clocks.hint = Some(compositor.create_texture(hint.w, hint.h, &hint.rgba));
            let shadow = cart_shadow();
            let id = compositor.create_texture(shadow.w, shadow.h, &shadow.rgba);
            self.session.app_mut().set_cart_shadow(id);
            let notched = gb_cart_shadow(GbShell::Notched);
            let notched = compositor.create_texture(notched.w, notched.h, &notched.rgba);
            let rounded = gb_cart_shadow(GbShell::Rounded);
            let rounded = compositor.create_texture(rounded.w, rounded.h, &rounded.rgba);
            self.session.app_mut().set_gb_cart_shadows(notched, rounded);
            self.ensure_platform_shadows(compositor);
            let bolt = icon_face(Icon::Charging, BOLT_PX, slot_ui::switch_style::ink());
            let bolt_id = compositor.create_texture(bolt.w, bolt.h, &bolt.rgba);
            self.session.app_mut().set_bolt_face(bolt_id);
            let star = slot_ui::favorite_star_face();
            let star_id = compositor.create_texture(star.w, star.h, &star.rgba);
            self.session
                .app_mut()
                .set_favorite_star(star_id, star.w, star.h);
            // Shelf header: Wi-Fi/Bluetooth state icons and the bottom key legend.
            // These are static faces uploaded once at boot; the Bluetooth one only
            // gets drawn while the radio is on.
            let wifi = slot_ui::wifi_face(slot_ui::WIFI_PX, slot_ui::switch_style::ink());
            let (wifi_w, wifi_h) = (wifi.w, wifi.h);
            let wifi_id = compositor.create_texture(wifi_w, wifi_h, &wifi.rgba);
            self.session
                .app_mut()
                .set_wifi_face(wifi_id, wifi_w, wifi_h);
            let bt = slot_ui::bt_face(slot_ui::BT_PX, slot_ui::switch_style::ink());
            let (bt_w, bt_h) = (bt.w, bt.h);
            let bt_id = compositor.create_texture(bt_w, bt_h, &bt.rgba);
            self.session.app_mut().set_bt_face(bt_id, bt_w, bt_h);
        }
        crate::boot_time::mark("boot faces: hud");
        let shelf_left = sized_legend_faces(
            compositor,
            &[
                ("Y", slot_i18n::t(lang, "device.app.shelf.hold_sync")),
                ("X", slot_i18n::t(lang, "device.app.shelf.search")),
            ],
        );
        let shelf_right = sized_legend_faces(
            compositor,
            &[("B", slot_i18n::t(lang, "device.app.shelf.hold_intro"))],
        );
        self.session
            .app_mut()
            .set_shelf_legend_faces(shelf_left, shelf_right);
        // Cabinet, arcade, intro, and attract legends are built and uploaded
        // right after frame 1 by `place_ui_faces`.
        // 货架里那台小柜子的 marquee：机种名，深色字写在暖色灯箱上。
        let cabinet_titles = [
            slot_i18n::t(lang, "device.app.arcade.title"),
            slot_i18n::t(lang, "device.app.arcade.neogeo"),
        ]
        .map(|text| {
            arcade_text_face(text, 170, 24, 16.0, [0x10, 0x14, 0x18]).map(|face| {
                let (w, h) = (face.w, face.h);
                let tex = compositor.create_texture(w, h, &face.rgba);
                (tex, w, h)
            })
        });
        self.session.app_mut().set_cabinet_marquee(cabinet_titles);
        crate::boot_time::mark("boot faces: legends");
        if let Some(p) = pre.as_ref() {
            let backdrop =
                compositor.create_texture(p.backdrop.w, p.backdrop.h, &p.backdrop.rgba);
            self.session.app_mut().set_shelf_backdrop(backdrop);
            let vignette =
                compositor.create_texture(p.vignette.w, p.vignette.h, &p.vignette.rgba);
            self.session.app_mut().set_wallpaper_vignette_face(vignette);
            crate::boot_time::mark("boot faces: backdrop");
            crate::boot_time::mark("wallpaper start");
            if let Some(rgba) = p.wallpaper.as_deref() {
                let id = compositor.create_texture(slot_ui::out_w(), slot_ui::out_h(), rgba);
                self.session.app_mut().set_wallpaper(id);
            }
            crate::boot_time::mark("wallpaper");
        } else {
            let backdrop = slot_ui::shelf_backdrop_face();
            let backdrop = compositor.create_texture(backdrop.w, backdrop.h, &backdrop.rgba);
            self.session.app_mut().set_shelf_backdrop(backdrop);
            let vignette = slot_ui::wallpaper_vignette_face();
            let vignette = compositor.create_texture(vignette.w, vignette.h, &vignette.rgba);
            self.session.app_mut().set_wallpaper_vignette_face(vignette);
            crate::boot_time::mark("boot faces: backdrop");
            crate::boot_time::mark("wallpaper start");
            self.upload_wallpaper(compositor);
            crate::boot_time::mark("wallpaper");
        }
        crate::boot_time::mark("shelf faces");
    }

    /// 只有菜单 / 联机 / 收藏页才会用到的贴图。
    ///
    /// 这些纹理的 CPU 光栅化 + 主线程上传合计约 250 ms，以前卡在书架首帧
    /// 前面。现在留到首帧上屏后一次性补齐；若某页在补齐前被打开，绘制侧
    /// 会走「没有贴图」的降级路径，最多一帧。

    pub fn upload_deferred_faces(&mut self, compositor: &mut Compositor) {
        crate::boot_time::mark("deferred faces start");
        let lang = self.session.app().language();
        // Everything below (transfer legends, sync art, collection overlays and
        // the rack nameplates) used to be rasterised on the main thread right
        // after the shelf appeared: ~400 ms of dropped frames.  Build it on a
        // low-priority worker and upload the raw faces when they land; a page
        // opened before then draws without its texture for at most a moment.
        match self.spawn_deferred_faces(lang) {
            Some(rx) => {
                self.deferred = Some(rx);
                crate::boot_time::mark("deferred faces spawned");
            }
            None => {
                let root = self.session.app().root().map(Path::to_path_buf);
                let faces = build_deferred_faces(root, lang, slot_ui::canvas());
                self.place_deferred_faces(compositor, faces);
                crate::boot_time::mark("deferred faces");
            }
        }
        self.ui_faces_armed = true;
        if self.ui_faces.is_none() {
            if let Some(generation) = self.faces_lang.want(lang) {
                match self.spawn_ui_faces(lang, generation) {
                    Some(rx) => {
                        self.ui_faces = Some(rx);
                        crate::boot_time::mark("ui face build started");
                    }
                    None => {
                        let faces = build_ui_faces(lang, slot_ui::canvas());
                        self.faces_lang.baked_now(lang);
                        self.place_ui_faces(compositor, faces);
                    }
                }
            }
        }
        if self.link_art.is_none() && !self.link_art_done {
            self.link_art = Some(LinkArtBuilder::spawn(lang));
        }
        self.ensure_platform_shadows(compositor);
        self.upload_collection_backdrops(compositor);
    }

    fn poll_ui_faces(&mut self, compositor: &mut Compositor) {
        if let Some(rx) = &self.ui_faces {
            match rx.try_recv() {
                Ok((generation, faces)) => {
                    self.ui_faces = None;
                    // A stale result is dropped: a newer build is already on its
                    // way and would paint over it a frame later anyway.
                    if self.faces_lang.finish(generation) {
                        if let Some(lang) = self.faces_lang.baked() {
                            self.ui_faces_ready = Some((lang, faces));
                            self.ui_faces_deferred_logged = false;
                        }
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    // The worker vanished without answering: forget the request
                    // so the next frame can try again instead of waiting for a
                    // result that will never arrive.
                    self.ui_faces = None;
                    self.faces_lang.abandon();
                }
            }
        }
        // The language can change while this runs — from 系统 → 语言 or from the
        // Web page, which the app notices through the file's mtime.  Either way
        // the menu textures were rasterised in the old language and must be
        // rebuilt before the next frame is drawn.
        let lang = self.session.app().language();
        // A language change makes a waiting result obsolete. Drop it before
        // scheduling the replacement below.
        if self
            .ui_faces_ready
            .as_ref()
            .is_some_and(|(ready_lang, _)| *ready_lang != lang)
        {
            self.ui_faces_ready = None;
        }
        // GPU texture creation for the whole menu/link face set is expensive
        // (seconds on H700). Never start that batch between a MENU press and
        // its visible menu frame: keep the result ready and let the overlay
        // render first. It is applied on a non-priority frame (normally the
        // next HUD/overlay or once the game returns to the shelf).
        let menu_priority = self.session.app().menu_press_needs_priority_frame();
        if let Some((_, faces)) = self.ui_faces_ready.take() {
            if menu_priority {
                if !self.ui_faces_deferred_logged {
                    self.ui_faces_deferred_logged = true;
                    if crate::menu_diag::enabled() {
                        crate::menu_diag::log(
                            "ui-faces-deferred",
                            format!("reason=menu-priority phase={:?}", self.session.app().phase()),
                        );
                    }
                }
                self.ui_faces_ready = Some((lang, faces));
            } else {
                self.ui_faces_deferred_logged = false;
                self.place_ui_faces(compositor, faces);
                crate::boot_time::mark("ui faces");
            }
        }
        let wanted_generation = if self.ui_faces_armed {
            self.faces_lang.want(lang)
        } else {
            None
        };
        if let Some(generation) = wanted_generation {
            match self.spawn_ui_faces(lang, generation) {
                Some(rx) => self.ui_faces = Some(rx),
                None => {
                    let faces = build_ui_faces(lang, slot_ui::canvas());
                    self.faces_lang.baked_now(lang);
                    self.ui_faces_ready = Some((lang, faces));
                    self.ui_faces_deferred_logged = false;
                    if !self.session.app().menu_press_needs_priority_frame() {
                        if let Some((_, faces)) = self.ui_faces_ready.take() {
                            self.place_ui_faces(compositor, faces);
                            crate::boot_time::mark("ui faces");
                        }
                    }
                }
            }
        }
    }

    /// Starts the whole-menu texture build on its own thread.
    ///
    /// `None` means the thread could not be spawned; the caller builds inline
    /// rather than leaving the menu without labels.
    fn spawn_ui_faces(
        &mut self,
        lang: Language,
        generation: u64,
    ) -> Option<std::sync::mpsc::Receiver<(u64, UiFaces)>> {
        let (tx, rx) = std::sync::mpsc::channel();
        // `slot_ui` 的画布是线程局部的：新线程默认拿到 720×480。而这一批贴图
        // 里有按画布宽高算的东西（快捷菜单卡宽、街机柜的信息卡），640×480 的
        // 面板上会按 720 算出 672 宽，右边 80px 直接冲出屏幕。画出画布之前必须
        // 把画布带进线程。
        let canvas = slot_ui::canvas();
        let spawned = std::thread::Builder::new()
            .name("slot-ui-faces".into())
            .spawn(move || {
                // 菜单贴图不参与首帧；把 CPU 让给启动关键路径（字体解析、
                // 首屏贴图、GL 上传），但仍保留足够优先级让菜单在首帧后
                // 尽快就绪。nice 5 而非 10：并行预烘焙让主线程更早空闲后，
                // nice 10 的菜单 worker 完工从约 5.1s 波动到 5.3–6.6s。
                #[cfg(target_os = "linux")]
                unsafe {
                    libc::setpriority(libc::PRIO_PROCESS, 0, 5);
                }
                let _ = tx.send((generation, build_ui_faces(lang, canvas)));
            });
        match spawned {
            Ok(_) => Some(rx),
            Err(error) => {
                eprintln!("slot: ui faces thread: {error}");
                None
            }
        }
    }

    /// Rasterise the menu/link/collection art on a low-priority worker.
    fn spawn_deferred_faces(
        &mut self,
        lang: Language,
    ) -> Option<std::sync::mpsc::Receiver<DeferredFaces>> {
        let root = self.session.app().root().map(Path::to_path_buf);
        let canvas = slot_ui::canvas();
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("slot-deferred".into())
            .spawn(move || {
                #[cfg(target_os = "linux")]
                unsafe {
                    libc::setpriority(libc::PRIO_PROCESS, 0, 10);
                }
                let _ = tx.send(build_deferred_faces(root, lang, canvas));
            });
        match spawned {
            Ok(_) => Some(rx),
            Err(error) => {
                eprintln!("slot: deferred faces thread: {error}");
                None
            }
        }
    }

    /// Upload the deferred art once the worker is done; called every frame.
    fn poll_deferred(&mut self, compositor: &mut Compositor) {
        let Some(rx) = &self.deferred else {
            return;
        };
        let faces = match rx.try_recv() {
            Ok(faces) => faces,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.deferred = None;
                return;
            }
        };
        self.deferred = None;
        self.place_deferred_faces(compositor, faces);
        crate::boot_time::mark("deferred faces");
    }

    /// Upload the raw faces built by [`build_deferred_faces`] and hand them to
    /// the app.  Only GL work happens here; the CPU-heavy rasterisation already
    /// happened on the worker.
    fn place_deferred_faces(&mut self, compositor: &mut Compositor, faces: DeferredFaces) {
        let transfer_left = faces
            .transfer_left
            .iter()
            .map(|f| (compositor.create_texture(f.w, f.h, &f.rgba), f.w))
            .collect();
        let transfer_right = faces
            .transfer_right
            .iter()
            .map(|f| (compositor.create_texture(f.w, f.h, &f.rgba), f.w))
            .collect();
        self.session
            .app_mut()
            .set_transfer_legend_faces(transfer_left, transfer_right);
        let sync = crate::app::SyncArt {
            card: sync_face(compositor, faces.sync.card),
            ring: faces.sync.ring.map(|face| sync_face(compositor, face)),
            cloud: sync_face(compositor, faces.sync.cloud),
            target: sync_face(compositor, faces.sync.target),
            check: sync_face(compositor, faces.sync.check),
            arrow_up: sync_face(compositor, faces.sync.arrow_up),
            arrow_down: sync_face(compositor, faces.sync.arrow_down),
            seal: sync_face(compositor, faces.sync.seal),
            head: sync_face(compositor, faces.sync.head),
            scan: sync_face(compositor, faces.sync.scan),
        };
        self.session.app_mut().set_sync_art(sync);
        let transfer_art = crate::app::TransferArt {
            check: sync_face(compositor, faces.transfer_art.check),
            badge: sync_face(compositor, faces.transfer_art.badge),
            arrow_right: sync_face(compositor, faces.transfer_art.arrow_right),
            arrow_left: sync_face(compositor, faces.transfer_art.arrow_left),
        };
        self.session.app_mut().set_transfer_art(transfer_art);
        for (kind, face) in faces.overlays {
            let tex = compositor.create_texture(face.w, face.h, &face.rgba);
            self.session.app_mut().set_collection_overlay(kind, tex);
        }
        for (kind, w, h, rgba) in faces.plates {
            let tex = compositor.create_texture(w, h, &rgba);
            self.session
                .app_mut()
                .set_collection_slot_back(kind, Some((tex, w, h)));
        }
        crate::boot_time::mark("plates");
    }

    fn place_ui_faces(&mut self, compositor: &mut Compositor, faces: UiFaces) {
        let mut cart = |f: CartFace| compositor.create_texture(f.w, f.h, &f.rgba);
        let link_badges = faces.link_badges.into_iter().map(&mut cart).collect();
        let toasts = faces.toasts.into_iter().map(&mut cart).collect();
        let sockets = faces.sockets.into_iter().map(&mut cart).collect();
        let chips: Vec<Vec<TexId>> = faces
            .chips
            .into_iter()
            .map(|row| row.into_iter().map(&mut cart).collect())
            .collect();
        let blanks: Vec<TexId> = faces.blank_chips.into_iter().map(&mut cart).collect();
        let gbc_extension = cart(faces.gbc_extension);
        let gbc_standby_chips: Vec<TexId> = faces
            .gbc_standby_chips
            .into_iter()
            .map(&mut cart)
            .collect();
        let gbc_highlight = cart(faces.gbc_highlight);
        let gbc_caret = cart(faces.gbc_caret);
        let swap_socket = cart(faces.swap_socket);
        let swap_shadow = cart(faces.swap_shadow);
        let swap_glow = cart(faces.swap_glow);
        let swap_chips: Vec<(slot_store::Platform, slot_store::Core, TexId, TexId)> = faces
            .swap_chips
            .into_iter()
            .map(|(platform, core, off, on)| (platform, core, cart(off), cart(on)))
            .collect();
        let swap_bare: Vec<(slot_store::Platform, TexId)> = faces
            .swap_bare
            .into_iter()
            .map(|(platform, face)| (platform, cart(face)))
            .collect();
        let shadow = cart(faces.chip_shadow);
        let highlight = cart(faces.core_highlight);
        let fc_highlight = cart(faces.fc_highlight);
        let selection_glow = cart(faces.core_selection_glow);
        let selection_caret = cart(faces.core_selection_caret);
        let running_face = faces.core_running;
        let (running_w, running_h) = (running_face.w, running_face.h);
        let running = cart(running_face);
        let md_highlight = cart(faces.md_highlight);
        let mut up = |f: UndoFace| (compositor.create_texture(f.w, f.h, &f.rgba), f.w, f.h);
        let tray = up(faces.tray).0;
        let gba_tray = up(faces.gba_tray).0;
        let gba_tray_variants: Vec<TexId> = faces
            .gba_tray_variants
            .into_iter()
            .map(|f| up(f).0)
            .collect();
        let gba_cloud_led_sweep: Vec<TexId> = faces
            .gba_cloud_led_sweep
            .into_iter()
            .map(|f| up(f).0)
            .collect();
        let gba_cloud_led_solid = up(faces.gba_cloud_led_solid).0;
        let gbc_cloud_led_sweep: Vec<TexId> = faces
            .gbc_cloud_led_sweep
            .into_iter()
            .map(|f| up(f).0)
            .collect();
        let gb_cloud_led_sweep: Vec<TexId> = faces
            .gb_cloud_led_sweep
            .into_iter()
            .map(|f| up(f).0)
            .collect();
        let md_tray = up(faces.md_tray).0;
        let sfc_tray = up(faces.sfc_tray).0;
        let sfc_tray_snes9x = up(faces.sfc_tray_snes9x).0;
        let fc_tray = up(faces.fc_tray).0;
        let tray_label = up(faces.tray_label);
        let lines = faces.shutdown.into_iter().map(&mut up).collect();
        let quick_background = up(faces.quick_background);
        let cards = faces.quick_cards.map(&mut up);
        let power_cards = faces.power_cards.map(&mut up);
        let power_labels = faces
            .power_labels
            .into_iter()
            .map(|v| v.map(&mut up))
            .collect();
        let power_icons = faces
            .power_icons
            .into_iter()
            .map(|v| {
                v.map(|f| {
                    up(UndoFace {
                        rgba: f.rgba,
                        w: f.w,
                        h: f.h,
                    })
                })
            })
            .collect();
        let power_title = up(faces.power_title);
        let power_panel = up(faces.power_panel);
        let labels = faces
            .quick_labels
            .into_iter()
            .map(|v| v.map(&mut up))
            .collect();
        let values = faces
            .quick_values
            .into_iter()
            .map(|v| v.map(&mut up))
            .collect();
        let carets = faces.quick_carets.map(|side| side.map(&mut up));
        let icons = faces
            .quick_icons
            .into_iter()
            .map(|v| {
                v.map(|f| {
                    up(UndoFace {
                        rgba: f.rgba,
                        w: f.w,
                        h: f.h,
                    })
                })
            })
            .collect();
        let titles = faces.quick_titles.map(&mut up);
        let page_metas = faces.quick_page_metas.map(&mut up);
        let platform_chips: Vec<(TexId, u32, u32)> = faces
            .quick_platform_chips
            .into_iter()
            .filter(|face| face.w > 0 && face.h > 0)
            .map(&mut up)
            .collect();
        let numbers = faces.quick_numbers.into_iter().map(&mut up).collect();
        let legend = faces.quick_legend.map(|f| {
            let (tex, w, _) = up(f);
            (tex, w)
        });
        let core_legend = faces
            .core_legend
            .into_iter()
            .map(|f| {
                let (tex, w, _) = up(f);
                (tex, w)
            })
            .collect();
        let roles = faces.link_roles.into_iter().map(&mut up).collect();
        let modes = faces.link_modes.into_iter().map(&mut up).collect();
        let mut bands = Vec::new();
        let mut band_blocks = Vec::new();
        for (index, face) in faces.link_bands.into_iter().enumerate() {
            let (tex, w, h) = up(face);
            bands.push((tex, w, h));
            if h > 0 {
                let block_w = ((w as f32 * 30.0 / h as f32).round() as u32).saturating_add(16);
                let colour = if index == 0 {
                    [0x4f, 0xc3, 0xf7, 255]
                } else {
                    [0xf2, 0xb8, 0x4b, 255]
                };
                let block = slot_ui::switch_style::rounded_face(block_w, 30, 6.0, colour, None);
                let (block_tex, block_w, block_h) = up(block);
                band_blocks.push((block_tex, block_w, block_h));
            }
        }
        let link_capacity = faces
            .link_capacity
            .into_iter()
            .map(&mut up)
            .collect::<Vec<_>>();
        let linked = up(faces.linked);
        let link_confirm = up(faces.link_confirm);
        let library_rescan = up(faces.library_rescan);
        let cart_delete = up(faces.cart_delete);
        let hostmode_confirm = up(faces.hostmode_confirm);
        let link_legend = faces
            .link_legend
            .into_iter()
            .map(|f| {
                let (tex, w, _) = up(f);
                (tex, w)
            })
            .collect();
        let steps = faces.link_steps.into_iter().map(&mut up).collect();
        let fails = faces.link_fails.into_iter().map(&mut up).collect();
        self.power_faces_ready = true;
        let app = self.session.app_mut();
        app.set_link_badge_faces(link_badges);
        app.set_shutdown_faces(lines);
        app.set_power_menu_faces(power_cards, power_labels, power_icons, power_title);
        app.set_power_panel_face(power_panel);
        app.set_quick_platform_faces(platform_chips);
        app.set_quick_menu_faces(QuickMenuFaces {
            background: quick_background,
            cards,
            labels,
            values,
            carets,
            icons,
            titles,
            page_metas,
            numbers,
            legend,
        });
        app.set_core_part_faces(sockets, chips, blanks, shadow);
        app.set_gbc_art_faces(
            gbc_extension,
            gbc_standby_chips,
            gbc_highlight,
            gbc_caret,
        );
        app.set_core_swap_faces(swap_chips, swap_bare, swap_socket, swap_shadow, swap_glow);
        app.set_core_tray_face(tray);
        app.set_gba_tray_face(gba_tray);
        app.set_gba_tray_variants(gba_tray_variants);
        app.set_gba_cloud_led_faces(gba_cloud_led_sweep, gba_cloud_led_solid);
        app.set_gbc_cloud_led_frames(gbc_cloud_led_sweep);
        app.set_gb_cloud_led_frames(gb_cloud_led_sweep);
        app.set_md_tray_face(md_tray);
        app.set_md_highlight_face(md_highlight);
        app.set_sfc_tray_face(sfc_tray);
        app.set_sfc_tray_snes9x_face(sfc_tray_snes9x);
        app.set_fc_tray_face(fc_tray);
        app.set_core_tray_label(tray_label);
        app.set_core_highlight_face(highlight);
        app.set_fc_highlight_face(fc_highlight);
        app.set_core_selection_glow(selection_glow);
        app.set_core_selection_caret(selection_caret);
        app.set_core_running_face((running, running_w, running_h));
        app.set_core_legend_faces(core_legend);
        app.set_link_menu_faces(roles);
        app.set_link_capacity_faces(link_capacity);
        app.set_link_mode_faces(modes);
        app.set_link_band_faces(bands);
        app.set_link_band_blocks(band_blocks);
        app.set_link_linked_face(linked);
        app.set_link_dialog_faces(link_confirm);
        app.set_library_rescan_face(library_rescan);
        app.set_cart_delete_face(cart_delete);
        app.set_hostmode_confirm_face(hostmode_confirm);
        app.set_link_legend_faces(link_legend);
        app.set_link_step_faces(steps);
        app.set_link_fail_faces(fails);
        app.set_toast_faces(toasts);
        let lang = app.language();
        if self.hud_panel_tex.is_none() {
            let face = slot_ui::switch_style::rounded_face(
                378,
                40,
                12.0,
                slot_ui::switch_style::surface(),
                Some(slot_ui::switch_style::surface_border()),
            );
            self.hud_panel_tex = Some(compositor.create_texture(face.w, face.h, &face.rgba));
        }
        app.set_hud_panel_face(self.hud_panel_tex.expect("HUD panel texture"));
        let labels = [
            "device.app.hud.brightness",
            "device.app.hud.blue_light",
            "device.app.hud.volume",
            "device.app.hud.rewind",
        ]
        .iter()
        .map(|key| {
            let face = slot_ui::line_face_coloured(
                slot_i18n::t(lang, key),
                140.0,
                13.0,
                slot_ui::HUD_INK,
            );
            let tex = compositor.create_texture(face.w, face.h, &face.rgba);
            (tex, face.w, face.h)
        })
        .collect();
        app.set_hud_labels(labels);
        let values = (0..=100u8)
            .map(|value| {
                let face = slot_ui::line_face_coloured(
                    &value.to_string(),
                    50.0,
                    18.0,
                    slot_ui::HUD_INK,
                );
                let tex = compositor.create_texture(face.w, face.h, &face.rgba);
                (tex, face.w, face.h)
            })
            .collect();
        app.set_hud_value_faces(values);
        let alarm_face = slot_ui::notice::notice_face(
            slot_i18n::t(lang, "device.toast.card_unwritable"),
            slot_i18n::t(lang, "device.toast.card_unwritable.detail"),
            None,
            lang,
        );
        let alarm_tex =
            compositor.create_texture(alarm_face.w, alarm_face.h, &alarm_face.rgba);
        app.set_hud_alarm_face(alarm_tex);

        // The shelf legend lives outside UiFaces, so it was uploaded only at
        // boot and kept the old language after a switch.  Rebuild it with the
        // same language as the freshly rebuilt menu.
        let shelf_left = sized_legend_faces(
            compositor,
            &[
                ("Y", slot_i18n::t(lang, "device.app.shelf.hold_sync")),
                ("X", slot_i18n::t(lang, "device.app.shelf.search")),
            ],
        );
        let shelf_right = sized_legend_faces(
            compositor,
            &[("B", slot_i18n::t(lang, "device.app.shelf.hold_intro"))],
        );
        self.session
            .app_mut()
            .set_shelf_legend_faces(shelf_left, shelf_right);
        // 柜子上（书架里停住时）：A 进入，←→ 选柜。
        let cabinet_left = sized_legend_faces(
            compositor,
            &[("L1/R1", slot_i18n::t(lang, "device.app.arcade.cabinet_switch"))],
        );
        let cabinet_right = sized_legend_faces(
            compositor,
            &[("A", slot_i18n::t(lang, "device.app.arcade.enter"))],
        );
        self.session
            .app_mut()
            .set_cabinet_legend_faces(cabinet_left, cabinet_right);
        // 主界面底栏：B 长按看简介 / A 插入 / X 筛选 / START 服务。
        let arcade_left = sized_legend_faces(
            compositor,
            &[
                ("B", slot_i18n::t(lang, "device.app.arcade.legend_intro")),
                // The legend keycap already says A / START, so the labels must
                // not repeat them; A is insert, START is the service door here.
                ("A", slot_i18n::t(lang, "device.app.arcade.legend_launch")),
                // 筛选 chips 在屏幕上，但没有按键提示玩家不知道能切——把 X 写回
                // 底栏（和上面那份底栏保持一致）。
                ("X", slot_i18n::t(lang, "device.app.arcade.filter")),
                (
                    "START",
                    slot_i18n::t(lang, "device.app.arcade.legend_service"),
                ),
            ],
        );
        let arcade_right = sized_legend_faces(
            compositor,
            &[("", slot_i18n::t(lang, "device.app.arcade.free_play"))],
        );
        let arcade_right_paid = sized_legend_faces(
            compositor,
            &[("", slot_i18n::t(lang, "device.app.arcade.pay_play"))],
        );
        self.session
            .app_mut()
            .set_arcade_legend_faces(arcade_left, arcade_right);
        self.session
            .app_mut()
            .set_arcade_legend_paid_faces(arcade_right_paid);
        // 简介框底栏：↑/↓ 逐行 / B 退出（其它键全隐藏）。
        let intro_left = sized_legend_faces(
            compositor,
            &[
                ("↑/↓", slot_i18n::t(lang, "device.app.arcade.legend_scroll")),
                ("B", slot_i18n::t(lang, "device.app.arcade.legend_exit")),
            ],
        );
        let intro_right = sized_legend_faces(compositor, &[]);
        self.session
            .app_mut()
            .set_arcade_intro_legend_faces(intro_left, intro_right);
        // attract 阶段的底栏：B 返回 / SELECT 投币 / START 开始。
        let attract_left = sized_legend_faces(
            compositor,
            &[
                ("B", slot_i18n::t(lang, "device.app.common.back")),
                ("SELECT", slot_i18n::t(lang, "device.app.arcade.coin")),
            ],
        );
        let attract_right = sized_legend_faces(
            compositor,
            &[("START", slot_i18n::t(lang, "device.app.arcade.start"))],
        );
        self.session
            .app_mut()
            .set_arcade_attract_legend_faces(attract_left, attract_right);
        let transfer_left = sized_legend_faces(
            compositor,
            &[
                ("A", slot_i18n::t(lang, "device.app.transfer.legend_send")),
                ("Y", slot_i18n::t(lang, "device.app.transfer.legend_content")),
            ],
        );
        let transfer_right = sized_legend_faces(
            compositor,
            &[("M", slot_i18n::t(lang, "device.app.transfer.legend_exit"))],
        );
        self.session
            .app_mut()
            .set_transfer_legend_faces(transfer_left, transfer_right);
    }

    fn upload_collection_backdrops(&mut self, compositor: &mut Compositor) {
        let Some(root) = self.session.app().root().map(Path::to_path_buf) else {
            return;
        };
        let dir = root.join("linkSlot/Backdrops");
        for (kind, file) in [
            (slot_ui::CollectionKind::Gba, "gba.png"),
            (slot_ui::CollectionKind::Gb, "gb.png"),
            (slot_ui::CollectionKind::Gbc, "gbc.png"),
            (slot_ui::CollectionKind::Fc, "fc.png"),
            (slot_ui::CollectionKind::Sfc, "sfc.png"),
            (slot_ui::CollectionKind::Md, "md.png"),
        ] {
            let face = slot_ui::wallpaper_face(&dir.join(file));
            let Some(rgba) = face else {
                self.session.app_mut().set_collection_backdrop(kind, None);
                continue;
            };
            let id = compositor.create_texture(slot_ui::out_w(), slot_ui::out_h(), &rgba);
            self.session.app_mut().set_collection_backdrop(kind, Some(id));
        }
    }

    fn upload_wallpaper(&mut self, compositor: &mut Compositor) {
        self.session.app_mut().reload_wallpaper_effects();
        let app = self.session.app();
        let seed = app.wall_secs().unsigned_abs();
        let root = app.root().map(Path::to_path_buf);
        // A theme pack's own wallpaper replaces the `Wallpapers/` rotation.
        let picked = root
            .as_deref()
            .and_then(|root| crate::theme_pack::active(root).and_then(|pack| pack.wallpaper()))
            .or_else(|| root.as_deref().and_then(|root| wallpaper::pick(root, seed)));
        crate::boot_time::mark("wallpaper picked");
        let Some(rgba) = picked.as_deref().and_then(wallpaper_face) else {
            // No theme-pack wallpaper and nothing in `Wallpapers/`: fall back to
            // the built-in cabinet scene, composed to this canvas's anchors. It
            // lives in the binary, so a binary-only update still gets it.
            let face = slot_ui::cabinet_wallpaper_face();
            let id = compositor.create_texture(face.w, face.h, &face.rgba);
            self.session.app_mut().set_wallpaper(id);
            crate::boot_time::mark("wallpaper builtin");
            return;
        };
        crate::boot_time::mark("wallpaper decoded");
        let id = compositor.create_texture(slot_ui::out_w(), slot_ui::out_h(), &rgba);
        self.session.app_mut().set_wallpaper(id);
    }

    pub fn upload_bezel(&mut self, compositor: &mut Compositor, panel: (u32, u32)) {
        // 原生画布不需要旧遮罩：那张图是按 640×427 的屏幕窗口做的，叠上去会
        // 盖住底部 53px。它只剩"非原生 + 4:3"的兼容路径在用。
        if !slot_gfx::framed(panel) || slot_ui::canvas().is_native(panel) {
            return;
        }
        slot_ui::set_shelf_slack((slot_ui::out_w() * panel.1 / panel.0).saturating_sub(slot_ui::out_h()) as f32);
        let Some(path) = self
            .session
            .app()
            .root()
            .and_then(|root| crate::bezel::pick(root, panel))
        else {
            return;
        };
        if let Some(rgba) = bezel_face(&path, panel.0, panel.1) {
            compositor.set_bezel(panel.0, panel.1, &rgba);
            eprintln!("slot: bezel {}", path.display());
        }
    }

    /// 主界面的文字纹理：视图（`ArcadeView`）不变就复用，变了才重建。
    ///
    /// 和 intro 卡一样，纹理按帧上传但不按帧创建：只有"选中块 / 筛选 / 计数"
    /// 三者之一变了才动 GL。
    /// 街机 / ONS 载入中：进度条上方那一行字（`正在载入 DINO`、`正在载入 魔女的花园`）。
    /// 和机台小牌一样自带缓存，因为街机相位的纹理在载入时已经释放。
    fn sync_arcade_loading(&mut self, compositor: &mut Compositor) {
        let Some(label) = self
            .session
            .app()
            .arcade_loading_label()
            .or_else(|| self.session.app().ons_loading_label())
        else {
            if self.arcade_loading_shown.take().is_some() {
                if let Some(tex) = self.arcade_loading_tex.take() {
                    compositor.delete_texture(tex);
                }
                self.session.app_mut().set_arcade_loading_face(None);
            }
            return;
        };
        if self.arcade_loading_shown.as_deref() == Some(label.as_str()) {
            return;
        }
        let ink = slot_ui::switch_style::ink();
        // The face hugs the text so the app can centre it over the bar; a fixed
        // 300 px face would leave the line hanging off to the left.
        let width = slot_ui::text::label_font()
            .map(|font| {
                let ink = slot_ui::text::line_width(
                    font,
                    &label,
                    13.0,
                    slot_ui::text::tracking(13.0),
                );
                (ink.ceil() as u32 + 10).clamp(40, 440)
            })
            .unwrap_or_else(|| chip_width(&label).min(560));
        if let Some(face) = arcade_text_face(&label, width, 18, 13.0, ink) {
            let id = compositor.create_texture(face.w, face.h, &face.rgba);
            if let Some(old) = self.arcade_loading_tex.replace(id) {
                compositor.delete_texture(old);
            }
            self.session
                .app_mut()
                .set_arcade_loading_face(Some((id, face.w, face.h)));
            self.arcade_loading_shown = Some(label);
        }
    }

    /// 从机台开的游戏：左下角那块 2.6 s 的机台小牌，两行字。
    ///
    /// 街机相位不在时 `arcade_texs` 会被释放，所以这里自带一份缓存；
    /// 离开 `Playing` 或换游戏时纹理要主动删。
    fn sync_arcade_play(&mut self, compositor: &mut Compositor) {
        let Some((title, meta)) = self.session.app().arcade_plaque() else {
            if self.arcade_plaque_shown.take().is_some() {
                for tex in [
                    self.arcade_plaque_title.take(),
                    self.arcade_plaque_meta.take(),
                ]
                .into_iter()
                .flatten()
                {
                    compositor.delete_texture(tex);
                }
                self.session
                    .app_mut()
                    .set_arcade_plaque_faces(None, None);
            }
            return;
        };
        let key = format!("{title}|{meta}");
        if self.arcade_plaque_shown.as_deref() == Some(key.as_str()) {
            return;
        }
        let ink = slot_ui::switch_style::ink();
        let dim = slot_ui::switch_style::ink_dim();
        let upload = |compositor: &mut Compositor, slot: &mut Option<TexId>, text: &str, px: f32, colour| {
            let face = arcade_text_face(text, 236, 18, px, colour)?;
            let id = compositor.create_texture(face.w, face.h, &face.rgba);
            if let Some(old) = slot.replace(id) {
                compositor.delete_texture(old);
            }
            Some((id, face.w, face.h))
        };
        let title_face = upload(compositor, &mut self.arcade_plaque_title, &title, 13.0, ink);
        let meta_face = upload(compositor, &mut self.arcade_plaque_meta, &meta, 11.0, dim);
        self.session
            .app_mut()
            .set_arcade_plaque_faces(title_face, meta_face);
        self.arcade_plaque_shown = Some(key);
    }

    /// 街机封面卡的大图（轮播选中卡 + X 弹窗预览共用）。按路径缓存；同一张
    /// 封面在轮播和弹窗里被选中/预览时不再重解码。
    fn arcade_cover_tex(
        &mut self,
        compositor: &mut Compositor,
        path: &std::path::Path,
        wanted: &mut HashSet<PathBuf>,
    ) -> Option<(TexId, u32, u32)> {
        wanted.insert(path.to_path_buf());
        self.arcade_cache_tick = self.arcade_cache_tick.wrapping_add(1);
        let tick = self.arcade_cache_tick;
        if let Some(hit) = self.arcade_cover_cache.get_mut(path) {
            hit.3 = tick;
            return Some((hit.0, hit.1, hit.2));
        }
        let rgba = slot_ui::cover_trimmed(path, 185, 185)?;
        let id = compositor.create_texture(185, 185, &rgba);
        self.arcade_cover_cache
            .insert(path.to_path_buf(), (id, 185, 185, tick));
        Some((id, 185, 185))
    }

    fn arcade_crt_tex(
        &mut self,
        compositor: &mut Compositor,
        path: &std::path::Path,
    ) -> Option<(TexId, u32, u32)> {
        self.arcade_cache_tick = self.arcade_cache_tick.wrapping_add(1);
        let tick = self.arcade_cache_tick;
        if let Some(hit) = self.arcade_crt_cache.get_mut(path) {
            hit.3 = tick;
            return Some((hit.0, hit.1, hit.2));
        }
        let face = slot_ui::cabinet::crt_face(Some(path), ARCADE_CRT_W, ARCADE_CRT_H)?;
        let id = compositor.create_texture(face.w, face.h, &face.rgba);
        self.arcade_crt_cache
            .insert(path.to_path_buf(), (id, face.w, face.h, tick));
        const MAX_CRT: usize = 24;
        while self.arcade_crt_cache.len() > MAX_CRT {
            if let Some(oldest) = self
                .arcade_crt_cache
                .iter()
                .filter(|(k, _)| k.as_path() != path)
                .min_by_key(|(_, v)| v.3)
                .map(|(k, _)| k.clone())
            {
                if let Some((old_id, _, _, _)) = self.arcade_crt_cache.remove(&oldest) {
                    compositor.delete_texture(old_id);
                }
            } else {
                break;
            }
        }
        Some((id, face.w, face.h))
    }

    fn arcade_text_cached(
        &mut self,
        compositor: &mut Compositor,
        text: &str,
        w: u32,
        h: u32,
        px: f32,
        color: [u8; 3],
        tight: bool,
    ) -> Option<(TexId, u32, u32)> {
        let key = (text.to_string(), w, h, px.to_bits(), color, tight);
        self.arcade_cache_tick = self.arcade_cache_tick.wrapping_add(1);
        let tick = self.arcade_cache_tick;
        if let Some(hit) = self.arcade_text_cache.get_mut(&key) {
            hit.3 = tick;
            return Some((hit.0, hit.1, hit.2));
        }
        let face = if tight {
            arcade_text_face_tight(text, h, px, color)?
        } else {
            arcade_text_face(text, w, h, px, color)?
        };
        let id = compositor.create_texture(face.w, face.h, &face.rgba);
        let entry = (id, face.w, face.h, tick);
        self.arcade_text_cache.insert(key, entry);
        const MAX_TEXT: usize = 96;
        while self.arcade_text_cache.len() > MAX_TEXT {
            if let Some(oldest) = self
                .arcade_text_cache
                .iter()
                .min_by_key(|(_, v)| v.3)
                .map(|(k, _)| k.clone())
            {
                if let Some((old_id, _, _, _)) = self.arcade_text_cache.remove(&oldest) {
                    compositor.delete_texture(old_id);
                }
            } else {
                break;
            }
        }
        Some((id, face.w, face.h))
    }

    fn sync_arcade(&mut self, compositor: &mut Compositor) {
        let view = self.session.app().arcade_view();
        if view.is_none() {
            self.arcade_video_wanted = None;
            self.release_arcade(compositor);
            self.release_arcade_covers(compositor);
            return;
        }
        if self.arcade_shown == view {
            return;
        }
        self.release_arcade(compositor);
        let Some(view) = view else {
            return;
        };
        let lang = self.session.app().language();
        // The arcade screen uses the console's own ink, not a per-platform
        // neon tint: it is one of the app's pages like any other.
        let ink = slot_ui::switch_style::ink();
        let dim = slot_ui::switch_style::ink_dim();

        // 4:3, twice the cabinet preview's glass so the cover stays sharp.
        // （尺寸在模块级 `ARCADE_CRT_W/H`，视频帧也按它烘。）
        let mut faces = crate::app::ArcadeFaces::default();
        // 卡带轮播：最多 3 张（左邻 / 选中 / 右邻）。选中卡用更大的封面和
        // 标题面，邻卡缩小即可，不需要重烘一张整页。
        let mut wanted: HashSet<PathBuf> = HashSet::new();
        for (slot, card_view) in view.carousel.iter().enumerate() {
            let mut card = crate::app::ArcadeGridCard {
                slot,
                ..Default::default()
            };
            let (title_w, title_h, title_px) = if card_view.selected {
                (148, 14, 10.0)
            } else {
                (88, 10, 8.5)
            };
            card.title = self.arcade_text_cached(
                compositor,
                &card_view.title,
                title_w,
                title_h,
                title_px,
                ink,
                false,
            );
            if let Some(path) = card_view.cover.as_deref() {
                card.cover = self.arcade_cover_tex(compositor, path, &mut wanted);
            } else {
                let default_title = slot_ui::clean_label(&card_view.title);
                let rgba =
                    slot_ui::arcade_default_cover(&default_title, view.platform, 185, 185);
                let face = UndoFace { rgba, w: 185, h: 185 };
                card.cover = Some(upload_sized(compositor, &mut self.arcade_texs, face));
            }
            faces.grid.push(card);
        }

        // X 筛选弹窗：整张卡片/筛选条/底栏烘一张 680×456 脸，8 张封面卡
        // 由 app 叠在上面。
        if let Some(modal) = &view.modal {
            for (slot, title) in modal.titles.iter().enumerate() {
                if slot >= slot_ui::arcade_filter_modal::GRID_COLS * slot_ui::arcade_filter_modal::GRID_ROWS {
                    break;
                }
                let mut card = crate::app::ArcadeGridCard {
                    slot,
                    ..Default::default()
                };
                card.title = self.arcade_text_cached(compositor, title, 132, 12, 9.5, ink, false);
                if let Some(path) = modal.covers.get(slot).and_then(|path| path.as_deref()) {
                    card.cover = self.arcade_cover_tex(compositor, path, &mut wanted);
                } else {
                    let default_title = slot_ui::clean_label(title);
                    let rgba =
                        slot_ui::arcade_default_cover(&default_title, view.platform, 185, 185);
                    let face = UndoFace { rgba, w: 185, h: 185 };
                    card.cover = Some(upload_sized(compositor, &mut self.arcade_texs, face));
                }
                faces.modal_grid.push(card);
            }
            let modal_key = format!(
                "{}|{}|{}|{}|{}|{}",
                modal.title,
                modal.service,
                modal.count,
                modal.preview,
                modal.selected,
                modal.filters.join("\x1f"),
            );
            if let Some((cached_key, cached_tex)) = &self.arcade_modal_cache {
                if *cached_key == modal_key {
                    faces.filter_modal = Some(*cached_tex);
                }
            }
            if faces.filter_modal.is_none() {
                if let Some((_, (old_id, _, _))) = self.arcade_modal_cache.take() {
                    compositor.delete_texture(old_id);
                }
                let modal_face = slot_ui::arcade_filter_modal::filter_modal_face(
                    &slot_ui::arcade_filter_modal::FilterModalFaceView {
                        title: &modal.title,
                        service: &modal.service,
                        count: &modal.count,
                        preview: &modal.preview,
                        filters: &modal.filters,
                        selected: modal.selected,
                        select_label: &modal.select_label,
                        filter_label: &modal.filter_label,
                        apply_label: &modal.apply_label,
                        cancel_label: &modal.cancel_label,
                    },
                );
                let id = compositor.create_texture(modal_face.w, modal_face.h, &modal_face.rgba);
                let entry = (id, modal_face.w, modal_face.h);
                self.arcade_modal_cache = Some((modal_key, entry));
                faces.filter_modal = Some(entry);
            }
        }
        // 封面 LRU 缓存：保留最近 48 张，避免左右切换或筛选翻页来回重复解码 PNG。
        const MAX_COVERS: usize = 48;
        while self.arcade_cover_cache.len() > MAX_COVERS {
            if let Some(oldest) = self
                .arcade_cover_cache
                .iter()
                .filter(|(path, _)| !wanted.contains(*path))
                .min_by_key(|(_, entry)| entry.3)
                .map(|(path, _)| path.clone())
            {
                if let Some((id, _, _, _)) = self.arcade_cover_cache.remove(&oldest) {
                    compositor.delete_texture(id);
                }
            } else {
                break;
            }
        }
        faces.title = self.arcade_text_cached(compositor, &view.title, 340, 22, 17.0, ink, false);
        // marquee 灯箱约 270px 宽。用去掉括号后缀的短标题（卡带名），
        // 完整标题（含 "(VERSION 2.1)" 之类）只留给下面的信息卡。
        // Arcade 是纸灯箱（深色字），NeoGeo 是红灯箱（奶油色字）。
        let marquee_ink = if view.platform == slot_store::Platform::Neogeo {
            [0xf5, 0xf0, 0xe8]
        } else {
            [0x10, 0x14, 0x18]
        };
        let marquee_label = slot_ui::clean_label(&view.marquee_title);
        faces.marquee = self.arcade_text_cached(
            compositor,
            &marquee_label,
            250,
            24,
            16.0,
            marquee_ink,
            false,
        );
        if let Some(meta) = &view.meta {
            faces.meta = self.arcade_text_cached(compositor, meta, 340, 16, 13.0, dim, false);
        }
        if let Some(set) = &view.set {
            faces.set = self.arcade_text_cached(compositor, set, 340, 16, 12.0, dim, false);
        }
        if let Some(geometry) = &view.geometry {
            // This line sits on the cabinet's paper body now, so it needs dark
            // ink rather than the dark-screen grey.
            faces.geometry = self.arcade_text_cached(
                compositor,
                geometry,
                200,
                12,
                11.0,
                [0x5f, 0x5b, 0x55],
                false,
            );
        }
        // 槽口丝印。
        faces.slot = self.arcade_text_cached(
            compositor,
            slot_i18n::t(lang, "device.app.arcade.slot"),
            70,
            9,
            7.0,
            [0x55, 0x58, 0x60],
            false,
        );
        // 咬合条上的小标签：板名，压小到槽口顶边里。
        faces.seat_label = self.arcade_text_cached(
            compositor,
            &view.title,
            60,
            9,
            7.0,
            [0x22, 0x1e, 0x16],
            false,
        );
        // 空槽提示：NO CARTRIDGE + 自动落槽 / B 取消两行说明。
        faces.no_cartridge = self.arcade_text_cached(
            compositor,
            slot_i18n::t(lang, "device.app.arcade.no_cartridge"),
            220,
            16,
            13.0,
            dim,
            false,
        );
        faces.dock_hint = self.arcade_text_cached(
            compositor,
            slot_i18n::t(lang, "device.app.arcade.dock_hint"),
            330,
            16,
            11.0,
            dim,
            false,
        );
        // 简介卡：可见窗口那几行 + 提示行（提示随聚焦换字）。
        if !view.intro_lines.is_empty() {
            let visible = view.intro_visible.max(1);
            let lines: Vec<String> = view
                .intro_lines
                .iter()
                .skip(view.intro_scroll)
                .take(visible)
                .cloned()
                .collect();
            if let Some(face) = arcade_lines_face(
                &lines,
                crate::app::ARCADE_INTRO_W,
                crate::app::ARCADE_INTRO_H,
                crate::app::ARCADE_INTRO_PX,
            ) {
                faces.intro = Some(upload_sized(compositor, &mut self.arcade_texs, face));
            }
        }
        faces.rack = self.arcade_text_cached(
            compositor,
            slot_i18n::t(lang, arcade_rack_label_key(view.platform)),
            200,
            14,
            12.0,
            dim,
            false,
        );
        // 轮播上方的计数（右对齐用 status_face 的贴字宽画布）。
        if !view.boards.is_empty() {
            let face = slot_ui::status_face(&view.boards, 11.0, slot_ui::switch_style::meta());
            faces.boards = Some(upload_sized(compositor, &mut self.arcade_texs, face));
        }
        // attract 阶段的三张字：INSERT COIN（闪烁只改 alpha）、CREDIT {n}、FREE PLAY。
        // 三张都按字宽贴合：CRT 上的居中/右上对齐用的是面片宽度。
        faces.insert_coin = self.arcade_text_cached(
            compositor,
            slot_i18n::t(lang, "device.app.arcade.insert_coin"),
            0,
            18,
            14.0,
            [255, 236, 160],
            true,
        );
        let credit = slot_i18n::t(lang, "device.app.arcade.credit")
            .replace("{n}", &format!("{:02}", view.credits));
        faces.credit = self.arcade_text_cached(
            compositor,
            &credit,
            0,
            14,
            12.0,
            [255, 236, 160],
            true,
        );
        if view.free_play {
            faces.free_play = self.arcade_text_cached(
                compositor,
                slot_i18n::t(lang, "device.app.arcade.free_play"),
                0,
                14,
                12.0,
                [120, 220, 150],
                true,
            );
        }
        // 卡带在机器里时，架位上那枚「已插卡」角标（accent 胶囊 + ink 字）。
        if let Some(face) =
            slot_ui::cabinet::seated_badge_face(slot_i18n::t(lang, "device.app.arcade.in_slot"), 11.0)
        {
            let face = UndoFace {
                rgba: face.rgba,
                w: face.w,
                h: face.h,
            };
            faces.seated_badge = Some(upload_sized(compositor, &mut self.arcade_texs, face));
        }
        if view.core_missing {
            if let Some(face) = arcade_text_face(
                slot_i18n::t(lang, "device.app.arcade.core_missing"),
                340,
                16,
                13.0,
                [255, 96, 96],
            ) {
                faces.core_missing = Some(upload_sized(compositor, &mut self.arcade_texs, face));
            }
        }
        if view.bios_missing {
            let text = slot_i18n::t(lang, "device.app.arcade.bios_missing");
            if let Some(face) = arcade_text_face(text, 340, 16, 13.0, [255, 96, 96]) {
                faces.bios = Some(upload_sized(compositor, &mut self.arcade_texs, face));
            }
        }
        // CRT：选中卡带有介绍视频就播视频（帧纹理由 `sync_arcade_video` 贴），
        // 否则退回封面；都没有就留给柜子的内置 attract 画面。
        self.arcade_video_wanted = self.session.app().arcade_video_path();
        let video_live = self.arcade_video_face.is_some()
            && self.arcade_video_path.is_some()
            && self.arcade_video_path == self.arcade_video_wanted;
        let crt_cover = self.session.app().arcade_cover_path();
        if video_live {
            faces.crt = self.arcade_video_face;
        } else if let Some(tex) = crt_cover
            .as_deref()
            .and_then(|p| self.arcade_crt_tex(compositor, p))
        {
            faces.crt = Some(tex);
        } else {
            // 没有封面也没有视频：给机台画一张自己的标题卡，而不是留在霓虹占位上
            // （那块占位和整个 Console Flat 调色板不是一套，插板后停在 attract 上
            // 看着像没做完的占位图）。
            let face = slot_ui::cabinet::crt_idle_face(
                &view.title,
                view.meta.as_deref(),
                ARCADE_CRT_W,
                ARCADE_CRT_H,
            );
            let face = UndoFace {
                rgba: face.rgba,
                w: face.w,
                h: face.h,
            };
            faces.crt = Some(upload_sized(compositor, &mut self.arcade_texs, face));
        }
        if let Some(fx) = self.arcade_fx {
            faces.coin = Some((fx.0, fx.1, fx.2));
            faces.coin_ring = Some((fx.3, fx.4, fx.5));
            faces.coin_plus = Some((fx.6, fx.7, fx.8));
        } else {
            let fx = self.arcade_fx_texs(compositor);
            faces.coin = Some((fx.0, fx.1, fx.2));
            faces.coin_ring = Some((fx.3, fx.4, fx.5));
            faces.coin_plus = Some((fx.6, fx.7, fx.8));
        }
        self.session.app_mut().set_arcade_faces(faces);
        self.arcade_shown = Some(view);
    }

    /// 投币特效贴图（金币 / 火花环 / 「+1」）：整个街机相位只烘一次。
    fn arcade_fx_texs(&mut self, compositor: &mut Compositor) -> (TexId, u32, u32, TexId, u32, u32, TexId, u32, u32) {
        if let Some(fx) = self.arcade_fx {
            return fx;
        }
        let coin = compositor.create_texture(24, 24, &slot_ui::cabinet::coin_token(24, 24));
        let ring = compositor.create_texture(48, 48, &slot_ui::cabinet::coin_ring(48, 48));
        let plus = match arcade_text_face("+1", 20, 12, 10.0, [0xff, 0xec, 0xa0]) {
            Some(face) => compositor.create_texture(face.w, face.h, &face.rgba),
            None => compositor.create_texture(1, 1, &[255, 255, 255, 0]),
        };
        let fx = (coin, 24, 24, ring, 48, 48, plus, 20, 12);
        self.arcade_fx = Some(fx);
        fx
    }

    fn release_arcade(&mut self, compositor: &mut Compositor) {
        if self.arcade_shown.is_none() && self.arcade_texs.is_empty() {
            return;
        }
        for texture in self.arcade_texs.drain(..) {
            compositor.delete_texture(texture);
        }
        self.session.app_mut().set_arcade_faces(crate::app::ArcadeFaces::default());
        self.arcade_shown = None;
    }

    /// 离开街机界面：释放封面、CRT、文字、弹窗和投币特效等全部街机缓存纹理。
    fn release_arcade_covers(&mut self, compositor: &mut Compositor) {
        for (_, (id, _, _, _)) in self.arcade_cover_cache.drain() {
            compositor.delete_texture(id);
        }
        for (_, (id, _, _, _)) in self.arcade_crt_cache.drain() {
            compositor.delete_texture(id);
        }
        for (_, (id, _, _, _)) in self.arcade_text_cache.drain() {
            compositor.delete_texture(id);
        }
        if let Some((_, (id, _, _))) = self.arcade_modal_cache.take() {
            compositor.delete_texture(id);
        }
        if let Some((coin, _, _, ring, _, _, plus, _, _)) = self.arcade_fx.take() {
            compositor.delete_texture(coin);
            compositor.delete_texture(ring);
            compositor.delete_texture(plus);
        }
    }

    /// 街机主界面 CRT 的介绍视频：选中卡带换了就切视频/封面，播完自动循环。
    fn sync_arcade_video(&mut self, compositor: &mut Compositor) {
        // 视频文件可能是运行中从 Web 上传的（上传不会改 `ArcadeView`），所以
        // 每秒按当前选中板重查一次路径，不能只靠视图变化。
        let now = Instant::now();
        let stale = self.arcade_video_checked.map_or(true, |at| {
            now.duration_since(at) >= std::time::Duration::from_secs(1)
        });
        if stale {
            self.arcade_video_wanted = self.session.app().arcade_video_path();
            self.arcade_video_checked = Some(now);
        }
        if self.arcade_video_path != self.arcade_video_wanted {
            self.stop_arcade_video(compositor);
            self.arcade_video_path = self.arcade_video_wanted.clone();
            if let Some(path) = self.arcade_video_wanted.clone() {
                self.start_arcade_video(path);
            }
        }
        let Some(job) = self.arcade_video.as_mut() else {
            return;
        };
        if job.next_frame.is_some_and(|at| now < at) {
            return;
        }
        let mut finished = false;
        match job.events.try_recv() {
            Ok(crate::intro_video::VideoEvent::Frame {
                rgba,
                width,
                height,
                duration_ms,
            }) => {
                job.frames += 1;
                let duration = std::time::Duration::from_millis(u64::from(duration_ms.max(16)));
                // 任意尺寸的视频都按 4:3 contain 进玻璃（留黑边 + 扫描线），
                // 不拉伸；和封面走同一套 `crt_ground`。
                let frame = slot_ui::cabinet::crt_video_frame(
                    &rgba,
                    width,
                    height,
                    ARCADE_CRT_W,
                    ARCADE_CRT_H,
                );
                match self.arcade_video_face {
                    Some((tex, w, h)) if w == ARCADE_CRT_W && h == ARCADE_CRT_H => {
                        compositor.update_texture(tex, ARCADE_CRT_W, ARCADE_CRT_H, &frame);
                    }
                    Some((tex, _, _)) => {
                        compositor.delete_texture(tex);
                        let tex = compositor.create_texture(ARCADE_CRT_W, ARCADE_CRT_H, &frame);
                        self.arcade_video_face = Some((tex, ARCADE_CRT_W, ARCADE_CRT_H));
                        self.session
                            .app_mut()
                            .set_arcade_crt_face(Some((tex, ARCADE_CRT_W, ARCADE_CRT_H)));
                    }
                    None => {
                        let tex = compositor.create_texture(ARCADE_CRT_W, ARCADE_CRT_H, &frame);
                        self.arcade_video_face = Some((tex, ARCADE_CRT_W, ARCADE_CRT_H));
                        self.session
                            .app_mut()
                            .set_arcade_crt_face(Some((tex, ARCADE_CRT_W, ARCADE_CRT_H)));
                    }
                }
                job.next_frame = Some(now + duration);
            }
            Ok(crate::intro_video::VideoEvent::Done) | Err(TryRecvError::Disconnected) => {
                finished = true;
            }
            Err(TryRecvError::Empty) => {}
        }
        if finished {
            let frames = job.frames;
            if frames == 0 {
                // 解码失败：别在原地空转，退回封面。
                self.arcade_video = None;
                self.arcade_video_path = None;
            } else if let Some(path) = self.arcade_video_path.clone() {
                // attract 里的视频播完从头再来。
                self.start_arcade_video(path);
            }
        }
    }

    fn start_arcade_video(&mut self, path: PathBuf) {
        // 两帧队列给解码线程背压：纹理上传跟不上时它等，不会囤几百帧。
        let (tx, events) = mpsc::sync_channel(2);
        let demo = path;
        let spawned = std::thread::Builder::new()
            .name("slot-arcade-video".into())
            .spawn(move || {
                lower_intro_priority();
                let _ = crate::intro_video::decode_stream(
                    &demo,
                    |rgba, width, height, duration_ms| {
                        tx.send(crate::intro_video::VideoEvent::Frame {
                            rgba,
                            width,
                            height,
                            duration_ms,
                        })
                        .is_ok()
                    },
                );
                let _ = tx.send(crate::intro_video::VideoEvent::Done);
            });
        self.arcade_video = spawned.ok().map(|_| ArcadeVideoJob {
            events,
            next_frame: None,
            frames: 0,
        });
    }

    /// 停掉视频并删掉帧纹理；封面纹理归 `arcade_texs` 管，视图下次变化时
    /// `sync_arcade` 会重新贴回去。
    fn stop_arcade_video(&mut self, compositor: &mut Compositor) {
        self.arcade_video = None;
        if let Some((tex, _, _)) = self.arcade_video_face.take() {
            compositor.delete_texture(tex);
        }
    }

    /// 服务门整页贴图：视图不变就复用，变了才重建（同 `sync_arcade`）。
    fn sync_service(&mut self, compositor: &mut Compositor) {
        let view = self.session.app().service_view();
        if view.is_none() {
            self.release_service(compositor);
            return;
        }
        if self.service_shown == view {
            return;
        }
        self.release_service(compositor);
        let Some(view) = view else {
            return;
        };
        let lang = self.session.app().language();
        let face = slot_ui::service_panel::service_page_face(&view, lang);
        let (tex, w, h) = upload_sized(compositor, &mut self.service_texs, face);
        self.session
            .app_mut()
            .set_service_faces(crate::app::ServiceFaces { page: Some((tex, w, h)) });
        self.service_shown = Some(view);
    }

    fn release_service(&mut self, compositor: &mut Compositor) {
        if self.service_shown.is_none() && self.service_texs.is_empty() {
            return;
        }
        for texture in self.service_texs.drain(..) {
            compositor.delete_texture(texture);
        }
        self.session
            .app_mut()
            .set_service_faces(crate::app::ServiceFaces::default());
        self.service_shown = None;
    }

    fn sync_transfer(&mut self, compositor: &mut Compositor) {
        let Some(view) = self.session.app().transfer_view() else {
            self.release_transfer(compositor);
            return;
        };
        self.sync_transfer_blank(compositor);
        let sizes: Vec<String> = view
            .assets
            .iter()
            .map(|asset| transfer_size_text(asset.size))
            .collect();
        let mut key = format!(
            "{:?}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            view.flow,
            view.reverse,
            view.host,
            view.partial,
            view.title,
            view.status,
            view.content,
            view.game,
            view.platform_line,
            view.role_local,
            view.role_peer,
            view.group_cart,
            view.group_save,
            view.not_included,
            view.partial_note,
            view.waiting_line,
            view.waiting_after,
        );
        for (asset, size) in view.assets.iter().zip(&sizes) {
            key.push_str(&format!("|{:?}:{}:{}", asset.group, asset.label, size));
        }
        if self.transfer_docket_key.as_deref() != Some(key.as_str()) {
            let cart: Vec<_> = view
                .assets
                .iter()
                .zip(&sizes)
                .filter(|(asset, _)| asset.group == crate::app::TransferAssetGroup::Cart)
                .map(|(asset, size)| slot_ui::transfer_docket::DocketAsset {
                    label: &asset.label,
                    size,
                })
                .collect();
            let save: Vec<_> = view
                .assets
                .iter()
                .zip(&sizes)
                .filter(|(asset, _)| asset.group == crate::app::TransferAssetGroup::Save)
                .map(|(asset, size)| slot_ui::transfer_docket::DocketAsset {
                    label: &asset.label,
                    size,
                })
                .collect();
            let flow = match view.flow {
                crate::app::TransferFlow::Waiting => slot_ui::transfer_docket::DocketFlow::Waiting,
                crate::app::TransferFlow::Sending => slot_ui::transfer_docket::DocketFlow::Sending,
                crate::app::TransferFlow::Receiving => {
                    slot_ui::transfer_docket::DocketFlow::Receiving
                }
                crate::app::TransferFlow::Done => slot_ui::transfer_docket::DocketFlow::Done,
            };
            let face = slot_ui::transfer_docket::docket_face(&slot_ui::transfer_docket::DocketView {
                flow,
                reverse: view.reverse,
                host: view.host,
                title: &view.title,
                status: &view.status,
                content: &view.content,
                game: &view.game,
                platform_line: &view.platform_line,
                role_local: &view.role_local,
                role_peer: &view.role_peer,
                group_cart: &view.group_cart,
                group_save: &view.group_save,
                not_included: &view.not_included,
                partial_note: &view.partial_note,
                waiting_line: &view.waiting_line,
                waiting_after: &view.waiting_after,
                footer_hint: &view.footer_hint,
                cart: &cart,
                save: &save,
            });
            let tex = compositor.create_texture(face.w, face.h, &face.rgba);
            if let Some(old) = self.transfer_docket.take() {
                compositor.delete_texture(old.tex);
            }
            self.transfer_docket = Some(SyncFace {
                tex,
                w: face.w,
                h: face.h,
            });
            self.transfer_docket_key = Some(key);
        }

        let dynamic = (
            view.percent,
            view.bytes_done,
            view.bytes_total,
            matches!(view.flow, crate::app::TransferFlow::Waiting),
        );
        if self.transfer_dynamic_key != Some(dynamic) {
            if let Some(old) = self.transfer_percent.take() {
                compositor.delete_texture(old.tex);
            }
            if let Some(old) = self.transfer_bytes.take() {
                compositor.delete_texture(old.tex);
            }
            if view.flow != crate::app::TransferFlow::Waiting {
                let percent = slot_ui::line_face_coloured(
                    &format!("{}%", view.percent),
                    140.0,
                    32.0,
                    slot_ui::switch_style::ink(),
                );
                if percent.w > 0 && percent.h > 0 {
                    let tex = compositor.create_texture(percent.w, percent.h, &percent.rgba);
                    self.transfer_percent = Some(SyncFace {
                        tex,
                        w: percent.w,
                        h: percent.h,
                    });
                }
                let bytes = slot_ui::line_face_coloured(
                    &format!(
                        "{} / {}",
                        transfer_size_text(view.bytes_done),
                        transfer_size_text(view.bytes_total)
                    ),
                    220.0,
                    10.0,
                    slot_ui::switch_style::ink_dim(),
                );
                if bytes.w > 0 && bytes.h > 0 {
                    let tex = compositor.create_texture(bytes.w, bytes.h, &bytes.rgba);
                    self.transfer_bytes = Some(SyncFace {
                        tex,
                        w: bytes.w,
                        h: bytes.h,
                    });
                }
            }
            self.transfer_dynamic_key = Some(dynamic);
        }

        self.session.app_mut().set_transfer_faces(TransferFaces {
            docket: self.transfer_docket,
            percent: self.transfer_percent,
            bytes: self.transfer_bytes,
        });
    }

    fn release_transfer(&mut self, compositor: &mut Compositor) {
        if let Some(old) = self.transfer_docket.take() {
            compositor.delete_texture(old.tex);
        }
        if let Some(old) = self.transfer_percent.take() {
            compositor.delete_texture(old.tex);
        }
        if let Some(old) = self.transfer_bytes.take() {
            compositor.delete_texture(old.tex);
        }
        self.transfer_docket_key = None;
        self.transfer_dynamic_key = None;
        self.session
            .app_mut()
            .set_transfer_faces(TransferFaces::default());
        self.release_transfer_blank(compositor);
    }

    fn sync_transfer_blank(&mut self, compositor: &mut Compositor) {
        let Some(cart) = self.session.app().transfer_preview_cart() else {
            self.release_transfer_blank(compositor);
            return;
        };
        let key = format!("{:?}|{:?}|{:?}", cart.platform, cart.stem, cart.shell);
        if self.transfer_blank_key.as_deref() == Some(&key) {
            return;
        }
        let face = cart_face(&cart);
        let tex = compositor.create_texture(face.w, face.h, &face.rgba);
        if let Some(old) = self.transfer_blank_tex.take() {
            compositor.delete_texture(old);
        }
        self.transfer_blank_tex = Some(tex);
        self.transfer_blank_key = Some(key);
        self.session
            .app_mut()
            .set_transfer_blank_face(Some((tex, face.w, face.h)));
    }

    fn release_transfer_blank(&mut self, compositor: &mut Compositor) {
        if let Some(texture) = self.transfer_blank_tex.take() {
            compositor.delete_texture(texture);
        }
        if self.transfer_blank_key.take().is_some() {
            self.session.app_mut().set_transfer_blank_face(None);
        }
    }

    /// Rasterise the X-hold game intro once: plate, title, description and an
    /// uncropped cover thumbnail.
    fn sync_game_intro(&mut self, compositor: &mut Compositor) {
        let lang = self.session.app().language();
        if self.session.app().game_intro().is_none() {
            self.release_intro(compositor);
            return;
        }
        self.poll_intro_video(compositor);
        let Some(intro) = self.session.app().game_intro() else {
            self.release_intro(compositor);
            return;
        };
        let rebuild = intro.rebuild;
        if rebuild {
            self.release_intro(compositor);
            self.session.app_mut().clear_game_intro_faces();
        }
        let Some(intro) = self.session.app().game_intro() else {
            self.release_intro(compositor);
            return;
        };
        let scroll = intro.scroll;
        if let Some(faces) = intro.faces.as_ref() {
            if faces.body_scroll != scroll {
                let description = intro.description.clone();
                let width = faces.body.1;
                let old_body = faces.body.0;
                let (body_face, max_scroll) = intro_scrolling_face(
                    &description,
                    width,
                    252,
                    scroll,
                    crate::app::INTRO_TEXT,
                );
                let body_tex =
                    compositor.create_texture(body_face.w, body_face.h, &body_face.rgba);
                compositor.delete_texture(old_body);
                self.intro_texs.retain(|texture| *texture != old_body);
                self.intro_texs.push(body_tex);
                self.session.app_mut().set_game_intro_body(
                    (body_tex, body_face.w, body_face.h),
                    scroll,
                );
                self.session.app_mut().set_game_intro_scroll(max_scroll);
            }
            return;
        }
        let description = intro.description.clone();
        let stats = intro.stats.clone();
        let achievements = intro.achievements.clone();
        let demo = intro.demo.clone();
        let platform = intro.platform;
        let shell = intro.shell;
        let title = intro.title.clone();
        let plate = slot_ui::switch_style::rounded_face(
            640,
            420,
            18.0,
            crate::app::INTRO_PANEL,
            Some(crate::app::INTRO_PANEL_EDGE),
        );
        // The card no longer repeats the cartridge label: its white title art
        // was the "shelf title" showing through on the paper. Only a demo video
        // keeps a side column.
        let (body_w, body_h) = if demo.is_some() {
            (300, 252)
        } else {
            (576, 252)
        };
        let (body_face, max_scroll) =
            intro_scrolling_face(&description, body_w, body_h, 0, crate::app::INTRO_TEXT);
        let hint = if max_scroll > 0 {
            slot_ui::hint_face(
                "B",
                slot_i18n::t(lang, "device.app.intro.back_scroll"),
            )
        } else {
            slot_ui::hint_face("B", slot_i18n::t(lang, "device.app.common.back"))
        };
        let (hint_delete, hint_achievements) = if platform == slot_store::Platform::Ons {
            (
                slot_ui::hint_face(
                    "X",
                    slot_i18n::t(lang, "device.app.intro.delete_cart"),
                ),
                slot_ui::hint_face("Y", "切换脚本编码"),
            )
        } else {
            (
                slot_ui::hint_face(
                    "X",
                    slot_i18n::t(lang, "device.app.intro.delete_cart"),
                ),
                slot_ui::hint_face(
                    "Y",
                    slot_i18n::t(lang, "device.app.intro.achievements"),
                ),
            )
        };
        // A previous intro should already have released these; drain anything
        // left so reopening cannot silently accumulate GL textures. This must
        // happen before the new stats faces are uploaded: otherwise the new
        // textures are in `intro_texs` and get released again, leaving black
        // rectangles where the two lines should be.
        self.release_intro(compositor);
        let stats_face = intro_stats_face(&stats, crate::app::INTRO_MUTED);
        let stats_tex = stats_face.as_ref().map(|face| {
            let tex = compositor.create_texture(face.w, face.h, &face.rgba);
            self.intro_texs.push(tex);
            (tex, face.w, face.h)
        });
        let achievements_face = intro_stats_face(&achievements, crate::app::INTRO_TEXT);
        let achievements_tex = achievements_face.as_ref().map(|face| {
            let tex = compositor.create_texture(face.w, face.h, &face.rgba);
            self.intro_texs.push(tex);
            (tex, face.w, face.h)
        });
        let title_face = intro_title_face(&title);
        let title_tex = compositor.create_texture(title_face.w, title_face.h, &title_face.rgba);
        self.intro_texs.push(title_tex);
        let plate_tex = compositor.create_texture(plate.w, plate.h, &plate.rgba);
        let back_face = intro_back_face(platform, shell, &title, lang);
        let back_tex = compositor.create_texture(back_face.w, back_face.h, &back_face.rgba);
        self.intro_texs.push(back_tex);
        self.session
            .app_mut()
            .set_game_intro_back((back_tex, back_face.w, back_face.h));
        let body_tex = compositor.create_texture(body_face.w, body_face.h, &body_face.rgba);
        let hint_tex = compositor.create_texture(hint.w, hint.h, &hint.rgba);
        let hint_delete_tex =
            compositor.create_texture(hint_delete.w, hint_delete.h, &hint_delete.rgba);
        let hint_achievements_tex = compositor.create_texture(
            hint_achievements.w,
            hint_achievements.h,
            &hint_achievements.rgba,
        );
        self.intro_texs.extend([
            plate_tex,
            title_tex,
            body_tex,
            hint_tex,
            hint_delete_tex,
            hint_achievements_tex,
        ]);
        self.session
            .app_mut()
            .set_game_intro_faces(GameIntroFaces {
                plate: (plate_tex, plate.w, plate.h),
                title: (title_tex, title_face.w, title_face.h),
                body: (body_tex, body_face.w, body_face.h),
                body_scroll: 0,
                cover: None,
                video: None,
                hint: (hint_tex, hint.w, hint.h),
                hint_delete: (hint_delete_tex, hint_delete.w, hint_delete.h),
                hint_achievements: (hint_achievements_tex, hint_achievements.w, hint_achievements.h),
                stats: stats_tex,
                achievements: achievements_tex,
            });
        self.session.app_mut().set_game_intro_scroll(max_scroll);
        self.start_intro_video(demo);
    }

    fn start_intro_video(&mut self, demo: Option<PathBuf>) {
        let Some(demo) = demo else {
            self.intro_video = None;
            return;
        };
        if self
            .intro_video
            .as_ref()
            .is_some_and(|job| job.demo == demo)
        {
            return;
        }
        // A two-frame queue gives the decoder backpressure: if texture upload
        // falls behind, it waits instead of buffering hundreds of RGBA frames.
        let (tx, events) = mpsc::sync_channel(2);
        let path = demo.clone();
        let spawned = std::thread::Builder::new()
            .name("slot-intro-video".into())
            .spawn(move || {
                lower_intro_priority();
                let _ = crate::intro_video::decode_stream(
                    &path,
                    |rgba, width, height, duration_ms| {
                        tx.send(crate::intro_video::VideoEvent::Frame {
                            rgba,
                            width,
                            height,
                            duration_ms,
                        })
                        .is_ok()
                    },
                );
                let _ = tx.send(crate::intro_video::VideoEvent::Done);
            });
        self.intro_video = spawned.ok().map(|_| IntroVideoJob {
            demo,
            events,
            texture: None,
            next_frame: None,
        });
    }

    fn poll_intro_video(&mut self, compositor: &mut Compositor) {
        let Some(job) = self.intro_video.as_mut() else {
            return;
        };
        let now = Instant::now();
        if job.next_frame.is_some_and(|at| now < at) {
            return;
        }
        let mut finished = false;
        match job.events.try_recv() {
            Ok(crate::intro_video::VideoEvent::Frame {
                rgba,
                width,
                height,
                duration_ms,
            }) => {
                let duration = std::time::Duration::from_millis(u64::from(duration_ms.max(16)));
                if let Some(tex) = job.texture {
                    // One texture updated in place: no per-frame GL allocation
                    // and no 65MB of retained video textures.
                    compositor.update_texture(tex, width, height, &rgba);
                } else {
                    let tex = compositor.create_texture(width, height, &rgba);
                    job.texture = Some(tex);
                    self.intro_texs.push(tex);
                    self.session
                        .app_mut()
                        .set_game_intro_video(crate::app::IntroVideoFaces {
                            frames: vec![(tex, duration_ms)],
                            width,
                            height,
                        });
                }
                job.next_frame = Some(now + duration);
            }
            Ok(crate::intro_video::VideoEvent::Done) | Err(TryRecvError::Disconnected) => {
                finished = true;
            }
            Err(TryRecvError::Empty) => {}
        }
        if finished {
            self.intro_video = None;
        }
    }

    /// Stop the decoder and release every texture owned by the closed intro.
    fn release_intro(&mut self, compositor: &mut Compositor) {
        self.intro_video = None;
        for texture in self.intro_texs.drain(..) {
            compositor.delete_texture(texture);
        }
    }

    /// Upload the active machine's chosen mask once and tell the app whether
    /// to draw it. The art lives on the card, like the reference project's
    /// overlay ring: the package ships only the README that explains it.
    fn sync_masks(&mut self, compositor: &mut Compositor) {
        let app = self.session.app();
        let wanted = app.mask_wanted();
        let platform = app.platform();
        let tate = app.tate();
        // 「反射」滤镜本身就要漏光（不选遮罩时用全透明 open mask）；此外带 x 的反射遮罩
        // 仍按上游约定在任何滤镜下自动启用。
        let glow = app.screen_shader() == slot_store::Shader::Reflective
            || (wanted && app.current_mask_reflects());
        let name = app.current_mask().map(str::to_string);
        let dir = app.mask_dir_name().unwrap_or("FC");
        if wanted {
            if let Some(name) = name {
                let key = format!("{dir}/{name}");
                if self.fc_mask_tex.is_none()
                    || self.fc_mask_tex_name.as_deref() != Some(key.as_str())
                {
                    let root = self
                        .session
                        .app()
                        .root()
                        .map(std::path::Path::to_path_buf);
                    // 遮罩同目录的同名 JSON 描述自定义画面窗口。和 PNG 同一刷新
                    // 时机、同一缓存 key：只在遮罩重载时读一次，热路径不碰盘。
                    let overlay_dir = root.as_ref().map(|root| root.join("Overlay").join(dir));
                    let window = overlay_dir
                        .as_deref()
                        .filter(|_| slot_card_ops::mask_window::platform_supported(platform))
                        .and_then(|dir| {
                            let picture = slot_card_ops::mask_window::read(
                                dir,
                                &name,
                                (slot_ui::out_w(), slot_ui::out_h()),
                            );
                            if picture.is_none() {
                                if let Some(path) =
                                    slot_card_ops::mask_window::sidecar_path(dir, &name)
                                {
                                    if path.is_file() {
                                        eprintln!(
                                            "slot: ignore mask picture window {}",
                                            path.display()
                                        );
                                    }
                                }
                            }
                            picture
                        });
                    self.mask_window =
                        window.map(|p| [p.x as f32, p.y as f32, p.w as f32, p.h as f32]);
                    let loaded = root
                        .map(|root| root.join("Overlay").join(dir).join(&name))
                        .filter(|path| path.is_file())
                        .and_then(|path| bezel_face(&path, slot_ui::out_w(), slot_ui::out_h()).map(|rgba| (path, rgba)));
                    match loaded {
                        Some((path, rgba)) => {
                            self.fc_mask_tex =
                                Some(compositor.create_texture(slot_ui::out_w(), slot_ui::out_h(), &rgba));
                            self.fc_mask_tex_name = Some(key);
                            self.fc_mask_missing = false;
                            eprintln!("slot: {dir} mask {}", path.display());
                        }
                        None => {
                            self.fc_mask_tex = None;
                            self.fc_mask_tex_name = None;
                            self.mask_window = None;
                            if !self.fc_mask_missing {
                                self.fc_mask_missing = true;
                                eprintln!("slot: no {dir} mask at Overlay/{dir}/{name}");
                            }
                        }
                    }
                }
                self.session.app_mut().set_mask_face(self.fc_mask_tex);
            }
        } else if self.session.app().mask_face().is_some() {
            self.session.app_mut().set_mask_face(None);
        }
        // 自定义画面窗口只对六台卡带机生效；竖屏旋转（TATE）不参与。
        let window = if wanted
            && slot_card_ops::mask_window::platform_supported(platform)
            && !tate
        {
            self.mask_window
        } else {
            None
        };
        compositor.set_picture_window(window);
        // 选了遮罩（反射或普通）就按它的 alpha 当孔/墙；没选遮罩时由 open mask 整圈外溢。
        compositor.set_glow_mask(if wanted {
            self.session.app().mask_face()
        } else {
            None
        });
        compositor.set_glow_enabled(glow);
        if self.session.app().quick_menu().is_none() {
            return;
        }

        // Each mask row prints its chosen file name, so its value is a dynamic
        // face rather than one of the fixed QuickValues.
        // Shelf BGM current track filename on QuickRow::BgmNext with smooth
        // marquee scrolling when the filename exceeds the right-hand slot width.
        {
            const BGM_MAX_W: u32 = 280;
            let on_bgm_page = self
                .session
                .app()
                .quick_menu()
                .is_some_and(|r| slot_ui::QuickRow::SHELF_SOUND.contains(&r));
            let label = self
                .session
                .app()
                .bgm_track_name()
                .map(|s| s.to_string())
                .unwrap_or_else(|| {
                    slot_i18n::t(self.session.app().language(), "device.app.common.none")
                        .to_string()
                });
            if self.bgm_track_value_shown.as_deref() != Some(label.as_str()) {
                if let Some(old) = self.bgm_track_value_tex.take() {
                    compositor.delete_texture(old[0].0);
                    compositor.delete_texture(old[1].0);
                }
                let f0 = quick_value_face(&label, false);
                let f1 = quick_value_face(&label, true);
                let wide = f0.w > BGM_MAX_W || f1.w > BGM_MAX_W;
                if wide {
                    let h0 = f0.h.max(1);
                    let h1 = f1.h.max(1);
                    let zero0 = vec![0u8; (BGM_MAX_W * h0 * 4) as usize];
                    let zero1 = vec![0u8; (BGM_MAX_W * h1 * 4) as usize];
                    let t0 = compositor.create_texture(BGM_MAX_W, h0, &zero0);
                    let t1 = compositor.create_texture(BGM_MAX_W, h1, &zero1);
                    let pair = [(t0, BGM_MAX_W, h0), (t1, BGM_MAX_W, h1)];
                    self.bgm_track_value_tex = Some(pair);
                    self.bgm_marquee_faces = Some([f0, f1]);
                    self.bgm_marquee_since = std::time::Instant::now();
                    self.bgm_marquee_shift = usize::MAX;
                    self.session.app_mut().set_bgm_track_value(Some(pair));
                } else {
                    let t0 = compositor.create_texture(f0.w, f0.h, &f0.rgba);
                    let t1 = compositor.create_texture(f1.w, f1.h, &f1.rgba);
                    let pair = [(t0, f0.w, f0.h), (t1, f1.w, f1.h)];
                    self.bgm_track_value_tex = Some(pair);
                    self.bgm_marquee_faces = None;
                    self.session.app_mut().set_bgm_track_value(Some(pair));
                }
                self.bgm_track_value_shown = Some(label);
            }
            if matches!(
                self.session.app().phase(),
                crate::app::Phase::QuickMenu { row } if row.page() == &slot_ui::QuickRow::SHELF_SOUND
            ) {
                let sfx_label = self.session.app().switch_sfx_display_label();
                if self.switch_sfx_value_shown.as_deref() != Some(sfx_label.as_str()) {
                    if let Some(old) = self.switch_sfx_value_tex.take() {
                        compositor.delete_texture(old[0].0);
                        compositor.delete_texture(old[1].0);
                    }
                    let f0 = quick_value_face(&sfx_label, false);
                    let f1 = quick_value_face(&sfx_label, true);
                    let t0 = compositor.create_texture(f0.w, f0.h, &f0.rgba);
                    let t1 = compositor.create_texture(f1.w, f1.h, &f1.rgba);
                    let pair = [(t0, f0.w, f0.h), (t1, f1.w, f1.h)];
                    self.switch_sfx_value_tex = Some(pair);
                    self.session.app_mut().set_switch_sfx_value(Some(pair));
                    self.switch_sfx_value_shown = Some(sfx_label);
                }
                let cart_label = self.session.app().cart_sfx_display_label();
                if self.cart_sfx_value_shown.as_deref() != Some(cart_label.as_str()) {
                    if let Some(old) = self.cart_sfx_value_tex.take() {
                        compositor.delete_texture(old[0].0);
                        compositor.delete_texture(old[1].0);
                    }
                    let f0 = quick_value_face(&cart_label, false);
                    let f1 = quick_value_face(&cart_label, true);
                    let t0 = compositor.create_texture(f0.w, f0.h, &f0.rgba);
                    let t1 = compositor.create_texture(f1.w, f1.h, &f1.rgba);
                    let pair = [(t0, f0.w, f0.h), (t1, f1.w, f1.h)];
                    self.cart_sfx_value_tex = Some(pair);
                    self.session.app_mut().set_cart_sfx_value(Some(pair));
                    self.cart_sfx_value_shown = Some(cart_label);
                }
            }
            if on_bgm_page {
                if let (Some(faces), Some(pair)) =
                    (self.bgm_marquee_faces.as_ref(), self.bgm_track_value_tex)
                {
                    let max_w = faces[0].w.max(faces[1].w);
                    let max_shift = max_w.saturating_sub(BGM_MAX_W) as f32;
                    let hold_start = 1.2_f32;
                    let scroll_secs = (max_shift / 48.0).max(0.5);
                    let hold_end = 1.0_f32;
                    let cycle = hold_start + scroll_secs + hold_end;
                    let t = self.bgm_marquee_since.elapsed().as_secs_f32() % cycle;
                    let shift = if t < hold_start {
                        0usize
                    } else if t < hold_start + scroll_secs {
                        (((t - hold_start) / scroll_secs) * max_shift).round() as usize
                    } else {
                        max_shift as usize
                    };
                    if shift != self.bgm_marquee_shift {
                        self.bgm_marquee_shift = shift;
                        for (idx, face) in faces.iter().enumerate() {
                            let h = face.h as usize;
                            let src_w = face.w as usize;
                            let dst_w = BGM_MAX_W as usize;
                            let need = dst_w * h * 4;
                            self.bgm_marquee_scratch.resize(need, 0);
                            self.bgm_marquee_scratch.fill(0);
                            let x0 = shift.min(src_w.saturating_sub(dst_w));
                            let copy_w = dst_w.min(src_w.saturating_sub(x0));
                            for row in 0..h {
                                let src_off = (row * src_w + x0) * 4;
                                let dst_off = row * dst_w * 4;
                                self.bgm_marquee_scratch[dst_off..dst_off + copy_w * 4]
                                    .copy_from_slice(&face.rgba[src_off..src_off + copy_w * 4]);
                            }
                            compositor.update_texture(
                                pair[idx].0,
                                BGM_MAX_W,
                                face.h,
                                &self.bgm_marquee_scratch,
                            );
                        }
                    }
                }
            }
        }

        let label = self.session.app().mask_label_for(CartPlatform::Fc);
        if self.fc_mask_value_shown.as_deref() != Some(label.as_str()) {
            let face = quick_value_face(&label, false);
            let tex = compositor.create_texture(face.w, face.h, &face.rgba);
            self.fc_mask_value_tex = Some(tex);
            self.fc_mask_value_shown = Some(label);
            self.session
                .app_mut()
                .set_fc_mask_value(Some((tex, face.w, face.h)));
        }
        let label = self.session.app().mask_label_for(CartPlatform::Gb);
        if self.gb_mask_value_shown.as_deref() != Some(label.as_str()) {
            let face = quick_value_face(&label, false);
            let tex = compositor.create_texture(face.w, face.h, &face.rgba);
            self.gb_mask_value_tex = Some(tex);
            self.gb_mask_value_shown = Some(label);
            self.session
                .app_mut()
                .set_gb_mask_value(Some((tex, face.w, face.h)));
        }
        let label = self.session.app().mask_label_for(CartPlatform::Gbc);
        if self.gbc_mask_value_shown.as_deref() != Some(label.as_str()) {
            let face = quick_value_face(&label, false);
            let tex = compositor.create_texture(face.w, face.h, &face.rgba);
            self.gbc_mask_value_tex = Some(tex);
            self.gbc_mask_value_shown = Some(label);
            self.session
                .app_mut()
                .set_gbc_mask_value(Some((tex, face.w, face.h)));
        }
        let label = self.session.app().mask_label_for(CartPlatform::Sfc);
        if self.sfc_mask_value_shown.as_deref() != Some(label.as_str()) {
            let face = quick_value_face(&label, false);
            let tex = compositor.create_texture(face.w, face.h, &face.rgba);
            self.sfc_mask_value_tex = Some(tex);
            self.sfc_mask_value_shown = Some(label);
            self.session
                .app_mut()
                .set_sfc_mask_value(Some((tex, face.w, face.h)));
        }
        let label = self.session.app().mask_label_for(CartPlatform::Gba);
        if self.gba_mask_value_shown.as_deref() != Some(label.as_str()) {
            let face = quick_value_face(&label, false);
            let tex = compositor.create_texture(face.w, face.h, &face.rgba);
            self.gba_mask_value_tex = Some(tex);
            self.gba_mask_value_shown = Some(label);
            self.session
                .app_mut()
                .set_gba_mask_value(Some((tex, face.w, face.h)));
        }
        let label = self.session.app().mask_label_for(CartPlatform::Md);
        if self.md_mask_value_shown.as_deref() != Some(label.as_str()) {
            let face = quick_value_face(&label, false);
            let tex = compositor.create_texture(face.w, face.h, &face.rgba);
            self.md_mask_value_tex = Some(tex);
            self.md_mask_value_shown = Some(label);
            self.session
                .app_mut()
                .set_md_mask_value(Some((tex, face.w, face.h)));
        }
        let label = self.session.app().mask_label_for(CartPlatform::Arcade);
        if self.arcade_mask_value_shown.as_deref() != Some(label.as_str()) {
            let face = quick_value_face(&label, false);
            let tex = compositor.create_texture(face.w, face.h, &face.rgba);
            self.arcade_mask_value_tex = Some(tex);
            self.arcade_mask_value_shown = Some(label);
            self.session
                .app_mut()
                .set_arcade_mask_value(Some((tex, face.w, face.h)));
        }
        let label = self.session.app().mask_label_for(CartPlatform::Neogeo);
        if self.neogeo_mask_value_shown.as_deref() != Some(label.as_str()) {
            let face = quick_value_face(&label, false);
            let tex = compositor.create_texture(face.w, face.h, &face.rgba);
            self.neogeo_mask_value_tex = Some(tex);
            self.neogeo_mask_value_shown = Some(label);
            self.session
                .app_mut()
                .set_neogeo_mask_value(Some((tex, face.w, face.h)));
        }
    }

    pub fn render(&mut self, compositor: &mut Compositor, window: (u32, u32)) {
        static FIRST_RENDER_PROBED: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(false);
        let probe = !FIRST_RENDER_PROBED.swap(true, std::sync::atomic::Ordering::Relaxed);
        if probe {
            crate::boot_time::mark("render: start");
        }
        let trace_first_paint = !self.boot_paint_traced;
        if trace_first_paint {
            self.boot_paint_traced = true;
            self.boot_paint_tracing = true;
            crate::boot_time::mark("paint enter");
        }
        compositor.fit(window);
        if probe {
            crate::boot_time::mark("render: fit done");
        }
        if trace_first_paint {
            crate::boot_time::mark("paint fit done");
        }
        self.compose_inner(compositor, probe);
        if probe {
            crate::boot_time::mark("render: compose done");
        }
        if trace_first_paint {
            crate::boot_time::mark("paint compose returned");
        }
        if probe {
            crate::boot_time::mark("render: end_frame start");
        }
        compositor.end_frame(window);
        if probe {
            crate::boot_time::mark("render: end_frame done");
        }
        if trace_first_paint {
            crate::boot_time::mark("paint end-frame done");
        }
        // 截图读的是刚 blit 到默认帧缓冲的那一帧；必须在 present/swap 之前。
        self.session.capture_shot(compositor, window);
        if trace_first_paint {
            crate::boot_time::mark("paint capture done");
            self.boot_paint_tracing = false;
        }
    }

    pub fn compose(&mut self, compositor: &mut Compositor) {
        self.compose_inner(compositor, false);
    }

    fn compose_inner(&mut self, compositor: &mut Compositor, probe: bool) {
        let trace_paint = self.boot_paint_tracing;
        let reveal_now = Instant::now();
        if let Some(target) = self.title_reveal.settle(reveal_now) {
            if matches!(target, RevealTarget::Full) {
                if let Some(tex) = self.shelf_title_prev_tex.take() {
                    compositor.delete_texture(tex);
                }
                self.shelf_title_prev_shown = None;
            }
            crate::boot_time::mark("title fade end");
        }
        if !matches!(
            self.title_reveal,
            TitleReveal::Fading {
                origin: RevealOrigin::Fallback,
                ..
            }
        ) {
            if let Some(tex) = self.shelf_title_prev_tex.take() {
                compositor.delete_texture(tex);
            }
            self.shelf_title_prev_shown = None;
        }
        // One language for every panel this call re-rasterises, so a switch
        // mid-frame cannot mix the two.
        let lang = self.session.app().language();
        // Fast-Resume shows the game first; the shelf's cart faces, network
        // chips, platform shadows and link artwork are not visible underneath
        // the opaque in-game menu. Building them on the first gameplay frame
        // put ~0.75 s of shelf-only CPU/GPU work on the boot critical path.
        // Keep the game picture and HUD syncs untouched, and let the shelf
        // path below build these assets once the game is actually being left.
        let in_game_frame = matches!(
            self.session.app().phase(),
            Phase::Playing { .. } | Phase::Inserting { .. }
        );
        self.sync_front_deck(compositor);
        self.sync_quick_specials(compositor);
        self.sync_quick_title(compositor);
        self.sync_quick_chords(compositor);
        // A TATE core (FBNeo) names its turn while loading; publish it before the
        // canvas/picture rects below are derived from it.
        self.session.sync_core_rotation();
        // 核心本轮实际交出的画面尺寸：街机画布比板子的分辨率大，补边要裁掉。
        self.session.sync_core_picture();
        // The canvas the picture is composited into: the Advance's 240x160, or a
        // Famicom's 256x224. It has to be told before the picture/source rects
        // are, because those are ratios of *this* canvas and the pipeline sizes
        // the game texture from it.
        let (frame_w, frame_h) = self.session.app().frame_size();
        compositor.set_frame_size(frame_w, frame_h);
        compositor.set_blue_light(self.session.app().blue_light());
        compositor.set_picture(self.session.app().picture_rect());
        compositor.set_screen_fit(self.session.app().picture_fit());
        compositor.set_fit_from_picture(self.session.app().picture_from_picture());
        compositor.set_fit_aspect(self.session.app().picture_aspect());
        compositor.set_screen_effect(match self.session.app().screen_shader() {
            slot_store::Shader::Off => ScreenEffect::None,
            slot_store::Shader::Lcd3x => ScreenEffect::Lcd3x,
            slot_store::Shader::Grid => ScreenEffect::Grid,
            slot_store::Shader::Dot => ScreenEffect::Dot,
            slot_store::Shader::Halftone => ScreenEffect::Halftone,
            slot_store::Shader::Simpletex => ScreenEffect::Simpletex,
            slot_store::Shader::FourPass => ScreenEffect::FourPass,
            // 「反射」现在由独立的 GlowPass 实现，基础画面保持干净的原图。
            slot_store::Shader::Reflective => ScreenEffect::None,
        });
        compositor.set_frame_blend(match self.session.app().blending() {
            slot_store::Blending::Off => slot_gfx::FrameBlend::Off,
            slot_store::Blending::Mix => slot_gfx::FrameBlend::Mix,
            slot_store::Blending::Ghosting => slot_gfx::FrameBlend::Ghosting,
        });
        compositor.set_frame_lcd(self.session.app().blending_lcd());
        compositor.set_shake(self.session.app().screen_shake());
        compositor.set_screen_power(self.session.app().screen_power());
        compositor.set_frame_lift(self.session.app().frame_lift());
        compositor.set_frame_split(self.session.app().frame_split());
        compositor.set_game_source_rect(self.session.app().source_rect());
        compositor.set_game_target_rect(self.session.app().arcade_game_rect());
        compositor.begin_frame();
        if trace_paint {
            crate::boot_time::mark("paint config done");
        }
        if self.draw_rebuild(compositor) {
            if trace_paint {
                crate::boot_time::mark("paint rebuild screen done");
            }
            return;
        }
        if trace_paint {
            crate::boot_time::mark("paint rebuild check done");
        }
        if let Some(frame) = self.session.frame() {
            let (w, h) = (frame.width(), frame.height());
            let mut hash = 0xcbf2_9ce4_8422_2325u64;
            for byte in frame.iter().step_by(32) {
                hash ^= *byte as u64;
                hash = hash.wrapping_mul(0x100_0000_01b3);
            }
            self.source_hash = hash;
            self.probe_freeze(&frame);
            // FBNeo hands TATE boards a landscape frame with the game lying on
            // its side.  Measured against the real core: a board that asks for
            // rotation 1 (1941, Daioh, DoDonPachi) comes upright after the
            // **counter-clockwise** turn; a mirrored board (rotation 3, e.g.
            // Contra) needs the clockwise one, which is the manual 翻转 switch.
            let turned = if self.session.app().tate_flip() {
                slot_gfx::rotate_cw(&frame, w, h, &mut self.tate_frame)
            } else {
                slot_gfx::rotate_ccw(&frame, w, h, &mut self.tate_frame)
            };
            if self.session.app().tate() && turned {
                // Vertical arcade board: turn the sideways frame into a portrait
                // picture, which the pipeline letterboxes on the landscape screen.
                compositor.upload_game(&self.tate_frame, h, w);
            } else {
                compositor.upload_game(&frame, w, h);
            }
            crate::latency::taken();
        }
        if trace_paint {
            crate::boot_time::mark("paint game upload done");
        }
        if !in_game_frame {
            self.cart_faces.sync(self.session.app_mut(), compositor);
            self.step_cart_face_fade(Instant::now());
        }
        if trace_paint {
            crate::boot_time::mark("paint cart faces sync done");
        }
        if !in_game_frame && self.session.app_mut().take_platform_shadows_dirty() {
            self.ensure_platform_shadows(compositor);
        }
        if probe {
            crate::boot_time::mark("render: cart_sync");
        }
        if trace_paint {
            crate::boot_time::mark("paint shadows sync done");
        }
        sync_clock(self.session.app_mut(), compositor, &mut self.clocks);
        if probe {
            crate::boot_time::mark("render: clock");
        }
        if trace_paint {
            crate::boot_time::mark("paint clock sync done");
        }
        sync_about(self.session.app_mut(), compositor, &mut self.about);
        if trace_paint {
            crate::boot_time::mark("paint about sync done");
        }
        sync_quick_clock(self.session.app_mut(), compositor, &mut self.quick_clock);
        if trace_paint {
            crate::boot_time::mark("paint quick clock sync done");
        }
        sync_core_picker(
            self.session.app_mut(),
            compositor,
            &self.faces,
            &mut self.core_asked,
            &mut self.core_board_tex,
            &mut self.core_lid_tex,
            &mut self.core_built,
            &mut self.core_picker_title_tex,
            &mut self.core_picker_title_lang,
        );
        if trace_paint {
            crate::boot_time::mark("paint core picker sync done");
        }
        if !in_game_frame {
            self.sync_network_chip(compositor);
        }
        if trace_paint {
            crate::boot_time::mark("paint network chip sync done");
        }
        sync_sync_picker_face(
            self.session.app_mut(),
            compositor,
            &mut self.sync_picker_tex,
            &mut self.sync_picker_tex_alt,
            &mut self.sync_picker_tex_lit,
            &mut self.sync_picker_slot,
            &mut self.sync_picker_shown,
        );
        if trace_paint {
            crate::boot_time::mark("paint sync picker done");
        }
        if trace_paint {
            crate::boot_time::mark("paint small sync done");
        }
        // The resting shelf never draws the link transport artwork. Uploading
        // its sprite textures on the first paint cost ~37 ms on the H700
        // before the first shelf frame could swap. Do it on the first frame
        // after that swap (or as soon as the game phase returns to the shelf).
        if !in_game_frame && !trace_paint && !self.link_art_done {
            if let Some(art) = self.link_art.as_mut().and_then(|b| b.take()) {
                let mut up = |f: &slot_ui::CartFace| Sprite {
                    tex: compositor.create_texture(f.w, f.h, &f.rgba),
                    w: f.w,
                    h: f.h,
                };
                let sprites = LinkSprites {
                    port: up(&art.port),
                    plug_host: up(&art.plug_host),
                    plug_join: up(&art.plug_join),
                    adapter: up(&art.adapter),
                    router: up(&art.router),
                    hotspot_host: up(&art.hotspot_host),
                    hotspot_join: up(&art.hotspot_join),
                    wifi_host: up(&art.wifi_host),
                    wifi_join: up(&art.wifi_join),
                    wifi_line_host: up(&art.wifi_line_host),
                    wifi_line_join: up(&art.wifi_line_join),
                    hotspot_arcs_cyan: [
                        up(&art.hotspot_arcs_cyan[0]),
                        up(&art.hotspot_arcs_cyan[1]),
                        up(&art.hotspot_arcs_cyan[2]),
                    ],
                    hotspot_arcs_amber: [
                        up(&art.hotspot_arcs_amber[0]),
                        up(&art.hotspot_arcs_amber[1]),
                        up(&art.hotspot_arcs_amber[2]),
                    ],
                    hotspot_arcs_amber_solid: [
                        up(&art.hotspot_arcs_amber_solid[0]),
                        up(&art.hotspot_arcs_amber_solid[1]),
                        up(&art.hotspot_arcs_amber_solid[2]),
                    ],
                    ring_cyan: up(&art.ring_cyan),
                    ring_amber: up(&art.ring_amber),
                    dot_cyan: up(&art.dot_cyan),
                    dot_amber: up(&art.dot_amber),
                    check: up(&art.check),
                    arcs_right: [
                        up(&art.arcs_right[0]),
                        up(&art.arcs_right[1]),
                        up(&art.arcs_right[2]),
                    ],
                    arcs_left: [
                        up(&art.arcs_left[0]),
                        up(&art.arcs_left[1]),
                        up(&art.arcs_left[2]),
                    ],
                    clicks: up(&art.clicks),
                    arrow_left: up(&art.arrow_left),
                    arrow_right: up(&art.arrow_right),
                };
                self.session.app_mut().set_link_sprites(sprites);
                self.link_art_done = true;
                self.link_art = None;
            }
        }
        if trace_paint {
            crate::boot_time::mark("paint link art done");
        }
        sync_switcher(
            self.session.app_mut(),
            compositor,
            Faces {
                pool: &mut self.polaroid_texes,
                title: &mut self.title_tex,
                undo: &mut self.undo_tex,
            },
            &mut self.switcher,
        );
        if trace_paint {
            crate::boot_time::mark("paint switcher sync done");
        }
        // Auto-cloud card, sync hints and overlay copy are only drawn while a
        // shelf sync overlay owns the screen. Building them unconditionally on
        // the first paint cost another ~51 ms before the first shelf UI even
        // though the resting shelf never reads them. Build lazily on the
        // first paint where a sync state is actually active (and on any later
        // language change while active).
        if !in_game_frame && self.session.app().shelf_sync_active() {
            sync_shelf_sync(self.session.app_mut(), compositor, &mut self.sync_texts);
        }
        if trace_paint {
            crate::boot_time::mark("paint shelf sync done");
        }
        self.sync_masks(compositor);
        if trace_paint {
            crate::boot_time::mark("paint masks sync done");
        }
        self.sync_game_intro(compositor);
        if trace_paint {
            crate::boot_time::mark("paint game intro sync done");
        }
        self.sync_arcade(compositor);
        self.sync_arcade_video(compositor);
        self.sync_arcade_play(compositor);
        self.sync_arcade_loading(compositor);
        if trace_paint {
            crate::boot_time::mark("paint arcade sync done");
        }
        self.sync_service(compositor);
        self.sync_transfer(compositor);
        self.sync_app_legend(compositor);
        if probe {
            crate::boot_time::mark("render: sync_misc");
        }
        if trace_paint {
            crate::boot_time::mark("paint overlays sync done");
        }
        if !self.power_faces_ready
            && (self.session.app().power_menu().is_some() || self.session.app().shutting_down())
        {
            let lang = self.session.app().language();
            PrebakedPowerFaces::build(lang).upload(self.session.app_mut(), compositor);
            self.power_faces_ready = true;
        }
        self.draws.clear();
        self.session.app().draw(&mut self.draws);
        if trace_paint {
            crate::boot_time::mark("paint app draw done");
        }
        if self.session.app().power_menu().is_some() || self.session.app().shutting_down() {
            compositor.draw_list(&self.draws);
            if trace_paint {
                crate::boot_time::mark("paint draw-list done");
            }
            return;
        }
        // 应用架的卡带 / 简介叠加层只画在原生书架之上，必须排在顶部通知、
        // Toast 与其它浮层之前，不能像旧版那样最后盖住整屏。
        self.draw_app_shelf(compositor);
        // The whole top notification stack (alarm, notice, toast, control bar)
        // owns the strip under the clock/battery bar, so the headings step
        // aside for it instead of painting over or peeking around it.
        let top_up = self.session.app().top_notification_up();
        let transfer_header = self.session.app().transfer_header();
        if let Some(header) = transfer_header {
            // A transient HUD toast owns the top strip while it is up.  The
            // card painted over it hid "connected" / "they already own this
            // cart"; yield the strip until the message fades.
            if !top_up {
                if self.transfer_header_shown.as_ref() != Some(&header) {
                    let face = slot_ui::navigation::transfer_header(
                        header.host,
                        header.game.as_deref(),
                        header.content.code() as usize,
                        header.language,
                    );
                    upload(compositor, &mut self.transfer_header_tex, face);
                    self.transfer_header_shown = Some(header);
                }
                if let Some(tex) = self.transfer_header_tex {
                    // The shelf clock/battery strip owns y=0..36.  Start the
                    // room card below it instead of painting over the strip.
                    let w = slot_ui::navigation::TRANSFER_HEADER_W;
                    let h = slot_ui::navigation::TRANSFER_HEADER_H;
                    let y = crate::app::TRANSFER_HEADER_Y
                        + self.session.app().transfer_header_offset();
                    self.draws.push(Draw::Tex {
                        x: (slot_ui::out_w() as f32 - w) / 2.0,
                        y: y.round(),
                        w,
                        h,
                        tex,
                        alpha: 1.0,
                    });
                }
            }
        } else if self.session.app().navigation_visible()
            && !self.session.app().folder_mode()
            && self.session.app().folder_animation().is_none()
        {
            // Main shelf: the centred game title and platform/playtime line.
            // Keep it above the cart (cart tops sit around y=139) instead of
            // painting over the label.
            // The sync sheet (a full-screen card) carries the game title in its
            // own subtitle, so the shelf's centred title must not paint over it.
            let sync_sheet_up = self.session.app().sync_sheet_up();
            if let Some(title) = self.session.app().shelf_game_title_text() {
                // The plate under the cartridge already shows platform and
                // playtime; the centred title carries only the game name.
                let compact = self.session.app().shelf_title_compact();
                let title_key = (title, compact);
                let now = Instant::now();
                let reveal = self.title_reveal;
                let incoming_alpha = reveal.alpha_at(now);
                let skeleton_alpha = reveal.skeleton_at(now);
                let prev_alpha = reveal.prev_alpha_at(now);
                let title_rise = reveal.title_rise_at(now);
                let glint = reveal.title_glint_at(now);
                let show_title = !reveal.is_waiting();
                let (y, h) = if compact {
                    (36.0, slot_ui::SHELF_TITLE_COMPACT_H as f32)
                } else {
                    (64.0, slot_ui::SHELF_TITLE_H as f32)
                };
                // 带子跟着画布收窄（640×480 是 584），再整体居中；
                // 以前固定画在 x=28，640 上整个标题偏到屏幕右侧。
                let w = slot_ui::shelf_title_w() as f32;
                let x = ((slot_ui::out_w() as f32 - w) / 2.0).round();
                // The notification stack owns the top of the screen; let
                // the game title (and its skeleton) return when the rows clear.
                if !top_up && !sync_sheet_up {
                    if skeleton_alpha > 0.001 {
                        let idx = usize::from(compact);
                        let frame = if reveal.is_waiting() {
                            // Start the 1.40 s loop when the user first sees the
                            // skeleton, not when the process happened to boot.
                            let started = *self.skeleton_started.get_or_insert(now);
                            skeleton_frame_at(now.saturating_duration_since(started))
                        } else {
                            // Ready stops the sweep: hold the quiet warm-sand
                            // frame while the accelerated exit fades it out.
                            slot_ui::SHELF_SKELETON_PAUSE_FRAME
                        };
                        if self.shelf_skeleton_tex[idx].is_none() {
                            let face = slot_ui::shelf_title_skeleton_frame(compact, frame);
                            let tex = compositor.create_texture(face.w, face.h, &face.rgba);
                            self.shelf_skeleton_tex[idx] = Some(tex);
                            self.shelf_skeleton_frame[idx] = Some(frame);
                        } else if self.shelf_skeleton_frame[idx] != Some(frame) {
                            if let Some(tex) = self.shelf_skeleton_tex[idx] {
                                let face = slot_ui::shelf_title_skeleton_frame(compact, frame);
                                compositor.update_texture(tex, face.w, face.h, &face.rgba);
                                self.shelf_skeleton_frame[idx] = Some(frame);
                            }
                        }
                        if let Some(tex) = self.shelf_skeleton_tex[idx] {
                            self.draws.push(Draw::Tex {
                                x,
                                y,
                                w,
                                h,
                                tex,
                                alpha: skeleton_alpha,
                            });
                        }
                    }
                    // Outgoing subset title during a Fallback -> Full upgrade.
                    if prev_alpha > 0.001 {
                        if let Some(tex) = self.shelf_title_prev_tex {
                            self.draws.push(Draw::Tex {
                                x,
                                y,
                                w,
                                h,
                                tex,
                                alpha: prev_alpha,
                            });
                        }
                    }
                    // Never bake/draw the narrow-subset title while Waiting; it
                    // is built lazily when the fade starts or the fallback runs.
                    if show_title && incoming_alpha > 0.001 {
                        if let Some((phase, strength)) = glint {
                            // Warm-white glyphs with a gold highlight sweeping
                            // across the title during the first 160 ms. The
                            // cached texture changes every frame, so forget the
                            // steady key and rebuild the normal face once it ends.
                            let face = if compact {
                                slot_ui::shelf_game_title_compact_glint(
                                    &title_key.0,
                                    phase,
                                    strength,
                                )
                            } else {
                                slot_ui::shelf_game_title_glint(&title_key.0, phase, strength)
                            };
                            upload(compositor, &mut self.shelf_title_tex, face);
                            self.shelf_title_shown = None;
                        } else if self.shelf_title_shown.as_ref() != Some(&title_key)
                            || self.shelf_title_tex.is_none()
                        {
                            let face = if compact {
                                slot_ui::shelf_game_title_compact(&title_key.0)
                            } else {
                                slot_ui::shelf_game_title_face(&title_key.0, "")
                            };
                            upload(compositor, &mut self.shelf_title_tex, face);
                            self.shelf_title_shown = Some(title_key);
                        }
                        if let Some(tex) = self.shelf_title_tex {
                            self.draws.push(Draw::Tex {
                                x,
                                y: y + title_rise,
                                w,
                                h,
                                tex,
                                alpha: incoming_alpha,
                            });
                        }
                    }
                }
            }
        } else if self.session.app().navigation_visible() {
            let anim = self.session.app().folder_animation();
            let kind = anim.as_ref().map(|anim| anim.kind);
            let progress = anim.as_ref().map(|anim| anim.progress).unwrap_or(1.0);
            let eased = slot_ui::ease(progress);
            let folder_mode = self.session.app().folder_mode();
            let header = if top_up {
                None
            } else {
                self.session.app().folder_header()
            };
            let title_text = self.session.app().rom_title().map(str::to_string);
            let title_alpha = if top_up {
                // The top notification stack owns the strip under the
                // clock/battery bar; the heading would peek around it.
                0.0
            } else {
                match kind {
                    // Entering folder mode: the folder header owns the top of
                    // the screen.  Do not cross-fade the game title through it.
                    Some(crate::app::FolderAnimKind::Enter) => 0.0,
                    Some(crate::app::FolderAnimKind::Leave) => 0.0,
                    Some(crate::app::FolderAnimKind::Group) => 0.0,
                    None if folder_mode => 0.0,
                    None => 1.0,
                }
            };
            if let Some(text) = title_text {
                if self.nav_title_shown != text || self.nav_title.is_none() {
                    let face = slot_ui::navigation::title(&text);
                    upload(compositor, &mut self.nav_title, face);
                    self.nav_title_shown = text;
                }
                if let Some(tex) = self.nav_title {
                    if title_alpha > 0.001 {
                        self.draws.push(Draw::Tex {
                            x: 28.0,
                            y: 14.0,
                            w: 664.0,
                            h: 76.0,
                            tex,
                            alpha: title_alpha,
                        });
                    }
                }
            }
            match kind {
                Some(crate::app::FolderAnimKind::Leave) => {
                    if let Some(previous) = anim.as_ref().and_then(|anim| anim.previous.as_ref()) {
                        if let Some(draw) = folder_draw(
                            compositor,
                            &mut self.folder_prev_tex,
                            &mut self.folder_prev_shown,
                            previous,
                            1.0 - eased,
                            0.0,
                            -eased * crate::app::HEADER_SLIDE_PX,
                        ) {
                            self.draws.push(draw);
                        }
                    }
                }
                Some(crate::app::FolderAnimKind::Group) => {
                    let direction = anim.as_ref().map(|anim| anim.direction).unwrap_or(1) as f32;
                    if let Some(previous) = anim.as_ref().and_then(|anim| anim.previous.as_ref()) {
                        if let Some(draw) = folder_draw(
                            compositor,
                            &mut self.folder_prev_tex,
                            &mut self.folder_prev_shown,
                            previous,
                            1.0 - eased,
                            -direction * 22.0 * eased,
                            0.0,
                        ) {
                            self.draws.push(draw);
                        }
                    }
                    if let Some(header) = header.as_ref() {
                        if let Some(draw) = folder_draw(
                            compositor,
                            &mut self.folder_tex,
                            &mut self.folder_shown,
                            header,
                            eased,
                            direction * 22.0 * (1.0 - eased),
                            0.0,
                        ) {
                            self.draws.push(draw);
                        }
                    }
                }
                Some(crate::app::FolderAnimKind::Enter) => {
                    if let Some(header) = header.as_ref() {
                        if let Some(draw) = folder_draw(
                            compositor,
                            &mut self.folder_tex,
                            &mut self.folder_shown,
                            header,
                            eased,
                            0.0,
                            -(1.0 - eased) * crate::app::HEADER_SLIDE_PX,
                        ) {
                            self.draws.push(draw);
                        }
                    }
                }
                None => {
                    if folder_mode {
                        if let Some(header) = header.as_ref() {
                            if let Some(draw) = folder_draw(
                                compositor,
                                &mut self.folder_tex,
                                &mut self.folder_shown,
                                header,
                                1.0,
                                0.0,
                                0.0,
                            ) {
                                self.draws.push(draw);
                            }
                        }
                    }
                }
            }
        }
        if self.session.app().navigation_visible() {
            if let Some(hold) = self.session.app().folder_hold_prompt() {
                let lang = self.session.app().language();
                if self.folder_hold_lang != Some(lang) || self.folder_hold_tex.is_none() {
                    let face = slot_ui::navigation::folder_hold_prompt(lang);
                    upload(compositor, &mut self.folder_hold_tex, face);
                    self.folder_hold_lang = Some(lang);
                }
                if let Some(tex) = self.folder_hold_tex {
                    let [ox, oy] = slot_ui::navigation::FOLDER_HOLD_ORIGIN;
                    self.draws.push(Draw::Tex {
                        x: ox,
                        y: oy,
                        w: slot_ui::navigation::FOLDER_HOLD_W as f32,
                        h: slot_ui::navigation::FOLDER_HOLD_H as f32,
                        tex,
                        alpha: hold.alpha,
                    });
                    let [bx, by, bw, bh] = slot_ui::navigation::folder_hold_bar();
                    let mut colour = slot_ui::navigation::folder_hold_fill();
                    colour[3] *= hold.alpha;
                    self.draws.push(Draw::Rect {
                        x: ox + bx,
                        y: oy + by,
                        w: bw * hold.progress,
                        h: bh,
                        colour,
                    });
                }
            }
        }
        if let Some(content) = self.session.app().utility_text() {
            let room_panel = self.session.app().room_panel_view();
            let link_status = self.session.app().link_status_view();
            let notice = self.session.app().utility_is_notice();
            let custom = self.session.app().achievement_panel();
            let menu_mode = self
                .session
                .app()
                .transfer_menu_open()
                .then(|| self.session.app().transfer_network_label(lang).to_string());
            let band_state = self
                .session
                .app()
                .link_band_menu_open()
                .then(|| self.session.app().link_band_state());
            let content_menu = self
                .session
                .app()
                .transfer_content_menu()
                .map(|index| (index, self.session.app().transfer_content().code() as usize));
            let key = (
                content.0.clone(),
                content.1.clone(),
                content.2,
                notice,
                self.session.app().utility_is_game_menu(),
                menu_mode,
                band_state,
                content_menu,
                room_panel.clone(),
                link_status.clone(),
            );
            if self.utility_shown.as_ref() != Some(&key) {
                let face = if let Some(status) = &link_status {
                    slot_ui::link_status::link_status(status)
                } else if let Some(room) = &room_panel {
                    slot_ui::room_panel::room_panel(room)
                } else if self.session.app().link_band_menu_open() {
                    let (cursor, active, supported) = self.session.app().link_band_state();
                    slot_ui::navigation::band_menu(cursor, active, supported, lang)
                } else if let Some(index) = self.session.app().transfer_content_menu() {
                    slot_ui::navigation::transfer_content_menu(
                        index,
                        self.session.app().transfer_content().code() as usize,
                        lang,
                    )
                } else if self.session.app().transfer_menu_open() {
                    slot_ui::navigation::transfer_menu(
                        self.session.app().transfer_network_label(lang),
                        content.2,
                        lang,
                    )
                } else if let Some(panel) = custom.as_ref() {
                    slot_ui::navigation::panel_badged(
                        &panel.0,
                        &panel.1,
                        &panel.2,
                        &panel.3,
                        panel.4,
                        lang,
                    )
                } else if notice {
                    slot_ui::navigation::notice(&content.0, &content.1, lang)
                } else if self.session.app().utility_is_game_menu() {
                    slot_ui::navigation::game_menu_panel_with_limit_and_adjust(
                        &content.0,
                        &content.1,
                        content.2,
                        self.session.app().utility_rows_per_page(),
                        self.session.app().utility_adjust_row(),
                        lang,
                    )
                } else {
                    slot_ui::navigation::panel_with_limit_and_adjust(
                        &content.0,
                        &content.1,
                        content.2,
                        self.session.app().utility_rows_per_page(),
                        self.session.app().utility_adjust_row(),
                        lang,
                    )
                };
                self.upload_utility_overlay(compositor, &face);
                let texture_ready = self
                    .utility_tex
                    .and_then(|id| compositor.texture_name(id))
                    .is_some_and(|name| name != 0);
                if crate::menu_diag::enabled() && self.session.app().utility_is_game_menu() {
                    crate::menu_diag::log(
                        "render-menu",
                        format!(
                            "composed game menu title={:?} cursor={} page_rows={} texture_ready={} phase={:?}",
                            content.0,
                            content.2,
                            self.session.app().utility_rows_per_page(),
                            texture_ready,
                            self.session.app().phase(),
                        ),
                    );
                }
                self.utility_shown = Some(key);
            }
            if self.session.app().transfer_menu_open() {
                self.draw_transfer_anim(content.2);
            }
            if let Some(tex) = self.utility_tex {
                self.draws.push(Draw::Tex {
                    x: 0.0,
                    y: 0.0,
                    w: slot_ui::out_w() as f32,
                    h: slot_ui::out_h() as f32,
                    tex,
                    alpha: 1.0,
                });
                if self.session.app().utility_is_game_menu() && !self.game_menu_presented {
                    self.game_menu_presented = true;
                    self.pending_menu_present = crate::menu_diag::enabled().then(|| format!(
                        "overlay=game-menu queue=utility alpha=1 cursor={} page_rows={} texture_ready={} phase={:?}",
                        content.2,
                        self.session.app().utility_rows_per_page(),
                        self.utility_tex
                            .and_then(|id| compositor.texture_name(id))
                            .is_some_and(|name| name != 0),
                        self.session.app().phase(),
                    ));
                }
            }
            if self.session.app().utility_is_game_menu() {
                let corner = self.session.app().status_bar();
                corner.draw_corner(&mut self.draws);
            }
        } else {
            self.hide_utility_overlay(compositor, "utility-hidden");
        }
        self.draw_guide(compositor);
        if trace_paint {
            crate::boot_time::mark("paint guide done");
        }
        // The long-MENU status lives in the top notification stack, directly
        // over the game; the chip never opens a menu underneath. Only the
        // slim fill is per-frame, while its plate and track are cached.
        if let Some(status) = self.session.app().exit_status_view() {
            if let Some(top) = self.session.app().exit_status_top() {
                if self.exit_status_lang != Some(lang) || self.exit_status_tex.is_none() {
                    upload(
                        compositor,
                        &mut self.exit_status_tex,
                        slot_ui::exit_status_face(lang),
                    );
                    self.exit_status_lang = Some(lang);
                }
                if let Some(tex) = self.exit_status_tex {
                    let (x, _, w, h) = slot_ui::exit_status_rect();
                    self.draws.push(Draw::Tex {
                        x,
                        y: top,
                        w,
                        h,
                        tex,
                        alpha: status.alpha,
                    });
                    let [bx, by, bw, bh] = slot_ui::EXIT_STATUS_BAR;
                    let filled = bw * status.progress.clamp(0.0, 1.0);
                    if filled > 0.0 {
                        let mut colour = slot_ui::exit_status_fill();
                        colour[3] *= status.alpha;
                        self.draws.push(Draw::Rect {
                            x: x + bx,
                            y: top + by,
                            w: filled,
                            h: bh,
                            colour,
                        });
                    }
                }
            }
        }
        self.draw_shader_panel(compositor);
        self.draw_notice(compositor);
        self.draw_sync_small();
        self.draw_toast();
        self.draw_app_notice(compositor);
        self.session.app().draw_top_hud(&mut self.draws);
        self.draw_network_overlays(compositor);
        // The conflict pages are opaque; draw them last so the shelf and every
        // other overlay can never show through them.
        self.draw_conflict_page(compositor);
        self.draw_mod_choice(compositor);
        self.draw_upgrade(compositor);
        self.draw_ons_install(compositor);
        if probe {
            crate::boot_time::mark("render: overlays");
        }
        if trace_paint {
            crate::boot_time::mark("paint overlays built");
        }
        compositor.draw_list(&self.draws);
        if probe {
            crate::boot_time::mark("render: draw_list");
        }
        if trace_paint {
            crate::boot_time::mark("paint draw-list done");
        }
    }

    fn draw_ons_install(&mut self, compositor: &mut Compositor) {
        let Some(view) = self.session.app().ons_install_view() else {
            self.ons_install_shown = None;
            return;
        };
        if self.ons_install_shown.as_ref() != Some(&view) {
            let face = slot_ui::ons_install::face(&view, self.session.app().language());
            match self.ons_install_tex {
                Some(id) => compositor.update_texture(id, face.w, face.h, &face.rgba),
                None => {
                    self.ons_install_tex =
                        Some(compositor.create_texture(face.w, face.h, &face.rgba));
                }
            }
            self.ons_install_shown = Some(view);
        }
        if let Some(tex) = self.ons_install_tex {
            self.draws.push(Draw::Tex {
                x: 0.0,
                y: 0.0,
                w: slot_ui::out_w() as f32,
                h: slot_ui::out_h() as f32,
                tex,
                alpha: 1.0,
            });
        }
    }

    /// 应用架停留期间，按 carousel 当前绑定与是否空货架生成专用键帽图例：
    /// 左侧 `换架` + `←→ 选择`，右侧 `A 启动`（空货架时隐藏）。键位或语言
    /// 变化时释放旧贴图并重传，图例贴图数量固定（<=3 张）。
    fn sync_app_legend(&mut self, compositor: &mut Compositor) {
        let Some(key) = self.session.app().app_shelf_legend_key() else {
            return;
        };
        if self.app_legend_shown.as_ref() == Some(&key) {
            return;
        }
        let upload_one = |compositor: &mut Compositor, face: slot_ui::UndoFace| {
            let tex = compositor.create_texture(face.w, face.h, &face.rgba);
            (tex, face.w)
        };
        let lang = key.language;
        let mut left: Vec<(TexId, u32)> = Vec::new();
        let mut right: Vec<(TexId, u32)> = Vec::new();
        if let Some(keys) = key.switch_key.as_deref() {
            let face = slot_ui::hint_face(keys, slot_ui::app_cart::switch_rack_label(lang));
            left.push(upload_one(&mut *compositor, face));
        }
        let select = slot_ui::arrows_hint_face(slot_i18n::t(lang, "device.app.common.select"));
        left.push(upload_one(&mut *compositor, select));
        if !key.empty {
            let start = slot_ui::hint_face("A", slot_i18n::t(lang, "device.app.shelf.start"));
            right.push(upload_one(&mut *compositor, start));
        }
        for tex in self.app_legend_texs.drain(..) {
            compositor.delete_texture(tex);
        }
        self.app_legend_texs = left
            .iter()
            .chain(right.iter())
            .map(|(tex, _)| *tex)
            .collect();
        self.session.app_mut().set_app_legend_faces(left, right);
        self.app_legend_shown = Some(key);
    }

    /// 应用架的动态通知（启动失败 / 回架结果）：沿用原生 Warning 通知条的
    /// 底板、色条与徽章，位置取自顶部通知栈，和 Toast 共享让位逻辑。
    fn draw_app_notice(&mut self, compositor: &mut Compositor) {
        let Some((text, alpha)) = self
            .session
            .app()
            .app_notice_view()
            .map(|(text, alpha)| (text.to_string(), alpha))
        else {
            return;
        };
        let Some(top) = self.session.app().app_notice_top() else {
            return;
        };
        if self.app_notice_shown.as_deref() != Some(text.as_str()) {
            let face = slot_ui::notice_face(&text, slot_ui::ToastTone::Warning);
            if face.w == 0 || face.h == 0 {
                return;
            }
            match self.app_notice_tex {
                Some(id) => compositor.update_texture(id, face.w, face.h, &face.rgba),
                None => {
                    self.app_notice_tex =
                        Some(compositor.create_texture(face.w, face.h, &face.rgba));
                }
            }
            self.app_notice_shown = Some(text);
        }
        if let Some(tex) = self.app_notice_tex {
            let (w, h) = slot_ui::toast_box(slot_ui::Toast::StateSaved);
            self.draws.push(Draw::Tex {
                x: (slot_ui::out_w() as f32 - w as f32) / 2.0,
                y: top,
                w: w as f32,
                h: h as f32,
                tex,
                alpha,
            });
        }
    }

    /// 掌机书架停在「应用」架时，用一张缓存**透明底**贴图叠在原生书架
    /// （柜机背景、实体卡槽、状态栏、键帽图例）之上；它只包含标题带、应用
    /// 卡带列与简介铭牌。视图（应用清单、光标、顶部让位、语言）不变时直接
    /// 复用贴图，顶部通知 / Toast 另外画在它上面。
    fn draw_app_shelf(&mut self, compositor: &mut Compositor) {
        let Some(view) = self.session.app().app_shelf_view() else {
            self.apps_shown = None;
            return;
        };
        if self.apps_shown.as_ref() != Some(&view) {
            let face = slot_ui::app_cart::shelf_face(&view);
            match self.apps_tex {
                Some(id) => compositor.update_texture(id, face.w, face.h, &face.rgba),
                None => {
                    self.apps_tex = Some(compositor.create_texture(face.w, face.h, &face.rgba));
                }
            }
            self.apps_shown = Some(view);
        }
        if let Some(tex) = self.apps_tex {
            self.draws.push(Draw::Tex {
                x: 0.0,
                y: 0.0,
                w: slot_ui::out_w() as f32,
                h: slot_ui::out_h() as f32,
                tex,
                alpha: 1.0,
            });
        }
    }

    /// Render (or re-use) the three-page conflict texture and blit it
    /// full-screen.  The cache key is the whole [`slot_ui::conflict::ConflictView`]
    /// so paging, direction changes, locks, versions and errors all refresh the
    /// texture; the same [`TexId`] is updated in place, which avoids a flash.
    /// The non-blocking link / transfer notice: one card under the status bar
    /// that fades out on its own.  It never takes input and never covers the
    /// game, so a dropped peer no longer freezes play.
    fn badge_hash(badge: Option<&[u8]>) -> Option<u64> {
    badge.map(|bytes| {
        bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
        })
    })
}

    /// 游戏内「着色器 / 帧混合」半透明黑框：叠在最新游戏帧上，状态不变时复用贴图。
    fn draw_shader_panel(&mut self, compositor: &mut Compositor) {
        let lang = self.session.app().language();
        let Some((selected, shader, blending)) = self.session.app().shader_panel_view(lang)
        else {
            self.shader_panel_shown = None;
            return;
        };
        let key = (selected, shader, blending, lang);
        if self.shader_panel_shown != Some(key) {
            let face = slot_ui::shader_panel_face(selected, shader, blending, lang);
            upload(compositor, &mut self.shader_panel_tex, face);
            self.shader_panel_shown = Some(key);
        }
        if let Some(tex) = self.shader_panel_tex {
            self.draws.push(Draw::Tex {
                x: 0.0,
                y: 0.0,
                w: slot_ui::out_w() as f32,
                h: slot_ui::out_h() as f32,
                tex,
                alpha: 1.0,
            });
        }
    }

    fn draw_notice(&mut self, compositor: &mut Compositor) {
        let Some((title, detail, shown)) = self.session.app().notice_view() else {
            self.notice_shown = None;
            return;
        };
        let Some(top) = self.session.app().notice_top() else {
            self.notice_shown = None;
            return;
        };
        let badge = self.session.app().notice_badge();
        let lang = self.session.app().language();
        let key = (
            title.to_string(),
            detail.to_string(),
            Self::badge_hash(badge),
            lang,
        );
        if self.notice_shown.as_ref() != Some(&key) {
            let face = slot_ui::notice::notice_face(&key.0, &key.1, badge, lang);
            upload(compositor, &mut self.notice_tex, face);
            self.notice_shown = Some(key);
        }
        // `shown` comes from the app clock; the frontend clock starts at a
        // different point, so using it here made five-second notices expire
        // after about one second.
        let alpha = slot_ui::notice::notice_alpha(shown, self.session.app().now());
        if alpha <= 0.0 {
            return;
        }
        if let Some(tex) = self.notice_tex {
            let (x, _, w, h) = slot_ui::notice::notice_rect();
            self.draws.push(Draw::Tex {
                x: x.round(),
                y: top.round(),
                w,
                h,
                tex,
                alpha,
            });
        }
    }

    /// The transient HUD toast: one row of the top notification stack.  The
    /// HUD owns its timer and the uploaded face; this layer blits it after the
    /// headings so a shelf title, folder header or menu cannot paint over it.
    fn draw_toast(&mut self) {
        if self.session.app().sync_small_active() {
            return;
        }
        let Some(top) = self.session.app().toast_top() else {
            return;
        };
        let Some((toast, alpha)) = self.session.app().hud_toast_view() else {
            self.toast_logged = None;
            return;
        };
        if self.toast_logged != Some(toast) {
            self.toast_logged = Some(toast);
            if self.session.app().debug_logging() {
                eprintln!("slot: toast: {toast:?} at {:.1} ms", crate::boot_time::ms());
            }
        }
        let Some(tex) = self.session.app().hud_toast_face(toast) else {
            return;
        };
        let (x, _, w, h) = slot_ui::toast_rect(toast);
        self.draws.push(Draw::Tex {
            x,
            y: top,
            w,
            h,
            tex,
            alpha,
        });
    }

    /// The sync result / manual-mod status: the small 378x40 row of the top
    /// stack.  It replaces the old bottom result banner and the old dimmed
    /// mods-running screen.
    fn draw_sync_small(&mut self) {
        let app = self.session.app();
        if !app.sync_small_active() {
            return;
        }
        let Some(top) = app.toast_top() else {
            return;
        };
        let face = if app.sync_result_active() {
            app.sync_result_face()
        } else {
            app.sync_status_face()
        };
        let Some(face) = face else {
            return;
        };
        let x = (slot_ui::out_w() as f32 - face.w as f32) / 2.0;
        self.draws.push(Draw::Tex {
            x,
            y: top,
            w: face.w as f32,
            h: face.h as f32,
            tex: face.tex,
            alpha: 1.0,
        });
    }

    fn draw_conflict_page(&mut self, compositor: &mut Compositor) {
        // One language for every panel this call re-rasterises, so a switch
        // mid-frame cannot mix the two.
        let lang = self.session.app().language();
        let Some(ui) = self.session.app().conflict_ui() else {
            self.conflict_shown = None;
            return;
        };
        let view = conflict_view(&ui);
        if self.conflict_shown.as_ref() != Some(&view) {
            let face = slot_ui::conflict::conflict_face(&view, lang);
            match self.conflict_tex {
                Some(id) => compositor.update_texture(id, face.w, face.h, &face.rgba),
                None => {
                    self.conflict_tex =
                        Some(compositor.create_texture(face.w, face.h, &face.rgba));
                }
            }
            self.conflict_shown = Some(view);
        }
        if let Some(tex) = self.conflict_tex {
            self.draws.push(Draw::Tex {
                x: 0.0,
                y: 0.0,
                w: slot_ui::out_w() as f32,
                h: slot_ui::out_h() as f32,
                tex,
                alpha: 1.0,
            });
        }
    }

    /// Render (or re-use) the generic manual-mod choice modal.  It is drawn
    /// after the conflict page and network overlays so it is always on top.
    fn draw_mod_choice(&mut self, compositor: &mut Compositor) {        let Some(ui) = self.session.app().mod_choice_ui() else {
            self.mod_choice_shown = None;
            return;
        };
        let view = slot_ui::mod_choice::ModChoiceView {
            kind: mod_choice_kind(ui.kind),
            title: ui.title,
            body: ui.body,
            options: ui.options,
            selected: ui.selected,
        };
        if self.mod_choice_shown.as_ref() != Some(&(view.clone(), self.session.app().language())) {
            let face = slot_ui::mod_choice::mod_choice_face(
                &view,
                self.session.app().language(),
            );
            match self.mod_choice_tex {
                Some(id) => compositor.update_texture(id, face.w, face.h, &face.rgba),
                None => {
                    self.mod_choice_tex =
                        Some(compositor.create_texture(face.w, face.h, &face.rgba));
                }
            }
            self.mod_choice_shown = Some((view, self.session.app().language()));
        }
        if let Some(tex) = self.mod_choice_tex {
            self.draws.push(Draw::Tex {
                x: 0.0,
                y: 0.0,
                w: slot_ui::out_w() as f32,
                h: slot_ui::out_h() as f32,
                tex,
                alpha: 1.0,
            });
        }
    }

    /// The system upgrade modal is drawn above every other overlay.
    fn draw_upgrade(&mut self, compositor: &mut Compositor) {
        let Some(ui) = self.session.app().upgrade_ui() else {
            self.upgrade_shown = None;
            return;
        };
        let view = slot_ui::mod_choice::ModChoiceView {
            kind: mod_choice_kind(ui.kind),
            title: ui.title,
            body: ui.body,
            options: ui.options,
            selected: ui.selected,
        };
        if self.upgrade_shown.as_ref() != Some(&(view.clone(), self.session.app().language())) {
            let face = slot_ui::mod_choice::mod_choice_face(
                &view,
                self.session.app().language(),
            );
            match self.upgrade_tex {
                Some(id) => compositor.update_texture(id, face.w, face.h, &face.rgba),
                None => {
                    self.upgrade_tex =
                        Some(compositor.create_texture(face.w, face.h, &face.rgba));
                }
            }
            self.upgrade_shown = Some((view, self.session.app().language()));
        }
        if let Some(tex) = self.upgrade_tex {
            self.draws.push(Draw::Tex {
                x: 0.0,
                y: 0.0,
                w: slot_ui::out_w() as f32,
                h: slot_ui::out_h() as f32,
                tex,
                alpha: 1.0,
            });
        }
    }

    /// WiFi screen, Web address dialog and the on-screen keyboard are overlay
    /// faces drawn on top of whatever the app has already composed.
    fn draw_network_overlays(&mut self, compositor: &mut Compositor) {
        // One language for every panel this call re-rasterises, so a switch
        // mid-frame cannot mix the two.
        let lang = self.session.app().language();
        let wifi = self.session.app().wifi_ui.as_ref().map(|ui| {
            let mut key = format!(
                "{}|{:?}|{:?}|{}|{}|{}|{:?}|{}|{}|{:?}|{}",
                ui.status,
                ui.connected,
                ui.error,
                ui.selected,
                ui.offset,
                ui.manual,
                ui.connecting,
                ui.radio_on,
                ui.radio_known,
                ui.radio_pending,
                ui.auto_off_minutes
            );
            if let Some(prompt) = &ui.prompt {
                key.push_str(&format!("|prompt:{}:{}:{}", prompt.ssid, prompt.selected, prompt.question));
            }
            for row in &ui.rows {
                key.push_str(&format!(
                    "|{}:{}:{}:{}",
                    row.ssid, row.signal, row.secured, row.saved
                ));
            }
            let view = slot_ui::network::WifiPanelView {
                connected: ui.connected.as_deref(),
                status: &ui.status,
                error: ui.error.as_deref(),
                rows: &ui.rows,
                offset: ui.offset,
                selected: ui.selected,
                manual_row: ui.radio_on && ui.selected == ui.rows.len() + 2,
                connecting: ui.connecting.as_deref(),
                radio_on: ui.radio_on,
                radio_known: ui.radio_known,
                auto_off_label: crate::linkcfg::auto_off_label(ui.auto_off_minutes),
                prompt: ui
                    .prompt
                    .as_ref()
                    .map(|prompt| slot_ui::network::WifiPromptView {
                        question: &prompt.question,
                        choices: &prompt.choices,
                        selected: prompt.selected,
                    }),
            };
            (key, slot_ui::network::wifi_panel(&view, lang))
        });
        if let Some((key, face)) = wifi {
            if self.wifi_shown.as_ref() != Some(&key) {
                upload(compositor, &mut self.wifi_tex, face);
                self.wifi_shown = Some(key);
            }
            if let Some(tex) = self.wifi_tex {
                self.draws.push(Draw::Tex {
                    x: 0.0,
                    y: 0.0,
                    w: slot_ui::out_w() as f32,
                    h: slot_ui::out_h() as f32,
                    tex,
                    alpha: 1.0,
                });
            }
        }

        let bt = self.session.app().bt_ui.as_ref().map(|ui| {
            let mut key = format!(
                "{}|{}|{}|{}|{}|{}|{:?}|{:?}|{}|{}",
                ui.supported,
                ui.known,
                ui.on,
                ui.status,
                ui.selected,
                ui.offset,
                ui.error,
                ui.busy,
                ui.scanning,
                ui.rows.len()
            );
            for row in &ui.rows {
                key.push_str(&format!(
                    "|{}:{}:{:?}:{}:{}",
                    row.addr, row.name, row.kind, row.paired, row.connected
                ));
            }
            let disconnect_prompt = ui.disconnect_prompt.as_ref().map(|prompt| {
                let question = slot_i18n::t_args(
                    lang,
                    "device.quick.bluetooth.disconnect_confirm_title",
                    &[("name", prompt.name.as_str())],
                );
                let choices = vec![
                    slot_i18n::t(
                        lang,
                        "device.quick.bluetooth.disconnect_confirm_yes",
                    )
                    .to_string(),
                    slot_i18n::t(
                        lang,
                        "device.quick.bluetooth.disconnect_confirm_cancel",
                    )
                    .to_string(),
                ];
                (question, choices, prompt.selected)
            });
            let forget_prompt = ui.forget_prompt.as_ref().map(|prompt| {
                let question = slot_i18n::t_args(
                    lang,
                    "device.quick.bluetooth.forget_confirm_title",
                    &[("name", prompt.name.as_str())],
                );
                let yes = if prompt.clears_controller {
                    slot_i18n::t(lang, "device.quick.bluetooth.forget_confirm_clear_yes")
                } else {
                    slot_i18n::t(lang, "device.quick.bluetooth.forget_confirm_yes")
                };
                let choices = vec![
                    yes.to_string(),
                    slot_i18n::t(
                        lang,
                        "device.quick.bluetooth.disconnect_confirm_cancel",
                    )
                    .to_string(),
                ];
                (question, choices, prompt.selected)
            });
            if let Some((question, choices, selected)) = &disconnect_prompt {
                key.push_str(&format!("|disconnect:{selected}:{question}:{choices:?}"));
            }
            if let Some((question, choices, selected)) = &forget_prompt {
                key.push_str(&format!("|forget:{selected}:{question}:{choices:?}"));
            }
            let entries: Vec<slot_ui::bluetooth::BtEntry> = ui
                .rows
                .iter()
                .map(|row| {
                    let unsupported = row.kind == BtKind::Other;
                    let detail = if unsupported {
                        slot_i18n::t(lang, "device.quick.bluetooth.unsupported_device").to_string()
                    } else if row.connected {
                        slot_i18n::t(lang, "device.quick.bluetooth.connected").to_string()
                    } else if row.paired {
                        slot_i18n::t(lang, "device.quick.bluetooth.paired").to_string()
                    } else {
                        slot_i18n::t(lang, "device.quick.bluetooth.available").to_string()
                    };
                    slot_ui::bluetooth::BtEntry {
                        name: row.name.clone(),
                        detail,
                        connected: row.connected,
                        unsupported,
                    }
                })
                .collect();
            let view = slot_ui::bluetooth::BtPanelView {
                supported: ui.supported,
                known: ui.known,
                on: ui.on,
                status: &ui.status,
                error: ui.error.as_deref(),
                rows: &entries,
                offset: ui.offset,
                selected: ui.selected,
                busy: ui.busy.as_deref(),
                scanning: ui.scanning,
                prompt: forget_prompt
                    .as_ref()
                    .or(disconnect_prompt.as_ref())
                    .map(|(question, choices, selected)| slot_ui::bluetooth::BtPromptView {
                        question: question.as_str(),
                        choices: choices.as_slice(),
                        selected: *selected,
                    }),
            };
            (key, slot_ui::bluetooth::bt_panel(&view, lang))
        });
        if let Some((key, face)) = bt {
            if self.bt_shown.as_ref() != Some(&key) {
                upload(compositor, &mut self.bt_tex, face);
                self.bt_shown = Some(key);
            }
            if let Some(tex) = self.bt_tex {
                self.draws.push(Draw::Tex {
                    x: 0.0,
                    y: 0.0,
                    w: slot_ui::out_w() as f32,
                    h: slot_ui::out_h() as f32,
                    tex,
                    alpha: 1.0,
                });
            }
        }

        // 手柄 is the same kind of page as Bluetooth: a full-screen overlay over
        // the quick menu.  The app owns the registry and the selection; this
        // block only re-rasterises when the snapshot or the language changes.
        let controllers = self
            .session
            .app()
            .controller_panel_model()
            .map(|model| {
                let key = format!("{lang:?}|{model:?}");
                (
                    key,
                    slot_ui::controllers_page::controller_panel(&model, lang),
                )
            });
        if let Some((key, face)) = controllers {
            if self.controllers_shown.as_ref() != Some(&key) {
                upload(compositor, &mut self.controllers_tex, face);
                self.controllers_shown = Some(key);
            }
            if let Some(tex) = self.controllers_tex {
                self.draws.push(Draw::Tex {
                    x: 0.0,
                    y: 0.0,
                    w: slot_ui::out_w() as f32,
                    h: slot_ui::out_h() as f32,
                    tex,
                    alpha: 1.0,
                });
            }
        }

        let sync = self.session.app().sync_ui.as_ref().map(|ui| {
            let mut key = format!(
                "{}|{}|{}|{:?}|{:?}|{}|{:?}|{:?}|{}|{:?}",
                ui.active,
                ui.selected,
                ui.status,
                ui.tested,
                ui.testing_id,
                ui.switching,
                ui.error,
                ui.profiles.len(),
                ui.needs_setup,
                lang
            );
            let mut rows = Vec::with_capacity(ui.profiles.len());
            let mut details = Vec::with_capacity(ui.profiles.len());
            for profile in &ui.profiles {
                // The device picker shows the backend type before the endpoint:
                // a card can hold both WebDAV and linksave-server profiles.
                let kind = if profile.kind.trim() == "http" {
                    slot_i18n::t(lang, "device.quick.sync.kind_http")
                } else {
                    slot_i18n::t(lang, "device.quick.sync.kind_webdav")
                };
                let endpoint = if profile.remote_root.is_empty() {
                    profile.url.clone()
                } else {
                    format!("{} · {}", profile.url, profile.remote_root)
                };
                let detail = format!("{kind} · {endpoint}");
                key.push_str(&format!(
                    "|{}:{}:{}",
                    profile.id, profile.password_set, detail
                ));
                details.push(detail);
                rows.push(slot_ui::sync_menu::SyncMenuRow {
                    name: &profile.name,
                    detail: "",
                    active: profile.id == ui.active,
                    password_set: profile.password_set,
                });
            }
            for (row, detail) in rows.iter_mut().zip(details.iter()) {
                row.detail = detail;
            }
            let view = slot_ui::sync_menu::SyncMenuView {
                rows: &rows,
                selected: ui.selected,
                test_ready: self.session.app().sync_test_ready(),
                testing: ui.job.is_some(),
                active: ui
                    .profiles
                    .get(ui.selected)
                    .is_some_and(|profile| profile.id == ui.active),
                can_switch: self.session.app().sync_can_switch(),
                status: Some(&ui.status),
                error: ui.error.as_deref(),
                needs_setup: ui.needs_setup,
            };
            (key, slot_ui::sync_menu::sync_menu_face(&view, lang))
        });
        if let Some((key, face)) = sync {
            if self.sync_shown.as_ref() != Some(&key) {
                upload(compositor, &mut self.sync_tex, face);
                self.sync_shown = Some(key);
            }
            if let Some(tex) = self.sync_tex {
                self.draws.push(Draw::Tex {
                    x: 0.0,
                    y: 0.0,
                    w: slot_ui::out_w() as f32,
                    h: slot_ui::out_h() as f32,
                    tex,
                    alpha: 1.0,
                });
            }
        }

        let mods = self.session.app().mods_ui.as_ref().map(|ui| {
            let mut key = format!("{}|{}|{:?}|{:?}", ui.selected, ui.offset, ui.error, lang);
            let mut rows = Vec::with_capacity(ui.rows.len());
            for (index, entry) in ui.rows.iter().enumerate() {
                key.push_str(&format!(
                    "|{}:{}:{}:{}:{}:{}:{:?}",
                    entry.id,
                    entry.name,
                    entry.version,
                    entry.action_count,
                    entry.enabled,
                    entry.order,
                    entry.error
                ));
                rows.push(slot_ui::mods_menu::ModsMenuRow {
                    name: &entry.name,
                    version: &entry.version,
                    action_count: entry.action_count,
                    enabled: entry.enabled,
                    error: entry.error.as_deref(),
                    rank: index + 1,
                });
            }
            let view = slot_ui::mods_menu::ModsMenuView {
                rows: &rows,
                selected: ui.selected,
                offset: ui.offset,
                error: ui.error.as_deref(),
            };
            (key, slot_ui::mods_menu::mods_menu(&view, self.session.app().language()))
        });
        if let Some((key, face)) = mods {
            if self.mods_shown.as_ref() != Some(&key) {
                upload(compositor, &mut self.mods_tex, face);
                self.mods_shown = Some(key);
            }
            if let Some(tex) = self.mods_tex {
                self.draws.push(Draw::Tex {
                    x: 0.0,
                    y: 0.0,
                    w: slot_ui::out_w() as f32,
                    h: slot_ui::out_h() as f32,
                    tex,
                    alpha: 1.0,
                });
            }
        }

        let web = self.session.app().web_popup.as_ref().map(|popup| match popup {
            crate::app::WebPopup::Starting => (0u8, String::new(), 0usize),
            crate::app::WebPopup::Started { url } => (1, url.clone(), 0),
            crate::app::WebPopup::ConfirmExit { selected, .. } => {
                (2, String::new(), selected.index())
            }
            crate::app::WebPopup::Failed { message } => (3, message.clone(), 0),
        });
        if let Some((kind, text, selected)) = web {
            let key = (kind, text.clone(), selected);
            if self.web_shown.as_ref() != Some(&key) {
                let face = match kind {
                    0 => slot_ui::network::web_dialog(None, None, lang),
                    1 => slot_ui::network::web_dialog(Some(text.as_str()), None, lang),
                    2 => slot_ui::network::web_exit_confirm(selected, lang),
                    _ => slot_ui::network::web_dialog(None, Some(text.as_str()), lang),
                };
                upload(compositor, &mut self.web_tex, face);
                self.web_shown = Some(key);
            }
            if let Some(tex) = self.web_tex {
                self.draws.push(Draw::Tex {
                    x: 0.0,
                    y: 0.0,
                    w: slot_ui::out_w() as f32,
                    h: slot_ui::out_h() as f32,
                    tex,
                    alpha: 1.0,
                });
            }
        }

        let keyboard = self.session.app().keyboard.as_ref().map(|kb| {
            let lang = self.session.app().language();
            let panel_key = (
                kb.cursor.layout,
                kb.title.clone(),
                kb.bar_id,
                lang,
            );
            let selection_key = (kb.cursor.layout, kb.cursor.row, kb.cursor.col, lang);
            let shown_text = if matches!(kb.purpose, crate::app::KeyboardPurpose::GameSearch) {
                format!("{}{}", kb.text, kb.composition)
            } else {
                kb.text.clone()
            };
            let input_key = (shown_text.clone(), kb.masked, kb.error.clone());
            let candidate_key = if matches!(kb.purpose, crate::app::KeyboardPurpose::GameSearch)
                && !kb.composition.is_empty()
            {
                Some((
                    kb.composition.clone(),
                    kb.candidates.clone(),
                    kb.candidate_selected,
                    kb.candidate_page,
                    kb.candidate_pages,
                    lang,
                ))
            } else {
                None
            };
            (
                panel_key,
                selection_key,
                kb.cursor,
                input_key,
                shown_text,
                kb.masked,
                kb.error.clone(),
                candidate_key,
                kb.bar.clone(),
            )
        });
        if let Some((
            panel_key,
            selection_key,
            cursor,
            input_key,
            shown_text,
            masked,
            error,
            candidate_key,
            bar,
        )) = keyboard
        {
            // Build faces only when their cache key actually changed.  The old
            // path rebuilt the full keyboard and input faces every frame even
            // when nothing had moved, which made key input feel laggy on the
            // H700.
            if self.keyboard_panel_shown.as_ref() != Some(&panel_key) {
                let hints: Vec<_> = bar.iter().map(|(cap, label)| (*cap, label.as_str())).collect();
                let panel = slot_ui::keyboard::panel(
                    panel_key.0,
                    &panel_key.1,
                    &hints,
                    panel_key.3,
                );
                upload(compositor, &mut self.keyboard_panel_tex, panel);
                self.keyboard_panel_size = (slot_ui::out_w(), slot_ui::out_h());
                self.keyboard_panel_shown = Some(panel_key);
            }
            if self.keyboard_selection_shown.as_ref() != Some(&selection_key) {
                let face = slot_ui::keyboard::selection_face(
                    cursor,
                    selection_key.3,
                );
                upload(compositor, &mut self.keyboard_selection_tex, face);
                self.keyboard_selection_shown = Some(selection_key);
            }
            if self.keyboard_input_shown.as_ref() != Some(&input_key) {
                let input =
                    slot_ui::keyboard::input_line(&shown_text, masked, error.as_deref());
                let size = (input.w, input.h);
                upload(compositor, &mut self.keyboard_input_tex, input);
                self.keyboard_input_size = size;
                self.keyboard_input_shown = Some(input_key);
            }
            if let Some(tex) = self.keyboard_panel_tex {
                self.draws.push(Draw::Tex {
                    x: 0.0,
                    y: 0.0,
                    w: self.keyboard_panel_size.0 as f32,
                    h: self.keyboard_panel_size.1 as f32,
                    tex,
                    alpha: 1.0,
                });
            }
            if let Some(tex) = self.keyboard_selection_tex {
                let (x, y, w, h) = slot_ui::keyboard::row_rect(cursor);
                self.draws.push(Draw::Tex {
                    x,
                    y,
                    w,
                    h,
                    tex,
                    alpha: 1.0,
                });
            }
            if let Some(tex) = self.keyboard_input_tex {
                let (ix, iy) = slot_ui::keyboard::input_pos();
                self.draws.push(Draw::Tex {
                    x: ix,
                    y: iy,
                    w: self.keyboard_input_size.0 as f32,
                    h: self.keyboard_input_size.1 as f32,
                    tex,
                    alpha: 1.0,
                });
            }
            if let Some(candidate_key) = candidate_key {
                if self.search_candidate_shown.as_ref() != Some(&candidate_key) {
                    let face = slot_ui::search::candidate_bar(
                        &candidate_key.0,
                        &candidate_key.1,
                        candidate_key.2,
                        candidate_key.3,
                        candidate_key.4,
                        candidate_key.5,
                    );
                    upload(compositor, &mut self.search_candidate_tex, face);
                    self.search_candidate_shown = Some(candidate_key);
                }
                if let Some(tex) = self.search_candidate_tex {
                    let (x, y) = slot_ui::search::CANDIDATE_POS;
                    let (w, h) = slot_ui::search::CANDIDATE_SIZE;
                    self.draws.push(Draw::Tex {
                        x,
                        y,
                        w,
                        h,
                        tex,
                        alpha: 1.0,
                    });
                }
            }
        }

        let search_view = self.session.app().search_results.as_ref().map(|results| {
            let rows: Vec<(CartPlatform, String)> = results
                .hits
                .iter()
                .map(|hit| (hit.platform, hit.label.clone()))
                .collect();
            (
                results.query.clone(),
                results.selected,
                results.offset,
                rows,
                self.session.app().language(),
            )
        });
        if let Some((query, selected, offset, rows, lang)) = search_view {
            let key = (query.clone(), selected, offset, rows.clone(), lang);
            if self.search_results_shown.as_ref() != Some(&key) {
                let face = slot_ui::search::results_face(&query, &rows, selected, offset, lang);
                upload(compositor, &mut self.search_results_tex, face);
                self.search_results_shown = Some(key);
            }
            if let Some(tex) = self.search_results_tex {
                self.draws.push(Draw::Tex {
                    x: 0.0,
                    y: 0.0,
                    w: slot_ui::out_w() as f32,
                    h: slot_ui::out_h() as f32,
                    tex,
                    alpha: 1.0,
                });
            }
        }
    }

    pub fn drive_emulator(&mut self) {
        self.session.set_driven(true);
    }

    pub fn prestart_fast_resume(&mut self) {
        self.session.prestart_fast_resume();
    }

    pub fn start_label_check(&mut self) {
        if self.label_check_started {
            return;
        }
        self.label_check_started = true;
        let Some(root) = self.session.app().root().map(|r| r.to_path_buf()) else {
            return;
        };
        let carts: Vec<slot_store::Cart> = self.session.app().carts().cloned().collect();
        self.stale_check = Self::check_labels(&root, carts);
    }

    /// Called once before the process leaves the main loop.
    pub fn shutdown(&mut self) {
        self.session.app_mut().flush_playtime_now();
        self.session.app_mut().flush_state();
        self.session.app_mut().stop_web();
    }

    pub fn step_emulator(&self, present: Duration, timeout: Duration) -> bool {
        self.session.step_emulator(present, timeout)
    }

    fn check_labels(
        root: &std::path::Path,
        carts: Vec<slot_store::Cart>,
    ) -> Option<std::sync::mpsc::Receiver<Vec<slot_store::Cart>>> {
        crate::boot_time::mark("labels: check start");
        let (tx, rx) = std::sync::mpsc::channel();
        let root = root.to_path_buf();
        std::thread::Builder::new()
            .name("slot-label-check".into())
            .spawn(move || {
                let _ = tx.send(label_cache::stale(&root, carts.iter()));
                crate::boot_time::mark("labels: check done");
            })
            .ok()
            .map(|_| rx)
    }

    fn poll_label_check(&mut self) {
        let Some(rx) = &self.stale_check else {
            return;
        };
        let stale = match rx.try_recv() {
            Ok(stale) => stale,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Vec::new(),
        };
        self.stale_check = None;
        let Some(root) = self.session.app().root().map(|r| r.to_path_buf()) else {
            return;
        };
        if !stale.is_empty() {
            eprintln!("slot: label cache: {} new labels", stale.len());
            self.rebuild = Some(Rebuild::start(&root, stale));
        }
    }

    fn draw_rebuild(&mut self, compositor: &mut Compositor) -> bool {
        // One language for every panel this call re-rasterises, so a switch
        // mid-frame cannot mix the two.
        let lang = self.session.app().language();
        self.poll_label_check();
        // The menu gates the face pass, but the HUD draws inside a running game
        // too: a toast (save/load, shader, volume) or the volume bar needs its
        // uploaded face, so keep polling while it is up.
        if !self.session.app().is_gameplay_unobstructed() || self.session.app().hud_needs_faces() {
            self.poll_ui_faces(compositor);
            self.poll_deferred(compositor);
        }
        let Some(rebuild) = &mut self.rebuild else {
            return false;
        };
        if rebuild.stalled() && !rebuild.finished() {
            eprintln!(
                "slot: label cache: no label finished for a while, going on at {} / {}",
                rebuild.done(),
                rebuild.total()
            );
            self.rebuild = None;
            self.last = Instant::now();
            return false;
        }
        if rebuild.finished() {
            self.rebuild = None;
            self.last = Instant::now();
            return false;
        }
        let faces = &mut self.rebuild_faces;
        let title = *faces.title.get_or_insert_with(|| {
            let f = rebuild_title_face(slot_i18n::t(lang, "device.app.rebuild.caching_labels"));
            (compositor.create_texture(f.w, f.h, &f.rgba), f.w, f.h)
        });
        let done = rebuild.done();
        if faces.shown != Some(done) {
            let f = rebuild_count_face(&format!("{done} / {}", rebuild.total()));
            faces.count_size = (f.w, f.h);
            upload(compositor, &mut faces.count, f);
            faces.shown = Some(done);
        }
        let screen = RebuildScreen {
            title: Some(title),
            count: faces
                .count
                .map(|tex| (tex, faces.count_size.0, faces.count_size.1)),
            fraction: done as f32 / rebuild.total().max(1) as f32,
        };
        self.draws.clear();
        screen.draw(&mut self.draws);
        self.draw_guide(compositor);
        if let Some(content) = self.session.app().utility_text() {
            let room_panel = self.session.app().room_panel_view();
            let link_status = self.session.app().link_status_view();
            let notice = self.session.app().utility_is_notice();
            let custom = self.session.app().achievement_panel();
            let menu_mode = self
                .session
                .app()
                .transfer_menu_open()
                .then(|| self.session.app().transfer_network_label(lang).to_string());
            let band_state = self
                .session
                .app()
                .link_band_menu_open()
                .then(|| self.session.app().link_band_state());
            let content_menu = self
                .session
                .app()
                .transfer_content_menu()
                .map(|index| (index, self.session.app().transfer_content().code() as usize));
            let key = (
                content.0.clone(),
                content.1.clone(),
                content.2,
                notice,
                self.session.app().utility_is_game_menu(),
                menu_mode,
                band_state,
                content_menu,
                room_panel.clone(),
                link_status.clone(),
            );
            if self.utility_shown.as_ref() != Some(&key) {
                let face = if let Some(status) = &link_status {
                    slot_ui::link_status::link_status(status)
                } else if let Some(room) = &room_panel {
                    slot_ui::room_panel::room_panel(room)
                } else if self.session.app().link_band_menu_open() {
                    let (cursor, active, supported) = self.session.app().link_band_state();
                    slot_ui::navigation::band_menu(cursor, active, supported, lang)
                } else if let Some(index) = self.session.app().transfer_content_menu() {
                    slot_ui::navigation::transfer_content_menu(
                        index,
                        self.session.app().transfer_content().code() as usize,
                        lang,
                    )
                } else if self.session.app().transfer_menu_open() {
                    slot_ui::navigation::transfer_menu(
                        self.session.app().transfer_network_label(lang),
                        content.2,
                        lang,
                    )
                } else if let Some(panel) = custom.as_ref() {
                    slot_ui::navigation::panel_badged(
                        &panel.0,
                        &panel.1,
                        &panel.2,
                        &panel.3,
                        panel.4,
                        lang,
                    )
                } else if notice {
                    slot_ui::navigation::notice(&content.0, &content.1, lang)
                } else if self.session.app().utility_is_game_menu() {
                    slot_ui::navigation::game_menu_panel_with_limit_and_adjust(
                        &content.0,
                        &content.1,
                        content.2,
                        self.session.app().utility_rows_per_page(),
                        self.session.app().utility_adjust_row(),
                        lang,
                    )
                } else {
                    slot_ui::navigation::panel_with_limit_and_adjust(
                        &content.0,
                        &content.1,
                        content.2,
                        self.session.app().utility_rows_per_page(),
                        self.session.app().utility_adjust_row(),
                        lang,
                    )
                };
                self.upload_utility_overlay(compositor, &face);
                let texture_ready = self
                    .utility_tex
                    .and_then(|id| compositor.texture_name(id))
                    .is_some_and(|name| name != 0);
                if crate::menu_diag::enabled() && self.session.app().utility_is_game_menu() {
                    crate::menu_diag::log(
                        "render-menu-rebuild",
                        format!(
                            "composed game menu during label rebuild title={:?} cursor={} texture_ready={}",
                            content.0,
                            content.2,
                            texture_ready,
                        ),
                    );
                }
                self.utility_shown = Some(key);
            }
            if self.session.app().transfer_menu_open() {
                self.draw_transfer_anim(content.2);
            }
            if let Some(tex) = self.utility_tex {
                self.draws.push(Draw::Tex {
                    x: 0.0,
                    y: 0.0,
                    w: slot_ui::out_w() as f32,
                    h: slot_ui::out_h() as f32,
                    tex,
                    alpha: 1.0,
                });
                if self.session.app().utility_is_game_menu() && !self.game_menu_presented {
                    self.game_menu_presented = true;
                    self.pending_menu_present = crate::menu_diag::enabled().then(|| format!(
                        "overlay=game-menu queue=utility-rebuild alpha=1 cursor={} page_rows={} texture_ready={} phase={:?}",
                        content.2,
                        self.session.app().utility_rows_per_page(),
                        self.utility_tex
                            .and_then(|id| compositor.texture_name(id))
                            .is_some_and(|name| name != 0),
                        self.session.app().phase(),
                    ));
                }
            }
            if self.session.app().utility_is_game_menu() {
                let corner = self.session.app().status_bar();
                corner.draw_corner(&mut self.draws);
            }
        } else {
            self.hide_utility_overlay(compositor, "utility-hidden");
        }
        compositor.draw_list(&self.draws);
        true
    }

    pub fn advance(&mut self, input: &mut dyn InputSource) {
        let now = self.now();
        let events = input.poll_events(now);
        if self.rebuild.is_some() {
            if crate::menu_diag::enabled() {
                let dropped: Vec<String> = events
                    .iter()
                    .filter_map(|event| match event {
                        SourceEvent::Event(sourced)
                            if crate::menu_diag::is_menu_raw(sourced.event) =>
                        {
                            Some(format!("{:?}/{:?}", sourced.source, sourced.event))
                        }
                        _ => None,
                    })
                    .collect();
                if !dropped.is_empty() {
                    crate::menu_diag::log(
                        "frontend-drop-events",
                        format!(
                            "label rebuild active: dropped {} MENU event(s) {:?} of {} polled",
                            dropped.len(),
                            dropped,
                            events.len()
                        ),
                    );
                }
            }
            return;
        }
        let events = self.resolved_input_events(input, events);
        if events
            .iter()
            .any(|event| matches!(event, SourceEvent::Event(_)))
        {
            self.interrupt_reveal();
        }
        self.session.feed_source_events_resolved(events, now, |source| {
            input.source_info(source)
        });
        let dt = self.last.elapsed().as_secs_f32().min(0.05);
        self.last = Instant::now();
        self.session.update(dt);
    }

    /// Restore connection metadata that a previous raw consumer consumed.
    ///
    /// A source-aware backend such as `DeviceInput` keeps its live catalog.
    /// Announce every catalogued source this session has not seen yet, then
    /// let the resolver in `feed_source_events_resolved` handle any raw edge
    /// whose one-shot `Connected` was already drained (host desktop → game).
    fn resolved_input_events(
        &self,
        input: &dyn InputSource,
        events: Vec<SourceEvent>,
    ) -> Vec<SourceEvent> {
        let connected: HashSet<SourceId> = events
            .iter()
            .filter_map(|event| match event {
                SourceEvent::Connected(info) => Some(info.id.clone()),
                _ => None,
            })
            .collect();
        let mut resolved = Vec::new();
        for info in input.known_sources() {
            if !self.session.source_known(&info.id) && !connected.contains(&info.id) {
                resolved.push(SourceEvent::Connected(info));
            }
        }
        resolved.extend(events);
        resolved
    }

    /// Register the input backend's already-connected sources before opening a
    /// page that reads controller names, without waiting for a button press.
    /// Host mode uses this before opening the Controllers page so a profile
    /// tainted by the old fallback-id bug is repaired before it is reloaded.
    pub fn discover_known_sources(&mut self, input: &dyn InputSource) {
        let events = self.resolved_input_events(input, Vec::new());
        if events.is_empty() {
            return;
        }
        let now = self.now();
        self.session.feed_source_events_resolved(events, now, |source| {
            input.source_info(source)
        });
    }

    /// The host room just started; the Windows host uses this edge to force a
    /// composed frame instead of leaving the room page on screen.
    pub fn room_started(&self) -> bool {
        self.session.app().room_started()
    }

    pub fn pause_reason(&self) -> Option<&'static str> {
        self.session.pause_reason()
    }

    /// Hash of the last game frame this frontend composed.
    pub fn source_hash(&self) -> u64 {
        self.source_hash
    }

    /// The speed the emulator thread reports it is actually running at.
    pub fn observed_speed(&self) -> Option<crate::emu::Speed> {
        self.session.observed_speed()
    }

    pub fn frame_counters(&self) -> (u64, u64) {
        (
            self.session.frames_published(),
            self.session.frames_taken(),
        )
    }

    pub fn app(&self) -> &crate::app::App {
        self.session.app()
    }

    /// M2 cache-first reconciliation, called once per presented frame after
    /// the first UI frame.  It starts one background validation and applies a
    /// changed list only while App is on its normal idle shelf.
    pub fn poll_background_library_update(&mut self) {
        self.session.app_mut().poll_background_library_update();
    }

    /// 快进是否真正生效（按住 R2 且游戏在运行），用于 CPU 性能档位临时切 Max。
    pub fn fast_forwarding(&self) -> bool {
        self.session.fast_forwarding()
    }

    pub fn core_settling(&self) -> bool {
        self.session.core_settling()
    }

    pub fn advance_at(&mut self, input: &mut dyn InputSource, now: Millis, dt: f32) {
        let events = input.poll_events(now);
        let events = self.resolved_input_events(input, events);
        if events
            .iter()
            .any(|event| matches!(event, SourceEvent::Event(_)))
        {
            self.interrupt_reveal();
        }
        self.session.feed_source_events_resolved(events, now, |source| {
            input.source_info(source)
        });
        self.session.update(dt.clamp(0.0, 0.05));
    }

    fn now(&self) -> Millis {
        self.start.elapsed().as_millis() as Millis
    }

    pub fn powering_off(&self) -> bool {
        self.session.app().ready_to_power_off()
    }

    pub fn restarting(&self) -> bool {
        self.session.app().ready_to_restart()
    }


    pub fn restart(&mut self) {
        self.session.app_mut().restart();
    }

    pub fn poweroff(&mut self) {
        self.session.app_mut().poweroff();
    }

    pub fn prepare_suspend(&mut self) {
        self.session.app_mut().prepare_suspend();
    }

    pub fn hostmode_requested(&self) -> bool {
        self.session.app().hostmode_requested()
    }

    pub fn take_hostmode_request(&mut self) -> bool {
        self.session.app_mut().take_hostmode_request()
    }

    /// 应用卡带交接：`App` 已写好请求文件，主循环看到后以退出码 74 退出。
    pub fn take_app_handoff(&mut self) -> bool {
        self.session.app_mut().take_app_handoff()
    }

    pub fn refuse_hostmode(&mut self, code: &str) {
        self.session.app_mut().refuse_hostmode(code);
    }

    pub fn prepare_hostmode_handoff(&mut self) {
        self.session.app_mut().prepare_hostmode_handoff();
    }

    /// Apply a host-mode action (launch/options) to the already booted app.
    pub fn apply_host_action(&mut self, action: crate::linkdock::HostAction) -> bool {
        self.session.app_mut().apply_host_action(action)
    }

    /// Cancel a host-mode launch still in `Inserting`, skipping the handheld
    /// eject animation and returning directly to shelf/cabinet state.
    pub fn cancel_host_launch(&mut self) -> bool {
        self.session.app_mut().cancel_host_launch()
    }

    /// Play the cartridge-switch tick through linkSlot's own audio sink (the
    /// HDMI route set by the host-mode process).  Used by the TV desktop once
    /// the Frontend has booted.
    pub fn play_host_cart_sfx(&mut self) {
        self.session.play_cart_switch_sfx(None);
    }

    /// 热生效 CPU 性能档位。
    pub fn set_cpu_performance(&mut self, mode: slot_store::CpuPerformanceMode) {
        self.session.app_mut().set_cpu_performance(mode);
    }

    /// 书架稳态 CPU 性能档位（PaperPlane 封顶 720 MHz）。
    pub fn set_cpu_shelf(&mut self) {
        self.session.app_mut().set_cpu_shelf();
    }

    /// 纯 CPU 加速档位（PaperPlane 仅拉满 CPU、GPU 维持 420 MHz）。
    pub fn set_cpu_boost(&mut self) {
        self.session.app_mut().set_cpu_boost();
    }

    /// Open one of linkSlot's existing full-screen settings pages from the host
    /// M menu.
    pub fn open_host_settings(&mut self, page: slot_host::ui::SettingsPage) {
        match page {
            slot_host::ui::SettingsPage::Bluetooth => {
                self.session.app_mut().open_host_bluetooth_page()
            }
            slot_host::ui::SettingsPage::Controllers => {
                self.session.app_mut().open_host_controllers_page()
            }
        }
    }

    /// True while the Bluetooth, Controllers, or controller-mapping settings
    /// stack is open.
    pub fn host_settings_open(&self) -> bool {
        self.session.app().host_settings_open()
    }
}

fn legend_faces(compositor: &mut Compositor, legend: &[(&str, &str)]) -> Vec<TexId> {
    legend
        .iter()
        .map(|(key, label)| {
            let f = hint_face(key, label);
            compositor.create_texture(f.w, f.h, &f.rgba)
        })
        .collect()
}

/// The shelf legend needs each face's width as well as its texture.
fn lower_intro_priority() {
    #[cfg(target_os = "linux")]
    unsafe {
        let tid = libc::syscall(libc::SYS_gettid);
        if tid > 0 {
            let _ = libc::setpriority(libc::PRIO_PROCESS, tid as libc::id_t, 10);
        }
    }
}

fn intro_scrolling_face(
    text: &str,
    w: u32,
    h: u32,
    scroll: usize,
    ink: [u8; 3],
) -> (UndoFace, usize) {
    let px = 20.0;
    let line_h = slot_ui::text::line_height(px);
    let visible = ((h as f32 / line_h).floor() as usize).max(1);
    let lines = slot_ui::text::wrap_lines(text, px, w as f32 - 10.0);
    let max_scroll = lines.len().saturating_sub(visible);
    let scroll = scroll.min(max_scroll);
    let mut shown = Vec::with_capacity(visible);
    for index in 0..visible {
        shown.push(lines.get(scroll + index).cloned().unwrap_or_default());
    }
    let layout = slot_ui::text::Layout {
        lines: shown,
        px,
        tracking: slot_ui::text::tracking(px),
    };
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    slot_ui::text::draw_left(&mut rgba, w, h, &layout, ink, 4.0);
    (UndoFace { rgba, w, h }, max_scroll)
}

/// Text-only face in a chosen ink colour, used for the printed label.
/// 主界面的一行文字 → 贴图。`fit` 会按宽度自动缩字号，长标题不会溢出。
/// The natural width of a filter chip's label at 13px, so the pill hugs its
/// text instead of claiming a fixed 150px.
fn chip_width(label: &str) -> u32 {
    let Some(font) = slot_ui::text::label_font() else {
        return 60;
    };
    let layout = slot_ui::text::fit(font, label, 150.0, 1, 13.0, 9.0);
    let ink = layout
        .lines
        .iter()
        .map(|line| slot_ui::text::line_width(font, line, layout.px, layout.tracking))
        .fold(0.0, f32::max);
    (ink.ceil() as u32 + 4).clamp(20, 150)
}

/// 机台界面右上角的栏目标题：NeoGeo 柜显示「NEOGEO游戏」，街机柜保持「街机游戏」。
fn arcade_rack_label_key(platform: CartPlatform) -> &'static str {
    if platform == CartPlatform::Neogeo {
        "device.app.arcade.neogeo_rack"
    } else {
        "device.app.arcade.rack"
    }
}

fn arcade_text_face(text: &str, w: u32, h: u32, px: f32, colour: [u8; 3]) -> Option<UndoFace> {
    if text.trim().is_empty() {
        return None;
    }
    let font = slot_ui::text::label_font()?;
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let layout = slot_ui::text::fit(font, text, w as f32 - 4.0, 1, px, 9.0);
    slot_ui::text::draw_left(&mut rgba, w, h, &layout, colour, 2.0);
    Some(UndoFace { rgba, w, h })
}

/// [`arcade_text_face`] 的"贴合字宽"版本：面片宽度刚好等于这行字。
///
/// CRT 上的 OSD 是按面片宽度做居中/右对齐的（`INSERT COIN` 居中、`FREE PLAY`
/// 贴右上角），而 `arcade_text_face` 是左对齐画进一个固定宽的画布——用固定宽
/// 时字其实偏在画布左边，于是 `FREE PLAY` 会跑到屏幕中间偏左、`INSERT COIN`
/// 也没真正居中。这里改成按字宽开画布，调用方的算术才对得上。
fn arcade_text_face_tight(text: &str, h: u32, px: f32, colour: [u8; 3]) -> Option<UndoFace> {
    if text.trim().is_empty() {
        return None;
    }
    let font = slot_ui::text::label_font()?;
    let ink = slot_ui::text::line_width(font, text, px, slot_ui::text::tracking(px));
    let w = (ink.ceil() as u32 + 6).max(8);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let layout = slot_ui::text::fit(font, text, w as f32 - 4.0, 1, px, 9.0);
    slot_ui::text::draw_left(&mut rgba, w, h, &layout, colour, 2.0);
    Some(UndoFace { rgba, w, h })
}

/// 多行文字（已经折好行）→ 贴图：行高按字体度量，和 `app` 的可见行数一致。
fn arcade_lines_face(lines: &[String], w: u32, h: u32, px: f32) -> Option<UndoFace> {
    if lines.is_empty() {
        return None;
    }
    let _ = slot_ui::text::label_font()?;
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    let layout = slot_ui::text::Layout {
        lines: lines.to_vec(),
        px,
        tracking: slot_ui::text::tracking(px),
    };
    slot_ui::text::draw_left(&mut rgba, w, h, &layout, crate::app::INTRO_TEXT, 0.0);
    Some(UndoFace { rgba, w, h })
}

/// 上传一张文字贴图并把它登记进 `texes`，退出主界面时一起释放。
fn upload_sized(
    compositor: &mut Compositor,
    texes: &mut Vec<TexId>,
    face: UndoFace,
) -> (TexId, u32, u32) {
    let (w, h) = (face.w, face.h);
    let tex = compositor.create_texture(w, h, &face.rgba);
    texes.push(tex);
    (tex, w, h)
}

fn intro_label_face(text: &str, w: u32, h: u32, px: f32, colour: [u8; 3]) -> UndoFace {
    let line_h = slot_ui::text::line_height(px).max(1.0);
    let visible = ((h as f32 / line_h).floor() as usize).max(1);
    let lines: Vec<String> = slot_ui::text::wrap_lines(text, px, w as f32 - 20.0)
        .into_iter()
        .take(visible)
        .collect();
    let layout = slot_ui::text::Layout {
        lines,
        px,
        tracking: slot_ui::text::tracking(px),
    };
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    slot_ui::text::draw_left(&mut rgba, w, h, &layout, colour, 10.0);
    UndoFace { rgba, w, h }
}

/// The launch-stats line: "已玩 12 次 · 最近 2026-11-16 21:30:05".
/// One line at 14 px, shrunk when the text is long.
fn intro_stats_face(text: &str, ink: [u8; 3]) -> Option<UndoFace> {
    if text.trim().is_empty() {
        return None;
    }
    let (w, h) = (560u32, 18u32);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    if let Some(font) = slot_ui::text::label_font() {
        let layout = slot_ui::text::fit(font, text, w as f32 - 4.0, 1, 14.0, 9.0);
        slot_ui::text::draw_left(&mut rgba, w, h, &layout, ink, 1.0);
    }
    Some(UndoFace { rgba, w, h })
}

/// The card's title, printed in ink on the paper. One line, shrunk to fit.
fn intro_title_face(title: &str) -> UndoFace {
    let (w, h) = (560u32, 34u32);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    if let Some(font) = slot_ui::text::label_font() {
        let layout = slot_ui::text::fit(font, title, w as f32 - 4.0, 1, 26.0, 13.0);
        slot_ui::text::draw_left(&mut rgba, w, h, &layout, crate::app::INTRO_TEXT, 1.0);
    }
    UndoFace { rgba, w, h }
}

fn inside_rounded(x: f32, y: f32, x0: f32, y0: f32, x1: f32, y1: f32, radius: f32) -> bool {
    let cx = x.clamp(x0 + radius, x1 - radius);
    let cy = y.clamp(y0 + radius, y1 - radius);
    let (dx, dy) = (x - cx, y - cy);
    dx * dx + dy * dy <= radius * radius
}

fn fill_rounded(rgba: &mut [u8], w: u32, h: u32, inset: f32, radius: f32, colour: [u8; 4]) {
    let (hw, hh) = (w as f32, h as f32);
    for y in 0..h {
        for x in 0..w {
            if inside_rounded(x as f32 + 0.5, y as f32 + 0.5, inset, inset, hw - inset, hh - inset, radius) {
                let at = ((y * w + x) * 4) as usize;
                rgba[at..at + 4].copy_from_slice(&colour);
            }
        }
    }
}

fn blend_at(dst: &mut [u8], dw: u32, dh: u32, src: &[u8], sw: u32, sh: u32, at_x: u32, at_y: u32) {
    for y in 0..sh {
        for x in 0..sw {
            let dx = at_x + x;
            let dy = at_y + y;
            if dx >= dw || dy >= dh {
                continue;
            }
            let si = ((y * sw + x) * 4) as usize;
            let alpha = src[si + 3] as f32 / 255.0;
            if alpha <= 0.0 {
                continue;
            }
            let di = ((dy * dw + dx) * 4) as usize;
            for channel in 0..3 {
                let under = dst[di + channel] as f32;
                dst[di + channel] =
                    (under * (1.0 - alpha) + src[si + channel] as f32 * alpha).round() as u8;
            }
            dst[di + 3] = dst[di + 3].max(src[si + 3]);
        }
    }
}

/// The back of the cartridge: a gold shell edge around a printed paper label
/// with the heading and a short summary of the description.
fn fill_rect(rgba: &mut [u8], w: u32, h: u32, x: f32, y: f32, rw: f32, rh: f32, colour: [u8; 4]) {
    let x0 = x.max(0.0) as u32;
    let y0 = y.max(0.0) as u32;
    let x1 = ((x + rw) as u32).min(w);
    let y1 = ((y + rh) as u32).min(h);
    for yy in y0..y1 {
        for xx in x0..x1 {
            let at = ((yy * w + xx) * 4) as usize;
            rgba[at..at + 4].copy_from_slice(&colour);
        }
    }
}

fn fill_circle(rgba: &mut [u8], w: u32, h: u32, cx: f32, cy: f32, radius: f32, colour: [u8; 3]) {
    let r2 = radius * radius;
    for yy in 0..h {
        for xx in 0..w {
            let dx = xx as f32 + 0.5 - cx;
            let dy = yy as f32 + 0.5 - cy;
            if dx * dx + dy * dy <= r2 {
                let at = ((yy * w + xx) * 4) as usize;
                rgba[at..at + 4].copy_from_slice(&[colour[0], colour[1], colour[2], 255]);
            }
        }
    }
}

/// The back of the cartridge: the same shell as the front, plus a small
/// printed label (title, barcode, serial, region) and the paper tab of the
/// manual tucked under it.  The description itself stays in the card.
fn intro_back_face(
    platform: slot_store::Platform,
    shell: [u8; 3],
    title: &str,
    lang: Language,
) -> UndoFace {
    use slot_store::Platform;
    // Art pixels, not the 85% display size: the label box is in art space and
    // the compositor scales the whole texture down to the cart rect anyway.
    let (w, h) = slot_ui::cart_art_box(platform);
    let code = match platform {
        Platform::Gba => "AGB",
        Platform::Gb => "DMG",
        Platform::Gbc => "CGB",
        Platform::Fc => "HVC",
        Platform::Sfc => "SHVC",
        Platform::Md => "MD",
        // TODO(phase 4): 街机 / NeoGeo 的背面丝印（JAMMA 厂牌 / MVS 序列号）
        // 还没有版式，先用机种短名占位。
        Platform::Arcade => "ARCADE",
        Platform::Neogeo => "NEOGEO",
        Platform::Ons => "ONS",
    };
    let scale = |factor: f32| {
        [
            (shell[0] as f32 * factor).clamp(0.0, 255.0) as u8,
            (shell[1] as f32 * factor).clamp(0.0, 255.0) as u8,
            (shell[2] as f32 * factor).clamp(0.0, 255.0) as u8,
        ]
    };
    let shell_dark = scale(0.60);
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    fill_rounded(
        &mut rgba,
        w,
        h,
        0.0,
        12.0,
        [shell_dark[0], shell_dark[1], shell_dark[2], 255],
    );
    fill_rounded(&mut rgba, w, h, 2.0, 10.0, [shell[0], shell[1], shell[2], 255]);
    // Top-to-bottom moulded shade so the coloured plastic still reads as a
    // solid object rather than a flat swatch.
    for y in 0..h {
        let t = y as f32 / (h.max(2) - 1) as f32;
        let f = 1.10 - 0.20 * t;
        for x in 0..w {
            let at = ((y * w + x) * 4) as usize;
            if rgba[at + 3] == 0 {
                continue;
            }
            for c in 0..3 {
                rgba[at + c] = (rgba[at + c] as f32 * f).clamp(0.0, 255.0) as u8;
            }
        }
    }
    // screw dimples
    for (cx, cy) in [
        (16.0, 16.0),
        (w as f32 - 16.0, 16.0),
        (16.0, h as f32 - 16.0),
        (w as f32 - 16.0, h as f32 - 16.0),
    ] {
        fill_circle(&mut rgba, w, h, cx, cy, 4.0, shell_dark);
    }
    // side grip ridges
    for offset in [52.0f32, 58.0, 64.0] {
        let top = offset;
        let bottom = h as f32 - offset;
        if bottom > top + 20.0 {
            fill_rect(&mut rgba, w, h, 7.0, top, 1.0, bottom - top, [shell_dark[0], shell_dark[1], shell_dark[2], 255]);
            fill_rect(&mut rgba, w, h, w as f32 - 8.0, top, 1.0, bottom - top, [shell_dark[0], shell_dark[1], shell_dark[2], 255]);
        }
    }

    let (lx, ly, lw, lh) = crate::app::intro_back_label_box(platform);
    let paper = crate::app::INTRO_PAPER;
    let border = crate::app::INTRO_PAPER_BORDER;
    fill_rect(&mut rgba, w, h, lx - 1.5, ly - 1.5, lw + 3.0, lh + 3.0, border);
    fill_rect(
        &mut rgba,
        w,
        h,
        lx,
        ly,
        lw,
        lh,
        [paper[0], paper[1], paper[2], 255],
    );

    let ink = crate::app::INTRO_INK;
    let title_text: String = title.trim().chars().take(22).collect();
    let title_face = intro_label_face(&title_text, (lw - 16.0).max(20.0) as u32, 14, 9.0, ink);
    blend_at(
        &mut rgba,
        w,
        h,
        &title_face.rgba,
        title_face.w,
        title_face.h,
        (lx + 8.0) as u32,
        (ly + 4.0) as u32,
    );

    // barcode
    let bar_top = ly + lh * 0.42;
    let bar_h = (lh * 0.26).max(9.0);
    let mut bar_x = lx + 8.0;
    let pattern = [2u32, 1, 3, 1, 2, 4, 1, 2, 1, 3, 2, 1, 4, 2];
    for (index, bar) in pattern.iter().enumerate() {
        if index % 2 == 0 {
            fill_rect(
                &mut rgba,
                w,
                h,
                bar_x,
                bar_top,
                *bar as f32 * 1.2,
                bar_h,
                [ink[0], ink[1], ink[2], 255],
            );
        }
        bar_x += (*bar as f32 + 1.0) * 1.2;
    }

    let slug: String = title
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .take(10)
        .collect::<String>()
        .to_uppercase();
    let serial = format!("{code}-{}", if slug.is_empty() { "SLOT" } else { &slug });
    let serial_face = intro_label_face(
        &serial,
        (lw - 16.0).max(20.0) as u32,
        10,
        6.5,
        ink,
    );
    blend_at(
        &mut rgba,
        w,
        h,
        &serial_face.rgba,
        serial_face.w,
        serial_face.h,
        (lx + 8.0) as u32,
        (bar_top + bar_h + 1.0) as u32,
    );
    let note_face = intro_label_face(
        slot_i18n::t(lang, "device.app.intro.has_manual"),
        (lw - 16.0).max(20.0) as u32,
        9,
        6.0,
        [110, 110, 114],
    );
    blend_at(
        &mut rgba,
        w,
        h,
        &note_face.rgba,
        note_face.w,
        note_face.h,
        (lx + 8.0) as u32,
        (bar_top + bar_h + 12.0) as u32,
    );

    // The paper tab now peeks out from the TOP edge of the label: that is
    // where the sheet is pulled out from in the intro animation.
    let tab_w = (lw * 0.34).max(18.0);
    fill_rect(
        &mut rgba,
        w,
        h,
        lx + lw / 2.0 - tab_w / 2.0,
        ly - 5.0,
        tab_w,
        6.0,
        [246, 242, 228, 255],
    );
    UndoFace { rgba, w, h }
}

fn sized_legend_faces(compositor: &mut Compositor, legend: &[(&str, &str)]) -> Vec<(TexId, u32)> {
    legend
        .iter()
        .map(|(key, label)| {
            let f = hint_face(key, label);
            let tex = compositor.create_texture(f.w, f.h, &f.rgba);
            (tex, f.w)
        })
        .collect()
}

/// 为一块画布构建整套 UI 贴图。
///
/// 贴图尺寸取决于画布（快捷菜单卡宽按 `row_w()`、街机柜信息卡按画面比例…），
/// 而 `slot_ui` 的画布是线程局部的——所以这里显式把画布带进来，后台线程和
/// 主线程走同一条路，谁也不会拿到默认的 720×480。
/// Raw faces for everything that used to be uploaded right after the first
/// frame: transfer legends, the sync/transfer art, collection overlays and the
/// rack nameplates.  [`build_deferred_faces`] fills this on a worker and
/// [`Frontend::place_deferred_faces`] only uploads textures from it.
struct DeferredFaces {
    transfer_left: Vec<slot_ui::UndoFace>,
    transfer_right: Vec<slot_ui::UndoFace>,
    sync: DeferredSyncArt,
    transfer_art: DeferredTransferArt,
    overlays: Vec<(slot_ui::CollectionKind, slot_ui::UndoFace)>,
    plates: Vec<(slot_ui::CollectionKind, u32, u32, Vec<u8>)>,
}

struct DeferredSyncArt {
    card: slot_ui::CartFace,
    ring: [slot_ui::CartFace; 6],
    cloud: slot_ui::CartFace,
    target: slot_ui::CartFace,
    check: slot_ui::CartFace,
    arrow_up: slot_ui::CartFace,
    arrow_down: slot_ui::CartFace,
    seal: slot_ui::CartFace,
    head: slot_ui::CartFace,
    scan: slot_ui::CartFace,
}

struct DeferredTransferArt {
    check: slot_ui::CartFace,
    badge: slot_ui::CartFace,
    arrow_right: slot_ui::CartFace,
    arrow_left: slot_ui::CartFace,
}

fn build_deferred_faces(
    root: Option<PathBuf>,
    lang: Language,
    canvas: slot_ui::Canvas,
) -> DeferredFaces {
    slot_ui::set_canvas(canvas);
    // The transfer room swaps the shelf hints for its own keys.
    let transfer_left = vec![
        hint_face("A", slot_i18n::t(lang, "device.app.transfer.legend_send")),
        hint_face("Y", slot_i18n::t(lang, "device.app.transfer.legend_content")),
    ];
    let transfer_right = vec![hint_face("M", slot_i18n::t(lang, "device.app.transfer.legend_exit"))];
    let sync = DeferredSyncArt {
        card: slot_ui::sync_card_face(),
        ring: [
            slot_ui::sync_ring_face(0),
            slot_ui::sync_ring_face(1),
            slot_ui::sync_ring_face(2),
            slot_ui::sync_ring_face(3),
            slot_ui::sync_ring_face(4),
            slot_ui::sync_ring_face(5),
        ],
        cloud: slot_ui::cloud_face(42.0),
        target: slot_ui::sync_target_face(),
        check: slot_ui::sync_check_face(),
        arrow_up: slot_ui::arrow_face(slot_ui::Arrow::Up, 12.0),
        arrow_down: slot_ui::arrow_face(slot_ui::Arrow::Down, 12.0),
        seal: slot_ui::sync_seal_face(),
        head: slot_ui::sync_head_face(),
        scan: slot_ui::sync_scan_face(),
    };
    let transfer_art = DeferredTransferArt {
        check: slot_ui::transfer_docket::check_face(),
        badge: slot_ui::transfer_docket::badge_face(),
        arrow_right: slot_ui::transfer_docket::arrow_face(false),
        arrow_left: slot_ui::transfer_docket::arrow_face(true),
    };
    let overlays = slot_ui::CollectionKind::ALL
        .into_iter()
        .map(|kind| (kind, slot_ui::collection_overlay_face(kind)))
        .collect();
    let plates = build_plate_faces(root, lang, canvas);
    DeferredFaces {
        transfer_left,
        transfer_right,
        sync,
        transfer_art,
        overlays,
        plates,
    }
}

/// Build the six rack nameplates: card art wins, then the lowest-`order`
/// enabled plate-pack mod, then the built-in engraved plate.  Runs on the
/// plate worker (or inline when the thread cannot start); `slot_ui`'s canvas
/// is thread-local, so pass it in.
fn build_plate_faces(
    root: Option<PathBuf>,
    lang: Language,
    canvas: slot_ui::Canvas,
) -> Vec<(slot_ui::CollectionKind, u32, u32, Vec<u8>)> {
    slot_ui::set_canvas(canvas);
    let carts_dir = root
        .as_deref()
        .map(|root| root.join("System/linkSlot/assets/carts"));
    let plate_mods: Vec<PathBuf> = root
        .as_deref()
        .map(|root| {
            let mut mods = slot_mods::list(root).unwrap_or_default();
            mods.retain(|entry| entry.enabled && entry.error.is_none());
            mods.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.id.cmp(&b.id)));
            mods.into_iter()
                .map(|entry| root.join("linkSlot/mods").join(entry.id))
                .collect()
        })
        .unwrap_or_default();
    let mut faces = Vec::with_capacity(slot_ui::CollectionKind::ALL.len());
    for kind in slot_ui::CollectionKind::ALL {
        let file = kind.slot_back_file();
        let card_art = carts_dir
            .as_deref()
            .and_then(|dir| slot_ui::decode(&dir.join(file)))
            .or_else(|| {
                plate_mods
                    .iter()
                    .find_map(|dir| slot_ui::decode(&dir.join(file)))
            });
        let (rgba, w, h) = match card_art {
            Some((rgba, w, h)) => {
                let face = slot_ui::slot_plate_from_art(&rgba, w, h);
                (face.rgba, face.w, face.h)
            }
            None => {
                let face = slot_ui::collection_plate_face(kind, lang);
                (face.rgba, face.w, face.h)
            }
        };
        faces.push((kind, w, h, rgba));
    }
    faces
}

fn build_ui_faces(lang: Language, canvas: slot_ui::Canvas) -> UiFaces {
    slot_ui::set_canvas(canvas);
    let faces = UiFaces::build(lang);
    crate::boot_time::mark("ui faces baked");
    faces
}

struct UiFaces {
    link_badges: Vec<CartFace>,
    shutdown: Vec<UndoFace>,
    power_cards: [UndoFace; 2],
    power_labels: Vec<[UndoFace; 2]>,
    power_icons: Vec<[CartFace; 2]>,
    power_title: UndoFace,
    power_panel: UndoFace,
    quick_background: UndoFace,
    quick_cards: [UndoFace; 2],
    quick_labels: Vec<[UndoFace; 2]>,
    quick_values: Vec<[UndoFace; 2]>,
    quick_carets: [[UndoFace; 2]; 2],
    quick_icons: Vec<[CartFace; 2]>,
    quick_titles: [UndoFace; QuickRow::QUICK_PAGES],
    quick_page_metas: [UndoFace; QuickRow::QUICK_PAGES],
    /// 机种 names for the 按键映射 page's chip: 默认 first, then the platforms.
    quick_platform_chips: Vec<UndoFace>,
    quick_numbers: Vec<UndoFace>,
    quick_legend: [UndoFace; 6],
    sockets: Vec<CartFace>,
    chips: Vec<Vec<CartFace>>,
    blank_chips: Vec<CartFace>,
    /// GBC photographic companion board (clean base) and its per-core standby module sprites.
    gbc_extension: CartFace,
    gbc_standby_chips: Vec<CartFace>,
    /// GBC approved selection chrome: white rounded corner brackets + caret.
    gbc_highlight: CartFace,
    gbc_caret: CartFace,
    /// Single-main PCB core-swap animation: transparent QFP sprites (off/on LED), shared
    /// empty socket / drop shadow / LED bloom, and bare companion plates (GBA/SFC).
    swap_chips: Vec<(slot_store::Platform, slot_store::Core, CartFace, CartFace)>,
    swap_bare: Vec<(slot_store::Platform, CartFace)>,
    swap_socket: CartFace,
    swap_shadow: CartFace,
    swap_glow: CartFace,
    chip_shadow: CartFace,
    tray: UndoFace,
    gba_tray: UndoFace,
    /// Bright GBA companion board for each reachable standby-bay layout.
    gba_tray_variants: Vec<UndoFace>,
    /// Cloud-save LED animation: ice-blue moving packet frames + shallow-green solid lens.
    gba_cloud_led_sweep: Vec<UndoFace>,
    gba_cloud_led_solid: UndoFace,
    /// GBC photographic cloud-save lens activity: ice-blue packet frames matching its right QFP.
    gbc_cloud_led_sweep: Vec<UndoFace>,
    /// GB photographic cloud-save lens activity: same ice-blue packets at the lower-right QFP.
    gb_cloud_led_sweep: Vec<UndoFace>,
    /// Independent MD-CORE · EXP-2 companion PCB (raw weathered green board, no frame/cable).
    md_tray: UndoFace,
    /// MD GBC-style white rounded brackets proportioned to its QFP.
    md_highlight: CartFace,
    /// Independent SFC-CORE · EXT-2 companion PCB (graphite frame, no cable).
    sfc_tray: UndoFace,
    sfc_tray_snes9x: UndoFace,
    /// Independent FC companion caddy + weathered extension PCB (no cable).
    fc_tray: UndoFace,
    tray_label: UndoFace,
    core_highlight: CartFace,
    /// FC wide GBC-style white bracket frame sized for the large active DIP.
    fc_highlight: CartFace,
    core_selection_glow: CartFace,
    core_selection_caret: CartFace,
    core_running: CartFace,
    core_legend: Vec<UndoFace>,
    link_roles: Vec<UndoFace>,
    link_capacity: [UndoFace; 2],
    link_modes: Vec<UndoFace>,
    link_bands: Vec<UndoFace>,
    linked: UndoFace,
    link_confirm: UndoFace,
    library_rescan: UndoFace,
    cart_delete: UndoFace,
    hostmode_confirm: UndoFace,
    link_legend: Vec<UndoFace>,
    link_steps: Vec<UndoFace>,
    link_fails: Vec<UndoFace>,
    toasts: Vec<CartFace>,
}

impl UiFaces {
    /// Rasterises every menu texture in `lang`.
    ///
    /// The language is a parameter rather than read from `App` inside: this runs
    /// on a worker thread, and a value captured at spawn time is the only way to
    /// be sure the whole batch comes out in one language.
    fn build(lang: Language) -> Self {
        UiFaces {
            link_badges: LinkBadge::FACES
                .iter()
                .map(|b| {
                    let (badge, ink) = (
                        b.badge().expect("a face has a glyph"),
                        b.colour().expect("and a colour"),
                    );
                    badge_face(badge, HUD_ICON_PX, ink)
                })
                .collect(),
            shutdown: PowerChoice::ALL
                .iter()
                .map(|c| {
                    menu_face(match c {
                        PowerChoice::Restart => slot_i18n::t(lang, "device.app.power.restarting"),
                        PowerChoice::PowerOff => slot_i18n::t(lang, "device.app.power.powering_off"),
                    })
                })
                .collect(),
            power_cards: [false, true].map(slot_ui::power_card_face),
            power_labels: PowerChoice::ALL
                .iter()
                .map(|c| [false, true].map(|lit| slot_ui::power_label_face(*c, lit, lang)))
                .collect(),
            power_icons: PowerChoice::ALL
                .iter()
                .map(|c| [false, true].map(|lit| slot_ui::power_icon_face(*c, lit, lang)))
                .collect(),
            power_title: slot_ui::power_title_face(lang),
            power_panel: slot_ui::power_panel_face(),
            quick_background: quick_background_face(),
            quick_cards: [false, true].map(quick_card_face),
            quick_labels: QuickRow::ALL
                .iter()
                .map(|r| [false, true].map(|lit| quick_label_face_state(*r, lit, lang)))
                .collect(),
            quick_values: QuickValue::ALL
                .iter()
                .copied()
                .chain(QuickValue::palette_values())
                .chain(QuickValue::control_values())
                .chain(QuickValue::shortcut_values())
                .chain(QuickValue::menu_shortcut_values())
                .chain(QuickValue::plain_shortcut_values())
                .map(|v| [false, true].map(|lit| quick_value_face(v.text(lang), lit)))
                .collect(),
            quick_carets: [false, true]
                .map(|right| [false, true].map(|lit| quick_caret_face_state(right, lit))),
            quick_icons: QuickRow::ALL
                .iter()
                .map(|r| [false, true].map(|lit| quick_icon_face(*r, lit, lang)))
                .collect(),
            quick_titles: std::array::from_fn(|index| quick_title_face(index, lang)),
            quick_page_metas: std::array::from_fn(|index| {
                quick_page_meta_face(index, QuickRow::QUICK_PAGES)
            }),
            quick_platform_chips: QuickRow::CONTROL_PLATFORMS
                .iter()
                .map(|row| {
                    slot_ui::sync_overlay::line_face_coloured(
                        row.label(lang),
                        220.0,
                        18.0,
                        slot_ui::switch_style::ink_dim(),
                    )
                })
                .collect(),
            quick_numbers: (1..=7).map(quick_number_face).collect(),
            quick_legend: quick_legend_faces(lang),
            sockets: slot_store::Core::EVERY
                .iter()
                .map(|c| socket_face(*c))
                .collect(),
            chips: slot_store::Platform::ALL
                .iter()
                .map(|p| {
                    slot_store::Core::EVERY
                        .iter()
                        .map(|c| {
                            if *p == slot_store::Platform::Gba {
                                // Bright-emerald GBA photographic boards bake their module names;
                                // legacy overlay sprites stay allocated as transparent compatibility
                                // slots for the shared GBA/GB/GBC picker draw list.
                                slot_ui::CartFace {
                                    rgba: vec![0; (59 * 41 * 4) as usize],
                                    w: 59,
                                    h: 41,
                                }
                            } else if *p == slot_store::Platform::Gb {
                                slot_ui::gb_picker::core_chip_face(*c)
                            } else if *p == slot_store::Platform::Gbc {
                                slot_ui::gbc_picker::core_chip_face(*c)
                            } else if *p == slot_store::Platform::Fc {
                                slot_ui::fc_picker::core_label_face(*c)
                            } else if *p == slot_store::Platform::Sfc {
                                slot_ui::sfc_picker::core_chip_face(*c)
                            } else if *p == slot_store::Platform::Md {
                                slot_ui::md_picker::core_chip_face(*c)
                            } else {
                                chip_face_for(*p, Some(*c))
                            }
                        })
                        .collect()
                })
                .collect(),
            blank_chips: slot_store::Platform::ALL
                .iter()
                .map(|p| {
                    if *p == slot_store::Platform::Gba {
                        slot_ui::CartFace {
                            rgba: vec![0; (64 * 46 * 4) as usize],
                            w: 64,
                            h: 46,
                        }
                    } else if matches!(*p, slot_store::Platform::Gb | slot_store::Platform::Gbc) {
                        slot_ui::gb_picker::empty_bay_face(slot_i18n::t(
                            lang,
                            "device.app.core.empty_bay",
                        ))
                    } else if *p == slot_store::Platform::Sfc {
                        slot_ui::sfc_picker::empty_bay_face(slot_i18n::t(
                            lang,
                            "device.app.core.empty_bay",
                        ))
                    } else if *p == slot_store::Platform::Md {
                        slot_ui::md_picker::empty_bay_face(slot_i18n::t(
                            lang,
                            "device.app.core.reserved_bay",
                        ))
                    } else {
                        chip_face_for(*p, None)
                    }
                })
                .collect(),
            gbc_extension: slot_ui::gbc_picker::extension_face(),
            gbc_standby_chips: slot_store::Core::EVERY
                .iter()
                .map(|c| slot_ui::gbc_picker::extension_chip_face(*c))
                .collect(),
            gbc_highlight: slot_ui::gbc_picker::selection_frame_face(),
            gbc_caret: slot_ui::gbc_picker::selection_caret_face(),
            swap_chips: {
                let mut chips = Vec::new();
                for platform in [
                    slot_store::Platform::Gba,
                    slot_store::Platform::Gb,
                    slot_store::Platform::Gbc,
                    slot_store::Platform::Sfc,
                ] {
                    for core in slot_store::Core::EVERY {
                        if let Some((off, on)) = slot_ui::swap_art::swap_chip(platform, core) {
                            chips.push((platform, core, off, on));
                        }
                    }
                }
                chips
            },
            swap_bare: [
                slot_store::Platform::Gba,
                slot_store::Platform::Sfc,
            ]
            .into_iter()
            .filter_map(|platform| {
                slot_ui::swap_art::bare_extension(platform).map(|face| (platform, face))
            })
            .collect(),
            swap_socket: slot_ui::swap_art::socket_face(),
            swap_shadow: slot_ui::swap_art::shadow_face(),
            swap_glow: slot_ui::swap_art::glow_face(),
            chip_shadow: chip_shadow_face(),
            // GBA's old spare strip is replaced by the independent weathered expansion board.
            tray: {
                let ext = slot_ui::gba_picker::extension_face();
                slot_ui::UndoFace { rgba: ext.rgba, w: ext.w, h: ext.h }
            },
            gba_tray: {
                let ext = slot_ui::gba_picker::bright_extension_face();
                slot_ui::UndoFace { rgba: ext.rgba, w: ext.w, h: ext.h }
            },
            gba_tray_variants: slot_ui::gba_picker::bright_extension_face_variants()
                .into_iter()
                .map(|f| slot_ui::UndoFace { rgba: f.rgba, w: f.w, h: f.h })
                .collect(),
            gba_cloud_led_sweep: slot_ui::gba_picker::cloud_led_sweep_frames()
                .into_iter()
                .map(|f| slot_ui::UndoFace { rgba: f.rgba, w: f.w, h: f.h })
                .collect(),
            gba_cloud_led_solid: {
                let f = slot_ui::gba_picker::cloud_led_solid_face();
                slot_ui::UndoFace { rgba: f.rgba, w: f.w, h: f.h }
            },
            gbc_cloud_led_sweep: slot_ui::gbc_picker::cloud_led_sweep_frames()
                .into_iter()
                .map(|f| slot_ui::UndoFace { rgba: f.rgba, w: f.w, h: f.h })
                .collect(),
            gb_cloud_led_sweep: slot_ui::gb_picker::cloud_led_sweep_frames()
                .into_iter()
                .map(|f| slot_ui::UndoFace { rgba: f.rgba, w: f.w, h: f.h })
                .collect(),
            md_tray: {
                let ext = slot_ui::md_picker::extension_face();
                slot_ui::UndoFace { rgba: ext.rgba, w: ext.w, h: ext.h }
            },
            md_highlight: slot_ui::md_picker::highlight_face(),
            sfc_tray: {
                let ext = slot_ui::sfc_picker::extension_face();
                slot_ui::UndoFace { rgba: ext.rgba, w: ext.w, h: ext.h }
            },
            sfc_tray_snes9x: {
                let ext = slot_ui::sfc_picker::extension_face_for_snes9x();
                slot_ui::UndoFace { rgba: ext.rgba, w: ext.w, h: ext.h }
            },
            fc_tray: {
                let ext = slot_ui::fc_picker::extension_face();
                slot_ui::UndoFace { rgba: ext.rgba, w: ext.w, h: ext.h }
            },
            tray_label: slot_ui::large_word_face(
                slot_i18n::t(lang, "device.app.core.tray"),
                12.0,
                [0x7a, 0x80, 0x8f],
            ),
            core_highlight: slot_ui::chip_highlight_face(),
            fc_highlight: slot_ui::fc_picker::highlight_face(),
            core_selection_glow: slot_ui::selection_glow_face(),
            core_selection_caret: slot_ui::selection_caret_face(),
            core_running: slot_ui::running_badge_face(slot_i18n::t(
                lang,
                "device.app.core.running",
            )),
            core_legend: vec![
                hint_face("B", slot_i18n::t(lang, "device.app.core.cancel")),
                arrows_hint_face(slot_i18n::t(lang, "device.app.core.switch")),
                hint_face("A", slot_i18n::t(lang, "device.app.core.confirm")),
                hint_face("Y", slot_i18n::t(lang, "device.app.core.switch_net_chip")),
                hint_face("X", slot_i18n::t(lang, "device.app.core.front_cover")),
                hint_face(slot_i18n::t(lang, "device.app.core.up_down_keys"), slot_i18n::t(lang, "device.app.core.up_down_switch")),
                arrows_hint_face(slot_i18n::t(lang, "device.app.core.select")),
                hint_face("A", slot_i18n::t(lang, "device.app.core.swap")),
            ],
            link_roles: LinkRow::ALL.iter().map(|r| menu_face(r.text(lang))).collect(),
            link_capacity: [
                slot_ui::capacity_face(false, lang),
                slot_ui::capacity_face(true, lang),
            ],
            link_modes: [
                "device.app.link.mode_hotspot",
                "device.app.link.mode_wifi",
                "device.app.link.mode_cable",
                "device.app.link.mode_wireless",
            ]
            .iter()
            .map(|key| menu_face(slot_i18n::t(lang, key)))
            .collect(),
            link_bands: vec![menu_face("5G"), menu_face("2.4G")],
            linked: menu_face(slot_i18n::t(lang, "device.app.link.connected")),
            link_confirm: slot_ui::link_dialog::end_link(lang),
            library_rescan: slot_ui::link_dialog::library_rescan(lang),
            cart_delete: slot_ui::link_dialog::cart_delete(lang),
            hostmode_confirm: slot_ui::link_dialog::hostmode(lang),
            link_legend: vec![
                hint_face("B", slot_i18n::t(lang, "device.app.core.cancel")),
                hint_face("SELECT", slot_i18n::t(lang, "device.app.link.mode")),
                arrows_hint_face(slot_i18n::t(lang, "device.app.core.switch")),
                hint_face("X", slot_i18n::t(lang, "device.app.link.capacity")),
                hint_face("A", slot_i18n::t(lang, "device.app.link.action")),
                hint_face("A", slot_i18n::t(lang, "device.app.common.back")),
                hint_face("B", slot_i18n::t(lang, "device.app.common.back")),
                hint_face("A", slot_i18n::t(lang, "device.app.link.disconnect")),
            ],
            link_steps: LinkStep::ALL.iter().map(|s| menu_face(s.line())).collect(),
            link_fails: LinkFail::SHOWN
                .iter()
                .map(|f| menu_face(f.line()))
                .collect(),
            toasts: Toast::all().into_iter().map(|toast| toast_face(toast, lang)).collect(),
        }
    }
}

struct Faces<'a> {
    pool: &'a mut Vec<TexId>,
    title: &'a mut Option<TexId>,
    undo: &'a mut Option<TexId>,
}

fn sync_switcher(app: &mut App, compositor: &mut Compositor, texes: Faces, state: &mut Switcher) {
    if !matches!(app.phase(), Phase::Polaroids { .. }) {
        state.open = false;
        return;
    }

    if !state.open {
        state.open = true;
        state.titled = None;
        let entries = app.polaroid_entries().to_vec();
        let faces: Vec<_> = entries.iter().map(photo_face).collect();
        let ids = faces
            .iter()
            .enumerate()
            .map(|(i, f)| match texes.pool.get(i) {
                Some(id) => {
                    compositor.update_texture(*id, f.w, f.h, &f.rgba);
                    *id
                }
                None => {
                    let id = compositor.create_texture_nearest(f.w, f.h, &f.rgba);
                    texes.pool.push(id);
                    id
                }
            })
            .collect();
        app.set_polaroid_faces(ids);
        if entries.is_empty() && state.empty.is_none() {
            let face = word_face(slot_i18n::t(
                app.language(),
                "device.app.saves.no_states",
            ));
            let (w, h) = (face.w, face.h);
            let id = upload(compositor, &mut state.empty, face);
            app.set_polaroid_empty_face(id, w, h);
        }

        let label = app
            .undo_label()
            .map(|l| upload(compositor, texes.undo, hint_face("X", l)));
        app.set_undo_face(label);
    }
    if state.titled.as_deref() != app.polaroid_stamp() {
        state.titled = app.polaroid_stamp().map(str::to_string);
        let face = title_face(&app.polaroid_title(&format_stamp(app.wall_secs())));
        let id = upload(compositor, texes.title, face);
        app.set_polaroid_title_face(id);
    }
}

fn sync_clock(app: &mut App, compositor: &mut Compositor, clocks: &mut Clocks) {
    let picked = app.picker().map(|p| p.text());
    if picked != clocks.picked {
        clocks.picked = picked;
        if let (Some(face), Some(hint)) = (app.picker().map(|p| p.face()), clocks.hint) {
            let line = upload(compositor, &mut clocks.line, face);
            app.set_clock_faces(line, hint);
        }
    }
    let shown = hhmm(app.wall_secs());
    if shown != clocks.shown {
        let face = status_face(&shown, 14.0, slot_ui::switch_style::ink());
        clocks.shown = shown;
        let w = face.w;
        let id = upload(compositor, &mut clocks.shelf, face);
        app.set_shelf_clock_face(id, w);
    }
    let platform_shown = app.slot_text().unwrap_or_default();
    let platform_key = (platform_shown, app.shelf_collection_ink());
    if platform_key != clocks.platform {
        clocks.platform = platform_key.clone();
        if platform_key.0.is_empty() {
            app.clear_shelf_platform();
        } else {
            let face = slot_ui::slot_name_face(&platform_key.0, platform_key.1);
            let (w, h) = (face.w, face.h);
            let id = upload(compositor, &mut clocks.platform_tex, face);
            app.set_shelf_platform_face_sized(id, w, h);
        }
    }
    let battery_shown = app
        .battery()
        .map(|b| format!("{}%", b.percent))
        .unwrap_or_default();
    if battery_shown != clocks.battery {
        clocks.battery = battery_shown.clone();
        if !battery_shown.is_empty() {
            let face = status_face(&battery_shown, 11.0, slot_ui::switch_style::ink());
            let w = face.w;
            let id = upload(compositor, &mut clocks.battery_tex, face);
            app.set_battery_percent_face(id, w);
        }
    }

    let playtime_shown = app.shelf_playtime_text().to_string();
    if playtime_shown != clocks.playtime {
        clocks.playtime = playtime_shown.clone();
        if playtime_shown.is_empty() {
            clocks.playtime_tex = None;
            app.clear_shelf_playtime_face();
        } else {
            let face = slot_ui::sync_overlay::line_face(&playtime_shown, 360.0, 20.0);
            if face.w == 0 || face.h == 0 {
                clocks.playtime_tex = None;
                app.clear_shelf_playtime_face();
            } else {
                let (w, h) = (face.w, face.h);
                let id = upload(compositor, &mut clocks.playtime_tex, face);
                app.set_shelf_playtime_face(id, w, h);
            }
        }
    }
}

/// A cheap fingerprint of a frame: every 64th pixel of its first three bytes.
fn frame_signature(frame: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for px in frame.chunks_exact(4 * 64) {
        for byte in &px[..3] {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash
}

fn sync_quick_clock(app: &mut App, compositor: &mut Compositor, state: &mut QuickClock) {
    if app.quick_menu().is_none() {
        return;
    }
    let stamp = format_stamp(app.wall_secs());
    let text = if stamp.len() >= 16 {
        format!("{}-{} {}", &stamp[5..7], &stamp[8..10], &stamp[11..16])
    } else {
        stamp
    };
    if text == state.shown {
        return;
    }
    let (dim, lit) = (
        quick_value_face(&text, false),
        quick_value_face(&text, true),
    );
    let (dim_size, lit_size) = ((dim.w, dim.h), (lit.w, lit.h));
    let dim = upload(compositor, &mut state.dim, dim);
    let lit = upload(compositor, &mut state.lit, lit);
    app.set_quick_clock_faces((dim, dim_size.0, dim_size.1), (lit, lit_size.0, lit_size.1));
    state.shown = text;
}

fn sync_about(app: &mut App, compositor: &mut Compositor, state: &mut AboutFace) {
    if !matches!(app.phase(), Phase::About) {
        return;
    }
    let build = Build::current();
    let serial = build.serial();
    let page = app.about_page();
    let lang = app.language();
    let device = slot_device::DeviceInfo::current().model().to_string();
    let key = (
        serial.clone(),
        build.date.to_string(),
        build.dirty,
        page,
        device.clone(),
    );
    if state.tex.is_some() && state.key.as_ref() == Some(&key) {
        return;
    }
    state.key = Some(key);
    let fields = AboutFields {
        serial: &serial,
        date: build.date,
        dirty: build.dirty,
        device: &device,
    };
    let face = match page {
        AboutPage::Main => about_face(&fields, lang),
        AboutPage::Thanks => about_thanks_face(&fields, lang),
    };
    let id = upload(compositor, &mut state.tex, face);
    app.set_about_face(id);
}

fn sync_core_picker(
    app: &mut App,
    compositor: &mut Compositor,
    builder: &FaceBuilder,
    asked: &mut Option<String>,
    board: &mut Option<TexId>,
    lid: &mut Option<TexId>,
    built: &mut Option<String>,
    title_tex: &mut Option<TexId>,
    title_lang: &mut Option<Language>,
) {
    if app.core_picker().is_none() && !app.sync_picker_open() && !app.shelf_sync_active() {
        return;
    }
    let lang = app.language();
    if *title_lang != Some(lang) {
        let face = slot_ui::switch_style::title_face(
            slot_i18n::t(lang, "device.app.core_picker.title"),
            26.0,
        );
        let tex = compositor.create_texture(face.w, face.h, &face.rgba);
        app.set_core_picker_title(tex, face.w, face.h);
        *title_tex = Some(tex);
        *title_lang = Some(lang);
    }
    // Use the cart under the shelf cursor, not the first cart with the same display name:
    // a GBA and a GBC release can share a stem (e.g. a translated multi-platform title), and the
    // platform is what selects the photographic PCB family.
    let current = app.selected_cart().cloned();
    let Some(current) = current else {
        *asked = None;
        return;
    };
    let active = app.core_picker_active().unwrap_or_else(|| app.core());
    let photo_sync_stage = matches!(
        current.platform,
        slot_store::Platform::Gba
            | slot_store::Platform::Gb
            | slot_store::Platform::Gbc
            | slot_store::Platform::Fc
            | slot_store::Platform::Sfc
    );
    let sync_skin_path = photo_sync_stage
        .then(|| app.sync_pcb_skin_path())
        .flatten();
    let sync_skin_revision = sync_pcb_skin_revision(sync_skin_path.as_deref());
    let sync_fallback_label = photo_sync_stage
        .then(|| app.sync_pcb_fallback_label())
        .flatten();
    let key = format!(
        "{}|{}|{}|{}",
        core_face_key(
            current.platform,
            &current.stem,
            current.front.as_deref(),
        ),
        active.index(),
        sync_skin_revision.as_deref().unwrap_or("builtin"),
        sync_fallback_label.as_deref().unwrap_or("")
    );
    let ready = app.core_faces_ready();
    if *asked != Some(key.clone()) || !ready {
        builder.request_for_sync_chip(
            current.clone(),
            Some(active),
            sync_skin_path.clone(),
            sync_skin_revision.clone(),
            sync_fallback_label.clone(),
        );
        *asked = Some(key.clone());
        if !ready {
            *built = None;
        }
    }
    let Some(faces) = builder.take() else {
        return;
    };
    if faces.platform != current.platform
        || faces.stem != current.stem
        || faces.front != current.front
        || (current.platform == slot_store::Platform::Gba && faces.core != active)
        || faces.sync_skin_revision != sync_skin_revision
        || faces.sync_fallback_label != sync_fallback_label
    {
        // A stale build for the previous front finished after the selection
        // changed.  Ask for the current one again rather than painting it.
        builder.request_for_sync_chip(
            current.clone(),
            Some(active),
            sync_skin_path.clone(),
            sync_skin_revision.clone(),
            sync_fallback_label.clone(),
        );
        *asked = Some(key);
        *built = None;
        return;
    }
    if *built == Some(key.clone()) {
        return;
    }
    let board_id = upload_rgba(
        compositor,
        board,
        faces.board.w,
        faces.board.h,
        &faces.board.rgba,
    );
    let lid_id = upload_rgba(compositor, lid, faces.lid.w, faces.lid.h, &faces.lid.rgba);
    app.set_core_board_faces(board_id, lid_id);
    app.set_sync_qfp_custom(
        faces.sync_skin_revision.is_some() || faces.sync_fallback_label.is_some(),
    );
    *built = Some(key);
}

/// Version token for optional mod-owned PCB artwork. It includes the path, byte length and
/// modification timestamp so replacing the file (including editing the mod in place) triggers a
/// fresh board build; no mod id or artwork is compiled into the core.
fn sync_pcb_skin_revision(path: Option<&Path>) -> Option<String> {
    let path = path?;
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos();
    Some(format!("{}|{}|{modified}", path.display(), meta.len()))
}

/// Core/cart faces are keyed by platform, ROM stem and selected front: different platform
/// releases can share a stem, and the async builder may return the previous front or the
/// previous platform after a selection change.
fn core_face_key(
    platform: slot_store::Platform,
    stem: &str,
    front: Option<&std::path::Path>,
) -> String {
    format!(
        "{}|{}|{}",
        platform.dir_name(),
        stem,
        front
            .map(|front| front.to_string_lossy().into_owned())
            .unwrap_or_default()
    )
}

/// Inputs for the shared network/sync chip textures. The resting shelf does
/// not draw these: they are only shown when a core picker, sync card or sync
/// overlay is on screen. Captured on the main thread because `App` is not
/// `Send`; all CPU rasterisation then runs on the preload worker.
#[derive(Clone)]
struct NetworkChipSpec {
    key: String,
    label: String,
    cover: Option<PathBuf>,
    qfp_skin: Option<PathBuf>,
    qfp_fallback: Option<String>,
}

impl NetworkChipSpec {
    fn capture(app: &App) -> Self {
        let label = app.network_label();
        let cover = app.sync_cover_path();
        let qfp_skin = app.sync_pcb_skin_path();
        let qfp_revision = sync_pcb_skin_revision(qfp_skin.as_deref());
        let qfp_fallback = app.sync_pcb_fallback_label();
        let key = format!(
            "{}|{}|{}|{}",
            label,
            cover
                .as_ref()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default(),
            qfp_revision.as_deref().unwrap_or("builtin"),
            qfp_fallback.as_deref().unwrap_or("")
        );
        Self {
            key,
            label,
            cover,
            qfp_skin,
            qfp_fallback,
        }
    }
}

/// Pure CPU output of the preload worker. `TexId`s are assigned only on the
/// main thread, after a `try_recv` in `sync_network_chip`.
struct NetworkChipFaces {
    network: slot_ui::CartFace,
    network_off: slot_ui::CartFace,
    gba: slot_ui::CartFace,
    md: slot_ui::CartFace,
    fc: slot_ui::CartFace,
}

fn build_network_chip_faces(spec: &NetworkChipSpec) -> NetworkChipFaces {
    let network = slot_ui::network_chip_face_scaled_cover(
        Some(&spec.label),
        1,
        true,
        spec.cover.as_deref(),
    );
    let network_off = slot_ui::network_chip_face_scaled_cover(
        Some(&spec.label),
        1,
        false,
        spec.cover.as_deref(),
    );
    // The bright-emerald GBA board bakes its fixed cloud-save QFP and lit
    // magenta indicator into the stage. Keep the overlay transparent so no
    // legacy navy chip covers it.
    let gba = slot_ui::CartFace {
        rgba: vec![0; (59 * 41 * 4) as usize],
        w: 59,
        h: 41,
    };
    // MD reuses the photographed GBA cloud-save QFP cut-out; when the selected
    // mod ships a QFP replacement, composite it onto that cut-out, or stamp
    // the plugin name when it has none.
    let skin_bytes = spec.qfp_skin.as_deref().and_then(|path| match std::fs::read(path) {
        Ok(bytes) => Some(bytes),
        Err(error) => {
            eprintln!(
                "slot: faces: cannot read sync PCB artwork {}: {error}",
                path.display()
            );
            None
        }
    });
    let md = slot_ui::md_picker::cloud_sync_face_with_fallback(
        skin_bytes.as_deref(),
        spec.qfp_fallback.as_deref(),
    );
    // FC upper fixed cloud-sync DIP: dynamic neutral label over the baked
    // package and green link lamp.
    let fc = slot_ui::fc_picker::sync_label_face(&spec.label);
    NetworkChipFaces {
        network,
        network_off,
        gba,
        md,
        fc,
    }
}

impl Frontend {
    /// Synchronise the network/sync chip textures.
    ///
    /// First paint starts a low-priority CPU worker and returns immediately:
    /// building all five variants synchronously took ~264 ms on the H700 and
    /// none of them is drawn by the resting shelf. The next frames poll the
    /// worker and only upload the finished RGBA when it matches the current
    /// key. Later key changes (WiFi state, mod artwork, language) keep the old
    /// synchronous path so an interactive state change is reflected at once.
    fn sync_network_chip(&mut self, compositor: &mut Compositor) {
        let spec = NetworkChipSpec::capture(self.session.app());
        if self.core_network_shown.as_deref() == Some(spec.key.as_str()) {
            return;
        }
        if let Some((pending_key, rx)) = self.network_chip_preload.take() {
            match rx.try_recv() {
                Ok(faces) => {
                    if pending_key == spec.key {
                        self.apply_network_chip_faces(compositor, faces, spec.key);
                        crate::boot_time::mark("network chip preload applied");
                        return;
                    }
                    // The state changed while the worker was baking. Fall
                    // through to the synchronous path for the current key.
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.network_chip_preload = Some((pending_key, rx));
                    return;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
            }
        }
        if !self.network_chip_preload_tried {
            self.network_chip_preload_tried = true;
            let worker_spec = spec.clone();
            let canvas = slot_ui::canvas();
            let key = spec.key.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            let spawned = std::thread::Builder::new()
                .name("slot-sync-faces".into())
                .spawn(move || {
                    #[cfg(target_os = "linux")]
                    unsafe {
                        libc::setpriority(libc::PRIO_PROCESS, 0, 10);
                    }
                    slot_ui::set_canvas(canvas);
                    let faces = build_network_chip_faces(&worker_spec);
                    let _ = tx.send(faces);
                });
            match spawned {
                Ok(_) => {
                    self.network_chip_preload = Some((key, rx));
                    crate::boot_time::mark("network chip preload spawned");
                    return;
                }
                Err(error) => {
                    eprintln!("slot: sync faces thread: {error}");
                }
            }
        }
        let faces = build_network_chip_faces(&spec);
        self.apply_network_chip_faces(compositor, faces, spec.key);
    }

    fn apply_network_chip_faces(
        &mut self,
        compositor: &mut Compositor,
        faces: NetworkChipFaces,
        key: String,
    ) {
        let id = upload_rgba(
            compositor,
            &mut self.core_network_tex,
            faces.network.w,
            faces.network.h,
            &faces.network.rgba,
        );
        self.session.app_mut().set_network_face(id);
        let off = compositor.create_texture(
            faces.network_off.w,
            faces.network_off.h,
            &faces.network_off.rgba,
        );
        self.session.app_mut().set_network_face_off(off);
        let gba_id = upload_rgba(
            compositor,
            &mut self.core_gba_sync_tex,
            faces.gba.w,
            faces.gba.h,
            &faces.gba.rgba,
        );
        self.session.app_mut().set_gba_sync_face(gba_id);
        let md_id = upload_rgba(
            compositor,
            &mut self.core_md_sync_tex,
            faces.md.w,
            faces.md.h,
            &faces.md.rgba,
        );
        self.session.app_mut().set_md_sync_face(md_id);
        let fc_id = upload_rgba(
            compositor,
            &mut self.core_fc_sync_tex,
            faces.fc.w,
            faces.fc.h,
            &faces.fc.rgba,
        );
        self.session.app_mut().set_fc_sync_face(fc_id);
        self.core_network_shown = Some(key);
    }
}

fn sync_sync_picker_face(
    app: &mut App,
    compositor: &mut Compositor,
    tex: &mut Option<TexId>,
    tex_alt: &mut Option<TexId>,
    tex_lit: &mut Option<TexId>,
    alt: &mut bool,
    shown: &mut Option<String>,
) {
    if !app.sync_picker_open() && !app.sync_highlight_open() {
        *shown = None;
        app.clear_sync_picker_swap();
        return;
    }
    let label = app.network_label();
    let cover = app.sync_cover_path();
    let key = format!(
        "{}|{}",
        label,
        cover
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default()
    );
    if shown.as_deref() == Some(key.as_str()) {
        return;
    }
    let face = slot_ui::network_chip_face_scaled_marked(
        Some(&label),
        6,
        true,
        false,
        cover.as_deref(),
    );
    // Two alternating slots keep the outgoing face alive long enough for the
    // swap animation, and never allocate a third texture.
    let previous = if *alt { *tex } else { *tex_alt };
    let slot = if *alt { tex_alt } else { tex };
    let id = upload_rgba(compositor, slot, face.w, face.h, &face.rgba);
    // The same chip with its pin-1 mark lit; the highlight swaps to it once the
    // chip is fully open.
    let lit_face = slot_ui::network_chip_face_scaled_marked(
        Some(&label),
        6,
        true,
        true,
        cover.as_deref(),
    );
    let lit = upload_rgba(compositor, tex_lit, lit_face.w, lit_face.h, &lit_face.rgba);
    *alt = !*alt;
    app.set_sync_picker_faces(id, previous, Some(lit));
    *shown = Some(key);
}

fn sync_face(compositor: &mut Compositor, face: slot_ui::CartFace) -> SyncFace {
    let tex = compositor.create_texture(face.w, face.h, &face.rgba);
    SyncFace {
        tex,
        w: face.w,
        h: face.h,
    }
}

fn transfer_size_text(bytes: u64) -> String {
    if bytes >= 1_000_000 {
        format!("{:.1} MB", bytes as f64 / 1_000_000.0)
    } else if bytes >= 1_000 {
        format!("{} KB", (bytes as f64 / 1_000.0).round() as u64)
    } else {
        format!("{bytes} B")
    }
}

/// Rasterise the app's overlay strings when they change.  The app owns the
/// state machine; this only turns its text into textures.
fn sync_shelf_sync(app: &mut App, compositor: &mut Compositor, cache: &mut SyncTextCache) {
    if !app.shelf_sync_active() {
        return;
    }
    let lang = app.language();
    if app.auto_cloud_card().is_none() {
        let face = slot_ui::sync_cart_face_with_sticker(
            slot_ui::SYNC_SHELL,
            slot_i18n::t(lang, "device.app.sync.auto_card"),
            Some(slot_ui::CartSticker::Text),
        );
        let tex = compositor.create_texture(face.w, face.h, &face.rgba);
        app.set_auto_cloud_card((tex, face.w, face.h));
    }
    let mut hint_rebuilt = false;
    if cache.cancel_lang != Some(lang) {
        if let Some(old) = cache.cancel_hint.take() {
            compositor.delete_texture(old.tex);
        }
        let face = hint_face("B", slot_i18n::t(lang, "device.app.common.cancel"));
        let tex = compositor.create_texture(face.w, face.h, &face.rgba);
        cache.cancel_hint = Some(SyncFace {
            tex,
            w: face.w,
            h: face.h,
        });
        if let Some(old) = cache.return_hint.take() {
            compositor.delete_texture(old.tex);
        }
        let face = hint_face("B", slot_i18n::t(lang, "device.app.common.back"));
        let tex = compositor.create_texture(face.w, face.h, &face.rgba);
        cache.return_hint = Some(SyncFace {
            tex,
            w: face.w,
            h: face.h,
        });
        cache.cancel_lang = Some(lang);
        hint_rebuilt = true;
    }
    let cancel_hint = cache.cancel_hint;
    let return_hint = cache.return_hint;
    let texts = app.sync_texts();
    if cache.texts.as_ref() == Some(&texts) && !hint_rebuilt {
        return;
    }
    let title = upload_line_coloured(
        compositor,
        &mut cache.title,
        &texts.title,
        SYNC_TITLE_MAX_W,
        SYNC_TITLE_PX,
        slot_ui::HUD_INK,
    );
    let subtitle = upload_line_coloured(
        compositor,
        &mut cache.subtitle,
        &texts.subtitle,
        SYNC_SUBTITLE_MAX_W,
        SYNC_SUBTITLE_PX,
        slot_ui::HUD_INK,
    );
    let banner = upload_line_coloured(
        compositor,
        &mut cache.banner,
        &texts.banner,
        SYNC_BANNER_MAX_W,
        SYNC_BANNER_PX,
        slot_ui::HUD_INK,
    );
    let result_face = slot_ui::small_result_face(&texts.banner);
    let result_tex = upload_rgba(
        compositor,
        &mut cache.result,
        result_face.w,
        result_face.h,
        &result_face.rgba,
    );
    let result = Some(SyncFace {
        tex: result_tex,
        w: result_face.w,
        h: result_face.h,
    });
    let status_face = slot_ui::small_status_face(&texts.banner);
    let status_tex = upload_rgba(
        compositor,
        &mut cache.status,
        status_face.w,
        status_face.h,
        &status_face.rgba,
    );
    let status = Some(SyncFace {
        tex: status_tex,
        w: status_face.w,
        h: status_face.h,
    });
    let rail_labels = [
        upload_line(
            compositor,
            &mut cache.rail_labels[0],
            &texts.rail[0],
            SYNC_RAIL_MAX_W,
            SYNC_RAIL_PX,
        ),
        upload_line(
            compositor,
            &mut cache.rail_labels[1],
            &texts.rail[1],
            SYNC_RAIL_MAX_W,
            SYNC_RAIL_PX,
        ),
        upload_line(
            compositor,
            &mut cache.rail_labels[2],
            &texts.rail[2],
            SYNC_RAIL_MAX_W,
            SYNC_RAIL_PX,
        ),
        upload_line(
            compositor,
            &mut cache.rail_labels[3],
            &texts.rail[3],
            SYNC_RAIL_MAX_W,
            SYNC_RAIL_PX,
        ),
        upload_line(
            compositor,
            &mut cache.rail_labels[4],
            &texts.rail[4],
            SYNC_RAIL_MAX_W,
            SYNC_RAIL_PX,
        ),
    ];
    let progress_left = upload_line(
        compositor,
        &mut cache.progress_left,
        &texts.progress_left,
        SYNC_FOOTER_MAX_W,
        SYNC_FOOTER_PX,
    );
    let progress_right = upload_line(
        compositor,
        &mut cache.progress_right,
        &texts.progress_right,
        SYNC_PERCENT_MAX_W,
        SYNC_PERCENT_PX,
    );
    let completion_hint = if texts.completion_hint.is_empty() {
        None
    } else {
        let face = hint_face("A", &texts.completion_hint);
        let tex = match cache.completion_hint {
            Some(old) => {
                compositor.update_texture(old.tex, face.w, face.h, &face.rgba);
                old.tex
            }
            None => compositor.create_texture(face.w, face.h, &face.rgba),
        };
        let sync_face = SyncFace {
            tex,
            w: face.w,
            h: face.h,
        };
        cache.completion_hint = Some(sync_face);
        Some(sync_face)
    };
    app.set_sync_text_faces(SyncFaces {
        title,
        subtitle,
        banner,
        result,
        status,
        rail_labels,
        progress_left,
        progress_right,
        completion_hint,
        return_hint,
        cancel_hint,
    });
    cache.texts = Some(texts);
}

fn upload_line(
    compositor: &mut Compositor,
    slot: &mut Option<TexId>,
    text: &str,
    max_w: f32,
    px: f32,
) -> Option<SyncFace> {
    upload_line_coloured(compositor, slot, text, max_w, px, slot_ui::HUD_INK)
}

fn upload_line_coloured(
    compositor: &mut Compositor,
    slot: &mut Option<TexId>,
    text: &str,
    max_w: f32,
    px: f32,
    ink: [u8; 3],
) -> Option<SyncFace> {
    if text.is_empty() {
        *slot = None;
        return None;
    }
    let face = slot_ui::sync_overlay::line_face_coloured(text, max_w, px, ink);
    if face.w == 0 || face.h == 0 {
        return None;
    }
    let (w, h) = (face.w, face.h);
    let tex = upload(compositor, slot, face);
    Some(SyncFace { tex, w, h })
}

fn folder_draw(
    compositor: &mut Compositor,
    slot: &mut Option<TexId>,
    shown: &mut Option<crate::app::FolderHeader>,
    header: &crate::app::FolderHeader,
    alpha: f32,
    dx: f32,
    dy: f32,
) -> Option<Draw> {
    if alpha <= 0.001 {
        return None;
    }
    if shown.as_ref() != Some(header) {
        let face = slot_ui::navigation::folder_header(
            &header.folder,
            header.game.as_deref(),
            &header.platform,
            header.index,
            header.total,
            header.language,
        );
        upload(compositor, slot, face);
        *shown = Some(header.clone());
    }
    let tex = (*slot)?;
    Some(Draw::Tex {
        x: 28.0 + dx,
        // Keep the top clock/battery strip clear.
        y: 40.0 + dy,
        w: 664.0,
        h: 76.0,
        tex,
        alpha,
    })
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct FaceDigest {
    bytes: usize,
    fnv1a64: u64,
    alpha_nonzero_pixels: usize,
    alpha_opaque_pixels: usize,
}

/// Fingerprint the exact RGBA handed to GL, plus coverage counts that make an
/// accidentally transparent menu face obvious in a device log.
fn face_digest(rgba: &[u8]) -> FaceDigest {
    let mut fnv1a64 = 0xcbf29ce484222325u64;
    for &byte in rgba {
        fnv1a64 ^= u64::from(byte);
        fnv1a64 = fnv1a64.wrapping_mul(0x100000001b3);
    }
    let mut alpha_nonzero_pixels = 0;
    let mut alpha_opaque_pixels = 0;
    for pixel in rgba.chunks_exact(4) {
        if pixel[3] != 0 {
            alpha_nonzero_pixels += 1;
        }
        if pixel[3] == 255 {
            alpha_opaque_pixels += 1;
        }
    }
    FaceDigest {
        bytes: rgba.len(),
        fnv1a64,
        alpha_nonzero_pixels,
        alpha_opaque_pixels,
    }
}

fn gl_name_text(name: Option<u32>) -> String {
    match name {
        Some(name) => format!("0x{name:x}"),
        None => "none".to_string(),
    }
}

fn upload_errors_text(errors: &[u32]) -> String {
    if errors.is_empty() {
        "none".to_string()
    } else {
        errors
            .iter()
            .map(|error| format!("0x{error:x}"))
            .collect::<Vec<_>>()
            .join(",")
    }
}

fn log_utility_upload(
    op: &str,
    w: u32,
    h: u32,
    digest: FaceDigest,
    before: Option<u32>,
    after: Option<u32>,
    errors: &[u32],
) {
    if !crate::menu_diag::enabled() {
        return;
    }
    let expected_bytes = (w as usize)
        .saturating_mul(h as usize)
        .saturating_mul(4);
    let drawable_after = after.is_some_and(|name| name != 0);
    let upload_ok = digest.bytes == expected_bytes && errors.is_empty() && drawable_after;
    crate::menu_diag::log(
        "render-menu-upload",
        format!(
            "op={op} upload_ok={upload_ok} gl_name_before={} gl_name_after={} texture_ready={drawable_after} w={w} h={h} rgba_bytes={} expected_bytes={expected_bytes} rgba_fnv1a64={:016x} alpha_nonzero_pixels={} alpha_opaque_pixels={} gl_errors={}",
            gl_name_text(before),
            gl_name_text(after),
            digest.bytes,
            digest.fnv1a64,
            digest.alpha_nonzero_pixels,
            digest.alpha_opaque_pixels,
            upload_errors_text(errors),
        ),
    );
}

fn upload(compositor: &mut Compositor, slot: &mut Option<TexId>, face: slot_ui::UndoFace) -> TexId {
    upload_rgba(compositor, slot, face.w, face.h, &face.rgba)
}

fn upload_rgba(
    compositor: &mut Compositor,
    slot: &mut Option<TexId>,
    w: u32,
    h: u32,
    rgba: &[u8],
) -> TexId {
    match *slot {
        Some(id) => {
            compositor.update_texture(id, w, h, rgba);
            id
        }
        None => {
            let id = compositor.create_texture(w, h, rgba);
            *slot = Some(id);
            id
        }
    }
}
fn conflict_view(ui: &crate::app::ConflictUi) -> slot_ui::conflict::ConflictView {
    use slot_ui::conflict::{
        ConflictDirection, ConflictPage, ConflictUnitView, ConflictView,
    };
    let page = |page: crate::app::ConflictPage| match page {
        crate::app::ConflictPage::All => ConflictPage::All,
        crate::app::ConflictPage::State => ConflictPage::State,
        crate::app::ConflictPage::Sav => ConflictPage::Sav,
    };
    let unit = |unit: &crate::app::ConflictUnitUi| ConflictUnitView {
        cloud_line: unit.cloud_line.clone(),
        local_line: unit.local_line.clone(),
        reason: unit.reason.clone(),
        locked: unit.locked,
    };
    ConflictView {
        pages: ui.pages.iter().copied().map(page).collect(),
        page: page(ui.page),
        direction: match ui.direction {
            crate::app::SyncChoice::Download => ConflictDirection::Download,
            crate::app::SyncChoice::Upload => ConflictDirection::Upload,
        },
        state: ui.state.as_ref().map(unit),
        sav: ui.sav.as_ref().map(unit),
        locked_state: ui.locked_state,
        locked_sav: ui.locked_sav,
        error: ui.error.clone(),
        notice: ui.notice.clone(),
        syncing: ui.syncing,
    }
}

/// The modal skin the app asked for.  `slot_ui` does not depend on `slot_mods`,
/// so the two enums are mapped here instead of re-exporting one from the other.
fn mod_choice_kind(kind: slot_mods::ChoiceKind) -> slot_ui::mod_choice::ModChoiceKind {
    match kind {
        slot_mods::ChoiceKind::Choice => slot_ui::mod_choice::ModChoiceKind::Choice,
        slot_mods::ChoiceKind::Confirm => slot_ui::mod_choice::ModChoiceKind::Confirm,
        slot_mods::ChoiceKind::Message => slot_ui::mod_choice::ModChoiceKind::Message,
    }
}

#[cfg(test)]
mod faces_lang_tests {
    use super::*;

    #[test]
    fn the_first_build_is_requested_and_lands() {
        let mut state = FacesLang::default();
        assert_eq!(state.baked(), None);
        let generation = state.want(Language::EnUs).expect("the first build");
        assert!(state.is_building());
        assert!(state.finish(generation));
        assert_eq!(state.baked(), Some(Language::EnUs));
        assert!(!state.is_building());
    }

    #[test]
    fn a_matching_language_never_rebuilds() {
        let mut state = FacesLang::default();
        state.baked_now(Language::ZhCn);
        assert_eq!(state.want(Language::ZhCn), None);
        assert_eq!(state.generation(), 0, "no build means no new generation");
    }

    #[test]
    fn a_second_switch_while_building_waits_and_then_rebuilds_once() {
        let mut state = FacesLang::default();
        let first = state.want(Language::EnUs).expect("the first build");
        // Twenty more presses during the build must not queue twenty builds.
        for _ in 0..20 {
            assert_eq!(state.want(Language::ZhCn), None);
            assert_eq!(state.want(Language::EnUs), None);
        }
        assert!(state.finish(first));
        assert_eq!(state.baked(), Some(Language::EnUs));
        // Now that the language has moved on, exactly one more build follows.
        let second = state.want(Language::ZhCn).expect("the late build");
        assert_ne!(second, first);
        assert!(state.finish(second));
        assert_eq!(state.baked(), Some(Language::ZhCn));
        assert_eq!(state.generation(), 2);
    }

    #[test]
    fn a_stale_result_is_dropped_instead_of_painted() {
        let mut state = FacesLang::default();
        let first = state.want(Language::EnUs).expect("the first build");
        // Pretend the worker answered after we gave up on it.
        assert!(state.finish(first));
        // A duplicate answer for the same generation finds nothing in flight.
        assert!(!state.finish(first));
    }

    #[test]
    fn abandoning_a_dead_worker_allows_a_retry() {
        let mut state = FacesLang::default();
        let _ = state.want(Language::EnUs).expect("the first build");
        state.abandon();
        assert!(!state.is_building());
        assert!(state.want(Language::EnUs).is_some(), "a retry must be possible");
    }

    /// 贴图必须按**设备画布**构建，后台线程也一样。
    ///
    /// 快捷菜单卡宽来自 `row_w()`（画布宽 − 48）。画布是线程局部状态，新线程
    /// 默认拿 720×480，所以在 640×480 的 35XXSP 上卡宽被算成 672，右边 80px
    /// 直接冲出屏幕——系统页的数值列、街机柜的信息卡都会被切掉。
    #[test]
    fn ui_faces_follow_the_canvas_even_on_a_worker_thread() {
        for canvas in [
            slot_ui::Canvas::WIDE,
            slot_ui::Canvas::STANDARD,
            slot_ui::Canvas::SQUARE,
            slot_gfx::Canvas::new(1024, 768, slot_gfx::Class::Standard),
        ] {
            let handle =
                std::thread::spawn(move || build_ui_faces(Language::ZhCn, canvas));
            let faces = handle.join().expect("the face thread panicked");
            let want = (canvas.w() - 48) as u32;
            assert_eq!(
                faces.quick_cards[0].w, want,
                "{canvas}: the quick-menu card was sized for another canvas"
            );
            assert_eq!(faces.quick_cards[1].w, want, "{canvas}: selected card");
        }
    }

    #[test]
    fn both_languages_build_the_whole_menu_batch() {
        // `build` only rasterises; it never touches GL, so it is safe here.
        let zh = UiFaces::build(Language::ZhCn);
        let en = UiFaces::build(Language::EnUs);

        for faces in [&zh, &en] {
            assert_eq!(faces.quick_labels.len(), QuickRow::ALL.len());
            assert_eq!(faces.quick_icons.len(), QuickRow::ALL.len());
            assert_eq!(faces.quick_titles.len(), QuickRow::QUICK_PAGES);
            assert!(
                faces.core_legend.len() >= 5,
                "the PCB legend lost the front-cover hint"
            );
            assert!(
                faces.quick_values.len() >= QuickValue::ALL.len(),
                "the value table lost entries"
            );
            assert!(!faces.toasts.is_empty());
            // Every row must have ink in both languages: a missing font or an
            // empty label would show up as a zero-width face.
            for row in QuickRow::ALL {
                assert!(
                    faces.quick_labels[row.index()][0].w > 0,
                    "{row:?} has no label texture"
                );
                assert!(
                    faces.quick_icons[row.index()][0].w > 0,
                    "{row:?} has no icon texture"
                );
            }
        }

        // The language reaches the rasteriser, not just the value table: the
        // same row is drawn with different pixels in the two languages.
        let at = QuickRow::Language.index();
        assert_ne!(
            zh.quick_labels[at][0].rgba, en.quick_labels[at][0].rgba,
            "语言/Language produced the same texture"
        );
        assert_ne!(
            zh.core_legend[4].rgba, en.core_legend[4].rgba,
            "the X front-cover hint did not follow the language"
        );
    }

    #[test]
    fn the_menu_titles_exist_in_both_languages() {
        // `UiFaces::build` needs a GL-free path to be tested; this is the part
        // that would panic if a language had no table at all.
        for lang in Language::ALL {
            for row in QuickRow::ALL {
                assert!(!row.label(lang).is_empty(), "{row:?} has no label");
                let icon = slot_ui::quick_icon_face(row, false, lang);
                assert!(
                    icon.rgba.chunks(4).any(|pixel| pixel[3] > 0),
                    "{row:?} has no icon"
                );
            }
            for value in QuickValue::ALL {
                assert!(!value.text(lang).is_empty(), "{value:?} has no text");
            }
            for title in QuickRow::pages(lang) {
                assert!(!title.is_empty(), "a page has no title");
            }
        }
    }

    #[test]
    fn shelf_legend_follows_language() {
        for key in [
            "device.app.shelf.hold_sync",
            "device.app.shelf.search",
            "device.app.shelf.start",
            "device.app.shelf.core",
            "device.app.shelf.settings",
            "device.app.shelf.hold_intro",
            "device.app.transfer.legend_send",
            "device.app.transfer.legend_exit",
        ] {
            let zh = slot_i18n::t(Language::ZhCn, key);
            let en = slot_i18n::t(Language::EnUs, key);
            assert_ne!(zh, en, "{key} did not switch language");
            assert!(!zh.is_empty() && !en.is_empty(), "{key} is empty");
            assert!(
                !en.chars().any(|c| {
                    ('\u{3000}'..='\u{303f}').contains(&c)
                        || ('\u{4e00}'..='\u{9fff}').contains(&c)
                }),
                "{key} is still Chinese in English: {en}"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_chip_faces_bake_off_the_main_thread() {
        let spec = NetworkChipSpec {
            key: "test|builtin".into(),
            label: "sync".into(),
            cover: None,
            qfp_skin: None,
            qfp_fallback: None,
        };
        // The first shelf paint only hands this spec to a worker. Moving the
        // complete CPU bake to another thread must not depend on main-thread
        // state or GL and must still produce every picker variant.
        let faces = std::thread::spawn(move || build_network_chip_faces(&spec))
            .join()
            .expect("network chip bake worker");
        for face in [&faces.network, &faces.network_off, &faces.md, &faces.fc] {
            assert!(face.w > 0 && face.h > 0);
            assert_eq!(face.rgba.len(), (face.w * face.h * 4) as usize);
        }
        assert_eq!((faces.gba.w, faces.gba.h), (59, 41));
        assert!(faces.gba.rgba.iter().all(|byte| *byte == 0));
        assert_eq!(faces.gba.rgba.len(), (59 * 41 * 4) as usize);
    }

    #[test]
    fn title_fade_alpha_is_an_ease_out_cubic_clamped_to_one() {
        assert_eq!(title_fade_alpha(Duration::ZERO), 0.0);
        let half = title_fade_alpha(Duration::from_millis(100));
        assert!((half - 0.875).abs() < 1e-6, "100 ms alpha was {half}");
        assert!((title_fade_alpha(TITLE_FADE) - 1.0).abs() < 1e-6);
        assert_eq!(title_fade_alpha(Duration::from_millis(250)), 1.0);
        assert_eq!(title_fade_alpha(Duration::from_secs(10)), 1.0);
        let mut last = 0.0;
        for ms in 0..=240 {
            let alpha = title_fade_alpha(Duration::from_millis(ms));
            assert!(alpha >= last, "fade must be monotonic");
            assert!((0.0..=1.0).contains(&alpha));
            last = alpha;
        }
    }

    #[test]
    fn skeleton_frame_clock_runs_a_1400ms_loop_at_25fps() {
        assert_eq!(skeleton_frame_at(Duration::ZERO), 0);
        assert_eq!(skeleton_frame_at(Duration::from_millis(39)), 0);
        assert_eq!(skeleton_frame_at(Duration::from_millis(40)), 1);
        assert_eq!(skeleton_frame_at(Duration::from_millis(1_360)), 34);
        assert_eq!(skeleton_frame_at(Duration::from_millis(1_399)), 34);
        assert_eq!(skeleton_frame_at(Duration::from_millis(1_400)), 0);
        assert_eq!(skeleton_frame_at(Duration::from_millis(1_440)), 1);
        assert_eq!(skeleton_frame_at(Duration::from_millis(2_800)), 0);
    }

    #[test]
    fn default_reveal_is_complete_and_does_not_show_a_skeleton() {
        let now = Instant::now();
        let reveal = TitleReveal::default();
        assert_eq!(reveal, TitleReveal::Complete);
        assert_eq!(reveal.alpha_at(now), 1.0);
        assert_eq!(reveal.skeleton_at(now), 0.0);
        assert_eq!(reveal.prev_alpha_at(now), 0.0);
        assert_eq!(reveal.title_rise_at(now), 0.0);
        assert_eq!(reveal.title_glint_at(now), None);
    }

    #[test]
    fn waiting_only_shows_the_skeleton_until_full_fades_in_and_completes() {
        let t0 = Instant::now();
        let mut reveal = TitleReveal::default();
        assert!(reveal.begin_wait());
        assert!(!reveal.begin_wait(), "starting the wait twice is a no-op");
        assert!(reveal.is_waiting());
        assert_eq!(reveal.alpha_at(t0), 0.0);
        assert_eq!(reveal.skeleton_at(t0), 1.0);
        assert_eq!(reveal.title_rise_at(t0), 3.0);
        assert_eq!(reveal.title_glint_at(t0), None);

        assert!(reveal.begin_full(t0));
        assert!(!reveal.begin_full(t0), "a duplicate Ready must not restart the fade");
        assert!((reveal.alpha_at(t0) - 0.0).abs() < 1e-6);
        assert_eq!(reveal.skeleton_at(t0), 1.0);
        assert_eq!(reveal.title_rise_at(t0), 3.0);
        assert_eq!(reveal.title_glint_at(t0), Some((0.0, 1.0)));
        assert!(reveal.settle(t0 + Duration::from_millis(199)).is_none());

        let mid = t0 + Duration::from_millis(100);
        assert!((reveal.alpha_at(mid) - 0.875).abs() < 1e-6);
        assert!((reveal.skeleton_at(mid) - 0.015625).abs() < 1e-6);
        assert!((reveal.title_rise_at(mid) - 0.375).abs() < 1e-6);
        let (phase, strength) = reveal.title_glint_at(mid).expect("glint during fade");
        assert!((phase - 0.625).abs() < 1e-5);
        assert_eq!(strength, 1.0);
        let tail = t0 + Duration::from_millis(180);
        let (phase, strength) = reveal.title_glint_at(tail).expect("glint fading out");
        assert_eq!(phase, 1.0);
        assert!((strength - 0.5).abs() < 1e-5);
        assert_eq!(reveal.title_glint_at(t0 + TITLE_GLINT).map(|v| v.1), Some(1.0));
        assert_eq!(reveal.title_glint_at(t0 + TITLE_FADE), None);
        assert_eq!(
            reveal.settle(t0 + TITLE_FADE),
            Some(RevealTarget::Full)
        );
        assert_eq!(reveal, TitleReveal::Complete);
        assert_eq!(reveal.alpha_at(t0 + TITLE_FADE), 1.0);
        assert_eq!(reveal.skeleton_at(t0 + TITLE_FADE), 0.0);
        assert_eq!(reveal.title_rise_at(t0 + TITLE_FADE), 0.0);
        assert_eq!(reveal.title_glint_at(t0 + TITLE_FADE), None);
        assert!(reveal.settle(t0 + TITLE_FADE) == None);
    }

    #[test]
    fn failure_fades_to_fallback_and_late_full_upgrades_once() {
        let t0 = Instant::now();
        let mut reveal = TitleReveal::default();
        reveal.begin_wait();
        assert!(reveal.begin_fallback(t0));
        assert!(
            !reveal.begin_fallback(t0),
            "repeated failure/timeout polls must not restart the fallback"
        );
        let mid = t0 + Duration::from_millis(100);
        assert!((reveal.alpha_at(mid) - 0.875).abs() < 1e-6);
        assert!((reveal.skeleton_at(mid) - 0.015625).abs() < 1e-6);
        assert!((reveal.title_rise_at(mid) - 0.375).abs() < 1e-6);
        assert_eq!(reveal.title_glint_at(mid), None, "fallback is not a gold landing");
        assert_eq!(
            reveal.settle(t0 + TITLE_FADE),
            Some(RevealTarget::Fallback)
        );
        assert_eq!(reveal, TitleReveal::Fallback);
        assert_eq!(reveal.alpha_at(t0 + TITLE_FADE), 1.0);
        assert_eq!(reveal.skeleton_at(t0 + TITLE_FADE), 0.0);
        assert_eq!(reveal.title_rise_at(t0 + TITLE_FADE), 0.0);

        let t1 = t0 + Duration::from_secs(5);
        assert!(reveal.begin_full(t1));
        assert!(!reveal.begin_full(t1), "late Ready must only fade once");
        assert_eq!(reveal.title_rise_at(t1), 0.0, "upgrade crossfades in place");
        assert_eq!(reveal.title_glint_at(t1), Some((0.0, 1.0)));
        let mid = t1 + Duration::from_millis(100);
        assert!((reveal.alpha_at(mid) - 0.875).abs() < 1e-6);
        assert!((reveal.prev_alpha_at(mid) - 0.125).abs() < 1e-6);
        assert_eq!(reveal.skeleton_at(mid), 0.0);
        assert_eq!(reveal.title_rise_at(mid), 0.0);
        assert!(reveal.title_glint_at(mid).is_some());
        assert_eq!(reveal.settle(t1 + TITLE_FADE), Some(RevealTarget::Full));
        assert_eq!(reveal, TitleReveal::Complete);
        assert!(!reveal.begin_full(t1 + TITLE_FADE));
    }

    #[test]
    fn user_interruption_snaps_a_fade_to_its_target() {
        let t0 = Instant::now();
        let mut reveal = TitleReveal::default();
        reveal.begin_wait();
        reveal.begin_full(t0);
        assert!(reveal.snap());
        assert_eq!(reveal, TitleReveal::Complete);
        assert!(!reveal.snap());
        assert_eq!(reveal.title_glint_at(t0 + Duration::from_millis(50)), None);
        assert_eq!(reveal.title_rise_at(t0 + Duration::from_millis(50)), 0.0);

        let mut reveal = TitleReveal::default();
        reveal.begin_wait();
        reveal.begin_fallback(t0);
        assert!(reveal.snap());
        assert_eq!(reveal, TitleReveal::Fallback);
    }

    #[test]
    fn late_full_during_a_fallback_fade_restarts_as_an_upgrade_fade() {
        let t0 = Instant::now();
        let mut reveal = TitleReveal::default();
        reveal.begin_wait();
        reveal.begin_fallback(t0);
        let t1 = t0 + Duration::from_millis(50);
        assert!(reveal.begin_full(t1));
        assert_eq!(
            reveal,
            TitleReveal::Fading {
                started: t1,
                origin: RevealOrigin::Fallback,
                target: RevealTarget::Full,
            }
        );
        assert_eq!(reveal.skeleton_at(t1), 0.0);
        assert!((reveal.prev_alpha_at(t1) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn menu_upload_digest_counts_visible_pixels_and_detects_pixel_changes() {
        // Two opaque, one translucent, one fully transparent pixel.
        let rgba = [
            10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 128, 0, 0, 0, 0,
        ];
        let digest = face_digest(&rgba);
        assert_eq!(digest.bytes, 16);
        assert_eq!(digest.alpha_nonzero_pixels, 3);
        assert_eq!(digest.alpha_opaque_pixels, 2);

        let mut changed = rgba;
        changed[4] ^= 1;
        assert_ne!(
            face_digest(&changed).fnv1a64,
            digest.fnv1a64,
            "a changed menu pixel must produce a different diagnostic fingerprint"
        );
        assert_eq!(
            face_digest(&changed).alpha_opaque_pixels,
            2,
            "RGB changes must not change alpha coverage"
        );
        assert_eq!(face_digest(&[0; 16]).alpha_nonzero_pixels, 0);
    }

    #[test]
    fn core_face_keys_include_the_front_path() {
        let stem = "Emerald";
        let custom = std::path::Path::new("linkSlot/Fronts/GBA/Emerald/custom.png");
        assert_ne!(
            core_face_key(slot_store::Platform::Gba, stem, None),
            core_face_key(slot_store::Platform::Gba, stem, Some(custom)),
            "the default shell and a custom front shared a core-face cache key"
        );
        assert_ne!(
            core_face_key(slot_store::Platform::Gba, stem, Some(custom)),
            core_face_key(
                slot_store::Platform::Gba,
                stem,
                Some(std::path::Path::new("linkSlot/Fronts/GBA/Emerald/other.png"))
            ),
            "two custom fronts shared a core-face cache key"
        );
        assert_ne!(
            core_face_key(slot_store::Platform::Gba, "Racer", None),
            core_face_key(slot_store::Platform::Gbc, "Racer", None),
            "same-named GBA and GBC cartridges shared a core-face cache key"
        );
    }

    #[test]
    fn the_arcade_rack_label_names_neogeo_on_its_own_cabinet() {
        assert_eq!(
            slot_i18n::t(Language::ZhCn, arcade_rack_label_key(CartPlatform::Arcade)),
            "街机游戏"
        );
        assert_eq!(
            slot_i18n::t(Language::ZhCn, arcade_rack_label_key(CartPlatform::Neogeo)),
            "NEOGEO游戏"
        );
        assert_eq!(
            slot_i18n::t(Language::EnUs, arcade_rack_label_key(CartPlatform::Arcade)),
            "ARCADE GAMES"
        );
        assert_eq!(
            slot_i18n::t(Language::EnUs, arcade_rack_label_key(CartPlatform::Neogeo)),
            "NEOGEO GAMES"
        );
    }

    #[test]
    fn the_deferred_face_set_is_fully_rasterised() {
        // The deferred worker only builds raw faces; the main thread uploads
        // them.  Make sure every face actually has pixels, so a broken builder
        // shows up here instead of as a blank menu on the device.
        let canvas = slot_ui::Canvas::WIDE;
        slot_ui::set_canvas(canvas);
        let faces = build_deferred_faces(None, Language::default(), canvas);
        assert_eq!(faces.transfer_left.len(), 2);
        assert_eq!(faces.transfer_right.len(), 1);
        assert!(faces
            .transfer_left
            .iter()
            .chain(faces.transfer_right.iter())
            .all(|face| face.w > 0 && face.h > 0 && !face.rgba.is_empty()));
        let sync = &faces.sync;
        for face in [
            &sync.card,
            &sync.cloud,
            &sync.target,
            &sync.check,
            &sync.arrow_up,
            &sync.arrow_down,
            &sync.seal,
            &sync.head,
            &sync.scan,
        ] {
            assert!(face.w > 0 && face.h > 0 && !face.rgba.is_empty());
        }
        assert!(sync
            .ring
            .iter()
            .all(|face| face.w > 0 && face.h > 0 && !face.rgba.is_empty()));
        for face in [
            &faces.transfer_art.check,
            &faces.transfer_art.badge,
            &faces.transfer_art.arrow_right,
            &faces.transfer_art.arrow_left,
        ] {
            assert!(face.w > 0 && face.h > 0 && !face.rgba.is_empty());
        }
        assert_eq!(faces.overlays.len(), slot_ui::CollectionKind::ALL.len());
        assert!(faces
            .overlays
            .iter()
            .all(|(_, face)| face.w > 0 && face.h > 0 && !face.rgba.is_empty()));
        assert_eq!(faces.plates.len(), slot_ui::CollectionKind::ALL.len());
        assert!(faces
            .plates
            .iter()
            .all(|(_, w, h, rgba)| *w > 0 && *h > 0 && !rgba.is_empty()));
    }

    use crate::app::{ConflictPage, ConflictUnitUi, ConflictUi, SyncChoice};

    fn unit(locked: bool) -> ConflictUnitUi {
        ConflictUnitUi {
            cloud_line: "云端 v7 · RG34XX-A".to_string(),
            local_line: "本地 v8 · 本机".to_string(),
            reason: "云端有更新".to_string(),
            locked,
        }
    }

    fn ui() -> ConflictUi {
        ConflictUi {
            pages: vec![
                ConflictPage::All,
                ConflictPage::State,
                ConflictPage::Sav,
            ],
            page: ConflictPage::All,
            direction: SyncChoice::Download,
            state: Some(unit(false)),
            sav: Some(unit(false)),
            locked_state: false,
            locked_sav: false,
            error: None,
            notice: None,
            syncing: false,
        }
    }

    #[test]
    fn the_conflict_view_maps_every_page_and_direction() {
        let mapped = conflict_view(&ui());
        assert_eq!(mapped.pages.len(), 3);
        assert_eq!(mapped.page, slot_ui::conflict::ConflictPage::All);
        assert_eq!(
            mapped.direction,
            slot_ui::conflict::ConflictDirection::Download
        );
        let mut upload = ui();
        upload.direction = SyncChoice::Upload;
        assert_eq!(
            conflict_view(&upload).direction,
            slot_ui::conflict::ConflictDirection::Upload
        );
        let mut sav_page = ui();
        sav_page.page = ConflictPage::Sav;
        assert_eq!(
            conflict_view(&sav_page).page,
            slot_ui::conflict::ConflictPage::Sav
        );
    }

    #[test]
    fn the_conflict_cache_key_changes_with_page_locks_and_errors() {
        let base = conflict_view(&ui());
        let mut page = ui();
        page.page = ConflictPage::State;
        assert_ne!(base, conflict_view(&page), "the page is not in the key");
        let mut locked = ui();
        locked.locked_state = true;
        assert_ne!(base, conflict_view(&locked), "the lock is not in the key");
        let mut errored = ui();
        errored.error = Some("网络未连接".to_string());
        assert_ne!(base, conflict_view(&errored), "the error is not in the key");
        let mut syncing = ui();
        syncing.syncing = true;
        assert_ne!(
            base,
            conflict_view(&syncing),
            "the syncing state is not in the key"
        );
        let mut version = ui();
        version.state = Some(ConflictUnitUi {
            cloud_line: "云端 v9 · RG34XX-A".to_string(),
            ..unit(false)
        });
        assert_ne!(
            base,
            conflict_view(&version),
            "the version lines are not in the key"
        );
        assert_eq!(base, conflict_view(&ui()), "the key is not stable");
    }
}

#[cfg(test)]
mod intro_back_tests {
    use super::*;

    /// The redesign: the label is a small printed sticker on the shell, not a
    /// page covering the back of the cartridge.
    #[test]
    fn the_back_label_stays_small_and_papered() {
        slot_ui::warm_fonts();
        for platform in [
            slot_store::Platform::Gba,
            slot_store::Platform::Gb,
            slot_store::Platform::Gbc,
            slot_store::Platform::Fc,
        ] {
            // A red shell proves the back follows the cartridge's own colour.
            let face = intro_back_face(platform, [0xc2, 0x33, 0x2e], "CONTRA", Language::ZhCn);
            let (lx, ly, lw, lh) = crate::app::intro_back_label_box(platform);
            assert!(lx + lw <= face.w as f32 && ly + lh <= face.h as f32);
            let label = lw * lh / (face.w * face.h) as f32;
            assert!(
                (0.05..0.45).contains(&label),
                "{platform:?} label covers {label:.2} of the back"
            );
            let paper_at = |x: f32, y: f32| {
                let at = ((y as u32 * face.w + x as u32) * 4) as usize;
                face.rgba[at] > 200 && face.rgba[at + 1] > 190 && face.rgba[at + 2] > 170
            };
            assert!(
                paper_at(lx + lw / 2.0, ly + lh / 2.0),
                "{platform:?} has no paper label"
            );
            assert!(
                !paper_at(20.0, face.h as f32 / 2.0),
                "{platform:?} still paints the whole back as paper"
            );
            let shell_at = |face: &UndoFace| {
                let at = (((face.h / 2) * face.w + 20) * 4) as usize;
                face.rgba[at..at + 3].to_vec()
            };
            let other = intro_back_face(platform, [0x2f, 0x5c, 0xc0], "CONTRA", Language::ZhCn);
            assert_ne!(
                shell_at(&face),
                shell_at(&other),
                "{platform:?} ignores the cartridge colour on its back"
            );
            if std::env::var_os("SLOT_DUMP_INTRO_BACKS").is_some() {
                let path = std::env::temp_dir().join(format!("intro-back-{platform:?}.png"));
                let file = std::fs::File::create(&path).unwrap();
                let mut encoder = png::Encoder::new(
                    std::io::BufWriter::new(file),
                    face.w,
                    face.h,
                );
                encoder.set_color(png::ColorType::Rgba);
                encoder.set_depth(png::BitDepth::Eight);
                let mut writer = encoder.write_header().unwrap();
                writer.write_image_data(&face.rgba).unwrap();
                eprintln!("wrote {}", path.display());
            }
        }
    }
}
