//! Small modal dialogs: link-session confirmations and destructive-action
//! confirmations.  They are drawn over a dimmed picture, so the alpha channel
//! is part of the texture rather than a solid full-screen face.

use crate::canvas::{out_h, out_w};
use slot_i18n::Language;

use crate::keyboard as kb;
use crate::plate::{draw_hint_bar, HintCap, UndoFace};
use crate::switch_style as sw;

const DIALOG_W: f32 = 560.0;
const DIALOG_H: f32 = 300.0;

fn face(title: &str, heading: &str, body: &str, confirm: &str, cancel: &str) -> UndoFace {
    let mut face = kb::blank(out_w(), out_h(), [0, 0, 0, 0]);
    kb::fill(
        &mut face,
        0.0,
        0.0,
        out_w() as f32,
        out_h() as f32,
        [0, 0, 0, 168],
    );

    let x = ((out_w() as f32 - DIALOG_W) / 2.0).round();
    let y = ((out_h() as f32 - DIALOG_H) / 2.0).round();
    sw::fill_round(
        &mut face,
        x,
        y,
        DIALOG_W,
        DIALOG_H,
        sw::DIALOG_RADIUS,
        sw::surface_border(),
    );
    sw::fill_round(
        &mut face,
        x + 1.0,
        y + 1.0,
        DIALOG_W - 2.0,
        DIALOG_H - 2.0,
        (sw::DIALOG_RADIUS - 1.0).max(0.0),
        sw::surface(),
    );
    kb::draw_left(
        &mut face,
        title,
        26.0,
        14.0,
        DIALOG_W - 64.0,
        x + 32.0,
        y + 20.0,
        44.0,
        sw::ink(),
    );
    kb::draw_left(
        &mut face,
        heading,
        20.0,
        12.0,
        DIALOG_W - 96.0,
        x + 48.0,
        y + 74.0,
        30.0,
        sw::ink(),
    );
    kb::draw_wrapped(
        &mut face,
        body,
        16.0,
        11.0,
        x + 48.0,
        y + 112.0,
        DIALOG_W - 96.0,
        58.0,
        3,
        sw::ink_dim(),
    );
    let button_y = y + 186.0;
    let button_w = 226.0;
    let primary_x = x + 48.0;
    let secondary_x = x + DIALOG_W - 48.0 - button_w;
    // Same filled pill as the room/link actions: the destructive choice is
    // the only accent block, the safe choice is a neutral outlined pill.
    sw::fill_round(
        &mut face,
        primary_x,
        button_y,
        button_w,
        40.0,
        20.0,
        rgba(sw::accent()),
    );
    draw_centred(&mut face, confirm, 16.0, primary_x + button_w / 2.0, button_y + 10.0, sw::ink());
    sw::fill_round(
        &mut face,
        secondary_x,
        button_y,
        button_w,
        40.0,
        20.0,
        sw::surface_border(),
    );
    sw::fill_round(
        &mut face,
        secondary_x + 1.0,
        button_y + 1.0,
        button_w - 2.0,
        38.0,
        19.0,
        sw::surface(),
    );
    draw_centred(
        &mut face,
        cancel,
        16.0,
        secondary_x + button_w / 2.0,
        button_y + 10.0,
        sw::ink_dim(),
    );
    // The key caps live in the bar, not in the button labels: the same cream
    // keycap bar every other dialog uses, so the two cannot disagree (the
    // old `*_hint` strings had drifted from the buttons themselves).
    draw_hint_bar(
        &mut face,
        x + 40.0,
        y + 250.0,
        DIALOG_W - 80.0,
        &[
            (HintCap::Key("A"), confirm),
            (HintCap::Key("B"), cancel),
        ],
    );
    face
}

fn text_width(s: &str, px: f32) -> f32 {
    let Some(font) = crate::text::label_font() else {
        return 0.0;
    };
    crate::text::line_width(font, s, px, crate::text::tracking(px))
}

fn draw_centred(face: &mut UndoFace, text: &str, px: f32, cx: f32, top: f32, colour: [u8; 3]) {
    let x = cx - text_width(text, px) / 2.0;
    kb::draw_text(face, text, px, x.round(), top, colour);
}

fn rgba([r, g, b]: [u8; 3]) -> [u8; 4] {
    [r, g, b, 0xFF]
}

