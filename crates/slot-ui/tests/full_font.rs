//! The embedded face is a small subset; the card's full face must bring back
//! the glyphs the subset left out without changing the ones they share.

const FULL: &[u8] = include_bytes!("../assets/SlotSimplifiedChinese.ttf");

fn glyph(ch: char) -> (usize, usize, Vec<u8>) {
    let font = slot_ui::text::label_font().expect("label font");
    let (metrics, coverage) = font.rasterize(ch, 16.0);
    (metrics.width, metrics.height, coverage)
}

#[test]
fn the_full_face_restores_rare_glyphs_without_changing_shared_ones() {
    // A traditional-only character the GB2312 subset cannot draw.
    const RARE: char = '\u{9F8D}';

    assert!(!slot_ui::full_face_loaded());
    // Garbage is rejected and leaves the subset alone.
    assert!(!slot_ui::install_full_font(vec![0u8; 32]));
    assert!(!slot_ui::full_face_loaded());

    let rare_before = glyph(RARE);
    assert_eq!(rare_before.0, 0, "the boot subset must not draw {RARE}");
    let shared_before = glyph('开');
    assert!(shared_before.0 > 0, "the subset must still draw common play");

    assert!(slot_ui::install_full_font(FULL.to_vec()));
    assert!(slot_ui::full_face_loaded());

    let rare_after = glyph(RARE);
    assert!(
        rare_after.0 > 0 && rare_after.1 > 0,
        "the full face must draw {RARE}"
    );
    // Same typeface, same size: shared glyphs must rasterise byte for byte.
    assert_eq!(shared_before, glyph('开'));
}
