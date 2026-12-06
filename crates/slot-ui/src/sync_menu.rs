//! The on-device WebDAV "sync method" screen, drawn in the same charcoal /
//! white-card / red-accent language as the Wi-Fi and Quick menus.
//!
//! The switch action is intentionally not available until the app reports a
//! successful connection test for the highlighted profile.  That gate lives in
//! the app; this module only renders `can_switch` and `test_ready`.

use crate::canvas::{out_h, out_w};
use slot_gfx::{Draw};
use slot_i18n::Language;

use crate::keyboard as kb;
use crate::plate::UndoFace;
use crate::switch_style as sw;

pub struct SyncMenuRow<'a> {
    pub name: &'a str,
    pub detail: &'a str,
    pub active: bool,
    pub password_set: bool,
}

pub struct SyncMenuView<'a> {
    pub rows: &'a [SyncMenuRow<'a>],
    pub selected: usize,
    /// True when the highlighted profile is a change that may be tested.
    pub test_ready: bool,
    pub testing: bool,
    /// True when the current profile is already the active one.
    pub active: bool,
    pub can_switch: bool,
    pub status: Option<&'a str>,
    pub error: Option<&'a str>,
    /// First use: no WebDAV profile has been filled in yet.  The page tells the
    /// user to start the Web service instead of showing an empty list.
    pub needs_setup: bool,
}

const SIDE: f32 = 24.0;
fn card_w() -> f32 {
    out_w() as f32 - 2.0 * SIDE
}
const STATUS_TOP: f32 = 92.0;
const STATUS_H: f32 = 34.0;
const LIST_TOP: f32 = 134.0;

/// 480 高的表单在更高画布上整体下移居中（Wide/640 上为 0）。
fn tall() -> f32 {
    crate::layout::tall_offset()
}

fn list_top() -> f32 {
    LIST_TOP + tall()
}

/// 可见配置行数：方屏多一行（4 行 + 操作块仍放得下）。
fn list_rows() -> usize {
    if crate::canvas::out_h() > 520 {
        LIST_ROWS + 1
    } else {
        LIST_ROWS
    }
}

/// 多出来的那一行把下面的测试/开关块再往下推一格。
fn extra_rows_shift() -> f32 {
    (list_rows() - LIST_ROWS) as f32 * (ROW_H + ROW_GAP)
}

fn test_top() -> f32 {
    TEST_TOP + tall() + extra_rows_shift()
}

fn switch_top() -> f32 {
    SWITCH_TOP + tall() + extra_rows_shift()
}
const LIST_ROWS: usize = 3;
const ROW_H: f32 = 56.0;
const ROW_GAP: f32 = 8.0;
const TEST_TOP: f32 = 330.0;
const SWITCH_TOP: f32 = 388.0;
const ACTION_H: f32 = 48.0;

