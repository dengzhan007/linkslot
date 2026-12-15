//! GB cartridge core-picker artwork — approved v5 warm-smoke opened-cartridge design.
//!
//! `assets/gb/stage.png` is baked from the approved design at 4× the original GB raster
//! resolution (logic density on the 720×480 screen is set by [`STAGE_W`] / [`STAGE_H`]):
//! - thick warm smoky translucent polycarbonate outer casing + real upstream `gb_interior`
//!   inner tray, so the PCB visibly sits *inside* an opened cartridge;
//! - the cleaned, weathered GB board: old top-left parts and middle-left square IC removed,
//!   nearly every tiny drilled via filled with old-green solder mask, leaving only the two
//!   large structural mounting holes (which reveal the moulded shell posts behind);
//! - lower-right original vertical GB package as the ROM nameplate, with the static neutral
//!   `GAME ROM · 32M` subtitle, neutral RUN lamp and `linkslot` wordmark baked in.
//!
//! Dynamic layers are deliberately **not** baked into `stage.png`:
//! - the active GBA-style horizontal core chip is drawn with the exact same
//!   [`core_chip_face`] texture as the GBA v4 picker, scaled to the GB card;
//! - the fixed cloud-sync chip is drawn with the same [`sync_chip_face`] as GBA U2;
//! - the real game title is engraved at runtime by [`stage_face`] in neutral `MARK_INK`;
//! - the independent expansion board reuses the GBA v4 extension and standby modules
//!   unchanged — never a GB-specific sidecar.
//!
//! Upstream GB `board.png` / `interior.png` / `neutral.png` / `chip.png` and GBA `chip.png`
//! are GPL-3.0-or-later artwork by Markus; see `licenses/slot-gb-art-NOTICE.txt`.

use slot_store::Cart;

use crate::art;
use crate::board;
use crate::cart::CartFace;
use crate::text;

const STAGE_PNG: &[u8] = include_bytes!("../assets/gb/stage.png");

/// Baked stage texture dimensions and its screen rectangle on the baseline 720×480 canvas.
/// The warm-smoke opened card sits below the existing portrait front lid (rest y=20..140).
pub const TEX_W: f32 = 1388.0;
pub const TEX_H: f32 = 1500.0;
pub const STAGE_X: f32 = 222.0;
pub const STAGE_Y: f32 = 140.0;
pub const STAGE_W: f32 = 212.0;
pub const STAGE_H: f32 = STAGE_W * TEX_H / TEX_W;
/// The reused GBA expansion board is tucked closer to the narrower GB card so the pair reads as
/// one composition. GBA's own extension stays at its original screen position.
pub const EXTENSION_X: f32 = 458.0;
pub const EXPANSION_CENTER_X: f32 = EXTENSION_X + EXTENSION_W / 2.0; // 543
/// Bottom hint band for the two-row GBA-style legend; sits below the opened portrait card.
pub const LEGEND_Y: f32 = 400.0;

/// Exact GBA v4 / upstream neutral inks.
pub const CHIP_INK: [u8; 3] = crate::gba_picker::CHIP_INK;
pub const SOCKET_INK: [u8; 3] = crate::gba_picker::SOCKET_INK;
pub const MARK_INK: [u8; 3] = crate::gba_picker::MARK_INK;

/// Runtime hardware faces shared verbatim with GBA v4 (the active core is rendered with the
/// same GBA-style chip face and the expansion board is the GBA v4 board itself).
pub use crate::gba_picker::{core_chip_face, empty_bay_face, extension_face, sync_chip_face};
pub use crate::gba_picker::{
    BAY_CENTERS_Y, CHIP_H, CHIP_W, EXTENSION_H, EXTENSION_W, EXTENSION_Y, STANDBY_LIFT,
    STANDBY_REST_ALPHA,
};

/// Screen-space centre and display size of the active GBA-style horizontal core chip in the GB
/// stage. The design seats it at native GB-board coordinate (98, 214), 76×52.8 logical pixels,
/// then shows the portrait card smaller than the landscape GBA board.
pub const CORE_CENTER_X: f32 = STAGE_X + STAGE_W * ((70.0 + 98.0 * 4.0) / TEX_W);
pub const CORE_CENTER_Y: f32 = STAGE_Y + STAGE_H * ((76.0 + 214.0 * 4.0) / TEX_H);
pub const CORE_W: f32 = STAGE_W * (76.0 * 4.0 / TEX_W);
pub const CORE_H: f32 = CORE_W * 41.0 / 59.0;
/// Uniform scale from GBA's native 59×41 selection chrome to this card's active core.
pub const CORE_CHROME_SCALE: f32 = CORE_W / CHIP_W;

/// Screen-space centre and display size of the fixed cloud-sync chip at native board coord
/// (101, 101), 72×50 logical pixels. Same GBA `chip.png` face, neutral `云存档` + green lamp.
pub const SYNC_CENTER_X: f32 = STAGE_X + STAGE_W * ((70.0 + 101.0 * 4.0) / TEX_W);
pub const SYNC_CENTER_Y: f32 = STAGE_Y + STAGE_H * ((76.0 + 101.0 * 4.0) / TEX_H);
pub const SYNC_W: f32 = STAGE_W * (72.0 * 4.0 / TEX_W);
pub const SYNC_H: f32 = SYNC_W * 41.0 / 59.0;

