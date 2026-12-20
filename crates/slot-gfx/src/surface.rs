use std::ffi::c_void;
use std::fmt;

use crate::canvas::Canvas;

/// 基线画布（720×480）的宽高。
///
/// 这两个常量只剩一个含义：**Wide 画布的尺寸**，保留给金标、历史测试和
/// "Wide 基线"的语义。生产代码请用 [`Canvas::w`]/[`Canvas::h`]——画布在
/// 运行期是按面板选的（见 `canvas` 模块）。
pub const OUT_W: u32 = 720;
pub const OUT_H: u32 = 480;

#[derive(Debug)]
pub enum GfxError {
    Context(String),
    Shader(String),
    Framebuffer(u32),
}

impl fmt::Display for GfxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GfxError::Context(m) => write!(f, "gl context: {m}"),
            GfxError::Shader(m) => write!(f, "shader: {m}"),
            GfxError::Framebuffer(s) => write!(f, "framebuffer incomplete: 0x{s:x}"),
        }
    }
}

impl std::error::Error for GfxError {}

pub trait Surface {
    fn make_current(&mut self) -> Result<(), GfxError>;
    fn window_size(&self) -> (u32, u32);
    fn swap(&mut self) -> Result<(), GfxError>;
    fn proc_address(&self, name: &str) -> *const c_void;
}

/// 画布落到面板上的方式。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Output {
    /// 画布就是面板：1:1 全屏，没有缩放也没有黑边。
    Native,
    /// 画布等比缩放后居中（宿主窗口拉伸、PC 四开、外接屏）。
    Scaled,
}

/// 画布与面板的关系。精确相等才算原生（设计 D1：不做"近似"）。
pub fn output(canvas: Canvas, panel: (u32, u32)) -> Output {
    if canvas.is_native(panel) {
        Output::Native
    } else {
        Output::Scaled
    }
}

/// 能塞进窗口的最大整数倍。
pub fn fit_scale(canvas: Canvas, win_w: u32, win_h: u32) -> u32 {
    (win_w / canvas.w()).min(win_h / canvas.h()).max(1)
}

pub fn fit_rect(canvas: Canvas, win_w: u32, win_h: u32) -> (i32, i32, i32, i32) {
    let s = fit_scale(canvas, win_w, win_h) as i32;
    let (w, h) = (canvas.w() as i32 * s, canvas.h() as i32 * s);
    ((win_w as i32 - w) / 2, (win_h as i32 - h) / 2, w, h)
}

/// Fractional aspect-preserving fit used when linkSlot drives a TV/HDMI
/// framebuffer directly: unlike the handheld integer scaling path this may
/// scale 720x480 -> 1080x720 (1.5x) so the picture fills the TV height.
pub fn fill_rect(canvas: Canvas, panel: (u32, u32), shake: f32) -> (i32, i32, i32, i32) {
    let scale = (panel.0 as f32 / canvas.w() as f32).min(panel.1 as f32 / canvas.h() as f32);
    let w = (canvas.w() as f32 * scale).round() as i32;
    let h = (canvas.h() as f32 * scale).round() as i32;
    let dx = (shake * scale).round() as i32;
    (
        (panel.0 as i32 - w) / 2 + dx,
        (panel.1 as i32 - h) / 2,
        w,
        h,
    )
}

/// 面板比画布还小时，按比例缩小（分数倍）居中。
pub fn blit_rect_fit(canvas: Canvas, panel: (u32, u32), shake: f32) -> (i32, i32, i32, i32) {
    let scale = (panel.0 as f32 / canvas.w() as f32).min(panel.1 as f32 / canvas.h() as f32);
    let w = (canvas.w() as f32 * scale).round() as i32;
    let h = (canvas.h() as f32 * scale).round() as i32;
    let dx = (shake * scale).round() as i32;
    (
        (panel.0 as i32 - w) / 2 + dx,
        (panel.1 as i32 - h) / 2,
        w,
        h,
    )
}

/// 画布在面板上的矩形（左下角原点，GL 视口坐标系）。
///
/// 三条路，按优先级：
/// 1. 画布 = 面板 → 1:1 全屏（原生画布，`Output::Native`）；
/// 2. 4:3 面板 → 旧的遮罩路径：填满宽度、顶部对齐，等遮罩盖住余量；
/// 3. 其余 → 整数倍居中；面板比画布小则按比例缩。
pub fn blit_rect(canvas: Canvas, panel: (u32, u32), shake: f32) -> (i32, i32, i32, i32) {
    if canvas.is_native(panel) {
        // 抖动仍然生效：和 720×480 上 day 1 的行为一致（整数倍 1，位移取整）。
        let dx = shake.round() as i32;
        return (dx, 0, panel.0 as i32, panel.1 as i32);
    }
    // 4:3 遮罩那套只服务于 Wide（3:2 内容 + 遮罩盖住余量）的非原生面板；
    // 原生画布和 4:3/1:1 画布都按自己的比例缩放。
    if canvas.is_wide() && crate::bezel::framed(panel) {
        let (x, y, w, h) = crate::bezel::screen_rect(panel);
        let dx = shake * w as f32 / canvas.w() as f32;
        return (x + dx.round() as i32, panel.1 as i32 - y - h, w, h);
    }
    if panel.0 < canvas.w() || panel.1 < canvas.h() {
        return blit_rect_fit(canvas, panel, shake);
    }
    let (x, y, w, h) = fit_rect(canvas, panel.0, panel.1);
    let dx = shake * fit_scale(canvas, panel.0, panel.1) as f32;
    (x + dx.round() as i32, y, w, h)
}

/// Wide 基线的包装：历史测试与"720×480 语义"用。
pub fn fit_scale_wide(win_w: u32, win_h: u32) -> u32 {
    fit_scale(Canvas::WIDE, win_w, win_h)
}

