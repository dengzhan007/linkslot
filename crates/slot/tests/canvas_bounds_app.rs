//! App-level 三画幅边界护栏：整帧绘制不越出画布。
//!
//! `slot-ui` 的护栏只覆盖"能独立构造的绘制入口"；真正的一帧是 `App::draw`
//! 组出来的。这里在三种画布上各起一个 App，跑书架与快捷菜单，逐条断言。
//!
//! 书架左右两侧的邻卡与投影是按设计露出画布的（跑马灯），所以书架那一帧只查
//! **不透明**的绘制；覆盖层（快捷菜单等）查全部。

mod common;

use common::{boot, clocked, tmp_root_with_carts};
use slot_gfx::{Canvas, Class, Draw};
use slot_input::{Action, Btn};

/// UI 里允许的轻微出血（投影、抖动）。
const SLOP: f32 = 8.0;
/// 书架左右两侧的邻卡按设计会露出画布。
const BLEED: f32 = 240.0;

fn rect_of(item: &Draw) -> Option<(f32, f32, f32, f32, f32)> {
    match *item {
        Draw::Rect {
            x, y, w, h, colour,
        } => Some((x, y, w, h, colour[3])),
        Draw::Tex {
            x, y, w, h, alpha, ..
        } => Some((x, y, w, h, alpha)),
        Draw::Turned {
            x, y, w, h, alpha, ..
        } => Some((x, y, w, h, alpha)),
        Draw::Game | Draw::Glow | Draw::Shot { .. } => None,
    }
}

fn assert_inside(what: &str, out: &[Draw], canvas: Canvas, opaque_only: bool) {
    let (w, h) = (canvas.w() as f32, canvas.h() as f32);
    for (i, item) in out.iter().enumerate() {
        let Some((x, y, rw, rh, alpha)) = rect_of(item) else {
            continue;
        };
        if opaque_only && alpha < 0.99 {
            continue;
        }
        assert!(
            x >= -BLEED && y >= -SLOP,
            "{what} on {canvas}: draw #{i} {item:?} starts outside"
        );
        assert!(
            x + rw <= w + BLEED && y + rh <= h + SLOP,
            "{what} on {canvas}: draw #{i} {item:?} ends outside at ({}, {})",
            x + rw,
            y + rh
        );
    }
}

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

fn shelf_app() -> (tempfile::TempDir, slot::app::App) {
    let d = tmp_root_with_carts(&["Emerald", "Fusion"]);
    clocked(d.path());
    let app = boot(d.path());
    (d, app)
}

#[test]
fn the_shelf_frame_stays_inside_every_canvas() {
    for canvas in canvases() {
        slot_ui::with_canvas(canvas, || {
            let (_d, app) = shelf_app();
            let mut out = Vec::new();
            app.draw(&mut out);
            // 只查不透明绘制：邻卡的半透明投影是有意露出去的。
            assert_inside("shelf", &out, canvas, true);
            assert!(out.len() > 4, "{canvas}: the shelf drew almost nothing");
        });
    }
}

#[test]
fn the_quick_menu_stays_inside_every_canvas() {
    for canvas in canvases() {
        slot_ui::with_canvas(canvas, || {
            let (_d, mut app) = shelf_app();
            app.apply(Action::QuickMenu);
            let mut out = Vec::new();
            app.draw(&mut out);
            assert_inside("quick menu", &out, canvas, false);
        });
    }
}

/// 快捷菜单**每一页**都要待在画布里。
///
/// 原来只查了第一页（返回按钮）。系统页、机种页这些长行/右对齐数值用的是
/// 另一套排版，掉到画布外面时第一页查不出来。
#[test]
fn every_quick_menu_page_stays_inside_the_canvas() {
    for canvas in canvases() {
        slot_ui::with_canvas(canvas, || {
            let (_d, mut app) = shelf_app();
            app.apply(Action::QuickMenu);
            // 逐页往下翻，边翻边画；翻到底再翻一次会跳回第一页。
            for page in 0..20 {
                let mut out = Vec::new();
                app.draw(&mut out);
                assert_inside(&format!("quick menu page {page}"), &out, canvas, false);
                app.apply(Action::GbaDown(Btn::Down));
            }
        });
    }
}

#[test]
fn the_core_picker_stays_inside_every_canvas() {
    for canvas in canvases() {
        slot_ui::with_canvas(canvas, || {
            let (_d, app) = shelf_app();
            let mut app = app;
            app.apply(Action::GbaDown(Btn::Start));
            let mut out = Vec::new();
            app.draw(&mut out);
            assert_inside("core picker", &out, canvas, false);
        });
    }
}
