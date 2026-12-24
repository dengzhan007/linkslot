//! GBA core-picker PCB art: bright emerald photographic board with the retained
//! single active core on the left, a fixed cloud-save co-processor and an
//! independent bright-emerald companion board carrying the standby cores.
//!
//! The baked PNG assets live in `assets/gba/`.  Upstream `board.png`, `chip.png`
//! and `socket.png` come from BrandonKowalski/slot (now slot-cfw/slot), licensed
//! GPL-3.0-or-later; see `licenses/slot-gba-art-NOTICE.txt`.  `stage.png` and
//! `extension.png` are linkSlot derivatives baked from those preview sources.
//! `gba_interior.png` is upstream's original GBA cartridge back geometry.
//! `shell.png` is that original neutral shading layer; `stage.png` is the remixed PCB-only layer
//! seated inside it. At runtime the shell is tinted with `shell_for(cart)` so a custom-coloured
//! cartridge keeps the same plastic colour when opened, including the real outer silhouette,
//! screw boss, side clips and lower rails.
//! All lettering uses the upstream neutral inks: `#F2F2F2` on chips, `#EEF5E6`
//! on the outline socket, plus the warm green-white `CAPSULE_INK` silkscreen for the
//! static `LinkSave` wordmark.  No blue/mint text tint.

use slot_store::{Cart, Core};

use crate::art;
use crate::cart::CartFace;
use crate::gbc_picker::{
    CARET_H, CARET_W, CORE_FRAME_H, CORE_FRAME_PAD, CORE_FRAME_W, CORE_STROKE,
};
use crate::text;

const EXTENSION_PNG: &[u8] = include_bytes!("../assets/gba/extension.png");
const BRIGHT_EXTENSION_PNG: &[u8] = include_bytes!("../assets/gba/extension_bright.png");
const BRIGHT_ARM_MGBA_PNG: &[u8] = include_bytes!("../assets/gba/extension_bright_armgba_mgba.png");
const BRIGHT_MGBA_GPSP_PNG: &[u8] = include_bytes!("../assets/gba/extension_bright_mgba_gpsp.png");
const BRIGHT_ONLY_GPSP_PNG: &[u8] = include_bytes!("../assets/gba/extension_bright_only_gpsp.png");
const BRIGHT_ONLY_ARQGBA_PNG: &[u8] = include_bytes!("../assets/gba/extension_bright_only_armgba.png");
const BRIGHT_ONLY_MGBA_TOP_PNG: &[u8] =
    include_bytes!("../assets/gba/extension_bright_only_mgba_top.png");
const BRIGHT_ONLY_MGBA_BOTTOM_PNG: &[u8] =
    include_bytes!("../assets/gba/extension_bright_only_mgba_bottom.png");
const STAGE_LEDS_PNG: &[u8] = include_bytes!("../assets/gba/stage_leds.png");
const STAGE_LED_CLOUD_PNG: &[u8] = include_bytes!("../assets/gba/stage_led_cloud.png");
const STAGE_LED_CLOUD_SWEEP_PNG: &[u8] = include_bytes!("../assets/gba/stage_led_cloud_sweep.png");
const BRIGHT_EXTENSION_LEDS_PNG: &[u8] = include_bytes!("../assets/gba/extension_bright_leds.png");
const STAGE_SHELL_MASK_PNG: &[u8] = include_bytes!("../assets/gba/stage_shell_mask.png");

/// Native texture-space lens area of the fixed cloud-save LED and its soft activity halo.
pub const CLOUD_LED_TEX_X: u32 = 460;
pub const CLOUD_LED_TEX_Y: u32 = 191;
pub const CLOUD_LED_TEX_W: u32 = 78;
pub const CLOUD_LED_TEX_H: u32 = 34;
pub const CLOUD_LED_SWEEP_FRAMES: usize = 24;

/// Optional per-mod cut-out placed over the fixed cloud-save QFP on the GBA photographic stage.
/// The file belongs to the mod directory; core only owns the placement and compositing contract.
pub const SYNC_PCB_GBA_FILE: &str = "sync-pcb-gba.png";
/// Top-left placement and native size of the `sync-pcb-gba.png` cut-out in stage texture space.
pub const SYNC_PCB_GBA_X: u32 = 438;
pub const SYNC_PCB_GBA_Y: u32 = 120;
pub const SYNC_PCB_GBA_W: u32 = 118;
pub const SYNC_PCB_GBA_H: u32 = 106;
const CHIP_PNG: &[u8] = include_bytes!("../assets/gba/chip.png");
const SOCKET_PNG: &[u8] = include_bytes!("../assets/gba/socket.png");

