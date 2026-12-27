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

/// Loading skeleton animation timing.  One 1.40 s loop at 25 fps: a warm-gold
/// glint sweeps the two capsules for 0.95 s, then the bars rest in warm sand
/// until the next loop.  The caller advances `frame` from its wait clock.
pub const SHELF_SKELETON_CYCLE_MS: u32 = 1_400;
pub const SHELF_SKELETON_FRAME_MS: u32 = 40;
pub const SHELF_SKELETON_FRAMES: u32 = SHELF_SKELETON_CYCLE_MS / SHELF_SKELETON_FRAME_MS;
/// Quiet, highlight-free frame used while a Ready fade makes the skeleton exit.
pub const SHELF_SKELETON_PAUSE_FRAME: u32 = 1_200 / SHELF_SKELETON_FRAME_MS;

/// Warm-sand base and warm-gold sweep ink for the title skeleton.
pub const SHELF_SKELETON_BASE: [u8; 3] = [218, 203, 183];
pub const SHELF_SKELETON_GOLD: [u8; 3] = [255, 216, 150];

/// One frame of the light loading skeleton for the centred game title: two
/// warm rounded capsules (long bar + gap + short bar), with a soft gold glint
/// moving left to right inside the capsules.  Contains no text; width and
/// height match the corresponding title face.
///
/// Normal face (h=58): capsules are 11 px tall; compact face (h=24): 8 px.
pub fn title_skeleton_frame(compact: bool, frame: u32) -> UndoFace {
    let phase_ms = (frame % SHELF_SKELETON_FRAMES) * SHELF_SKELETON_FRAME_MS;
    title_skeleton_at_ms(compact, phase_ms as f32)
}

/// Frame zero (the glint entering from the left edge).  Kept as the simple
/// single-frame entry point for previews and older callers.
pub fn title_skeleton(compact: bool) -> UndoFace {
    title_skeleton_frame(compact, 0)
}

