//! 帧混合（Slot-Lite `ghost.rs` 的移植版）。
//!
//! 两档：
//! - [`FrameBlend::Mix`]：当前帧与上一帧各占一半；
//! - [`FrameBlend::Ghosting`]：按液晶面板响应时间做指数衰减，留下「液晶拖影」。
//!
//! 与 Slot-Lite 不同，linkSlot 的帧尺寸随核心变化（`set_system`），所以
//! [`Ghost`] 的纹理/FBO 在创建时按当前源尺寸分配，换尺寸时由 `GamePass` 重建。

use crate::quad::Quad;

#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub enum FrameBlend {
    #[default]
    Off,
    Mix,
    Ghosting,
}

#[derive(Copy, Clone, PartialEq, Eq, Debug, Default)]
pub enum Lcd {
    Dmg,
    Gbc,
    #[default]
    Gba,
}

impl Lcd {
    /// `[上升沿, 下降沿]` 的 keep 系数：`exp(-1000 / 59.73 / response_ms)`。
    pub fn response(self) -> [f32; 2] {
        match self {
            Lcd::Dmg => [keep(61.0), keep(21.0)],
            Lcd::Gbc => [keep(16.0), keep(8.0)],
            Lcd::Gba => [keep(20.0), keep(10.0)],
        }
    }
}

fn keep(ms: f32) -> f32 {
    (-1000.0 / 59.73 / ms).exp()
}

pub(crate) struct Ghost {
    prog: gl::types::GLuint,
    u_keep: gl::types::GLint,
    tex: [gl::types::GLuint; 2],
    fbo: [gl::types::GLuint; 2],
    w: u32,
    h: u32,
    shown: usize,
    primed: bool,
}

impl Ghost {
    pub fn new(w: u32, h: u32) -> Result<Self, crate::surface::GfxError> {
        let prog = crate::shaders::program(crate::shaders::BLIT_VERT, crate::shaders::GHOST_FRAG)?;
        let tex = [0, 1]
            .map(|_| crate::gl::texture(w, h, gl::NEAREST, gl::CLAMP_TO_EDGE, gl::RGBA, None));
        let mut fbo = [0; 2];
        unsafe {
            gl::GenFramebuffers(2, fbo.as_mut_ptr());
            for (f, t) in fbo.iter().zip(tex) {
                gl::BindFramebuffer(gl::FRAMEBUFFER, *f);
                gl::FramebufferTexture2D(
                    gl::FRAMEBUFFER,
                    gl::COLOR_ATTACHMENT0,
                    gl::TEXTURE_2D,
                    t,
                    0,
                );
            }
            gl::BindFramebuffer(gl::FRAMEBUFFER, 0);
            gl::UseProgram(prog);
            gl::Uniform1i(crate::gl::uniform_location(prog, "u_tex"), 0);
            gl::Uniform1i(crate::gl::uniform_location(prog, "u_prev"), 1);
            gl::Uniform4f(
                crate::gl::uniform_location(prog, "u_uv"),
                0.0,
                0.0,
                1.0,
                1.0,
            );
        }
        let u_keep = crate::gl::uniform_location(prog, "u_keep");
        Ok(Ghost {
            prog,
            u_keep,
            tex,
            fbo,
            w,
            h,
            shown: 0,
            primed: false,
        })
    }

    /// 丢弃历史帧。下一帧只显示新画面，不和切换前的残影混合。
    pub fn reset(&mut self) {
        self.primed = false;
    }

    pub fn respond(&mut self, game: gl::types::GLuint, keep: [f32; 2], quad: &Quad) {
        self.draw(game, self.tex[self.shown], keep, quad);
    }

    pub fn mix(&mut self, game: gl::types::GLuint, last: gl::types::GLuint, quad: &Quad) {
        self.draw(game, last, [0.5; 2], quad);
    }

    fn draw(
        &mut self,
        game: gl::types::GLuint,
        prev: gl::types::GLuint,
        keep: [f32; 2],
        quad: &Quad,
    ) {
        let next = 1 - self.shown;
        // 第一帧无论请求的 keep 是多少都直接显示新帧；否则未初始化的旧纹理
        // 会让画面变成雪花。
        let keep = if self.primed { keep } else { [0.0; 2] };
        unsafe {
            let mut fb = 0;
            let mut view = [0; 4];
            gl::GetIntegerv(gl::FRAMEBUFFER_BINDING, &mut fb);
            gl::GetIntegerv(gl::VIEWPORT, view.as_mut_ptr());
            gl::BindFramebuffer(gl::FRAMEBUFFER, self.fbo[next]);
            gl::Viewport(0, 0, self.w as i32, self.h as i32);
            gl::UseProgram(self.prog);
            gl::Uniform2f(self.u_keep, keep[0], keep[1]);
            gl::ActiveTexture(gl::TEXTURE1);
            gl::BindTexture(gl::TEXTURE_2D, prev);
            gl::ActiveTexture(gl::TEXTURE0);
            gl::BindTexture(gl::TEXTURE_2D, game);
            quad.draw();
            gl::ActiveTexture(gl::TEXTURE0);
            gl::BindFramebuffer(gl::FRAMEBUFFER, fb as gl::types::GLuint);
            gl::Viewport(view[0], view[1], view[2], view[3]);
        }
        self.shown = next;
        self.primed = true;
    }

    pub fn texture(&self) -> Option<gl::types::GLuint> {
        self.primed.then_some(self.tex[self.shown])
    }
}

impl Drop for Ghost {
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
    fn the_lcd_response_matches_slot_lite() {
        for (lcd, want) in [
            (Lcd::Dmg, [61.0, 21.0]),
            (Lcd::Gbc, [16.0, 8.0]),
            (Lcd::Gba, [20.0, 10.0]),
        ] {
            let got = lcd.response();
            assert!((got[0] - keep(want[0])).abs() < 1e-6, "{lcd:?}");
            assert!((got[1] - keep(want[1])).abs() < 1e-6, "{lcd:?}");
            assert!(got[0] > got[1], "{lcd:?} rise should keep more than fall");
        }
    }

    #[test]
    fn the_ghost_shader_keeps_the_slot_lite_math() {
        let src = crate::shaders::GHOST_FRAG;
        assert!(src.contains("step(was, now)"), "per-channel rise/fall test missing");
        assert!(src.contains("1.5 / 255.0"), "static-picture snap missing");
        assert!(src.contains("u_keep.y"), "fall keep missing");
        assert!(src.contains("u_keep.x"), "rise keep missing");
    }
}