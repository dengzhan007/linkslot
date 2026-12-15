//! GBC cartridge core-picker artwork — approved photographic multi-core board.
//!
//! `assets/gbc/stage.png` is the opened clear-shell GBC cartridge photographed at native
//! 1443×1634 texel density, displayed at 250.8×284 logical pixels on the baseline 720×480
//! canvas:
//! - the real opened polycarbonate shell hugs the emerald solder-mask PCB; the white studio
//!   backdrop has been cut to transparent, and the `MATCHA` silkscreen lettering inside the
//!   pill has been cleaned away so the selected cart stem can be engraved at runtime;
//! - the left QFP is the active core seat (mGBA photographed in place); the right QFP is the
//!   fixed cloud-save co-processor (`LS-SYNC 云存档`), both with their lit mint activity pills;
//! - `stage_shell_mask.png` marks every visible shell pixel (lid, side rims, lower rim) so a
//!   coloured custom shell takes `shell_for(cart).colour`, matching the tinted front lid. An
//!   explicit Clear finish or the neutral default clear plastic keeps the native transparent
//!   grey-white photograph (never a violet cast); a red/blue/green custom shell dyes the plastic
//!   while the PCB keeps its original photo pixels byte-for-byte;
//! - the mask-ROM game title is engraved at runtime by [`stage_face`] in warm silkscreen
//!   `MARK_INK` inside the bottom capsule.
//! - the right QFP (`LS-SYNC 云存档`) is also the cloud-sync focal point. Its photographed
//!   mint lens can be re-lit as a moving ice-blue activity packet for the long-press preview;
//!   [`cloud_led_sweep_frames`] recolours only that lens and its halo, leaving labels, pins,
//!   solder mask and the rest of the stage byte-for-byte photographic.
//!
//! The independent companion board on the right is the approved sage-olive photographed
//! expansion PCB (`extension.png`, 392×856). Its two QFP bays (armGBA upper, gpSP lower) are
//! unpopulated footprints on the base plate; installed standby cores are drawn from their own
//! photo sprites, so an empty bay shows a tinned footprint, a single installed core shows one
//! module, and both installed reproduce the approved board pixel-for-pixel. `core_chip_face`
//! returns the small label patch overlaid on the main board's active QFP so a promoted gpSP or
//! armGBA relabels the photographed chip without changing any frame, pin or lamp pixel.

use slot_store::{Cart, Core, ShellFinish};

use crate::art;
use crate::board;
use crate::cart::CartFace;
use crate::text;

const STAGE_PNG: &[u8] = include_bytes!("../assets/gbc/stage.png");
const STAGE_SHELL_MASK_PNG: &[u8] = include_bytes!("../assets/gbc/stage_shell_mask.png");
const CHIP_LABEL_MGBA_PNG: &[u8] = include_bytes!("../assets/gbc/chip_label_mgba.png");
const CHIP_LABEL_BLANK_PNG: &[u8] = include_bytes!("../assets/gbc/chip_label_blank.png");
const EXTENSION_PNG: &[u8] = include_bytes!("../assets/gbc/extension.png");
const EXT_ARMGBA_PNG: &[u8] = include_bytes!("../assets/gbc/ext_armgba.png");
const EXT_GPSP_PNG: &[u8] = include_bytes!("../assets/gbc/ext_gpsp.png");
const EXT_GPSP_BLANK_PNG: &[u8] = include_bytes!("../assets/gbc/ext_gpsp_blank.png");

/// Baked opened-card texture dimensions and its screen rectangle on the baseline 720×480.
/// Mirrors the approved 720-wide composition: main card 250.8×284 left of the 246px-tall
/// companion board with a 58px gutter.
pub const TEX_W: f32 = 1443.0;
pub const TEX_H: f32 = 1634.0;
pub const STAGE_X: f32 = 149.3;
pub const STAGE_Y: f32 = 116.0;
pub const STAGE_W: f32 = 250.8;
pub const STAGE_H: f32 = STAGE_W * TEX_H / TEX_W;

