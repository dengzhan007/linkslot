//! GB cartridge core-picker artwork — approved photographic redesign (v3).
//!
//! `assets/gb/stage.png` is a 1388×1500 RGBA portrait plate: the original warm-smoke thick-wall
//! GB casing surrounds a newly routed pale-sage photographic PCB. The solder mask, dense copper
//! buses and escape fans, gold-ringed vias, fiducials, SMD parts, DMG-LS-01 / REV 5 / VDD / GND
//! silkscreen, `linkslot` wordmark and photographed gold fingers are baked in. The mGBA QFP is
//! upper-left and the fixed LS-SYNC cloud-save QFP is lower-right, both reusing the latest GBC
//! photographic QFP sprites at their native size and appearance. Only these two core devices
//! populate the GB motherboard.
//!
//! Runtime layers are deliberately separate:
//! - [`link_save_face`] prints the fixed `LinkSave` wordmark in warm silkscreen ink inside the
//!   dark-green capsule (a blank capsule is baked into the plate); the cart's game name is never
//!   drawn on the opened PCB;
//! - [`core_chip_face`] overlays the photographed mGBA label or a neutral alternate-core label
//!   without changing any pin, frame or LED pixel;
//! - [`extension_face`] / [`extension_chip_face`] expose the current GBC sage-olive independent
//!   companion board and its `armGBA` / `gpSP` photographic standby modules;
//! - [`selection_frame_face`] geometry is the white rounded bracket and caret used by GBC.
//! - the lower-right `LS-SYNC 云存档` QFP is the cloud-sync focal point. Its photographed mint
//!   lens can be re-lit as a moving ice-blue activity packet during the long-press preview;
//!   [`cloud_led_sweep_frames`] reuses the GBC photographic packet frames aligned to the GB seat.
//!
//! GB keeps its own warm-smoke thick casing and diagonal two-QFP layout. The QFP pixels originate
//! from the project's GBC photographic artwork; see `licenses/slot-gb-art-NOTICE.txt`.

use slot_store::{Cart, Core};

use crate::art;
use crate::cart::CartFace;

const STAGE_PNG: &[u8] = include_bytes!("../assets/gb/stage.png");

/// Native texture dimensions and baseline 720×480 screen rectangle of the opened GB cartridge.
pub const TEX_W: f32 = 1388.0;
pub const TEX_H: f32 = 1500.0;
pub const STAGE_X: f32 = 165.7;
pub const STAGE_Y: f32 = 116.0;
pub const STAGE_W: f32 = 240.0;
pub const STAGE_H: f32 = STAGE_W * TEX_H / TEX_W;

/// Independent sage-olive companion board restored to the right of the GB card. Its plate and
/// module sprites are identical to the latest GBC picker; only the GB composition position differs.
pub const EXTENSION_X: f32 = 443.7;
pub const EXTENSION_Y: f32 = 140.0;
pub const EXTENSION_H: f32 = 246.0;
pub const EXTENSION_W: f32 = EXTENSION_H * 392.0 / 856.0;
pub const EXPANSION_CENTER_X: f32 = EXTENSION_X + EXTENSION_W / 2.0;
/// Bottom band for the two-row legend.
pub const LEGEND_Y: f32 = 447.0;

pub const MARK_INK: [u8; 3] = crate::gbc_picker::MARK_INK;
pub const CHIP_INK: [u8; 3] = crate::gbc_picker::CHIP_INK;

/// Active-core label patch in GB stage texels. Native GBC photo coordinates (296,792) shifted
/// with the photographically identical mGBA QFP by its approved placement (+2,-322).
pub const CORE_LABEL_X: f32 = STAGE_X + STAGE_W * (298.0 / TEX_W);
pub const CORE_LABEL_Y: f32 = STAGE_Y + STAGE_H * (470.0 / TEX_H);
pub const CORE_LABEL_W: f32 = STAGE_W * (248.0 / TEX_W);
pub const CORE_LABEL_H: f32 = STAGE_H * (112.0 / TEX_H);

