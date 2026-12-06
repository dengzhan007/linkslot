//! The arcade service door, drawn as one 720×480 face in the same Warm
//! charcoal / cream-capsule / red-accent language as the quick menu.
//!
//! The door only opens from the PCB rack, so this page is static: the app
//! builds [`ServiceView`], the frontend bakes one face when the view changes and
//! [`crate::app`] simply paints it.  Keeping the whole page in one face means
//! every rounded card, toggle and status pill gets proper antialiasing without
//! adding new GPU primitives; the confirmation dialog is stamped on top of the
//! same face.

use crate::canvas::{out_h, out_w};
use slot_i18n::Language;

use crate::keyboard as kb;
use crate::menu_icon;
use crate::plate::{
    arrows_hint_face, hint_face_sized, stamp, vertical_arrows_hint_face, UndoFace, HINT_EDGE,
};
use crate::quick_menu::{Badge, MenuIcon};
use crate::service_dialog::{service_confirm_face, ServiceConfirmView};
use crate::switch_style as sw;
use crate::text;

pub fn page_w() -> f32 {
    out_w() as f32
}

pub fn page_h() -> f32 {
    out_h() as f32
}
const SIDE: f32 = 24.0;
fn content_w() -> f32 {
    crate::layout::row_w()
}
const TITLE_PX: f32 = 24.0;
const SUBTITLE_PX: f32 = 12.0;
const TAB_PX: f32 = 14.0;
const TAB_H: f32 = 30.0;
const TAB_Y: f32 = 76.0;
const SECTION_Y: f32 = 112.0;

/// 480 高的表单在更高画布上整体下移居中（Wide/640 上为 0）。
fn tall() -> f32 {
    crate::layout::tall_offset()
}

fn section_y() -> f32 {
    SECTION_Y + tall()
}

fn row_top() -> f32 {
    ROW_TOP + tall()
}

fn dip_row_top() -> f32 {
    DIP_ROW_TOP + tall()
}
const ROW_TOP: f32 = 134.0;
const ROW_H: f32 = 56.0;
const ROW_PITCH: f32 = 62.0;
const STATUS_Y: f32 = 352.0;
const STATUS_H: f32 = 44.0;
/// 页脚提示行顶边：Wide 上 440。
fn footer_y() -> f32 {
    out_h() as f32 - 40.0
}
const BOARD_CARD_H: f32 = 170.0;
const BOARD_ACTION_Y: f32 = 318.0;
const INFO_CARD_H: f32 = 150.0;
const INFO_NOTE_Y: f32 = 292.0;
const DIP_ROW_TOP: f32 = 134.0;
const DIP_ROW_H: f32 = 48.0;
const DIP_PITCH: f32 = 54.0;
const DIP_NOTE_Y: f32 = 376.0;
const DIP_WINDOW: usize = 6;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ServiceIcon {
    Coin,
    Load,
    Save,
    Eject,
    Chip,
    Dip,
}

impl ServiceIcon {
    fn menu(self) -> MenuIcon {
        match self {
            ServiceIcon::Coin => MenuIcon::Coin,
            ServiceIcon::Load => MenuIcon::Load,
            ServiceIcon::Save => MenuIcon::Save,
            ServiceIcon::Eject => MenuIcon::Eject,
            ServiceIcon::Chip => MenuIcon::Chip,
            ServiceIcon::Dip => MenuIcon::Dip,
        }
    }
}

