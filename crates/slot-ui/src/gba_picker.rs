//! GBA core-picker PCB art: bright emerald photographic board with the retained
//! single active core on the left, a fixed cloud-save co-processor and an
//! independent bright-emerald companion board carrying the standby cores.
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
const EXTENSION_PNG: &[u8] = include_bytes!("../assets/gba/extension.png");
const BRIGHT_EXTENSION_PNG: &[u8] = include_bytes!("../assets/gba/extension_bright.png");
const STAGE_LEDS_PNG: &[u8] = include_bytes!("../assets/gba/stage_leds.png");
const STAGE_LED_CLOUD_PNG: &[u8] = include_bytes!("../assets/gba/stage_led_cloud.png");
const STAGE_LED_CLOUD_SWEEP_PNG: &[u8] = include_bytes!("../assets/gba/stage_led_cloud_sweep.png");
const BRIGHT_EXTENSION_LEDS_PNG: &[u8] = include_bytes!("../assets/gba/extension_bright_leds.png");
const STAGE_SHELL_MASK_PNG: &[u8] = include_bytes!("../assets/gba/stage_shell_mask.png");

/// Native texture-space lens area of the fixed cloud-save LED and its soft activity halo.
pub const CLOUD_LED_TEX_X: u32 = 460;
pub const CLOUD_LED_TEX_Y: u32 = 191;
pub const CLOUD_LED_TEX_W: u32 = 78;
pub const CLOUD_LED_TEX_H: u32 = 34;
pub const CLOUD_LED_SWEEP_FRAMES: usize = 24;

/// Optional per-mod cut-out placed over the fixed cloud-save QFP on the GBA photographic stage.
/// The file belongs to the mod directory; core only owns the placement and compositing contract.
pub const SYNC_PCB_GBA_FILE: &str = "sync-pcb-gba.png";
/// Top-left placement and native size of the `sync-pcb-gba.png` cut-out in stage texture space.
pub const SYNC_PCB_GBA_X: u32 = 438;
pub const SYNC_PCB_GBA_Y: u32 = 120;
pub const SYNC_PCB_GBA_W: u32 = 118;
pub const SYNC_PCB_GBA_H: u32 = 106;
const CHIP_PNG: &[u8] = include_bytes!("../assets/gba/chip.png");
const SOCKET_PNG: &[u8] = include_bytes!("../assets/gba/socket.png");

/// Legacy weathered stage rectangle (still used by the shared overlay fallback / tests).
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
/// Bright-emerald photographic stage at rest (744×418 texture, aspect-preserving on 720×480).
pub const BRIGHT_STAGE_X: f32 = 156.0;
pub const BRIGHT_STAGE_Y: f32 = 143.5;
pub const BRIGHT_STAGE_W: f32 = 400.0;
pub const BRIGHT_STAGE_H: f32 = 400.0 * 418.0 / 744.0;
pub const BRIGHT_SHELL_REST_X: f32 = BRIGHT_STAGE_X + BRIGHT_STAGE_W * (11.0 / 744.0);
pub const BRIGHT_SHELL_REST_Y: f32 = BRIGHT_STAGE_Y + BRIGHT_STAGE_H * (3.0 / 418.0);
pub const BRIGHT_SHELL_REST_W: f32 = BRIGHT_STAGE_W * (723.0 / 744.0);
pub const BRIGHT_SHELL_REST_H: f32 = BRIGHT_STAGE_H * (415.0 / 418.0);
/// Logical screen rectangle of the independent expansion board (frame included).
pub const EXTENSION_X: f32 = 540.0;
pub const EXTENSION_Y: f32 = 136.0;
pub const EXTENSION_W: f32 = 170.0;
pub const EXTENSION_H: f32 = 236.0;
/// Bright-emerald GBA-only companion board geometry (300×474 texture at rest).
pub const BRIGHT_EXTENSION_X: f32 = 563.0;
pub const BRIGHT_EXTENSION_Y: f32 = 139.0;
pub const BRIGHT_EXTENSION_W: f32 = 140.0;
pub const BRIGHT_EXTENSION_H: f32 = 221.0;
/// Photographic module centres on the new main / companion boards.
pub const BRIGHT_U1_CENTER_X: f32 = BRIGHT_STAGE_X + BRIGHT_STAGE_W * (209.5 / 744.0);
pub const BRIGHT_U1_CENTER_Y: f32 = BRIGHT_STAGE_Y + BRIGHT_STAGE_H * (171.0 / 418.0);
pub const BRIGHT_U2_CENTER_X: f32 = BRIGHT_STAGE_X + BRIGHT_STAGE_W * (498.5 / 744.0);
pub const BRIGHT_U2_CENTER_Y: f32 = BRIGHT_STAGE_Y + BRIGHT_STAGE_H * (171.0 / 418.0);
pub const BRIGHT_EXPANSION_CENTER_X: f32 =
    BRIGHT_EXTENSION_X + BRIGHT_EXTENSION_W * (150.0 / 300.0);
