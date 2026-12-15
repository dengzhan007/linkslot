//! MD (Mega Drive / Genesis) cartridge picker art — original weathered PCB drawn for
//! linkSlot in the same hardware family as the GBA v4 picker.
//!
//! The opened cartridge keeps its own wide charcoal shell: glossy black-grey plastic,
//! side grip ribs, top screw well, bottom grip grooves and moulded retaining clips
//! laid over the PCB edges. Only the PCB inside is the new emerald design.
//!
//! The PCB is an original Mega Drive-style board, not a wide copy of GBA: a large DIP
//! mask ROM, a square navy QFP as the only active-core seat, through-hole radial
//! electrolytic capacitors, matte SOIC glue logic, a metal crystal can, two big
//! unplated mounting holes and 32 wide gold/copper edge fingers. The fixed cloud-sync
//! module is not redrawn: `cloud_gba.png` is the actual photographed cloud-save QFP
//! (LS-SYNC / 云存档 / REV.C / teal cloud mark / silver gull-wing leads) cut straight
//! out of GBA's latest bright-emerald photographic stage, with only its green board
//! background chroma-keyed away.
//!
//! `stage.png` is the shell + main PCB at 3× logical density. The dynamic active-core
//! QFP label and the real game title are painted at runtime with the embedded Slot
//! face and the upstream neutral inks (`CHIP_INK #F2F2F2`, `SOCKET_INK #EEF5E6`,
//! `MARK_INK #BDBDBD`). `chip_base.png` is linkSlot's original QFP artwork;
//! `socket_base.png` is a resized derivative of upstream slot's GPL-3.0-or-later
//! `assets/socket.png`; see `licenses/slot-md-art-NOTICE.txt`.

use slot_store::{Cart, Core};

use crate::art;
use crate::cart::CartFace;
use crate::text;

const STAGE_PNG: &[u8] = include_bytes!("../assets/md/stage.png");
const CHIP_BASE_PNG: &[u8] = include_bytes!("../assets/md/chip_base.png");
const SOCKET_BASE_PNG: &[u8] = include_bytes!("../assets/md/socket_base.png");
const EXTENSION_PNG: &[u8] = include_bytes!("../assets/md/extension.png");
const CLOUD_GBA_PNG: &[u8] = include_bytes!("../assets/md/cloud_gba.png");

/// The baked textures are 3× logical density. The baseline 720-wide picker draws
/// them at 27/32 of that native logical size (9/32 of a texture pixel).
pub const DISPLAY_SCALE: f32 = 27.0 / 32.0;
const TEXELS_TO_SCREEN: f32 = 9.0 / 32.0;

/// Main stage (charcoal shell + new PCB, including soft shadow) on the 720×480 baseline.
pub const STAGE_X: f32 = 144.0;
pub const STAGE_Y: f32 = 99.0;
pub const STAGE_W: f32 = 1536.0 * TEXELS_TO_SCREEN; // 432
pub const STAGE_H: f32 = 1137.0 * TEXELS_TO_SCREEN; // 319.78125
/// When standby cores make the independent sidecar visible, shift the cartridge left
/// so the shell + gap + expansion board are centred together.
pub const COMPANION_STAGE_X: f32 = 71.4375;

/// Independent MD expansion board: raw weathered green PCB, no navy outer frame and
/// no cable / FPC / connector to the cartridge. Texture is 476×716 with a 4px shadow
/// margin around the 468×708 logical board.
pub const EXTENSION_X: f32 = 509.0625;
pub const EXTENSION_Y: f32 = 156.9375;
pub const EXTENSION_W: f32 = 476.0 * TEXELS_TO_SCREEN; // 133.875
pub const EXTENSION_H: f32 = 716.0 * TEXELS_TO_SCREEN; // 201.375
pub const EXPANSION_CENTER_X: f32 = 576.0;
pub const BAY_CENTERS_Y: [f32; 2] = [225.5625, 287.15625];
/// A focused standby module lifts by this many logical screen pixels.
pub const STANDBY_LIFT: f32 = 2.4 * DISPLAY_SCALE;
/// Resting brightness of an unfocused installed standby core.
pub const STANDBY_REST_ALPHA: f32 = 0.86;

