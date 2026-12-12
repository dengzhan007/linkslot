//! Generic modal used by a manual mod to ask the user to choose one option.
//!
//! The face is intentionally translucent: the shelf stays visible behind a
//! dimmed overlay and the choice card is the only opaque element.  It is not
//! tied to sync units or the cloud, so any `manual` action can use it.

use crate::canvas::{out_h, out_w};
use slot_i18n::Language;


use crate::keyboard as kb;
use crate::plate::UndoFace;
use crate::switch_style as sw;

const CARD_W: f32 = 620.0;
/// The list dialog (2–4 labelled options).
const CHOICE_H: f32 = 420.0;
/// Confirm / message dialogs only need the title, the body and one row of
/// pills, so they are shorter than the list.
const PROMPT_H: f32 = 300.0;

const ROW_H: f32 = 44.0;
const ROW_GAP: f32 = 4.0;
const OPTION_TOP: f32 = 156.0;

const PILL_W: f32 = 240.0;
const PILL_H: f32 = 44.0;
const PILL_GAP: f32 = 20.0;
const PILL_TOP: f32 = 186.0;

/// What the modal is for.
///
/// A manual mod can ask a 2–4 option question, a yes/no confirmation, or show a
/// message with one way out.  All three used to share the "list + ↑↓/A/B"
/// skin, so a one-line message looked like a two-item questionnaire (and its B
/// hint said 取消 while B actually accepted).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ModChoiceKind {
    /// 2–4 labelled options in a list; A confirms the highlighted one.
    #[default]
    Choice,
    /// The options **are** the actions: drawn as one or two pills, the
    /// highlighted one in accent.
    Confirm,
    /// A message with (at most) one way out.
    Message,
}

/// Everything the modal prints.  The app/frontend use equality as the
/// texture-cache key.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModChoiceView {
    pub kind: ModChoiceKind,
    pub title: String,
    pub body: String,
    pub options: Vec<String>,
    pub selected: usize,
}

impl ModChoiceView {
    pub fn selected_index(&self) -> usize {
        if self.options.is_empty() {
            0
        } else {
            self.selected.min(self.options.len() - 1)
        }
    }
}

fn accent() -> [u8; 4] {
    [sw::accent()[0], sw::accent()[1], sw::accent()[2], 0xff]
}