/// Approved companion expansion board: 392×856 texture displayed 246px tall.
pub const EXTENSION_X: f32 = 458.3;
pub const EXTENSION_Y: f32 = 140.0;
pub const EXTENSION_H: f32 = 246.0;
pub const EXTENSION_W: f32 = EXTENSION_H * 392.0 / 856.0;
pub const EXPANSION_CENTER_X: f32 = EXTENSION_X + EXTENSION_W / 2.0;
/// Bottom hint band for the two-row GBA-family legend; sits just below the portrait card.
pub const LEGEND_Y: f32 = 450.0;

/// Exact warm silkscreen ink sampled from the approved GBC PCB (`MATCHA` capsule).
pub const MARK_INK: [u8; 3] = [239, 231, 212];
/// Neutral chip lettering used for alternate active/standby core labels.
pub const CHIP_INK: [u8; 3] = crate::gba_picker::CHIP_INK;

/// Active QFP body rectangle on the approved board, in texture fractions
/// (measured on the 1443×1634 master photo).
pub const CORE_FX: f32 = 0.1940;
pub const CORE_FY: f32 = 0.4070;
pub const CORE_FW: f32 = 0.2114;
pub const CORE_FH: f32 = 0.2111;

pub const CORE_X: f32 = STAGE_X + STAGE_W * CORE_FX;
pub const CORE_Y: f32 = STAGE_Y + STAGE_H * CORE_FY;
pub const CORE_W: f32 = STAGE_W * CORE_FW;
pub const CORE_H: f32 = STAGE_H * CORE_FH;
pub const CORE_CENTER_X: f32 = CORE_X + CORE_W / 2.0;
pub const CORE_CENTER_Y: f32 = CORE_Y + CORE_H / 2.0;

/// Selection frame geometry, mirroring the approved preview's rounded white corner brackets.
/// The frame wraps the QFP pins: 26% of the body width of breathing room on every side.
pub const CORE_PAD: f32 = CORE_W * 0.26;
pub const CORE_BOX_X: f32 = CORE_X - CORE_PAD;
pub const CORE_BOX_Y: f32 = CORE_Y - CORE_PAD;
pub const CORE_BOX_W: f32 = CORE_W + CORE_PAD * 2.0;
pub const CORE_BOX_H: f32 = CORE_H + CORE_PAD * 2.0;
/// Stroke width of the white bracket stroke (in logical pixels).
pub const CORE_STROKE: f32 = (CORE_W * 0.032).max(1.4);
/// Extra logical margin baked around the bracket texture for its soft shadow.
pub const CORE_FRAME_PAD: f32 = 3.0;
pub const CORE_FRAME_X: f32 = CORE_BOX_X - CORE_FRAME_PAD;
pub const CORE_FRAME_Y: f32 = CORE_BOX_Y - CORE_FRAME_PAD;
pub const CORE_FRAME_W: f32 = CORE_BOX_W + CORE_FRAME_PAD * 2.0;
pub const CORE_FRAME_H: f32 = CORE_BOX_H + CORE_FRAME_PAD * 2.0;
/// Small downward caret above the selected active chip.
pub const CARET_W: f32 = CORE_W * 0.17;
pub const CARET_H: f32 = CORE_W * 0.10;
pub const CARET_X: f32 = CORE_CENTER_X - CARET_W / 2.0;
pub const CARET_Y: f32 = CORE_BOX_Y - CORE_STROKE * 0.4 - CARET_H;

/// Active-core label overlay patch in stage texture pixels (248×112 around the photo label).
/// The photographed mGBA lettering is preserved pixel-for-pixel; alternate cores reuse the
/// cleaned epoxy patch and stamp their own neutral label.
const LABEL_TEX_X: f32 = 296.0;
const LABEL_TEX_Y: f32 = 792.0;
const LABEL_TEX_W: f32 = 248.0;
const LABEL_TEX_H: f32 = 112.0;
pub const CORE_LABEL_W: f32 = STAGE_W * LABEL_TEX_W / TEX_W;
pub const CORE_LABEL_H: f32 = STAGE_H * LABEL_TEX_H / TEX_H;
pub const CORE_LABEL_X: f32 = STAGE_X + STAGE_W * LABEL_TEX_X / TEX_W;
pub const CORE_LABEL_Y: f32 = STAGE_Y + STAGE_H * LABEL_TEX_Y / TEX_H;

