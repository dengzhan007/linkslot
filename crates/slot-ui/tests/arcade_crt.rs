//! The cabinet CRT shows the selected board's own cover: fitted into the 4:3
//! glass without stretching, with the tube's dark ground around it.

use std::path::Path;

use slot_ui::cabinet::crt_face;
use slot_ui::CartFace;

fn write_png(path: &Path, w: u32, h: u32, rgb: [u8; 3]) {
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for _ in 0..w * h {
        px.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
    }
    let file = std::fs::File::create(path).expect("cover png");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .expect("header")
        .write_image_data(&px)
        .expect("pixels");
}

fn pixel(face: &CartFace, x: u32, y: u32) -> [u8; 3] {
    let at = ((y * face.w + x) * 4) as usize;
    [face.rgba[at], face.rgba[at + 1], face.rgba[at + 2]]
}

#[test]
fn a_wide_cover_is_letterboxed_into_the_four_three_glass() {
    let d = tempfile::tempdir().expect("tempdir");
    let path = d.path().join("cover.png");
    // 4:1 art in a 4:3 glass: the picture keeps its shape, the rest is tube.
    write_png(&path, 200, 50, [0xd0, 0x30, 0x20]);

    let face = crt_face(Some(&path), 320, 240).expect("the cover was not fitted");
    assert_eq!((face.w, face.h), (320, 240));

    let middle = pixel(&face, 160, 120);
    assert!(
        middle[0] > 100 && middle[1] < 100,
        "the art did not reach the middle of the glass: {middle:?}"
    );
    let top = pixel(&face, 160, 2);
    assert!(
        top[0] < 30 && top[1] < 30 && top[2] < 30,
        "the letterbox margin is not the CRT ground: {top:?}"
    );
}

#[test]
fn no_art_keeps_the_generated_placeholder() {
    assert!(crt_face(None, 320, 240).is_none());
    let missing = Path::new("this/cover/does/not/exist.png");
    assert!(
        crt_face(Some(missing), 320, 240).is_none(),
        "a missing file must fall back to the placeholder"
    );
}
