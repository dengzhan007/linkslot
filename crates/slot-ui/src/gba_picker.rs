//! GBA core-picker PCB art: the real weathered board from upstream slot, remixed
//! for linkSlot's single active core, fixed cloud-sync chip and independent
//! expansion board.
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
//! on the outline socket, `#BDBDBD` for ROM engraving.  No blue/mint text tint.

use slot_store::{Cart, Core};

use crate::art;
use crate::cart::CartFace;
use crate::text;

const STAGE_PNG: &[u8] = include_bytes!("../assets/gba/stage.png");
const SHELL_PNG: &[u8] = include_bytes!("../assets/gba/shell.png");
const EXTENSION_PNG: &[u8] = include_bytes!("../assets/gba/extension.png");
const CHIP_PNG: &[u8] = include_bytes!("../assets/gba/chip.png");
const SOCKET_PNG: &[u8] = include_bytes!("../assets/gba/socket.png");

/// Logical screen rectangle of the baked main stage at the baseline 720×480 canvas.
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
/// Logical screen rectangle of the independent expansion board (frame included).
pub const EXTENSION_X: f32 = 540.0;
pub const EXTENSION_Y: f32 = 136.0;
pub const EXTENSION_W: f32 = 170.0;
pub const EXTENSION_H: f32 = 236.0;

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

/// Opened GBA cartridge stage: the new upstream PCB sits inside the cart's own translucent shell
/// rim (original upstream interior geometry recoloured from `shell_for(cart)`: rounded shoulders,
/// top centre screw boss, side clips, lower rails), with the actual game title engraved in ROM.
pub fn stage_face(cart: &Cart) -> CartFace {
    let mut face = decode_asset(SHELL_PNG);
    crate::picker_shell::tint_plastic(&mut face, crate::shell::shell_for(cart).colour, None);
    let pcb = decode_asset(STAGE_PNG);
    debug_assert_eq!(face.rgba.len(), pcb.rgba.len());
    for (dst, src) in face.rgba.chunks_exact_mut(4).zip(pcb.rgba.chunks_exact(4)) {
        let alpha = src[3] as f32 / 255.0;
        if alpha > 0.0 {
            over_pixel(dst, src[0], src[1], src[2], alpha);
        }
    }
    let mark = crate::board::rom_marking_face(&cart.stem);
    // Native ROM marking is 71×90 on the 360×212 board; stage.png is baked at 2× logical density.
    const SCALE: u32 = 2;
    // screen (180,150) sits at stage-local (32,18); ROM is local (61,48) inside the board.
    let ox = (32 + 61) * SCALE;
    let oy = (18 + 48) * SCALE;
    for y in 0..mark.h {
        for x in 0..mark.w {
            let si = ((y * mark.w + x) * 4) as usize;
            let sa = mark.rgba[si + 3];
            if sa == 0 {
                continue;
            }
            let (r, g, b) = (mark.rgba[si], mark.rgba[si + 1], mark.rgba[si + 2]);
            for dy in 0..SCALE {
                for dx in 0..SCALE {
                    let px = ox + x * SCALE + dx;
                    let py = oy + y * SCALE + dy;
                    if px >= face.w || py >= face.h {
                        continue;
                    }
                    let di = ((py * face.w + px) * 4) as usize;
                    over_pixel(&mut face.rgba[di..di + 4], r, g, b, sa as f32 / 255.0);
                }
            }
        }
    }
    face
}
