//! C2 护栏：同比例的任意分辨率下锚点表都成立。
//!
//! 画布现在跟着面板走（`Canvas::for_panel`），锚点表按尺寸推导
//! （`chrome_for`）。这里在"参考尺寸 + 同比例的其它分辨率"上逐条断言：
//! 基准线单调、落在画布内、底部那几条永远贴着底边——这就是"新增同比例机型
//! 不改屏幕代码"的底线。

use slot_gfx::{Canvas, Class};
use slot_ui::chrome_for;

/// 参考画布 + 同比例的其它分辨率。
fn canvases() -> Vec<Canvas> {
    let mut all: Vec<Canvas> = Canvas::ALL.to_vec();
    all.extend([
        Canvas::new(960, 640, Class::Wide),
        Canvas::new(1080, 720, Class::Wide),
        Canvas::new(800, 600, Class::Standard),
        Canvas::new(960, 720, Class::Standard),
        Canvas::new(1024, 768, Class::Standard),
        Canvas::new(1280, 960, Class::Standard),
        Canvas::new(800, 800, Class::Square),
        Canvas::new(1024, 1024, Class::Square),
    ]);
    all
}

#[test]
fn every_size_keeps_the_anchors_ordered_and_inside() {
    for canvas in canvases() {
        let c = chrome_for(canvas);
        let w = canvas.w() as f32;
        let h = canvas.h() as f32;
        let at = format!("{canvas}");

        assert_eq!(
            Class::of_panel((canvas.w(), canvas.h())),
            Some(canvas.class()),
            "{at}: 画布比例和画幅对不上"
        );
        assert!(c.status_h > 0.0 && c.status_h < c.stage_top, "{at}: 状态栏");
        assert!(c.stage_top < c.cart_foot, "{at}: 地板在脚线上面");
        assert!(c.cart_foot <= c.mouth_top + 1.0, "{at}: 脚线压到插槽带");
        assert!(c.mouth_top + c.mouth_h <= h, "{at}: 插槽带出画布");
        assert!(c.hint_top >= c.mouth_top, "{at}: 提示带压到插槽带");
        assert!(c.hint_top + 24.0 <= h, "{at}: 提示带出画布");
        assert!(c.board_rest.0 >= 0.0, "{at}: PCB 左边出画布");
        assert!(c.board_rest.0 + 372.0 <= w, "{at}: PCB 右边出画布");
        assert!(c.board_rest.1 >= c.stage_top, "{at}: PCB 跑到地板上方");
        assert!(c.stage_w <= w && c.stage_h <= h, "{at}: 展示台比画布还大");
    }
}

/// 底部三条（脚线、插槽带、提示带）只跟高度走：换个分辨率，它们离底边的
/// 距离必须纹丝不动。这就是"更高的画布自动把内容排开"的来源。
#[test]
fn the_bottom_anchors_are_a_fixed_distance_from_the_bottom_edge() {
    for canvas in canvases() {
        let c = chrome_for(canvas);
        let h = canvas.h() as f32;
        let at = format!("{canvas}");
        match canvas.class() {
            Class::Wide | Class::Standard => {
                assert_eq!(c.mouth_top, h - 58.0, "{at}: 插槽带离底距离变了");
                assert_eq!(c.cart_foot, h - 139.0, "{at}: 脚线离底距离变了");
                assert_eq!(c.hint_top, h - 41.0, "{at}: 提示带离底距离变了");
            }
            Class::Square => {
                assert_eq!(c.mouth_top, h - 152.0, "{at}: 插槽带离底距离变了");
                assert_eq!(c.cart_foot, h - 160.0, "{at}: 脚线离底距离变了");
                assert_eq!(c.hint_top, h - 84.0, "{at}: 提示带离底距离变了");
            }
        }
    }
}

/// 顶部两条（状态栏、地板）固定不动：更高的画布多出来的空间全部给书架。
#[test]
fn the_top_anchors_stay_put() {
    for canvas in canvases() {
        let c = chrome_for(canvas);
        let at = format!("{canvas}");
        assert_eq!(c.status_h, 36.0, "{at}: 状态栏高度变了");
        match canvas.class() {
            Class::Wide | Class::Standard => {
                assert_eq!(c.stage_top, 92.0, "{at}: 地板高度变了")
            }
            Class::Square => assert_eq!(c.stage_top, 96.0, "{at}: 地板高度变了"),
        }
    }
}
