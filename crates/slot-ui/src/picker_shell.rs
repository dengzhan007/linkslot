//! Per-cart recolouring of the baked opened-cartridge shells.
//!
//! The eight-bit GBA-style picker art was drawn with canonical plastic colours. When a user
//! assigns a custom cartridge colour, the opened exterior (lid and residual back shell) should
//! use that colour too. We keep the original moulding's light, shade and texture luminance and
//! map it onto the requested plastic colour with the same tone curve used by `cart.rs` for the
//! shelf front faces. PCB pixels are never touched: only pixels outside the inner board bounds
//! (or a dedicated neutral GBA interior layer) are recoloured.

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

/// MD's opened rail has a broad dark-charcoal inset well between the green PCB and the outer
/// charcoal frame. It lies inside the PCB's bounding rectangle, so [`tint_plastic`] preserves it
/// as if it were board; leaving it black next to a custom dyed frame looks like an unpainted hole.
/// Re-tint only pixels in that well that are cool/neutral dark graphite (not the blue-black ROM
/// packages, green solder mask or bright silver cans), using the same lighting curve.
pub(crate) fn tint_charcoal_well(
    face: &mut CartFace,
    colour: [u8; 3],
    inner: (u32, u32, u32, u32),
) {
    let (x0, y0, x1, y1) = inner;
    for y in y0..y1.min(face.h) {
        for x in x0..x1.min(face.w) {
            let at = ((y * face.w + x) * 4) as usize;
            let px = &mut face.rgba[at..at + 4];
            if px[3] == 0 {
                continue;
            }
            let (r, g, b) = (px[0], px[1], px[2]);
            let hi = r.max(g).max(b);
            let lo = r.min(g).min(b);
            let luma = (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32) / 255.0;
            // Cool graphite plastic: low chroma, blue not below red, dark but not pure shadow.
            if hi > 148 || hi.saturating_sub(lo) > 18 || b + 1 < r || luma < 0.025 {
                continue;
            }
            let shade = 0.34 + 0.88 * luma;
            for (channel, dye) in px[..3].iter_mut().zip(colour) {
                *channel = (dye as f32 * shade).clamp(0.0, 255.0) as u8;
            }
        }
    }
}
