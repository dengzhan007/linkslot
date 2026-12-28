use crate::canvas::Canvas;
use crate::ghost::{FrameBlend, Ghost, Lcd};
use crate::lcd3x::ScreenEffect;
use crate::power::screen_brightness;
use crate::quad::Quad;
use crate::shaders::{GAME_FRAG, RECT_VERT};
use crate::surface::GfxError;

pub const WHOLE_TEXTURE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// set_system 之前的默认画布：GBA 的 240x160，让还没接线的前端保持原样。
const DEFAULT_SRC_W: u32 = 240;
const DEFAULT_SRC_H: u32 = 160;

/// 最近一次真正绘制到主 FBO 的帧：屏幕漏光 pass 取它的源纹理、源尺寸和窗口矩形。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Present {
    pub texture: gl::types::GLuint,
    pub rect: [f32; 4],
    pub source: (u32, u32),
}

pub struct GamePass {
    four_pass: std::cell::OnceCell<Result<crate::four_pass::FourPass, String>>,
    last_present: Option<Present>,
    /// Compiled on the first frame that actually draws a game; the boot
    /// compositor only shows the shelf, so this (large) shader has no business
    /// being compiled there.
    prog: Option<gl::types::GLuint>,
    /// 双缓冲游戏帧：`upload` 交替写入，上一帧留在另一张纹理里给帧混合用。
    game: [gl::types::GLuint; 2],
    at: usize,
    /// 当前系统已经收到的帧数，封顶为 2（0 = 没有，1 = 只有当前帧，2 = 有上一帧）。
    held: u8,
    blend: FrameBlend,
    lcd: Lcd,
    /// 懒创建：开机书架页不编译帧混合着色器，也不分配两张源尺寸纹理。
    ghost: Option<Ghost>,
    ghost_failed: bool,
    frame_pending: bool,
    reblend_pending: bool,
    src_w: u32,
    src_h: u32,
    scale: u32,
    canvas: Canvas,
    u_rect: gl::types::GLint,
    u_bright: gl::types::GLint,
    u_uv: gl::types::GLint,
    u_mode: gl::types::GLint,
    u_paper_size: gl::types::GLint,
    u_fbo: gl::types::GLint,
    fbo_scale: [f32; 2],
    u_pic: gl::types::GLint,
    pic: [f32; 4],
    paper: gl::types::GLuint,
    paper_size: f32,
    effect: ScreenEffect,
    power: f32,
    src: [f32; 4],
    fit: bool,
    /// 目标矩形按裁剪后的画面算（GB/GBC 在非 Wide 画幅上要这个）。
    fit_from_picture: bool,
    /// Fit to a display aspect (4:3 for FC/SFC/MD) instead of the source pixel
    /// aspect.  `None` keeps the historical source-aspect fit.
    fit_aspect: Option<f32>,
    /// 街机开局/大屏模式：把整幅游戏画到指定输出矩形（x,y,w,h）。
    target: Option<[f32; 4]>,
    /// 遮罩的自定义画面窗口（画布像素、左上原点）。`None` = 自动居中/铺满。
    /// 优先级在 `target` 之后、`fit`/整数倍之前。
    window: Option<[f32; 4]>,
}

impl GamePass {
    pub fn new(canvas: Canvas) -> Result<Self, GfxError> {
        let (src_w, src_h) = (DEFAULT_SRC_W, DEFAULT_SRC_H);
        let game = [0, 1].map(|_| {
            crate::gl::texture(src_w, src_h, gl::NEAREST, gl::CLAMP_TO_EDGE, gl::BGRA, None)
        });
        let paper = crate::gl::texture(
            1,
            1,
            gl::NEAREST,
            gl::REPEAT,
            crate::gl::gray_format(),
            Some(&[255]),
        );
        Ok(GamePass {
            four_pass: std::cell::OnceCell::new(),
            last_present: None,
            prog: None,
            game,
            at: 0,
            held: 0,
            blend: FrameBlend::Off,
            lcd: Lcd::default(),
            ghost: None,
            ghost_failed: false,
            frame_pending: false,
            reblend_pending: false,
            src_w,
            src_h,
            scale: crate::system::scale_for(canvas, src_w, src_h),
            u_rect: 0,
            u_bright: 0,
            u_uv: 0,
            u_mode: 0,
            u_paper_size: 0,
            u_fbo: 0,
            fbo_scale: [1.0, 1.0],
            canvas,
            u_pic: 0,
            pic: WHOLE_TEXTURE,
            paper,
            paper_size: 1.0,
            effect: ScreenEffect::Lcd3x,
            power: 1.0,
            src: WHOLE_TEXTURE,
            fit: false,
            fit_aspect: None,
            fit_from_picture: false,
            target: None,
            window: None,
        })
    }

