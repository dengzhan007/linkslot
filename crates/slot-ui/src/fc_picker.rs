//! FC (Famicom) core-picker hardware art (v3.4 photographic original-board remix):
//! the original golden opened cartridge shell contains a retouched photograph of the
//! REAL Famicom cartridge PCB — original stepped board, twin large through-hole DIPs,
//! traces, vias, electrolytics, resistor and 60-pin gold edge strip.  The old Mapper DIP
//! is replaced in the original upper-right bay by the exact photographed GBA LS-SYNC
//! cloud-save QFP (same pixels/size, all four silver pin rows).  The whole original PCB
//! is shifted upward as one uninterrupted piece, never stretched or layered.
//!
//! The right large DIP is the ONLY active/running core socket.  The small upper
//! DIP is the fixed soldered-down cloud-sync module.  The independent golden
//! side caddy carries one optional standby FC core; it is never wired to the
//! cartridge.  All lettering uses the upstream neutral inks (`#F2F2F2` chips,
//! `#BDBDBD` ROM, `#EEF5E6` outline socket), never blue/mint type.

use slot_store::{Cart, Core};

use crate::art;
use crate::cart::CartFace;
use crate::text;

const STAGE_PNG: &[u8] = include_bytes!("../assets/fc/stage.png");
const EXTENSION_PNG: &[u8] = include_bytes!("../assets/fc/extension.png");

/// Full 720×480 logical stage at 2× density (the stage is transparent outside the cartridge).
pub const STAGE_X: f32 = 0.0;
pub const STAGE_Y: f32 = 0.0;
pub const STAGE_W: f32 = 720.0;
pub const STAGE_H: f32 = 480.0;
/// Independent bright-emerald photographic FC companion board, never wired to the cartridge.
pub const EXTENSION_X: f32 = 566.0;
pub const EXTENSION_Y: f32 = 160.0;
pub const EXTENSION_W: f32 = 140.0;
pub const EXTENSION_H: f32 = 664.0 / 3.0;

/// Dynamic socket-label textures at 2× logical density.
pub const CORE_LABEL_TEX_W: u32 = 280;
pub const CORE_LABEL_TEX_H: u32 = 64;
pub const SYNC_LABEL_TEX_W: u32 = 220;
pub const SYNC_LABEL_TEX_H: u32 = 48;
pub const ROM_TITLE_TEX_W: u32 = 320;
pub const ROM_TITLE_TEX_H: u32 = 64;

/// Screen-space centres of the three text areas (baseline 720×480 canvas).
pub const ROM_TITLE_CX: f32 = 275.588;
pub const ROM_TITLE_CY: f32 = 276.88;
pub const CORE_LABEL_CX: f32 = 434.014;
pub const CORE_LABEL_CY: f32 = 276.268;
pub const SYNC_LABEL_CX: f32 = 441.240;
pub const SYNC_LABEL_CY: f32 = 227.224;
/// Photographed GBA LS-SYNC QFP centre on the FC stage (baseline 720×480 logical canvas).
pub const CLOUD_QFP_CX: f32 = 441.8333;
pub const CLOUD_QFP_CY: f32 = 213.8333;
/// Mapping of GBA's native photographic LED overlays (744×418 stage-source coordinates) onto
/// the FC stage.  The QFP was pasted from GBA native pixels with this exact affine mapping,
/// so the ice-blue activity packet and lit shallow-green lens cover the FC chip pixel-perfectly.
pub const CLOUD_LED_SRC_X: f32 = 0.537_698_4;
pub const CLOUD_LED_SRC_Y: f32 = 0.538_126_4;
pub const CLOUD_LED_DEST_X: f32 = 174.5972;
pub const CLOUD_LED_DEST_Y: f32 = 122.6209;
pub const CLOUD_LED_DEST_W: f32 = 400.0476;
pub const CLOUD_LED_DEST_H: f32 = 224.9368;
/// Tiny travelling-packet frame origin/size in the same rest logical space.
pub const CLOUD_SWEEP_DEST_X: f32 = 421.9385;
pub const CLOUD_SWEEP_DEST_Y: f32 = 225.4031;
pub const CLOUD_SWEEP_DEST_W: f32 = 41.9405;
pub const CLOUD_SWEEP_DEST_H: f32 = 18.2963;

