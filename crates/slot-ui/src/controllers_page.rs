//! The 手柄 settings pages: the saved-controller list and one controller's
//! player-slot choices.
//!
//! Like the Bluetooth panel, the app owns the state machine and the registry;
//! this module only paints one snapshot, in the same charcoal/cream style as
//! the other full-screen settings pages.  The per-controller button mapping is
//! deliberately *not* redrawn here: it reuses the existing quick-menu mapping
//! page so the look and the capture flow stay identical.

use crate::canvas::{out_h, out_w};
use crate::keyboard as kb;
use crate::plate::{draw_hint_bar, HintCap, UndoFace};
use crate::switch_style as sw;
use slot_i18n::Language;
use slot_store::controllers::{ControllerId, ControllerRegistry, PlayerSlot};

/// One row of the controller list.  Every string is already translated by
/// [`controller_list_rows`]; the panel has no state of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControllerRow {
    pub name: String,
    /// The stable identity (`builtin`, `bt:B1:3B:...`).  Shown small under the
    /// name so two identical pads can be told apart.
    pub identity: String,
    /// `P1（固定）` / `P1（副）` / `P2` / `未分配`.
    pub slot: String,
    /// `已连接` / `已保存`.
    pub status: String,
    pub builtin: bool,
}

/// One player-slot choice on a controller's assignment page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotChoice {
    pub slot: PlayerSlot,
    pub label: String,
    /// `当前` when this is the controller's slot, the occupant's name when
    /// another controller reserves it, otherwise empty.
    pub detail: String,
    pub current: bool,
    /// The slot is held by another external controller (`P1`–`P4` only;
    /// 未分配 is always choosable).
    pub disabled: bool,
}

/// Everything one controller page prints, owned so the frontend can cache the
/// rasterised face by plain equality.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControllerPanelModel {
    List {
        rows: Vec<ControllerRow>,
        selected: usize,
        /// Index of the first visible row.
        offset: usize,
        /// A one-line result ("已保存") under the heading.
        note: Option<String>,
    },
    Assign {
        /// Controller name, printed above the identity line.
        title: String,
        identity: String,
        /// 未分配 / P1 / P2 / P3 / P4.
        options: Vec<SlotChoice>,
        /// Index of the selected row.  The mapping row is at
        /// `options.len()`, so `selected == options.len()` opens the mapping.
        selected: usize,
        note: Option<String>,
    },
}

const SIDE: f32 = 24.0;
const HEAD_TOP: f32 = 58.0;
const HEAD_H: f32 = 30.0;
const NOTE_TOP: f32 = 90.0;
const NOTE_H: f32 = 22.0;
const LIST_TOP: f32 = 118.0;
const ROW_H: f32 = 58.0;
const ROW_GAP: f32 = 6.0;
const ASSIGN_TOP: f32 = 146.0;
const OPTION_H: f32 = 40.0;
const OPTION_GAP: f32 = 6.0;

fn card_w() -> f32 {
    out_w() as f32 - 2.0 * SIDE
}

fn hint_top() -> f32 {
    out_h() as f32 - 28.0
}

/// How many controller rows fit above the footer.  The app uses the same
/// number for its scroll window.
pub fn controller_list_rows() -> usize {
    let avail = hint_top() - 8.0 - LIST_TOP;
    ((avail / (ROW_H + ROW_GAP)).floor() as usize).max(3)
}

/// The label of the last row on a controller page: 按键映射.
pub fn mapping_row_label(lang: Language) -> &'static str {
    slot_i18n::t(lang, "device.quick.controllers.mapping")
}

/// The saved profiles as list rows, built-in first.
///
/// The built-in pad is always present and is never shown with another player
/// slot: its row says `P1（固定）`.
pub fn controller_list_rows_for(
    registry: &ControllerRegistry,
    lang: Language,
) -> Vec<ControllerRow> {
    let builtin = registry.builtin();
    let mut rows = vec![ControllerRow {
        name: slot_i18n::t(lang, "device.quick.controllers.builtin_name").to_string(),
        identity: builtin.id.as_str().to_string(),
        slot: slot_i18n::t(lang, "device.quick.controllers.slot_fixed_p1").to_string(),
        status: slot_i18n::t(lang, "device.quick.controllers.connected").to_string(),
        builtin: true,
    }];
    for profile in registry.external() {
        rows.push(ControllerRow {
            name: profile.name.clone(),
            identity: profile.id.as_str().to_string(),
            slot: slot_label(profile.player, lang).to_string(),
            status: slot_i18n::t(lang, "device.quick.controllers.saved").to_string(),
            builtin: false,
        });
    }
    rows
}

