use std::ffi::c_void;
use std::fmt;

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

pub fn fit_scale(win_w: u32, win_h: u32) -> u32 {
    (win_w / OUT_W).min(win_h / OUT_H).max(1)
}

pub fn fit_rect(win_w: u32, win_h: u32) -> (i32, i32, i32, i32) {
    let s = fit_scale(win_w, win_h) as i32;
    let (w, h) = (OUT_W as i32 * s, OUT_H as i32 * s);
    ((win_w as i32 - w) / 2, (win_h as i32 - h) / 2, w, h)
}

pub fn blit_rect_fit(panel: (u32, u32), shake: f32) -> (i32, i32, i32, i32) {
    let scale = (panel.0 as f32 / OUT_W as f32).min(panel.1 as f32 / OUT_H as f32);
    let w = (OUT_W as f32 * scale).round() as i32;
    let h = (OUT_H as f32 * scale).round() as i32;
    let dx = (shake * scale).round() as i32;
    (
        (panel.0 as i32 - w) / 2 + dx,
        (panel.1 as i32 - h) / 2,
        w,
        h,
    )
}

pub fn blit_rect(window: (u32, u32), shake: f32) -> (i32, i32, i32, i32) {
    if crate::bezel::framed(window) {
        let (x, y, w, h) = crate::bezel::screen_rect(window);
        let dx = shake * w as f32 / OUT_W as f32;
        return (x + dx.round() as i32, window.1 as i32 - y - h, w, h);
    }
    if window.0 < OUT_W || window.1 < OUT_H {
        return blit_rect_fit(window, shake);
    }
    let (x, y, w, h) = fit_rect(window.0, window.1);
    let dx = shake * fit_scale(window.0, window.1) as f32;
    (x + dx.round() as i32, y, w, h)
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
            let src = ((dx * w + (w - 1 - dy)) * 4) as usize;
            let dst = ((dy * h + dx) * 4) as usize;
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