/// Runtime selection chrome around the photographed upper-left mGBA QFP, in logical pixels.
/// Values are the native GBC bracket/caret geometry shifted with the chip and converted to the
/// GB card's 240 px display width. The app scales the real GBC `selection_frame_face` texture to
/// this rectangle; no GB-specific border is drawn.
pub const CORE_FRAME_X: f32 = STAGE_X + STAGE_W * (185.0 / TEX_W);
pub const CORE_FRAME_Y: f32 = STAGE_Y + STAGE_H * (246.0 / TEX_H);
pub const CORE_FRAME_W: f32 = STAGE_W * (498.0 / TEX_W);
pub const CORE_FRAME_H: f32 = STAGE_H * (538.0 / TEX_H);
pub const CARET_X: f32 = STAGE_X + STAGE_W * (409.0 / TEX_W);
pub const CARET_Y: f32 = STAGE_Y + STAGE_H * (229.0 / TEX_H);
pub const CARET_W: f32 = STAGE_W * (52.0 / TEX_W);
pub const CARET_H: f32 = STAGE_H * (31.0 / TEX_H);

/// One focused standby lifts by this many logical pixels; unfocused installed modules rest at
/// the tuned photographic brightness.
pub const STANDBY_LIFT: f32 = 2.4;
pub const STANDBY_REST_ALPHA: f32 = 0.92;

/// Centre of the fixed cloud-save QFP on the new GB motherboard, in native GB stage texels.
/// The photographed GBC cloud-save QFP was moved by (-48,+18) to the lower-right GB seat.
pub const SYNC_CHIP_TEX_CX: f32 = 986.0;
pub const SYNC_CHIP_TEX_CY: f32 = 875.0;
pub const SYNC_CHIP_CENTER_X: f32 = STAGE_X + STAGE_W * SYNC_CHIP_TEX_CX / TEX_W;
pub const SYNC_CHIP_CENTER_Y: f32 = STAGE_Y + STAGE_H * SYNC_CHIP_TEX_CY / TEX_H;
/// Native stage rectangle of the photographed cloud-save QFP body (same layout as GBC).
/// The selected sync mod's 118×106 QFP cut-out is scaled into this rectangle.
pub const SYNC_QFP_TEX_X: u32 = 855;
pub const SYNC_QFP_TEX_Y: u32 = 738;
pub const SYNC_QFP_TEX_W: u32 = 264;
pub const SYNC_QFP_TEX_H: u32 = 277;

/// GB cloud-sync chooser camera at full lift. The portrait card closes in on the photographed
/// lower-right cloud QFP while keeping its whole silhouette above the shared bottom legend and
/// leaving the right margin for the selected sync-module tag (mirrors GBC's photographic flow).
pub const SYNC_VIEW_ZOOM: f32 = 1.32;
pub const SYNC_VIEW_FOCUS_X: f32 = 330.0;
pub const SYNC_VIEW_FOCUS_Y: f32 = 205.0;
pub const SYNC_VIEW_TAG_X: f32 = 584.0;
pub const SYNC_VIEW_TAG_Y: f32 = 218.0;

/// Native GB stage rectangle containing the fixed cloud-save lens and its complete soft halo.
/// This is the approved GBC LED photo patch at its new GB seat: original GBC texel (936,908)
/// maps to GB texel (888,926), with the same native patch size.
pub const CLOUD_LED_TEX_X: u32 = 888;
pub const CLOUD_LED_TEX_Y: u32 = 926;
pub const CLOUD_LED_TEX_W: u32 = 192;
pub const CLOUD_LED_TEX_H: u32 = 104;
pub const CLOUD_LED_SWEEP_FRAMES: usize = 24;

/// Companion-board bay crops in the 392×856 extension texture (armGBA upper, gpSP lower),
/// matching `crates/slot-ui/assets/gbc/extension.png`.
const EXT_BAY_TEX: [(f32, f32, f32, f32); 2] =
    [(6.0, 108.0, 292.0, 280.0), (6.0, 420.0, 284.0, 280.0)];
/// Visible chip body rectangles (texture pixels) used to centre a standby focus bracket.
const EXT_BODY_TEX: [(f32, f32, f32, f32); 2] =
    [(42.0, 138.0, 210.0, 208.0), (43.0, 454.0, 200.0, 202.0)];

/// Runtime `LinkSave` wordmark face at native photographic density. The GB capsule interior is
/// about 383×49 texels, so the wordmark is height-fitted with slightly wider tracking.
pub const TITLE_W: u32 = 304;
pub const TITLE_H: u32 = 66;
pub const TITLE_CENTER_X: u32 = 590;
pub const TITLE_CENTER_Y: u32 = 1147;
const TITLE_MAX_W: f32 = 272.0;
const TITLE_MAX_H: f32 = 66.0;
const TITLE_BASE_PX: f32 = 54.0;
const TITLE_MIN_PX: f32 = 24.0;

