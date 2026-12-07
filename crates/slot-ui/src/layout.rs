//! 锚点表：画布上的排版基准线。
//!
//! v1.2.0 的三种画幅只有几条基准线不同（设计 D9）：顶部状态栏、书架地板、
//! 卡带脚线、插槽带、底部提示带。屏幕代码只问"脚线在哪"，不自己算
//! `out_h() - 58`。
//!
//! 基准线**按画布尺寸推导**（[`chrome_for`]）：顶部固定的（状态栏、地板）写死，
//! 底部固定的按高度往下推，所以同比例的任意分辨率都拿到一套对齐自己的表。
//! 三个参考尺寸（720×480 / 640×480 / 720×720）的结果由
//! `the_formula_reproduces_the_historical_tables` 逐值钉死——那是"零回归"红线。

use crate::canvas::{canvas, Class, Canvas};

/// 一条画幅的全部排版基准线（单位：画布像素）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chrome {
    /// 顶部状态栏高度。
    pub status_h: f32,
    /// 书架地板（可放卡带的区域）上沿。
    pub stage_top: f32,
    /// 卡带脚线：CART_H 高的卡带底边落在这里。
    pub cart_foot: f32,
    /// 插槽带顶边。
    pub mouth_top: f32,
    /// 插槽带高度。
    pub mouth_h: f32,
    /// 底部键位提示行顶边。
    pub hint_top: f32,
    /// 抬板后 PCB 停靠的左上角（oard.rs 用它代替手摆坐标）。
    pub board_rest: (f32, f32),
    /// 前盖展示台的卡片舞台（宽、高）。
    pub stage_w: f32,
    pub stage_h: f32,
}

/// Wide 基线（720×480）。数值 = v1.1.34 的表达式，不许改（D5）。
///
/// 这是**历史基线**：`chrome_for` 在 720×480 上必须逐值等于它，参数化时拿它当
/// 对账基准（见 `the_formula_reproduces_the_historical_tables`）。
#[cfg(test)]
pub const WIDE: Chrome = Chrome {
    status_h: 36.0,
    stage_top: 92.0,
    cart_foot: (480.0 + 202.0) / 2.0,
    mouth_top: 480.0 - 58.0,
    mouth_h: 58.0,
    hint_top: 480.0 - 58.0 + (58.0 - 24.0) / 2.0,
    board_rest: (174.0, 150.0),
    stage_w: 276.0,
    stage_h: 228.0,
};

/// 640×480：高度与 Wide 相同，y 轴一个数都不动（设计 D4）。
#[cfg(test)]
pub const STANDARD: Chrome = Chrome {
    status_h: 36.0,
    stage_top: 92.0,
    cart_foot: 341.0,
    mouth_top: 422.0,
    mouth_h: 58.0,
    hint_top: 439.0,
    board_rest: (134.0, 150.0),
    stage_w: 264.0,
    stage_h: 220.0,
};

/// 720×720（S2 贴底版，设计 §5.3）：插槽带贴着卡带脚线，多出的 240px
/// 分给上方地板和下方的"机壳"暗部。
#[cfg(test)]
pub const SQUARE: Chrome = Chrome {
    status_h: 36.0,
    stage_top: 96.0,
    cart_foot: 560.0,
    mouth_top: 568.0,
    mouth_h: 58.0,
    hint_top: 636.0,
    board_rest: (174.0, 250.0),
    stage_w: 320.0,
    stage_h: 420.0,
};

/// Wide 构图在更高画布上的纵向留白（方屏 120，其它 0）。
///
/// 这些屏幕（街机柜、同步动画）是按 720×480 手摆的；方屏上把整块
/// 构图垂直居中，比例完全不变，比逐项重排安全。
pub fn tall_offset() -> f32 {
    ((crate::canvas::out_h() as f32 - 480.0) * 0.5).max(0.0)
}

/// 一行内容的宽度：按画布边距算（Wide 上 672、640 上 592、1024 上 976）。
///
/// 旧版有一个 672 的上限，那是给"PC 窗口拉宽"准备的；现在画布只跟着面板走，
/// 上限会把 1024 宽的两侧各空出 150 px，所以按边距直接算。
pub fn row_w() -> f32 {
    crate::canvas::out_w() as f32 - 48.0
}

/// 一张宽卡片/对话框的宽度：左右各留 48（Wide 上 624、640 上 544）。
pub fn wide_card_w() -> f32 {
    crate::canvas::out_w() as f32 - 96.0
}

/// 当前画布的锚点表。
///
/// 按画布尺寸现算，不再查三张常数表：同比例的任意分辨率（1024×768、800×600、
/// 1024×1024…）都拿到一套与自己的高度对齐的基准线，底部那几条永远贴着底边。
/// 三个参考尺寸的结果与 [`WIDE`] / [`STANDARD`] / [`SQUARE`] 逐值相等。
pub fn chrome() -> Chrome {
    chrome_for(canvas())
}

