use crate::canvas::Canvas;
use crate::draw::{Draw, Sprites, TexId};
use crate::glow::{GlowPass, REFLECT_GAIN, REFLECT_MARGIN};
use crate::grade::blue_light_gain;
use crate::pipeline::GamePass;
use crate::quad::Quad;
use crate::shaders::{BEZEL_FRAG, BLIT_FRAG, BLIT_VERT, TURN_VERT};
use crate::soft::SoftCompositor;
use crate::surface::{blit_rect, fill_rect, GfxError, Surface};

pub const BACKDROP: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

struct Turn {
    panel: (u32, u32),
    prog: gl::types::GLuint,
    fbo: gl::types::GLuint,
    tex: gl::types::GLuint,
    size: (u32, u32),
}

#[derive(Copy, Clone)]
struct FrameState {
    canvas: Canvas,
    split: Option<f32>,
    gain: [f32; 3],
    shake: f32,
    fill_window: bool,
    lift: f32,
    screen: f32,
    /// The overlay texture whose alpha is the glow's hole/wall mask, set every frame.
    glow_mask: Option<TexId>,
    /// Whether the current frame asks for the glow (the Reflective shader or a reflective
    /// overlay). A missing overlay with this set uses the pass's all-transparent mask.
    glow_enabled: bool,
}

impl FrameState {
    fn new(canvas: Canvas) -> Self {
        FrameState {
            canvas,
            split: None,
            gain: blue_light_gain(0),
            shake: 0.0,
            fill_window: false,
            lift: 1.0,
            screen: 0.0,
            glow_mask: None,
            glow_enabled: false,
        }
    }
}

#[derive(Copy, Clone)]
struct BezelProgram {
    prog: gl::types::GLuint,
    u_gain: gl::types::GLint,
    u_alpha: gl::types::GLint,
}

struct GlBackend {
    fbo: gl::types::GLuint,
    tex: gl::types::GLuint,
    size: (u32, u32),
    blit: gl::types::GLuint,
    u_gain: gl::types::GLint,
    u_blit_uv: gl::types::GLint,
    quad: Quad,
    game: GamePass,
    sprites: Sprites,
    /// Optional screen-glow (reflective overlay) pass, compiled lazily on first
    /// reflective frame so startup does not pay for unused blur/reflect shaders.
    glow: Option<GlowPass>,
    glow_tried: bool,
    bezel_prog: Option<BezelProgram>,
    bezel_tried: bool,
    bezel: Option<gl::types::GLuint>,
    turn: Option<Turn>,
}

/// 自定义画面窗口进渲染前的最后一道兜底：非有限值直接丢弃，越界夹进画布。
fn sanitize_window(canvas: Canvas, rect: [f32; 4]) -> Option<[f32; 4]> {
    if !rect.iter().all(|value| value.is_finite()) {
        return None;
    }
    let cw = canvas.w() as f32;
    let ch = canvas.h() as f32;
    let w = rect[2].clamp(1.0, cw);
    let h = rect[3].clamp(1.0, ch);
    let x = rect[0].clamp(0.0, cw - w);
    let y = rect[1].clamp(0.0, ch - h);
    Some([x, y, w, h])
}

impl GlBackend {
    fn new(surface: &dyn Surface, canvas: Canvas) -> Result<Self, GfxError> {
        crate::gl::load(surface);
        let blit = crate::shaders::program(BLIT_VERT, BLIT_FRAG)?;
        crate::boot_mark::mark("compositor shaders");
        let tex = crate::gl::texture(
            canvas.w(),
            canvas.h(),
            gl::NEAREST,
            gl::CLAMP_TO_EDGE,
            gl::RGBA,
            None,
        );
        let mut fbo = 0;
        unsafe {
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
            gl::BindFramebuffer(gl::FRAMEBUFFER, 0);
            if status != gl::FRAMEBUFFER_COMPLETE {
                gl::DeleteFramebuffers(1, &fbo);
                gl::DeleteTextures(1, &tex);
                gl::DeleteProgram(blit);
                return Err(GfxError::Framebuffer(status));
            }
            gl::UseProgram(blit);
            gl::Uniform1i(crate::gl::uniform_location(blit, "u_tex"), 0);
            let u_gain = crate::gl::uniform_location(blit, "u_gain");
            let u_blit_uv = crate::gl::uniform_location(blit, "u_uv");
            gl::Uniform4f(u_blit_uv, 0.0, 0.0, 1.0, 1.0);

            // The passes own GL objects with their own `Drop`; if either
            // fails the already-made fbo/tex/program have no owner yet, so
            // free them by hand before the error leaves this function.
            crate::boot_mark::mark("compositor fbo");
            let game = match GamePass::new(canvas) {
                Ok(g) => g,
                Err(e) => {
                    Self::release(fbo, tex, blit);
                    return Err(e);
                }
            };
            crate::boot_mark::mark("compositor game pass");
            let sprites = match Sprites::new(canvas) {
                Ok(s) => s,
                Err(e) => {
                    drop(game);
                    Self::release(fbo, tex, blit);
                    return Err(e);
                }
            };
            crate::boot_mark::mark("compositor sprites");

            Ok(GlBackend {
                fbo,
                tex,
                size: (canvas.w(), canvas.h()),
                blit,
                u_gain,
                u_blit_uv,
                quad: Quad::new(),
                game,
                sprites,
                glow: None,
                glow_tried: false,
                bezel_prog: None,
                bezel_tried: false,
                bezel: None,
                turn: None,
            })
        }
    }