/// Colour role of a status dot/value.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ServiceTone {
    #[default]
    Neutral,
    Good,
    Bad,
    Muted,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ServiceRowView {
    pub icon: ServiceIcon,
    pub label: String,
    pub value: String,
    pub on: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ServiceStatusCell {
    pub label: String,
    pub value: String,
    pub tone: ServiceTone,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ServiceFileStatus {
    Found,
    Missing,
    NotNeeded,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ServiceInfoLine {
    pub text: String,
    pub status: Option<ServiceFileStatus>,
    /// Secondary explanation line (10.5 px instead of 12 px).
    pub small: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ServiceEmpty {
    pub title: String,
    pub body: String,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ServiceBoardView {
    pub title: String,
    pub meta: String,
    pub chip: String,
    pub chip_tone: ServiceTone,
    pub launches_label: String,
    pub launches: String,
    pub last_label: String,
    pub last: String,
    pub set: String,
    pub slot: String,
    pub action: String,
    pub action_note: String,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ServiceInfoView {
    pub title: String,
    pub subtitle: String,
    pub badge: Option<String>,
    pub large_title: bool,
    pub lines: Vec<ServiceInfoLine>,
    pub note: String,
    pub empty: Option<ServiceEmpty>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ServiceDipView {
    pub bits: Vec<bool>,
    pub note: String,
    pub empty: Option<ServiceEmpty>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ServiceConfirmUi {
    pub question: String,
    pub choices: Vec<String>,
    pub selected: usize,
}

/// Everything the face painter needs; also the cache key used by `frontend`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ServiceView {
    pub page: usize,
    pub title: String,
    pub service: String,
    pub subtitle: String,
    pub tabs: Vec<String>,
    pub section: String,
    pub section_meta: Option<String>,
    /// Overview switches.
    pub rows: Vec<ServiceRowView>,
    pub note: Option<String>,
    /// Overview status strip (core / BIOS / JAMMA).
    pub status: Vec<ServiceStatusCell>,
    pub board: Option<ServiceBoardView>,
    pub info: Option<ServiceInfoView>,
    pub dip: Option<ServiceDipView>,
    pub focus: usize,
    pub dirty: bool,
    pub confirm: Option<ServiceConfirmUi>,
}

impl ServiceView {
    pub fn tab_count(&self) -> usize {
        self.tabs.len().max(1)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy)]
enum Hint {
    Key(&'static str),
    UpDown,
    LeftRight,
}

fn accent4() -> [u8; 4] {
    let c = sw::accent();
    [c[0], c[1], c[2], 255]
}

fn ink4() -> [u8; 4] {
    let c = sw::ink();
    [c[0], c[1], c[2], 255]
}

fn selected4() -> [u8; 4] {
    sw::selected()
}

fn mix3(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        (a[0] as f32 * t + b[0] as f32 * (1.0 - t)).round() as u8,
        (a[1] as f32 * t + b[1] as f32 * (1.0 - t)).round() as u8,
        (a[2] as f32 * t + b[2] as f32 * (1.0 - t)).round() as u8,
    ]
}

fn mix4(fg: [u8; 3], bg: [u8; 4], t: f32) -> [u8; 4] {
    let m = mix3(fg, [bg[0], bg[1], bg[2]], t);
    [m[0], m[1], m[2], 255]
}

fn fill(face: &mut UndoFace, x: f32, y: f32, w: f32, h: f32, colour: [u8; 4]) {
    kb::fill(face, x, y, w, h, colour);
}

/// A round card on the surface, or the cream selection capsule.
fn card(face: &mut UndoFace, x: f32, y: f32, w: f32, h: f32, r: f32, selected: bool) {
    if selected {
        sw::fill_round(face, x, y, w, h, r, selected4());
    } else {
        sw::fill_round(face, x, y, w, h, r, sw::surface_border());
        sw::fill_round(
            face,
            x + 1.0,
            y + 1.0,
            (w - 2.0).max(0.0),
            (h - 2.0).max(0.0),
            (r - 1.0).max(0.0),
            sw::surface(),
        );
    }
}

fn line_text(
    face: &mut UndoFace,
    text: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    max_px: f32,
    min_px: f32,
    colour: [u8; 3],
    align: Align,
) {
    let upper = text.to_uppercase();
    if upper.is_empty() {
        return;
    }
    match align {
        Align::Left => kb::draw_left(face, &upper, max_px, min_px, w, x, y, h, colour),
        Align::Center => kb::draw_box(face, &upper, max_px, min_px, x, y, w, h, colour),
        Align::Right => {
            let (line, px) = kb::fit_line(&upper, w, max_px, min_px);
            let ink = kb::ink_width(&line, px);
            let top = y + ((h - kb::line_height(px)) / 2.0).max(0.0);
            kb::draw_text(face, &line, px, x + w - ink, top, colour);
        }
    }
}

fn note_text(
    face: &mut UndoFace,
    text: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    max_px: f32,
    min_px: f32,
) {
    let upper = text.to_uppercase();
    if upper.is_empty() {
        return;
    }
    let mut px = max_px;
    let mut lines = text::wrap_lines(&upper, px, w);
    while px > min_px && lines.len() > 2 {
        px -= 1.0;
        lines = text::wrap_lines(&upper, px, w);
    }
    lines.truncate(2);
    let line_h = kb::line_height(px);
    let block = line_h * lines.len() as f32;
    let mut top = y + ((h - block) / 2.0).max(0.0);
    for line in lines {
        kb::draw_text(face, &line, px, x, top, sw::ink_dim());
        top += line_h;
    }
}

fn icon(face: &mut UndoFace, icon: ServiceIcon, x: f32, y: f32, colour: [u8; 3]) {
    let glyph = menu_icon::glyph(icon.menu(), Badge::None, colour, 34);
    stamp(face, &glyph, x.round() as i32, y.round() as i32);
}

fn toggle(face: &mut UndoFace, x: f32, y: f32, on: bool) {
    if on {
        sw::fill_round(face, x, y, 46.0, 24.0, 12.0, accent4());
        sw::fill_round(face, x + 25.0, y + 3.0, 18.0, 18.0, 9.0, ink4());
    } else {
        sw::fill_round(face, x, y, 46.0, 24.0, 12.0, sw::surface_border());
        sw::fill_round(face, x + 3.0, y + 3.0, 18.0, 18.0, 9.0, ink4());
    }
}

fn dip_switch(face: &mut UndoFace, x: f32, y: f32, on: bool) {
    if on {
        sw::fill_round(face, x, y, 40.0, 22.0, 4.0, accent4());
        sw::fill_round(face, x + 21.0, y + 3.0, 16.0, 16.0, 2.0, ink4());
    } else {
        sw::fill_round(face, x, y, 40.0, 22.0, 4.0, sw::surface_border());
        sw::fill_round(face, x + 3.0, y + 3.0, 16.0, 16.0, 2.0, ink4());
    }
}

/// A small rounded status chip (JAMMA state, BIOS file state, core count).
fn chip(face: &mut UndoFace, x: f32, y: f32, label: &str, tone: ServiceTone) {
    let upper = label.to_uppercase();
    let w = 19.0 + kb::ink_width(&upper, 10.0) + 14.0;
    let (outer, inner, text_colour, dot) = match tone {
        ServiceTone::Good => (
            mix4(sw::success(), sw::surface(), 0.35),
            mix4(sw::success(), sw::surface(), 0.12),
            mix3(sw::success(), sw::ink(), 0.35),
            Some(sw::success()),
        ),
        ServiceTone::Bad => (
            accent4(),
            mix4(sw::accent(), sw::surface(), 0.12),
            sw::accent(),
            Some(sw::accent()),
        ),
        ServiceTone::Muted => (sw::surface_border(), sw::surface(), sw::ink_dim(), None),
        ServiceTone::Neutral => (sw::surface_border(), sw::surface(), sw::ink(), None),
    };
    sw::fill_round(face, x, y, w, 22.0, 11.0, outer);
    sw::fill_round(face, x + 1.0, y + 1.0, w - 2.0, 20.0, 10.0, inner);
    if let Some(dot) = dot {
        sw::fill_round(
            face,
            x + 12.0,
            y + 8.0,
            6.0,
            6.0,
            3.0,
            [dot[0], dot[1], dot[2], 255],
        );
    }
    kb::draw_text(face, &upper, 10.0, x + 19.0, y + 5.0, text_colour);
}

fn header(face: &mut UndoFace, view: &ServiceView, lang: Language) {
    fill(face, 0.0, 0.0, page_w(), 2.0, accent4());

    let title = view.title.to_uppercase();
    kb::draw_left(
        face,
        &title,
        TITLE_PX,
        20.0,
        420.0,
        SIDE,
        11.0,
        30.0,
        sw::ink(),
    );
    let title_w = kb::ink_width(&title, TITLE_PX);
    let service = view.service.to_uppercase();
    if !service.is_empty() {
        kb::draw_text(face, &service, 9.5, SIDE + title_w + 10.0, 20.0, sw::meta());
    }
    line_text(
        face,
        &view.subtitle,
        SIDE,
        42.0,
        600.0,
        18.0,
        SUBTITLE_PX,
        10.0,
        sw::ink_dim(),
        Align::Left,
    );
    let meta = format!("{:02} / {:02}", view.page + 1, view.tab_count());
    line_text(
        face,
        &meta,
        560.0,
        10.0,
        136.0,
        24.0,
        12.0,
        10.0,
        sw::meta(),
        Align::Right,
    );

    if view.dirty {
        let label = slot_i18n::t(lang, "device.app.arcade.service.unsaved_chip");
        let text_w = kb::ink_width(label, 11.0);
        let w = 20.0 + 6.0 + 7.0 + text_w;
        let x = SIDE + content_w() - w;
        let y = 40.0;
        sw::fill_round(face, x, y, w, 22.0, 11.0, accent4());
        sw::fill_round(
            face,
            x + 1.0,
            y + 1.0,
            w - 2.0,
            20.0,
            10.0,
            mix4(sw::accent(), sw::bg(), 0.16),
        );
        sw::fill_round(face, x + 13.0, y + 8.0, 6.0, 6.0, 3.0, accent4());
        kb::draw_text(
            face,
            label,
            11.0,
            x + 22.0,
            y + 5.0,
            mix3(sw::accent(), sw::ink(), 0.18),
        );
    }

    fill(face, SIDE, 66.0, content_w(), 1.0, sw::surface_border());
}

fn tabs(face: &mut UndoFace, view: &ServiceView) {
    let mut x = SIDE;
    for (index, label) in view.tabs.iter().enumerate() {
        let upper = label.to_uppercase();
        let width = kb::ink_width(&upper, TAB_PX) + 24.0;
        if index == view.page {
            sw::fill_round(face, x, TAB_Y, width, TAB_H, 15.0, selected4());
            kb::draw_box(
                face,
                &upper,
                TAB_PX,
                12.0,
                x,
                TAB_Y,
                width,
                TAB_H,
                sw::ink_selected(),
            );
        } else {
            sw::fill_round(face, x, TAB_Y, width, TAB_H, 15.0, sw::surface());
            kb::draw_box(
                face,
                &upper,
                TAB_PX,
                12.0,
                x,
                TAB_Y,
                width,
                TAB_H,
                sw::ink_dim(),
            );
        }
        x += width + 6.0;
    }
}

fn section(face: &mut UndoFace, view: &ServiceView) {
    line_text(
        face,
        &view.section,
        SIDE,
        section_y(),
        400.0,
        12.0,
        10.0,
        9.0,
        sw::ink_dim(),
        Align::Left,
    );
    if let Some(meta) = &view.section_meta {
        line_text(
            face,
            meta,
            296.0,
            section_y(),
            400.0,
            12.0,
            10.0,
            9.0,
            sw::meta(),
            Align::Right,
        );
    }
}

fn overview(face: &mut UndoFace, view: &ServiceView) {
    for (index, row) in view.rows.iter().enumerate() {
        let y = row_top() + index as f32 * ROW_PITCH;
        let selected = index == view.focus;
        card(face, SIDE, y, content_w(), ROW_H, 11.0, selected);
        if selected {
            sw::fill_round(face, 16.0, y + 14.0, 3.0, 28.0, 1.5, accent4());
        }
        let ink = if selected {
            sw::ink_selected()
        } else {
            sw::ink()
        };
        icon(face, row.icon, 40.0, y + 11.0, ink);
        line_text(
            face,
            &row.label,
            88.0,
            y,
            500.0,
            ROW_H,
            21.0,
            16.0,
            ink,
            Align::Left,
        );
        let value_ink = if selected {
            sw::ink_selected_dim()
        } else {
            sw::ink_dim()
        };
        line_text(
            face,
            &row.value,
            520.0,
            y,
            96.0,
            ROW_H,
            13.0,
            11.0,
            value_ink,
            Align::Right,
        );
        toggle(face, 630.0, y + 16.0, row.on);
    }

    if let Some(note) = &view.note {
        sw::fill_round(face, 80.0, 320.0, 3.0, 12.0, 1.5, accent4());
        note_text(face, note, 88.0, 312.0, 608.0, 28.0, 12.0, 10.0);
    }

    card(face, SIDE, STATUS_Y, content_w(), STATUS_H, 10.0, false);
    for divider in [248.0, 472.0] {
        fill(
            face,
            divider,
            STATUS_Y + 11.0,
            1.0,
            22.0,
            sw::surface_border(),
        );
    }
    for (index, cell) in view.status.iter().take(3).enumerate() {
        let x = 40.0 + index as f32 * 224.0;
        line_text(
            face,
            &cell.label,
            x,
            356.0,
            200.0,
            12.0,
            10.0,
            9.0,
            sw::meta(),
            Align::Left,
        );
        let (dot, value_ink) = match cell.tone {
            ServiceTone::Good => (Some(sw::success()), sw::ink()),
            ServiceTone::Bad => (Some(sw::accent()), sw::accent()),
            ServiceTone::Muted => (None, sw::ink_dim()),
            ServiceTone::Neutral => (None, sw::ink()),
        };
        let mut value_x = x;
        if let Some(dot) = dot {
            sw::fill_round(
                face,
                x + 3.0,
                375.0,
                6.0,
                6.0,
                3.0,
                [dot[0], dot[1], dot[2], 255],
            );
            value_x += 11.0;
        }
        line_text(
            face,
            &cell.value,
            value_x,
            370.0,
            200.0,
            16.0,
            13.0,
            11.0,
            value_ink,
            Align::Left,
        );
    }
}

fn board(face: &mut UndoFace, board: &ServiceBoardView) {
    card(face, SIDE, row_top(), content_w(), BOARD_CARD_H, 12.0, false);
    line_text(
        face,
        &board.title,
        44.0,
        144.0,
        500.0,
        36.0,
        26.0,
        18.0,
        sw::ink(),
        Align::Left,
    );
    let chip_w = 19.0 + kb::ink_width(&board.chip.to_uppercase(), 10.0) + 14.0;
    chip(
        face,
        SIDE + content_w() - 16.0 - chip_w,
        150.0,
        &board.chip,
        board.chip_tone,
    );
    line_text(
        face,
        &board.meta,
        44.0,
        176.0,
        500.0,
        24.0,
        13.0,
        10.0,
        sw::ink_dim(),
        Align::Left,
    );
    fill(face, 44.0, 208.0, 632.0, 1.0, sw::surface_border());

    line_text(
        face,
        &board.launches_label,
        44.0,
        218.0,
        180.0,
        12.0,
        10.0,
        9.0,
        sw::meta(),
        Align::Left,
    );
    line_text(
        face,
        &board.launches,
        44.0,
        234.0,
        180.0,
        28.0,
        22.0,
        16.0,
        sw::ink(),
        Align::Left,
    );
    line_text(
        face,
        &board.last_label,
        224.0,
        218.0,
        180.0,
        12.0,
        10.0,
        9.0,
        sw::meta(),
        Align::Left,
    );
    line_text(
        face,
        &board.last,
        224.0,
        234.0,
        300.0,
        28.0,
        14.0,
        11.0,
        sw::ink(),
        Align::Left,
    );
    line_text(
        face,
        &board.set,
        44.0,
        268.0,
        500.0,
        16.0,
        10.5,
        9.0,
        sw::ink_dim(),
        Align::Left,
    );
    line_text(
        face,
        &board.slot,
        560.0,
        268.0,
        116.0,
        16.0,
        10.5,
        9.0,
        sw::ink_dim(),
        Align::Right,
    );

    let y = BOARD_ACTION_Y;
    card(face, SIDE, y, content_w(), ROW_H, 11.0, true);
    sw::fill_round(face, 16.0, y + 14.0, 3.0, 28.0, 1.5, accent4());
    icon(face, ServiceIcon::Eject, 40.0, y + 11.0, sw::ink_selected());
    line_text(
        face,
        &board.action,
        88.0,
        y,
        500.0,
        ROW_H,
        18.0,
        14.0,
        sw::ink_selected(),
        Align::Left,
    );
    sw::fill_round(face, 634.0, y + 18.0, 20.0, 20.0, 5.0, ink4());
    kb::draw_box(
        face,
        "A",
        13.5,
        13.5,
        634.0,
        y + 18.0,
        20.0,
        20.0,
        sw::ink_selected(),
    );

    sw::fill_round(face, 80.0, 386.0, 3.0, 12.0, 1.5, accent4());
    note_text(
        face,
        &board.action_note,
        88.0,
        380.0,
        608.0,
        24.0,
        11.0,
        9.0,
    );
}

fn info(face: &mut UndoFace, view: &ServiceInfoView, lang: Language) {
    card(face, SIDE, row_top(), content_w(), INFO_CARD_H, 12.0, false);
    if let Some(empty) = &view.empty {
        icon(face, ServiceIcon::Chip, 343.0, 158.0, sw::ink());
        line_text(
            face,
            &empty.title,
            SIDE,
            190.0,
            content_w(),
            32.0,
            18.0,
            14.0,
            sw::ink(),
            Align::Center,
        );
        line_text(
            face,
            &empty.body,
            SIDE,
            226.0,
            content_w(),
            24.0,
            11.0,
            9.0,
            sw::ink_dim(),
            Align::Center,
        );
        return;
    }

    icon(face, ServiceIcon::Chip, 42.0, 150.0, sw::ink());
    let title_px = if view.large_title { 22.0 } else { 18.0 };
    line_text(
        face,
        &view.title,
        92.0,
        149.0,
        480.0,
        36.0,
        title_px,
        16.0,
        sw::ink(),
        Align::Left,
    );
    line_text(
        face,
        &view.subtitle,
        92.0,
        177.0,
        480.0,
        22.0,
        10.5,
        9.0,
        sw::ink_dim(),
        Align::Left,
    );
    if let Some(badge) = &view.badge {
        let upper = badge.to_uppercase();
        let w = kb::ink_width(&upper, 10.5) + 18.0;
        let x = SIDE + content_w() - 16.0 - w;
        sw::fill_round(face, x, 150.0, w, 22.0, 11.0, sw::surface_border());
        sw::fill_round(face, x + 1.0, 151.0, w - 2.0, 20.0, 10.0, sw::surface());
        kb::draw_box(face, &upper, 10.5, 9.0, x, 150.0, w, 22.0, sw::ink_dim());
    }
    fill(face, 44.0, 210.0, 632.0, 1.0, sw::surface_border());

    for (index, line) in view.lines.iter().enumerate() {
        let cy = 232.0 + index as f32 * 30.0;
        match line.status {
            Some(status) => {
                line_text(
                    face,
                    &line.text,
                    44.0,
                    cy - 8.0,
                    480.0,
                    16.0,
                    11.0,
                    9.0,
                    sw::ink(),
                    Align::Left,
                );
                let (label, tone) = match status {
                    ServiceFileStatus::Found => (
                        slot_i18n::t(lang, "device.app.arcade.service.present"),
                        ServiceTone::Good,
                    ),
                    ServiceFileStatus::Missing => (
                        slot_i18n::t(lang, "device.app.arcade.service.missing"),
                        ServiceTone::Bad,
                    ),
                    ServiceFileStatus::NotNeeded => (
                        slot_i18n::t(lang, "device.app.arcade.service.not_needed"),
                        ServiceTone::Muted,
                    ),
                };
                let pill_w = 19.0 + kb::ink_width(&label.to_uppercase(), 10.0) + 14.0;
                chip(
                    face,
                    SIDE + content_w() - 20.0 - pill_w,
                    cy - 10.0,
                    label,
                    tone,
                );
            }
            None => {
                let colour = if line.small { sw::ink_dim() } else { sw::ink() };
                let px = if line.small { 10.5 } else { 12.0 };
                line_text(
                    face,
                    &line.text,
                    44.0,
                    cy - 10.0,
                    632.0,
                    20.0,
                    px,
                    9.0,
                    colour,
                    Align::Left,
                );
            }
        }
    }

    if !view.note.is_empty() {
        sw::fill_round(face, 80.0, 298.0, 3.0, 12.0, 1.5, accent4());
        note_text(face, &view.note, 88.0, INFO_NOTE_Y, 608.0, 24.0, 11.0, 9.0);
    }
}

fn dip(face: &mut UndoFace, view: &ServiceDipView, focus: usize, lang: Language) {
    let bits_len = view.bits.len();
    if bits_len == 0 {
        let meta = slot_i18n::t(lang, "device.app.arcade.service.dip_bits").replace("{n}", "0");
        line_text(
            face,
            &meta,
            296.0,
            section_y(),
            400.0,
            12.0,
            10.0,
            9.0,
            sw::meta(),
            Align::Right,
        );
    }
    if let Some(empty) = &view.empty {
        card(face, SIDE, row_top(), content_w(), INFO_CARD_H, 12.0, false);
        icon(face, ServiceIcon::Dip, 343.0, 158.0, sw::ink());
        line_text(
            face,
            &empty.title,
            SIDE,
            190.0,
            content_w(),
            32.0,
            18.0,
            14.0,
            sw::ink(),
            Align::Center,
        );
        line_text(
            face,
            &empty.body,
            SIDE,
            226.0,
            content_w(),
            24.0,
            11.0,
            9.0,
            sw::ink_dim(),
            Align::Center,
        );
        return;
    }

    let len = view.bits.len();
    if len == 0 {
        return;
    }
    let take = len.min(DIP_WINDOW);
    let start = if len <= DIP_WINDOW {
        0
    } else {
        focus.saturating_sub(take - 1).min(len - take)
    };
    let meta = if len > DIP_WINDOW {
        format!("{}–{} / {}", start + 1, start + take, len)
    } else {
        slot_i18n::t(lang, "device.app.arcade.service.dip_bits").replace("{n}", &len.to_string())
    };
    line_text(
        face,
        &meta,
        296.0,
        section_y(),
        400.0,
        12.0,
        10.0,
        9.0,
        sw::meta(),
        Align::Right,
    );
    let focus = focus.min(len - 1);
    for (slot, index) in (start..start + take).enumerate() {
        let y = dip_row_top() + slot as f32 * DIP_PITCH;
        let selected = index == focus;
        card(face, SIDE, y, content_w(), DIP_ROW_H, 11.0, selected);
        if selected {
            sw::fill_round(face, 16.0, y + 11.0, 3.0, 26.0, 1.5, accent4());
        }
        let ink = if selected {
            sw::ink_selected()
        } else {
            sw::ink()
        };
        let value_ink = if selected {
            sw::ink_selected_dim()
        } else {
            sw::ink_dim()
        };
        line_text(
            face,
            &format!("DIP {}", index + 1),
            40.0,
            y,
            500.0,
            DIP_ROW_H,
            18.0,
            14.0,
            ink,
            Align::Left,
        );
        let value = if view.bits[index] {
            slot_i18n::t(lang, "device.app.arcade.service.on")
        } else {
            slot_i18n::t(lang, "device.app.arcade.service.off")
        };
        line_text(
            face,
            value,
            520.0,
            y,
            96.0,
            DIP_ROW_H,
            13.0,
            11.0,
            value_ink,
            Align::Right,
        );
        dip_switch(face, 632.0, y + 13.0, view.bits[index]);
    }

    if !view.note.is_empty() {
        sw::fill_round(face, 80.0, 382.0, 3.0, 12.0, 1.5, accent4());
        note_text(face, &view.note, 88.0, DIP_NOTE_Y, 608.0, 24.0, 11.0, 9.0);
    }
}

fn footer(face: &mut UndoFace, view: &ServiceView, lang: Language) {
    let close = slot_i18n::t(lang, "device.app.arcade.service.close");
    let pages = slot_i18n::t(lang, "device.app.arcade.service.pages");
    let select = slot_i18n::t(lang, "device.app.arcade.service.choose");
    let hints: Vec<(Hint, &'static str)> = match view.page {
        0 => vec![
            (Hint::Key("B"), close),
            (Hint::UpDown, select),
            (
                Hint::Key("A"),
                slot_i18n::t(lang, "device.app.arcade.service.legend_toggle"),
            ),
            (Hint::LeftRight, pages),
        ],
        1 => vec![
            (Hint::Key("B"), close),
            (
                Hint::Key("A"),
                slot_i18n::t(lang, "device.app.arcade.service.save_close"),
            ),
            (Hint::LeftRight, pages),
        ],
        4 => vec![
            (Hint::Key("B"), close),
            (Hint::UpDown, select),
            (
                Hint::Key("A"),
                slot_i18n::t(lang, "device.app.arcade.service.legend_dip"),
            ),
            (Hint::LeftRight, pages),
        ],
        _ => vec![(Hint::Key("B"), close), (Hint::LeftRight, pages)],
    };
    let mut x = 28.0f32;
    for (kind, label) in hints {
        let hint = match kind {
            Hint::Key(key) => hint_face_sized(key, label, 16.0),
            Hint::UpDown => vertical_arrows_hint_face(label),
            Hint::LeftRight => arrows_hint_face(label),
        };
        stamp(face, &hint, x.round() as i32, footer_y().round() as i32);
        x += hint.w as f32 - HINT_EDGE as f32 + 14.0;
    }
}

pub fn service_page_face(view: &ServiceView, lang: Language) -> UndoFace {
    let mut face = kb::blank(out_w(), out_h(), sw::bg());
    header(&mut face, view, lang);
    tabs(&mut face, view);
    section(&mut face, view);
    match view.page {
        0 => overview(&mut face, view),
        1 => {
            if let Some(board_view) = &view.board {
                board(&mut face, board_view);
            }
        }
        2 | 3 => {
            if let Some(info_view) = &view.info {
                info(&mut face, info_view, lang);
            }
        }
        4 => {
            if let Some(dip_view) = &view.dip {
                dip(&mut face, dip_view, view.focus, lang);
            }
        }
        _ => {}
    }
    footer(&mut face, view, lang);
    if let Some(confirm) = &view.confirm {
        let dialog = service_confirm_face(
            &ServiceConfirmView {
                question: &confirm.question,
                choices: &confirm.choices,
                selected: confirm.selected,
            },
            lang,
        );
        stamp(&mut face, &dialog, 0, 0);
    }
    face
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(page: usize) -> ServiceView {
        ServiceView {
            page,
            title: "服务模式".to_string(),
            service: "SERVICE".to_string(),
            subtitle: "NEON FIGHTER · NEO GEO · JAMMA PCB".to_string(),
            tabs: ["概览", "基板", "BIOS", "核心", "DIP 开关"]
                .iter()
                .map(|label| label.to_string())
                .collect(),
            section: "本机设置".to_string(),
            section_meta: Some("改动在关闭时保存".to_string()),
            rows: vec![
                ServiceRowView {
                    icon: ServiceIcon::Coin,
                    label: "免费游玩".to_string(),
                    value: "关".to_string(),
                    on: false,
                },
                ServiceRowView {
                    icon: ServiceIcon::Load,
                    label: "自动加载存档".to_string(),
                    value: "开".to_string(),
                    on: true,
                },
                ServiceRowView {
                    icon: ServiceIcon::Save,
                    label: "退出保存存档".to_string(),
                    value: "开".to_string(),
                    on: true,
                },
            ],
            note: Some("开机时自动读入上次的即时存档；关闭则从空机启动。".to_string()),
            status: vec![
                ServiceStatusCell {
                    label: "核心".to_string(),
                    value: "FBNeo".to_string(),
                    tone: ServiceTone::Neutral,
                },
                ServiceStatusCell {
                    label: "BIOS".to_string(),
                    value: "已找到".to_string(),
                    tone: ServiceTone::Good,
                },
                ServiceStatusCell {
                    label: "JAMMA".to_string(),
                    value: "空槽".to_string(),
                    tone: ServiceTone::Muted,
                },
            ],
            board: None,
            info: None,
            dip: None,
            focus: 1,
            dirty: false,
            confirm: None,
        }
    }

    fn board_view() -> ServiceView {
        let mut view = view(1);
        view.section = "当前基板".to_string();
        view.section_meta = Some("只读信息".to_string());
        view.rows.clear();
        view.note = None;
        view.status.clear();
        view.board = Some(ServiceBoardView {
            title: "NEON FIGHTER".to_string(),
            meta: "NEO GEO · 1996 · 1-2P · 横屏 4:3".to_string(),
            chip: "JAMMA · 空槽".to_string(),
            chip_tone: ServiceTone::Muted,
            launches_label: "开机次数".to_string(),
            launches: "12".to_string(),
            last_label: "上次开机".to_string(),
            last: "2026-12-02 21:40".to_string(),
            set: "SET: NEONFIGHTER · FBNEO".to_string(),
            slot: "PCB 架 03".to_string(),
            action: "关闭服务门（回到 PCB 架）".to_string(),
            action_note: "关闭服务门回到 PCB 架；开机次数和 DIP 记录都会保留。".to_string(),
        });
        view
    }

    fn info_view(page: usize, bios: bool) -> ServiceView {
        let mut view = view(page);
        view.section = if bios { "BIOS 槽" } else { "核心槽" }.to_string();
        view.section_meta = Some("只读页".to_string());
        view.rows.clear();
        view.note = None;
        view.status.clear();
        view.info = Some(if bios {
            ServiceInfoView {
                title: "NEO GEO BIOS".to_string(),
                subtitle: "缺 BIOS 时游戏无法启动".to_string(),
                badge: None,
                large_title: false,
                lines: ["BIOS/FBNEO/NEOGEO.ZIP", "BIOS/NEOGEO.ZIP"]
                    .iter()
                    .map(|path| ServiceInfoLine {
                        text: path.to_string(),
                        status: Some(ServiceFileStatus::Found),
                        small: false,
                    })
                    .collect(),
                note: "把 NEOGEO.ZIP 放进 BIOS/ 目录；此页只读，B 返回。".to_string(),
                empty: None,
            }
        } else {
            ServiceInfoView {
                title: "FBNEO".to_string(),
                subtitle: "当前核心 · 唯一内置核心".to_string(),
                badge: Some("1 / 1".to_string()),
                large_title: true,
                lines: vec![
                    ServiceInfoLine {
                        text: "当前版本仅内置 FBNEO，不可切换。".to_string(),
                        status: None,
                        small: false,
                    },
                    ServiceInfoLine {
                        text: "换核心需要系统包提供第二个核心。".to_string(),
                        status: None,
                        small: true,
                    },
                ],
                note: "核心随系统包更新；此页只读，B 返回。".to_string(),
                empty: None,
            }
        });
        view
    }

    fn dip_view() -> ServiceView {
        let mut view = view(4);
        view.section = "DIP 开关组".to_string();
        view.section_meta = None;
        view.rows.clear();
        view.note = None;
        view.status.clear();
        view.focus = 1;
        view.dip = Some(ServiceDipView {
            bits: vec![true, false, true, false],
            note: "核心只报告位数，不提供每位含义；A 拨动，B 保存后下次启动生效。".to_string(),
            empty: None,
        });
        view
    }

    fn write_png(dir: &std::path::Path, name: &str, face: &UndoFace) {
        let file = std::fs::File::create(dir.join(name)).expect("create preview");
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), face.w, face.h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .expect("png header")
            .write_image_data(&face.rgba)
            .expect("png data");
    }

    #[test]
    fn preview_faces_when_requested() {
        let Ok(dir) = std::env::var("SERVICE_PREVIEW_DIR") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).expect("preview dir");
        let overview = view(0);
        let mut dirty = overview.clone();
        dirty.dirty = true;
        dirty.focus = 2;
        dirty.confirm = Some(ServiceConfirmUi {
            question: "有未保存的改动".to_string(),
            choices: vec![
                "保存并关闭".to_string(),
                "放弃".to_string(),
                "取消".to_string(),
            ],
            selected: 0,
        });
        for (name, page) in [
            ("service-overview.png", overview),
            ("service-dirty.png", dirty),
            ("service-board.png", board_view()),
            ("service-bios.png", info_view(2, true)),
            ("service-core.png", info_view(3, false)),
            ("service-dip.png", dip_view()),
        ] {
            let face = service_page_face(&page, Language::ZhCn);
            write_png(&dir, name, &face);
        }
        println!("wrote service previews to {}", dir.display());
    }

    #[test]
    fn the_selected_row_is_the_cream_capsule() {
        let face = service_page_face(&view(0), Language::ZhCn);
        let at = |x: f32, y: f32| {
            let i = ((y as u32 * face.w + x as u32) * 4) as usize;
            [
                face.rgba[i],
                face.rgba[i + 1],
                face.rgba[i + 2],
                face.rgba[i + 3],
            ]
        };
        let selected = at(400.0, 134.0 + 62.0 + 28.0);
        assert_eq!(
            [selected[0], selected[1], selected[2]],
            [sw::selected()[0], sw::selected()[1], sw::selected()[2]],
            "the focused row is not the cream capsule"
        );
        let plain = at(400.0, 134.0 + 28.0);
        assert_eq!(
            [plain[0], plain[1], plain[2]],
            [sw::surface()[0], sw::surface()[1], sw::surface()[2]],
            "an unselected row got a fill"
        );
        assert_eq!(at(4.0, 4.0)[3], 255, "the page face must be opaque");
    }

    #[test]
    fn the_dirty_chip_only_shows_when_dirty() {
        let mut dirty = view(0);
        dirty.dirty = true;
        let clean_face = service_page_face(&view(0), Language::ZhCn);
        let dirty_face = service_page_face(&dirty, Language::ZhCn);
        assert_ne!(
            clean_face.rgba, dirty_face.rgba,
            "the dirty chip did not draw"
        );
        let at = |face: &UndoFace, x: f32, y: f32| {
            let i = ((y as u32 * face.w + x as u32) * 4) as usize;
            [face.rgba[i], face.rgba[i + 1], face.rgba[i + 2]]
        };
        let chip = at(&dirty_face, 660.0, 51.0);
        assert_ne!(
            chip,
            at(&clean_face, 660.0, 51.0),
            "the dirty chip is invisible"
        );
    }
}