/// Companion-board bay geometry in texture pixels (392×856). The module sprites are opaque
/// crops that include their framing olive PCB margin, so drawing them over the clean base
/// reproduces the tuned photo exactly.
pub const EXT_BAY_TEX: [(f32, f32, f32, f32); 2] = [
    (6.0, 108.0, 292.0, 280.0), // upper armGBA bay
    (6.0, 420.0, 284.0, 280.0), // lower gpSP bay
];
/// Visible chip body rectangles (texture pixels) used to centre the standby focus bracket.
pub const EXT_BODY_TEX: [(f32, f32, f32, f32); 2] =
    [(42.0, 138.0, 210.0, 208.0), (43.0, 454.0, 200.0, 202.0)];

/// A focused standby module lifts by this many logical pixels.
pub const STANDBY_LIFT: f32 = 2.4;
/// Resting brightness of an unfocused installed standby core.
pub const STANDBY_REST_ALPHA: f32 = 0.86;

/// Runtime ROM title face at native photo density, centred inside the silkscreen capsule.
pub const TITLE_W: u32 = 284;
pub const TITLE_H: u32 = 72;
pub const TITLE_CENTER_X: u32 = 675;
pub const TITLE_CENTER_Y: u32 = 1305;
const TITLE_MAX_W: f32 = 250.0;
const TITLE_MAX_H: f32 = 58.0;
const TITLE_BASE_PX: f32 = 60.0;
const TITLE_MIN_PX: f32 = 15.0;

/// Centre of the fixed cloud-save QFP on the photographic main card, in native master texels.
/// Used by the Y cloud-sync chooser: the camera pushes in on this chip, the breathing mint
/// reticle orbits it and the selected sync-module tag unfolds into the right-hand margin.
pub const SYNC_CHIP_TEX_CX: f32 = 1034.0;
pub const SYNC_CHIP_TEX_CY: f32 = 857.0;
pub const SYNC_CHIP_CENTER_X: f32 = STAGE_X + STAGE_W * SYNC_CHIP_TEX_CX / TEX_W;
pub const SYNC_CHIP_CENTER_Y: f32 = STAGE_Y + STAGE_H * SYNC_CHIP_TEX_CY / TEX_H;
/// Native stage rectangle occupied by the photographed right-hand cloud-save QFP body.
/// A mod's 118×106 QFP cut-out is scaled into this rectangle so the selected sync
/// service replaces the baked `云存档` face without disturbing its pins or frame.
pub const SYNC_QFP_TEX_X: u32 = 903;
pub const SYNC_QFP_TEX_Y: u32 = 720;
pub const SYNC_QFP_TEX_W: u32 = 264;
pub const SYNC_QFP_TEX_H: u32 = 277;

/// GBC cloud-sync chooser camera at full lift. The portrait card closes in from the regular
/// picker, keeping its whole silhouette above the shared bottom legend and leaving the right
/// margin for the module tag. GBA uses its own 1.17× camera on the landscape board.
pub const SYNC_VIEW_ZOOM: f32 = 1.32;
pub const SYNC_VIEW_FOCUS_X: f32 = 330.0;
pub const SYNC_VIEW_FOCUS_Y: f32 = 205.0;
pub const SYNC_VIEW_TAG_X: f32 = 584.0;
pub const SYNC_VIEW_TAG_Y: f32 = 218.0;

/// Native photo rectangle containing the fixed cloud-save LED and its complete soft halo.
/// Every activity frame is an opaque RGBA patch of this size: pixels outside the LED geometry
/// are copied from the master photo so it lies seamlessly over the moving stage.
pub const CLOUD_LED_TEX_X: u32 = 936;
pub const CLOUD_LED_TEX_Y: u32 = 908;
pub const CLOUD_LED_TEX_W: u32 = 192;
pub const CLOUD_LED_TEX_H: u32 = 104;
pub const CLOUD_LED_SWEEP_FRAMES: usize = 24;