    unsafe fn release(fbo: gl::types::GLuint, tex: gl::types::GLuint, blit: gl::types::GLuint) {
        gl::DeleteFramebuffers(1, &fbo);
        gl::DeleteTextures(1, &tex);
        gl::DeleteProgram(blit);
    }

    fn ensure_bezel_prog(&mut self) -> Option<BezelProgram> {
        if let Some(p) = self.bezel_prog {
            return Some(p);
        }
        if self.bezel_tried {
            return None;
        }
        self.bezel_tried = true;
        match crate::shaders::program(BLIT_VERT, BEZEL_FRAG) {
            Ok(prog) => {
                let (u_gain, u_alpha);
                unsafe {
                    gl::UseProgram(prog);
                    gl::Uniform1i(crate::gl::uniform_location(prog, "u_tex"), 0);
                    u_gain = crate::gl::uniform_location(prog, "u_gain");
                    u_alpha = crate::gl::uniform_location(prog, "u_alpha");
                    gl::Uniform4f(
                        crate::gl::uniform_location(prog, "u_uv"),
                        0.0,
                        0.0,
                        1.0,
                        1.0,
                    );
                }
                let p = BezelProgram {
                    prog,
                    u_gain,
                    u_alpha,
                };
                self.bezel_prog = Some(p);
                Some(p)
            }
            Err(err) => {
                eprintln!("slot: bezel shader unavailable: {err}");
                None
            }
        }
    }

    fn set_panel_turn(&mut self, panel: (u32, u32), ccw: bool) -> Result<(), GfxError> {
        let prog = crate::shaders::program(TURN_VERT, BLIT_FRAG)?;
        unsafe {
            gl::UseProgram(prog);
            gl::Uniform1i(crate::gl::uniform_location(prog, "u_tex"), 0);
            gl::Uniform3f(crate::gl::uniform_location(prog, "u_gain"), 1.0, 1.0, 1.0);
            gl::Uniform1f(
                crate::gl::uniform_location(prog, "u_ccw"),
                if ccw { 1.0 } else { 0.0 },
            );
        }
        self.turn = Some(Turn {
            panel,
            prog,
            fbo: 0,
            tex: 0,
            size: (0, 0),
        });
        Ok(())
    }

    fn set_bezel(&mut self, w: u32, h: u32, rgba: &[u8]) {
        let stride = w as usize * 4;
        let mut bottom_up = Vec::with_capacity(rgba.len());
        for row in rgba.chunks_exact(stride).rev() {
            bottom_up.extend_from_slice(row);
        }
        let tex = crate::gl::texture(
            w,
            h,
            gl::LINEAR,
            gl::CLAMP_TO_EDGE,
            gl::RGBA,
            Some(&bottom_up),
        );
        if let Some(old) = self.bezel.replace(tex) {
            unsafe { gl::DeleteTextures(1, &old) };
        }
    }