/// Legacy weathered stage rectangle (still used by the shared overlay fallback / tests).
pub const STAGE_X: f32 = 148.0;
pub const STAGE_Y: f32 = 132.0;
pub const STAGE_W: f32 = 424.0;
pub const STAGE_H: f32 = 260.0;
/// Visible original-shell silhouette inside the baked stage at its 720×480 rest placement.
/// During the opening/closing flip the whole stage is scaled so this rectangle starts over the
/// shelf cart and morphs smoothly into rest, instead of popping or fading in over a blank screen.
pub const SHELL_REST_X: f32 = 180.0;
pub const SHELL_REST_Y: f32 = 150.0;
pub const SHELL_REST_W: f32 = 360.0;
pub const SHELL_REST_H: f32 = 212.0;
/// Bright-emerald photographic stage at rest (744×418 texture, aspect-preserving on 720×480).
pub const BRIGHT_STAGE_X: f32 = 156.0;
pub const BRIGHT_STAGE_Y: f32 = 143.5;
pub const BRIGHT_STAGE_W: f32 = 400.0;
pub const BRIGHT_STAGE_H: f32 = 400.0 * 418.0 / 744.0;
pub const BRIGHT_SHELL_REST_X: f32 = BRIGHT_STAGE_X + BRIGHT_STAGE_W * (11.0 / 744.0);
pub const BRIGHT_SHELL_REST_Y: f32 = BRIGHT_STAGE_Y + BRIGHT_STAGE_H * (3.0 / 418.0);
pub const BRIGHT_SHELL_REST_W: f32 = BRIGHT_STAGE_W * (723.0 / 744.0);
pub const BRIGHT_SHELL_REST_H: f32 = BRIGHT_STAGE_H * (415.0 / 418.0);
/// Logical screen rectangle of the independent expansion board (frame included).
pub const EXTENSION_X: f32 = 540.0;
pub const EXTENSION_Y: f32 = 136.0;
pub const EXTENSION_W: f32 = 170.0;
pub const EXTENSION_H: f32 = 236.0;
/// Bright-emerald GBA-only companion board geometry (300×474 texture at rest).
pub const BRIGHT_EXTENSION_X: f32 = 563.0;
pub const BRIGHT_EXTENSION_Y: f32 = 139.0;
pub const BRIGHT_EXTENSION_W: f32 = 140.0;
pub const BRIGHT_EXTENSION_H: f32 = 221.0;
/// Photographic module centres on the new main / companion boards.
pub const BRIGHT_U1_CENTER_X: f32 = BRIGHT_STAGE_X + BRIGHT_STAGE_W * (209.5 / 744.0);
pub const BRIGHT_U1_CENTER_Y: f32 = BRIGHT_STAGE_Y + BRIGHT_STAGE_H * (171.0 / 418.0);
pub const BRIGHT_U2_CENTER_X: f32 = BRIGHT_STAGE_X + BRIGHT_STAGE_W * (498.5 / 744.0);
pub const BRIGHT_U2_CENTER_Y: f32 = BRIGHT_STAGE_Y + BRIGHT_STAGE_H * (171.0 / 418.0);
pub const BRIGHT_EXPANSION_CENTER_X: f32 =
    BRIGHT_EXTENSION_X + BRIGHT_EXTENSION_W * (150.0 / 300.0);
pub const BRIGHT_BAY_CENTERS_Y: [f32; 2] = [
    BRIGHT_EXTENSION_Y + BRIGHT_EXTENSION_H * (137.0 / 474.0),
    BRIGHT_EXTENSION_Y + BRIGHT_EXTENSION_H * (305.0 / 474.0),
];
pub const BRIGHT_CHIP_HALF_W: f32 = 47.0;
pub const BRIGHT_CHIP_HALF_H: f32 = 34.0;
/// White GB/GBC-style selection brackets and caret used by the bright GBA picker.
/// The shared `gbc_picker::selection_frame_face` / `selection_caret_face` textures are drawn
/// directly at these logical rectangles; no GBA-specific outline or glow is generated.
pub const WHITE_FRAME_MAIN_W: f32 = 96.0;
pub const WHITE_FRAME_MAIN_H: f32 = WHITE_FRAME_MAIN_W * CORE_FRAME_H / CORE_FRAME_W;
/// Standby modules are smaller and stacked more closely than the main QFP; this keeps the
/// native bracket proportions while clearing the expansion-board heading and the other bay.
pub const WHITE_FRAME_STANDBY_W: f32 = 70.0;
pub const WHITE_FRAME_STANDBY_H: f32 = WHITE_FRAME_STANDBY_W * CORE_FRAME_H / CORE_FRAME_W;
pub const WHITE_CARET_W: f32 = CARET_W;
pub const WHITE_CARET_H: f32 = CARET_H;
/// Rest-space offset from the frame texture's top edge to the caret's top edge.
/// Matches the GBC main-QFP caret, which sits just above the visible white bracket.
pub const WHITE_CARET_TOP_OFFSET: f32 =
    CORE_FRAME_PAD - CORE_STROKE * 0.4 - WHITE_CARET_H;
/// The baked LED sheet holds one indicator for the upper bay and one for the lower bay.
/// Everything above this texture row belongs to the upper module.
const BRIGHT_LED_SPLIT_Y: u32 = 237;

/// Installed standby cores on the two physical bays of the bright companion board.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct BrightBays {
    pub top: Option<Core>,
    pub bottom: Option<Core>,
}