/// Which physical companion-board bay a standby core occupies: armGBA sits in the upper QFP
/// like the approved photo, gpSP and the promoted-core fallback use the lower QFP.
pub fn standby_bay(core: Core) -> usize {
    if core == Core::Armgba {
        0
    } else {
        1
    }
}

/// Screen-space rectangle of a companion-board module sprite placed in `bay` on the baseline.
pub fn extension_bay_rect(bay: usize) -> (f32, f32, f32, f32) {
    let (tx, ty, tw, th) = EXT_BAY_TEX[bay.min(1)];
    let sx = EXTENSION_W / 392.0;
    let sy = EXTENSION_H / 856.0;
    (
        EXTENSION_X + tx * sx,
        EXTENSION_Y + ty * sy,
        tw * sx,
        th * sy,
    )
}

/// Screen-space bracket box around a companion-board module (slightly inset so it frames the
/// QFP pins without spilling off the board).
pub fn extension_bay_box(bay: usize) -> (f32, f32, f32, f32) {
    let (tx, ty, tw, th) = EXT_BODY_TEX[bay.min(1)];
    let sx = EXTENSION_W / 392.0;
    let sy = EXTENSION_H / 856.0;
    let pad_x = tw * 0.16;
    let pad_y = th * 0.16;
    let (tx, ty, tw, th) = (tx - pad_x, ty - pad_y, tw + pad_x * 2.0, th + pad_y * 2.0);
    (
        EXTENSION_X + tx * sx,
        EXTENSION_Y + ty * sy,
        tw * sx,
        th * sy,
    )
}

/// Centre the whole portrait card + companion-board composition on narrower 640-wide
/// canvases and taller square panels, exactly like the GB/GBA picker family.
pub fn offset() -> (f32, f32) {
    let w = crate::out_w() as f32;
    let h = crate::out_h() as f32;
    let span = (EXTENSION_X + EXTENSION_W) - STAGE_X; // baseline 421.6 px
    let dx = if w >= 720.0 {
        (w - 720.0) * 0.5
    } else {
        (w - span) * 0.5 - STAGE_X
    };
    let dy = if h > 480.0 { (h - 480.0) * 0.5 } else { 0.0 };
    (dx, dy)
}

fn decode_asset(bytes: &[u8]) -> CartFace {
    let (rgba, w, h) = art::decode_bytes(bytes).expect("embedded GBC picker asset must decode");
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

/// Dye the opened shell plastic from the cart's actual `shell_for(cart).colour`, preserving
/// the photo's illumination curve but leaving every protected PCB pixel untouched.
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
        // Same lighting law as `picker_shell::tint_plastic`, `cart.rs` and GBA v4's
        // `tint_photographic_shell`: lid, sides and interior back share one plastic colour.
        let shade = 0.34 + 0.88 * luma;
        for (channel, dye) in dst[..3].iter_mut().zip(colour) {
            let tinted = (dye as f32 * shade).clamp(0.0, 255.0);
            *channel = (*channel as f32 * (1.0 - coverage) + tinted * coverage).round() as u8;
        }
    }
}

/// Whether the opened card must keep the photograph's native transparent grey-white polycarbonate.
///
/// The reference GBC is a clear shell: recolouring its neutral highlights with the generic
/// translucent-purple default (`GB_CLEAR_SHELL`) would introduce a false violet cast. Explicit
/// `Clear` choices and the neutral default clear plastic therefore stay as photographed. Solid or
/// glitter custom colours — and genuinely coloured translucent retail shells — still dye the shell.
pub fn uses_native_clear_shell(cart: &Cart) -> bool {
    if let Some(choice) = cart.shell {
        return choice.finish == ShellFinish::Clear;
    }
    let shell = crate::shell::shell_for(cart);
    if shell.finish != crate::shell::Finish::Translucent {
        return false;
    }
    let hi = *shell.colour.iter().max().unwrap_or(&0);
    let lo = *shell.colour.iter().min().unwrap_or(&0);
    // Neutral clear plastic (GB_CLEAR_SHELL / CLEAR); saturated translucent dyes keep tinting.
    hi.saturating_sub(lo) <= 24 && hi >= 96
}