/// Centre the portrait GB card + its independent companion board on narrower 640-wide canvases
/// and lift the whole pair on taller square panels.
pub fn offset() -> (f32, f32) {
    let w = crate::out_w() as f32;
    let h = crate::out_h() as f32;
    let span = (EXTENSION_X + EXTENSION_W) - STAGE_X;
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

/// Fixed `LinkSave` wordmark in warm ivory silkscreen, using the same embedded label face and
/// ink as GBC but fitted to GB's shallower, wider capsule. It never changes with the cartridge.
pub fn link_save_face() -> CartFace {
    crate::pcb_mark::wordmark_face(
        TITLE_W,
        TITLE_H,
        TITLE_MAX_W,
        TITLE_MAX_H,
        TITLE_BASE_PX,
        TITLE_MIN_PX,
        0.10,
        MARK_INK,
    )
}

/// Active-core label: mGBA keeps its photographed pixels; promoted gpSP / armGBA restamp only the
/// dark epoxy label area using the shared GBC photographic module.
pub fn core_chip_face(core: Core) -> CartFace {
    crate::gbc_picker::core_chip_face(core)
}

/// Current GBC sage-olive companion plate with bare photographed footprints.
pub fn extension_face() -> CartFace {
    crate::gbc_picker::extension_face()
}

/// Photographic armGBA / gpSP standby sprites, or a neutral restamped alternate label.
pub fn extension_chip_face(core: Core) -> CartFace {
    crate::gbc_picker::extension_chip_face(core)
}

/// Twenty-four opaque photographic patches sweeping the ice-blue activity packet across the
/// GB cloud-save lens. The GB motherboard preserves that GBC photograph unfiltered at native
/// texel density, so the exact approved GBC packet frames align pixel-for-pixel at the new seat.
pub fn cloud_led_sweep_frames() -> Vec<CartFace> {
    crate::gbc_picker::cloud_led_sweep_frames()
}

/// Compatibility slot for the old GBA raw overlay faces; the photographic GB draw no longer uses
/// these as its active chips or empty bays.
pub use crate::gba_picker::empty_bay_face;

/// Physical companion-board bay: armGBA prefers the upper QFP, gpSP and other promoted-core
/// fallbacks prefer the lower QFP.
pub fn standby_bay(core: Core) -> usize {
    if core == Core::Armgba {
        0
    } else {
        1
    }
}

/// Screen-space rectangle of an installed standby module sprite at its bay on the baseline.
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

/// Screen-space bracket rectangle around a companion-board module (same inset as GBC).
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

/// The baked warm-smoke shell is the native DMG identity; leave it as approved when the cart has
/// no explicit custom choice and resolves to the default DMG grey. Explicit Clear / Glitter /
/// coloured shells and recognised special-edition colours still dye the outer plastic.
fn uses_baked_warm_smoke(cart: &Cart) -> bool {
    cart.shell.is_none() && crate::shell::shell_for(cart).colour == crate::shell::DMG_SHELL.colour
}

/// Runtime GB cartridge: approved warm-smoke photograph with the fixed `LinkSave` wordmark
/// printed in the bottom silkscreen capsule. PCB and both core QFPs are never recoloured.
pub fn stage_face(cart: &Cart) -> CartFace {
    stage_face_for_mod(cart, None)
}

/// Photographic GB stage with an optional mod-supplied cloud-save QFP cut-out.
pub fn stage_face_for_mod(cart: &Cart, skin_png: Option<&[u8]>) -> CartFace {
    stage_face_for_sync(cart, skin_png, None)
}

/// Photographic GB stage with optional mod artwork, or the plugin name when it has none.
pub fn stage_face_for_sync(
    cart: &Cart,
    skin_png: Option<&[u8]>,
    fallback_label: Option<&str>,
) -> CartFace {
    let mut face = decode_asset(STAGE_PNG);
    if !uses_baked_warm_smoke(cart) {
        crate::picker_shell::tint_plastic(
            &mut face,
            crate::shell::shell_for(cart).colour,
            Some((145, 103, 1243, 1370)),
        );
    }
    let mark = link_save_face();
    let ox = TITLE_CENTER_X as i32 - TITLE_W as i32 / 2;
    let oy = TITLE_CENTER_Y as i32 - TITLE_H as i32 / 2;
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
