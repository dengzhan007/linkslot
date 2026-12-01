//! The connected pair/four-player status page.
//!
//! This is deliberately close to `room_panel`: same card language, same seat
//! colours.  Unlike the room page it is not a lobby — there is no ready state
//! or start button, only the live link and one way out.

use crate::draw::{OUT_H, OUT_W};
use crate::keyboard as kb;
use crate::plate::UndoFace;
use crate::room_panel::seat_colour;
use crate::switch_style as sw;
use crate::text;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LinkStatusMode {
    #[default]
    Pair,
    Four,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct LinkStatusSeat {
    pub seat: u8,
    pub name: String,
    /// "主机" / "本机" / "对方".
    pub role: String,
    pub own: bool,
    pub connected: bool,
    pub game: String,
    pub sync: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct LinkStatusView {
    pub mode: LinkStatusMode,
    pub title: String,
    pub subtitle: String,
    pub badge: String,
    pub badge_warm: bool,
    pub seats: Vec<LinkStatusSeat>,
    /// Label/value pairs.  Pair pages use a two-column block; four-player
    /// pages use one compact row.
    pub info: Vec<(String, String)>,
    pub status: String,
    pub action: String,
    pub hint: String,
    pub footer: String,
}

const SIDE: f32 = 28.0;
const CARD_W: f32 = 324.0;

pub fn link_status(view: &LinkStatusView) -> UndoFace {
    let mut face = kb::blank(OUT_W, OUT_H, sw::bg());
    kb::draw_text(&mut face, &view.title, 27.0, SIDE, 18.0, sw::ink());
    kb::draw_text(&mut face, &view.subtitle, 14.0, SIDE, 52.0, sw::ink_dim());
    if !view.badge.is_empty() {
        let ink = if view.badge_warm {
            [0xF2, 0xB8, 0x4B]
        } else {
            [0x5B, 0xD6, 0xA2]
        };
        let fill = if view.badge_warm {
            [0x2E, 0x24, 0x18, 0xFF]
        } else {
            [0x20, 0x2A, 0x26, 0xFF]
        };
        let w = text_width(&view.badge, 13.0) + 28.0;
        let x = OUT_W as f32 - SIDE - w;
        sw::fill_round(&mut face, x, 16.0, w, 26.0, 13.0, fill);
        draw_centred(&mut face, &view.badge, 13.0, x + w / 2.0, 23.0, ink);
    }

    match view.mode {
        LinkStatusMode::Pair => pair_cards(&mut face, view),
        LinkStatusMode::Four => four_cards(&mut face, view),
    }

    if view.mode == LinkStatusMode::Pair {
        info_block(&mut face, view, 266.0, 102.0, 2);
        status_line(&mut face, view, 382.0);
        action_button(&mut face, view, 378.0);
        kb::draw_text(&mut face, &view.hint, 12.0, SIDE, 448.0, sw::ink_dim());
        footer(&mut face, view, 448.0);
    } else {
        info_strip(&mut face, view, 342.0);
        status_line(&mut face, view, 402.0);
        action_button(&mut face, view, 396.0);
        kb::draw_text(&mut face, &view.hint, 12.0, SIDE, 458.0, sw::ink_dim());
        footer(&mut face, view, 458.0);
    }
    face
}

fn pair_cards(face: &mut UndoFace, view: &LinkStatusView) {
    for index in 0..2 {
        let x = SIDE + index as f32 * (CARD_W + 16.0);
        let seat = view.seats.get(index).cloned().unwrap_or_else(|| LinkStatusSeat {
            seat: (index + 1) as u8,
            ..LinkStatusSeat::default()
        });
        seat_card(face, x, 92.0, 150.0, &seat, true);
    }
}

fn four_cards(face: &mut UndoFace, view: &LinkStatusView) {
    for index in 0..4 {
        let col = index % 2;
        let row = index / 2;
        let x = SIDE + col as f32 * (CARD_W + 16.0);
        let y = 84.0 + row as f32 * 128.0;
        let seat = view.seats.get(index).cloned().unwrap_or_else(|| LinkStatusSeat {
            seat: (index + 1) as u8,
            ..LinkStatusSeat::default()
        });
        seat_card(face, x, y, 118.0, &seat, false);
    }
}

fn seat_card(face: &mut UndoFace, x: f32, y: f32, h: f32, seat: &LinkStatusSeat, large: bool) {
    let colour = seat_colour(seat.seat);
    sw::fill_round(face, x, y, CARD_W, h, 12.0, rgba(colour));
    sw::fill_round(
        face,
        x + 2.0,
        y + 2.0,
        CARD_W - 4.0,
        h - 4.0,
        10.0,
        sw::surface(),
    );
    let badge = if large { 40.0 } else { 34.0 };
    let badge_y = y + if large { 18.0 } else { 14.0 };
    sw::fill_round(face, x + 18.0, badge_y, badge, badge, badge / 2.0, rgba(colour));
    draw_centred(
        face,
        &format!("P{}", seat.seat),
        if large { 15.0 } else { 12.0 },
        x + 18.0 + badge / 2.0,
        badge_y + badge / 2.0 + 1.0,
        [20, 20, 24],
    );
    let name_x = x + 18.0 + badge + 12.0;
    let name_size = if large { 21.0 } else { 18.0 };
    kb::draw_text(face, &seat.name, name_size, name_x, y + 16.0, sw::ink());
    let dot = if seat.connected {
        [0x5B, 0xD6, 0xA2, 0xFF]
    } else {
        [0xF2, 0xB8, 0x4B, 0xFF]
    };
    sw::fill_round(face, name_x, y + 42.0, 6.0, 6.0, 3.0, dot);
    kb::draw_text(face, &seat.role, 12.0, name_x + 12.0, y + 37.0, sw::ink_dim());
    if !seat.role.is_empty() {
        let tag = if seat.own { "本机" } else { "对方" };
        let w = text_width(tag, 10.0) + 16.0;
        let tx = x + CARD_W - 16.0 - w;
        sw::fill_round(face, tx, y + 12.0, w, 20.0, 10.0, dim(colour));
        draw_centred(face, tag, 10.0, tx + w / 2.0, y + 21.0, [244, 244, 246]);
    }
    let split = if large { y + 70.0 } else { y + 64.0 };
    dot_row(face, x + 16.0, split, x + CARD_W - 16.0);
    let row1 = if large { y + 80.0 } else { y + 73.0 };
    let row2 = if large { y + 111.0 } else { y + 94.0 };
    kb::draw_text(face, "游戏", 10.0, x + 16.0, row1, sw::ink_dim());
    kb::draw_text(face, &seat.game, 11.0, x + 56.0, row1, sw::ink());
    kb::draw_text(face, "同步", 10.0, x + 16.0, row2, sw::ink_dim());
    kb::draw_text(face, &seat.sync, 11.0, x + 56.0, row2, [0x5B, 0xD6, 0xA2]);
}

fn dot_row(face: &mut UndoFace, x0: f32, y: f32, x1: f32) {
    let mut x = x0;
    while x < x1 {
        let end = (x + 6.0).min(x1);
        line(face, x, y, end, y, [0x4A, 0x4A, 0x54, 0xFF]);
        x += 11.0;
    }
}

fn info_block(face: &mut UndoFace, view: &LinkStatusView, y: f32, h: f32, columns: usize) {
    sw::fill_round(face, SIDE, y, OUT_W as f32 - SIDE * 2.0, h, 12.0, [0x1F, 0x1F, 0x25, 0xFF]);
    kb::draw_text(face, "连接信息", 13.0, SIDE + 18.0, y + 16.0, sw::ink_dim());
    let col_w = 326.0;
    for (index, (label, value)) in view.info.iter().take(4).enumerate() {
        let col = index % columns;
        let row = index / columns;
        let x = SIDE + 18.0 + col as f32 * col_w;
        let row_y = y + 40.0 + row as f32 * 30.0;
        kb::draw_text(face, label, 11.0, x, row_y, sw::ink_dim());
        kb::draw_text(face, value, 13.0, x + 52.0, row_y - 1.0, sw::ink());
    }
}

fn info_strip(face: &mut UndoFace, view: &LinkStatusView, y: f32) {
    sw::fill_round(face, SIDE, y, OUT_W as f32 - SIDE * 2.0, 48.0, 12.0, [0x1F, 0x1F, 0x25, 0xFF]);
    kb::draw_text(face, "连接信息", 11.0, SIDE + 18.0, y + 17.0, sw::ink_dim());
    let mut x = SIDE + 112.0;
    for (label, value) in view.info.iter().take(4) {
        kb::draw_text(face, label, 10.0, x, y + 18.0, sw::ink_dim());
        kb::draw_text(face, value, 11.0, x + 34.0, y + 17.0, sw::ink());
        x += 132.0;
    }
}

fn status_line(face: &mut UndoFace, view: &LinkStatusView, y: f32) {
    sw::fill_round(face, SIDE + 2.0, y + 5.0, 6.0, 6.0, 3.0, [0x5B, 0xD6, 0xA2, 0xFF]);
    kb::draw_text(face, &view.status, 13.0, SIDE + 18.0, y, [0xCD, 0xCD, 0xD4]);
}

fn action_button(face: &mut UndoFace, view: &LinkStatusView, y: f32) {
    if view.action.is_empty() {
        return;
    }
    // The same flat accent pill as the four-seat room page and the end-link
    // dialog.  It used to be a hardcoded maroon block with four 1 px straight
    // lines acting as a frame: straight lines cannot follow the pill's corners,
    // so the capsule read as a rounded square and the colour ignored the theme.
    sw::fill_round(face, 424.0, y, 268.0, 46.0, 23.0, rgba(sw::accent()));
    draw_centred(face, &view.action, 16.0, 558.0, y + 12.0, sw::ink());
}

fn footer(face: &mut UndoFace, view: &LinkStatusView, y: f32) {
    if view.footer.is_empty() {
        return;
    }
    kb::draw_text(face, &view.footer, 12.0, 300.0, y, [0x5F, 0x5F, 0x69]);
}

fn text_width(s: &str, px: f32) -> f32 {
    let Some(font) = text::label_font() else {
        return 0.0;
    };
    text::line_width(font, s, px, text::tracking(px))
}

fn draw_centred(face: &mut UndoFace, s: &str, px: f32, cx: f32, top: f32, colour: [u8; 3]) {
    let x = cx - text_width(s, px) / 2.0;
    kb::draw_text(face, s, px, x.round(), top, colour);
}

fn rgba([r, g, b]: [u8; 3]) -> [u8; 4] {
    [r, g, b, 0xFF]
}

fn dim([r, g, b]: [u8; 3]) -> [u8; 4] {
    [
        (r as u16 * 45 / 100) as u8,
        (g as u16 * 45 / 100) as u8,
        (b as u16 * 45 / 100) as u8,
        0xFF,
    ]
}

fn line(face: &mut UndoFace, x0: f32, y0: f32, x1: f32, y1: f32, colour: [u8; 4]) {
    let steps = ((x1 - x0).abs().max((y1 - y0).abs())).max(1.0) as u32;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let x = (x0 + (x1 - x0) * t).round() as i32;
        let y = (y0 + (y1 - y0) * t).round() as i32;
        if x < 0 || y < 0 || x >= face.w as i32 || y >= face.h as i32 {
            continue;
        }
        let at = ((y as u32 * face.w + x as u32) * 4) as usize;
        face.rgba[at..at + 4].copy_from_slice(&colour);
    }
}
