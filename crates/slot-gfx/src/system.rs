//! 机种画布：帧多大、在画布上放大几倍、摆在哪。
//!
//! 所有函数都以 [`Canvas`] 为参照：同一个 240×160 的 GBA 帧，在 720×480 上
//! 是 3 倍，在 640×480 上是 2 倍，在 720×720 上仍然是 3 倍（宽度先到顶）。
use crate::canvas::Canvas;

/// 能塞进画布的最大整数倍数。非整数缩放会让每个源像素的宽度不一样，
/// 所以宁可留黑边也不做分数缩放。
pub fn scale_for(canvas: Canvas, src_w: u32, src_h: u32) -> u32 {
    // 空画布在调用点已经被挡掉；这里再兜一层，免得除零。
    if src_w == 0 || src_h == 0 {
        return 1;
    }
    (canvas.w() / src_w).min(canvas.h() / src_h).max(1)
}

/// 能塞进画布的最大分数倍数，保持源画面比例。
///
/// 与 [`scale_for`] 的整数策略相对：SFC/FC 的 "L1 铺满高度" 用这个，把上下
/// 黑边换成左右黑边，同时不拉伸、不裁切画面。
pub fn fit_scale(canvas: Canvas, src_w: u32, src_h: u32) -> f32 {
    if src_w == 0 || src_h == 0 {
        return 1.0;
    }
    (canvas.w() as f32 / src_w as f32).min(canvas.h() as f32 / src_h as f32)
}

/// 居中放置的整数缩放矩形，坐标与画布同一坐标系。
pub fn base_rect(canvas: Canvas, src_w: u32, src_h: u32) -> (f32, f32, f32, f32) {
    let scale = scale_for(canvas, src_w, src_h) as f32;
    let w = src_w as f32 * scale;
    let h = src_h as f32 * scale;
    (
        (canvas.w() as f32 - w) / 2.0,
        (canvas.h() as f32 - h) / 2.0,
        w,
        h,
    )
}

/// 居中放置的分数缩放矩形；保持比例，通常会在左右留下黑边。
pub fn base_rect_fit(canvas: Canvas, src_w: u32, src_h: u32) -> (f32, f32, f32, f32) {
    let scale = fit_scale(canvas, src_w, src_h);
    let w = src_w as f32 * scale;
    let h = src_h as f32 * scale;
    (
        (canvas.w() as f32 - w) / 2.0,
        (canvas.h() as f32 - h) / 2.0,
        w,
        h,
    )
}

/// 能塞进画布的最大指定宽高比矩形（居中）。
///
/// 主机画面（FC/SFC/MD）在 CRT 上是 4:3，而源帧的像素是方的（256×224 等）；
/// 新画幅要按"显示宽高比"铺满，而不是按源像素比例留两侧黑边。
pub fn base_rect_aspect(canvas: Canvas, aspect: f32) -> (f32, f32, f32, f32) {
    if aspect <= 0.0 {
        return base_rect_fit(canvas, 1, 1);
    }
    let cw = canvas.w() as f32;
    let ch = canvas.h() as f32;
    let w = cw.min(ch * aspect);
    let h = w / aspect;
    ((cw - w) / 2.0, (ch - h) / 2.0, w, h)
}

/// Wide 基线包装（720×480 的历史语义）。
pub fn scale_for_wide(src_w: u32, src_h: u32) -> u32 {
    scale_for(Canvas::WIDE, src_w, src_h)
}
pub fn base_rect_wide(src_w: u32, src_h: u32) -> (f32, f32, f32, f32) {
    base_rect(Canvas::WIDE, src_w, src_h)
}

