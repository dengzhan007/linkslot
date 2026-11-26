//! Remaining cloud-sync artwork: the stage-rail dots.  The old sheet, dock,
//! lane, packet, stamp and cream identity card were retired when the running
//! screen became a flat five-stage panel; the frontend no longer uploads them.

use crate::plate::UndoFace;
use crate::switch_style as sw;
use crate::sync_overlay::{StageDot, DOT_ACTIVE_PX, DOT_DONE_PX, DOT_PENDING_PX, SHEET_MASK};
use crate::CartFace;

fn blank(w: u32, h: u32) -> UndoFace {
    UndoFace {
        rgba: vec![0u8; (w * h * 4) as usize],
        w,
        h,
    }
}

fn cart(face: UndoFace) -> CartFace {
    CartFace {
        rgba: face.rgba,
        w: face.w,
        h: face.h,
    }
}

fn accent() -> [u8; 4] {
    let a = sw::accent();
    [a[0], a[1], a[2], 255]
}





/// Rounded-rectangle coverage for the translucent sheet.  `switch_style`'s
/// `rounded_face` paints an opaque border underneath the fill, which would
/// make the whole panel opaque; this composites a 1 px border and a
/// translucent fill in one pass instead.


/// A stage-rail dot.  `Active` carries the sheet-coloured ring so it cuts the
/// white completed line behind it.
/// The running sync panel, baked once with the same 12px radius as the other
/// flat cards.
pub fn sync_panel_face() -> CartFace {
    cart(sw::rounded_face(
        672,
        300,
        12.0,
        sw::surface(),
        Some(sw::surface_border()),
    ))
}

pub fn stage_dot_face(kind: StageDot) -> CartFace {
    match kind {
        StageDot::Done => cart(sw::rounded_face(
            DOT_DONE_PX,
            DOT_DONE_PX,
            DOT_DONE_PX as f32 / 2.0,
            [255, 255, 255, 255],
            None,
        )),
        StageDot::Active => {
            let mut face = blank(DOT_ACTIVE_PX, DOT_ACTIVE_PX);
            sw::fill_round(
                &mut face,
                0.0,
                0.0,
                DOT_ACTIVE_PX as f32,
                DOT_ACTIVE_PX as f32,
                DOT_ACTIVE_PX as f32 / 2.0,
                SHEET_MASK,
            );
            sw::fill_round(&mut face, 3.0, 3.0, 13.0, 13.0, 6.5, accent());
            cart(face)
        }
        StageDot::Pending => cart(sw::rounded_face(
            DOT_PENDING_PX,
            DOT_PENDING_PX,
            DOT_PENDING_PX as f32 / 2.0,
            [0, 0, 0, 0],
            Some([90, 90, 100, 255]),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha(face: &CartFace, x: u32, y: u32) -> u8 {
        face.rgba[((y * face.w + x) * 4 + 3) as usize]
    }



    #[test]
    fn the_active_dot_has_a_ring_and_a_red_centre() {
        let face = stage_dot_face(StageDot::Active);
        assert_eq!((face.w, face.h), (DOT_ACTIVE_PX, DOT_ACTIVE_PX));
        assert_eq!(alpha(&face, 0, 0), 0);
        let centre = ((9 * face.w + 9) * 4) as usize;
        assert_eq!(&face.rgba[centre..centre + 3], &sw::accent()[..]);
    }



}
