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
pub const SHELF_TITLE_H: u32 = 58;
/// A one-line title for tall cartridges that leave no room above the cart.
pub const SHELF_TITLE_COMPACT_H: u32 = 24;

/// 主界面标题带的宽度：左右各留 28，跟着画布走。
///
/// 这里以前写死 664（Wide 的宽度）并固定画在 x=28：640×480 上面比屏幕还宽，
/// 面内文字按 664 居中，整体落到屏幕中心右侧 40 px，标题相对卡带就是歪的。
/// 现在按画布算（Wide 664、640×480 584、方屏 664），画的时候再居中。
pub fn shelf_title_w() -> u32 {
    crate::canvas::out_w().saturating_sub(56)
}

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
        let w = kb::ink_width(count, 10.0);
        kb::draw_text(
            &mut face,
            count,
            10.0,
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
                let (line, px) = kb::fit_line(&item.label, 88.0, 11.0, 10.0);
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

/// Console Flat's flat neighbour tile: 160×160, a 4px colour spine and a cream
/// platform slip.  No image, no filter, no shadow.





/// Legacy warm header: platform chip + `游戏库`, item count at the right.
/// No rail: the old design keeps the whole strip on the active rack.
pub const LEGACY_HEADER_W: u32 = 664;
pub const LEGACY_HEADER_H: u32 = 36;

pub fn legacy_header(platform: &str, title: &str, count: &str) -> UndoFace {
    let mut face = kb::blank(LEGACY_HEADER_W, LEGACY_HEADER_H, [0, 0, 0, 0]);
    let accent = sw::accent();
    kb::fill(&mut face, 0.0, 7.0, 4.0, 22.0, [accent[0], accent[1], accent[2], 255]);
    let surface = sw::surface();
    kb::fill(
        &mut face,
        16.0,
        6.0,
        54.0,
        24.0,
        [surface[0], surface[1], surface[2], 255],
    );
    kb::draw_box(
        &mut face,
        platform,
        10.0,
        5.0,
        16.0,
        6.0,
        54.0,
        24.0,
        accent,
    );
    kb::draw_box(
        &mut face,
        title,
        14.0,
        5.0,
        76.0,
        0.0,
        260.0,
        26.0,
        sw::ink(),
    );
    if !count.is_empty() {
        let w = kb::ink_width(count, 10.0);
        kb::draw_text(
            &mut face,
            count,
            10.0,
            LEGACY_HEADER_W as f32 - w,
            9.0,
            sw::ink_dim(),
        );
    }
    face
}

/// The warm shelf's SFC-style plate under the slot.
pub const DESIGN_PLATE_W: u32 = 620;
pub const DESIGN_PLATE_H: u32 = 52;

pub fn design_plate_face(code: &str, name: &str) -> UndoFace {
    let mut face = sw::rounded_face(
        DESIGN_PLATE_W,
        DESIGN_PLATE_H,
        12.0,
        sw::surface(),
        Some(sw::surface_border()),
    );
    let accent = sw::accent();
    kb::draw_box(
        &mut face,
        code,
        24.0,
        12.0,
        238.0,
        9.0,
        120.0,
        34.0,
        accent,
    );
    kb::fill(
        &mut face,
        358.0,
        16.0,
        1.0,
        20.0,
        [sw::surface_border()[0], sw::surface_border()[1], sw::surface_border()[2], 255],
    );
    kb::draw_box(
        &mut face,
        name,
        9.0,
        8.0,
        376.0,
        21.0,
        190.0,
        14.0,
        sw::ink_dim(),
    );
    face
}

/// A compact one-line title used when a tall cartridge leaves less than a full
/// title band between the status bar and the cart's top edge.
pub fn game_title_compact(title: &str) -> UndoFace {
    let w = shelf_title_w();
    let mut face = kb::blank(w, SHELF_TITLE_COMPACT_H, [0, 0, 0, 0]);
    if title.is_empty() {
        return face;
    }
    kb::draw_box(
        &mut face,
        title,
        20.0,
        15.0,
        12.0,
        0.0,
        w as f32 - 24.0,
        SHELF_TITLE_COMPACT_H as f32,
        sw::ink(),
    );
    face
}

/// Light loading skeleton for the centred game title: two warm-grey rounded
/// capsules (long bar + gap + short bar) with a soft horizontal highlight.
/// Contains no text; width and height match the corresponding title face so it
/// can be drawn in the same rect and crossfaded with the real title.
///
/// Normal face (h=58): capsules are 11 px tall; compact face (h=24): 8 px.
/// The caller applies the breathing/shared fade alpha through `Draw::Tex.alpha`.
pub fn title_skeleton(compact: bool) -> UndoFace {
    let w = shelf_title_w();
    let h = if compact {
        SHELF_TITLE_COMPACT_H
    } else {
        SHELF_TITLE_H
    };
    let mut face = kb::blank(w, h, [0, 0, 0, 0]);
    let capsule_h = if compact { 8.0 } else { 11.0 };
    let (long_w, gap, short_w) = (79.0, 7.0, 21.0);
    let total_w = long_w + gap + short_w;
    let left = (w as f32 - total_w) / 2.0;
    let top = (h as f32 - capsule_h) / 2.0;
    let warm = [205.0, 196.0, 186.0];
    let base_alpha = 0.125;
    let highlight = 0.19;

    let mut paint = |x: f32, cw: f32| {
        let x0 = x.floor().max(0.0) as u32;
        let x1 = (x + cw).ceil().min(w as f32) as u32;
        let y0 = top.floor().max(0.0) as u32;
        let y1 = (top + capsule_h).ceil().min(h as f32) as u32;
        for py in y0..y1 {
            for px in x0..x1 {
                let cx = px as f32 + 0.5;
                let cy = py as f32 + 0.5;
                let coverage = capsule_coverage(cx, cy, x, top, cw, capsule_h);
                if coverage <= 0.0 {
                    continue;
                }
                let u = ((cx - x) / cw).clamp(0.0, 1.0);
                // Soft shimmer across the capsule; static, not animated.
                let bump = (std::f32::consts::PI * u).sin().powi(2);
                let alpha = (base_alpha + highlight * bump) * coverage;
                let at = ((py * w + px) * 4) as usize;
                face.rgba[at] = warm[0] as u8;
                face.rgba[at + 1] = warm[1] as u8;
                face.rgba[at + 2] = warm[2] as u8;
                face.rgba[at + 3] = (alpha * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    };
    paint(left, long_w);
    paint(left + long_w + gap, short_w);
    face
}

/// Anti-aliased coverage for a horizontal capsule (rounded rect with r=h/2).
fn capsule_coverage(px: f32, py: f32, x: f32, y: f32, w: f32, h: f32) -> f32 {
    let r = h / 2.0;
    let cx = x + w / 2.0;
    let cy = y + r;
    let half = (w / 2.0 - r).max(0.0);
    let dx = (px - cx).abs() - half;
    let dy = py - cy;
    let distance = (dx.max(0.0).powi(2) + dy * dy).sqrt() - r;
    (0.5 - distance).clamp(0.0, 1.0)
}

/// The centred title above the selected cart: game name on top, platform and
/// playtime on the meta line.
pub fn game_title(title: &str, meta: &str) -> UndoFace {    let w = shelf_title_w();
    let mut face = kb::blank(w, SHELF_TITLE_H, [0, 0, 0, 0]);
    if title.is_empty() && meta.is_empty() {
        return face;
    }
    if meta.is_empty() {
        // The main shelf already has a playtime plate under the cart, so the
        // title face carries only the game name and centres it vertically.
        kb::draw_box(
            &mut face,
            title,
            20.0,
            15.0,
            12.0,
            0.0,
            w as f32 - 24.0,
            SHELF_TITLE_H as f32,
            sw::ink(),
        );
    } else {
        kb::draw_box(
            &mut face,
            title,
            26.0,
            14.0,
            12.0,
            0.0,
            w as f32 - 24.0,
            32.0,
            sw::ink(),
        );
        kb::draw_box(
            &mut face,
            meta,
            11.0,
            9.0,
            12.0,
            32.0,
            w as f32 - 24.0,
            18.0,
            sw::ink_dim(),
        );
    }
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
    fn the_legacy_header_carries_the_platform_library_and_count() {
        let face = legacy_header("GBA", "游戏库", "128 TITLES");
        assert_eq!((face.w, face.h), (LEGACY_HEADER_W, LEGACY_HEADER_H));
        assert!(inked(&face));
    }

    #[test]
    fn an_empty_title_face_is_transparent() {
        let face = game_title("", "");
        assert!(face.rgba.chunks(4).all(|px| px[3] == 0));
        assert!(inked(&game_title("银河战士 融合", "GBA · 12 小时")));
    }

    #[test]
    fn the_title_band_follows_the_canvas_width() {
        use crate::canvas::{out_w, with_canvas, Canvas};

        with_canvas(Canvas::WIDE, || {
            assert_eq!(shelf_title_w(), 664);
            assert_eq!(game_title("宝可梦·皮卡丘", "").w, 664);
            assert_eq!(game_title_compact("宝可梦·皮卡丘").w, 664);
        });
        // 640×480 以前沿用了 664 的宽度：画到 x=28 时右侧出屏，面内居中的
        // 文字落到屏幕中心右侧 40 px。宽度必须跟着画布收窄。
        with_canvas(Canvas::STANDARD, || {
            assert_eq!(out_w(), 640);
            assert_eq!(shelf_title_w(), 584);
            assert_eq!(game_title("宝可梦·皮卡丘", "").w, 584);
            assert_eq!(game_title_compact("宝可梦·皮卡丘").w, 584);
        });
        with_canvas(Canvas::SQUARE, || assert_eq!(shelf_title_w(), 664));
        assert_eq!(crate::canvas::out_w(), 720, "the thread canvas was restored");
    }

    /// 标题墨迹在面内居中——frontend 把面居中画到屏幕上，字才是居中的。
    #[test]
    fn the_title_ink_is_centred_in_its_band() {
        use crate::canvas::{with_canvas, Canvas};

        for canvas in [Canvas::WIDE, Canvas::STANDARD, Canvas::SQUARE] {
            with_canvas(canvas, || {
                let face = game_title("宝可梦·皮卡丘", "");
                let (mut left, mut right) = (face.w, 0);
                for y in 0..face.h {
                    for x in 0..face.w {
                        let at = ((y * face.w + x) * 4) as usize;
                        if face.rgba[at + 3] > 0 {
                            left = left.min(x);
                            right = right.max(x);
                        }
                    }
                }
                let ink_centre = (left + right) as f32 / 2.0;
                assert!(
                    (ink_centre - face.w as f32 / 2.0).abs() <= 2.0,
                    "{canvas}: title ink centre {ink_centre} is off the band centre {}",
                    face.w as f32 / 2.0
                );
            });
        }
    }

    #[test]
    fn the_title_skeleton_matches_the_title_band_and_stays_within_two_capsules() {
        use crate::canvas::{with_canvas, Canvas};

        for canvas in [Canvas::WIDE, Canvas::STANDARD, Canvas::SQUARE] {
            with_canvas(canvas, || {
                for compact in [false, true] {
                    let band = if compact {
                        game_title_compact("宝可梦·皮卡丘")
                    } else {
                        game_title("宝可梦·皮卡丘", "")
                    };
                    let face = title_skeleton(compact);
                    assert_eq!((face.w, face.h), (band.w, band.h), "{canvas} compact={compact}");

                    let (mut left, mut right, mut top, mut bottom) = (face.w, 0, face.h, 0);
                    let mut max_alpha = 0u8;
                    let mut any = false;
                    for y in 0..face.h {
                        for x in 0..face.w {
                            let at = ((y * face.w + x) * 4) as usize;
                            let alpha = face.rgba[at + 3];
                            if alpha == 0 {
                                continue;
                            }
                            any = true;
                            assert_eq!(
                                &face.rgba[at..at + 3],
                                &[205, 196, 186],
                                "skeleton must use the warm-grey ink"
                            );
                            max_alpha = max_alpha.max(alpha);
                            left = left.min(x);
                            right = right.max(x);
                            top = top.min(y);
                            bottom = bottom.max(y);
                        }
                    }
                    assert!(any, "skeleton must not be empty");
                    // Capsules have transparent breathing room all around.
                    assert!(left > 0 && right + 1 < face.w, "skeleton overflows horizontally");
                    assert!(top > 0 && bottom + 1 < face.h, "skeleton overflows vertically");
                    let cx = (left + right + 1) as f32 / 2.0;
                    let cy = (top + bottom + 1) as f32 / 2.0;
                    assert!(
                        (cx - face.w as f32 / 2.0).abs() <= 1.5,
                        "{canvas} compact={compact}: skeleton centre x {cx} vs {}",
                        face.w as f32 / 2.0
                    );
                    assert!(
                        (cy - face.h as f32 / 2.0).abs() <= 1.5,
                        "{canvas} compact={compact}: skeleton centre y {cy} vs {}",
                        face.h as f32 / 2.0
                    );
                    let expected_h = if compact { 8 } else { 11 };
                    let got_h = bottom - top + 1;
                    assert!(
                        got_h.abs_diff(expected_h) <= 1,
                        "{canvas} compact={compact}: capsule height {got_h}, expected {expected_h}"
                    );
                    assert!(
                        max_alpha <= 81,
                        "skeleton highlight must stay subtle, got alpha {max_alpha}"
                    );
                }
            });
        }
    }

    #[test]
    fn the_title_skeleton_has_exactly_two_capsules_and_no_text() {
        let face = title_skeleton(false);
        // Count the runs of inked columns; two bars separated by a gap.
        let mut runs = 0;
        let mut in_run = false;
        for x in 0..face.w {
            let inked = (0..face.h).any(|y| {
                let at = ((y * face.w + x) * 4) as usize;
                face.rgba[at + 3] > 0
            });
            if inked && !in_run {
                runs += 1;
            }
            in_run = inked;
        }
        assert_eq!(runs, 2, "skeleton should be long bar + short bar");
    }
}
