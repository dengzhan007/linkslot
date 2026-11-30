//! A hint with an empty key is a bare label: the arcade footer's `FREE PLAY`
//! used to get a 20 px empty keycap.

use slot_ui::{hint_face, hint_width};

#[test]
fn a_hint_without_a_key_has_no_keycap() {
    let bare = hint_face("", "FREE PLAY");
    let keyed = hint_face("A", "FREE PLAY");
    assert!(
        keyed.w > bare.w + 20,
        "the keyed row ({}) is not wider than the bare one ({})",
        keyed.w,
        bare.w
    );
    assert_eq!(bare.w, hint_width("", "FREE PLAY"));

    // The keycap is a solid 20 px block; glyphs never fill that many rows in one
    // column, so the tallest column tells the two apart.
    let tallest = |face: &slot_ui::UndoFace| {
        (0..face.w)
            .map(|x| {
                (0..face.h)
                    .filter(|y| face.rgba[((y * face.w + x) * 4 + 3) as usize] > 128)
                    .count()
            })
            .max()
            .unwrap_or(0)
    };
    assert!(
        tallest(&bare) < 18,
        "the bare label still paints a keycap block: {} rows",
        tallest(&bare)
    );
    assert!(
        tallest(&keyed) >= 19,
        "the keyed row lost its keycap: {} rows",
        tallest(&keyed)
    );
}