/// The only non-empty companion-board layouts reachable with the GBA core set
/// (mGBA, gpSP and the optional arqGBA). `bright_tray_variant` maps picker state to this order.
pub const BRIGHT_TRAY_LAYOUTS: [BrightBays; 7] = [
    BrightBays { top: Some(Core::Arqgba), bottom: Some(Core::Gpsp) },
    BrightBays { top: Some(Core::Arqgba), bottom: Some(Core::Mgba) },
    BrightBays { top: Some(Core::Mgba), bottom: Some(Core::Gpsp) },
    BrightBays { top: None, bottom: Some(Core::Gpsp) },
    BrightBays { top: Some(Core::Arqgba), bottom: None },
    BrightBays { top: Some(Core::Mgba), bottom: None },
    BrightBays { top: None, bottom: Some(Core::Mgba) },
];

fn preferred_bay(core: Core, active: Core) -> usize {
    match core {
        Core::Arqgba => 0,
        Core::Gpsp => 1,
        // mGBA normally lives on the main board. If it becomes a standby after a
        // promotion, it takes the bay that the active core vacated.
        _ => {
            if active == Core::Arqgba {
                0
            } else {
                1
            }
        }
    }
}

/// Assign the picker's installed standby cores to the two physical bays.
///
/// arqGBA keeps its photographed upper bay and gpSP its lower bay. The outgoing mGBA
/// fills the bay vacated by the active core, so after promoting arqGBA the companion
/// board reads "mGBA (top), gpSP (bottom)" and after promoting gpSP it reads
/// "arqGBA (top), mGBA (bottom)".
pub fn bright_bays(active: Core, standby: &[Core]) -> BrightBays {
    let mut bays: [Option<Core>; 2] = [None, None];
    // Place the two fixed-position modules first; mGBA is only a fallback standby.
    for &core in standby.iter().filter(|core| matches!(core, Core::Arqgba | Core::Gpsp)) {
        let bay = preferred_bay(core, active);
        if bays[bay].is_none() {
            bays[bay] = Some(core);
        } else if bays[1 - bay].is_none() {
            bays[1 - bay] = Some(core);
        }
    }
    for &core in standby.iter().filter(|core| !matches!(core, Core::Arqgba | Core::Gpsp)) {
        let bay = preferred_bay(core, active);
        let bay = if bays[bay].is_none() {
            bay
        } else if bays[1 - bay].is_none() {
            1 - bay
        } else {
            continue;
        };
        bays[bay] = Some(core);
    }
    BrightBays { top: bays[0], bottom: bays[1] }
}

/// Texture index into `bright_extension_face_variants()` for this picker state.
/// `None` means there is no standby module, so the companion board is not drawn.
pub fn bright_tray_variant(active: Core, standby: &[Core]) -> Option<usize> {
    let bays = bright_bays(active, standby);
    if bays.top.is_none() && bays.bottom.is_none() {
        return None;
    }
    BRIGHT_TRAY_LAYOUTS.iter().position(|layout| *layout == bays)
}

/// Size of the raw upstream `assets/chip.png` / `assets/socket.png` sprites.
pub const CHIP_W: f32 = 59.0;
pub const CHIP_H: f32 = 41.0;
pub const SOCKET_W: f32 = 64.0;
pub const SOCKET_H: f32 = 46.0;
/// Native sprite dimensions carried by `core_blank_chip_faces[Gba]`.
pub const EMPTY_BAY_W: u32 = 64;
pub const EMPTY_BAY_H: u32 = 46;

/// Screen-space chip centres on the baseline 720×480 canvas.
pub const U1_CENTER_X: f32 = 361.0;
pub const U1_CENTER_Y: f32 = 265.66;
pub const U2_CENTER_X: f32 = 469.0;
pub const U2_CENTER_Y: f32 = 265.66;
pub const EXPANSION_CENTER_X: f32 = 625.0;
pub const BAY_CENTERS_Y: [f32; 2] = [218.0, 276.0];
/// A focused standby module lifts by this many logical pixels.
pub const STANDBY_LIFT: f32 = 2.4;
/// Resting brightness of an unfocused installed standby core.
pub const STANDBY_REST_ALPHA: f32 = 0.86;

/// Exact ink colours from upstream `crates/slot-ui/src/board.rs`.
pub const CHIP_INK: [u8; 3] = [0xf2, 0xf2, 0xf2];
pub const SOCKET_INK: [u8; 3] = [0xee, 0xf5, 0xe6];
pub const MARK_INK: [u8; 3] = [0xbd, 0xbd, 0xbd];

/// Offset applied to the whole board+sidecar composition so it fits 640-wide
/// panels and stays vertically centred on taller square panels.
pub fn offset() -> (f32, f32) {
    let w = crate::out_w() as f32;
    let h = crate::out_h() as f32;
    let dx = if w >= 720.0 {
        (w - 720.0) * 0.5
    } else {
        // visible composition spans x=170..693.5 on the baseline; centre it on narrower canvases
        (w - (693.5 - 170.0)) * 0.5 - 170.0
    };
    let dy = if h > 480.0 { (h - 480.0) * 0.5 } else { 0.0 };
    (dx, dy)
}

