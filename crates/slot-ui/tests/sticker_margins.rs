use slot_store::Platform;
use slot_ui::{
    label_rect, labelled_cart_face, labelled_cart_face_with_sticker, CartFace, CartSticker, Finish,
    Shell,
};

const PAPER: [u8; 3] = [0xef, 0xe7, 0xd2];

fn shell() -> Shell {
    Shell {
        colour: [0x46, 0x47, 0x4e],
        finish: Finish::Solid,
    }
}

fn px(face: &CartFace, x: u32, y: u32) -> [u8; 3] {
    let i = ((y * face.w + x) * 4) as usize;
    [face.rgba[i], face.rgba[i + 1], face.rgba[i + 2]]
}

fn close(a: [u8; 3], b: [u8; 3], tolerance: i32) -> bool {
    (0..3).all(|c| (a[c] as i32 - b[c] as i32).abs() <= tolerance)
}

/// An opaque bar two thirds as tall as it is wide: `contain` leaves wide
/// margins above and below it on a landscape label.
fn wide_bar(w: u32, h: u32) -> Vec<u8> {
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            rgba[i] = 0xd0;
            rgba[i + 1] = 0x80;
            rgba[i + 2] = 0x40;
            rgba[i + 3] = 0xff;
        }
    }
    rgba
}

#[test]
fn a_sticker_that_does_not_fill_the_label_shows_plastic_not_paper() {
    let art = wide_bar(240, 54);
    let face = labelled_cart_face_with_sticker(
        Platform::Gba,
        None,
        shell(),
        "TEST CART",
        Some(CartSticker::Art {
            rgba: &art,
            w: 240,
            h: 54,
        }),
    );
    let (lx, ly, lw, lh) = label_rect(Platform::Gba, Default::default());
    // The top of the window is a margin: the wide bar cannot reach it.
    let margin = px(&face, lx + lw / 2, ly + 2);
    assert!(
        !close(margin, PAPER, 24),
        "the margin is still paper ({margin:?})"
    );
    // The cart's own plastic, which is what a real sticker would expose.
    let plastic = px(&face, lx + lw / 2, ly.saturating_sub(8));
    assert!(
        close(margin, plastic, 40),
        "the margin {margin:?} is not the plastic {plastic:?}"
    );
    // And the sticker itself still sits where `contain` put it.
    let middle = px(&face, lx + lw / 2, ly + lh / 2);
    assert!(
        middle[0] > 0xb0 && middle[1] > 0x60,
        "the sticker is missing from the middle: {middle:?}"
    );
}

#[test]
fn a_generated_label_still_fills_its_window() {
    let face = labelled_cart_face(Platform::Gba, None, shell(), "TEST CART");
    let (lx, ly, lw, lh) = label_rect(Platform::Gba, Default::default());
    let margin = px(&face, lx + lw / 2, ly + 2);
    assert!(
        !close(margin, PAPER, 24),
        "the generated cover no longer covers the window top: {margin:?}"
    );
    assert!(
        lh > 0 && lw > 0,
        "the label rect is degenerate: {lx},{ly},{lw},{lh}"
    );
}
