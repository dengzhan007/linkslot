use crate::canvas::Canvas;

const LINE_PX: f32 = 2.0;

const DOT_T: f32 = 0.12;

const OVERSHOOT: f32 = 0.6;

pub fn screen_scale(t: f32) -> f32 {
    screen_scale_on(Canvas::WIDE, t)
}

pub fn screen_width(t: f32) -> f32 {
    screen_width_on(Canvas::WIDE, t)
}

/// 收起时的高度比例；最后落在画布高度的 1 个像素线上。
pub fn screen_scale_on(canvas: Canvas, t: f32) -> f32 {
    let left = 1.0 - t.clamp(0.0, 1.0);
    1.0 - (1.0 - LINE_PX / canvas.h() as f32) * left * left
}

/// 收起时的宽度比例；最后落在画布宽度的 1 个像素线上。
pub fn screen_width_on(canvas: Canvas, t: f32) -> f32 {
    let left = 1.0 - (t.clamp(0.0, 1.0) / DOT_T).min(1.0);
    1.0 - (1.0 - LINE_PX / canvas.w() as f32) * left
}

pub fn screen_brightness(t: f32) -> f32 {
    let left = 1.0 - t.clamp(0.0, 1.0);
    1.0 + OVERSHOOT * left * left
}

/// 开机 / 关机动画的当前矩形：终态就是该机种在这张画布上的 `base_rect`，
/// 收起时收向画布中心。`t = 1` 是"屏幕亮着"的终态。
pub fn screen_rect(canvas: Canvas, src_w: u32, src_h: u32, t: f32) -> (f32, f32, f32, f32) {
    let (_, _, base_w, base_h) = crate::system::base_rect(canvas, src_w, src_h);
    screen_rect_from(canvas, base_w, base_h, t)
}

/// 同 [`screen_rect`]，但终态是保持比例的分数缩放矩形（铺满高度）。
pub fn screen_rect_fit(canvas: Canvas, src_w: u32, src_h: u32, t: f32) -> (f32, f32, f32, f32) {
    let (_, _, base_w, base_h) = crate::system::base_rect_fit(canvas, src_w, src_h);
    screen_rect_from(canvas, base_w, base_h, t)
}

/// 同 [`screen_rect_fit`]，但终态按指定显示宽高比铺满（主机 4:3 画面用）。
pub fn screen_rect_aspect(canvas: Canvas, aspect: f32, t: f32) -> (f32, f32, f32, f32) {
    let (_, _, base_w, base_h) = crate::system::base_rect_aspect(canvas, aspect);
    screen_rect_from(canvas, base_w, base_h, t)
}

fn screen_rect_from(canvas: Canvas, base_w: f32, base_h: f32, t: f32) -> (f32, f32, f32, f32) {
    let w = base_w * screen_width_on(canvas, t);
    let h = base_h * screen_scale_on(canvas, t);
    (
        (canvas.w() as f32 - w) / 2.0,
        (canvas.h() as f32 - h) / 2.0,
        w,
        h,
    )
}

/// 遮罩的自定义画面窗口在开关机动画里的当前矩形（画布像素、左上原点）。
///
/// `t = 1` 就是窗口本身；收起时收向窗口自己的中心，而不是画布中心，
/// 这样带偏移的窗口不会在动画结束/开始时跳一下。
pub fn window_rect(canvas: Canvas, window: [f32; 4], t: f32) -> (f32, f32, f32, f32) {
    let w = window[2] * screen_width_on(canvas, t);
    let h = window[3] * screen_scale_on(canvas, t);
    (
        window[0] + (window[2] - w) / 2.0,
        window[1] + (window[3] - h) / 2.0,
        w,
        h,
    )
}

/// Wide 基线包装（720×480 的历史语义）。
pub fn screen_rect_wide(src_w: u32, src_h: u32, t: f32) -> (f32, f32, f32, f32) {
    screen_rect(Canvas::WIDE, src_w, src_h, t)
}

