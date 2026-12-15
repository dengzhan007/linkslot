//! GBC cartridge core-picker artwork — approved fourth-iteration "clean weathered" card,
//! now paired with the shared GBA v4 companion expansion board on the right.
//!
//! `assets/gbc/stage.png` is the opened GBC cartridge at 2× the runtime 260×279.96 portrait
//! card's density (560×603 RGBA):
//! - the **original upstream GBC interior shell** stays untouched around the PCB (grey
//!   weathered plastic, side grip ribs, clips, screw posts and bottom rail);
//! - the PCB is upstream `gb_board.png` in the latest GBA weathered-emerald style,
//!   with the useless top-left MM1134A SOIC8 removed and **all 107 small drilled
//!   vias / edge-row holes filled back to opaque weathered solder mask** (only the
//!   three big original structural screw-post cut-outs remain);
//! - the old square QFP is replaced by a GBA-style navy core seat; `MBC5-5` stays as
//!   a functional marking below it. The active chip itself is **drawn at runtime** with
//!   the exact shared [`core_chip_face`] texture (mGBA by default, or an installed
//!   GBA-family standby promoted by the picker), so every active choice looks right;
//! - `CR1616` battery retainer is graphite metal, 64K SRAM / neutral subtitles and the
//!   footer `linkslot` wordmark are baked in.
//!
//! The mask-ROM game title is **not** baked into the asset: `stage_face` engraves
//! the real selected cart stem at runtime in neutral `MARK_INK #BDBDBD`.
//!
//! The independent expansion board to the right is literally GBA v4's `extension.png`
//! with its baked-in stock labels. Installed gpSP / armGBA cores appear as standby
//! modules on it (neutral `CHIP_INK`), unused bays show the upstream outline socket;
//! the board is never wired to the GBC cartridge. This mirrors the GB v5 picker's shared
//! companion-board model. GBC keeps mGBA as its default core and all existing GBC
//! launch/save/link paths untouched.

use slot_store::Cart;

use crate::art;
use crate::board;
use crate::cart::CartFace;
use crate::text;

const STAGE_PNG: &[u8] = include_bytes!("../assets/gbc/stage.png");

/// Baked opened-card texture dimensions and its screen rectangle on the baseline 720×480.
/// The portrait card sits below the original front lid and to the left of the shared board:
/// GBC card (200..460 × 140..420) + independent extension (484..654 × 158..394).
/// Texture is drawn at half density (2×) so every neutral inscription stays crisp.
pub const TEX_W: f32 = 560.0;
pub const TEX_H: f32 = 603.0;
pub const STAGE_X: f32 = 200.0;
pub const STAGE_Y: f32 = 140.0;
pub const STAGE_W: f32 = 260.0;
pub const STAGE_H: f32 = STAGE_W * TEX_H / TEX_W;

/// Shared GBA v4 expansion board tucked to the right of the GBC card. It is never connected.
pub const EXTENSION_X: f32 = 484.0;
pub const EXTENSION_Y: f32 = 158.0;
pub const EXPANSION_CENTER_X: f32 = EXTENSION_X + EXTENSION_W / 2.0;
/// Bottom hint band for the two-row GBA-family legend; sits just below the portrait card.
pub const LEGEND_Y: f32 = 450.0;

/// Active GBA-style navy module in the GBC card's core seat. Coordinates come from the approved
/// master: native board centre (96, 128.3) plus the 8px transparent stage inset, width59×41.
/// On the 260px-wide runtime card it renders at 46.77×32.5, sharing the raw GBA chip texture.
pub const CORE_W: f32 = STAGE_W * 59.0 / 328.0;
pub const CORE_H: f32 = CORE_W * 41.0 / 59.0;
pub const CORE_CENTER_X: f32 = STAGE_X + STAGE_W * (96.0 + 8.0) / 328.0;
pub const CORE_CENTER_Y: f32 = STAGE_Y + STAGE_H * (128.3 + 8.0) / 353.0;
/// Uniform scale from GBA's native 59×41 selection chrome to the GBC card's active chip seat.
pub const CORE_CHROME_SCALE: f32 = CORE_W / CHIP_W;

/// Exact upstream neutral ink shared with GBA v4.
pub const MARK_INK: [u8; 3] = crate::gba_picker::MARK_INK;
pub const CHIP_INK: [u8; 3] = crate::gba_picker::CHIP_INK;

/// Shared runtime hardware faces: the active/standby modules and the independent companion
/// board are the exact same GBA v4 textures, never GBC-specific recolours.
pub use crate::gba_picker::{core_chip_face, empty_bay_face, extension_face};
pub use crate::gba_picker::{
    BAY_CENTERS_Y, CHIP_H, CHIP_W, EXTENSION_H, EXTENSION_W, STANDBY_LIFT, STANDBY_REST_ALPHA,
};

/// Runtime ROM title face at 2× density, centred over the right-hand mask ROM's dark body.
pub const TITLE_W: u32 = 110;
pub const TITLE_H: u32 = 56;
pub const TITLE_CENTER_X: u32 = 392;
const TITLE_MAX_W: f32 = 98.0;
const TITLE_BASE_PX: f32 = 20.75; // 12.15 × approved art scale × 0.854 → same engraving size
const TITLE_MIN_PX: f32 = 7.0;

/// Centre the whole portrait card + shared expansion-board composition on narrower 640-wide
/// canvases and taller square panels, exactly like the GB/GBA picker family.
pub fn offset() -> (f32, f32) {
    let w = crate::out_w() as f32;
    let h = crate::out_h() as f32;
    let span = (EXTENSION_X + EXTENSION_W) - STAGE_X; // baseline 454 px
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

/// Final runtime face: opened original GBC moulding recoloured from `shell_for(cart)` + approved
/// cleaned PCB with all static neutral lettering, plus the real selected game title engraved on
/// the right-hand mask ROM. The inner PCB rectangle (45..515 × 25..564 in the 560×603 texture)
/// is never recoloured.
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
