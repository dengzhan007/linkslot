//! SFC cartridge picker art — new weathered-emerald SFC PCB seated inside the
//! original warm-grey Super Famicom shell, opened to expose its moulded interior.
//!
//! `stage.png` is baked at 2× logical density from the approved linkSlot artwork:
//! original `sfc_cart.png` exterior walls, a deep rear well, four hollow screw
//! bosses, internal guide ribs, top/bottom gussets and foreground retaining
//! latches that overlap the PCB edges. The PCB itself is original linkSlot art in
//! the same hardware language as the GBA upstream remix: weathered dark emerald
//! mask, gold ring vias, large navy mask ROM, CR2032 coin-cell holder, 46 copper
//! fingers and the neutral `linkslot` wordmark.
//!
//! Runtime layers (using the embedded Slot face and upstream neutral inks):
//! - U1: the one active/running core (`snes9x` or optional `supafaust`), raw
//!   upstream dark-navy `chip.png` styling provided by [`crate::gba_picker`];
//! - U2: fixed soldered cloud-sync module, neutral `CHIP_INK #F2F2F2`;
//! - ROM engraving: the real selected cart stem in neutral `MARK_INK #BDBDBD`;
//! - on-demand SFC companion board: graphite frame + weathered emerald PCB,
//!   titled `EXT-CORE · SFC-2`, with installed standby core(s) and reserved
//!   outline `socket.png` bays, never connected to the cartridge.

use slot_store::{Cart, Core};

use crate::art;
use crate::cart::CartFace;
use crate::text;

const STAGE_PNG: &[u8] = include_bytes!("../assets/sfc/stage.png");
const STAGE_SHELL_MASK_PNG: &[u8] = include_bytes!("../assets/sfc/stage_shell_mask.png");
const EXTENSION_PNG: &[u8] = include_bytes!("../assets/sfc/extension.png");
const EXTENSION_SNES9X_PNG: &[u8] = include_bytes!("../assets/sfc/extension_snes9x.png");
const CHIP_SNES9X_PNG: &[u8] = include_bytes!("../assets/sfc/chip_snes9x.png");
const CHIP_SUPAFAUST_PNG: &[u8] = include_bytes!("../assets/sfc/chip_supafaust.png");

/// Baked static SFC scene rectangle on the baseline 720×480 canvas (2× texture).
pub const STAGE_X: f32 = 112.0;
pub const STAGE_Y: f32 = 112.0;
pub const STAGE_W: f32 = 456.0;
pub const STAGE_H: f32 = 276.0;

/// Independent SFC companion board (graphite frame included, not connected).
pub const EXTENSION_X: f32 = 540.0;
pub const EXTENSION_Y: f32 = 136.0;
pub const EXTENSION_W: f32 = 170.0;
pub const EXTENSION_H: f32 = 236.0;

/// Raw upstream module/socket sprites shared with the GBA picker family.
pub const CHIP_W: f32 = 97.0;
pub const CHIP_H: f32 = 78.4;
pub const SOCKET_W: f32 = crate::gba_picker::SOCKET_W;
pub const SOCKET_H: f32 = crate::gba_picker::SOCKET_H;

/// Logical screen-space centres of U1 / U2 / independent SFC companion bays.
pub const U1_CENTER_X: f32 = 270.0;
pub const U1_CENTER_Y: f32 = 242.0;
pub const U2_CENTER_X: f32 = 403.0;
pub const U2_CENTER_Y: f32 = 247.0;
/// Native SFC stage rectangle of the right-hand photographed cloud-save QFP body.
/// The selected sync mod's 118×106 cut-out is scaled into this rectangle.
pub const SYNC_QFP_TEX_X: u32 = 503;
pub const SYNC_QFP_TEX_Y: u32 = 194;
pub const SYNC_QFP_TEX_W: u32 = 155;
pub const SYNC_QFP_TEX_H: u32 = 151;
pub const EXPANSION_CENTER_X: f32 = 623.4;
pub const BAY_CENTERS_Y: [f32; 2] = [206.3, 275.0];
pub const STANDBY_LIFT: f32 = 2.4;
pub const STANDBY_REST_ALPHA: f32 = 0.86;