fn title_skeleton_at_ms(compact: bool, phase_ms: f32) -> UndoFace {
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
    let t = (phase_ms / 1000.0).rem_euclid(1.4);
    // Slow breathing of the warm-sand base layer.
    let breath = 0.5 + 0.5 * (std::f32::consts::TAU * t / 1.4 - std::f32::consts::FRAC_PI_2).sin();
    let base_alpha = 0.145 + 0.025 * breath;
    // Smoothstep sweep from just left of the long capsule to just right of the
    // short one over 0.95 s; afterglow fades out by 1.12 s.
    let u = (t / 0.95).clamp(0.0, 1.0);
    let eased = u * u * (3.0 - 2.0 * u);
    let center = left - 12.5 + 132.0 * eased;
    let after = ((1.12 - t) / 0.17).clamp(0.0, 1.0);
    let afterglow = after * after * (3.0 - 2.0 * after);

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
                let lead = (-0.5 * ((cx - center) / 14.5).powi(2)).exp();
                let trail = 0.22 * (-0.5 * ((cx - (center - 12.0)) / 27.0).powi(2)).exp();
                let highlight = ((lead + trail) * afterglow).min(1.2);
                let gold_alpha = 0.48 * highlight;
                let denominator = base_alpha + gold_alpha;
                let alpha = (coverage * denominator.min(1.0)).clamp(0.0, 1.0);
                let at = ((py * w + px) * 4) as usize;
                for channel in 0..3 {
                    let mixed = (SHELF_SKELETON_BASE[channel] as f32 * base_alpha
                        + SHELF_SKELETON_GOLD[channel] as f32 * gold_alpha)
                        / denominator;
                    face.rgba[at + channel] = mixed.round().clamp(0.0, 255.0) as u8;
                }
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
pub fn game_title(title: &str, meta: &str) -> UndoFace {
    let w = shelf_title_w();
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

/// Warm-white title face for the landing fade, carrying a gold glint at
/// `phase` (0 = entering text from the left, 1 = leaving on the right).
/// `strength` lets the caller fade the glint out during the last 40 ms.
pub fn game_title_glint(title: &str, phase: f32, strength: f32) -> UndoFace {
    title_glint_face(title, SHELF_TITLE_H, phase, strength)
}

/// Compact one-line counterpart of [`game_title_glint`].
pub fn game_title_compact_glint(title: &str, phase: f32, strength: f32) -> UndoFace {
    title_glint_face(title, SHELF_TITLE_COMPACT_H, phase, strength)
}

fn title_glint_face(title: &str, h: u32, phase: f32, strength: f32) -> UndoFace {
    let w = shelf_title_w();
    let mut face = kb::blank(w, h, [0, 0, 0, 0]);
    if title.is_empty() {
        return face;
    }
    let (line, px) = kb::fit_line(title, w as f32 - 24.0, 20.0, 15.0);
    let ink = kb::ink_width(&line, px);
    let left = 12.0 + ((w as f32 - 24.0 - ink) / 2.0).max(0.0);
    let top = ((h as f32 - kb::line_height(px)) / 2.0).max(0.0);
    let phase = phase.clamp(0.0, 1.0);
    let center = left - 12.0 + (ink + 24.0) * phase;
    let strength = strength.clamp(0.0, 1.0);
    let base = [244.0, 242.0, 233.0];
    let gold = [255.0, 216.0, 150.0];
    kb::draw_text_colour(&mut face, &line, px, left, top, |cx| {
        let glow = 0.72 * strength * (-0.5 * ((cx - center) / 18.0).powi(2)).exp();
        let glow = glow.clamp(0.0, 1.0);
        [
            (base[0] * (1.0 - glow) + gold[0] * glow).round() as u8,
            (base[1] * (1.0 - glow) + gold[1] * glow).round() as u8,
            (base[2] * (1.0 - glow) + gold[2] * glow).round() as u8,
        ]
    });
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
                            let [red, green, blue] = [
                                face.rgba[at],
                                face.rgba[at + 1],
                                face.rgba[at + 2],
                            ];
                            assert!(
                                (SHELF_SKELETON_BASE[0]..=SHELF_SKELETON_GOLD[0]).contains(&red)
                                    && (SHELF_SKELETON_BASE[1]..=SHELF_SKELETON_GOLD[1])
                                        .contains(&green)
                                    && (SHELF_SKELETON_GOLD[2]..=SHELF_SKELETON_BASE[2])
                                        .contains(&blue)
                                    && red >= green
                                    && green >= blue,
                                "skeleton ink must stay between warm sand and warm gold, got {red},{green},{blue}"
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
                        (80..=190).contains(&max_alpha),
                        "skeleton highlight must stay visible but translucent, got alpha {max_alpha}"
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

    fn gold_excess(face: &UndoFace, left_half: bool) -> f32 {
        let mut total = 0.0;
        for y in 0..face.h {
            for x in 0..face.w {
                if (x < face.w / 2) != left_half {
                    continue;
                }
                let at = ((y * face.w + x) * 4) as usize;
                let alpha = face.rgba[at + 3] as f32 / 255.0;
                let warmth = (face.rgba[at] - face.rgba[at + 2]) as f32;
                // Warm-sand base has R-B = 35; anything above is sweep ink.
                total += alpha * (warmth - 35.0).max(0.0);
            }
        }
        total
    }

    #[test]
    fn the_gold_sweep_enters_left_crosses_and_rests_in_warm_sand() {
        // 0 ms left edge, ~0.96 s on the short bar, 1.20 s quiet pause.
        let start = title_skeleton_frame(false, 0);
        let end = title_skeleton_frame(false, 24);
        let pause = title_skeleton_frame(false, SHELF_SKELETON_PAUSE_FRAME);
        let start_left = gold_excess(&start, true);
        let start_right = gold_excess(&start, false);
        let end_left = gold_excess(&end, true);
        let end_right = gold_excess(&end, false);
        assert!(
            start_left > start_right * 2.0,
            "glint should enter on the left: {start_left} vs {start_right}"
        );
        assert!(
            end_right > end_left * 3.0,
            "glint should finish on the short right bar: {end_left} vs {end_right}"
        );
        assert_eq!(gold_excess(&pause, true), 0.0);
        assert_eq!(gold_excess(&pause, false), 0.0);
        for px in pause.rgba.chunks_exact(4).filter(|px| px[3] > 0) {
            assert_eq!(&px[..3], &SHELF_SKELETON_BASE);
        }
    }

    #[test]
    fn skeleton_frames_cover_one_point_four_seconds_at_twenty_five_fps() {
        assert_eq!(SHELF_SKELETON_FRAMES, 35);
        assert_eq!(SHELF_SKELETON_FRAME_MS, 40);
        assert_eq!(SHELF_SKELETON_CYCLE_MS, 1400);
        assert_eq!(
            title_skeleton_frame(false, SHELF_SKELETON_FRAMES).rgba,
            title_skeleton_frame(false, 0).rgba,
            "the loop wraps exactly"
        );
    }

    fn title_gold_excess(face: &UndoFace, left_half: bool) -> f32 {
        let mut total = 0.0;
        for y in 0..face.h {
            for x in 0..face.w {
                if (x < face.w / 2) != left_half {
                    continue;
                }
                let at = ((y * face.w + x) * 4) as usize;
                let alpha = face.rgba[at + 3] as f32 / 255.0;
                // Warm-white base has R-B = 11; the gold glint raises it.
                let warmth = (face.rgba[at] - face.rgba[at + 2]) as f32;
                total += alpha * (warmth - 11.0).max(0.0);
            }
        }
        total
    }

    #[test]
    fn the_title_glint_travels_left_to_right_and_fades_to_warm_white() {
        use crate::canvas::{with_canvas, Canvas};

        for canvas in [Canvas::WIDE, Canvas::STANDARD, Canvas::SQUARE] {
            with_canvas(canvas, || {
                for compact in [false, true] {
                    let regular = if compact {
                        game_title_compact("宝可梦·皮卡丘")
                    } else {
                        game_title("宝可梦·皮卡丘", "")
                    };
                    let (early, late, plain) = if compact {
                        (
                            game_title_compact_glint("宝可梦·皮卡丘", 0.05, 1.0),
                            game_title_compact_glint("宝可梦·皮卡丘", 0.95, 1.0),
                            game_title_compact_glint("宝可梦·皮卡丘", 1.0, 0.0),
                        )
                    } else {
                        (
                            game_title_glint("宝可梦·皮卡丘", 0.05, 1.0),
                            game_title_glint("宝可梦·皮卡丘", 0.95, 1.0),
                            game_title_glint("宝可梦·皮卡丘", 1.0, 0.0),
                        )
                    };
                    assert_eq!((early.w, early.h), (regular.w, regular.h));
                    assert_eq!((early.w, early.h), (late.w, late.h));
                    assert_eq!((early.w, early.h), (plain.w, plain.h));
                    let early_left = title_gold_excess(&early, true);
                    let early_right = title_gold_excess(&early, false);
                    let late_left = title_gold_excess(&late, true);
                    let late_right = title_gold_excess(&late, false);
                    assert!(
                        early_left > early_right * 2.0,
                        "{canvas} compact={compact}: glint should start left ({early_left} vs {early_right})"
                    );
                    assert!(
                        late_right > late_left * 2.0,
                        "{canvas} compact={compact}: glint should end right ({late_left} vs {late_right})"
                    );
                    for px in plain.rgba.chunks_exact(4).filter(|px| px[3] > 0) {
                        assert!(
                            px[0] >= 244 && px[1] >= 242 && px[2] >= 233,
                            "{canvas} compact={compact}: faded glint should be warm white, got {px:?}"
                        );
                    }
                }
            });
        }
    }
}