pub fn sync_menu_face(view: &SyncMenuView, lang: Language) -> UndoFace {
    let mut face = UndoFace {
        rgba: vec![0u8; (out_w() * out_h() * 4) as usize],
        w: out_w(),
        h: out_h(),
    };
    fill(&mut face, 0.0, 0.0, out_w() as f32, out_h() as f32, sw::bg());
    fill(&mut face, 28.0, 40.0, out_w() as f32 - 56.0, 1.0, sw::surface_border());
    kb::draw_left(
        &mut face,
        slot_i18n::t(lang, "device.quick.sync.title"),
        30.0,
        18.0,
        480.0,
        32.0,
        44.0,
        38.0,
        sw::ink(),
    );

    if view.needs_setup {
        kb::draw_left(
            &mut face,
            slot_i18n::t(lang, "device.quick.sync.empty"),
            21.0,
            15.0,
            card_w() - 36.0,
            SIDE + 18.0,
            list_top() + 14.0,
            32.0,
            sw::ink(),
        );
        kb::draw_left(
            &mut face,
            slot_i18n::t(lang, "device.quick.sync.step_web"),
            16.0,
            12.0,
            card_w() - 36.0,
            SIDE + 18.0,
            list_top() + 56.0,
            26.0,
            sw::ink(),
        );
        kb::draw_left(
            &mut face,
            slot_i18n::t(lang, "device.quick.sync.step_wifi"),
            14.0,
            11.0,
            card_w() - 36.0,
            SIDE + 18.0,
            list_top() + 88.0,
            22.0,
            sw::ink_dim(),
        );
        kb::draw_left(
            &mut face,
            slot_i18n::t(lang, "device.quick.sync.step_open"),
            14.0,
            11.0,
            card_w() - 36.0,
            SIDE + 18.0,
            list_top() + 114.0,
            22.0,
            sw::ink_dim(),
        );
        action_card(&mut face, lang, test_top(), "A", slot_i18n::t(lang, "device.quick.sync.start_web"), true, true);
        kb::draw_box(
            &mut face,
            slot_i18n::t(lang, "device.quick.sync.start_hint"),
            15.0,
            12.0,
            SIDE,
            446.0,
            card_w(),
            22.0,
            sw::ink_dim(),
        );
        return face;
    }

    // Status / error card.
    let (status, ink) = if let Some(error) = view.error {
        (error, accent_ink())
    } else if let Some(status) = view.status {
        (status, sw::ink())
    } else if view.testing {
        (slot_i18n::t(lang, "device.quick.sync.testing"), sw::ink())
    } else if view.test_ready {
        (slot_i18n::t(lang, "device.quick.sync.press_test"), sw::ink_dim())
    } else {
        (slot_i18n::t(lang, "device.quick.sync.test_other"), sw::ink_dim())
    };
    kb::draw_left(
        &mut face,
        status,
        15.0,
        12.0,
        card_w(),
        SIDE,
        STATUS_TOP,
        STATUS_H,
        ink,
    );

    if view.rows.is_empty() {
        kb::draw_box(
            &mut face,
            slot_i18n::t(lang, "device.quick.sync.need_webdav"),
            19.0,
            13.0,
            SIDE,
            list_top(),
            card_w(),
            120.0,
            sw::ink_dim(),
        );
    } else {
        let start = if view.rows.len() > list_rows() {
            view.selected
                .saturating_sub(list_rows() - 1)
                .min(view.rows.len() - list_rows())
        } else {
            0
        };
        for (at, row) in view.rows.iter().enumerate().skip(start).take(list_rows()) {
            let y = list_top() + (at - start) as f32 * (ROW_H + ROW_GAP);
            let selected = at == view.selected;
            card(&mut face, y, ROW_H, selected);
            let row_ink = if selected { sw::ink_selected() } else { sw::ink() };
            let dim = if selected {
                [0x55, 0x55, 0x5d]
            } else {
                sw::ink_dim()
            };
            kb::draw_left(
                &mut face,
                row.name,
                20.0,
                15.0,
                270.0,
                SIDE + 20.0,
                y + 5.0,
                26.0,
                row_ink,
            );
            kb::draw_left(
                &mut face,
                row.detail,
                14.0,
                11.0,
                340.0,
                SIDE + 20.0,
                y + 34.0,
                20.0,
                dim,
            );
            // The row's right edge carries "当前" for the active profile and
            // the password state for every profile; each is right-aligned so a
            // longer password label cannot print over the current-profile tag.
            let right = SIDE + card_w() - 18.0;
            let current = if row.active {
                slot_i18n::t(lang, "device.quick.sync.current")
            } else {
                ""
            };
            let current_w = kb::ink_width(current, 14.0);
            if row.active {
                draw_right(&mut face, current, 14.0, right, y, ROW_H, row_ink);
            }
            let lock = if row.password_set { slot_i18n::t(lang, "device.quick.sync.password_set") } else { slot_i18n::t(lang, "device.quick.sync.no_password") };
            let lock_right = if row.active {
                right - current_w - 16.0
            } else {
                right
            };
            draw_right(&mut face, lock, 14.0, lock_right, y, ROW_H, dim);
        }
    }

    // The test action is the primary one (A, and the gate for everything else);
    // the switch stays neutral until the app has a successful test token for
    // that exact profile.
    action_card(
        &mut face,
        lang,
        test_top(),
        "A",
        if view.testing {
            slot_i18n::t(lang, "device.quick.sync.testing_short")
        } else {
            slot_i18n::t(lang, "device.quick.sync.test")
        },
        view.test_ready || view.testing,
        true,
    );
    let switch_text = if view.active {
        slot_i18n::t(lang, "device.quick.sync.active")
    } else {
        slot_i18n::t(lang, "device.quick.sync.switch")
    };
    action_card(
        &mut face,
        lang,
        switch_top(),
        "X",
        switch_text,
        view.can_switch,
        false,
    );

    crate::plate::draw_hint_bar(
        &mut face,
        SIDE,
        out_h() as f32 - 34.0,
        card_w(),
        &[
            (
                crate::plate::HintCap::VerticalArrows,
                slot_i18n::t(lang, "device.quick.sync.key_select"),
            ),
            (crate::plate::HintCap::Key("A"), slot_i18n::t(lang, "device.quick.sync.key_test")),
            (crate::plate::HintCap::Key("X"), slot_i18n::t(lang, "device.quick.sync.key_switch")),
            (crate::plate::HintCap::Key("B"), slot_i18n::t(lang, "device.quick.sync.key_back")),
        ],
    );
    face
}

fn card(face: &mut UndoFace, y: f32, h: f32, selected: bool) {
    if !selected {
        return;
    }
    sw::fill_round(face, SIDE, y, card_w(), h, 11.0, sw::selected());
    sw::fill_round(face, SIDE - 8.0, y + (h - 24.0) / 2.0, 3.0, 24.0, 2.0, accent());
}

