//! The on-device "mod 设置" page: one card per installed mod with the same
//! track-and-knob switch as the Wi-Fi page.  A toggles the selected mod's
//! total `enabled` flag; B returns to the quick menu.
//!
//! The app owns the list; this module only rasterises the snapshot.

use crate::canvas::{out_h, out_w};
use slot_i18n::Language;


use crate::keyboard as kb;
use crate::plate::UndoFace;
use crate::switch_style as sw;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModsMenuRow<'a> {
    pub name: &'a str,
    pub version: &'a str,
    pub action_count: usize,
    pub enabled: bool,
    pub error: Option<&'a str>,
    /// 1-based priority, matching the row's place in the list: 1 takes the
    /// shelf long-press when two mods ask for it.
    pub rank: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModsMenuView<'a> {
    pub rows: &'a [ModsMenuRow<'a>],
    /// Absolute selected index; clamped when the list shrinks.
    pub selected: usize,
    /// First visible row.
    pub offset: usize,
    /// A list-wide error (read failure, toggle failure, read-only card).
    pub error: Option<&'a str>,
}

const SIDE: f32 = 24.0;
fn card_w() -> f32 {
    out_w() as f32 - 2.0 * SIDE
}
const LIST_TOP: f32 = 96.0;

fn list_top() -> f32 {
    LIST_TOP
}

fn error_top() -> f32 {
    list_top() + visible_rows() as f32 * (ROW_H + ROW_GAP) + 1.0
}
const ROW_H: f32 = 54.0;
const ROW_GAP: f32 = 7.0;
/// Wide 上一屏的 mod 行数（方屏更多，见 [`visible_rows`]）。
const MAX_ROWS: usize = 5;
/// 一屏能放下的 mod 行数：Wide 上沿用 5 行，方屏按可用高度（720×720 是 9 行）。
pub fn visible_rows() -> usize {
    let avail = hint_top() - 8.0 - list_top();
    ((avail / (ROW_H + ROW_GAP)).floor() as usize).max(MAX_ROWS)
}
/// 页脚提示带顶边：Wide 上 434。
fn hint_top() -> f32 {
    out_h() as f32 - 46.0
}
const RAIL_W: f32 = 88.0;
const RAIL_H: f32 = 30.0;
const KNOB: f32 = 26.0;
const RAIL_OFF: [u8; 4] = [0x5a, 0x5a, 0x64, 0xff];

fn accent() -> [u8; 4] {
    [sw::accent()[0], sw::accent()[1], sw::accent()[2], 0xff]
}

pub fn mods_menu(view: &ModsMenuView<'_>, lang: Language) -> UndoFace {
    let mut face = kb::blank(out_w(), out_h(), sw::bg());
    heading(&mut face, view.rows.len(), lang);

    if view.rows.is_empty() {
        let (message, colour) = match view.error {
            Some(error) => (error, accent_ink()),
            None => (slot_i18n::t(lang, "device.app.mods.none"), sw::ink_dim()),
        };
        card_at(
            &mut face,
            SIDE,
            list_top() + 24.0,
            card_w(),
            76.0,
            false,
        );
        kb::draw_box(
            &mut face,
            message,
            24.0,
            16.0,
            SIDE,
            list_top() + 24.0,
            card_w(),
            76.0,
            colour,
        );
        hint(&mut face, lang);
        return face;
    }

    let selected = view.selected.min(view.rows.len() - 1);
    let visible = visible_rows();
    let max_offset = view.rows.len().saturating_sub(visible);
    let start = view.offset.min(max_offset);
    for (index, row) in view
        .rows
        .iter()
        .enumerate()
        .skip(start)
        .take(visible)
    {
        let y = list_top() + (index - start) as f32 * (ROW_H + ROW_GAP);
        mod_row(&mut face, y, row, index == selected, lang);
    }

    if let Some(error) = view.error {
        kb::draw_left(
            &mut face,
            error,
            16.0,
            12.0,
            card_w(),
            SIDE,
            error_top(),
            24.0,
            accent_ink(),
        );
    }
    hint(&mut face, lang);
    face
}

fn heading(face: &mut UndoFace, count: usize, lang: Language) {
    kb::fill(face, 28.0, 40.0, out_w() as f32 - 56.0, 1.0, sw::surface_border());
    kb::draw_left(
        face,
        slot_i18n::t(lang, "device.app.mods.settings"),
        30.0,
        18.0,
        420.0,
        32.0,
        44.0,
        38.0,
        sw::ink(),
    );
    let count_text = slot_i18n::t_args(
        lang,
        "device.app.mods.count",
        &[("count", count.to_string().as_str())],
    );
    kb::draw_left(
        face,
        &count_text,
        14.0,
        12.0,
        140.0,
        out_w() as f32 - 32.0 - 140.0,
        52.0,
        24.0,
        sw::ink_dim(),
    );
}

fn hint(face: &mut UndoFace, lang: Language) {
    crate::plate::draw_hint_bar(
        face,
        SIDE,
        hint_top(),
        card_w(),
        &[
            (
                crate::plate::HintCap::VerticalArrows,
                slot_i18n::t(lang, "device.app.mods.key_select"),
            ),
            (
                crate::plate::HintCap::Arrows,
                slot_i18n::t(lang, "device.app.mods.key_priority"),
            ),
            (
                crate::plate::HintCap::Key("A"),
                slot_i18n::t(lang, "device.app.mods.key_toggle"),
            ),
            (
                crate::plate::HintCap::Key("B"),
                slot_i18n::t(lang, "device.app.mods.key_back"),
            ),
        ],
    );
}