pub const BRIGHT_BAY_CENTERS_Y: [f32; 2] = [
    BRIGHT_EXTENSION_Y + BRIGHT_EXTENSION_H * (137.0 / 474.0),
    BRIGHT_EXTENSION_Y + BRIGHT_EXTENSION_H * (305.0 / 474.0),
];
pub const BRIGHT_CHIP_HALF_W: f32 = 47.0;
pub const BRIGHT_CHIP_HALF_H: f32 = 34.0;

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

/// Bright-emerald GBA companion board with its LED positions left dark/transparent (off state).
pub fn bright_extension_face_unlit() -> CartFace {
    decode_asset(BRIGHT_EXTENSION_PNG)
}

fn light_mint_leds(face: &mut CartFace, leds: &[u8]) {
    let lit = decode_asset(leds);
    debug_assert_eq!((face.w, face.h), (lit.w, lit.h));
    for (dst, src) in face.rgba.chunks_exact_mut(4).zip(lit.rgba.chunks_exact(4)) {
        let alpha = src[3] as f32 / 255.0;
        if alpha > 0.0 {
            over_pixel(dst, src[0], src[1], src[2], alpha);
        }
    }
}

/// Re-dye only the photographed smoky cartridge interior (rim, walls, screw boss and lower rails)
/// with the same assigned plastic colour as the closed shelf shell / opened front lid. PCB solder
/// mask, chips, pins and silkscreen are outside the baked mask and remain untouched.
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
        // Same tone curve as `cart.rs` / `picker_shell.rs`, so the opened back and exterior front
        // belong to the same plastic colour under dark cavity shadows and edge highlights.
        let shade = 0.34 + 0.88 * luma;
        for (channel, dye) in dst[..3].iter_mut().zip(colour) {
            let tinted = (dye as f32 * shade).clamp(0.0, 255.0);
            *channel = (*channel as f32 * (1.0 - coverage) + tinted * coverage).round() as u8;
        }
    }
}

/// Runtime GBA companion board: baked solder-mask/PCB detail plus shallow-green illuminated LEDs.
pub fn bright_extension_face() -> CartFace {
    let mut face = bright_extension_face_unlit();
    light_mint_leds(&mut face, BRIGHT_EXTENSION_LEDS_PNG);
    face
}

/// Fully illuminated mounted cloud-save LED layer (native stage-space RGBA, transparent elsewhere).
pub fn cloud_led_solid_face() -> CartFace {
    decode_asset(STAGE_LED_CLOUD_PNG)
}

/// 24 pre-rendered positions of the ice-blue activity packet travelling across the fixed
/// cloud-save lens. Each tiny RGBA face covers `CLOUD_LED_TEX_W × CLOUD_LED_TEX_H` native texels.
pub fn cloud_led_sweep_frames() -> Vec<CartFace> {
    let atlas = decode_asset(STAGE_LED_CLOUD_SWEEP_PNG);
    let fw = CLOUD_LED_TEX_W as usize;
    let fh = CLOUD_LED_TEX_H as usize;
    debug_assert_eq!(atlas.h as usize, fh);
    debug_assert_eq!(atlas.w as usize, fw * CLOUD_LED_SWEEP_FRAMES);
    (0..CLOUD_LED_SWEEP_FRAMES)
        .map(|k| {
            let mut rgba = Vec::with_capacity(fw * fh * 4);
            for y in 0..fh {
                let start = (y * atlas.w as usize + k * fw) * 4;
                rgba.extend_from_slice(&atlas.rgba[start..start + fw * 4]);
            }
            CartFace {
                rgba,
                w: fw as u32,
                h: fh as u32,
            }
        })
        .collect()
}

fn stamp_centered_ink(
    face: &mut CartFace,
    text: &str,
    px: f32,
    centre_x: f32,
    centre_y: f32,
    colour: [u8; 3],
) {
    if text.is_empty() || text::label_font().is_none() {
        return;
    }
    let layout = text::Layout {
        lines: vec![text.to_string()],
        px,
        tracking: text::tracking(px),
    };
    let bw = (px * text.chars().count() as f32 * 0.92 + 12.0)
        .ceil()
        .max(16.0) as u32;
    let bh = (px * 1.6 + 4.0).ceil() as u32;
    let cov = text::coverage(bw, bh, &layout);
    let ox = centre_x.round() as i32 - bw as i32 / 2;
    let oy = centre_y.round() as i32 - bh as i32 / 2;
    for y in 0..bh {
        for x in 0..bw {
            let mask = cov[(y * bw + x) as usize];
            if mask == 0 {
                continue;
            }
            let px_out = ox + x as i32;
            let py_out = oy + y as i32;
            if px_out < 0 || py_out < 0 || px_out >= face.w as i32 || py_out >= face.h as i32 {
                continue;
            }
            let at = ((py_out as u32 * face.w + px_out as u32) * 4) as usize;
            blend_ink_pixel(&mut face.rgba[at..at + 4], mask, colour, 1.0);
        }
    }
}