pub fn fit_rect_wide(win_w: u32, win_h: u32) -> (i32, i32, i32, i32) {
    fit_rect(Canvas::WIDE, win_w, win_h)
}

pub fn blit_rect_wide(panel: (u32, u32), shake: f32) -> (i32, i32, i32, i32) {
    blit_rect(Canvas::WIDE, panel, shake)
}

pub fn blit_rect_fit_wide(panel: (u32, u32), shake: f32) -> (i32, i32, i32, i32) {
    blit_rect_fit(Canvas::WIDE, panel, shake)
}

/// Rotate the other way: some vertical boards arrive mirrored across the turn,
/// which is the 180° difference between the two directions.
pub fn rotate_ccw(xrgb: &[u8], w: u32, h: u32, out: &mut Vec<u8>) -> bool {
    let (w, h) = (w as usize, h as usize);
    if w == 0 || h == 0 || xrgb.len() < w * h * 4 {
        return false;
    }
    out.clear();
    out.resize(w * h * 4, 0);
    // Counter-clockwise: dst(x, y) = src(w - 1 - y, x).
    for dy in 0..w {
        for dx in 0..h {
            let src = (dx * w + (w - 1 - dy)) * 4;
            let dst = (dy * h + dx) * 4;
            out[dst..dst + 4].copy_from_slice(&xrgb[src..src + 4]);
        }
    }
    true
}

/// Rotate an XRGB8888 frame 90° clockwise into a portrait buffer.
///
/// TATE (vertical) arcade boards render themselves sideways in a landscape
/// canvas and expect the frontend to turn the picture; this is that turn.
/// `out` is grown to `h * w * 4` bytes.  Returns `false` for a short source.
pub fn rotate_cw(xrgb: &[u8], w: u32, h: u32, out: &mut Vec<u8>) -> bool {
    let (w, h) = (w as usize, h as usize);
    if w == 0 || h == 0 || xrgb.len() < w * h * 4 {
        return false;
    }
    out.clear();
    out.resize(w * h * 4, 0);
    // dst is h wide and w tall; a clockwise turn takes the source's bottom-left
    // corner to the destination's top-left: dst(x, y) = src(y, h - 1 - x).
    for dy in 0..w {
        for dx in 0..h {
            let src = ((h - 1 - dx) * w + dy) * 4;
            let dst = (dy * h + dx) * 4;
            out[dst..dst + 4].copy_from_slice(&xrgb[src..src + 4]);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_native_canvas_is_a_one_to_one_blit() {
        for canvas in Canvas::ALL {
            let panel = (canvas.w(), canvas.h());
            assert_eq!(output(canvas, panel), Output::Native);
            assert_eq!(
                blit_rect(canvas, panel, 0.0),
                (0, 0, panel.0 as i32, panel.1 as i32)
            );
        }
        assert_eq!(
            blit_rect(Canvas::STANDARD, (640, 480), 0.0),
            (0, 0, 640, 480),
            "640×480 must no longer take the 4:3 letterbox path"
        );
        assert_eq!(blit_rect(Canvas::SQUARE, (720, 720), 0.0), (0, 0, 720, 720));
    }

    #[test]
    fn the_native_blit_still_shakes_by_whole_pixels() {
        assert_eq!(blit_rect(Canvas::WIDE, (720, 480), 6.0), (6, 0, 720, 480));
        assert_eq!(blit_rect(Canvas::WIDE, (720, 480), -2.4), (-2, 0, 720, 480));
    }

    #[test]
    fn a_wide_canvas_on_a_foreign_panel_keeps_the_old_behaviour() {
        // 非原生面板（宿主窗口拉伸 / 外接屏）仍走旧路径。
        assert_eq!(output(Canvas::WIDE, (1500, 1000)), Output::Scaled);
        assert_eq!(
            blit_rect(Canvas::WIDE, (1500, 1000), 0.0),
            fit_rect(Canvas::WIDE, 1500, 1000)
        );
        assert_eq!(blit_rect(Canvas::WIDE, (640, 480), 0.0), (0, 53, 640, 427));
        assert_eq!(
            blit_rect(Canvas::WIDE, (1280, 960), 0.0),
            (0, 107, 1280, 853)
        );
        assert_eq!(
            blit_rect(Canvas::WIDE, (600, 480), 0.0),
            blit_rect_fit(Canvas::WIDE, (600, 480), 0.0)
        );
    }

    #[test]
    fn a_standard_canvas_on_a_wide_display_scales_with_its_own_aspect() {
        // 在 1280×960 上验证 Standard 排版：640×480 的 2 倍。
        assert_eq!(
            blit_rect(Canvas::STANDARD, (1280, 960), 0.0),
            (0, 0, 1280, 960)
        );
        assert_eq!(
            blit_rect(Canvas::STANDARD, (1500, 1000), 0.0),
            (110, 20, 1280, 960)
        );
    }

    #[test]
    fn a_square_canvas_letterboxes_on_a_wide_window() {
        assert_eq!(
            blit_rect(Canvas::SQUARE, (1280, 720), 0.0),
            (280, 0, 720, 720)
        );
    }

    #[test]
    fn a_host_tv_window_fills_height_with_fractional_scale() {
        assert_eq!(
            fill_rect(Canvas::WIDE, (1280, 720), 0.0),
            (100, 0, 1080, 720)
        );
        assert_eq!(
            fill_rect(Canvas::WIDE, (1920, 1080), 0.0),
            (150, 0, 1620, 1080)
        );
        // Shake offsets scale with the fractional blit, not canvas pixels.
        assert_eq!(
            fill_rect(Canvas::WIDE, (1280, 720), 2.0),
            (103, 0, 1080, 720)
        );
    }
}