    /// Compile the game program the first time a frame is drawn.  Failing is
    /// not fatal: the frame is skipped and the rest of the UI keeps running.
    fn ensure_program(&mut self) -> Option<gl::types::GLuint> {
        if let Some(prog) = self.prog {
            return Some(prog);
        }
        let prog = match crate::shaders::program(RECT_VERT, GAME_FRAG) {
            Ok(prog) => prog,
            Err(err) => {
                eprintln!("slot: game pass: {err}");
                return None;
            }
        };
        unsafe {
            gl::UseProgram(prog);
            gl::Uniform1i(crate::gl::uniform_location(prog, "u_game"), 0);
            gl::Uniform2f(
                crate::gl::uniform_location(prog, "u_src"),
                self.src_w as f32,
                self.src_h as f32,
            );
            gl::Uniform2f(
                crate::gl::uniform_location(prog, "u_target"),
                self.canvas.w() as f32,
                self.canvas.h() as f32,
            );
            self.u_rect = crate::gl::uniform_location(prog, "u_rect");
            self.u_bright = crate::gl::uniform_location(prog, "u_bright");
            self.u_uv = crate::gl::uniform_location(prog, "u_uv");
            gl::Uniform1i(crate::gl::uniform_location(prog, "u_paper"), 1);
            self.u_mode = crate::gl::uniform_location(prog, "u_mode");
            self.u_paper_size = crate::gl::uniform_location(prog, "u_paper_size");
            self.u_fbo = crate::gl::uniform_location(prog, "u_fbo");
            self.u_pic = crate::gl::uniform_location(prog, "u_pic");
        }
        self.prog = Some(prog);
        Some(prog)
    }

    /// 换机种：按新画布重建游戏纹理。重复传同一尺寸是空操作，
    /// 免得每帧调用都重分配纹理。
    pub fn set_system(&mut self, w: u32, h: u32) {
        // 画布还没定下来（比如刚进前端）时保持现状，别建 0 尺寸纹理。
        if w == 0 || h == 0 || (w == self.src_w && h == self.src_h) {
            return;
        }
        let game = [0, 1].map(|_| {
            crate::gl::texture(w, h, gl::NEAREST, gl::CLAMP_TO_EDGE, gl::BGRA, None)
        });
        unsafe { gl::DeleteTextures(2, self.game.as_ptr()) };
        self.game = game;
        self.at = 0;
        self.held = 0;
        self.frame_pending = false;
        self.reblend_pending = false;
        // Ghost 的 FBO 绑定的是旧尺寸纹理；换分辨率后按新尺寸懒重建。
        self.ghost = None;
        self.ghost_failed = false;
        self.src_w = w;
        self.src_h = h;
        self.scale = crate::system::scale_for(self.canvas, w, h);
        // four-pass 的中间帧缓冲也是按旧画布建的，必须让它下次按新尺寸重建，
        // 否则新机种会被裁进旧 FBO。
        self.four_pass = std::cell::OnceCell::new();
        self.last_present = None;
        if let Some(prog) = self.prog {
            unsafe {
                gl::UseProgram(prog);
                gl::Uniform2f(
                    crate::gl::uniform_location(prog, "u_src"),
                    w as f32,
                    h as f32,
                );
            }
        }
    }