pub fn mod_choice_face(view: &ModChoiceView, lang: Language) -> UndoFace {
    let mut face = kb::blank(out_w(), out_h(), [0, 0, 0, 0]);
    kb::fill(
        &mut face,
        0.0,
        0.0,
        out_w() as f32,
        out_h() as f32,
        [0, 0, 0, 168],
    );

    let card_h = match view.kind {
        ModChoiceKind::Choice => CHOICE_H,
        ModChoiceKind::Confirm | ModChoiceKind::Message => PROMPT_H,
    };
    let x = ((out_w() as f32 - CARD_W) / 2.0).round();
    let y = ((out_h() as f32 - card_h) / 2.0).round();
    sw::fill_round(
        &mut face,
        x,
        y,
        CARD_W,
        card_h,
        sw::DIALOG_RADIUS,
        sw::surface_border(),
    );
    sw::fill_round(
        &mut face,
        x + 1.0,
        y + 1.0,
        CARD_W - 2.0,
        card_h - 2.0,
        (sw::DIALOG_RADIUS - 1.0).max(0.0),
        sw::surface(),
    );
    let title = if view.title.is_empty() {
        slot_i18n::t(lang, "device.app.mod_choice.choose")
    } else {
        view.title.as_str()
    };
    kb::draw_left(
        &mut face,
        title,
        26.0,
        16.0,
        CARD_W - 64.0,
        x + 32.0,
        y + 20.0,
        40.0,
        sw::ink(),
    );
    kb::draw_wrapped(
        &mut face,
        &view.body,
        16.0,
        13.0,
        x + 48.0,
        y + 74.0,
        CARD_W - 96.0,
        72.0,
        3,
        sw::ink_dim(),
    );

    match view.kind {
        ModChoiceKind::Choice => choice_rows(&mut face, view, lang, x, y),
        ModChoiceKind::Confirm => {
            // The options are the actions: one or two pills, the highlighted
            // one filled with the accent (same recipe as `link_dialog`).
            let labels: Vec<&str> = view.options.iter().take(2).map(String::as_str).collect();
            action_pills(&mut face, x, y + PILL_TOP, &labels, view.selected_index());
        }
        ModChoiceKind::Message => {
            // At most one way out; a progress message carries no option at all.
            let label = view.options.first().map(String::as_str);
            action_pills(&mut face, x, y + PILL_TOP, label.as_slice(), 0);
        }
    }

    let hints: &[(crate::plate::HintCap<'_>, &str)] = match view.kind {
        ModChoiceKind::Choice => &[
            (
                crate::plate::HintCap::VerticalArrows,
                slot_i18n::t(lang, "device.app.mod_choice.key_select"),
            ),
            (
                crate::plate::HintCap::Key("A"),
                slot_i18n::t(lang, "device.app.mod_choice.key_ok"),
            ),
            (
                crate::plate::HintCap::Key("B"),
                slot_i18n::t(lang, "device.app.mod_choice.key_cancel"),
            ),
        ],
        // B is a real "no"/dismiss on these two, and there is nothing to page.
        ModChoiceKind::Confirm => &[
            (
                crate::plate::HintCap::Arrows,
                slot_i18n::t(lang, "device.app.mod_choice.key_select"),
            ),
            (
                crate::plate::HintCap::Key("A"),
                slot_i18n::t(lang, "device.app.mod_choice.key_ok"),
            ),
            (
                crate::plate::HintCap::Key("B"),
                slot_i18n::t(lang, "device.app.mod_choice.key_cancel"),
            ),
        ],
        ModChoiceKind::Message => &[(
            crate::plate::HintCap::Key("A"),
            slot_i18n::t(lang, "device.app.common.close"),
        )],
    };
    // A progress message swallows every key, so it gets no key caps at all.
    if !(view.kind == ModChoiceKind::Message && view.options.is_empty()) {
        crate::plate::draw_hint_bar(
            &mut face,
            x + 40.0,
            y + card_h - 56.0,
            CARD_W - 80.0,
            hints,
        );
    }
    face
}

/// The option list: the highlighted row is the selected capsule with an accent
/// spine, the others are plain ink, exactly like the app's other lists.
fn choice_rows(face: &mut UndoFace, view: &ModChoiceView, lang: Language, x: f32, y: f32) {
    if view.options.is_empty() {
        kb::draw_left(
            face,
            slot_i18n::t(lang, "device.app.mod_choice.none"),
            18.0,
            13.0,
            CARD_W - 96.0,
            x + 48.0,
            y + OPTION_TOP + 8.0,
            28.0,
            sw::ink_dim(),
        );
        return;
    }
    let selected = view.selected_index();
    for (index, label) in view.options.iter().take(4).enumerate() {
        let top = y + OPTION_TOP + index as f32 * (ROW_H + ROW_GAP);
        if index == selected {
            sw::fill_round(
                face,
                x + 32.0,
                top,
                CARD_W - 64.0,
                ROW_H,
                11.0,
                sw::selected(),
            );
            sw::fill_round(face, x + 24.0, top + 10.0, 3.0, 24.0, 2.0, accent());
            kb::draw_left(
                face,
                label,
                17.0,
                14.0,
                CARD_W - 112.0,
                x + 53.0,
                top,
                ROW_H,
                sw::ink_selected(),
            );
        } else {
            kb::draw_left(
                face,
                label,
                17.0,
                14.0,
                CARD_W - 112.0,
                x + 53.0,
                top,
                ROW_H,
                sw::ink(),
            );
        }
    }
}

/// Equal action pills centred in the card.  The highlighted pill is the flat
/// accent block with white ink; the rest are neutral outlined capsules.  No
/// hand-drawn frames and no literal colours, so the theme owns them.
fn action_pills(face: &mut UndoFace, x: f32, y: f32, labels: &[&str], selected: usize) {
    if labels.is_empty() {
        return;
    }
    let count = labels.len();
    let total = count as f32 * PILL_W + (count - 1) as f32 * PILL_GAP;
    let mut left = x + (CARD_W - total) / 2.0;
    for (index, label) in labels.iter().enumerate() {
        let lit = index == selected;
        if lit {
            sw::fill_round(face, left, y, PILL_W, PILL_H, PILL_H / 2.0, accent());
        } else {
            sw::fill_round(
                face,
                left,
                y,
                PILL_W,
                PILL_H,
                PILL_H / 2.0,
                sw::surface_border(),
            );
            sw::fill_round(
                face,
                left + 1.0,
                y + 1.0,
                PILL_W - 2.0,
                PILL_H - 2.0,
                (PILL_H / 2.0) - 1.0,
                sw::surface(),
            );
        }
        draw_centred(
            face,
            label,
            16.0,
            left + PILL_W / 2.0,
            y + (PILL_H - 20.0) / 2.0,
            if lit { sw::ink() } else { sw::ink_dim() },
        );
        left += PILL_W + PILL_GAP;
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn view(selected: usize) -> ModChoiceView {
        ModChoiceView {
            kind: ModChoiceKind::Choice,
            title: "存档冲突".to_string(),
            body: "本地和 GBAStation 都修改了电池存档。".to_string(),
            options: vec![
                "用 GBAStation 覆盖本地".to_string(),
                "用本地覆盖 GBAStation".to_string(),
            ],
            selected,
        }
    }

    #[test]
    fn face_is_full_screen_and_selection_changes_pixels() {
        let first = mod_choice_face(&view(0), Language::ZhCn);
        let second = mod_choice_face(&view(1), Language::ZhCn);
        assert_eq!((first.w, first.h), (out_w(), out_h()));
        assert_ne!(first.rgba, second.rgba, "selected row did not move");
        assert!(
            first
                .rgba
                .chunks(4)
                .any(|pixel| pixel[0] > 48 && pixel[1] > 48 && pixel[2] > 48),
            "the choice card has no visible pixels"
        );
    }

    #[test]
    fn selected_index_is_clamped() {
        assert_eq!(view(9).selected_index(), 1);
        let empty = ModChoiceView::default();
        assert_eq!(empty.selected_index(), 0);
        let face = mod_choice_face(&empty, Language::ZhCn);
        assert_eq!((face.w, face.h), (out_w(), out_h()));
    }

    /// Four options used to run under the key bar; the list must end above it.
    #[test]
    fn four_options_clear_the_hint_bar() {
        let view = ModChoiceView {
            kind: ModChoiceKind::Choice,
            title: "四选项".to_string(),
            body: "四种都可以。".to_string(),
            options: (1..=4).map(|n| format!("选项 {n}")).collect(),
            selected: 3,
        };
        let face = mod_choice_face(&view, Language::ZhCn);
        let x = (out_w() as f32 - CARD_W) / 2.0;
        let y = (out_h() as f32 - CHOICE_H) / 2.0;
        let last_bottom = y + OPTION_TOP + 3.0 * (ROW_H + ROW_GAP) + ROW_H;
        let bar_top = y + CHOICE_H - 56.0;
        assert!(
            last_bottom <= bar_top,
            "the fourth row ends at {last_bottom}, the hint bar starts at {bar_top}"
        );
        let at = |px: f32, py: f32| {
            let i = ((py as u32 * face.w + px as u32) * 4) as usize;
            [face.rgba[i], face.rgba[i + 1], face.rgba[i + 2]]
        };
        let row_mid = y + OPTION_TOP + 3.0 * (ROW_H + ROW_GAP) + ROW_H / 2.0;
        assert_eq!(
            at(x + CARD_W / 2.0, row_mid),
            [sw::selected()[0], sw::selected()[1], sw::selected()[2]],
            "the fourth row is not drawn where the layout says"
        );
    }

    /// A confirm draws real pills, and the highlighted one is the accent block.
    #[test]
    fn a_confirm_is_two_pills_with_the_selected_one_on_accent() {
        let view = ModChoiceView {
            kind: ModChoiceKind::Confirm,
            title: "升级".to_string(),
            body: "现在升级吗？".to_string(),
            options: vec!["升级".to_string(), "取消".to_string()],
            selected: 0,
        };
        let face = mod_choice_face(&view, Language::ZhCn);
        let at = |px: f32, py: f32| {
            let i = ((py as u32 * face.w + px as u32) * 4) as usize;
            [face.rgba[i], face.rgba[i + 1], face.rgba[i + 2]]
        };
        let x = (out_w() as f32 - CARD_W) / 2.0;
        let y = (out_h() as f32 - PROMPT_H) / 2.0;
        let left_pill = x + (CARD_W - (2.0 * PILL_W + PILL_GAP)) / 2.0;
        let right_pill = left_pill + PILL_W + PILL_GAP;
        let mid = y + PILL_TOP + PILL_H / 2.0;
        // Left pill (selected): accent. Right pill: neutral surface.
        assert_eq!(
            at(left_pill + 12.0, mid),
            sw::accent(),
            "the selected confirm pill is not the accent block"
        );
        assert_eq!(
            at(right_pill + 12.0, mid),
            [sw::surface()[0], sw::surface()[1], sw::surface()[2]],
            "the other confirm pill is not the neutral capsule"
        );

        // The highlight follows the selection.
        let other = mod_choice_face(
            &ModChoiceView {
                selected: 1,
                ..view
            },
            Language::ZhCn,
        );
        let at_other = |px: f32, py: f32| {
            let i = ((py as u32 * other.w + px as u32) * 4) as usize;
            [other.rgba[i], other.rgba[i + 1], other.rgba[i + 2]]
        };
        assert_eq!(
            at_other(right_pill + 12.0, mid),
            sw::accent(),
            "moving the selection did not move the accent pill"
        );
    }

    /// A message with no options is a progress card: the pill and the key hints
    /// go away, because every key is swallowed while it is up.
    #[test]
    fn a_progress_message_has_no_pill_and_no_key_bar() {
        let base = ModChoiceView {
            kind: ModChoiceKind::Message,
            title: "升级中".to_string(),
            body: "正在写入，请勿断电。".to_string(),
            options: Vec::new(),
            selected: 0,
        };
        let without = mod_choice_face(&base, Language::ZhCn);
        let with = mod_choice_face(
            &ModChoiceView {
                options: vec!["返回".to_string()],
                ..base
            },
            Language::ZhCn,
        );
        assert_ne!(with.rgba, without.rgba, "the pill was drawn anyway");

        // The progress card keeps the dimmed overlay and the card fill.
        let alpha_at = |f: &UndoFace, px: u32, py: u32| {
            f.rgba[((py * f.w + px) * 4 + 3) as usize]
        };
        assert!(alpha_at(&without, 4, 4) > 100, "the overlay is gone");
        let x = (out_w() - CARD_W as u32) / 2;
        let y = (out_h() - PROMPT_H as u32) / 2;
        assert_eq!(
            alpha_at(&without, x + CARD_W as u32 / 2, y + 30),
            255,
            "the progress card is not opaque"
        );
    }
}