/// Active core socket (right large DIP) in screen space, used for mint selection cues.
pub const CORE_CX: f32 = 434.014;
pub const CORE_CY: f32 = 283.608;
pub const CORE_HALF_W: f32 = 75.18;
pub const CORE_HALF_H: f32 = 27.28;

/// Optional standby core on the independent extension, drawn with the raw upstream chip sprite.
pub const STANDBY_CX: f32 = 636.0;
pub const STANDBY_CY: f32 = 225.37;
pub const STANDBY_W: f32 = 70.0;
pub const STANDBY_H: f32 = 44.0;
/// Upstream outline socket below it (scaled with the extension artwork).
pub const SOCKET_CX: f32 = 630.443;
pub const SOCKET_CY: f32 = 295.802;
pub const SOCKET_W: f32 = 56.672;
pub const SOCKET_H: f32 = 40.733;
pub const STANDBY_LIFT: f32 = 2.2;
pub const STANDBY_REST_ALPHA: f32 = 0.90;
/// Bespoke thin double-mint rim around the large active DIP (2× density, 162×66 logical).
pub const FOCUS_TEX_W: u32 = 324;
pub const FOCUS_TEX_H: u32 = 132;
pub const FOCUS_W: f32 = 162.0;
pub const FOCUS_H: f32 = 66.0;

pub const CHIP_INK: [u8; 3] = crate::gba_picker::CHIP_INK;
pub const SOCKET_INK: [u8; 3] = crate::gba_picker::SOCKET_INK;
pub const MARK_INK: [u8; 3] = crate::gba_picker::MARK_INK;

pub fn offset() -> (f32, f32) {
    let w = crate::out_w() as f32;
    let h = crate::out_h() as f32;
    let dx = if w >= 720.0 {
        (w - 720.0) * 0.5
    } else {
        (w - 720.0) * 0.5
    };
    let dy = if h > 480.0 { (h - 480.0) * 0.5 } else { 0.0 };
    (dx, dy)
}