/// Width-aware cartridge-name fitting: first shrink within the capsule, then truncate by whole
/// Unicode characters and append an ellipsis. Native texture pixels (744×418 baseline).
pub fn fitted_cart_name(stem: &str) -> (String, f32) {
    let title = stem.trim().to_uppercase();
    let Some(font) = text::label_font() else {
        return (title, 30.0);
    };
    let width = |s: &str, px: f32| text::line_width(font, s, px, text::tracking(px));
    let max_w = 140.0;
    let mut px = 30.0_f32;
    while px >= 25.0 && width(&title, px) > max_w {
        px -= 0.5;
    }
    if width(&title, px) <= max_w {
        return (title, px);
    }
    let chars: Vec<char> = title.chars().collect();
    for cut in (1..chars.len()).rev() {
        let mut trial: String = chars[..cut].iter().collect();
        while trial.ends_with(char::is_whitespace) {
            trial.pop();
        }
        trial.push('…');
        if width(&trial, px) <= max_w {
            return (trial, px);
        }
    }
    ("…".into(), px)
}

/// Runtime opened GBA stage with the active core powered and its shallow-green LED lit.
pub fn stage_face(cart: &Cart) -> CartFace {
    stage_face_for(cart, Core::Mgba)
}

/// Decode a mod-owned `sync-pcb-gba.png` cut-out. The exact 118×106 RGBA canvas is the fixed QFP
/// interior placement [`SYNC_PCB_GBA_X`], [`SYNC_PCB_GBA_Y`] on the 744×418 GBA stage. Pixels with
/// alpha 0 leave core art untouched; non-zero pixels replace the corresponding stage texel.
/// Semi-transparent pixels are allowed for the tinted frosted LED lens. The core still draws its
/// own lit LED layers at the fixed hardware position, independent of this artwork.
pub fn decode_sync_pcb_gba(bytes: &[u8]) -> Option<CartFace> {
    let (rgba, w, h) = art::decode_bytes(bytes)?;
    if (w, h) != (SYNC_PCB_GBA_W, SYNC_PCB_GBA_H) {
        return None;
    }
    Some(CartFace { rgba, w, h })
}

fn apply_sync_pcb_gba(face: &mut CartFace, skin: &CartFace) {
    debug_assert_eq!((face.w, face.h), (744, 418));
    debug_assert_eq!((skin.w, skin.h), (SYNC_PCB_GBA_W, SYNC_PCB_GBA_H));
    for y in 0..skin.h {
        for x in 0..skin.w {
            let src = ((y * skin.w + x) * 4) as usize;
            if skin.rgba[src + 3] == 0 {
                continue;
            }
            let dst = (((SYNC_PCB_GBA_Y + y) * face.w + SYNC_PCB_GBA_X + x) * 4) as usize;
            face.rgba[dst..dst + 4].copy_from_slice(&skin.rgba[src..src + 4]);
        }
    }
}

/// Artwork-only GBA stage: the active-core LED window is transparent until runtime lights it;
/// the fixed cloud-save lens carries its unlit frosted glass colour, with labels baked on top.
pub fn stage_face_unlit(cart: &Cart, active: Core) -> CartFace {
    let mut face = decode_asset(STAGE_PNG);
    stamp_centered_ink(
        &mut face,
        active.chip_text(),
        32.0,
        209.5,
        171.0,
        [178, 182, 191],
    );
    let (name, px) = fitted_cart_name(&cart.stem);
    stamp_centered_ink(&mut face, &name, px, 302.5, 298.5, [228, 236, 216]);
    face
}

/// Runtime photographic stage with the active/running GBA-family core rendered inside the retained
/// left QFP and the shallow-green hardware LEDs illuminated.
pub fn stage_face_for(cart: &Cart, active: Core) -> CartFace {
    stage_face_for_mod(cart, active, None)
}

/// Runtime photographic stage with optional artwork supplied by the active sync mod. `skin_png`
/// is that mod's `sync-pcb-gba.png` bytes; absent, malformed or wrong-sized artwork leaves the
/// built-in LS-SYNC QFP finish in place. Active-core stamping, game name, interior shell dye and
/// the lit core LED are applied identically whether or not a mod skin was accepted.
pub fn stage_face_for_mod(cart: &Cart, active: Core, skin_png: Option<&[u8]>) -> CartFace {
    let mut face = stage_face_unlit(cart, active);
    if let Some(skin) = skin_png.and_then(decode_sync_pcb_gba) {
        apply_sync_pcb_gba(&mut face, &skin);
    }
    tint_photographic_shell(
        &mut face,
        crate::shell::shell_for(cart).colour,
        STAGE_SHELL_MASK_PNG,
    );
    light_mint_leds(&mut face, STAGE_LEDS_PNG);
    face
}