/// Runtime ROM-nameplate texture: title block plus the static subtitle, overlaid on the dark
/// body of the lower-right vertical GB ROM package. Origin is in stage.png texture pixels.
pub const TITLE_W: u32 = 176;
pub const TITLE_H: u32 = 128;
const TITLE_ORIGIN_X: i32 = 856;
const TITLE_ORIGIN_Y: i32 = 865;
const TITLE_BLOCK_H: u32 = 122;
const TITLE_BASE_PX: f32 = 38.0;
const TITLE_MIN_PX: f32 = 15.0;
const TITLE_MAX_W: f32 = 156.0;
const TITLE_MAX_BLOCK_H: f32 = 114.0;
const SUBTITLE_PX: f32 = 18.6;
const SUBTITLE_RGB: [u8; 3] = [150, 150, 150];
const SUBTITLE_ALPHA: f32 = 198.0 / 255.0;

/// Centre the GB composition on narrower 640-wide panels and taller square panels, like GBA v4.
pub fn offset() -> (f32, f32) {
    let w = crate::out_w() as f32;
    let h = crate::out_h() as f32;
    let span = (EXTENSION_X + EXTENSION_W) - STAGE_X; // baseline 538 px from card left to extension right
    let dx = if w >= 720.0 {
        (w - 720.0) * 0.5
    } else {
        (w - span) * 0.5 - STAGE_X
    };
    let dy = if h > 480.0 { (h - 480.0) * 0.5 } else { 0.0 };
    (dx, dy)
}

fn decode_asset(bytes: &[u8]) -> CartFace {
    let (rgba, w, h) = art::decode_bytes(bytes).expect("embedded GB picker asset must decode");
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

/// Dynamic GB ROM nameplate: the real cart stem in neutral `MARK_INK`, plus the approved
/// static `GAME ROM · 32M` subtitle. The engraving uses the rounded Slot label face with zero
/// tracking and auto-shrinks to fit the narrow body of the tall GB package.
pub fn game_title_face(stem: &str) -> CartFace {
    let mut face = CartFace {
        rgba: vec![0; (TITLE_W * TITLE_H * 4) as usize],
        w: TITLE_W,
        h: TITLE_H,
    };
    let Some(font) = text::label_font() else {
        return face;
    };
    let lines = board::rom_marking(stem);
    if !lines.is_empty() && !lines.iter().all(|line| line.trim().is_empty()) {
        let count = lines.len() as f32;
        let mut px = TITLE_BASE_PX;
        let tracking = 0.0_f32;
        while px > TITLE_MIN_PX {
            let widest = lines
                .iter()
                .map(|line| text::line_width(font, line, px, tracking))
                .fold(0.0_f32, f32::max);
            let block_h = text::line_height(px) * count;
            if widest <= TITLE_MAX_W && block_h <= TITLE_MAX_BLOCK_H {
                break;
            }
            px -= 0.25;
        }
        let layout = text::Layout {
            lines,
            px,
            tracking,
        };
        let cov = text::coverage(TITLE_W, TITLE_BLOCK_H, &layout);
        for (i, mask) in cov.into_iter().enumerate() {
            if mask > 0 {
                let at = i * 4;
                face.rgba[at..at + 4].copy_from_slice(&[
                    MARK_INK[0],
                    MARK_INK[1],
                    MARK_INK[2],
                    mask,
                ]);
            }
        }
    }
    // Static subtitle under the title, neutral grey at the approved strength.
    let sub = text::Layout {
        lines: vec!["GAME ROM · 32M".to_string()],
        px: SUBTITLE_PX,
        tracking: 0.0,
    };
    let sub_w = TITLE_W;
    let sub_h = 31_u32;
    let sub_cov = text::coverage(sub_w, sub_h, &sub);
    let sub_y = 93_u32;
    for y in 0..sub_h {
        for x in 0..sub_w {
            let mask = sub_cov[(y * sub_w + x) as usize];
            if mask == 0 || y + sub_y >= TITLE_H {
                continue;
            }
            let at = (((y + sub_y) * TITLE_W + x) * 4) as usize;
            let a = (mask as f32 * SUBTITLE_ALPHA).round().clamp(0.0, 255.0) as u8;
            face.rgba[at..at + 4].copy_from_slice(&[
                SUBTITLE_RGB[0],
                SUBTITLE_RGB[1],
                SUBTITLE_RGB[2],
                a,
            ]);
        }
    }
    face
}

/// Runtime stage: original opened GB moulding recoloured from `shell_for(cart)`, plus the selected
/// game's name engraved on the lower-right vertical GB ROM package. The PCB rectangle
/// (145..1243 × 103..1364 in this 1388×1500 texture) is preserved byte-for-byte.
pub fn stage_face(cart: &Cart) -> CartFace {
    let mut face = decode_asset(STAGE_PNG);
    crate::picker_shell::tint_plastic(
        &mut face,
        crate::shell::shell_for(cart).colour,
        Some((145, 103, 1243, 1364)),
    );
    let mark = game_title_face(&cart.stem);
    for y in 0..mark.h {
        for x in 0..mark.w {
            let si = ((y * mark.w + x) * 4) as usize;
            let sa = mark.rgba[si + 3];
            if sa == 0 {
                continue;
            }
            let px = TITLE_ORIGIN_X + x as i32;
            let py = TITLE_ORIGIN_Y + y as i32;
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
    face
}