/// 任意画布的锚点表：顶部固定的留在顶部，底部固定的按 `h` 往下推。
///
/// 规则（与历史表的对账见 `the_formula_reproduces_the_historical_tables`）：
/// - 3:2 / 4:3：`stage_top` 92、`cart_foot` 距底 139、`mouth_top` 距底 58、
///   `hint_top` 距底 41；
/// - 1:1（S2 贴底版）：`stage_top` 96、`cart_foot` 距底 160、`mouth_top` 距底 152、
///   `hint_top` 距底 84；
/// - `board_rest.x` 一律把 372 宽的 PCB 居中；`stage_w/h` 是美术尺寸，按画幅固定。
pub fn chrome_for(canvas: Canvas) -> Chrome {
    let w = canvas.w() as f32;
    let h = canvas.h() as f32;
    let board_x = (w - 372.0) / 2.0;
    match canvas.class() {
        Class::Wide => Chrome {
            status_h: 36.0,
            stage_top: 92.0,
            cart_foot: h - 139.0,
            mouth_top: h - 58.0,
            mouth_h: 58.0,
            hint_top: h - 41.0,
            board_rest: (board_x, 150.0),
            stage_w: 276.0,
            stage_h: 228.0,
        },
        Class::Standard => Chrome {
            status_h: 36.0,
            stage_top: 92.0,
            cart_foot: h - 139.0,
            mouth_top: h - 58.0,
            mouth_h: 58.0,
            hint_top: h - 41.0,
            board_rest: (board_x, 150.0),
            stage_w: 264.0,
            stage_h: 220.0,
        },
        Class::Square => Chrome {
            status_h: 36.0,
            stage_top: 96.0,
            cart_foot: h - 160.0,
            mouth_top: h - 152.0,
            mouth_h: 58.0,
            hint_top: h - 84.0,
            board_rest: (board_x, 250.0),
            stage_w: 320.0,
            stage_h: 420.0,
        },
    }
}

#[cfg(test)]
mod tests {
    // 这些断言是"Wide 数值不许动"的红线，常量比较是有意的。
    #![allow(clippy::assertions_on_constants)]

    use super::*;
    use crate::canvas::{set_canvas, with_canvas, Canvas};

    #[test]
    #[allow(clippy::assertions_on_constants)] // 这些等式就是零回归红线
    fn the_wide_table_is_the_historical_layout() {
        // 这些等式就是 v1.1.34 的代码本身。
        assert_eq!(WIDE.status_h, 36.0);
        assert_eq!(WIDE.stage_top, 92.0);
        assert_eq!(WIDE.cart_foot, 341.0);
        assert_eq!(WIDE.mouth_top, 422.0);
        assert_eq!(WIDE.mouth_h, 58.0);
        assert_eq!(WIDE.hint_top, 439.0);
    }

    #[test]
    fn the_standard_table_keeps_every_vertical_anchor() {
        // 640×480 与 720×480 同高：y 轴不动是设计 D4 的核心；x 相关的
        // 舞台/停靠点当然要按 640 宽重算。
        for (a, b) in [
            (STANDARD.status_h, WIDE.status_h),
            (STANDARD.stage_top, WIDE.stage_top),
            (STANDARD.cart_foot, WIDE.cart_foot),
            (STANDARD.mouth_top, WIDE.mouth_top),
            (STANDARD.mouth_h, WIDE.mouth_h),
            (STANDARD.hint_top, WIDE.hint_top),
        ] {
            assert_eq!(a, b, "a vertical anchor moved on 640×480");
        }
        // x 轴：PCB 在 640 上要重新居中（(640-372)/2 = 134）。
        assert_eq!(STANDARD.board_rest, (134.0, WIDE.board_rest.1));
    }

    #[test]
    fn the_square_table_keeps_the_cart_above_the_slot() {
        assert!(
            SQUARE.cart_foot <= SQUARE.mouth_top,
            "cart overlaps the slot"
        );
        assert!(SQUARE.mouth_top + SQUARE.mouth_h <= 720.0);
        assert!(SQUARE.hint_top >= SQUARE.mouth_top);
        assert!(SQUARE.status_h < SQUARE.stage_top);
        assert!(SQUARE.stage_top < SQUARE.cart_foot);
        // 多出来的 240 px 至少要有一半落在卡带上方，方屏不该只把内容顶在角落。
        assert!(SQUARE.cart_foot - SQUARE.status_h >= 480.0);
    }

    /// 参数化后的公式必须在三个参考尺寸上**逐值**等于历史表（零回归红线）。
    #[test]
    fn the_formula_reproduces_the_historical_tables() {
        for (canvas, table) in [
            (Canvas::WIDE, WIDE),
            (Canvas::STANDARD, STANDARD),
            (Canvas::SQUARE, SQUARE),
        ] {
            assert_eq!(chrome_for(canvas), table, "{canvas} 的锚点被公式改动了");
        }
    }

    #[test]
    fn every_canvas_gets_its_own_table() {
        with_canvas(Canvas::WIDE, || assert_eq!(chrome(), WIDE));
        with_canvas(Canvas::STANDARD, || assert_eq!(chrome(), STANDARD));
        with_canvas(Canvas::SQUARE, || assert_eq!(chrome(), SQUARE));
        assert_eq!(
            crate::canvas::out_h(),
            480,
            "the thread canvas was restored"
        );
    }

    #[test]
    fn every_anchor_lands_inside_its_own_canvas() {
        for canvas in Canvas::ALL {
            with_canvas(canvas, || {
                let c = chrome();
                let h = canvas.h() as f32;
                let w = canvas.w() as f32;
                assert!(c.status_h > 0.0 && c.status_h < h, "{canvas}");
                assert!(c.stage_top < c.cart_foot, "{canvas}");
                assert!(c.mouth_top + c.mouth_h <= h, "{canvas}");
                assert!(c.hint_top + 24.0 <= h, "{canvas}");
                assert!(c.stage_top < h && w > 0.0, "{canvas}");
            });
        }
    }

    #[test]
    fn the_tables_follow_the_thread_canvas() {
        set_canvas(Canvas::SQUARE);
        assert_eq!(chrome().mouth_top, 568.0);
        set_canvas(Canvas::WIDE);
        assert_eq!(chrome().mouth_top, 422.0);
    }
}
