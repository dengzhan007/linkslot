//! The Bluetooth menu: the adapter switch and the device list.
//!
//! The first release only lists audio devices; a paired controller is shown
//! greyed out with the "later version" badge so it never looks selectable.
//! The app owns the state machine, the jobs and the strings; this module only
//! paints one snapshot, in the same charcoal/cream style as the Wi-Fi panel.

use crate::canvas::{out_h, out_w};
use crate::keyboard as kb;
use crate::plate::UndoFace;
use crate::switch_style as sw;
use slot_i18n::Language;

/// One device row. `detail` is already translated by the app ("已连接", "可配对",
/// "手柄后续支持"…), so the panel has no state of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BtEntry {
    pub name: String,
    pub detail: String,
    pub connected: bool,
    /// A controller: shown, but not actionable in the headphone release.
    pub unsupported: bool,
}

/// One confirmation dialog laid over the panel: disconnect a connected device.
/// The app owns the question and choice labels.
#[derive(Clone, Copy, Debug)]
pub struct BtPromptView<'a> {
    pub question: &'a str,
    pub choices: &'a [String],
    pub selected: usize,
}

/// Everything the Bluetooth panel prints.
#[derive(Clone, Debug, Default)]
pub struct BtPanelView<'a> {
    /// False when the device/BaseOS has no usable Bluetooth stack.
    pub supported: bool,
    /// The adapter state has been read at least once.
    pub known: bool,
    pub on: bool,
    /// Activity line such as "正在扫描…".
    pub status: &'a str,
    /// Last failure, printed in the accent colour.
    pub error: Option<&'a str>,
    pub rows: &'a [BtEntry],
    /// Index of the first visible device row.
    pub offset: usize,
    /// `0` is the switch, `1..=rows.len()` are the device rows.
    pub selected: usize,
    /// A power/pair/connect/forget job is running.
    pub busy: Option<&'a str>,
    pub scanning: bool,
    /// Disconnect confirmation dialog; `None` means no dialog is open.
    pub prompt: Option<BtPromptView<'a>>,
}

const SIDE: f32 = 24.0;
const SWITCH_TOP: f32 = 90.0;
const SWITCH_H: f32 = 54.0;
const STATUS_TOP: f32 = 156.0;
const STATUS_H: f32 = 24.0;
const LIST_TOP: f32 = 196.0;
const ROW_H: f32 = 44.0;
const ROW_GAP: f32 = 6.0;
const LIST_ROWS: usize = 4;
const RAIL_W: f32 = 42.0;
const RAIL_H: f32 = 24.0;
const KNOB: f32 = 20.0;
const RAIL_OFF: [u8; 4] = [0x5a, 0x5a, 0x64, 0xff];

fn card_w() -> f32 {
    out_w() as f32 - 2.0 * SIDE
}

fn hint_top() -> f32 {
    out_h() as f32 - 28.0
}

/// How many device rows fit above the footer.
pub fn list_rows() -> usize {
    let avail = hint_top() - 8.0 - LIST_TOP;
    ((avail / (ROW_H + ROW_GAP)).floor() as usize).max(LIST_ROWS)
}

pub fn bt_panel(view: &BtPanelView, lang: Language) -> UndoFace {
    let mut face = bt_panel_base(view, lang);
    // The confirmation dialog sits on top of the opaque panel and carries its
    // own 45% dim layer, matching the Wi-Fi manage prompt.
    if let Some(prompt) = view.prompt {
        let dialog = crate::service_dialog::service_confirm_face(
            &crate::service_dialog::ServiceConfirmView {
                question: prompt.question,
                choices: prompt.choices,
                selected: prompt.selected,
            },
            lang,
        );
        blit_over(&mut face, &dialog);
    }
    face
}