fn title_centre_y(lines: usize) -> u32 {
    match lines {
        0 | 1 => TITLE_CENTER_Y,
        2 => TITLE_CENTER_Y - 2,
        _ => TITLE_CENTER_Y - 4,
    }
}

/// Dynamic silkscreen engraving for the selected cart, inside the bottom capsule.
/// Uses the existing `board::rom_marking` line splitter (cleaned uppercase stem, up to three
/// lines) and fits it into `TITLE_MAX_W × TITLE_MAX_H` native photo texels.
pub fn game_title_face(stem: &str) -> CartFace {
    let mut face = CartFace {
        rgba: vec![0; (TITLE_W * TITLE_H * 4) as usize],
        w: TITLE_W,
        h: TITLE_H,
    };
    let lines = board::rom_marking(stem);
    if lines.is_empty() || lines.iter().all(|line| line.trim().is_empty()) {
        return face;
    }
    let Some(font) = text::label_font() else {
        return face;
    };
    let count = lines.len() as f32;
    let (mut px, max_w, max_h) = match lines.len() {
        0 | 1 => (TITLE_BASE_PX, TITLE_MAX_W, TITLE_MAX_H),
        2 => (TITLE_BASE_PX * 0.72, TITLE_MAX_W, TITLE_MAX_H),
        _ => (TITLE_BASE_PX * 0.60, TITLE_MAX_W, TITLE_MAX_H),
    };
    // Keep the photo's clean sans tracking; zero tracking lets longer stems stay legible.
    let tracking = 0.0_f32;
    while px > TITLE_MIN_PX {
        let widest = lines
            .iter()
            .map(|line| text::line_width(font, line, px, tracking))
            .fold(0.0_f32, f32::max);
        let block_h = text::line_height(px) * count;
        if widest <= max_w && block_h <= max_h {
            break;
        }
        px -= 0.25;
    }
    let layout = text::Layout {
        lines,
        px,
        tracking,
    };
    let cov = text::coverage(TITLE_W, TITLE_H, &layout);
    for (i, mask) in cov.into_iter().enumerate() {
        if mask > 0 {
            face.rgba[i * 4..i * 4 + 4].copy_from_slice(&[
                MARK_INK[0],
                MARK_INK[1],
                MARK_INK[2],
                mask,
            ]);
        }
    }
    face
}

/// Final runtime stage: opened clear-shell GBC picture dyed from `shell_for(cart).colour`,
/// with the real selected game title engraved in the silkscreen capsule. The PCB rectangle
/// (including chips, silkscreen and gold fingers) is never recoloured.
pub fn stage_face(cart: &Cart) -> CartFace {
    stage_face_for_mod(cart, None)
}

/// Photographic GBC stage with an optional mod-supplied cloud-save QFP cut-out.
pub fn stage_face_for_mod(cart: &Cart, skin_png: Option<&[u8]>) -> CartFace {
    stage_face_for_sync(cart, skin_png, None)
}

/// Photographic GBC stage with optional mod artwork, or the plugin name when it has none.
pub fn stage_face_for_sync(
    cart: &Cart,
    skin_png: Option<&[u8]>,
    fallback_label: Option<&str>,
) -> CartFace {
    let mut face = decode_asset(STAGE_PNG);
    if !uses_native_clear_shell(cart) {
        tint_photographic_shell(
            &mut face,
            crate::shell::shell_for(cart).colour,
            STAGE_SHELL_MASK_PNG,
        );
    }
    let mark = game_title_face(&cart.stem);
    let lines = board::rom_marking(&cart.stem).len() as u32;
    let ox = TITLE_CENTER_X as i32 - TITLE_W as i32 / 2;
    let oy = title_centre_y(lines as usize) as i32 - TITLE_H as i32 / 2;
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
    if let Some(skin) = crate::gba_picker::resolve_sync_qfp(skin_png, fallback_label) {
        crate::gba_picker::overlay_sync_qfp(
            &mut face,
            &skin,
            SYNC_QFP_TEX_X,
            SYNC_QFP_TEX_Y,
            SYNC_QFP_TEX_W,
            SYNC_QFP_TEX_H,
        );
    }
    face
}