    /// The screen glow ported from LUCKLUCK-SLOT: blur the current frame, extend its nearest
    /// edge outside the game window, fade with squared distance, and show only through the
    /// overlay's transparent holes. It never reads a previous frame.
    fn draw_glow(&mut self, state: &FrameState) {
        if !state.glow_enabled {
            return;
        }
        let Some(gain) = Some(state.screen.clamp(0.0, 1.0) * REFLECT_GAIN).filter(|g| *g > 0.0)
        else {
            return;
        };
        let mask_tex = state
            .glow_mask
            .and_then(|mask_id| self.sprites.source(mask_id))
            .filter(|tex| *tex != 0);
        let Some(present) = self.game.last_present() else {
            return;
        };
        if !self.glow_tried {
            self.glow_tried = true;
            match GlowPass::new() {
                Ok(pass) => self.glow = Some(pass),
                Err(err) => eprintln!("slot: screen glow unavailable: {err}"),
            }
        }
        let Some(glow) = self.glow.as_mut() else {
            return;
        };
        let sx = self.size.0 as f32 / state.canvas.w() as f32;
        let sy = self.size.1 as f32 / state.canvas.h() as f32;
        let win = [
            present.rect[0] * sx,
            present.rect[1] * sy,
            present.rect[2] * sx,
            present.rect[3] * sy,
        ];
        let margin = REFLECT_MARGIN * (sx + sy) * 0.5;
        glow.draw(
            &self.quad,
            self.fbo,
            self.size,
            present.texture,
            present.source,
            win,
            mask_tex,
            gain,
            margin,
        );
    }

    fn blit_part(&self, x: i32, y: i32, w: i32, h: i32, uv: [f32; 4]) {
        unsafe {
            gl::Viewport(x, y, w, h);
            gl::Uniform4f(self.u_blit_uv, uv[0], uv[1], uv[2], uv[3]);
        }
        self.quad.draw();
    }

    fn output(&mut self, state: &FrameState, window: (u32, u32), target: gl::types::GLuint) {
        // 原生画布：1:1 全屏，抬屏/断屏这些"4:3 遮罩"特效一律不参与。
        let native = state.canvas.is_native(window);
        let framed = !native && state.canvas.is_wide() && crate::bezel::framed(window);
        let (x, mut y, w, h) = if state.fill_window {
            fill_rect(state.canvas, window, state.shake)
        } else {
            blit_rect(state.canvas, window, state.shake)
        };
        let drop = if framed {
            crate::bezel::lifted_rect(window, state.lift).1
        } else {
            0
        };
        y -= drop;
        unsafe {
            gl::BindFramebuffer(gl::FRAMEBUFFER, target);
            gl::Viewport(0, 0, window.0 as i32, window.1 as i32);
            gl::ClearColor(0.0, 0.0, 0.0, 1.0);
            gl::Clear(gl::COLOR_BUFFER_BIT);
            gl::UseProgram(self.blit);
            gl::ActiveTexture(gl::TEXTURE0);
            gl::Uniform3f(self.u_gain, state.gain[0], state.gain[1], state.gain[2]);
        }
        unsafe { gl::BindTexture(gl::TEXTURE_2D, self.tex) };
        let cut = state
            .split
            .filter(|_| framed && drop == 0)
            .map(|c| (c * h as f32 / state.canvas.h() as f32).round() as i32)
            .filter(|c| (1..h).contains(c));
        match cut {
            Some(cut) => {
                let ch = h as f32;
                let gap = window.1 as i32 - h;
                let below = h - cut;
                let top = window.1 as i32 - cut;
                self.blit_part(
                    x,
                    top,
                    w,
                    cut,
                    [0.0, below as f32 / ch, 1.0, cut as f32 / ch],
                );
                self.blit_part(x, 0, w, below, [0.0, 0.0, 1.0, below as f32 / ch]);
                let row = (below as f32 + 0.5) / ch;
                self.blit_part(x, below, w, gap, [0.0, row, 1.0, 0.0]);
                unsafe { gl::Uniform4f(self.u_blit_uv, 0.0, 0.0, 1.0, 1.0) };
            }
            None => self.blit_part(x, y, w, h, [0.0, 0.0, 1.0, 1.0]),
        }
        // 旧遮罩只服务"非原生 + 4:3"那条兼容路径：它按 640×427 的旧取景开的
        // 透明窗口，叠到原生 640×480 上会盖掉底部 53px（SP 的旧壳就是这样）。
        let Some(bezel) = self.bezel.filter(|_| framed && state.screen > 0.0) else {
            return;
        };
        let Some(bezel_prog) = self.ensure_bezel_prog() else {
            return;
        };
        let alpha = state.screen.clamp(0.0, 1.0);
        unsafe {
            gl::Viewport(0, -drop, window.0 as i32, window.1 as i32);
            gl::UseProgram(bezel_prog.prog);
            gl::Uniform3f(
                bezel_prog.u_gain,
                state.gain[0],
                state.gain[1],
                state.gain[2],
            );
            gl::Uniform1f(bezel_prog.u_alpha, alpha);
            gl::BindTexture(gl::TEXTURE_2D, bezel);
            gl::Enable(gl::BLEND);
            gl::BlendFunc(gl::SRC_ALPHA, gl::ONE_MINUS_SRC_ALPHA);
        }
        self.quad.draw();
        unsafe { gl::Disable(gl::BLEND) };
    }
}

