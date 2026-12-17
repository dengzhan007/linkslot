//! 屏幕反射（漏光）pass。
//!
//! 纯移植自 RetroGame66/LUCKLUCK-SLOT（MIT，commit `25e39ec`）
//! `crates/slot-gfx/src/fbo.rs` 的 `draw_reflection` / `resize_blur` 与 `shaders.rs`
//! 的 `BLUR_FRAG` / `REFLECT_FRAG`；本项目的适配只有：
//! - 去掉了本项目没有的色彩矩阵/色板 uniform；
//! - 输出尺寸跟随 `Compositor` 的实际主 FBO（高分屏窗口可能大于逻辑画幅）；
//! - 亮度乘以当前熄屏动画系数，熄屏时漏光一起消失。
//!
//! 每帧只读当前游戏帧与遮罩，不保存历史帧。
use crate::quad::Quad;
use crate::shaders::{BLUR_FRAG, RECT_VERT, REFLECT_FRAG};
use crate::surface::GfxError;

/// 模糊目标是源帧的同分辨率副本（`REFLECT_DIV = 1`）。
const REFLECT_DIV: u32 = 1;
/// 漏光从屏幕窗口边缘向外衰减到零的距离（离屏像素）。
pub const REFLECT_MARGIN: f32 = 64.0;
/// 窗口边缘处漏光的最大不透明度。
pub const REFLECT_GAIN: f32 = 0.75;

pub(crate) struct GlowPass {
    blur_prog: gl::types::GLuint,
    reflect_prog: gl::types::GLuint,
    blur_fbo: gl::types::GLuint,
    blur_tex: gl::types::GLuint,
    /// 1×1 全透明遮罩：没有选择遮罩但手动开启「反射」滤镜时，整圈窗口外都可漏光。
    open_mask: gl::types::GLuint,
    blur_size: (u32, u32),
    u_blur_tex: gl::types::GLint,
    u_blur_step: gl::types::GLint,
    u_blur_target: gl::types::GLint,
    u_blur_rect: gl::types::GLint,
    u_reflect_blur: gl::types::GLint,
    u_reflect_mask: gl::types::GLint,
    u_reflect_target: gl::types::GLint,
    u_reflect_rect: gl::types::GLint,
    u_win: gl::types::GLint,
    u_panel: gl::types::GLint,
    u_margin: gl::types::GLint,
    u_gain: gl::types::GLint,
}

impl GlowPass {
    pub fn new() -> Result<Self, GfxError> {
        let blur_prog = crate::shaders::program(RECT_VERT, BLUR_FRAG)?;
        let reflect_prog = match crate::shaders::program(RECT_VERT, REFLECT_FRAG) {
            Ok(prog) => prog,
            Err(err) => {
                unsafe { gl::DeleteProgram(blur_prog) };
                return Err(err);
            }
        };
        unsafe {
            gl::UseProgram(blur_prog);
            gl::Uniform1i(crate::gl::uniform_location(blur_prog, "u_tex"), 0);
            let u_blur_tex = crate::gl::uniform_location(blur_prog, "u_tex");
            let u_blur_step = crate::gl::uniform_location(blur_prog, "u_step");
            let u_blur_target = crate::gl::uniform_location(blur_prog, "u_target");
            let u_blur_rect = crate::gl::uniform_location(blur_prog, "u_rect");

            gl::UseProgram(reflect_prog);
            gl::Uniform1i(crate::gl::uniform_location(reflect_prog, "u_blur"), 0);
            gl::Uniform1i(crate::gl::uniform_location(reflect_prog, "u_mask"), 1);
            let open_mask = crate::gl::texture(
                1,
                1,
                gl::NEAREST,
                gl::CLAMP_TO_EDGE,
                gl::RGBA,
                Some(&[0, 0, 0, 0]),
            );
            let u_reflect_blur = crate::gl::uniform_location(reflect_prog, "u_blur");
            let u_reflect_mask = crate::gl::uniform_location(reflect_prog, "u_mask");
            let u_reflect_target = crate::gl::uniform_location(reflect_prog, "u_target");
            let u_reflect_rect = crate::gl::uniform_location(reflect_prog, "u_rect");
            let u_win = crate::gl::uniform_location(reflect_prog, "u_win");
            let u_panel = crate::gl::uniform_location(reflect_prog, "u_panel");
            let u_margin = crate::gl::uniform_location(reflect_prog, "u_margin");
            let u_gain = crate::gl::uniform_location(reflect_prog, "u_gain");
            Ok(Self {
                blur_prog,
                reflect_prog,
                blur_fbo: 0,
                blur_tex: 0,
                open_mask,
                blur_size: (0, 0),
                u_blur_tex,
                u_blur_step,
                u_blur_target,
                u_blur_rect,
                u_reflect_blur,
                u_reflect_mask,
                u_reflect_target,
                u_reflect_rect,
                u_win,
                u_panel,
                u_margin,
                u_gain,
            })
        }
    }

