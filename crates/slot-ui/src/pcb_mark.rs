//! Static silkscreen wordmark shared by the opened-PCB core pickers.
//!
//! The photographic boards used to engrave the selected cartridge's stem on the PCB at
//! runtime. That text had to shrink to fit arbitrary game names (and could span several tiny
//! lines), so it was unreadable on the handheld screen. The title area is branding now: every
//! opened board carries the same fixed, mixed-case `LinkSave` wordmark, fitted to its own
//! silkscreen capsule or package legend.

use crate::cart::CartFace;
use crate::text;

/// Exact mixed-case branding shown on opened PCBs. Never derive this from the cartridge.
pub const LINKSAVE_WORDMARK: &str = "LinkSave";

/// Render the static [`LINKSAVE_WORDMARK`] as a transparent RGBA face.
///
/// `start_px` is the preferred size at the board's native texture density; the size shrinks in
/// 0.25 px steps down to `min_px` until both `max_w` and `max_h` fit, so a wider theme-pack font
/// still stays inside the silkscreen frame. `tracking_ratio` is relative to the font size (0.0
/// for clean photo-sans tracking, 0.10 for the standard letter-spaced hardware legends).
/// The text keeps its authored case (`LinkSave`, never uppercased).
#[allow(clippy::too_many_arguments)]
pub fn wordmark_face(
    w: u32,
    h: u32,
    max_w: f32,
    max_h: f32,
    start_px: f32,
    min_px: f32,
    tracking_ratio: f32,
    ink: [u8; 3],
) -> CartFace {
    let mut face = CartFace {
        rgba: vec![0; (w * h * 4) as usize],
        w,
        h,
    };
    let Some(font) = text::label_font() else {
        return face;
    };
    let mut px = start_px;
    let mut tracking = (px * tracking_ratio).round();
    while px > min_px {
        let widest = text::line_width(font, LINKSAVE_WORDMARK, px, tracking);
        if widest <= max_w && text::line_height(px) <= max_h {
            break;
        }
        px -= 0.25;
        tracking = (px * tracking_ratio).round();
    }
    let layout = text::Layout {
        lines: vec![LINKSAVE_WORDMARK.to_string()],
        px,
        tracking,
    };
    for (i, mask) in text::coverage(w, h, &layout).into_iter().enumerate() {
        if mask > 0 {
            face.rgba[i * 4..i * 4 + 4].copy_from_slice(&[ink[0], ink[1], ink[2], mask]);
        }
    }
    face
}
