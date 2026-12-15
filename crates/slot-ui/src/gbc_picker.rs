//! GBC cartridge core-picker artwork — approved fourth-iteration "clean weathered" design.
//!
//! `assets/gbc/stage.png` is baked at 2× logical density from the approved layout:
//! - the **original upstream GBC interior shell** stays untouched around the PCB (grey
//!   weathered plastic, side grip ribs, clips, screw posts and bottom rail);
//! - the PCB is upstream `gb_board.png` in the latest GBA weathered-emerald style,
//!   with the useless top-left MM1134A SOIC8 removed and **all 107 small drilled
//!   vias / edge-row holes filled back to opaque weathered solder mask** (only the
//!   three big original structural screw-post cut-outs remain);
//! - the old square QFP is replaced by the same upstream dark-navy `chip.png` used
//!   by the GBA picker, carrying neutral `CHIP_INK #F2F2F2` `mGBA` and the active
//!   mint outline; `MBC5-5` stays as a functional marking below it;
//! - `CR1616` battery retainer is graphite metal, 64K SRAM / MATCHA / subtitles are
//!   neutral grey engravings, and the footer is the project's `linkslot` wordmark.
//!
//! The mask-ROM game title is **not** baked into the asset: `stage_face` engraves
//! the real selected cart stem at runtime in neutral `MARK_INK #BDBDBD`.
//! GBC currently has only one emulator core (mGBA), so this is a static information
//! card: no standby bays, focus cycling, swap animation or expansion board.

use slot_store::Cart;

use crate::art;
use crate::board;
use crate::cart::CartFace;
use crate::text;

const STAGE_PNG: &[u8] = include_bytes!("../assets/gbc/stage.png");

/// Displayed opened-GBC-card rectangle on the baseline 720×480 canvas. The portrait card sits
/// completely below the opened front shell (which rests at y=20..140), centred between the title
/// and the single bottom hint: 220..500 × 142..443.5. The 560×603 baked texture is drawn at
/// exactly half density, keeping every small neutral inscription crisp on the 720×480 target.
pub const STAGE_X: f32 = 220.0;
pub const STAGE_Y: f32 = 142.0;
pub const STAGE_W: f32 = 280.0;
pub const STAGE_H: f32 = 301.5;

/// Exact upstream neutral ink shared with GBA v4.
pub const MARK_INK: [u8; 3] = crate::gba_picker::MARK_INK;
pub const CHIP_INK: [u8; 3] = crate::gba_picker::CHIP_INK;

/// Runtime ROM title face at 2× density, centred over the right-hand mask ROM's dark body.
pub const TITLE_W: u32 = 110;
pub const TITLE_H: u32 = 56;
pub const TITLE_CENTER_X: u32 = 392;
const TITLE_MAX_W: f32 = 98.0;
const TITLE_BASE_PX: f32 = 20.75; // 12.15 × approved art scale × 0.854 → same engraving size
const TITLE_MIN_PX: f32 = 7.0;

/// Centre composition on narrower 640-wide canvases and taller square panels, exactly like the
/// GBA/GBC picker family. Only one portrait stage is shown; nothing else moves with it.
pub fn offset() -> (f32, f32) {
    let w = crate::out_w() as f32;
    let h = crate::out_h() as f32;
    let dx = if w >= 720.0 {
        (w - 720.0) * 0.5
    } else {
        (w - STAGE_W) * 0.5 - STAGE_X
    };
    let dy = if h > 480.0 { (h - 480.0) * 0.5 } else { 0.0 };
    (dx, dy)
}

/// Y of the bottom hint band for the portrait card. Unlike landscape pickers, GBC places its
/// single-core legend just below the opened card, so it never covers the copper fingers.
pub fn legend_y(stage_y: f32) -> f32 {
    stage_y + STAGE_H + 5.0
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

fn title_centre_y(lines: usize) -> u32 {
    match lines {
        0 | 1 => 371,
        2 => 360,
        _ => 355,
    }
}

/// Dynamic mask-ROM engraving for the selected cart. Uses the existing `board::rom_marking`
/// line splitter (cleaned uppercase stem, up to three lines) but fits the larger title area of
/// the new GBC mask ROM. Pixel sizes are texture pixels at 2× logical density.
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
    let (max_px, max_w) = match lines.len() {
        0 | 1 => (TITLE_BASE_PX, TITLE_MAX_W),
        2 => (19.0, TITLE_MAX_W),
        _ => (16.5, TITLE_MAX_W),
    };
    let mut px = max_px;
    // The approved engraving uses the rounded Slot face without the wide UI tracking. Zero tracking
    // also lets longer game titles keep a larger, more legible engraving size inside the navy body.
    let tracking = 0.0_f32;
    while px > TITLE_MIN_PX {
        let widest = lines
            .iter()
            .map(|line| text::line_width(font, line, px, tracking))
            .fold(0.0_f32, f32::max);
        let block_h = text::line_height(px) * count;
        if widest <= max_w && block_h <= TITLE_H as f32 - 4.0 {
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
    // Very light faux-bold: grow each engraved stroke by half a logical pixel on its four sides.
    // The preview's Slot face has a slightly heavier engraved edge than the runtime subset; this
    // matches its visual weight without baking the title or changing the shared UI font.
    let mut ink = cov.clone();
    let (w, h) = (TITLE_W as i32, TITLE_H as i32);
    for y in 0..h {
        for x in 0..w {
            let a = cov[(y * w + x) as usize];
            if a == 0 {
                continue;
            }
            for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                let nx = x + dx;
                let ny = y + dy;
                if nx >= 0 && ny >= 0 && nx < w && ny < h {
                    let j = (ny * w + nx) as usize;
                    if ink[j] < a {
                        ink[j] = a;
                    }
                }
            }
        }
    }
    for (i, mask) in ink.into_iter().enumerate() {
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

/// Final runtime face: opened original GBC shell + approved cleaned PCB with all static neutral
/// lettering, plus the real selected game title engraved on the right-hand mask ROM.
pub fn stage_face(cart: &Cart) -> CartFace {
    let mut face = decode_asset(STAGE_PNG);
    crate::picker_shell::tint_plastic(
        &mut face,
        crate::shell::shell_for(cart).colour,
        Some((45, 25, 515, 564)),
    );
    let mark = game_title_face(&cart.stem);
    let lines = board::rom_marking(&cart.stem).len() as u32;
    let ox = TITLE_CENTER_X - TITLE_W / 2;
    let oy = title_centre_y(lines as usize) - TITLE_H / 2;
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