fn bt_panel_base(view: &BtPanelView, lang: Language) -> UndoFace {
    let mut face = kb::blank(out_w(), out_h(), sw::bg());
    heading(
        &mut face,
        slot_i18n::t(lang, "device.quick.bluetooth.title"),
    );

    if !view.supported {
        card_at(&mut face, SIDE, SWITCH_TOP, card_w(), 64.0, false);
        kb::draw_box(
            &mut face,
            slot_i18n::t(lang, "device.quick.bluetooth.unsupported"),
            20.0,
            14.0,
            SIDE,
            SWITCH_TOP,
            card_w(),
            64.0,
            sw::ink_dim(),
        );
        hint(&mut face, lang);
        return face;
    }
    if !view.known {
        card_at(&mut face, SIDE, SWITCH_TOP, card_w(), 64.0, false);
        kb::draw_box(
            &mut face,
            slot_i18n::t(lang, "device.quick.bluetooth.reading"),
            20.0,
            14.0,
            SIDE,
            SWITCH_TOP,
            card_w(),
            64.0,
            sw::ink_dim(),
        );
        hint(&mut face, lang);
        return face;
    }

    switch_row(&mut face, view.on, view.selected == 0, lang);
    status_line(&mut face, view, lang);

    if !view.on {
        centred_message(&mut face, slot_i18n::t(lang, "device.quick.bluetooth.off"));
        hint(&mut face, lang);
        return face;
    }
    if view.rows.is_empty() {
        centred_message(&mut face, slot_i18n::t(lang, "device.quick.bluetooth.none"));
    }

    let take = list_rows();
    let start = if view.rows.len() > take {
        view.offset.min(view.rows.len() - take)
    } else {
        0
    };
    for (i, entry) in view.rows.iter().enumerate().skip(start).take(take) {
        let row = i - start;
        let y = LIST_TOP + row as f32 * (ROW_H + ROW_GAP);
        device_row(&mut face, y, entry, view.selected == i + 1);
    }
    hint(&mut face, lang);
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
    kb::draw_left(face, title, 30.0, 18.0, 420.0, 32.0, 44.0, 38.0, sw::ink());
}

fn hint(face: &mut UndoFace, lang: Language) {
    use crate::plate::{draw_hint_bar, HintCap};
    draw_hint_bar(
        face,
        SIDE,
        hint_top(),
        card_w(),
        &[
            (
                HintCap::Key("A"),
                slot_i18n::t(lang, "device.quick.bluetooth.key_connect"),
            ),
            (
                HintCap::Key("Y"),
                slot_i18n::t(lang, "device.quick.bluetooth.key_scan"),
            ),
            (
                HintCap::Key("X"),
                slot_i18n::t(lang, "device.quick.bluetooth.key_forget"),
            ),
            (
                HintCap::Key("B"),
                slot_i18n::t(lang, "device.quick.bluetooth.key_back"),
            ),
        ],
    );
}

fn accent() -> [u8; 4] {
    [sw::accent()[0], sw::accent()[1], sw::accent()[2], 0xff]
}

fn accent_ink() -> [u8; 3] {
    sw::accent()
}

fn card_at(face: &mut UndoFace, x: f32, y: f32, w: f32, h: f32, selected: bool) {
    if selected {
        sw::fill_round(face, x, y, w, h, 11.0, sw::selected());
        sw::fill_round(face, x - 8.0, y + 12.0, 3.0, 24.0, 2.0, accent());
    }
}