fn decode_asset(bytes: &[u8]) -> CartFace {
    let (rgba, w, h) = art::decode_bytes(bytes).expect("embedded FC picker asset must decode");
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

/// Preserve case (fceumm / Nestopia / 云存档) and return a transparent neutral-ink face.
fn ink_face(w: u32, h: u32, label: &str, start_px: f32, min_px: f32, max_w: f32, colour: [u8; 3]) -> CartFace {
    let mut face = CartFace {
        rgba: vec![0; (w * h * 4) as usize],
        w,
        h,
    };
    let Some(font) = text::label_font() else {
        return face;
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
    for (i, a) in text::coverage(w, h, &layout).into_iter().enumerate() {
        if a > 0 {
            face.rgba[i * 4..i * 4 + 4].copy_from_slice(&[colour[0], colour[1], colour[2], a]);
        }
    }
    face
}

/// Dynamic label for the one active/running core in the right large DIP (neutral CHIP_INK).
pub fn core_label_face(core: Core) -> CartFace {
    let label = core.chip_text();
    let px = if label.chars().count() <= 6 { 35.0 } else { 32.0 };
    ink_face(CORE_LABEL_TEX_W, CORE_LABEL_TEX_H, label, px, 22.0, 222.0, CHIP_INK)
}

/// Dynamic network label for the fixed soldered-down cloud-sync DIP; the green link
/// lamp and `CLOUD SYNC · FIXED` caption are baked into the stage.
pub fn sync_label_face(label: &str) -> CartFace {
    ink_face(SYNC_LABEL_TEX_W, SYNC_LABEL_TEX_H, label, 29.0, 12.0, 178.0, CHIP_INK)
}

/// Dynamic game-title engraving for the left ROM DIP, neutral MARK_INK grey.
pub fn rom_title_face(stem: &str) -> CartFace {
    let mut face = CartFace {
        rgba: vec![0; (ROM_TITLE_TEX_W * ROM_TITLE_TEX_H * 4) as usize],
        w: ROM_TITLE_TEX_W,
        h: ROM_TITLE_TEX_H,
    };
    let title = stem.replace(['_', '-'], " ").trim().to_uppercase();
    if title.is_empty() {
        return face;
    }
    let Some(font) = text::label_font() else {
        return face;
    };
    let layout = text::fit(font, &title, 250.0, 1, 34.0, 18.0);
    for (i, a) in text::coverage(ROM_TITLE_TEX_W, ROM_TITLE_TEX_H, &layout).into_iter().enumerate() {
        if a > 0 {
            face.rgba[i * 4..i * 4 + 4].copy_from_slice(&[MARK_INK[0], MARK_INK[1], MARK_INK[2], a]);
        }
    }
    face
}

/// Static baked FC cartridge interior + new PCB, with the selected game's title
/// engraved dynamically on its left ROM DIP.
pub fn stage_face(cart: &Cart) -> CartFace {
    let mut face = decode_asset(STAGE_PNG);
    // The approved FC v3.4 keeps the canonical golden original Famicom shell; the front lid
    // is rendered with the same canonical gold in face_builder, so do not dye this stage separately.
    let mark = rom_title_face(&cart.stem);
    // Stage texture is 2× logical. Centre the title face on the ROM DIP's screen centre.
    let ox = (ROM_TITLE_CX * 2.0 - mark.w as f32 / 2.0).round() as u32;
    let oy = (ROM_TITLE_CY * 2.0 - mark.h as f32 / 2.0).round() as u32;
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

/// Baked independent FC expansion board + golden companion caddy (raw green PCB, no modules).
pub fn extension_face() -> CartFace {
    decode_asset(EXTENSION_PNG)
}

fn rounded_box_distance(px: f32, py: f32, hx: f32, hy: f32, radius: f32) -> f32 {
    let qx = px.abs() - hx + radius;
    let qy = py.abs() - hy + radius;
    (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - radius
}

/// Production version of the approved focused-DIP cue: a tight translucent teal halo ring and a
/// crisp ice/mint inner rim hugging the large navy DIP.  The broad glowing pool is drawn separately
/// behind the labels by `selection_glow_face`; the standby module keeps the existing shared rims.
pub fn highlight_face() -> CartFace {
    let mut face = CartFace {
        rgba: vec![0; (FOCUS_TEX_W * FOCUS_TEX_H * 4) as usize],
        w: FOCUS_TEX_W,
        h: FOCUS_TEX_H,
    };
    for y in 0..FOCUS_TEX_H {
        for x in 0..FOCUS_TEX_W {
            // texture pixels are 2× logical; measure from the face centre in logical units
            let px = (x as f32 + 0.5) / 2.0 - FOCUS_W / 2.0;
            let py = (y as f32 + 0.5) / 2.0 - FOCUS_H / 2.0;
            // outer soft teal rim (about 1.05 logical px wide), hugging the body with 2px breathing room
            let outer = rounded_box_distance(px, py, CORE_HALF_W + 2.0, CORE_HALF_H + 2.0, 5.5).abs();
            let outer_px = outer * 2.0;
            let a_outer = (1.05_f32 - outer + 0.5).clamp(0.0, 1.0);
            // inner ice-mint rim (about 1.25 logical px wide), just outside the navy DIP surface
            let inner = rounded_box_distance(px, py, CORE_HALF_W + 0.7, CORE_HALF_H + 0.7, 4.6).abs();
            let a_inner = (1.25_f32 - inner + 0.25).clamp(0.0, 1.0);
            let at = ((y * FOCUS_TEX_W + x) * 4) as usize;
            if a_outer > 0.0 && outer_px < 4.0 {
                let a = a_outer * (142.0 / 255.0);
                face.rgba[at..at + 4].copy_from_slice(&[111, 234, 194, (a * 255.0).round() as u8]);
            }
            if a_inner > 0.0 {
                let a = a_inner * (242.0 / 255.0);
                face.rgba[at..at + 4].copy_from_slice(&[210, 255, 240, (a * 255.0).round() as u8]);
            }
        }
    }
    face
}