/// Actual photographed QFP body centre after the 291×235 `chip_*.png` overlay is scaled to
/// `CHIP_W × CHIP_H` at `U1_CENTER_X/Y`. The dark moulded body spans texels x=31..234,
/// y=17..219 inside that overlay, so selection chrome must follow the body, not the image centre.
pub const CORE_CENTER_X: f32 = U1_CENTER_X + (132.5 / 291.0 - 0.5) * CHIP_W;
pub const CORE_CENTER_Y: f32 = U1_CENTER_Y + (118.0 / 235.0 - 0.5) * CHIP_H;
/// Shared GBC white rounded brackets and white caret. The main QFP is larger than GBC's,
/// so its native white bracket texture is scaled uniformly; the companion QFP uses the same
/// footprint as a GBC standby module. No SFC-only mint rim, underglow or caret is generated.
pub const WHITE_FRAME_MAIN_W: f32 = 104.0;
pub const WHITE_FRAME_MAIN_H: f32 =
    WHITE_FRAME_MAIN_W * crate::gbc_picker::CORE_FRAME_H / crate::gbc_picker::CORE_FRAME_W;
pub const WHITE_FRAME_STANDBY_W: f32 = 80.0;
pub const WHITE_FRAME_STANDBY_H: f32 =
    WHITE_FRAME_STANDBY_W * crate::gbc_picker::CORE_FRAME_H / crate::gbc_picker::CORE_FRAME_W;
pub const WHITE_CARET_W: f32 = crate::gbc_picker::CARET_W;
pub const WHITE_CARET_H: f32 = crate::gbc_picker::CARET_H;
/// Rest-space top of the white caret relative to the frame texture's top edge (GBC geometry).
pub const WHITE_CARET_TOP_OFFSET: f32 =
    crate::gbc_picker::CORE_FRAME_PAD - crate::gbc_picker::CORE_STROKE * 0.4 - WHITE_CARET_H;

/// Fixed photographed cloud-save QFP on the opened SFC stage (logical screen space).
pub const SYNC_CHIP_CENTER_X: f32 = 402.0;
pub const SYNC_CHIP_CENTER_Y: f32 = 246.0;
/// SFC cloud-sync chooser camera at full lift: push the landscape board in on its photographed
/// cloud QFP, keep the whole opened shell clear of the bottom hints, and leave the right margin
/// for the selected sync-module tag.
pub const SYNC_VIEW_ZOOM: f32 = 1.28;
pub const SYNC_VIEW_FOCUS_X: f32 = 330.0;
pub const SYNC_VIEW_FOCUS_Y: f32 = 190.0;
pub const SYNC_VIEW_TAG_X: f32 = 618.0;
pub const SYNC_VIEW_TAG_Y: f32 = 198.0;

/// Exact upstream neutral inks, shared with GBA v4.
pub const CHIP_INK: [u8; 3] = crate::gba_picker::CHIP_INK;
pub const SOCKET_INK: [u8; 3] = crate::gba_picker::SOCKET_INK;
pub const MARK_INK: [u8; 3] = crate::gba_picker::MARK_INK;

/// Centre the whole opened cartridge + optional companion composition on narrow
/// 640-wide canvases, and centre vertically on taller square panels.
pub fn offset() -> (f32, f32) {
    let w = crate::out_w() as f32;
    let h = crate::out_h() as f32;
    let dx = if w >= 720.0 {
        (w - 720.0) * 0.5
    } else {
        // visible composition spans x=132..693.5 on the baseline
        (w - (693.5 - 132.0)) * 0.5 - 132.0
    };
    let dy = if h > 480.0 { (h - 480.0) * 0.5 } else { 0.0 };
    (dx, dy)
}

