//! MD (Mega Drive / Genesis) cartridge picker art — original weathered PCB drawn for
//! linkSlot in the same hardware family as the GBA v4 picker.
//!
//! The opened cartridge keeps its own wide charcoal shell: glossy black-grey plastic,
//! side grip ribs, top screw well, bottom grip grooves and moulded retaining clips
//! laid over the PCB edges. Only the PCB inside is the new emerald design.
//!
//! `stage.png` is the shell + main PCB at 3× logical density. The dynamic active-core
//! module, fixed cloud-sync module and the real game title are painted at runtime with
//! the embedded Slot face and the upstream neutral inks (`CHIP_INK #F2F2F2`,
//! `SOCKET_INK #EEF5E6`, `MARK_INK #BDBDBD`). `chip_base.png` / `sync_base.png` /
//! `socket_base.png` are resized derivatives of upstream slot's GPL-3.0-or-later
//! `assets/chip.png` and `assets/socket.png`; see `licenses/slot-md-art-NOTICE.txt`.
//! Everything else in `assets/md/` is linkSlot's original generated artwork.

use slot_store::{Cart, Core};

use crate::art;
use crate::cart::CartFace;
use crate::text;

const STAGE_PNG: &[u8] = include_bytes!("../assets/md/stage.png");
const CHIP_BASE_PNG: &[u8] = include_bytes!("../assets/md/chip_base.png");
const SYNC_BASE_PNG: &[u8] = include_bytes!("../assets/md/sync_base.png");
const SOCKET_BASE_PNG: &[u8] = include_bytes!("../assets/md/socket_base.png");
const EXTENSION_PNG: &[u8] = include_bytes!("../assets/md/extension.png");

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
pub const CORE_W: f32 = 104.0 * DISPLAY_SCALE; // 87.75
pub const CORE_H: f32 = 72.0 * DISPLAY_SCALE; // 60.75
pub const SYNC_W: f32 = 80.0 * DISPLAY_SCALE; // 67.5
pub const SYNC_H: f32 = 56.0 * DISPLAY_SCALE; // 47.25
pub const BAY_W: f32 = 86.0 * DISPLAY_SCALE; // 72.5625
pub const BAY_H: f32 = 59.8 * DISPLAY_SCALE; // 50.45625
pub const SOCKET_DRAW_W: f32 = 258.0 * TEXELS_TO_SCREEN; // 72.5625
pub const SOCKET_DRAW_H: f32 = 179.0 * TEXELS_TO_SCREEN; // 50.34375
pub const U1_CENTER_X: f32 = 375.1875;
pub const U1_CENTER_Y: f32 = 255.9375;
pub const U2_CENTER_X: f32 = 479.8125;
pub const U2_CENTER_Y: f32 = 242.4375;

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

/// Small green link lamp on the fixed cloud-sync chip. Only this hardware LED is green;
/// the label itself is painted in neutral `CHIP_INK`.
fn paint_sync_lamp(face: &mut CartFace) {
    // sync_base.png is 240×168 (80×56 at 3×); lamp sits top-right inside the navy body.
    let cx = 210.0_f32;
    let cy = 33.0_f32;
    for y in 0..face.h {
        for x in 0..face.w {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            let d = (dx * dx + dy * dy).sqrt();
            let at = ((y * face.w + x) * 4) as usize;
            if d <= 10.1 {
                let t = (1.0 - d / 10.1).clamp(0.0, 1.0);
                let dst = &mut face.rgba[at..at + 4];
                over_pixel(dst, 96, 240, 184, t * t * 0.48);
            }
            if d <= 3.75 {
                let dst = &mut face.rgba[at..at + 4];
                over_pixel(dst, 22, 86, 64, 0.92);
                if d <= 3.15 {
                    over_pixel(dst, 120, 248, 188, 0.98);
                }
                if (dx + 0.8).powi(2) + (dy + 0.9).powi(2) <= 0.65_f32.powi(2) {
                    over_pixel(dst, 236, 255, 239, 0.88);
                }
            }
        }
    }
}

/// Dark-navy MD core module with a neutral `CHIP_INK` label. Current MD uses this
/// for GPGX in U1 and for any installed standby module on the expansion board.
pub fn core_chip_face(core: Core) -> CartFace {
    let mut face = decode_asset(CHIP_BASE_PNG);
    ink_label(&mut face, core.chip_text(), 57.6, 21.0, 249.0, CHIP_INK, 1.0);
    face
}

/// Fixed soldered cloud-sync module: dark-navy package + neutral label + green link LED.
pub fn sync_chip_face(label: &str) -> CartFace {
    let mut face = decode_asset(SYNC_BASE_PNG);
    ink_label(&mut face, label, 49.8, 19.2, 190.0, CHIP_INK, 1.0);
    paint_sync_lamp(&mut face);
    face
}

/// Empty reserved bay on the MD expansion board: upstream-style gold-foot outline
/// socket scaled to the larger MD module footprint with neutral warm-white text.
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

/// Render the real cart stem into the MD ROM bay: neutral MARK_INK grey centred on
/// the large dark-navy mask ROM, auto-fitted like the GBA engraving.
pub fn rom_title_face(stem: &str) -> CartFace {
    const W: u32 = 372;
    const H: u32 = 248;
    const MIN_PX: f32 = 22.0;
    const START_PX: f32 = 73.0;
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
    crate::picker_shell::tint_charcoal_well(
        &mut face,
        crate::shell::shell_for(cart).colour,
        (136, 124, 1398, 1002),
    );
    let mark = rom_title_face(&cart.stem);
    // stage.png is 3× density; blank ROM bay local centre is native (137,165).
    const OX: u32 = 225; // (137-62)*3: left edge of the enlarged ROM bay in stage texture
    const OY: u32 = 366; // (165-43)*3: top edge; 248px-high region centres at native y≈215.3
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