pub fn screen_rect_fit_wide(src_w: u32, src_h: u32, t: f32) -> (f32, f32, f32, f32) {
    screen_rect_fit(Canvas::WIDE, src_w, src_h, t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_animation_settles_on_the_canvas_base_rect() {
        // GBA 收尾必须还是从前的整块 720x480，否则老机种会掉像素。
        assert_eq!(screen_rect_wide(240, 160, 1.0), (0.0, 0.0, 720.0, 480.0));
        assert_eq!(
            screen_rect_wide(256, 224, 1.0),
            crate::system::base_rect_wide(256, 224)
        );
    }

    #[test]
    fn the_fit_animation_settles_on_the_fractional_rect() {
        let (x, y, w, h) = screen_rect_fit_wide(256, 224, 1.0);
        assert!((y - 0.0).abs() < 1e-4, "top bar at rest: {y}");
        assert!((h - 480.0).abs() < 1e-4, "height at rest: {h}");
        assert!((w - 548.5714).abs() < 0.01, "width at rest: {w}");
        assert!((x - 85.7143).abs() < 0.01, "left margin at rest: {x}");
    }

    #[test]
    fn the_animation_settles_on_the_new_canvases_too() {
        // 4:3：GBA 的 3 倍塞不进 640 宽，终态是 2 倍居中。
        assert_eq!(
            screen_rect(Canvas::STANDARD, 240, 160, 1.0),
            (80.0, 80.0, 480.0, 320.0)
        );
        // 1:1：GBA 3 倍 = 720×480，上下各 120。
        assert_eq!(
            screen_rect(Canvas::SQUARE, 240, 160, 1.0),
            (0.0, 120.0, 720.0, 480.0)
        );
        // 开机动画的起点仍在画布中心。
        let (x, y, w, h) = screen_rect(Canvas::SQUARE, 240, 160, 0.0);
        assert!(w <= 2.0 && h <= 2.0, "collapsed to {w}x{h} at t=0");
        assert!((x - 359.0).abs() < 1.0 && (y - 359.0).abs() < 1.0);
    }

    /// 4:3 的画面只允许两侧或上下有黑边，不能四边都留。
    #[test]
    fn a_four_three_picture_touches_two_edges() {
        assert_eq!(
            screen_rect_aspect(Canvas::STANDARD, 4.0 / 3.0, 1.0),
            (0.0, 0.0, 640.0, 480.0)
        );
        assert_eq!(
            screen_rect_aspect(Canvas::SQUARE, 4.0 / 3.0, 1.0),
            (0.0, 90.0, 720.0, 540.0)
        );
        assert_eq!(
            screen_rect_aspect(Canvas::WIDE, 4.0 / 3.0, 1.0),
            (40.0, 0.0, 640.0, 480.0)
        );
    }

    #[test]
    fn a_custom_window_settles_on_itself_and_collapses_to_its_centre() {
        // GBA 在 640×480 上贴着顶、底部让出 53px 的窗口。
        let window = [0.0, 0.0, 640.0, 427.0];
        assert_eq!(window_rect(Canvas::STANDARD, window, 1.0), (0.0, 0.0, 640.0, 427.0));

        // 偏心的窗口：收起时落在窗口中心，不是画布中心。
        let offset = [20.0, 0.0, 600.0, 400.0];
        let (x, y, w, h) = window_rect(Canvas::STANDARD, offset, 0.0);
        assert!(w <= 2.0 && h <= 2.0, "collapsed to {w}x{h} at t=0");
        let cx = x + w / 2.0;
        let cy = y + h / 2.0;
        assert!((cx - 320.0).abs() < 0.5, "centre x is {cx}");
        assert!((cy - 200.0).abs() < 0.5, "centre y is {cy}");

        // 中间值在两者之间，中心不动（宽度在 DOT_T=0.12 内先弹开，取更早的时刻看缩放）。
        let (mx, my, mw, mh) = window_rect(Canvas::STANDARD, offset, 0.06);
        assert!(mw > 2.0 && mw < 600.0, "mid width is {mw}");
        assert!(mh > 2.0 && mh < 400.0, "mid height is {mh}");
        assert!((mx + mw / 2.0 - 320.0).abs() < 0.01 && (my + mh / 2.0 - 200.0).abs() < 0.01);
    }
}
