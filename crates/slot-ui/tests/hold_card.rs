//! The in-game exit status: the ordinary notification plate carrying only one
//! centered line and a slim track the caller fills in.
//!
//! The face and the fill geometry are drawn by different pieces of code, so
//! their bounds, colours, wording and top-stack position are pinned here.

use slot_ui::switch_style::{surface, surface_border};
use slot_ui::toast_rect;
use slot_ui::{
    exit_status_face, exit_status_fill, exit_status_rect, Language, Toast, UndoFace,
    EXIT_STATUS_BAR, EXIT_STATUS_H, EXIT_STATUS_W, OUT_W, TOAST_TOP,
};

fn alpha(face: &UndoFace, x: u32, y: u32) -> u8 {
    face.rgba[((y * face.w + x) * 4 + 3) as usize]
}

fn pixel(face: &UndoFace, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * face.w + x) * 4) as usize;
    [
        face.rgba[at],
        face.rgba[at + 1],
        face.rgba[at + 2],
        face.rgba[at + 3],
    ]
}

#[test]
fn the_status_uses_the_small_notification_plate_with_transparent_corners() {
    let face = exit_status_face(Language::ZhCn);
    assert_eq!((face.w, face.h), (EXIT_STATUS_W, EXIT_STATUS_H));
    let (x, y, w, h) = exit_status_rect();
    assert_eq!((w, h), (EXIT_STATUS_W as f32, EXIT_STATUS_H as f32));
    assert_eq!(y, TOAST_TOP);
    assert_eq!(x, (OUT_W as f32 - EXIT_STATUS_W as f32) / 2.0);

    for (px, py) in [(0, 0), (face.w - 1, 0), (0, face.h - 1), (face.w - 1, face.h - 1)] {
        assert_eq!(alpha(&face, px, py), 0, "rounded corner ({px},{py}) is opaque");
    }
    assert_eq!(alpha(&face, face.w / 2, face.h / 2), 255);
    // Same notification shell as the fixed-size HUD toasts.
    let (_, _, toast_w, toast_h) = toast_rect(Toast::StateSaved);
    assert_eq!(
        (EXIT_STATUS_W, EXIT_STATUS_H),
        (toast_w as u32, toast_h as u32)
    );
}

#[test]
fn the_status_has_one_localized_line() {
    assert_eq!(
        slot_i18n::t(Language::ZhCn, "device.quick.nav.exit_status"),
        "退出游戏中"
    );
    assert_eq!(
        slot_i18n::t(Language::EnUs, "device.quick.nav.exit_status"),
        "Exiting game…"
    );
    for lang in [Language::ZhCn, Language::EnUs] {
        let face = exit_status_face(lang);
        assert!(face.rgba.chunks(4).any(|p| p[3] > 0), "the status is blank");
    }
}

#[test]
fn the_slim_track_is_inside_the_plate_and_has_no_icon_rule_or_thick_bar() {
    let face = exit_status_face(Language::ZhCn);
    let [x, y, w, h] = EXIT_STATUS_BAR;
    assert_eq!((x, y, w, h), (18.0, 31.0, 342.0, 4.0));
    assert!(x >= 18.0 && x + w <= face.w as f32 - 18.0);
    assert!(y + h < face.h as f32);

    let mid = pixel(&face, (x + w / 2.0) as u32, (y + h / 2.0) as u32);
    assert_eq!(mid, surface_border(), "the track is not the shared border colour");
    // The old card had an accent spine at the left; the notification plate has
    // no coloured icon or rule, only the neutral interior around its text.
    assert_eq!(pixel(&face, 8, 12), surface());
}

#[test]
fn the_fill_is_the_existing_hold_accent_without_pulsing_or_gradients() {
    let [r, g, b, a] = exit_status_fill();
    assert!(r > g && r > b, "the fill is not the red accent");
    assert_eq!(a, 1.0);
    assert_eq!(EXIT_STATUS_BAR[3], 4.0, "the exit line is not the slim 4px bar");
}