    pub fn set_power(&mut self, t: f32) {
        self.power = t.clamp(0.0, 1.0);
        // 熄屏/切卡时丢掉历史帧：重新亮屏或换一张卡后，残影不该跨局串台。
        if self.power <= 0.0 {
            self.cut();
        }
    }

    fn cut(&mut self) {
        self.held = 0;
        self.frame_pending = false;
        self.reblend_pending = false;
        if let Some(ghost) = self.ghost.as_mut() {
            ghost.reset();
        }
    }

    pub fn set_blend(&mut self, blend: FrameBlend) {
        if blend == self.blend {
            return;
        }
        self.blend = blend;
        if let Some(ghost) = self.ghost.as_mut() {
            ghost.reset();
        }
        self.reblend_pending = true;
    }

    pub fn set_lcd(&mut self, lcd: Lcd) {
        if lcd == self.lcd {
            return;
        }
        self.lcd = lcd;
        self.reblend_pending = true;
    }

    /// 懒创建 Ghost；编译失败后不再每帧重试，直接退回未混合画面。
    fn ensure_ghost(&mut self) -> bool {
        if self.ghost.is_some() {
            return true;
        }
        if self.ghost_failed {
            return false;
        }
        match Ghost::new(self.src_w, self.src_h) {
            Ok(ghost) => {
                self.ghost = Some(ghost);
                true
            }
            Err(err) => {
                eprintln!("slot: frame blend: {err}");
                self.ghost_failed = true;
                false
            }
        }
    }

    /// 把刚上传的新帧（或刚切换的混合档位）与上一帧合成。
    fn apply_blend(&mut self, quad: &Quad) {
        let frame_pending = self.frame_pending;
        let reblend = self.reblend_pending;
        self.frame_pending = false;
        self.reblend_pending = false;
        if self.blend == FrameBlend::Off || self.held == 0 {
            return;
        }
        if !self.ensure_ghost() {
            return;
        }
        let game = self.game[self.at];
        let last = self.game[1 - self.at];
        let held = self.held;
        let blend = self.blend;
        let response = self.lcd.response();
        let Some(ghost) = self.ghost.as_mut() else {
            return;
        };
        if reblend {
            // 切换档位/面板响应时立即用「当前帧 + 上一帧」重建输出，不等下一帧。
            ghost.reset();
            if held == 1 {
                ghost.respond(game, [0.0; 2], quad);
            } else {
                match blend {
                    FrameBlend::Off => {}
                    FrameBlend::Mix => {
                        ghost.respond(last, [0.0; 2], quad);
                        ghost.mix(game, last, quad);
                    }
                    FrameBlend::Ghosting => {
                        ghost.respond(last, [0.0; 2], quad);
                        ghost.respond(game, response, quad);
                    }
                }
            }
        } else if frame_pending {
            match blend {
                FrameBlend::Off => {}
                FrameBlend::Mix => ghost.mix(game, last, quad),
                FrameBlend::Ghosting => ghost.respond(game, response, quad),
            }
        }
    }

    pub(crate) fn last_present(&self) -> Option<Present> {
        self.last_present
    }

    pub fn set_picture(&mut self, rect: [f32; 4]) {
        self.pic = rect;
    }

    pub fn set_fbo_scale(&mut self, x: f32, y: f32) {
        self.fbo_scale = [x, y];
    }

    pub fn set_effect(&mut self, effect: ScreenEffect) {
        self.effect = effect;
    }

    pub fn set_paper(&mut self, size: u32, gray: &[u8]) {
        let tex = crate::gl::texture(
            size,
            size,
            gl::NEAREST,
            gl::REPEAT,
            crate::gl::gray_format(),
            Some(gray),
        );
        unsafe { gl::DeleteTextures(1, &self.paper) };
        self.paper = tex;
        self.paper_size = size as f32;
    }

    pub fn set_source_rect(&mut self, rect: [f32; 4]) {
        self.src = rect;
    }