/// Dynamic module layout on the opened cartridge at the baseline 720×480 canvas
/// (single-core state: stage at `STAGE_X`, no sidecar).
pub const CORE_W: f32 = 108.0 * DISPLAY_SCALE; // 91.125
pub const CORE_H: f32 = 88.0 * DISPLAY_SCALE; // 74.25
/// The MD cloud-sync module is the actual cloud-save QFP pixels from GBA's current
/// photographed stage (native cutout 168×158), displayed at 84×79 logical pixels.
pub const SYNC_W: f32 = 84.0 * DISPLAY_SCALE; // 70.875
pub const SYNC_H: f32 = 79.0 * DISPLAY_SCALE; // 66.65625
pub const BAY_W: f32 = 88.0 * DISPLAY_SCALE; // 74.25
pub const BAY_H: f32 = 72.0 * DISPLAY_SCALE; // 60.75
pub const SOCKET_DRAW_W: f32 = 252.0 * TEXELS_TO_SCREEN; // 70.875
pub const SOCKET_DRAW_H: f32 = 183.0 * TEXELS_TO_SCREEN; // 51.46875
pub const U1_CENTER_X: f32 = 412.3125;
pub const U1_CENTER_Y: f32 = 228.9375;
pub const U2_CENTER_X: f32 = 500.0625;
pub const U2_CENTER_Y: f32 = 274.5;

/// Shared GBC-style white rounded brackets around the focused MD QFP.
/// The active module is 91.125×74.25 logical including its gull-wing leads; the white
/// bracket path wraps it at 112×92 with the same soft shadow, stroke and corner language
/// as GBC. No MD-only mint outline, underglow or filled caret is generated.
pub const FOCUS_BOX_W: f32 = 112.0;
pub const FOCUS_BOX_H: f32 = 92.0;
pub const FOCUS_STROKE: f32 = 2.0;
pub const FOCUS_W: f32 = 118.0;
pub const FOCUS_H: f32 = 98.0;
pub const FOCUS_TEX_W: u32 = 336;
pub const FOCUS_TEX_H: u32 = 279;
/// Future standby modules are the same QFP at 74.25×60.75; keep the bracket proportions.
pub const STANDBY_FRAME_W: f32 = FOCUS_W * BAY_W / CORE_W;
pub const STANDBY_FRAME_H: f32 = FOCUS_H * BAY_H / CORE_H;
pub const WHITE_CARET_W: f32 = crate::gbc_picker::CARET_W;
pub const WHITE_CARET_H: f32 = crate::gbc_picker::CARET_H;
/// Rest-space top of the white caret relative to the frame texture's top edge (GBC geometry).
pub const WHITE_CARET_TOP_OFFSET: f32 =
    crate::gbc_picker::CORE_FRAME_PAD - crate::gbc_picker::CORE_STROKE * 0.4 - WHITE_CARET_H;

/// MD cloud-sync chooser camera at full lift: close in on the photographed cloud QFP mounted
/// at U2 while keeping the charcoal opened shell clear of the bottom hints and leaving the right
/// margin for the selected sync-module tag.
pub const SYNC_VIEW_ZOOM: f32 = 1.08;
pub const SYNC_VIEW_FOCUS_X: f32 = 395.0;
pub const SYNC_VIEW_FOCUS_Y: f32 = 210.0;
pub const SYNC_VIEW_TAG_X: f32 = 618.0;
pub const SYNC_VIEW_TAG_Y: f32 = 198.0;

/// Bottom command hints sit just below the opened cartridge's charcoal shell.
pub const LEGEND_Y: f32 = 436.0;