/// Stamp a centred single-line core label onto a photographic QFP body face.
fn stamp_core_label(face: &mut CartFace, label: &str, max_px: f32, max_w: f32, max_h: f32) {
    let Some(font) = text::label_font() else {
        return;
    };
    let tracking = 0.0_f32;
    let mut px = max_px;
    while px > 10.0 {
        let w = text::line_width(font, label, px, tracking);
        let h = text::line_height(px);
        if w <= max_w && h <= max_h {
            break;
        }
        px -= 0.5;
    }
    let layout = text::Layout {
        lines: vec![label.to_string()],
        px,
        tracking,
    };
    let cov = text::coverage(face.w, face.h, &layout);
    for (i, mask) in cov.into_iter().enumerate() {
        if mask == 0 {
            continue;
        }
        let at = i * 4;
        over_pixel(
            &mut face.rgba[at..at + 4],
            CHIP_INK[0],
            CHIP_INK[1],
            CHIP_INK[2],
            mask as f32 / 255.0,
        );
    }
}

/// Active-core QFP label patch (248×112 stage texels) placed over the main board's left chip.
/// mGBA is the photographed original (so the default picker matches the reference exactly);
/// gpSP / armGBA reuse the cleaned dark epoxy patch and stamp their neutral label.
pub fn core_chip_face(core: Core) -> CartFace {
    if core == Core::Mgba {
        return decode_asset(CHIP_LABEL_MGBA_PNG);
    }
    let mut face = decode_asset(CHIP_LABEL_BLANK_PNG);
    stamp_core_label(&mut face, core.chip_text(), 60.0, 204.0, 92.0);
    face
}

/// Clean companion expansion board with unpopulated QFP footprints in both bays.
pub fn extension_face() -> CartFace {
    decode_asset(EXTENSION_PNG)
}

/// Photo module sprite for one installed standby core on the companion board.
/// armGBA and gpSP are the untouched approved photo crops; the rare promoted mGBA
/// fallback (mGBA sitting on the standby board) stamps its label onto the cleaned module.
pub fn extension_chip_face(core: Core) -> CartFace {
    match core {
        Core::Armgba => decode_asset(EXT_ARMGBA_PNG),
        Core::Gpsp => decode_asset(EXT_GPSP_PNG),
        _ => {
            let mut face = decode_asset(EXT_GPSP_BLANK_PNG);
            stamp_core_label(&mut face, core.chip_text(), 34.0, 150.0, 80.0);
            face
        }
    }
}

