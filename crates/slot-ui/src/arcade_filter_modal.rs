//! The X filter page: one 680×456 card with the top filter strip, header and
//! footer baked into a face.  The app paints the eight cover cards on top; this
//! module only owns the chrome, so selecting a filter only rebakes this one face.

use crate::canvas::out_w;
use crate::keyboard as kb;
use crate::plate::{hint_face_sized, stamp, UndoFace, HINT_EDGE};
use crate::switch_style as sw;

/// 卡片宽度：Wide 上 680，窄画布上收到画布内（两边各留 24）。
pub fn card_w() -> u32 {
    680.min(out_w().saturating_sub(48))
}
pub const CARD_H: u32 = 456;
pub const CARD_X: f32 = 20.0;
pub const CARD_Y: f32 = 12.0;

/// 方屏上整张弹窗垂直居中（`tall_offset` 对 640/720×480 是 0，方屏是 120）。
pub fn card_y() -> f32 {
    CARD_Y + crate::layout::tall_offset()
}

/// 封面网格：4 列 × 2 行，8 张卡。
pub const GRID_COLS: usize = 4;
pub const GRID_ROWS: usize = 2;
const GRID_GAP: f32 = 16.0;
/// Wide 上的封面卡宽 / 高。
const GRID_CARD_W: f32 = 140.0;
const GRID_CARD_H: f32 = 146.0;
/// 720 宽画布上的卡片宽度：`min(680, 720 - 48)`。
const CARD_W_WIDE: u32 = 672;
/// 网格左起 / 两行的顶边（屏幕坐标，未加方屏偏移）。
const GRID_LEFT: f32 = 56.0;
const GRID_TOP: [f32; 2] = [116.0, 274.0];

/// 封面卡宽：Wide / 方屏（720 宽）保持 140；640 上按卡片宽度收到 118，
/// 四列仍留在卡内。
pub fn grid_card_w() -> f32 {
    if card_w() >= CARD_W_WIDE {
        return GRID_CARD_W;
    }
    // 左边距 56、右边距 16（Wide 的原布局），中间均分四列。
    let usable = card_w() as f32 - GRID_LEFT - GRID_GAP;
    let gaps = (GRID_COLS - 1) as f32 * GRID_GAP;
    ((usable - gaps) / GRID_COLS as f32).floor().max(1.0)
}

/// 封面卡高：保持 Wide 上的 140:146 比例。
pub fn grid_card_h() -> f32 {
    (grid_card_w() * GRID_CARD_H / GRID_CARD_W).floor()
}

pub fn grid_x(col: usize) -> f32 {
    GRID_LEFT + col as f32 * (grid_card_w() + GRID_GAP)
}

/// 封面卡的顶边（屏幕坐标，含方屏偏移）。
pub fn grid_y(row: usize) -> f32 {
    GRID_TOP[row.min(GRID_ROWS - 1)] + crate::layout::tall_offset()
}

pub struct FilterModalFaceView<'a> {
    pub title: &'a str,
    pub service: &'a str,
    pub count: &'a str,
    pub preview: &'a str,
    pub filters: &'a [String],
    pub selected: usize,
    pub select_label: &'a str,
    pub filter_label: &'a str,
    pub apply_label: &'a str,
    pub cancel_label: &'a str,
}

struct Chip {
    label: String,
    px: f32,
    width: f32,
}

fn chips(filters: &[String]) -> Vec<Chip> {
    filters
        .iter()
        .map(|label| {
            let (label, px) = kb::fit_line(label, 150.0, 13.0, 9.0);
            let width = (kb::ink_width(&label, px) + 20.0).clamp(20.0, 170.0);
            Chip { label, px, width }
        })
        .collect()
}