/// Exact ink colours shared with the GBA v4 picker (upstream board.rs constants).
pub const CHIP_INK: [u8; 3] = [0xf2, 0xf2, 0xf2];
pub const SOCKET_INK: [u8; 3] = [0xee, 0xf5, 0xe6];
pub const MARK_INK: [u8; 3] = [0xbd, 0xbd, 0xbd];

/// Centre/correct the whole composition on narrow 640 panels and taller square panels.
pub fn offset() -> (f32, f32) {
    let w = crate::out_w() as f32;
    let h = crate::out_h() as f32;
    let dx = (w - 720.0) * 0.5;
    let dy = if h > 480.0 { (h - 480.0) * 0.5 } else { 0.0 };
    (dx, dy)
}

fn decode_asset(bytes: &[u8]) -> CartFace {
    let (rgba, w, h) = art::decode_bytes(bytes).expect("embedded MD picker asset must decode");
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

/// Centred single-line Slot-face label with auto-fit. All MD module textures are 3×
/// density, so the `start_px` values are simply 3× the native logical sizes.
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
        px -= 0.25;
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

/// Original square navy QFP core package with silver gull-wing leads on all four
/// sides and a neutral `CHIP_INK` label. Current MD uses this for GPGX in U1 and
/// for any installed future standby module on the MD expansion board.
pub fn core_chip_face(core: Core) -> CartFace {
    let mut face = decode_asset(CHIP_BASE_PNG);
    ink_label(&mut face, core.chip_text(), 58.8, 21.0, 186.0, CHIP_INK, 1.0);
    face
}

/// Empty reserved bay on the MD expansion board: upstream-style gold-foot outline
/// socket with neutral warm-white text. The fixed cloud-sync chip does NOT use this
/// module: MD reuses `gba_picker::sync_chip_face` directly.
pub fn empty_bay_face(label: &str) -> CartFace {
    let mut face = decode_asset(SOCKET_BASE_PNG);
    ink_label(&mut face, label, 43.5, 19.5, 190.0, SOCKET_INK, 0.88);
    face
}

/// Baked MD-CORE · EXP-2 companion PCB with static neutral headings, gold rings and
/// footer. Dynamic standby modules / reserved bays are painted over it at runtime.
pub fn extension_face() -> CartFace {
    decode_asset(EXTENSION_PNG)
}

/// Fixed cloud-save co-processor: MD directly reuses the photographed GBA cloud-save
/// QFP cutout, with no redraw and no MD-specific label. The asset is generated from
/// `assets/gba/stage.png` by `.planning/md_pcb_design_mockup.py::gba_cloud_cutout`.
pub fn cloud_sync_face() -> CartFace {
    cloud_sync_face_with_skin(None)
}

/// QFP body rectangle inside `cloud_gba.png` (crop origin 412,93 in GBA stage space).
const CLOUD_GBA_SKIN_X: u32 = crate::gba_picker::SYNC_PCB_GBA_X - 412;
const CLOUD_GBA_SKIN_Y: u32 = crate::gba_picker::SYNC_PCB_GBA_Y - 93;

/// MD's photographed cloud-save co-processor with an optional mod-supplied QFP cut-out.
/// `cloud_gba.png` is a native 1:1 crop of the GBA stage, so the same 118×106 artwork
/// drops onto it without any resampling.
pub fn cloud_sync_face_with_skin(skin_png: Option<&[u8]>) -> CartFace {
    cloud_sync_face_with_fallback(skin_png, None)
}

/// MD's cloud-save co-processor with optional mod artwork, or the plugin name when it has none.
pub fn cloud_sync_face_with_fallback(
    skin_png: Option<&[u8]>,
    fallback_label: Option<&str>,
) -> CartFace {
    let mut face = decode_asset(CLOUD_GBA_PNG);
    if let Some(skin) = crate::gba_picker::resolve_sync_qfp(skin_png, fallback_label) {
        crate::gba_picker::overlay_sync_qfp(
            &mut face,
            &skin,
            CLOUD_GBA_SKIN_X,
            CLOUD_GBA_SKIN_Y,
            crate::gba_picker::SYNC_PCB_GBA_W,
            crate::gba_picker::SYNC_PCB_GBA_H,
        );
    }
    face
}

/// GBC-style white rounded corner brackets around the focused MD QFP, rasterised from the
/// shared bracket generator with shapes sized for the MD package instead of stretched GBC art.
pub fn highlight_face() -> CartFace {
    let face = crate::gbc_picker::selection_frame_face_for(FOCUS_BOX_W, FOCUS_BOX_H, FOCUS_STROKE);
    debug_assert_eq!((face.w, face.h), (FOCUS_TEX_W, FOCUS_TEX_H));
    face
}

/// Render the real cart stem into the MD ROM bay: neutral MARK_INK grey centred on
/// the large dark-navy mask ROM, auto-fitted like the GBA engraving.
pub fn rom_title_face(stem: &str) -> CartFace {
    const W: u32 = 384;
    const H: u32 = 228;
    const MIN_PX: f32 = 22.0;
    const START_PX: f32 = 72.0;
    const MAX_W: f32 = 328.0;
    let mut face = CartFace {
        rgba: vec![0; (W * H * 4) as usize],
        w: W,
        h: H,
    };
    let title = stem.replace(['_', '-'], " ").trim().to_uppercase();
    if title.is_empty() {
        return face;
    }
    let Some(font) = text::label_font() else {
        return face;
    };
    let mut px = START_PX;
    let mut tracking = text::tracking(px);
    while px > MIN_PX && text::line_width(font, &title, px, tracking) > MAX_W {
        px -= 0.5;
        tracking = text::tracking(px);
    }
    let layout = text::Layout {
        lines: vec![title],
        px,
        tracking,
    };
    let cov = text::coverage(W, H, &layout);
    for (i, a) in cov.into_iter().enumerate() {
        if a > 0 {
            face.rgba[i * 4..i * 4 + 4].copy_from_slice(&[MARK_INK[0], MARK_INK[1], MARK_INK[2], a]);
        }
    }
    face
}

/// Opened MD cartridge stage: original charcoal shell mouldings around the new PCB,
/// with the actual game's name engraved in the horizontal ROM bay.
pub fn stage_face(cart: &Cart) -> CartFace {
    let mut face = decode_asset(STAGE_PNG);
    crate::picker_shell::tint_plastic(
        &mut face,
        crate::shell::shell_for(cart).colour,
        Some((136, 124, 1398, 1002)),
    );
    // The v2 PCB fills the whole inner rectangle with solder mask and neutral hardware
    // (matte SOIC epoxy, aluminium capacitor tops, crystal can, dark mounting holes).
    // Those are real components and must keep their own colours; only the plastic shell
    // outside the board bounds is dyed with the cart colour above.
    let mark = rom_title_face(&cart.stem);
    // stage.png is 3× density; the new wide DIP ROM bay is centred at texture (522,366).
    const OX: u32 = 330; // 522 - 384/2
    const OY: u32 = 252; // 366 - 228/2
    let ox = OX;
    let oy = OY;
    for y in 0..mark.h {
        for x in 0..mark.w {
            let si = ((y * mark.w + x) * 4) as usize;
            let sa = mark.rgba[si + 3];
            if sa == 0 {
                continue;
            }
            let px = ox + x;
            let py = oy + y;
            if px >= face.w || py >= face.h {
                continue;
            }
            let di = ((py * face.w + px) * 4) as usize;
            over_pixel(
                &mut face.rgba[di..di + 4],
                mark.rgba[si],
                mark.rgba[si + 1],
                mark.rgba[si + 2],
                sa as f32 / 255.0,
            );
        }
    }
    face
}