    /// 按当前核心的真实帧尺寸重建模糊目标。失败时把句柄清零，调用方跳过漏光即可。
    fn ensure_blur(&mut self, w: u32, h: u32, restore_fbo: gl::types::GLuint) -> bool {
        let (w, h) = ((w / REFLECT_DIV).max(1), (h / REFLECT_DIV).max(1));
        if self.blur_size == (w, h) {
            return self.blur_fbo != 0 && self.blur_tex != 0;
        }
        unsafe {
            if self.blur_tex != 0 {
                gl::DeleteTextures(1, &self.blur_tex);
            }
            if self.blur_fbo != 0 {
                gl::DeleteFramebuffers(1, &self.blur_fbo);
            }
            let tex = crate::gl::texture(w, h, gl::LINEAR, gl::CLAMP_TO_EDGE, gl::RGBA, None);
            let mut fbo = 0;
            gl::GenFramebuffers(1, &mut fbo);
            gl::BindFramebuffer(gl::FRAMEBUFFER, fbo);
            gl::FramebufferTexture2D(
                gl::FRAMEBUFFER,
                gl::COLOR_ATTACHMENT0,
                gl::TEXTURE_2D,
                tex,
                0,
            );
            let status = gl::CheckFramebufferStatus(gl::FRAMEBUFFER);
            self.blur_size = (w, h);
            if status != gl::FRAMEBUFFER_COMPLETE {
                gl::DeleteFramebuffers(1, &fbo);
                gl::DeleteTextures(1, &tex);
                self.blur_fbo = 0;
                self.blur_tex = 0;
                gl::BindFramebuffer(gl::FRAMEBUFFER, restore_fbo);
                return false;
            }
            self.blur_fbo = fbo;
            self.blur_tex = tex;
            gl::BindFramebuffer(gl::FRAMEBUFFER, restore_fbo);
            true
        }
    }

    /// 画一帧漏光。`frame` 是游戏源纹理与逻辑画布尺寸；`win` 已换算成主 FBO 像素矩形；
    /// `gain` 已包含效果强度与熄屏系数；`margin` 已按 FBO 缩放比例换算。
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        quad: &Quad,
        out_fbo: gl::types::GLuint,
        out_size: (u32, u32),
        frame: gl::types::GLuint,
        source_size: (u32, u32),
        win: [f32; 4],
        mask: Option<gl::types::GLuint>,
        gain: f32,
        margin: f32,
    ) {
        if out_fbo == 0
            || frame == 0
            || source_size.0 == 0
            || source_size.1 == 0
            || win[2] <= 1.0
            || win[3] <= 1.0
            || gain <= 0.0
            || margin <= 0.0
        {
            return;
        }
        if !self.ensure_blur(source_size.0, source_size.1, out_fbo) {
            return;
        }
        let (bw, bh) = self.blur_size;
        let (ow, oh) = out_size;
        let mask = mask.unwrap_or(self.open_mask);
        unsafe {
            // 1. 3×3 盒式平均：当前游戏帧 → 同分辨率模糊目标。
            gl::BindFramebuffer(gl::FRAMEBUFFER, self.blur_fbo);
            gl::Viewport(0, 0, bw as i32, bh as i32);
            gl::Disable(gl::BLEND);
            gl::UseProgram(self.blur_prog);
            gl::ActiveTexture(gl::TEXTURE0);
            gl::BindTexture(gl::TEXTURE_2D, frame);
            gl::Uniform1i(self.u_blur_tex, 0);
            gl::Uniform2f(
                self.u_blur_step,
                1.0 / source_size.0 as f32,
                1.0 / source_size.1 as f32,
            );
            gl::Uniform2f(self.u_blur_target, bw as f32, bh as f32);
            gl::Uniform4f(self.u_blur_rect, 0.0, 0.0, bw as f32, bh as f32);
            quad.draw();

            // 2. 全幅漏光：模糊边缘颜色 + 距离衰减 + 遮罩透明孔，叠在边框美术之上。
            gl::BindFramebuffer(gl::FRAMEBUFFER, out_fbo);
            gl::Viewport(0, 0, ow as i32, oh as i32);
            gl::Enable(gl::BLEND);
            gl::BlendFunc(gl::SRC_ALPHA, gl::ONE_MINUS_SRC_ALPHA);
            gl::UseProgram(self.reflect_prog);
            gl::ActiveTexture(gl::TEXTURE0);
            gl::BindTexture(gl::TEXTURE_2D, self.blur_tex);
            gl::ActiveTexture(gl::TEXTURE1);
            gl::BindTexture(gl::TEXTURE_2D, mask);
            gl::ActiveTexture(gl::TEXTURE0);
            gl::Uniform1i(self.u_reflect_blur, 0);
            gl::Uniform1i(self.u_reflect_mask, 1);
            gl::Uniform2f(self.u_reflect_target, ow as f32, oh as f32);
            gl::Uniform2f(self.u_panel, ow as f32, oh as f32);
            gl::Uniform4f(self.u_reflect_rect, 0.0, 0.0, ow as f32, oh as f32);
            gl::Uniform4f(self.u_win, win[0], win[1], win[2], win[3]);
            gl::Uniform1f(self.u_margin, margin);
            gl::Uniform1f(self.u_gain, gain);
            quad.draw();
            gl::Disable(gl::BLEND);
        }
    }
}