/// Twenty-four pre-rendered positions of the ice-blue activity packet crossing the photographed
/// cloud-save lens on the right QFP. Each frame is an opaque `CLOUD_LED_TEX_W × CLOUD_LED_TEX_H`
/// photo patch: only green-lit lens/glow pixels are re-lit; every other pixel is the original
/// master photo, so the patch overlays a moving stage without a visible rectangular boundary.
///
/// Unlike the pixel-art GBA atlas, this preserves the GBC photo's own fine lens shading and
/// halo, lights the slate-blue body with a soft cyan travelling band and fades back into the
/// original lit mint LED as the long-press preview completes.
pub fn cloud_led_sweep_frames() -> Vec<CartFace> {
    let stage = decode_asset(STAGE_PNG);
    let (w, h) = (CLOUD_LED_TEX_W, CLOUD_LED_TEX_H);
    let mut frames = Vec::with_capacity(CLOUD_LED_SWEEP_FRAMES);
    for frame in 0..CLOUD_LED_SWEEP_FRAMES {
        // Runtime indexes these frames linearly by the cosine-eased packet position.
        let progress = frame as f32 / (CLOUD_LED_SWEEP_FRAMES - 1) as f32;
        let band_cx = 971.0 + (1105.0 - 971.0) * progress;
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            let tex_y = CLOUD_LED_TEX_Y + y;
            for x in 0..w {
                let tex_x = CLOUD_LED_TEX_X + x;
                let at = ((tex_y * stage.w + tex_x) * 4) as usize;
                let src = &stage.rgba[at..at + 4];
                let (r, g, b) = (src[0], src[1], src[2]);
                let (ri, gi, bi) = (r as i32, g as i32, b as i32);
                let green_lamp = gi > ri + 10 && gi > bi + 5 && gi > 38;
                if !green_lamp {
                    rgba.extend_from_slice(src);
                    continue;
                }
                let abs_x = tex_x as f32;
                let (red, green, blue) = if gi >= 230 {
                    // Frosted lens body: keep the photo's own horizontal shading, mapped to a
                    // cool inactive slate-blue, then sweep an ice-cyan packet across it.
                    let t = ((r as f32 - 155.0) / 52.0).clamp(0.0, 1.0);
                    let base = [48.0 + 20.0 * t, 77.0 + 34.0 * t, 101.0 + 38.0 * t];
                    let d = (abs_x - band_cx) / 12.5;
                    let band = (-0.5 * d * d).exp();
                    let mix = 0.96 * band;
                    let target = [92.0, 214.0, 255.0];
                    (
                        base[0] + (target[0] - base[0]) * mix,
                        base[1] + (target[1] - base[1]) * mix,
                        base[2] + (target[2] - base[2]) * mix,
                    )
                } else {
                    // Outer phosphor glow: recover its strength from the photo's original
                    // green ramp and rebuild a restrained blue ambient halo plus a moving
                    // brighter bloom around the travelling packet.
                    let q = ((g as f32 - 38.0) / 217.0).clamp(0.0, 1.0);
                    let d = (abs_x - band_cx) / 14.5;
                    let glow_band = (-0.5 * d * d).exp();
                    let ambient = q.powf(1.8) * 0.40;
                    let boost = q.powf(0.8) * glow_band * 0.55;
                    let halo = (ambient + boost).min(1.0);
                    let background = [39.0, 43.0, 43.0];
                    let ice = [68.0, 174.0, 255.0];
                    (
                        background[0] + (ice[0] - background[0]) * halo,
                        background[1] + (ice[1] - background[1]) * halo,
                        background[2] + (ice[2] - background[2]) * halo,
                    )
                };
                rgba.push(red.clamp(0.0, 255.0).round() as u8);
                rgba.push(green.clamp(0.0, 255.0).round() as u8);
                rgba.push(blue.clamp(0.0, 255.0).round() as u8);
                rgba.push(src[3]);
            }
        }
        frames.push(CartFace { rgba, w, h });
    }
    frames
}

/// White rounded corner brackets around the focused chip (transparent centre).
/// Matches the approved mockup's selection chrome: round-capped L brackets with a soft shadow.
pub fn selection_frame_face() -> CartFace {
    let w = 320u32;
    let h = (w as f32 * CORE_FRAME_H / CORE_FRAME_W).round() as u32;
    let l = CORE_BOX_W.min(CORE_BOX_H) * 0.30;
    let r = (l * 0.42).min(CORE_W * 0.055);
    let (x0, y0, x1, y1) = (0.0_f32, 0.0_f32, CORE_BOX_W, CORE_BOX_H);
    let corner = |cx: f32, cy: f32, dx: f32, dy: f32| {
        format!(
            "M {} {} L {} {} Q {} {} {} {} L {} {}",
            cx + dx * l,
            cy,
            cx + dx * r,
            cy,
            cx,
            cy,
            cx,
            cy + dy * r,
            cx,
            cy + dy * l
        )
    };
    let path = [
        corner(x0, y0, 1.0, 1.0),
        corner(x1, y0, -1.0, 1.0),
        corner(x0, y1, 1.0, -1.0),
        corner(x1, y1, -1.0, -1.0),
    ]
    .join(" ");
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{} {} {} {}\" width=\"{}\" height=\"{}\">\
         <path d=\"{}\" fill=\"none\" stroke=\"#000\" stroke-opacity=\".42\" stroke-width=\"{}\" \
           stroke-linecap=\"round\" stroke-linejoin=\"round\" transform=\"translate(0 .7)\"/>\
         <path d=\"{}\" fill=\"none\" stroke=\"#fff\" stroke-opacity=\".97\" stroke-width=\"{}\" \
           stroke-linecap=\"round\" stroke-linejoin=\"round\"/>\
         </svg>",
        -CORE_FRAME_PAD,
        -CORE_FRAME_PAD,
        CORE_FRAME_W,
        CORE_FRAME_H,
        w,
        h,
        path,
        CORE_STROKE + 2.2,
        path,
        CORE_STROKE
    );
    let rgba = art::render_svg(&svg, w, h).unwrap_or_else(|| vec![0; (w * h * 4) as usize]);
    CartFace { rgba, w, h }
}