    /// Draw the whole game into this output rectangle. `None` restores the
    /// normal full-screen layout. The arcade launch uses this to grow the CRT
    /// into the arcade game frame without re-uploading frames.
    pub fn set_target_rect(&mut self, rect: Option<[f32; 4]>) {
        self.target = rect;
    }

    /// 遮罩的自定义画面窗口（画布像素、左上原点）。`None` 恢复自动居中；
    /// 只在没有 `target` 时生效，开关机动画收向窗口中心。
    pub fn set_window(&mut self, rect: Option<[f32; 4]>) {
        self.window = rect;
    }

    /// Keep the source aspect while filling the screen height (SFC/FC L1).
    pub fn set_fit(&mut self, fit: bool) {
        self.fit = fit;
    }

    /// Fit to a fixed display aspect (e.g. 4:3) instead of the source aspect.
    pub fn set_fit_aspect(&mut self, aspect: Option<f32>) {
        self.fit_aspect = aspect;
    }

    /// 目标矩形按裁剪后的画面算，而不是按核心帧算。
    ///
    /// GB/GBC 的核心帧是 240×160，画面只有中间的 160×144。Wide 画幅上
    /// "裁掉补边再拉伸"是既定行为（不能动）；新画幅要保比铺满，就必须让
    /// 目标矩形跟着画面尺寸走。
    pub fn set_fit_from_picture(&mut self, on: bool) {
        self.fit_from_picture = on;
    }

    /// 上载一帧 xrgb8888：h 行、每行 w 个像素、行内紧排（stride = w * 4）。
    pub fn upload(&mut self, xrgb8888: &[u8], w: u32, h: u32) {
        if w == 0 || h == 0 || xrgb8888.len() < w as usize * h as usize * 4 {
            return;
        }
        // 这一帧的尺寸和纹理对不上，说明换机种的 set_system 还没走到；
        // 先按这一帧重建，否则 TexSubImage2D 会越界而整帧丢掉。
        if w != self.src_w || h != self.src_h {
            self.set_system(w, h);
        }
        self.at = 1 - self.at;
        self.held = (self.held + 1).min(2);
        self.frame_pending = true;
        unsafe {
            gl::ActiveTexture(gl::TEXTURE0);
            gl::BindTexture(gl::TEXTURE_2D, self.game[self.at]);
            gl::PixelStorei(gl::UNPACK_ALIGNMENT, 1);
            gl::TexSubImage2D(
                gl::TEXTURE_2D,
                0,
                0,
                0,
                w as i32,
                h as i32,
                gl::BGRA,
                gl::UNSIGNED_BYTE,
                xrgb8888.as_ptr() as *const std::ffi::c_void,
            );
        }
    }

    pub fn draw(&mut self, quad: &Quad) {
        if self.frame_pending || self.reblend_pending {
            self.apply_blend(quad);
        }
        let game = match (self.blend, self.ghost.as_ref().and_then(Ghost::texture)) {
            (FrameBlend::Off, _) | (_, None) => self.game[self.at],
            (_, Some(tex)) => tex,
        };
        let src = match self.effect {
            // Grid 的整像素对齐只在整数缩放时成立；分数铺满时保留整幅，
            // 否则会被整数 scale 裁掉左右边缘。
            ScreenEffect::Grid if !self.fit => self.whole_scale_source(),
            _ => self.src,
        };
        self.draw_source(game, quad, src);
    }

    /// 栅格线要落在输出像素的整边界上：画出来的那一块若不是整数倍，
    /// 就从源矩形两侧各裁掉一点，GBA 的 3 倍铺满画布时不会触发裁剪。
    fn whole_scale_source(&self) -> [f32; 4] {
        let out_w = (self.src_w * self.scale) as f32 * self.fbo_scale[0];
        let out_h = (self.src_h * self.scale) as f32 * self.fbo_scale[1];
        let (x, w) = whole_scale(self.src[0], self.src[2], self.src_w as f32, out_w);
        let (y, h) = whole_scale(self.src[1], self.src[3], self.src_h as f32, out_h);
        [x, y, w, h]
    }

