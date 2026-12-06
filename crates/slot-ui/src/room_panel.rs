//! The four-seat Famicom room page.
//!
//! This is deliberately built from the same charcoal cards and brass accent as
//! the rest of the device UI rather than introducing a second lobby style.  The
//! app supplies already-localised labels and a tiny state enum; this module only
//! lays the page out.

use crate::canvas::{out_h, out_w};
use crate::keyboard as kb;
use crate::plate::UndoFace;
use crate::switch_style as sw;
use crate::text;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum RoomSeatState {
    #[default]
    Empty,
    Loading,
    Ready,
    Mismatch,
    Synced,
    Lost,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct RoomSeatView {
    pub seat: u8,
    pub name: String,
    pub status: String,
    /// "主机" / "本机" / empty.
    pub tag: String,
    /// Draw the host/local ring and badge in the accent colour.
    pub accent: bool,
    pub state: RoomSeatState,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct RoomActionView {
    /// The key cap, e.g. "A" / "Y" / "B" / "M".
    pub key: String,
    pub label: String,
    /// The primary action gets the accent block; the rest are menu cards.
    pub primary: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct RoomPanelView {
    pub title: String,
    pub subtitle: String,
    /// e.g. "2 / 4".
    pub badge: String,
    pub badge_warm: bool,
    pub cards: Vec<RoomSeatView>,
    /// Menu-style action cards.  When non-empty these replace the legacy
    /// centred `action` pill.
    pub actions: Vec<RoomActionView>,
    /// Button text for the host; empty for a joiner.  Kept as the fallback for
    /// callers that have not moved to `actions` yet.
    pub action: String,
    /// The quiet line above the action / footer.
    pub status: String,
    /// Bottom hint, e.g. "B 返回游戏".
    pub hint: String,
    /// 0..=3, the card with the golden selection ring (host only).
    pub selected: usize,
    /// 2 for a pair link, 4 for a Famicom room.  The page draws only this many
    /// cards, so a 2P link no longer shows two phantom seats.
    pub capacity: u8,
}

/// Each controller gets its own colour so the four cards can be told apart
/// even before the names are read.  P1 keeps the device accent red.
pub fn seat_colour(seat: u8) -> [u8; 3] {
    match seat {
        // Fixed seat identity, not the theme accent: P1 must stay the same
        // red on every link page and in both themes.
        1 => [0xC4, 0x3B, 0x32],
        2 => [0x41, 0x8F, 0xD6],
        3 => [0x45, 0xB0, 0x72],
        4 => [0xC9, 0x9A, 0x3B],
        _ => [0x5A, 0x5A, 0x64],
    }
}

fn seat_colour_dim(seat: u8) -> [u8; 4] {
    let [r, g, b] = seat_colour(seat);
    [
        (r as u16 * 45 / 100) as u8,
        (g as u16 * 45 / 100) as u8,
        (b as u16 * 45 / 100) as u8,
        0xFF,
    ]
}

const SIDE: f32 = 28.0;
const CARD_W: f32 = 324.0;
const CARD_H: f32 = 112.0;
const CARD_GAP: f32 = 16.0;
const CARD_TOP: f32 = 112.0;
const CARD_RADIUS: f32 = 12.0;

/// 480 高的房间页在更高画布上下移居中（Wide/640 上为 0）。
fn tall() -> f32 {
    crate::layout::tall_offset()
}

pub fn room_panel(view: &RoomPanelView) -> UndoFace {
    let mut face = kb::blank(out_w(), out_h(), sw::bg());
    kb::draw_text(&mut face, &view.title, 27.0, SIDE, 20.0, sw::ink());
    kb::draw_text(&mut face, &view.subtitle, 14.0, SIDE, 58.0, sw::ink_dim());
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
        let x = out_w() as f32 - SIDE - w;
        sw::fill_round(&mut face, x, 20.0, w, 26.0, 13.0, fill);
        draw_centred(&mut face, &view.badge, 13.0, x + w / 2.0, 27.0, ink);
    }

    for index in 0..if view.capacity == 2 { 2 } else { 4 } {
        let col = index % 2;
        let row = index / 2;
        let x = SIDE + col as f32 * (CARD_W + CARD_GAP);
        let y = CARD_TOP + tall() + row as f32 * (CARD_H + CARD_GAP);
        if view.selected == index {
            sw::fill_round(
                &mut face,
                x - 3.0,
                y - 3.0,
                CARD_W + 6.0,
                CARD_H + 6.0,
                CARD_RADIUS + 3.0,
                [0xC9, 0xA8, 0x6A, 0xFF],
            );
        }
        let seat = view.cards.get(index).cloned().unwrap_or_else(|| RoomSeatView {
            seat: (index + 1) as u8,
            name: String::new(),
            status: String::new(),
            tag: String::new(),
            accent: false,
            state: RoomSeatState::Empty,
        });
        draw_card(&mut face, x, y, &seat);
    }

    if !view.status.is_empty() {
        kb::draw_text(&mut face, &view.status, 15.0, SIDE, 356.0 + tall(), sw::ink_dim());
    }
    if !view.actions.is_empty() {
        draw_action_cards(&mut face, &view.actions);
    } else if !view.action.is_empty() {
        // Match the app's primary action card: a flat accent block with white
        // ink, a keycap on the left and the label beside it.  The old centred
        // pill was a second visual language and was hard to read.
        let (key, label) = view
            .action
            .split_once(' ')
            .filter(|(key, _)| key.len() <= 2)
            .unwrap_or(("A", view.action.as_str()));
        let x = SIDE;
        let y = 378.0 + tall();
        let w = out_w() as f32 - 2.0 * SIDE;
        let h = 44.0;
        sw::fill_round(&mut face, x, y, w, h, 10.0, rgba(sw::accent()));
        kb::draw_text(&mut face, key, 16.0, x + 20.0, y + 13.0, sw::ink());
        kb::draw_text(&mut face, label, 16.0, x + 52.0, y + 13.0, sw::ink());
    }
    if !view.hint.is_empty() {
        kb::draw_text(&mut face, &view.hint, 13.0, SIDE, 442.0 + tall(), sw::ink_dim());
    }
    face
}

fn draw_action_cards(face: &mut UndoFace, actions: &[RoomActionView]) {
    // The same hierarchy as the normal menu / sync action cards: one primary
    // accent block, neutral cards for the rest, key cap on the left.
    let n = actions.len().max(1) as f32;
    let gap = 12.0;
    let x0 = SIDE;
    let y = 382.0 + tall();
    let h = 42.0;
    let w = (out_w() as f32 - 2.0 * SIDE - gap * (n - 1.0)) / n;
    for (index, action) in actions.iter().enumerate() {
        let x = x0 + index as f32 * (w + gap);
        let (fill, border, key_ink, label_ink) = if action.primary {
            // The primary action stays the project's red accent block; the
            // other three are cream menu buttons on the dark room page.
            (rgba(sw::accent()), None, sw::ink(), sw::ink())
        } else {
            (
                sw::paper(),
                Some(sw::paper_edge()),
                sw::paper_muted(),
                sw::paper_ink(),
            )
        };
        sw::fill_round(face, x, y, w, h, 10.0, fill);
        if let Some(border) = border {
            sw::fill_round(face, x, y, w, h, 10.0, border);
            sw::fill_round(face, x + 1.0, y + 1.0, w - 2.0, h - 2.0, 9.0, fill);
        }
        kb::draw_text(face, &action.key, 15.0, x + 14.0, y + 13.0, key_ink);
        kb::draw_text(
            face,
            &action.label,
            15.0,
            x + 43.0,
            y + 13.0,
            label_ink,
        );
    }
}

fn draw_card(face: &mut UndoFace, x: f32, y: f32, seat: &RoomSeatView) {
    let empty = seat.state == RoomSeatState::Empty;
    if empty {
        sw::fill_round(face, x, y, CARD_W, CARD_H, CARD_RADIUS, sw::surface());
        draw_empty_border(face, x, y);
    } else {
        // Two fills make a 2 px accent ring on the host / local seat without a
        // separate stroke primitive.
        let ring = if seat.accent {
            rgba(seat_colour(seat.seat))
        } else {
            sw::surface_border()
        };
        sw::fill_round(face, x, y, CARD_W, CARD_H, CARD_RADIUS, ring);
        sw::fill_round(
            face,
            x + 1.0,
            y + 1.0,
            CARD_W - 2.0,
            CARD_H - 2.0,
            CARD_RADIUS - 1.0,
            sw::surface(),
        );
    }

    let badge_x = x + 18.0;
    let badge_y = y + 18.0;
    let badge_fill = if empty {
        [0x2A, 0x2A, 0x30, 0xFF]
    } else {
        rgba(seat_colour(seat.seat))
    };
    sw::fill_round(face, badge_x, badge_y, 38.0, 38.0, 19.0, badge_fill);
    draw_centred(
        face,
        &format!("P{}", seat.seat),
        15.0,
        badge_x + 19.0,
        badge_y + 19.0,
        if empty { sw::ink_dim() } else { sw::ink() },
    );

    let name = &seat.name;
    let name_ink = if empty { sw::ink_dim() } else { sw::ink() };
    kb::draw_text(face, name, 21.0, x + 70.0, y + 20.0, name_ink);
    kb::draw_text(face, &seat.status, 14.0, x + 70.0, y + 52.0, sw::ink_dim());

    if !seat.tag.is_empty() {
        let w = text_width(&seat.tag, 12.0) + 20.0;
        let tx = x + CARD_W - 18.0 - w;
        // 主人/本机的章用的是**固定的座位色**，不随主题走，所以章上的字也得是
        // 固定浅色：跟着 `ink()` 走的话，浅色主题里会变成深字压深红。
        const SEAT_INK: [u8; 3] = [0xf4, 0xf4, 0xf1];
        let (fill, ink) = if seat.accent {
            (seat_colour_dim(seat.seat), SEAT_INK)
        } else {
            (sw::surface_border(), sw::ink())
        };
        sw::fill_round(face, tx, y + 18.0, w, 22.0, 11.0, fill);
        draw_centred(face, &seat.tag, 12.0, tx + w / 2.0, y + 29.0, ink);
    }

    let dot = match seat.state {
        RoomSeatState::Ready | RoomSeatState::Synced => [0x5B, 0xD6, 0xA2, 0xFF],
        RoomSeatState::Loading => [0xF2, 0xB8, 0x4B, 0xFF],
        RoomSeatState::Mismatch | RoomSeatState::Lost => [0xC4, 0x3B, 0x32, 0xFF],
        RoomSeatState::Empty => [0x5A, 0x5A, 0x64, 0xFF],
    };
    sw::fill_round(face, x + CARD_W - 24.0, y + CARD_H - 24.0, 8.0, 8.0, 4.0, dot);
}

fn draw_empty_border(face: &mut UndoFace, x: f32, y: f32) {
    let colour = sw::surface_border();
    let (dash, gap) = (7.0, 5.0);
    let mut px = x;
    while px < x + CARD_W {
        let end = (px + dash).min(x + CARD_W);
        line(face, px, y, end, y, colour);
        px += dash + gap;
    }
    let mut px = x;
    while px < x + CARD_W {
        let end = (px + dash).min(x + CARD_W);
        line(face, px, y + CARD_H - 1.0, end, y + CARD_H - 1.0, colour);
        px += dash + gap;
    }
    let mut py = y;
    while py < y + CARD_H {
        let end = (py + dash).min(y + CARD_H);
        line(face, x, py, x, end, colour);
        line(face, x + CARD_W - 1.0, py, x + CARD_W - 1.0, end, colour);
        py += dash + gap;
    }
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
