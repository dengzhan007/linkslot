//! 「反射」着色器的帧间反馈通道。
//!
//! 反射式 LCD 的液晶响应慢：像素变亮时拖得久，变暗时收得快。这里用两张
//! 源分辨率纹理来回累加上一帧，再把结果交给 `GAME_FRAG` 做柔化、像素栅格
//! 和上下两条玻璃反光。只有选中「反射」时才创建这条通道。
use crate::quad::Quad;
use crate::surface::GfxError;

/// 像素由暗转亮的时间常数（毫秒）。与 GBA 实测观感接近：比转暗慢约一倍。
pub const LIGHTER_MS: f32 = 20.0;
/// 像素由亮转暗的时间常数（毫秒）。
pub const DARKER_MS: f32 = 10.0;
/// GBA 的典型刷新率；残影按呈现帧衰减。
pub const REFRESH_HZ: f32 = 59.73;

fn keep(ms: f32) -> f32 {
    (-1000.0 / (REFRESH_HZ * ms)).exp()
}

/// 每帧保留的上一帧比例：`[转亮, 转暗]`，与 `REFLECT_FRAG` 的 `u_keep` 相同。
pub fn response() -> [f32; 2] {
    [keep(LIGHTER_MS), keep(DARKER_MS)]
}

/// 与 `REFLECT_FRAG` 等价的 CPU 版本，用来校验残影的衰减方向与收尾行为。
#[cfg(test)]
pub fn settle(now: [f32; 3], was: [f32; 3], keep: [f32; 2]) -> [f32; 3] {
    std::array::from_fn(|i| {
        if (now[i] - was[i]).abs() <= 1.5 / 255.0 {
            now[i]
        } else if now[i] >= was[i] {
            now[i] + (was[i] - now[i]) * keep[0]
        } else {
            now[i] + (was[i] - now[i]) * keep[1]
        }
    })
}

pub(crate) struct ReflectPass {
    prog: gl::types::GLuint,
    u_keep: gl::types::GLint,
    tex: [gl::types::GLuint; 2],
    fbo: [gl::types::GLuint; 2],
    shown: usize,
    primed: bool,
    size: (u32, u32),
}

impl ReflectPass {
    pub fn new(w: u32, h: u32) -> Result<Self, GfxError> {
        let prog =
            crate::shaders::program(crate::shaders::BLIT_VERT, crate::shaders::REFLECT_FRAG)?;
        let mut this = ReflectPass {
            prog,
            u_keep: 0,
            tex: [0; 2],
            fbo: [0; 2],
            shown: 0,
            primed: false,
            size: (w, h),
        };
        unsafe {
            let mut previous = 0;
            gl::GetIntegerv(gl::FRAMEBUFFER_BINDING, &mut previous);
            gl::GenFramebuffers(2, this.fbo.as_mut_ptr());
            for i in 0..2 {
                this.tex[i] =
                    crate::gl::texture(w, h, gl::LINEAR, gl::CLAMP_TO_EDGE, gl::RGBA, None);
                gl::BindFramebuffer(gl::FRAMEBUFFER, this.fbo[i]);
                gl::FramebufferTexture2D(
                    gl::FRAMEBUFFER,
                    gl::COLOR_ATTACHMENT0,
                    gl::TEXTURE_2D,
                    this.tex[i],
                    0,
                );
                let status = gl::CheckFramebufferStatus(gl::FRAMEBUFFER);
                if status != gl::FRAMEBUFFER_COMPLETE {
                    gl::BindFramebuffer(gl::FRAMEBUFFER, previous as gl::types::GLuint);
                    return Err(GfxError::Framebuffer(status));
                }
            }
            gl::BindFramebuffer(gl::FRAMEBUFFER, previous as gl::types::GLuint);
            gl::UseProgram(this.prog);
            gl::Uniform1i(crate::gl::uniform_location(this.prog, "u_tex"), 0);
            gl::Uniform1i(crate::gl::uniform_location(this.prog, "u_prev"), 1);
            gl::Uniform4f(
                crate::gl::uniform_location(this.prog, "u_uv"),
                0.0,
                0.0,
                1.0,
                1.0,
            );
            this.u_keep = crate::gl::uniform_location(this.prog, "u_keep");
        }
        Ok(this)
    }