    pub fn draw_still(&mut self, tex: gl::types::GLuint, quad: &Quad) {
        self.draw_source(tex, quad, WHOLE_TEXTURE);
    }

    fn draw_source(&mut self, tex: gl::types::GLuint, quad: &Quad, src: [f32; 4]) {
        // GB/GBC 的帧比画面大：新画幅要按画面算目标矩形，才能保比铺满。
        let (fit_w, fit_h) = if self.fit_from_picture {
            (
                (self.src[2] * self.src_w as f32).round().max(1.0) as u32,
                (self.src[3] * self.src_h as f32).round().max(1.0) as u32,
            )
        } else {
            (self.src_w, self.src_h)
        };
        let (x, y, w, h) = if let Some(rect) = self.target {
            (rect[0], rect[1], rect[2], rect[3])
        } else if let Some(window) = self.window {
            crate::power::window_rect(self.canvas, window, self.power)
        } else if self.fit {
            match self.fit_aspect {
                Some(aspect) => crate::power::screen_rect_aspect(self.canvas, aspect, self.power),
                None => crate::power::screen_rect_fit(self.canvas, fit_w, fit_h, self.power),
            }
        } else {
            crate::power::screen_rect(self.canvas, self.src_w, self.src_h, self.power)
        };
        // Record the live rectangle even when FourPass renders through its own chain: the
        // screen-glow pass is independent of the chosen LCD filter and reads this geometry.
        self.last_present = Some(Present {
            texture: tex,
            rect: [x, y, w, h],
            source: (self.src_w, self.src_h),
        });
        if self.effect == ScreenEffect::FourPass && self.power > 0.0 {
            let chain = self.four_pass.get_or_init(|| {
                eprintln!("slot: four-pass: initializing on first use");
                crate::four_pass::FourPass::new(self.canvas, self.src_w, self.src_h).map_err(
                    |err| {
                        let message = err.to_string();
                        eprintln!(
                            "slot: four-pass: unavailable; using unfiltered picture: {message}"
                        );
                        message
                    },
                )
            });
            if let Ok(chain) = chain {
                chain.draw(tex, src, [x, y, w, h], screen_brightness(self.power));
                return;
            }
        }
        let Some(prog) = self.ensure_program() else {
            return;
        };
        unsafe {
            gl::UseProgram(prog);
            gl::Uniform4f(self.u_rect, x, y, w, h);
            gl::Uniform4f(self.u_uv, src[0], src[1], src[2], src[3]);
            gl::Uniform1f(self.u_bright, screen_brightness(self.power));
            let mode = if self.effect == ScreenEffect::FourPass {
                0.0
            } else {
                self.effect.mode()
            };
            gl::Uniform1f(self.u_mode, mode);
            gl::Uniform1f(self.u_paper_size, self.paper_size);
            gl::Uniform2f(self.u_fbo, self.fbo_scale[0], self.fbo_scale[1]);
            gl::Uniform4f(
                self.u_pic,
                self.pic[0],
                self.pic[1],
                self.pic[2],
                self.pic[3],
            );
            gl::ActiveTexture(gl::TEXTURE1);
            gl::BindTexture(gl::TEXTURE_2D, self.paper);
            gl::ActiveTexture(gl::TEXTURE0);
            gl::BindTexture(gl::TEXTURE_2D, tex);
        }
        quad.draw();
    }
}

fn whole_scale(at: f32, len: f32, texels: f32, out: f32) -> (f32, f32) {
    let shown = len * texels;
    let scale = (out / shown).ceil();
    let trim = scale * shown - out;
    if trim >= 0.1 * shown {
        return (at, len);
    }
    let top = (trim / 2.0).floor();
    (at + top / scale / texels, out / scale / texels)
}

impl Drop for GamePass {
    fn drop(&mut self) {
        unsafe {
            gl::DeleteTextures(2, self.game.as_ptr());
            gl::DeleteTextures(1, &self.paper);
            if let Some(prog) = self.prog {
                gl::DeleteProgram(prog);
            }
        }
    }
}
