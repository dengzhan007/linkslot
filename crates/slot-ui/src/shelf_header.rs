//! Shelf v2's header and centred game title.
//!
//! The header is deliberately a text face rather than a row of widgets: the
//! shelf rail changes with the library, but the frontend can upload one
//! texture and keep the draw list stable.

use crate::keyboard as kb;
use crate::plate::UndoFace;
use crate::switch_style as sw;

pub const HEADER_W: u32 = 664;
pub const HEADER_H: u32 = 60;
pub const SHELF_TITLE_W: u32 = 664;
pub const SHELF_TITLE_H: u32 = 52;

/// One shelf tab: the already-localised label and whether it is the active
/// rack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RailItem {
    pub label: String,
    pub active: bool,
}

impl RailItem {
    pub fn new(label: impl Into<String>, active: bool) -> Self {
        Self {
            label: label.into(),
            active,
        }
    }
}

/// The top band: a brass rule and `游戏库`, the rail beneath it, and the item
/// count at the far right.  In folder mode `folder` replaces the rail.
pub fn header(title: &str, rail: &[RailItem], count: &str, folder: Option<&str>) -> UndoFace {
    let mut face = kb::blank(HEADER_W, HEADER_H, [0, 0, 0, 0]);
    if face.w == 0 {
        return face;
    }

    let accent = sw::accent();
    kb::fill(&mut face, 0.0, 2.0, 4.0, 16.0, [accent[0], accent[1], accent[2], 255]);
    kb::draw_box(&mut face, title, 18.0, 13.0, 12.0, 0.0, 360.0, 22.0, sw::ink());

    if !count.is_empty() {
        let w = kb::ink_width(count, 9.0);
        kb::draw_text(
            &mut face,
            count,
            9.0,
            HEADER_W as f32 - w,
            2.0,
            sw::ink_dim(),
        );
    }

    match folder {
        Some(folder) => {
            let (line, px) = kb::fit_line(folder, 600.0, 13.0, 10.0);
            kb::draw_text(&mut face, &line, px, 2.0, 30.0, sw::ink_dim());
        }
        None => {
            let mut x = 2.0;
            let mut active_underline: Option<(f32, f32)> = None;
            for item in rail {
                let (line, px) = kb::fit_line(&item.label, 88.0, 11.0, 9.0);
                let w = kb::ink_width(&line, px);
                if x + w > HEADER_W as f32 - 8.0 {
                    break;
                }
                let ink = if item.active { sw::ink() } else { sw::ink_dim() };
                kb::draw_text(&mut face, &line, px, x, 32.0, ink);
                if item.active {
                    active_underline = Some((x, w));
                }
                x += w + 16.0;
            }
            if let Some((x, w)) = active_underline {
                let accent = sw::accent();
                kb::fill(
                    &mut face,
                    x,
                    55.0,
                    w,
                    2.0,
                    [accent[0], accent[1], accent[2], 255],
                );
            }
        }
    }

    face
}

/// The centred title above the selected cart: game name on top, platform and
/// playtime on the meta line.
pub fn game_title(title: &str, meta: &str) -> UndoFace {
    let mut face = kb::blank(SHELF_TITLE_W, SHELF_TITLE_H, [0, 0, 0, 0]);
    if title.is_empty() && meta.is_empty() {
        return face;
    }
    kb::draw_box(
        &mut face,
        title,
        22.0,
        18.0,
        12.0,
        0.0,
        SHELF_TITLE_W as f32 - 24.0,
        27.0,
        sw::ink(),
    );
    kb::draw_box(
        &mut face,
        meta,
        10.0,
        9.0,
        12.0,
        27.0,
        SHELF_TITLE_W as f32 - 24.0,
        18.0,
        sw::ink_dim(),
    );
    face
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inked(face: &UndoFace) -> bool {
        face.rgba.chunks(4).any(|px| px[3] > 0)
    }

    #[test]
    fn the_header_draws_a_title_rail_and_count() {
        let rail = [
            RailItem::new("最近", false),
            RailItem::new("GBA", true),
            RailItem::new("GB", false),
        ];
        let face = header("游戏库", &rail, "128 TITLES", None);
        assert_eq!((face.w, face.h), (HEADER_W, HEADER_H));
        assert!(inked(&face));
    }

    #[test]
    fn folder_mode_replaces_the_rail_with_a_breadcrumb() {
        let rail = [RailItem::new("GBA", true)];
        let shelf = header("游戏库", &rail, "1 TITLES", None);
        let folder = header("文件夹模式", &rail, "1 TITLES", Some("动作 / 角色扮演"));
        assert_ne!(shelf.rgba, folder.rgba);
        assert!(inked(&folder));
    }

    #[test]
    fn an_empty_title_face_is_transparent() {
        let face = game_title("", "");
        assert!(face.rgba.chunks(4).all(|px| px[3] == 0));
        assert!(inked(&game_title("银河战士 融合", "GBA · 12 小时")));
    }
}