impl Drop for GlBackend {
    fn drop(&mut self) {
        unsafe {
            gl::DeleteFramebuffers(1, &self.fbo);
            gl::DeleteTextures(1, &self.tex);
            gl::DeleteProgram(self.blit);
            if let Some(p) = self.bezel_prog {
                gl::DeleteProgram(p.prog);
            }
            if let Some(tex) = self.bezel {
                gl::DeleteTextures(1, &tex);
            }
            if let Some(turn) = &self.turn {
                gl::DeleteProgram(turn.prog);
                if turn.fbo != 0 {
                    gl::DeleteFramebuffers(1, &turn.fbo);
                    gl::DeleteTextures(1, &turn.tex);
                }
            }
        }
    }
}

enum Backend {
    Gl(Box<GlBackend>),
    Software(SoftCompositor),
}

pub struct Compositor {
    state: FrameState,
    backend: Backend,
}

impl Compositor {
    pub fn new(surface: &dyn Surface, canvas: Canvas) -> Result<Self, GfxError> {
        let gl = GlBackend::new(surface, canvas)?;
        Ok(Compositor {
            state: FrameState::new(canvas),
            backend: Backend::Gl(Box::new(gl)),
        })
    }

    /// Create a zero-OpenGL CPU compositor for rendering the real shelf UI
    /// onto a DRM dumb buffer while Mesa/EGL initializes in the background.
    pub fn new_software(canvas: Canvas) -> Self {
        Compositor {
            state: FrameState::new(canvas),
            backend: Backend::Software(SoftCompositor::new(canvas)),
        }
    }

    /// Wide 基线的合成器：测试与"720×480 语义"用。
    pub fn wide(surface: &dyn Surface) -> Result<Self, GfxError> {
        Self::new(surface, Canvas::WIDE)
    }

    pub fn is_software(&self) -> bool {
        matches!(self.backend, Backend::Software(_))
    }

    pub fn software_frame(&self) -> Option<(u32, u32, &[u8])> {
        match &self.backend {
            Backend::Software(soft) => Some(soft.frame()),
            Backend::Gl(_) => None,
        }
    }

    pub fn take_software_dirty(&mut self) -> bool {
        match &mut self.backend {
            Backend::Software(soft) => soft.take_dirty(),
            Backend::Gl(_) => false,
        }
    }

    /// Upgrade a software compositor in-place to OpenGL, uploading every live
    /// texture in exact [`TexId`] index order so callers keep all handles valid.
    pub fn promote_to_gl(&mut self, surface: &dyn Surface) -> Result<(), GfxError> {
        if matches!(self.backend, Backend::Gl(_)) {
            return Ok(());
        }
        let gl = GlBackend::new(surface, self.state.canvas)?;
        let prev = std::mem::replace(&mut self.backend, Backend::Gl(Box::new(gl)));
        let Backend::Software(mut soft) = prev else {
            return Ok(());
        };
        let game = soft.take_game();
        let (textures, pending_paper, pending_bezel, pending_turn) = soft.into_parts();
        let Backend::Gl(gl) = &mut self.backend else {
            unreachable!();
        };
        for slot in textures {
            match slot {
                Some(tex) => {
                    if tex.nearest {
                        gl.sprites.create_texture_nearest(tex.w, tex.h, &tex.rgba);
                    } else {
                        gl.sprites.create_texture(tex.w, tex.h, &tex.rgba);
                    }
                }
                None => {
                    gl.sprites.push_deleted();
                }
            }
        }
        if let Some((size, gray)) = pending_paper {
            gl.game.set_paper(size, &gray);
        }
        if let Some((w, h, rgba)) = pending_bezel {
            gl.set_bezel(w, h, &rgba);
        }
        if let Some((panel, ccw)) = pending_turn {
            gl.set_panel_turn(panel, ccw)?;
        }
        gl.game.set_system(game.src_w, game.src_h);
        gl.game.set_effect(game.effect);
        gl.game.set_blend(game.blend);
        gl.game.set_lcd(game.lcd);
        gl.game.set_picture(game.pic);
        gl.game.set_source_rect(game.src);
        gl.game.set_fit(game.fit);
        gl.game.set_fit_from_picture(game.fit_from_picture);
        gl.game.set_fit_aspect(game.fit_aspect);
        gl.game.set_target_rect(game.target);
        gl.game.set_window(game.window);
        gl.game.set_power(self.state.screen);
        if game.has_frame && !game.xrgb8888.is_empty() {
            gl.game.upload(&game.xrgb8888, game.src_w, game.src_h);
        }
        Ok(())
    }