fn switch_row(face: &mut UndoFace, on: bool, selected: bool, lang: Language) {
    card_at(face, SIDE, SWITCH_TOP, card_w(), SWITCH_H, selected);
    let ink = if selected {
        sw::ink_selected()
    } else {
        sw::ink()
    };
    kb::draw_left(
        face,
        slot_i18n::t(lang, "device.quick.bluetooth.title"),
        22.0,
        15.0,
        300.0,
        SIDE + 20.0,
        SWITCH_TOP,
        SWITCH_H,
        ink,
    );
    let rail_x = out_w() as f32 - SIDE - 24.0 - RAIL_W;
    let rail_y = SWITCH_TOP + (SWITCH_H - RAIL_H) / 2.0;
    let track = if on { accent() } else { RAIL_OFF };
    sw::fill_round(face, rail_x, rail_y, RAIL_W, RAIL_H, RAIL_H / 2.0, track);
    let knob_y = rail_y + (RAIL_H - KNOB) / 2.0;
    let knob_x = if on {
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

/// The one-line activity/error strip under the switch.
fn status_line(face: &mut UndoFace, view: &BtPanelView, lang: Language) {
    let (text, ink) = if let Some(message) = view.error {
        (
            slot_i18n::t_args(
                lang,
                "device.quick.bluetooth.error",
                &[("message", message)],
            ),
            accent_ink(),
        )
    } else if let Some(busy) = view.busy {
        (busy.to_string(), sw::ink())
    } else if view.scanning {
        (
            slot_i18n::t(lang, "device.quick.bluetooth.scanning").to_string(),
            sw::ink_dim(),
        )
    } else if !view.status.is_empty() {
        (view.status.to_string(), sw::ink_dim())
    } else {
        (String::new(), sw::ink_dim())
    };
    if !text.is_empty() {
        kb::draw_left(
            face,
            &text,
            16.0,
            12.0,
            card_w() - 40.0,
            SIDE + 12.0,
            STATUS_TOP,
            STATUS_H,
            ink,
        );
    }
}

fn centred_message(face: &mut UndoFace, text: &str) {
    kb::draw_box(
        face,
        text,
        21.0,
        15.0,
        SIDE,
        LIST_TOP,
        card_w(),
        100.0,
        sw::ink_dim(),
    );
}

fn device_row(face: &mut UndoFace, y: f32, entry: &BtEntry, selected: bool) {
    card_at(face, SIDE, y, card_w(), ROW_H, selected);
    if entry.connected && !selected {
        kb::fill(face, SIDE + 9.0, y + 10.0, 3.0, ROW_H - 20.0, accent());
    }
    let ink = if selected {
        sw::ink_selected()
    } else {
        sw::ink()
    };
    let dim = if entry.unsupported {
        sw::ink_dim()
    } else if selected {
        [0x55, 0x55, 0x5d]
    } else {
        sw::ink_dim()
    };
    kb::draw_left(
        face,
        &entry.name,
        21.0,
        15.0,
        card_w() - 190.0,
        SIDE + 20.0,
        y,
        ROW_H,
        ink,
    );
    right_text(
        face,
        &entry.detail,
        14.0,
        12.0,
        160.0,
        SIDE + card_w() - 18.0,
        y,
        ROW_H,
        dim,
    );
}

#[allow(clippy::too_many_arguments)]
fn right_text(
    face: &mut UndoFace,
    text: &str,
    max_px: f32,
    min_px: f32,
    max_w: f32,
    right: f32,
    y: f32,
    h: f32,
    colour: [u8; 3],
) {
    let (line, px) = kb::fit_line(text, max_w, max_px, min_px);
    let ink = kb::ink_width(&line, px);
    let x = (right - ink).max(0.0);
    kb::draw_left(face, &line, px, px, max_w, x, y, h, colour);
}

/// Blend a dialog face (with transparent dim/card pixels) over the panel.
fn blit_over(dst: &mut UndoFace, src: &UndoFace) {
    if src.w != dst.w || src.h != dst.h {
        return;
    }
    for (d, s) in dst.rgba.chunks_exact_mut(4).zip(src.rgba.chunks_exact(4)) {
        let a = s[3] as u32;
        if a == 0 {
            continue;
        }
        if a == 255 {
            d.copy_from_slice(s);
            continue;
        }
        let inv = 255 - a;
        for c in 0..3 {
            d[c] = ((s[c] as u32 * a + d[c] as u32 * inv + 127) / 255) as u8;
        }
        d[3] = 255;
    }
}