/// `P1`–`P4`, `未分配`, and the two special P1 descriptions.
pub fn slot_label(slot: PlayerSlot, lang: Language) -> &'static str {
    match slot {
        PlayerSlot::P1 => "P1",
        PlayerSlot::P2 => "P2",
        PlayerSlot::P3 => "P3",
        PlayerSlot::P4 => "P4",
        PlayerSlot::None => slot_i18n::t(lang, "device.quick.controllers.unassigned"),
    }
}

/// The assignment choices for one external controller, in menu order:
/// 未分配, P1, P2, P3, P4.
pub fn controller_slot_choices_for(
    registry: &ControllerRegistry,
    id: &ControllerId,
    lang: Language,
) -> Vec<SlotChoice> {
    let Some(profile) = registry.get(id) else {
        return Vec::new();
    };
    [
        PlayerSlot::None,
        PlayerSlot::P1,
        PlayerSlot::P2,
        PlayerSlot::P3,
        PlayerSlot::P4,
    ]
    .into_iter()
    .map(|slot| {
        let occupant = registry
            .external()
            .find(|other| other.id != *id && other.player == slot);
        let current = profile.player == slot;
        let disabled = registry.can_assign(id, slot).is_err();
        let detail = if current {
            slot_i18n::t(lang, "device.quick.controllers.current").to_string()
        } else if let Some(occupant) = occupant {
            slot_i18n::t_args(
                lang,
                "device.quick.controllers.occupied_by",
                &[("name", occupant.name.as_str())],
            )
        } else {
            String::new()
        };
        SlotChoice {
            slot,
            label: slot_label(slot, lang).to_string(),
            detail,
            current,
            disabled,
        }
    })
    .collect()
}

/// The full-screen face for one controller page.
pub fn controller_panel(model: &ControllerPanelModel, lang: Language) -> UndoFace {
    let mut face = kb::blank(out_w(), out_h(), sw::bg());
    match model {
        ControllerPanelModel::List {
            rows,
            selected,
            offset,
            note,
        } => {
            heading(
                &mut face,
                slot_i18n::t(lang, "device.quick.controllers.title"),
            );
            list_body(&mut face, rows, *selected, *offset, note.as_deref(), lang);
        }
        ControllerPanelModel::Assign {
            title,
            identity,
            options,
            selected,
            note,
        } => assign_body(
            &mut face,
            title,
            identity,
            options,
            *selected,
            note.as_deref(),
            lang,
        ),
    }
    face
}

fn heading(face: &mut UndoFace, title: &str) {
    kb::fill(
        face,
        28.0,
        40.0,
        out_w() as f32 - 56.0,
        1.0,
        sw::surface_border(),
    );
    kb::draw_left(
        face,
        title,
        18.0,
        16.0,
        420.0,
        30.0,
        HEAD_TOP,
        HEAD_H,
        sw::ink(),
    );
}

fn note_line(face: &mut UndoFace, note: Option<&str>) {
    note_line_at(face, note, NOTE_TOP);
}

fn note_line_at(face: &mut UndoFace, note: Option<&str>, top: f32) {
    let Some(note) = note.filter(|note| !note.is_empty()) else {
        return;
    };
    kb::draw_left(
        face,
        note,
        12.0,
        10.0,
        card_w() - 40.0,
        SIDE + 12.0,
        top,
        NOTE_H,
        sw::accent(),
    );
}

fn list_body(
    face: &mut UndoFace,
    rows: &[ControllerRow],
    selected: usize,
    offset: usize,
    note: Option<&str>,
    lang: Language,
) {
    note_line(face, note);
    let take = controller_list_rows();
    let start = if rows.len() > take {
        offset.min(rows.len() - take)
    } else {
        0
    };
    for (at, row) in rows.iter().enumerate().skip(start).take(take) {
        let y = LIST_TOP + (at - start) as f32 * (ROW_H + ROW_GAP);
        controller_row(face, y, row, selected == at);
    }
    draw_hint_bar(
        face,
        SIDE,
        hint_top(),
        card_w(),
        &[
            (
                HintCap::Key("A"),
                slot_i18n::t(lang, "device.quick.controllers.key_open"),
            ),
            (
                HintCap::Key("B"),
                slot_i18n::t(lang, "device.quick.controllers.key_back"),
            ),
        ],
    );
}