    pub fn set_panel_turn(&mut self, panel: (u32, u32), ccw: bool) -> Result<(), GfxError> {
        match &mut self.backend {
            Backend::Gl(gl) => gl.set_panel_turn(panel, ccw),
            Backend::Software(soft) => {
                soft.pending_turn = Some((panel, ccw));
                Ok(())
            }
        }
    }

    pub fn set_frame_size(&mut self, w: u32, h: u32) {
        match &mut self.backend {
            Backend::Gl(gl) => gl.game.set_system(w, h),
            Backend::Software(soft) => {
                if w > 0 && h > 0 {
                    soft.game.src_w = w;
                    soft.game.src_h = h;
                    soft.mark_dirty();
                }
            }
        }
    }

    pub fn upload_game(&mut self, xrgb8888: &[u8], w: u32, h: u32) {
        match &mut self.backend {
            Backend::Gl(gl) => gl.game.upload(xrgb8888, w, h),
            Backend::Software(soft) => soft.upload_game(xrgb8888, w, h),
        }
    }

    pub fn draw_game(&mut self) {
        if let Backend::Gl(gl) = &mut self.backend {
            gl.game.draw(&gl.quad);
        }
    }

    pub fn draw_list(&mut self, items: &[Draw]) {
        match &mut self.backend {
            Backend::Gl(gl) => {
                let mut from = 0;
                for (i, item) in items.iter().enumerate() {
                    match *item {
                        Draw::Game => {
                            gl.sprites.draw(&items[from..i], &gl.quad);
                            gl.game.draw(&gl.quad);
                        }
                        Draw::Glow => {
                            gl.sprites.draw(&items[from..i], &gl.quad);
                            gl.draw_glow(&self.state);
                        }
                        Draw::Shot { tex } => {
                            gl.sprites.draw(&items[from..i], &gl.quad);
                            if let Some(tex) = gl.sprites.source(tex) {
                                gl.game.draw_still(tex, &gl.quad);
                            }
                        }
                        _ => continue,
                    }
                    from = i + 1;
                }
                gl.sprites.draw(&items[from..], &gl.quad);
            }
            Backend::Software(soft) => {
                soft.draw_list(items, self.state.gain);
            }
        }
    }

    /// Select (or clear) the reflective overlay whose alpha marks where the screen glow shows.
    /// `None` disables the glow for this frame; a non-reflective overlay always passes `None`.
    pub fn set_glow_mask(&mut self, mask: Option<TexId>) {
        self.state.glow_mask = mask;
    }

    /// Enable the screen glow for this frame even without a reflective overlay (selecting the
    /// Reflective shader). With no overlay mask the glow radiates around the whole window.
    pub fn set_glow_enabled(&mut self, enabled: bool) {
        self.state.glow_enabled = enabled;
    }

    pub fn create_texture(&mut self, w: u32, h: u32, rgba: &[u8]) -> TexId {
        match &mut self.backend {
            Backend::Gl(gl) => gl.sprites.create_texture(w, h, rgba),
            Backend::Software(soft) => soft.create_texture(w, h, rgba, false),
        }
    }

    pub fn create_texture_nearest(&mut self, w: u32, h: u32, rgba: &[u8]) -> TexId {
        match &mut self.backend {
            Backend::Gl(gl) => gl.sprites.create_texture_nearest(w, h, rgba),
            Backend::Software(soft) => soft.create_texture(w, h, rgba, true),
        }
    }

    pub fn update_texture(&mut self, id: TexId, w: u32, h: u32, rgba: &[u8]) {
        match &mut self.backend {
            Backend::Gl(gl) => gl.sprites.update_texture(id, w, h, rgba),
            Backend::Software(soft) => soft.update_texture(id, w, h, rgba),
        }
    }

    /// The actual GL texture name behind a compositor handle. `Some(0)` means
    /// the handle exists but its GL storage was deleted; `None` is an invalid
    /// handle. Used by device diagnostics to verify an upload is drawable.
    pub fn texture_name(&self, id: TexId) -> Option<u32> {
        match &self.backend {
            Backend::Gl(gl) => gl.sprites.source(id).map(|name| name as u32),
            // The CPU early-boot compositor has no GL texture names.
            Backend::Software(_) => None,
        }
    }