/// GBC-style white rounded corner brackets rendered for another package shape.
///
/// `box_w` / `box_h` are the logical extents of the white bracket path itself. The same
/// 3 px soft-shadow margin, white ink, round caps/joins, arm length and corner radius
/// language as [`selection_frame_face`] are kept, so wide packages (FC's large DIP) get
/// crisp brackets instead of a distorted portrait texture. The result is rasterised at
/// roughly 3× logical density.
pub fn selection_frame_face_for(box_w: f32, box_h: f32, stroke: f32) -> CartFace {
    const PAD: f32 = 3.0;
    let frame_w = box_w + PAD * 2.0;
    let frame_h = box_h + PAD * 2.0;
    let w = (box_w * 3.0).round().max(16.0) as u32;
    let h = (w as f32 * frame_h / frame_w).round().max(1.0) as u32;
    let l = box_w.min(box_h) * 0.30;
    let r = (l * 0.42).min(stroke * 1.72);
    let (x0, y0, x1, y1) = (0.0_f32, 0.0_f32, box_w, box_h);
    let corner = |cx: f32, cy: f32, dx: f32, dy: f32| {
        format!(
            "M {} {} L {} {} Q {} {} {} {} L {} {}",
            cx + dx * l,
            cy,
            cx + dx * r,
            cy,
            cx,
            cy,
            cx,
            cy + dy * r,
            cx,
            cy + dy * l
        )
    };
    let path = [
        corner(x0, y0, 1.0, 1.0),
        corner(x1, y0, -1.0, 1.0),
        corner(x0, y1, 1.0, -1.0),
        corner(x1, y1, -1.0, -1.0),
    ]
    .join(" ");
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{} {} {} {}\" width=\"{}\" height=\"{}\">\
         <path d=\"{}\" fill=\"none\" stroke=\"#000\" stroke-opacity=\".42\" stroke-width=\"{}\" \
           stroke-linecap=\"round\" stroke-linejoin=\"round\" transform=\"translate(0 .7)\"/>\
         <path d=\"{}\" fill=\"none\" stroke=\"#fff\" stroke-opacity=\".97\" stroke-width=\"{}\" \
           stroke-linecap=\"round\" stroke-linejoin=\"round\"/>\
         </svg>",
        -PAD,
        -PAD,
        frame_w,
        frame_h,
        w,
        h,
        path,
        stroke + 2.2,
        path,
        stroke
    );
    let rgba = art::render_svg(&svg, w, h).unwrap_or_else(|| vec![0; (w * h * 4) as usize]);
    CartFace { rgba, w, h }
}

/// White downward selection caret sitting above the brackets (same ink as the frame).
pub fn selection_caret_face() -> CartFace {
    let w = 40u32;
    let h = (w as f32 * CARET_H / CARET_W).round().max(1.0) as u32;
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {w} {h}\" width=\"{w}\" height=\"{h}\">\
         <polygon points=\"4 3 {bx} 3 {mx} {by}\" fill=\"#000\" fill-opacity=\".38\"/>\
         <polygon points=\"2 1 {bx1} 1 {mx} {by1}\" fill=\"#fff\" fill-opacity=\".98\"/>\
         </svg>",
        w = w,
        h = h,
        bx = w - 4,
        mx = w / 2,
        by = h - 1,
        bx1 = w - 2,
        by1 = h,
    );
    let rgba = art::render_svg(&svg, w, h).unwrap_or_else(|| vec![0; (w * h * 4) as usize]);
    CartFace { rgba, w, h }
}