fn controller_row(face: &mut UndoFace, y: f32, row: &ControllerRow, selected: bool) {
    card_at(face, SIDE, y, card_w(), ROW_H, selected);
    let ink = if selected {
        sw::ink_selected()
    } else {
        sw::ink()
    };
    let dim = if selected {
        sw::ink_selected_dim()
    } else {
        sw::ink_dim()
    };
    if row.builtin && !selected {
        // A fixed row still reads as the pad the device ships with.
        kb::fill(face, SIDE + 9.0, y + 10.0, 3.0, ROW_H - 20.0, accent());
    }
    let right_w = 216.0;
    let name_w = card_w() - right_w - 44.0;
    kb::draw_left(
        face,
        &row.name,
        17.0,
        13.0,
        name_w,
        SIDE + 20.0,
        y + 9.0,
        22.0,
        ink,
    );
    kb::draw_left(
        face,
        &row.identity,
        10.0,
        9.0,
        name_w,
        SIDE + 20.0,
        y + 33.0,
        16.0,
        dim,
    );
    kb::draw_right(
        face,
        &row.slot,
        14.0,
        11.0,
        right_w - 18.0,
        out_w() as f32 - SIDE - 18.0,
        y + 9.0,
        22.0,
        ink,
    );
    kb::draw_right(
        face,
        &row.status,
        10.0,
        9.0,
        right_w - 18.0,
        out_w() as f32 - SIDE - 18.0,
        y + 33.0,
        16.0,
        dim,
    );
}

fn assign_body(
    face: &mut UndoFace,
    title: &str,
    identity: &str,
    options: &[SlotChoice],
    selected: usize,
    note: Option<&str>,
    lang: Language,
) {
    kb::fill(
        face,
        28.0,
        40.0,
        out_w() as f32 - 56.0,
        1.0,
        sw::surface_border(),
    );
    kb::draw_left(
        face,
        title,
        18.0,
        16.0,
        card_w() - 30.0,
        SIDE + 10.0,
        HEAD_TOP,
        HEAD_H,
        sw::ink(),
    );
    kb::draw_left(
        face,
        identity,
        10.0,
        9.0,
        card_w() - 30.0,
        SIDE + 10.0,
        NOTE_TOP,
        18.0,
        sw::ink_dim(),
    );
    note_line_at(face, note, 112.0);
    let map_index = options.len();
    for (at, option) in options.iter().enumerate() {
        let y = ASSIGN_TOP + at as f32 * (OPTION_H + OPTION_GAP);
        option_row(face, y, option, selected == at);
    }
    let y = ASSIGN_TOP + map_index as f32 * (OPTION_H + OPTION_GAP);
    mapping_row(face, y, selected == map_index, lang);
    draw_hint_bar(
        face,
        SIDE,
        hint_top(),
        card_w(),
        &[
            (
                HintCap::Key("A"),
                slot_i18n::t(lang, "device.quick.controllers.key_choose"),
            ),
            (
                HintCap::Key("B"),
                slot_i18n::t(lang, "device.quick.controllers.key_back"),
            ),
        ],
    );
}

fn option_row(face: &mut UndoFace, y: f32, option: &SlotChoice, selected: bool) {
    let h = OPTION_H;
    card_at(face, SIDE, y, card_w(), h, selected);
    let (label_ink, detail_ink) = if option.disabled {
        (sw::ink_dim(), [0x74, 0x74, 0x7c])
    } else if selected {
        (sw::ink_selected(), sw::ink_selected_dim())
    } else {
        (sw::ink(), sw::ink_dim())
    };
    if option.current && !selected {
        kb::fill(face, SIDE + 9.0, y + 8.0, 3.0, h - 16.0, accent());
    }
    kb::draw_left(
        face,
        &option.label,
        15.0,
        12.0,
        card_w() * 0.55,
        SIDE + 20.0,
        y,
        h,
        label_ink,
    );
    kb::draw_right(
        face,
        &option.detail,
        11.0,
        9.0,
        card_w() * 0.55,
        out_w() as f32 - SIDE - 20.0,
        y,
        h,
        detail_ink,
    );
}

fn mapping_row(face: &mut UndoFace, y: f32, selected: bool, lang: Language) {
    card_at(face, SIDE, y, card_w(), OPTION_H, selected);
    let ink = if selected {
        sw::ink_selected()
    } else {
        sw::ink()
    };
    kb::draw_left(
        face,
        mapping_row_label(lang),
        15.0,
        12.0,
        card_w() - 80.0,
        SIDE + 20.0,
        y,
        OPTION_H,
        ink,
    );
    // A small chevron is enough: the row opens the mapping page.
    kb::draw_right(
        face,
        ">",
        15.0,
        13.0,
        24.0,
        out_w() as f32 - SIDE - 18.0,
        y,
        OPTION_H,
        if selected {
            sw::ink_selected_dim()
        } else {
            sw::ink_dim()
        },
    );
}

fn card_at(face: &mut UndoFace, x: f32, y: f32, w: f32, h: f32, selected: bool) {
    if selected {
        sw::fill_round(face, x, y, w, h, 11.0, sw::selected());
        sw::fill_round(face, x - 8.0, y + 12.0, 3.0, 24.0, 2.0, accent());
    }
}

fn accent() -> [u8; 4] {
    [sw::accent()[0], sw::accent()[1], sw::accent()[2], 0xff]
}
