//! 三画幅边界护栏：任何绘制都不能跑出画布。
//!
//! 这些是 `slot-ui` 能独立构造的绘制入口（整块机壳、插槽、书架、HUD、
//! 通知、重建页、街机小柜）。它们都读运行期画布，所以同一份代码在
//! 720×480 / 640×480 / 720×720 上各跑一遍，逐条断言矩形落在画布内。
//!
//! 应用层（`slot` crate 的 App 绘制）另有集成测试；这里钉住的是"最底层的
//! 坐标计算"——设计文档 §8.2 的 IV3。

use slot_gfx::{Canvas, Class, Draw, TexId};

/// 参考画布 + 同比例的其它分辨率（C2：任意尺寸都该撑得住）。
fn canvases() -> Vec<Canvas> {
    let mut all: Vec<Canvas> = Canvas::ALL.to_vec();
    all.extend([
        Canvas::new(960, 640, Class::Wide),
        Canvas::new(800, 600, Class::Standard),
        Canvas::new(1024, 768, Class::Standard),
        Canvas::new(1280, 960, Class::Standard),
        Canvas::new(1024, 1024, Class::Square),
    ]);
    all
}
use slot_ui::cabinet::{self, Rect, Skin};
use slot_ui::keyboard::{self, Cursor};

use slot_ui::Hud;
use slot_ui::{notice, Shelf, Toast};

/// 抖动/阴影允许溢出的像素。
const SLOP: f32 = 1.0;

fn rect_of(item: &Draw) -> Option<(f32, f32, f32, f32)> {
    match *item {
        Draw::Rect { x, y, w, h, .. } => Some((x, y, w, h)),
        Draw::Tex { x, y, w, h, .. } => Some((x, y, w, h)),
        Draw::Turned { x, y, w, h, .. } => Some((x, y, w, h)),
        Draw::Game | Draw::Glow | Draw::Shot { .. } => None,
    }
}

fn assert_inside(what: &str, out: &[Draw], canvas: Canvas) {
    let (w, h) = (canvas.w() as f32, canvas.h() as f32);
    for (i, item) in out.iter().enumerate() {
        let Some((x, y, rw, rh)) = rect_of(item) else {
            continue;
        };
        assert!(
            x >= -SLOP && y >= -SLOP,
            "{what} on {canvas}: draw #{i} starts outside at ({x}, {y})"
        );
        assert!(
            x + rw <= w + SLOP && y + rh <= h + SLOP,
            "{what} on {canvas}: draw #{i} {item:?} ends outside at ({}, {})",
            x + rw,
            y + rh
        );
    }
}

fn shelf_scene(out: &mut Vec<Draw>) {
    let shelf = Shelf::new(Vec::new());
    shelf.draw(0.0, out);
    slot_ui::draw_empty_slot(out);
    slot_ui::draw_slot_back_layer(out);
    slot_ui::draw_slot_front_layer(out);
    slot_ui::draw_slot_plate(None, 1.0, out);
    slot_ui::draw_shelf_legend(&[], &[], out);
    out.push(Draw::Rect {
        x: 0.0,
        y: 0.0,
        w: slot_ui::out_w() as f32,
        h: slot_ui::out_h() as f32,
        colour: [0.0, 0.0, 0.0, 1.0],
    });
    let _ = notice::notice_rect();
    for toast in Toast::all() {
        let _ = slot_ui::toast_rect(toast);
    }
    let _ = slot_ui::alarm_rect();
    let _ = keyboard::row_rect(Cursor::default());
    slot_ui::RebuildScreen {
        title: Some((TexId::from_raw(1), 240, 40)),
        count: Some((TexId::from_raw(2), 120, 20)),
        fraction: 0.4,
    }
    .draw(out);
    let hud = Hud::new();
    hud.draw_bar_at(1.0, 0.0, out);
    hud.draw_alarm_at(slot_ui::out_h() as f32 - 90.0, out);
    cabinet::draw_mini_cabinet(out, Rect::new(16.0, 300.0, 220.0, 150.0), &Skin::default());
    cabinet::draw_seated_cart(out, Rect::new(300.0, 120.0, 240.0, 160.0), None);
    slot_ui::draw_about(Some(TexId::from_raw(3)), out);
    slot_ui::draw_sync_menu(Some(TexId::from_raw(4)), out);
}

#[test]
fn the_shelf_primitives_stay_inside_every_canvas() {
    for canvas in canvases() {
        slot_ui::with_canvas(canvas, || {
            let mut out = Vec::new();
            shelf_scene(&mut out);
            assert_inside("shelf scene", &out, canvas);
            assert!(out.len() > 8, "{canvas}: the scene drew almost nothing");
        });
    }
}