/// Draw one fitted line right-aligned to `right` and clipped to the face.
fn draw_right(
    face: &mut UndoFace,
    value: &str,
    px: f32,
    right: f32,
    y: f32,
    h: f32,
    ink: [u8; 3],
) {
    if value.is_empty() {
        return;
    }
    let (line, px) = kb::fit_line(value, 220.0, px, 11.0);
    let w = kb::ink_width(&line, px);
    let top = y + ((h - kb::line_height(px)) / 2.0).max(0.0);
    kb::draw_text(face, &line, px, (right - w).max(0.0), top, ink);
}

#[allow(clippy::too_many_arguments)]
fn action_card(
    face: &mut UndoFace,
    lang: Language,
    y: f32,
    key: &str,
    label: &str,
    enabled: bool,
    primary: bool,
) {
    // One hierarchy for the whole app: the primary action is a flat accent
    // block with white ink, any other action is a neutral card on `surface`,
    // and a disabled action is the same card with a faded edge and dim ink.
    // (This used to fill the *secondary* action and leave the primary as a bare
    // outline, so the hierarchy read exactly backwards, and the disabled state
    // was a hardcoded near-black slab.)
    let (fill, border, ink, key_ink) = if !enabled {
        (
            sw::bg(),
            Some(fade(sw::surface_border(), 0x66)),
            sw::ink_dim(),
            sw::ink_dim(),
        )
    } else if primary {
        (accent(), None, sw::ink(), sw::ink())
    } else {
        (sw::surface(), Some(sw::surface_border()), sw::ink(), accent_ink())
    };
    let action = sw::rounded_face(card_w() as u32, ACTION_H as u32, 10.0, fill, border);
    blit(face, &action, SIDE, y);
    kb::draw_left(face, key, 16.0, 12.0, 24.0, SIDE + 20.0, y, ACTION_H, key_ink);
    kb::draw_left(
        face,
        label,
        19.0,
        14.0,
        card_w() - 76.0,
        SIDE + 52.0,
        y,
        ACTION_H,
        ink,
    );
    if !enabled {
        kb::draw_left(
            face,
            slot_i18n::t(lang, "device.quick.sync.locked"),
            13.0,
            11.0,
            44.0,
            SIDE + card_w() - 78.0,
            y,
            ACTION_H,
            sw::ink_dim(),
        );
    }
}

/// The same colour with a different alpha — for edges that should read as
/// "present but off" without inventing a second grey.
fn fade([r, g, b, _]: [u8; 4], alpha: u8) -> [u8; 4] {
    [r, g, b, alpha]
}

fn accent() -> [u8; 4] {
    [sw::accent()[0], sw::accent()[1], sw::accent()[2], 0xff]
}

fn accent_ink() -> [u8; 3] {
    [sw::accent()[0], sw::accent()[1], sw::accent()[2]]
}

fn fill(face: &mut UndoFace, x: f32, y: f32, w: f32, h: f32, colour: [u8; 4]) {
    let x0 = x.round().max(0.0) as u32;
    let y0 = y.round().max(0.0) as u32;
    let x1 = (x + w).round().min(face.w as f32) as u32;
    let y1 = (y + h).round().min(face.h as f32) as u32;
    for py in y0..y1 {
        for px in x0..x1 {
            let at = ((py * face.w + px) * 4) as usize;
            face.rgba[at..at + 4].copy_from_slice(&colour);
        }
    }
}

fn blit(dst: &mut UndoFace, src: &UndoFace, x: f32, y: f32) {
    let (x, y) = (x.round() as u32, y.round() as u32);
    for row in 0..src.h {
        for col in 0..src.w {
            let dx = x + col;
            let dy = y + row;
            if dx >= dst.w || dy >= dst.h {
                continue;
            }
            let from = ((row * src.w + col) * 4) as usize;
            let to = ((dy * dst.w + dx) * 4) as usize;
            let sa = src.rgba[from + 3] as f32 / 255.0;
            if sa >= 1.0 {
                dst.rgba[to..to + 4].copy_from_slice(&src.rgba[from..from + 4]);
                continue;
            }
            if sa <= 0.0 {
                continue;
            }
            let da = dst.rgba[to + 3] as f32 / 255.0;
            let out_a = sa + da * (1.0 - sa);
            if out_a <= 0.0 {
                continue;
            }
            for channel in 0..3 {
                let src_c = src.rgba[from + channel] as f32 / 255.0;
                let dst_c = dst.rgba[to + channel] as f32 / 255.0;
                dst.rgba[to + channel] =
                    (((src_c * sa + dst_c * da * (1.0 - sa)) / out_a) * 255.0)
                        .round()
                        .clamp(0.0, 255.0) as u8;
            }
            dst.rgba[to + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
}

/// A tiny draw-list helper for callers that want to lay the panel over an
/// existing frame without uploading a texture (currently the frontend uploads
/// the full face, but tests use this to assert the dimensions).
pub fn draw_sync_menu(tex: Option<slot_gfx::TexId>, out: &mut Vec<Draw>) {
    let Some(tex) = tex else {
        return;
    };
    out.push(Draw::Tex {
        x: 0.0,
        y: 0.0,
        w: out_w() as f32,
        h: out_h() as f32,
        tex,
        alpha: 1.0,
    });
}