fn filter_strip(face: &mut UndoFace, view: &FilterModalFaceView) {
    let x = 24.0;
    let y = 64.0;
    let w = card_w() as f32 - 48.0;
    let h = 30.0;
    let gutter = 14.0;
    let inner_x = x + gutter;
    let inner_y = y + 4.0;
    let inner_w = w - 2.0 * gutter;
    let inner_h = 22.0;
    sw::fill_round(face, x, y, w, h, 15.0, sw::surface_border());
    sw::fill_round(face, x + 1.0, y + 1.0, w - 2.0, h - 2.0, 14.0, sw::bg());

    let chips = chips(view.filters);
    let total = chips.iter().map(|chip| chip.width).sum::<f32>()
        + 6.0 * chips.len().saturating_sub(1) as f32;
    let mut pos = Vec::with_capacity(chips.len());
    let mut cursor = 0.0;
    for chip in &chips {
        pos.push(cursor);
        cursor += chip.width + 6.0;
    }
    let active = view.selected.min(chips.len().saturating_sub(1));
    let active_center = pos.get(active).copied().unwrap_or(0.0)
        + chips.get(active).map_or(0.0, |chip| chip.width) / 2.0;
    let left = if active == 0 {
        0.0
    } else if active + 1 == chips.len() {
        inner_w - total
    } else {
        inner_w / 2.0 - active_center
    };
    let hidden_left = left < -0.5;
    let hidden_right = left + total > inner_w + 0.5;

    let mut strip = UndoFace {
        rgba: vec![0u8; (inner_w as u32 * inner_h as u32 * 4) as usize],
        w: inner_w as u32,
        h: inner_h as u32,
    };
    for (index, chip) in chips.iter().enumerate() {
        let chip_x = left + pos[index];
        if chip_x + chip.width < -1.0 || chip_x > inner_w + 1.0 {
            continue;
        }
        let selected = index == active;
        let fill = if selected {
            sw::selected()
        } else {
            sw::surface()
        };
        sw::fill_round(&mut strip, chip_x, 0.0, chip.width, inner_h, 11.0, fill);
        let top = if selected {
            [255, 255, 255, 140]
        } else {
            sw::surface_border()
        };
        sw::fill_round(
            &mut strip,
            chip_x + 6.0,
            0.5,
            (chip.width - 12.0).max(1.0),
            1.0,
            0.5,
            top,
        );
        let ink = if selected {
            sw::ink_selected()
        } else {
            sw::ink_dim()
        };
        kb::draw_text(&mut strip, &chip.label, chip.px, chip_x + 8.0, 5.0, ink);
    }
    stamp(face, &strip, inner_x as i32, inner_y as i32);

    // Only dim the side that really has an off-screen chip; a clamped first/last
    // chip must stay at full contrast.
    let bg = sw::bg();
    for i in 0..24 {
        let alpha = (255.0 * (1.0 - i as f32 / 24.0)) as u8;
        if hidden_left {
            sw::fill_round(
                face,
                inner_x + i as f32,
                inner_y,
                1.0,
                inner_h,
                0.0,
                [bg[0], bg[1], bg[2], alpha],
            );
        }
        if hidden_right {
            sw::fill_round(
                face,
                inner_x + inner_w - 1.0 - i as f32,
                inner_y,
                1.0,
                inner_h,
                0.0,
                [bg[0], bg[1], bg[2], alpha],
            );
        }
    }
    if hidden_left {
        kb::draw_text(face, "<", 13.0, x + 3.0, y + 5.0, sw::meta());
    }
    if hidden_right {
        kb::draw_text(face, ">", 13.0, x + w - 10.0, y + 5.0, sw::meta());
    }
}

fn header(face: &mut UndoFace, view: &FilterModalFaceView) {
    kb::draw_text(face, view.service, 9.5, 24.0, 22.0, sw::accent());
    kb::draw_text(face, view.title, 20.0, 24.0, 32.0, sw::ink());
    for (text, px, top, colour) in [
        (view.count, 12.0, 26.0, sw::ink_dim()),
        (view.preview, 10.0, 42.0, sw::meta()),
    ] {
        let w = kb::ink_width(text, px);
        kb::draw_text(face, text, px, card_w() as f32 - 24.0 - w, top, colour);
    }
}

fn footer(face: &mut UndoFace, view: &FilterModalFaceView) {
    let hints = [
        hint_face_sized("↑↓←→", view.select_label, 16.0),
        hint_face_sized("L1/R1", view.filter_label, 16.0),
        hint_face_sized("A", view.apply_label, 16.0),
        hint_face_sized("B", view.cancel_label, 16.0),
    ];
    let mut x = 24.0f32;
    for hint in hints {
        stamp(face, &hint, x.round() as i32, 422);
        x += hint.w as f32 - HINT_EDGE as f32 + 14.0;
    }
}