#[test]
fn the_full_screen_faces_fill_the_canvas() {
    for canvas in canvases() {
        slot_ui::with_canvas(canvas, || {
            let face = slot_ui::quick_background_face();
            assert_eq!((face.w, face.h), (canvas.w(), canvas.h()), "{canvas}");
            let face = slot_ui::about_face(
                &slot_ui::AboutFields {
                    serial: "160C4",
                    date: "2026-12-06",
                    dirty: false,
                    device: "Anbernic RG34XX",
                },
                slot_ui::Language::ZhCn,
            );
            assert_eq!((face.w, face.h), (canvas.w(), canvas.h()), "{canvas}");
            let face = slot_ui::keyboard::panel(0, "WiFi", &[], slot_ui::Language::ZhCn);
            assert_eq!((face.w, face.h), (canvas.w(), canvas.h()), "{canvas}");
            // 整页列表/阅读/结果页：这些 face 在 v1.2.0 之前写死 720×480，
            // 少改一处就会被拉伸（尺寸断言比肉眼可靠）。
            let rows = vec!["语言".to_string(), "WiFi".to_string()];
            let face = slot_ui::navigation::panel("设置", &rows, 0, slot_ui::Language::ZhCn);
            assert_eq!((face.w, face.h), (canvas.w(), canvas.h()), "{canvas}");
            let face = slot_ui::guide::page_face(
                "攻略",
                &["第一行".to_string()],
                0,
                0,
                0,
                1,
                slot_ui::Language::ZhCn,
            );
            assert_eq!((face.w, face.h), (canvas.w(), canvas.h()), "{canvas}");
            let face = slot_ui::search::results_face(
                "mario",
                &[(slot_store::Platform::Gba, "Super Mario".to_string())],
                0,
                0,
                slot_ui::Language::ZhCn,
            );
            assert_eq!((face.w, face.h), (canvas.w(), canvas.h()), "{canvas}");
        });
    }
}

#[test]
fn the_hint_row_fits_the_narrow_canvas() {
    for canvas in Canvas::ALL {
        slot_ui::with_canvas(canvas, || {
            let hints = [("A", "确定"), ("B", "取消"), ("M", "菜单"), ("Y", "同步")];
            let total: u32 = hints
                .iter()
                .map(|(key, label)| slot_ui::hint_width(key, label))
                .sum::<u32>()
                + slot_ui::HINT_GAP as u32 * (hints.len() as u32 - 1);
            assert!(
                total as f32 <= canvas.w() as f32 - 2.0 * slot_ui::STATUS_MARGIN,
                "{canvas}: four hints need {total}px"
            );
        });
    }
}

#[test]
fn every_keyboard_key_fits_the_narrow_canvas() {
    for canvas in Canvas::ALL {
        slot_ui::with_canvas(canvas, || {
            for layout in 0..slot_ui::keyboard::LAYOUT_COUNT {
                for (row, keys) in slot_ui::keyboard::rows(layout).iter().enumerate() {
                    for col in 0..keys.len() {
                        let (x, y, w, h) = keyboard::row_rect(Cursor { layout, row, col });
                        assert!(
                            x >= 0.0 && x + w <= canvas.w() as f32,
                            "{canvas}: key {layout}/{row}/{col} at x={x} w={w}"
                        );
                        assert!(
                            y >= 0.0 && y + h <= canvas.h() as f32,
                            "{canvas}: key {layout}/{row}/{col} at y={y} h={h}"
                        );
                    }
                }
            }
            let (ix, iy) = keyboard::input_pos();
            let iw = keyboard::input_w();
            assert!(
                ix >= 0.0 && ix + iw as f32 <= canvas.w() as f32,
                "{canvas}: input line"
            );
            assert!(iy + keyboard::INPUT_H as f32 <= canvas.h() as f32);
        });
    }
}

#[test]
fn the_wide_rows_fit_the_narrow_canvas() {
    slot_ui::with_canvas(Canvas::WIDE, || {
        // 这两个数是 v1.1.34 的整宽行：672（左右各 24）与 624（左右各 48）。
        assert_eq!(slot_ui::row_w(), 672.0);
        assert_eq!(slot_ui::wide_card_w(), 624.0);
    });
    for canvas in Canvas::ALL {
        slot_ui::with_canvas(canvas, || {
            assert!(
                slot_ui::row_w() <= canvas.w() as f32 - 48.0,
                "{canvas}: a 672-px row still does not fit"
            );
            assert!(
                slot_ui::wide_card_w() <= canvas.w() as f32 - 96.0,
                "{canvas}: a 624-px card still does not fit"
            );
        });
    }
    slot_ui::with_canvas(Canvas::STANDARD, || {
        assert_eq!(slot_ui::row_w(), 592.0);
        assert_eq!(slot_ui::wide_card_w(), 544.0);
    });
}