    /// Drain pending GL errors (up to a bounded count) so a caller can bracket
    /// one upload and then report precisely what that operation produced.
    pub fn take_gl_errors(&mut self) -> Vec<u32> {
        if !matches!(self.backend, Backend::Gl(_)) {
            return Vec::new();
        }
        let mut errors = Vec::new();
        for _ in 0..16 {
            let error = unsafe { gl::GetError() };
            if error == gl::NO_ERROR {
                break;
            }
            errors.push(error);
        }
        errors
    }

    pub fn delete_texture(&mut self, id: TexId) {
        match &mut self.backend {
            Backend::Gl(gl) => gl.sprites.delete_texture(id),
            Backend::Software(soft) => soft.delete_texture(id),
        }
    }

    pub fn set_blue_light(&mut self, step: u8) {
        self.state.gain = blue_light_gain(step);
    }

    pub fn set_screen_effect(&mut self, effect: crate::ScreenEffect) {
        match &mut self.backend {
            Backend::Gl(gl) => gl.game.set_effect(effect),
            Backend::Software(soft) => soft.game.effect = effect,
        }
    }

    /// 帧混合档位：关闭 / 混合 / 液晶拖影。
    pub fn set_frame_blend(&mut self, blend: crate::FrameBlend) {
        match &mut self.backend {
            Backend::Gl(gl) => gl.game.set_blend(blend),
            Backend::Software(soft) => soft.game.blend = blend,
        }
    }

    /// 帧混合使用的液晶响应曲线。
    pub fn set_frame_lcd(&mut self, lcd: crate::Lcd) {
        match &mut self.backend {
            Backend::Gl(gl) => gl.game.set_lcd(lcd),
            Backend::Software(soft) => soft.game.lcd = lcd,
        }
    }

    pub fn set_picture(&mut self, rect: [f32; 4]) {
        match &mut self.backend {
            Backend::Gl(gl) => gl.game.set_picture(rect),
            Backend::Software(soft) => soft.game.pic = rect,
        }
    }

    /// Keep the source aspect while filling the screen height (SFC/FC L1).
    pub fn set_screen_fit(&mut self, fit: bool) {
        match &mut self.backend {
            Backend::Gl(gl) => gl.game.set_fit(fit),
            Backend::Software(soft) => {
                if soft.game.fit != fit {
                    soft.game.fit = fit;
                    soft.mark_dirty();
                }
            }
        }
    }

    /// 目标矩形按裁剪后的画面算（GB/GBC 在非 Wide 画幅上保比铺满）。
    pub fn set_fit_from_picture(&mut self, on: bool) {
        match &mut self.backend {
            Backend::Gl(gl) => gl.game.set_fit_from_picture(on),
            Backend::Software(soft) => {
                if soft.game.fit_from_picture != on {
                    soft.game.fit_from_picture = on;
                    soft.mark_dirty();
                }
            }
        }
    }

    /// 按固定显示宽高比铺满（FC/SFC/MD 在非 Wide 画幅上的 4:3）。
    pub fn set_fit_aspect(&mut self, aspect: Option<f32>) {
        match &mut self.backend {
            Backend::Gl(gl) => gl.game.set_fit_aspect(aspect),
            Backend::Software(soft) => {
                if soft.game.fit_aspect != aspect {
                    soft.game.fit_aspect = aspect;
                    soft.mark_dirty();
                }
            }
        }
    }

    /// 遮罩的自定义画面窗口（画布像素、左上原点）；`None` 恢复自动居中/铺满。
    /// 只在没有街机大屏目标矩形（`set_game_target_rect`）时生效。
    pub fn set_picture_window(&mut self, rect: Option<[f32; 4]>) {
        let rect = rect.and_then(|rect| sanitize_window(self.state.canvas, rect));
        match &mut self.backend {
            Backend::Gl(gl) => gl.game.set_window(rect),
            Backend::Software(soft) => {
                if soft.game.window != rect {
                    soft.game.window = rect;
                    soft.mark_dirty();
                }
            }
        }
    }

    pub fn set_paper(&mut self, size: u32, gray: &[u8]) {
        match &mut self.backend {
            Backend::Gl(gl) => gl.game.set_paper(size, gray),
            Backend::Software(soft) => {
                soft.pending_paper = Some((size, gray.to_vec()));
            }
        }
    }