/// One opaque card, with the whole chrome except the eight cover cards.
pub fn filter_modal_face(view: &FilterModalFaceView) -> UndoFace {
    let mut face = sw::rounded_face(
        card_w(),
        CARD_H,
        16.0,
        sw::surface(),
        Some(sw::surface_border()),
    );
    header(&mut face, view);
    filter_strip(&mut face, view);
    sw::fill_round(
        &mut face,
        24.0,
        416.0,
        card_w() as f32 - 48.0,
        1.0,
        0.0,
        sw::surface_border(),
    );
    footer(&mut face, view);
    face
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(selected: usize) -> FilterModalFaceView<'static> {
        static FILTERS: [&str; 3] = ["全部", "CPS-1", "CPS-2"];
        // The struct borrows a slice; keep the test fixture simple with a leaked
        // Vec so the labels outlive the call.
        let filters: &'static [String] = Box::leak(
            FILTERS
                .iter()
                .map(|label| label.to_string())
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        );
        FilterModalFaceView {
            title: "筛选机板",
            service: "FILTER / 机板",
            count: "8 块基板",
            preview: "实时预览",
            filters,
            selected,
            select_label: "选卡带",
            filter_label: "分类",
            apply_label: "选择",
            cancel_label: "取消",
        }
    }

    #[test]
    fn the_four_footer_hints_fit_one_row() {
        let view = view(0);
        let hints = [
            hint_face_sized("↑↓←→", view.select_label, 16.0),
            hint_face_sized("L1/R1", view.filter_label, 16.0),
            hint_face_sized("A", view.apply_label, 16.0),
            hint_face_sized("B", view.cancel_label, 16.0),
        ];
        let mut right = 24.0f32;
        for hint in hints {
            right += hint.w as f32 - HINT_EDGE as f32 + 14.0;
        }
        assert!(
            right <= card_w() as f32 - 24.0,
            "footer hints run off the card: {right}"
        );
    }

    #[test]
    fn modal_face_is_one_card() {
        let face = filter_modal_face(&view(1));
        assert_eq!((face.w, face.h), (card_w(), CARD_H));
        // The rounded card leaves the four corners transparent.
        assert_eq!(face.rgba[3], 0);
        let centre = ((CARD_H / 2 * card_w() + card_w() / 2) * 4) as usize;
        assert!(face.rgba[centre + 3] > 0);
    }

    #[test]
    fn first_and_last_filter_are_clamped_without_panic() {
        let first = filter_modal_face(&view(0));
        let last = filter_modal_face(&view(2));
        assert_eq!((first.w, first.h), (card_w(), CARD_H));
        assert_eq!((last.w, last.h), (card_w(), CARD_H));
    }

    /// 640 上封面网格按卡片宽度收窄；方屏整张卡垂直居中。
    #[test]
    fn the_grid_and_modal_fit_every_canvas() {
        use crate::canvas::{out_h, with_canvas, Canvas};

        with_canvas(Canvas::WIDE, || {
            assert_eq!(grid_card_w(), 140.0);
            assert_eq!(grid_card_h(), 146.0);
            assert_eq!(grid_x(0), 56.0);
            assert_eq!(grid_x(3), 524.0);
            assert_eq!(card_y(), 12.0);
            assert_eq!(grid_y(0), 116.0);
        });
        with_canvas(Canvas::STANDARD, || {
            // 640：卡片 592，四列 118 宽仍留在卡内。
            assert_eq!(card_w(), 592);
            assert_eq!(grid_card_w(), 118.0);
            assert!(
                grid_x(3) + grid_card_w() <= card_w() as f32 - 16.0 + 0.5,
                "the fourth column runs off the card"
            );
            assert_eq!(card_y(), 12.0);
        });
        with_canvas(Canvas::SQUARE, || {
            // 方屏：整张卡垂直居中，网格跟着下移。
            assert_eq!(card_y(), 132.0);
            assert!(card_y() + CARD_H as f32 <= out_h() as f32);
            assert_eq!(grid_y(0), 236.0);
            assert_eq!(grid_y(1) + grid_card_h(), 540.0);
            assert!(grid_y(1) + grid_card_h() < card_y() + CARD_H as f32);
        });
    }

    #[test]
    fn preview_face_when_requested() {
        let Some(path) = std::env::var_os("SLOT_MODAL_PREVIEW") else {
            return;
        };
        let _ = crate::text::install_font(
            include_bytes!("../assets/SlotSimplifiedChinese.ttf").to_vec(),
        );
        static LABELS: [&str; 10] = [
            "全部",
            "CPS-1",
            "CPS-2",
            "NEOGEO",
            "KONAMI",
            "IREM M92",
            "TAITO",
            "CAVE",
            "DATA EAST",
            "NMK",
        ];
        let filters: &'static [String] = Box::leak(
            LABELS
                .iter()
                .map(|label| label.to_string())
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        );
        let face = filter_modal_face(&FilterModalFaceView {
            title: "筛选机板",
            service: "FILTER / 机板",
            count: "8 块基板",
            preview: "实时预览",
            filters,
            selected: 4,
            select_label: "选卡带",
            filter_label: "分类",
            apply_label: "选择",
            cancel_label: "取消",
        });
        let file = std::fs::File::create(path).expect("create preview");
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), face.w, face.h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("png header");
        writer.write_image_data(&face.rgba).expect("png data");
    }
}
