//! The arcade service door's "unsaved changes" confirmation.
//!
//! It used to be a square box of dark pixels drawn with raw rects inside the
//! door page: no rounded card, no border, no dim, and the selected row was a
//! tinted band.  This module gives it the same modal language as the rest of the
//! app — dimmed page, rounded card on `surface`, one selected capsule row per
//! choice and a cream keycap bar at the bottom.

use crate::canvas::{out_h, out_w};
use slot_i18n::Language;


use crate::keyboard as kb;
use crate::plate::{draw_hint_bar, HintCap, UndoFace};
use crate::switch_style as sw;

const CARD_W: f32 = 560.0;
const CARD_H: f32 = 300.0;
const ROW_H: f32 = 38.0;
const ROW_GAP: f32 = 6.0;
const ROW_TOP: f32 = 108.0;

/// What the confirmation prints.  The app owns the strings, this module only
/// lays them out.
pub struct ServiceConfirmView<'a> {
    /// One line above the choices, e.g. 「有未保存的改动」.
    pub question: &'a str,
    /// 「保存并关闭 / 放弃修改 / 取消」, in the order the app cycles them.
    pub choices: &'a [String],
    pub selected: usize,
}

fn accent() -> [u8; 4] {
    [sw::accent()[0], sw::accent()[1], sw::accent()[2], 0xff]
}

pub fn service_confirm_face(view: &ServiceConfirmView<'_>, lang: Language) -> UndoFace {
    let mut face = kb::blank(out_w(), out_h(), [0, 0, 0, 0]);
    kb::fill(
        &mut face,
        0.0,
        0.0,
        out_w() as f32,
        out_h() as f32,
        [0, 0, 0, 168],
    );

    let x = ((out_w() as f32 - CARD_W) / 2.0).round();
    let y = ((out_h() as f32 - CARD_H) / 2.0).round();
    sw::fill_round(
        &mut face,
        x,
        y,
        CARD_W,
        CARD_H,
        sw::DIALOG_RADIUS,
        sw::surface_border(),
    );
    sw::fill_round(
        &mut face,
        x + 1.0,
        y + 1.0,
        CARD_W - 2.0,
        CARD_H - 2.0,
        (sw::DIALOG_RADIUS - 1.0).max(0.0),
        sw::surface(),
    );
    kb::draw_left(
        &mut face,
        view.question,
        22.0,
        15.0,
        CARD_W - 64.0,
        x + 32.0,
        y + 22.0,
        34.0,
        sw::ink(),
    );

    let selected = view.selected.min(view.choices.len().saturating_sub(1));
    for (index, label) in view.choices.iter().take(3).enumerate() {
        let top = y + ROW_TOP + index as f32 * (ROW_H + ROW_GAP);
        if index == selected {
            sw::fill_round(
                &mut face,
                x + 32.0,
                top,
                CARD_W - 64.0,
                ROW_H,
                11.0,
                sw::selected(),
            );
            sw::fill_round(&mut face, x + 24.0, top + 7.0, 3.0, 24.0, 2.0, accent());
            kb::draw_left(
                &mut face,
                label,
                17.0,
                14.0,
                CARD_W - 112.0,
                x + 52.0,
                top,
                ROW_H,
                sw::ink_selected(),
            );
        } else {
            kb::draw_left(
                &mut face,
                label,
                17.0,
                14.0,
                CARD_W - 112.0,
                x + 52.0,
                top,
                ROW_H,
                sw::ink(),
            );
        }
    }

    draw_hint_bar(
        &mut face,
        x + 40.0,
        y + CARD_H - 56.0,
        CARD_W - 80.0,
        &[
            (
                HintCap::VerticalArrows,
                slot_i18n::t(lang, "device.app.common.select"),
            ),
            (
                HintCap::Key("A"),
                slot_i18n::t(lang, "device.app.common.confirm"),
            ),
            (
                HintCap::Key("B"),
                slot_i18n::t(lang, "device.app.common.cancel"),
            ),
        ],
    );
    face
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(selected: usize) -> ServiceConfirmView<'static> {
        static CHOICES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
        let choices = CHOICES.get_or_init(|| {
            vec![
                "保存并关闭".to_string(),
                "放弃修改".to_string(),
                "取消".to_string(),
            ]
        });
        ServiceConfirmView {
            question: "有未保存的改动",
            choices,
            selected,
        }
    }

    #[test]
    fn the_card_is_rounded_and_the_selection_moves() {
        let first = service_confirm_face(&view(0), Language::ZhCn);
        let second = service_confirm_face(&view(2), Language::ZhCn);
        assert_eq!((first.w, first.h), (out_w(), out_h()));
        assert_ne!(first.rgba, second.rgba, "the highlight did not move");
    }

    #[test]
    fn the_selected_choice_is_the_theme_capsule() {
        let face = service_confirm_face(&view(1), Language::ZhCn);
        let at = |px: f32, py: f32| {
            let i = ((py as u32 * face.w + px as u32) * 4) as usize;
            [
                face.rgba[i],
                face.rgba[i + 1],
                face.rgba[i + 2],
                face.rgba[i + 3],
            ]
        };
        let x = (out_w() as f32 - CARD_W) / 2.0;
        let y = (out_h() as f32 - CARD_H) / 2.0;
        let mid = y + ROW_TOP + (ROW_H + ROW_GAP) + ROW_H / 2.0;
        // Inside the second row, well away from the label type.
        let pixel = at(x + CARD_W - 40.0, mid);
        assert_eq!(
            [pixel[0], pixel[1], pixel[2]],
            [sw::selected()[0], sw::selected()[1], sw::selected()[2]],
            "the selected choice is not the selected capsule"
        );
        assert_eq!(pixel[3], 255, "the card is not solid");
        // The first (unselected) row has no capsule behind it: it is card.
        let plain = at(x + CARD_W - 40.0, y + ROW_TOP + ROW_H / 2.0);
        assert_eq!(
            [plain[0], plain[1], plain[2]],
            [sw::surface()[0], sw::surface()[1], sw::surface()[2]],
            "an unselected choice got a fill"
        );
        // The page behind is dimmed, not replaced.
        let dim = at(4.0, 4.0);
        assert!(
            dim[3] > 100 && dim[3] < 220,
            "the overlay is not a dim: {dim:?}"
        );
    }
}
