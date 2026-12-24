//! Per-cart recolouring of the baked opened-cartridge shells.
//!
//! The eight-bit GBA-style picker art was drawn with canonical plastic colours. When a user
//! assigns a custom cartridge colour, the opened exterior (lid and residual back shell) should
//! use that colour too. We keep the original moulding's light, shade and texture luminance and
//! map it onto the requested plastic colour with the same tone curve used by `cart.rs` for the
//! shelf front faces. PCB pixels are never touched: only pixels outside the inner board bounds
//! (or a dedicated neutral GBA interior layer) are recoloured.

use crate::assets::UiAsset;
use crate::cart::CartFace;

/// Re-tint neutral/canonical plastic pixels of a baked stage in place.
///
/// `inner` is the inclusive-exclusive pixel rectangle containing the PCB, which is preserved
/// exactly. Pass `None` when the face is already a shell-only layer (GBA's `shell.png`).
/// Fully transparent pixels and black drop-shadow pixels are left untouched.
pub(crate) fn tint_plastic(
    face: &mut CartFace,
    colour: [u8; 3],
    inner: Option<(u32, u32, u32, u32)>,
) {
    let w = face.w;
    for y in 0..face.h {
        for x in 0..w {
            if let Some((x0, y0, x1, y1)) = inner {
                if x >= x0 && x < x1 && y >= y0 && y < y1 {
                    continue;
                }
            }
            let at = ((y * w + x) * 4) as usize;
            let px = &mut face.rgba[at..at + 4];
            let a = px[3];
            if a == 0 {
                continue;
            }
            let luma =
                (0.2126 * px[0] as f32 + 0.7152 * px[1] as f32 + 0.0722 * px[2] as f32) / 255.0;
            // Soft antialias rims belong to the plastic; dark cast shadows stay neutral.
            if luma < 0.025 || (a < 128 && luma < 0.12) {
                continue;
            }
            // Identical lighting law to cart.rs `tint_reference_shell` used by closed shelf
            // carts, so the opened lid and the interior share hue under the same highlights.
            let shade = 0.34 + 0.88 * luma;
            for (channel, dye) in px[..3].iter_mut().zip(colour) {
                *channel = (dye as f32 * shade).clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// Dye the opened photographic plastic shell described by a binary mask.
///
/// The original photo's luminance drives the same corner-to-highlight curve as
/// [`tint_plastic`], so the opened interior, clips and bosses share the cart's assigned
/// plastic colour while every masked-out PCB, chip and metal pixel stays byte-identical.
pub(crate) fn tint_photographic_shell(face: &mut CartFace, colour: [u8; 3], mask_png: UiAsset) {
    let mask = crate::assets::face_or_placeholder(mask_png);
    let (mask_w, mask_h) = (mask.w, mask.h);
    debug_assert_eq!((face.w, face.h), (mask_w, mask_h));
    for (dst, m) in face.rgba.chunks_exact_mut(4).zip(mask.rgba.chunks_exact(4)) {
        let coverage = m[3] as f32 / 255.0;
        if coverage <= 0.0 || dst[3] == 0 {
            continue;
        }
        let luma =
            (0.2126 * dst[0] as f32 + 0.7152 * dst[1] as f32 + 0.0722 * dst[2] as f32) / 255.0;
        let shade = 0.34 + 0.88 * luma;
        for (channel, dye) in dst[..3].iter_mut().zip(colour) {
            let tinted = (dye as f32 * shade).clamp(0.0, 255.0);
            *channel = (*channel as f32 * (1.0 - coverage) + tinted * coverage).round() as u8;
        }
    }
}