fn card_at(face: &mut UndoFace, x: f32, y: f32, w: f32, h: f32, selected: bool) {
    if selected {
        sw::fill_round(face, x, y, w, h, 11.0, sw::selected());
        sw::fill_round(face, x - 8.0, y + 12.0, 3.0, 24.0, 2.0, accent());
    }
}

fn mod_row(face: &mut UndoFace, y: f32, row: &ModsMenuRow<'_>, selected: bool, lang: Language) {
    card_at(face, SIDE, y, card_w(), ROW_H, selected);
    let ink = if selected { sw::ink_selected() } else { sw::ink() };
    let dim = if selected {
        [0x4a, 0x4a, 0x54]
    } else {
        sw::ink_dim()
    };
    kb::draw_left(
        face,
        row.name,
        21.0,
        15.0,
        card_w() - 170.0,
        SIDE + 20.0,
        y + 3.0,
        28.0,
        ink,
    );
    let status = match row.error {
        Some(error) => error.to_string(),
        None => slot_i18n::t_args(
            lang,
            "device.app.mods.status",
            &[
                ("rank", row.rank.to_string().as_str()),
                ("version", row.version),
                ("count", row.action_count.to_string().as_str()),
            ],
        ),
    };
    let status_colour = if row.error.is_some() { accent_ink() } else { dim };
    kb::draw_left(
        face,
        &status,
        14.0,
        12.0,
        card_w() - 170.0,
        SIDE + 20.0,
        y + 31.0,
        18.0,
        status_colour,
    );

    let rail_x = out_w() as f32 - SIDE - 24.0 - RAIL_W;
    let rail_y = y + (ROW_H - RAIL_H) / 2.0;
    let track = if row.enabled { accent() } else { RAIL_OFF };
    sw::fill_round(face, rail_x, rail_y, RAIL_W, RAIL_H, RAIL_H / 2.0, track);
    let knob_y = rail_y + (RAIL_H - KNOB) / 2.0;
    let knob_x = if row.enabled {
        rail_x + RAIL_W - 3.0 - KNOB
    } else {
        rail_x + 3.0
    };
    sw::fill_round(
        face,
        knob_x,
        knob_y,
        KNOB,
        KNOB,
        KNOB / 2.0,
        [0xff, 0xff, 0xff, 0xff],
    );
}

fn accent_ink() -> [u8; 3] {
    sw::accent()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &'static str, enabled: bool) -> ModsMenuRow<'static> {
        ModsMenuRow {
            name,
            version: "1.1.0",
            action_count: 1,
            enabled,
            error: None,
            rank: 1,
        }
    }

    #[test]
    fn face_is_full_screen_and_toggles_are_visible() {
        let rows = [row("GBAStation 电池存档同步", true), row("SaveDeck 桥接", false)];
        let view = ModsMenuView {
            rows: &rows,
            selected: 0,
            offset: 0,
            error: None,
        };
        let face = mods_menu(&view, Language::ZhCn);
        assert_eq!((face.w, face.h), (out_w(), out_h()));
        assert!(face.rgba.chunks(4).any(|p| p[0] > 48 && p[1] > 48));

        let other = ModsMenuView {
            selected: 1,
            ..view
        };
        assert_ne!(face.rgba, mods_menu(&other, Language::ZhCn).rgba);

        let off = [ModsMenuRow {
            enabled: false,
            ..row("Only", true)
        }];
        let on = [ModsMenuRow {
            enabled: true,
            ..row("Only", true)
        }];
        let base = ModsMenuView {
            rows: &off,
            selected: 0,
            offset: 0,
            error: None,
        };
        let on_view = ModsMenuView { rows: &on, ..base.clone() };
        assert_ne!(
            mods_menu(&base, Language::ZhCn).rgba,
            mods_menu(&on_view, Language::ZhCn).rgba
        );
    }

    #[test]
    fn empty_and_error_states_render() {
        let empty = ModsMenuView {
            rows: &[],
            selected: 0,
            offset: 0,
            error: Some("无法读取 mods 目录"),
        };
        let face = mods_menu(&empty, Language::ZhCn);
        assert_eq!((face.w, face.h), (out_w(), out_h()));
        assert!(face.rgba.chunks(4).any(|p| p[0] > 32));
    }

    /// 方屏上列表多放几行、错误行跟着列表走；Wide 的数值一个像素不动。
    #[test]
    fn the_list_grows_on_a_square_canvas() {
        use crate::canvas::{with_canvas, Canvas};

        with_canvas(Canvas::WIDE, || {
            assert_eq!(visible_rows(), 5);
            assert!((error_top() - 402.0).abs() < 0.1, "{}", error_top());
        });
        with_canvas(Canvas::SQUARE, || {
            assert_eq!(visible_rows(), 9);
            assert!(
                error_top() + 24.0 <= hint_top(),
                "the error line runs into the footer: {} > {}",
                error_top() + 24.0,
                hint_top()
            );
        });
        with_canvas(Canvas::STANDARD, || assert_eq!(visible_rows(), 5));
    }
}