    pub fn fit(&mut self, window: (u32, u32)) {
        let Backend::Gl(gl) = &mut self.backend else {
            return;
        };
        let size = canvas_size(self.state.canvas, window);
        if size == gl.size {
            return;
        }
        let tex = crate::gl::texture(
            size.0,
            size.1,
            gl::NEAREST,
            gl::CLAMP_TO_EDGE,
            gl::RGBA,
            None,
        );
        unsafe {
            gl::BindFramebuffer(gl::FRAMEBUFFER, gl.fbo);
            gl::FramebufferTexture2D(
                gl::FRAMEBUFFER,
                gl::COLOR_ATTACHMENT0,
                gl::TEXTURE_2D,
                tex,
                0,
            );
            gl::BindFramebuffer(gl::FRAMEBUFFER, 0);
            gl::DeleteTextures(1, &gl.tex);
        }
        gl.tex = tex;
        gl.size = size;
    }

    pub fn set_frame_split(&mut self, canvas_y: Option<f32>) {
        self.state.split = canvas_y;
    }

    pub fn set_frame_lift(&mut self, t: f32) {
        self.state.lift = t;
    }

    pub fn set_screen_power(&mut self, t: f32) {
        self.state.screen = t;
        match &mut self.backend {
            Backend::Gl(gl) => gl.game.set_power(t),
            Backend::Software(soft) => {
                let p = t.clamp(0.0, 1.0);
                if (soft.game.power - p).abs() > 1e-4 {
                    soft.game.power = p;
                    soft.mark_dirty();
                }
            }
        }
    }

    /// Host-game/TV output: allow fractional aspect-preserving scaling to the
    /// HDMI framebuffer window (1280x720 window renders the 720x480 canvas as
    /// 1080x720, filling TV height instead of a small centered 1x picture).
    pub fn set_fill_window(&mut self, on: bool) {
        self.state.fill_window = on;
    }

    pub fn set_game_source_rect(&mut self, rect: [f32; 4]) {
        match &mut self.backend {
            Backend::Gl(gl) => gl.game.set_source_rect(rect),
            Backend::Software(soft) => {
                if soft.game.src != rect {
                    soft.game.src = rect;
                    soft.mark_dirty();
                }
            }
        }
    }

    /// Optional output rectangle for the game picture (arcade launch zoom).
    pub fn set_game_target_rect(&mut self, rect: Option<[f32; 4]>) {
        match &mut self.backend {
            Backend::Gl(gl) => gl.game.set_target_rect(rect),
            Backend::Software(soft) => {
                if soft.game.target != rect {
                    soft.game.target = rect;
                    soft.mark_dirty();
                }
            }
        }
    }

    pub fn set_shake(&mut self, dx: f32) {
        self.state.shake = dx;
    }

    pub fn read_default_frame(&self, window: (u32, u32)) -> Vec<u8> {
        let (w, h) = window;
        // A minimised (or just-resized-to-zero) Windows surface reports 0×0;
        // `chunks_exact(0)` would panic in the middle of a screenshot.
        if w == 0 || h == 0 {
            return Vec::new();
        }
        match &self.backend {
            Backend::Gl(_) => {
                let stride = w as usize * 4;
                let mut buf = vec![0u8; stride * h as usize];
                unsafe {
                    gl::BindFramebuffer(gl::FRAMEBUFFER, 0);
                    gl::PixelStorei(gl::PACK_ALIGNMENT, 1);
                    gl::ReadPixels(
                        0,
                        0,
                        w as i32,
                        h as i32,
                        gl::RGBA,
                        gl::UNSIGNED_BYTE,
                        buf.as_mut_ptr() as *mut std::ffi::c_void,
                    );
                }
                let mut top_down = Vec::with_capacity(buf.len());
                for row in buf.chunks_exact(stride).rev() {
                    top_down.extend_from_slice(row);
                }
                top_down
            }
            Backend::Software(soft) => soft.frame().2.to_vec(),
        }
    }

    pub fn read_frame(&self) -> Vec<u8> {
        match &self.backend {
            Backend::Gl(gl) => {
                let (w, h) = gl.size;
                let stride = w as usize * 4;
                let mut buf = vec![0u8; stride * h as usize];
                unsafe {
                    gl::BindFramebuffer(gl::FRAMEBUFFER, gl.fbo);
                    gl::PixelStorei(gl::PACK_ALIGNMENT, 1);
                    gl::ReadPixels(
                        0,
                        0,
                        w as i32,
                        h as i32,
                        gl::RGBA,
                        gl::UNSIGNED_BYTE,
                        buf.as_mut_ptr() as *mut std::ffi::c_void,
                    );
                }
                let mut top_down = Vec::with_capacity(buf.len());
                for row in buf.chunks_exact(stride).rev() {
                    top_down.extend_from_slice(row);
                }
                top_down
            }
            Backend::Software(soft) => soft.frame().2.to_vec(),
        }
    }