    /// 丢掉历史：切着色器、换机种或熄屏再亮时，不让上一幅画面拖进来。
    pub fn reset(&mut self) {
        self.primed = false;
    }

    /// 把当前帧和上一帧混合到另一张贴图，返回这一帧的结果纹理。
    pub fn step(&mut self, game: gl::types::GLuint, quad: &Quad) -> gl::types::GLuint {
        let prev = self.tex[self.shown];
        let next = 1 - self.shown;
        let keep = if self.primed { response() } else { [0.0; 2] };
        unsafe {
            let mut target = 0;
            let mut viewport = [0; 4];
            gl::GetIntegerv(gl::FRAMEBUFFER_BINDING, &mut target);
            gl::GetIntegerv(gl::VIEWPORT, viewport.as_mut_ptr());
            let blend = gl::IsEnabled(gl::BLEND) == gl::TRUE;
            if blend {
                gl::Disable(gl::BLEND);
            }
            gl::BindFramebuffer(gl::FRAMEBUFFER, self.fbo[next]);
            gl::Viewport(0, 0, self.size.0 as i32, self.size.1 as i32);
            gl::UseProgram(self.prog);
            gl::Uniform2f(self.u_keep, keep[0], keep[1]);
            gl::ActiveTexture(gl::TEXTURE1);
            gl::BindTexture(gl::TEXTURE_2D, prev);
            gl::ActiveTexture(gl::TEXTURE0);
            gl::BindTexture(gl::TEXTURE_2D, game);
            quad.draw();
            gl::ActiveTexture(gl::TEXTURE1);
            gl::BindTexture(gl::TEXTURE_2D, 0);
            gl::ActiveTexture(gl::TEXTURE0);
            if blend {
                gl::Enable(gl::BLEND);
            }
            gl::BindFramebuffer(gl::FRAMEBUFFER, target as gl::types::GLuint);
            gl::Viewport(viewport[0], viewport[1], viewport[2], viewport[3]);
        }
        self.shown = next;
        self.primed = true;
        self.tex[next]
    }
}

impl Drop for ReflectPass {
    fn drop(&mut self) {
        unsafe {
            gl::DeleteFramebuffers(2, self.fbo.as_ptr());
            gl::DeleteTextures(2, self.tex.as_ptr());
            gl::DeleteProgram(self.prog);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reflective_panel_keeps_more_of_the_frame_when_turning_lighter() {
        let keep = response();
        assert!((keep[0] - 0.4334).abs() < 0.001, "lighter keep {}", keep[0]);
        assert!((keep[1] - 0.1878).abs() < 0.001, "darker keep {}", keep[1]);
        assert!(keep[0] > keep[1], "变亮应比变暗拖得更久");
        assert!(keep[0] > 0.0 && keep[0] < 1.0);
        assert!(keep[1] > 0.0 && keep[1] < 1.0);
    }

    #[test]
    fn a_bright_pixel_leaves_a_fading_trail_when_the_picture_goes_dark() {
        let keep = response();
        let mut lit = [1.0f32; 3];
        let after_one = settle([0.0; 3], lit, keep);
        assert!(
            (after_one[0] - keep[1]).abs() < 1e-6,
            "首帧残影 {}",
            after_one[0]
        );
        lit = settle([0.0; 3], after_one, keep);
        assert!(lit[0] > 0.0, "残影一瞬间就消失了");
        assert!(lit[0] < after_one[0], "残影没有继续变暗");
        assert!(after_one[0] > 0.15 && after_one[0] < 0.25);
    }

    #[test]
    fn a_dark_pixel_lit_again_catches_up_slower_than_it_fell() {
        let keep = response();
        let after_one = settle([1.0; 3], [0.0; 3], keep);
        let rise = after_one[0];
        let fall = settle([0.0; 3], [1.0; 3], keep)[0];
        assert!((rise - (1.0 - keep[0])).abs() < 1e-6, "rising value {rise}");
        assert!(rise < 1.0 - fall, "转亮应当慢于转暗");
    }

    #[test]
    fn sub_step_differences_snap_to_the_new_frame() {
        let keep = response();
        let now = [100.0 / 255.0; 3];
        let was = [101.0 / 255.0; 3];
        assert_eq!(settle(now, was, keep), now);
        let more = [102.0 / 255.0; 3];
        assert_ne!(settle(now, more, keep), now, "两级的差异仍应留下残影");
    }
}