pub fn base_rect_fit_wide(src_w: u32, src_h: u32) -> (f32, f32, f32, f32) {
    base_rect_fit(Canvas::WIDE, src_w, src_h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scale_is_the_largest_integer_that_fits_the_output() {
        assert_eq!(scale_for_wide(240, 160), 3);
        assert_eq!(scale_for_wide(160, 144), 3);
        assert_eq!(scale_for_wide(256, 224), 2);
        assert_eq!(scale_for_wide(640, 480), 1);
        // 同一条 GBA 帧在 4:3 画布上只能 2 倍（宽度先到顶）。
        assert_eq!(scale_for(Canvas::STANDARD, 240, 160), 2);
        // 方屏上还是 3 倍：高度够，但宽度不够 4 倍。
        assert_eq!(scale_for(Canvas::SQUARE, 240, 160), 3);
        assert_eq!(scale_for(Canvas::SQUARE, 256, 224), 2);
    }

    #[test]
    fn the_base_rect_centres_the_scaled_canvas() {
        assert_eq!(base_rect_wide(240, 160), (0.0, 0.0, 720.0, 480.0));
        assert_eq!(base_rect_wide(256, 224), (104.0, 16.0, 512.0, 448.0));
        assert_eq!(
            base_rect(Canvas::STANDARD, 240, 160),
            (80.0, 80.0, 480.0, 320.0)
        );
        assert_eq!(
            base_rect(Canvas::SQUARE, 240, 160),
            (0.0, 120.0, 720.0, 480.0)
        );
    }

    #[test]
    fn the_fit_rect_fills_the_height_and_keeps_the_aspect() {
        let (x, y, w, h) = base_rect_fit_wide(256, 224);
        assert!((y - 0.0).abs() < 1e-4, "top bar survived: {y}");
        assert!((h - 480.0).abs() < 1e-4, "height is {h}");
        assert!(
            (w / h - 256.0 / 224.0).abs() < 1e-5,
            "fit distorted the SFC aspect: {w}x{h}"
        );
        assert!((x - (720.0 - w) / 2.0).abs() < 1e-4, "fit is not centred");
        assert!(x > 80.0 && x < 90.0, "unexpected SFC side margin: {x}");

        let (x, y, w, h) = base_rect_fit_wide(320, 224);
        assert!((y - 0.0).abs() < 1e-4, "MD top bar survived: {y}");
        assert!((h - 480.0).abs() < 1e-4, "MD height is {h}");
        assert!(
            (w / h - 320.0 / 224.0).abs() < 1e-5,
            "fit distorted the MD aspect: {w}x{h}"
        );
        assert!(
            (x - (720.0 - w) / 2.0).abs() < 1e-4,
            "MD fit is not centred"
        );
    }

    #[test]
    fn the_fit_rect_for_an_exact_canvas_still_fills_it() {
        assert_eq!(base_rect_fit_wide(240, 160), (0.0, 0.0, 720.0, 480.0));
        assert_eq!(base_rect_fit_wide(0, 0), (360.0, 240.0, 0.0, 0.0));
    }

    #[test]
    fn a_square_canvas_gives_the_four_by_three_machines_more_height() {
        // 设计 §6.4 的方屏像素表：SFC 720×630、MD 720×504、GB 720×648。
        let (_, y, w, h) = base_rect_fit(Canvas::SQUARE, 256, 224);
        assert_eq!((w.round(), h.round()), (720.0, 630.0));
        assert!((y - 45.0).abs() < 0.01, "SFC top bar {y}");
        let (_, _, w, h) = base_rect_fit(Canvas::SQUARE, 320, 224);
        assert_eq!((w.round(), h.round()), (720.0, 504.0));
        let (_, _, w, h) = base_rect_fit(Canvas::SQUARE, 160, 144);
        assert_eq!((w.round(), h.round()), (720.0, 648.0));
        // 4:3 画布：SFC 548×480、MD 640×448、GB 533×480。
        let (_, _, w, h) = base_rect_fit(Canvas::STANDARD, 256, 224);
        assert_eq!((w.round(), h.round()), (549.0, 480.0));
        let (_, _, w, h) = base_rect_fit(Canvas::STANDARD, 320, 224);
        assert_eq!((w.round(), h.round()), (640.0, 448.0));
        let (_, _, w, h) = base_rect_fit(Canvas::STANDARD, 160, 144);
        assert_eq!((w.round(), h.round()), (533.0, 480.0));
    }
}