    pub fn begin_frame(&mut self) {
        let Backend::Gl(gl) = &mut self.backend else {
            return;
        };
        gl.game.set_fbo_scale(
            gl.size.0 as f32 / self.state.canvas.w() as f32,
            gl.size.1 as f32 / self.state.canvas.h() as f32,
        );
        unsafe {
            gl::BindFramebuffer(gl::FRAMEBUFFER, gl.fbo);
            gl::Viewport(0, 0, gl.size.0 as i32, gl.size.1 as i32);
            gl::ClearColor(BACKDROP[0], BACKDROP[1], BACKDROP[2], BACKDROP[3]);
            gl::Clear(gl::COLOR_BUFFER_BIT);
        }
    }

    pub fn set_bezel(&mut self, w: u32, h: u32, rgba: &[u8]) {
        match &mut self.backend {
            Backend::Gl(gl) => gl.set_bezel(w, h, rgba),
            Backend::Software(soft) => {
                soft.pending_bezel = Some((w, h, rgba.to_vec()));
            }
        }
    }

    pub fn end_frame(&mut self, window: (u32, u32)) {
        let Backend::Gl(gl) = &mut self.backend else {
            return;
        };
        let Some(mut turn) = gl.turn.take() else {
            gl.output(&self.state, window, 0);
            return;
        };
        if turn.size != window {
            unsafe {
                if turn.fbo != 0 {
                    gl::DeleteFramebuffers(1, &turn.fbo);
                    gl::DeleteTextures(1, &turn.tex);
                }
                turn.tex = crate::gl::texture(
                    window.0,
                    window.1,
                    gl::NEAREST,
                    gl::CLAMP_TO_EDGE,
                    gl::RGBA,
                    None,
                );
                gl::GenFramebuffers(1, &mut turn.fbo);
                gl::BindFramebuffer(gl::FRAMEBUFFER, turn.fbo);
                gl::FramebufferTexture2D(
                    gl::FRAMEBUFFER,
                    gl::COLOR_ATTACHMENT0,
                    gl::TEXTURE_2D,
                    turn.tex,
                    0,
                );
            }
            turn.size = window;
        }
        gl.output(&self.state, window, turn.fbo);
        unsafe {
            gl::BindFramebuffer(gl::FRAMEBUFFER, 0);
            gl::Viewport(0, 0, turn.panel.0 as i32, turn.panel.1 as i32);
            gl::ClearColor(0.0, 0.0, 0.0, 1.0);
            gl::Clear(gl::COLOR_BUFFER_BIT);
            gl::UseProgram(turn.prog);
            gl::ActiveTexture(gl::TEXTURE0);
            gl::BindTexture(gl::TEXTURE_2D, turn.tex);
        }
        gl.quad.draw();
        gl.turn = Some(turn);
    }

    /// Draw translucent layers onto the default framebuffer on top of the
    /// frame just presented by [`end_frame`], in the same logical canvas
    /// coordinates as [`draw_list`].  Host TV mode uses this for the optional
    /// FPS badge so it never enters the compositor FBO (and therefore never
    /// contaminates screenshots or the exit-transition snapshot).
    pub fn draw_overlay(&mut self, window: (u32, u32), items: &[Draw]) {
        if items.is_empty() {
            return;
        }
        let Backend::Gl(gl) = &mut self.backend else {
            return;
        };
        let (x, y, w, h) = if self.state.fill_window {
            fill_rect(self.state.canvas, window, self.state.shake)
        } else {
            blit_rect(self.state.canvas, window, self.state.shake)
        };
        if w <= 0 || h <= 0 {
            return;
        }
        unsafe {
            gl::BindFramebuffer(gl::FRAMEBUFFER, 0);
            gl::Viewport(x, y, w, h);
        }
        gl.sprites.draw(items, &gl.quad);
    }
}

pub fn canvas_size(canvas: Canvas, window: (u32, u32)) -> (u32, u32) {
    if canvas.is_native(window) {
        return (canvas.w(), canvas.h());
    }
    let (_, _, w, h) = blit_rect(canvas, window, 0.0);
    let (w, h) = (w.max(1) as u32, h.max(1) as u32);
    if w % canvas.w() == 0 && h % canvas.h() == 0 && w / canvas.w() == h / canvas.h() {
        (canvas.w(), canvas.h())
    } else {
        (w, h)
    }
}

pub fn canvas_size_wide(window: (u32, u32)) -> (u32, u32) {
    canvas_size(Canvas::WIDE, window)
}