fn decode_asset(bytes: &[u8]) -> CartFace {
    let (rgba, w, h) = art::decode_bytes(bytes).expect("embedded GBA picker asset must decode");
    CartFace { rgba, w, h }
}

fn over_pixel(dst: &mut [u8], sr: u8, sg: u8, sb: u8, sa: f32) {
    let a = sa.clamp(0.0, 1.0);
    if a <= 0.0 {
        return;
    }
    let d_a = dst[3] as f32 / 255.0;
    let out_a = a + d_a * (1.0 - a);
    if out_a <= 0.0 {
        return;
    }
    let src = [sr as f32 / 255.0, sg as f32 / 255.0, sb as f32 / 255.0];
    for k in 0..3 {
        let d = dst[k] as f32 / 255.0;
        let out = (src[k] * a + d * d_a * (1.0 - a)) / out_a;
        dst[k] = (out.clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    dst[3] = (out_a.clamp(0.0, 1.0) * 255.0).round() as u8;
}

fn blend_ink_pixel(dst: &mut [u8], mask: u8, colour: [u8; 3], strength: f32) {
    if mask == 0 {
        return;
    }
    over_pixel(
        dst,
        colour[0],
        colour[1],
        colour[2],
        mask as f32 / 255.0 * strength,
    );
}

/// Draw a single-line label with the embedded Slot face, preserving case (mGBA, gpSP…).
fn ink_label(
    face: &mut CartFace,
    label: &str,
    start_px: f32,
    min_px: f32,
    max_w: f32,
    colour: [u8; 3],
    strength: f32,
) {
    let Some(font) = text::label_font() else {
        return;
    };
    let mut px = start_px;
    let mut tracking = text::tracking(px);
    while px > min_px && text::line_width(font, label, px, tracking) > max_w {
        px -= 0.2;
        tracking = text::tracking(px);
    }
    let layout = text::Layout {
        lines: vec![label.to_string()],
        px,
        tracking,
    };
    let cov = text::coverage(face.w, face.h, &layout);
    for (i, mask) in cov.into_iter().enumerate() {
        blend_ink_pixel(&mut face.rgba[i * 4..i * 4 + 4], mask, colour, strength);
    }
}

/// Small lit link lamp on the fixed cloud-sync chip (decorative hardware LED, not text).
fn paint_sync_lamp(face: &mut CartFace) {
    // upstream chip.png is 59×41; lamp sits inside the navy body top-right, like the approved mockup
    let cx = 51.9_f32;
    let cy = 8.1_f32;
    for y in 0..face.h {
        for x in 0..face.w {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            let d = (dx * dx + dy * dy).sqrt();
            let at = ((y * face.w + x) * 4) as usize;
            if d <= 3.25 {
                let t = (1.0 - d / 3.25).clamp(0.0, 1.0);
                let dst = &mut face.rgba[at..at + 4];
                over_pixel(dst, 96, 240, 184, t * t * 0.50);
            }
            if d <= 1.18 {
                let dst = &mut face.rgba[at..at + 4];
                over_pixel(dst, 22, 86, 64, 0.92);
                if d <= 0.98 {
                    over_pixel(dst, 120, 248, 188, 0.98);
                }
                if (dx + 0.25).powi(2) + (dy + 0.30).powi(2) <= 0.20_f32.powi(2) {
                    over_pixel(dst, 236, 255, 239, 0.88);
                }
            }
        }
    }
}

/// Raw upstream chip + neutral `CHIP_INK` label; used for U1 and extension standby modules.
pub fn core_chip_face(core: Core) -> CartFace {
    let mut face = decode_asset(CHIP_PNG);
    ink_label(&mut face, core.chip_text(), 15.6, 7.0, 45.5, CHIP_INK, 1.0);
    face
}

/// Fixed soldered-down cloud-sync module at red-box-2 (old gpSP seat), styled as upstream chip.png.
pub fn sync_chip_face(label: &str) -> CartFace {
    let mut face = decode_asset(CHIP_PNG);
    ink_label(&mut face, label, 15.4, 6.2, 45.0, CHIP_INK, 1.0);
    paint_sync_lamp(&mut face);
    face
}

/// Empty standby bay: the real upstream outline socket + neutral `SOCKET_INK` text.
pub fn empty_bay_face(label: &str) -> CartFace {
    let mut face = decode_asset(SOCKET_PNG);
    ink_label(&mut face, label, 14.2, 6.5, 44.0, SOCKET_INK, 0.88);
    face
}

/// Baked expansion board: smoked navy frame around the weathered emerald companion PCB.
pub fn extension_face() -> CartFace {
    decode_asset(EXTENSION_PNG)
}

/// Bright-emerald GBA companion board with its LED positions left dark/transparent (off state).
pub fn bright_extension_face_unlit() -> CartFace {
    decode_asset(BRIGHT_EXTENSION_PNG)
}

fn light_mint_leds(face: &mut CartFace, leds: &[u8]) {
    let lit = decode_asset(leds);
    debug_assert_eq!((face.w, face.h), (lit.w, lit.h));
    for (dst, src) in face.rgba.chunks_exact_mut(4).zip(lit.rgba.chunks_exact(4)) {
        let alpha = src[3] as f32 / 255.0;
        if alpha > 0.0 {
            over_pixel(dst, src[0], src[1], src[2], alpha);
        }
    }
}

/// Re-dye only the photographed smoky cartridge interior (rim, walls, screw boss and lower rails)
/// with the same assigned plastic colour as the closed shelf shell / opened front lid. PCB solder
/// mask, chips, pins and silkscreen are outside the baked mask and remain untouched.
fn tint_photographic_shell(face: &mut CartFace, colour: [u8; 3], mask_png: &[u8]) {
    let mask = decode_asset(mask_png);
    debug_assert_eq!((face.w, face.h), (mask.w, mask.h));
    for (dst, m) in face.rgba.chunks_exact_mut(4).zip(mask.rgba.chunks_exact(4)) {
        let coverage = m[3] as f32 / 255.0;
        if coverage <= 0.0 || dst[3] == 0 {
            continue;
        }
        let luma =
            (0.2126 * dst[0] as f32 + 0.7152 * dst[1] as f32 + 0.0722 * dst[2] as f32) / 255.0;
        // Same tone curve as `cart.rs` / `picker_shell.rs`, so the opened back and exterior front
        // belong to the same plastic colour under dark cavity shadows and edge highlights.
        let shade = 0.34 + 0.88 * luma;
        for (channel, dye) in dst[..3].iter_mut().zip(colour) {
            let tinted = (dye as f32 * shade).clamp(0.0, 255.0);
            *channel = (*channel as f32 * (1.0 - coverage) + tinted * coverage).round() as u8;
        }
    }
}

/// Bright companion-board face for one physical bay layout. Only occupied bays light their
/// shallow-green standby LED; an uninstalled bay keeps the bare solder-mask plate.
pub fn bright_extension_face_for(bays: BrightBays) -> CartFace {
    let png = match (bays.top, bays.bottom) {
        (Some(Core::Arqgba), Some(Core::Gpsp)) => BRIGHT_EXTENSION_PNG,
        (Some(Core::Arqgba), Some(Core::Mgba)) => BRIGHT_ARM_MGBA_PNG,
        (Some(Core::Mgba), Some(Core::Gpsp)) => BRIGHT_MGBA_GPSP_PNG,
        (None, Some(Core::Gpsp)) => BRIGHT_ONLY_GPSP_PNG,
        (Some(Core::Arqgba), None) => BRIGHT_ONLY_ARQGBA_PNG,
        (Some(Core::Mgba), None) => BRIGHT_ONLY_MGBA_TOP_PNG,
        (None, Some(Core::Mgba)) => BRIGHT_ONLY_MGBA_BOTTOM_PNG,
        _ => BRIGHT_EXTENSION_PNG,
    };
    let mut face = decode_asset(png);
    let lit = decode_asset(BRIGHT_EXTENSION_LEDS_PNG);
    debug_assert_eq!((face.w, face.h), (lit.w, lit.h));
    for (index, (dst, src)) in face
        .rgba
        .chunks_exact_mut(4)
        .zip(lit.rgba.chunks_exact(4))
        .enumerate()
    {
        let alpha = src[3] as f32 / 255.0;
        if alpha <= 0.0 {
            continue;
        }
        let row = index as u32 / face.w;
        let occupied = if row < BRIGHT_LED_SPLIT_Y {
            bays.top.is_some()
        } else {
            bays.bottom.is_some()
        };
        if occupied {
            over_pixel(dst, src[0], src[1], src[2], alpha);
        }
    }
    face
}

/// All runtime bright companion-board faces, indexed exactly like [`BRIGHT_TRAY_LAYOUTS`].
pub fn bright_extension_face_variants() -> Vec<CartFace> {
    BRIGHT_TRAY_LAYOUTS
        .iter()
        .copied()
        .map(bright_extension_face_for)
        .collect()
}

/// Runtime GBA companion board: baked solder-mask/PCB detail plus shallow-green illuminated LEDs.
/// This is the approved full three-core default (arqGBA upper, gpSP lower).
pub fn bright_extension_face() -> CartFace {
    bright_extension_face_for(BrightBays {
        top: Some(Core::Arqgba),
        bottom: Some(Core::Gpsp),
    })
}

/// Fully illuminated mounted cloud-save LED layer (native stage-space RGBA, transparent elsewhere).
pub fn cloud_led_solid_face() -> CartFace {
    decode_asset(STAGE_LED_CLOUD_PNG)
}

/// 24 pre-rendered positions of the ice-blue activity packet travelling across the fixed
/// cloud-save lens. Each tiny RGBA face covers `CLOUD_LED_TEX_W × CLOUD_LED_TEX_H` native texels.
pub fn cloud_led_sweep_frames() -> Vec<CartFace> {
    let atlas = decode_asset(STAGE_LED_CLOUD_SWEEP_PNG);
    let fw = CLOUD_LED_TEX_W as usize;
    let fh = CLOUD_LED_TEX_H as usize;
    debug_assert_eq!(atlas.h as usize, fh);
    debug_assert_eq!(atlas.w as usize, fw * CLOUD_LED_SWEEP_FRAMES);
    (0..CLOUD_LED_SWEEP_FRAMES)
        .map(|k| {
            let mut rgba = Vec::with_capacity(fw * fh * 4);
            for y in 0..fh {
                let start = (y * atlas.w as usize + k * fw) * 4;
                rgba.extend_from_slice(&atlas.rgba[start..start + fw * 4]);
            }
            CartFace {
                rgba,
                w: fw as u32,
                h: fh as u32,
            }
        })
        .collect()
}

fn stamp_centered_ink(
    face: &mut CartFace,
    text: &str,
    px: f32,
    centre_x: f32,
    centre_y: f32,
    colour: [u8; 3],
) {
    if text.is_empty() || text::label_font().is_none() {
        return;
    }
    let layout = text::Layout {
        lines: vec![text.to_string()],
        px,
        tracking: text::tracking(px),
    };
    let bw = (px * text.chars().count() as f32 * 0.92 + 12.0)
        .ceil()
        .max(16.0) as u32;
    let bh = (px * 1.6 + 4.0).ceil() as u32;
    let cov = text::coverage(bw, bh, &layout);
    let ox = centre_x.round() as i32 - bw as i32 / 2;
    let oy = centre_y.round() as i32 - bh as i32 / 2;
    for y in 0..bh {
        for x in 0..bw {
            let mask = cov[(y * bw + x) as usize];
            if mask == 0 {
                continue;
            }
            let px_out = ox + x as i32;
            let py_out = oy + y as i32;
            if px_out < 0 || py_out < 0 || px_out >= face.w as i32 || py_out >= face.h as i32 {
                continue;
            }
            let at = ((py_out as u32 * face.w + px_out as u32) * 4) as usize;
            blend_ink_pixel(&mut face.rgba[at..at + 4], mask, colour, 1.0);
        }
    }
}

/// Warm green-white capsule silkscreen ink shared with the fixed GBA `LinkSave` wordmark.
pub const CAPSULE_INK: [u8; 3] = [228, 236, 216];

/// Static `LinkSave` wordmark printed inside the bottom white-outlined capsule of the GBA
/// photographic stage. The capsule interior is about 162×33 texels; the face carries only
/// transparent padding around the fitted mixed-case wordmark. The selected game's name is never
/// drawn on the PCB.
pub fn link_save_face() -> CartFace {
    crate::pcb_mark::wordmark_face(180, 40, 152.0, 40.0, 32.0, 20.0, 0.05, CAPSULE_INK)
}

/// Overlay a transparent RGBA face centred on a logical point of a native stage texture.
fn stamp_face_centred(face: &mut CartFace, mark: &CartFace, centre_x: f32, centre_y: f32) {
    let ox = centre_x.round() as i32 - mark.w as i32 / 2;
    let oy = centre_y.round() as i32 - mark.h as i32 / 2;
    for y in 0..mark.h {
        for x in 0..mark.w {
            let si = ((y * mark.w + x) * 4) as usize;
            let sa = mark.rgba[si + 3];
            if sa == 0 {
                continue;
            }
            let px = ox + x as i32;
            let py = oy + y as i32;
            if px < 0 || py < 0 || px >= face.w as i32 || py >= face.h as i32 {
                continue;
            }
            let di = ((py as u32 * face.w + px as u32) * 4) as usize;
            over_pixel(
                &mut face.rgba[di..di + 4],
                mark.rgba[si],
                mark.rgba[si + 1],
                mark.rgba[si + 2],
                sa as f32 / 255.0,
            );
        }
    }
}

/// Runtime opened GBA stage with the active core powered and its shallow-green LED lit.
pub fn stage_face(cart: &Cart) -> CartFace {
    stage_face_for(cart, Core::Mgba)
}

/// Decode a mod-owned `sync-pcb-gba.png` cut-out. The exact 118×106 RGBA canvas is the fixed QFP
/// interior placement [`SYNC_PCB_GBA_X`], [`SYNC_PCB_GBA_Y`] on the 744×418 GBA stage. Pixels with
/// alpha 0 leave core art untouched; non-zero pixels replace the corresponding stage texel.
/// Semi-transparent pixels are allowed for the tinted frosted LED lens. The core still draws its
/// own lit LED layers at the fixed hardware position, independent of this artwork.
pub fn decode_sync_pcb_gba(bytes: &[u8]) -> Option<CartFace> {
    let (rgba, w, h) = art::decode_bytes(bytes)?;
    if (w, h) != (SYNC_PCB_GBA_W, SYNC_PCB_GBA_H) {
        return None;
    }
    Some(CartFace { rgba, w, h })
}

/// Neutral photographed-QFP fallback for a sync plugin without custom chip artwork.
/// It starts from the same 118×106 photographed cloud-save QFP as the built-in route, replaces
/// the baked `云存档` lettering with a clean dark epoxy nameplate, and stamps the plugin's own
/// name there in neutral ink. The same fallback face is reused (scaled) by every photo board.
pub fn fallback_sync_qfp_face(label: &str) -> CartFace {
    let stage = crate::assets::stage_face_or_placeholder(crate::assets::UiAsset::GbaStage);
    let (w, h) = (SYNC_PCB_GBA_W, SYNC_PCB_GBA_H);
    let mut face = CartFace {
        rgba: vec![0; (w * h * 4) as usize],
        w,
        h,
    };
    for y in 0..h {
        let src = (((SYNC_PCB_GBA_Y + y) * stage.w + SYNC_PCB_GBA_X) * 4) as usize;
        let dst = ((y * w) * 4) as usize;
        face.rgba[dst..dst + (w * 4) as usize]
            .copy_from_slice(&stage.rgba[src..src + (w * 4) as usize]);
    }
    // Cover only the large baked `云存档` line. LS-SYNC, the mint cloud mark, revision code,
    // lens and QR mark remain the photographed hardware markings around the new nameplate.
    const PLATE_X: u32 = 4;
    const PLATE_Y: u32 = 32;
    const PLATE_W: u32 = 110;
    const PLATE_H: u32 = 37;
    const RADIUS: f32 = 4.0;
    for y in PLATE_Y..PLATE_Y + PLATE_H {
        for x in PLATE_X..PLATE_X + PLATE_W {
            let cx = if x < PLATE_X + RADIUS as u32 {
                (PLATE_X + RADIUS as u32 - x) as f32
            } else if x >= PLATE_X + PLATE_W - RADIUS as u32 {
                (x + 1 - (PLATE_X + PLATE_W - RADIUS as u32)) as f32
            } else {
                0.0
            };
            let cy = if y < PLATE_Y + RADIUS as u32 {
                (PLATE_Y + RADIUS as u32 - y) as f32
            } else if y >= PLATE_Y + PLATE_H - RADIUS as u32 {
                (y + 1 - (PLATE_Y + PLATE_H - RADIUS as u32)) as f32
            } else {
                0.0
            };
            if cx > 0.0 && cy > 0.0 && cx * cx + cy * cy > RADIUS * RADIUS {
                continue;
            }
            let t = (y - PLATE_Y) as f32 / (PLATE_H - 1) as f32;
            let at = ((y * w + x) * 4) as usize;
            // Epoxy tones sampled from the clean rows around the baked lettering.
            let top = [41.0, 49.0, 62.0];
            let bottom = [27.0, 33.0, 44.0];
            for (channel, (&hi, &lo)) in face.rgba[at..at + 3]
                .iter_mut()
                .zip(top.iter().zip(bottom.iter()))
            {
                *channel = (hi + (lo - hi) * t).round() as u8;
            }
            face.rgba[at + 3] = 255;
        }
    }
    ink_fallback_name(&mut face, label, PLATE_Y, PLATE_H, PLATE_W - 6);
    face
}

/// Fit a possibly long plugin name onto the fallback nameplate: preserve original case, allow up
/// to two lines when there is a word break, and centre the resulting block on the plate itself.
fn ink_fallback_name(face: &mut CartFace, label: &str, plate_y: u32, plate_h: u32, max_w: u32) {
    let Some(font) = text::label_font() else {
        return;
    };
    let max_w = max_w as f32;
    let mut px = 30.0_f32;
    let mut fitted: Option<(f32, Vec<String>)> = None;
    while px >= 8.0 {
        let tracking = text::tracking(px);
        let lines = text::wrap_lines(label, px, max_w);
        let fits_width = !lines.is_empty()
            && lines
                .iter()
                .all(|line| text::line_width(font, line, px, tracking) <= max_w);
        let block_h = text::line_height(px) * lines.len() as f32;
        if fits_width && lines.len() <= 2 && block_h + 2.0 <= plate_h as f32 {
            fitted = Some((px, lines));
            break;
        }
        px -= 0.5;
    }
    let (px, mut lines) = fitted.unwrap_or_else(|| {
        let px = 8.0;
        let all = text::wrap_lines(label, px, max_w);
        let mut lines: Vec<String> = all.into_iter().take(2).collect();
        if lines.len() == 2 {
            lines[1].push('…');
        }
        (px, lines)
    });
    if lines.is_empty() {
        return;
    }
    if lines.len() == 1 {
        lines[0] = lines[0].trim().to_string();
    }
    let layout = text::Layout {
        lines,
        px,
        tracking: text::tracking(px),
    };
    let (w, h) = (face.w, face.h);
    let coverage = text::coverage(w, h, &layout);
    let dy = ((plate_y as f32 + plate_h as f32 / 2.0) - h as f32 / 2.0).round() as i32;
    for y in 0..h {
        let src_y = y as i32 - dy;
        if src_y < 0 || src_y >= h as i32 {
            continue;
        }
        for x in 0..w {
            let mask = coverage[(src_y as u32 * w + x) as usize];
            let at = ((y * w + x) * 4) as usize;
            blend_ink_pixel(&mut face.rgba[at..at + 4], mask, CHIP_INK, 1.0);
        }
    }
}

/// Pick the mod-supplied QFP cut-out, or stamp the plugin name when it ships no usable artwork.
pub(crate) fn resolve_sync_qfp(
    skin_png: Option<&[u8]>,
    fallback_label: Option<&str>,
) -> Option<CartFace> {
    if let Some(skin) = skin_png.and_then(decode_sync_pcb_gba) {
        return Some(skin);
    }
    let label = fallback_label?.trim();
    (!label.is_empty()).then(|| fallback_sync_qfp_face(label))
}

fn apply_sync_pcb_gba(face: &mut CartFace, skin: &CartFace) {
    debug_assert_eq!((face.w, face.h), (744, 418));
    debug_assert_eq!((skin.w, skin.h), (SYNC_PCB_GBA_W, SYNC_PCB_GBA_H));
    overlay_sync_qfp(
        face,
        skin,
        SYNC_PCB_GBA_X,
        SYNC_PCB_GBA_Y,
        SYNC_PCB_GBA_W,
        SYNC_PCB_GBA_H,
    );
}

/// Replace a photographed cloud-save QFP's body with one mod-supplied 118×106 cut-out.
/// The GBA stage uses the cut-out at its native size; the other photographic boards reuse
/// the same artwork scaled into their own QFP body rectangle, so one mod asset keeps every
/// cartridge family in sync without per-platform copies. Alpha-zero pixels leave the baked
/// board untouched and semi-transparent lens pixels keep their authored opacity.
pub(crate) fn overlay_sync_qfp(
    face: &mut CartFace,
    skin: &CartFace,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
) {
    if w == 0 || h == 0 || x >= face.w || y >= face.h {
        return;
    }
    let resized;
    let src = if (w, h) == (skin.w, skin.h) {
        &skin.rgba
    } else {
        resized = art::stretch_rgba(&skin.rgba, skin.w, skin.h, w, h);
        &resized
    };
    for sy in 0..h.min(face.h - y) {
        for sx in 0..w.min(face.w - x) {
            let si = ((sy * w + sx) * 4) as usize;
            if src[si + 3] == 0 {
                continue;
            }
            let di = (((y + sy) * face.w + x + sx) * 4) as usize;
            face.rgba[di..di + 4].copy_from_slice(&src[si..si + 4]);
        }
    }
}

/// Width-aware active-core label size for the photographed U1 QFP (119 texels of dark epoxy).
/// mGBA and gpSP keep their approved 32 px restamp; the longer arqGBA name shrinks just enough
/// to stay inside the package instead of running under the new white selection brackets.
fn fitted_active_core_px(label: &str) -> f32 {
    const START_PX: f32 = 32.0;
    const MIN_PX: f32 = 22.0;
    const MAX_W: f32 = 116.0;
    let Some(font) = text::label_font() else {
        return START_PX;
    };
    let mut px = START_PX;
    while px > MIN_PX
        && text::line_width(font, label, px, text::tracking(px)) > MAX_W
    {
        px -= 0.5;
    }
    px
}

/// Artwork-only GBA stage: the active-core LED window is transparent until runtime lights it;
/// the fixed cloud-save lens carries its unlit frosted glass colour, with labels baked on top.
pub fn stage_face_unlit(_cart: &Cart, active: Core) -> CartFace {
    let mut face = crate::assets::stage_face_or_placeholder(crate::assets::UiAsset::GbaStage);
    let label_px = fitted_active_core_px(active.chip_text());
    stamp_centered_ink(
        &mut face,
        active.chip_text(),
        label_px,
        209.5,
        171.0,
        [178, 182, 191],
    );
    let mark = link_save_face();
    stamp_face_centred(&mut face, &mark, 302.5, 299.5);
    face
}

/// Runtime photographic stage with the active/running GBA-family core rendered inside the retained
/// left QFP and the shallow-green hardware LEDs illuminated.
pub fn stage_face_for(cart: &Cart, active: Core) -> CartFace {
    stage_face_for_mod(cart, active, None)
}

/// Runtime photographic stage with optional artwork supplied by the active sync mod. `skin_png`
/// is that mod's `sync-pcb-gba.png` bytes; absent, malformed or wrong-sized artwork leaves the
/// built-in LS-SYNC QFP finish in place. Active-core stamping, the fixed `LinkSave` capsule
/// wordmark, interior shell dye and the lit core LED are applied identically whether or not a mod
/// skin was accepted.
pub fn stage_face_for_mod(cart: &Cart, active: Core, skin_png: Option<&[u8]>) -> CartFace {
    stage_face_for_sync(cart, active, skin_png, None)
}

/// Like [`stage_face_for_mod`], but a plugin without usable artwork falls back to its name on a
/// clean QFP nameplate instead of the baked generic `云存档` face.
pub fn stage_face_for_sync(
    cart: &Cart,
    active: Core,
    skin_png: Option<&[u8]>,
    fallback_label: Option<&str>,
) -> CartFace {
    let mut face = stage_face_unlit(cart, active);
    if let Some(skin) = resolve_sync_qfp(skin_png, fallback_label) {
        apply_sync_pcb_gba(&mut face, &skin);
    }
    tint_photographic_shell(
        &mut face,
        crate::shell::shell_for(cart).colour,
        STAGE_SHELL_MASK_PNG,
    );
    light_mint_leds(&mut face, STAGE_LEDS_PNG);
    face
}