impl Drop for GlowPass {
    fn drop(&mut self) {
        unsafe {
            if self.blur_fbo != 0 {
                gl::DeleteFramebuffers(1, &self.blur_fbo);
            }
            if self.blur_tex != 0 {
                gl::DeleteTextures(1, &self.blur_tex);
            }
            gl::DeleteTextures(1, &self.open_mask);
            gl::DeleteProgram(self.blur_prog);
            gl::DeleteProgram(self.reflect_prog);
        }
    }
}

/// 与 `REFLECT_FRAG` 一致的 CPU 参考：某面板像素在窗口坐标 `t`（窗口内为 0..1）的
/// 漏光不透明度。`hole` 是遮罩 alpha < 0.5 的结果；用于单元测试，不参与设备渲染。
#[cfg(test)]
pub(crate) fn glow_alpha(t: [f32; 2], win: [f32; 2], hole: bool, gain: f32, margin: f32) -> f32 {
    let outside = t[0] < 0.0 || t[1] < 0.0 || t[0] > 1.0 || t[1] > 1.0;
    if !outside || !hole {
        return 0.0;
    }
    let dx = (-t[0]).max(t[0] - 1.0).max(0.0) * win[0];
    let dy = (-t[1]).max(t[1] - 1.0).max(0.0) * win[1];
    let fade = (1.0 - dx.max(dy) / margin).clamp(0.0, 1.0);
    fade * fade * gain
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glow_is_only_outside_the_window_and_fades_with_squared_distance() {
        let win = [480.0, 320.0];
        assert_eq!(
            glow_alpha([0.5, 0.5], win, true, REFLECT_GAIN, REFLECT_MARGIN),
            0.0
        );
        assert_eq!(
            glow_alpha([0.0, 0.5], win, true, REFLECT_GAIN, REFLECT_MARGIN),
            0.0
        );
        let just_outside = glow_alpha([-1e-6, 0.5], win, true, REFLECT_GAIN, REFLECT_MARGIN);
        let edge = glow_alpha([-1.0 / 480.0, 0.5], win, true, REFLECT_GAIN, REFLECT_MARGIN);
        let half = glow_alpha(
            [-32.0 / 480.0, 0.5],
            win,
            true,
            REFLECT_GAIN,
            REFLECT_MARGIN,
        );
        let far = glow_alpha(
            [-64.0 / 480.0, 0.5],
            win,
            true,
            REFLECT_GAIN,
            REFLECT_MARGIN,
        );
        assert!(
            (just_outside - 0.75).abs() < 1e-4,
            "full gain just outside the edge: {just_outside}"
        );
        assert!((edge - 0.75 * (63.0_f32 / 64.0).powi(2)).abs() < 1e-5);
        assert!(
            (half - 0.75 * 0.25).abs() < 1e-5,
            "32px out is a quarter: {half}"
        );
        assert_eq!(far, 0.0, "glow ends at 64px");
        let vertical = glow_alpha(
            [0.5, -32.0 / 320.0],
            win,
            true,
            REFLECT_GAIN,
            REFLECT_MARGIN,
        );
        assert!(
            (vertical - half).abs() < 1e-5,
            "same pixel width on every side"
        );
    }

    #[test]
    fn mask_alpha_is_only_a_hole_or_a_wall_not_a_strength() {
        let win = [480.0, 320.0];
        let open = [-32.0 / 480.0, 0.5];
        assert_eq!(
            glow_alpha(open, win, false, REFLECT_GAIN, REFLECT_MARGIN),
            0.0
        );
        let hole = glow_alpha(open, win, true, REFLECT_GAIN, REFLECT_MARGIN);
        assert!((hole - 0.75 * 0.25).abs() < 1e-5);
        let dim = glow_alpha(open, win, true, REFLECT_GAIN * 0.5, REFLECT_MARGIN);
        assert!(
            (dim - hole * 0.5).abs() < 1e-5,
            "only gain scales brightness"
        );
    }
}