/// Confirm ending a live link from a long M press.
pub fn end_link(lang: Language) -> UndoFace {
    face(
        slot_i18n::t(lang, "device.app.link.ending_title"),
        slot_i18n::t(lang, "device.app.link.ending_question"),
        slot_i18n::t(lang, "device.app.link.ending_body"),
        slot_i18n::t(lang, "device.app.link.ending_confirm"),
        slot_i18n::t(lang, "device.app.link.ending_cancel"),
    )
}

/// The second confirmation before a cartridge is deleted.
pub fn cart_delete(lang: Language) -> UndoFace {
    face(
        slot_i18n::t(lang, "device.app.confirm.delete_again_title"),
        slot_i18n::t(lang, "device.app.confirm.delete_again_heading"),
        slot_i18n::t(lang, "device.app.confirm.delete_again_body"),
        slot_i18n::t(lang, "device.app.confirm.delete_again_confirm"),
        slot_i18n::t(lang, "device.app.confirm.delete_again_cancel"),
    )
}

/// Confirm queueing a full library rescan for the next boot.
pub fn library_rescan(lang: Language) -> UndoFace {
    face(
        slot_i18n::t(lang, "device.app.library_rescan.title"),
        slot_i18n::t(lang, "device.app.library_rescan.heading"),
        slot_i18n::t(lang, "device.app.library_rescan.body"),
        slot_i18n::t(lang, "device.app.library_rescan.confirm"),
        slot_i18n::t(lang, "device.app.library_rescan.cancel"),
    )
}

/// Confirm entering TV host mode from the system settings menu.
pub fn hostmode(lang: Language) -> UndoFace {
    face(
        slot_i18n::t(lang, "device.app.hostmode.confirm_title"),
        slot_i18n::t(lang, "device.app.hostmode.confirm_heading"),
        slot_i18n::t(lang, "device.app.hostmode.confirm_body"),
        slot_i18n::t(lang, "device.app.hostmode.confirm_ok"),
        slot_i18n::t(lang, "device.app.hostmode.confirm_cancel"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_end_link_dialog_is_full_size_and_has_a_card() {
        let confirm = end_link(Language::ZhCn);
        assert_eq!((confirm.w, confirm.h), (out_w(), out_h()));
        assert!(
            confirm
                .rgba
                .chunks(4)
                .any(|pixel| pixel[0] > 48 && pixel[1] > 48 && pixel[2] > 48),
            "the end-link dialog has no card pixels"
        );
        // Disconnects no longer own a dialog; they are a notice.
    }

    #[test]
    fn the_cart_delete_dialog_is_full_size_and_has_a_card() {
        let confirm = cart_delete(Language::ZhCn);
        assert_eq!((confirm.w, confirm.h), (out_w(), out_h()));
        assert!(
            confirm
                .rgba
                .chunks(4)
                .any(|pixel| pixel[0] > 48 && pixel[1] > 48 && pixel[2] > 48),
            "the delete dialog has no card pixels"
        );
    }

    /// The keys belong to the bar at the bottom, not to the button labels: a
    /// keycap row must be there (it was missing, and the A/B letters were baked
    /// into the buttons instead).  The cap fill is the theme's `ink()`, so the
    /// row also survives a light theme.
    #[test]
    fn the_dialog_ends_in_a_keycap_bar() {
        let face = end_link(Language::ZhCn);
        let top = ((out_h() - DIALOG_H as u32) / 2 + 250) as usize;
        let ink = sw::ink();
        let mut caps = 0;
        for y in top..top + 24 {
            for x in 0..out_w() as usize {
                let at = (y * out_w() as usize + x) * 4;
                if face.rgba[at] == ink[0] && face.rgba[at + 1] == ink[1] && face.rgba[at + 3] > 0 {
                    caps += 1;
                }
            }
        }
        assert!(
            caps > 400,
            "the dialog has no keycap bar at its bottom edge: {caps} cap pixels"
        );
        // 而且键帽必须和卡片区分得开：纸本主题下 ink() 是深色、surface() 是近白。
        let surface = sw::surface();
        let contrast = (ink[0] as i32 - surface[0] as i32).abs()
            + (ink[1] as i32 - surface[1] as i32).abs();
        assert!(contrast > 60, "the keycap fill is too close to the card: {contrast}");
    }
}