fn decode_asset(bytes: &[u8]) -> CartFace {
    let (rgba, w, h) = art::decode_bytes(bytes).expect("embedded SFC picker asset must decode");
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

/// Opened-cartridge SFC companion PCB with static neutral inscriptions baked in.
pub fn extension_face() -> CartFace {
    decode_asset(EXTENSION_PNG)
}

/// Companion plate carrying the outgoing bundled `snes9x` module after supafaust is promoted.
pub fn extension_face_for_snes9x() -> CartFace {
    decode_asset(EXTENSION_SNES9X_PNG)
}

/// Dynamic ROM engraving: the selected SFC cart stem in neutral MARK_INK grey.
///
/// Coordinates are texture pixels at 2× logical density. The face is centred on
/// the big navy mask ROM's title area, above the baked `SFC GAME ROM · 48M` caption.
pub fn rom_title_face(stem: &str) -> CartFace {
    const W: u32 = 148;
    const H: u32 = 36;
    const MAX_PX: f32 = 19.0;
    const MIN_PX: f32 = 10.0;
    const MAX_W: f32 = 138.0;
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
    let layout = text::fit(font, &title, MAX_W, 1, MAX_PX, MIN_PX);
    let cov = text::coverage(W, H, &layout);
    for (i, a) in cov.into_iter().enumerate() {
        if a > 0 {
            // warm photographic silkscreen used by the approved SFC capsule
            face.rgba[i * 4..i * 4 + 4].copy_from_slice(&[242, 234, 209, a]);
        }
    }
    face
}

/// Final runtime face for the SFC picker background: the original shell, rear well, foreground
/// bosses and clips are recoloured from `shell_for(cart)`, while the photographic PCB, its
/// neutral lettering and the actual game title remain untouched.
pub fn stage_face(cart: &Cart) -> CartFace {
    stage_face_for_mod(cart, None)
}

/// Photographic SFC stage with an optional mod-supplied cloud-save QFP cut-out.
pub fn stage_face_for_mod(cart: &Cart, skin_png: Option<&[u8]>) -> CartFace {
    stage_face_for_sync(cart, skin_png, None)
}

/// Photographic SFC stage with optional mod artwork, or the plugin name when it has none.
pub fn stage_face_for_sync(
    cart: &Cart,
    skin_png: Option<&[u8]>,
    fallback_label: Option<&str>,
) -> CartFace {
    let mut face = decode_asset(STAGE_PNG);
    let mark = rom_title_face(&cart.stem);
    // Texture-local top-left of the warm SFC capsule title, at 2× logical density.
    // Capsule centre is screen (341,314) → stage-local (458,404).
    const OX: u32 = 384;
    const OY: u32 = 386;
    for y in 0..mark.h {
        for x in 0..mark.w {
            let si = ((y * mark.w + x) * 4) as usize;
            let sa = mark.rgba[si + 3];
            if sa == 0 {
                continue;
            }
            let px = OX + x;
            let py = OY + y;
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
    crate::picker_shell::tint_photographic_shell(
        &mut face,
        crate::shell::shell_for(cart).colour,
        STAGE_SHELL_MASK_PNG,
    );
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

/// SFC's currently available cores (for tests/documentation): snes9x default and
/// optional supafaust. Both use the same raw upstream chip face as GBA modules.
pub fn core_chip_face(core: Core) -> CartFace {
    match core {
        Core::Snes9x => decode_asset(CHIP_SNES9X_PNG),
        Core::Snes => decode_asset(CHIP_SUPAFAUST_PNG),
        _ => decode_asset(CHIP_SNES9X_PNG),
    }
}

/// Fixed cloud-sync module using the raw upstream chip face and neutral ink.
pub fn sync_chip_face(label: &str) -> CartFace {
    crate::gba_picker::sync_chip_face(label)
}

/// Reserved empty bay using the real upstream outline socket and warm-white ink.
pub fn empty_bay_face(label: &str) -> CartFace {
    crate::gba_picker::empty_bay_face(label)
}
