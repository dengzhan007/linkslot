//! TATE boards arrive sideways in a landscape frame; the picture is turned into
//! portrait so the player does not have to rotate the handheld.

use slot_gfx::rotate_cw;

fn px(buf: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * w + x) * 4) as usize;
    [buf[at], buf[at + 1], buf[at + 2], buf[at + 3]]
}

#[test]
fn a_landscape_frame_turns_into_a_portrait_one() {
    // 3x2 landscape: a b c / d e f, each pixel a distinct byte.
    let src: Vec<u8> = (0u8..6).flat_map(|n| [n, 0, 0, 255]).collect();
    let mut out = Vec::new();
    assert!(rotate_cw(&src, 3, 2, &mut out));
    // Rotated clockwise: d a / e b / f c  → 2 wide, 3 tall.
    assert_eq!(out.len(), 6 * 4);
    assert_eq!(px(&out, 2, 0, 0)[0], 3);
    assert_eq!(px(&out, 2, 1, 0)[0], 0);
    assert_eq!(px(&out, 2, 0, 1)[0], 4);
    assert_eq!(px(&out, 2, 1, 1)[0], 1);
    assert_eq!(px(&out, 2, 0, 2)[0], 5);
    assert_eq!(px(&out, 2, 1, 2)[0], 2);
}

#[test]
fn the_alpha_byte_rides_along_and_short_frames_are_refused() {
    let src: Vec<u8> = (0u8..4).flat_map(|n| [n, n, n, 200 + n]).collect();
    let mut out = Vec::new();
    assert!(rotate_cw(&src, 2, 2, &mut out));
    assert_eq!(px(&out, 2, 0, 0), [2, 2, 2, 202]);
    assert_eq!(px(&out, 2, 1, 0), [0, 0, 0, 200]);

    let mut keep = Vec::new();
    assert!(!rotate_cw(&[1, 2, 3], 4, 4, &mut keep), "short frame accepted");
    assert!(!rotate_cw(&[], 0, 0, &mut keep), "empty frame accepted");
}
