use crate::canvas::Canvas;
use crate::quad::Quad;
use crate::shaders::{SPRITE_FRAG, SPRITE_VERT};
use crate::surface::GfxError;

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct TexId(usize);

impl TexId {
    pub(crate) fn index(self) -> usize {
        self.0
    }

    pub(crate) const fn from_index(id: usize) -> Self {
        TexId(id)
    }
}

#[cfg(feature = "test-support")]
impl TexId {
    pub const fn from_raw(id: usize) -> Self {
        TexId(id)
    }
}

#[derive(Copy, Clone, PartialEq, Debug)]
pub enum Draw {
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        colour: [f32; 4],
    },
    Tex {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        tex: TexId,
        alpha: f32,
    },
    Turned {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        tex: TexId,
        alpha: f32,
        turn: f32,
    },
    Game,
    /// Where the screen glow goes when a reflective overlay is up: the picture's own edge
    /// carried out past its window, over the bezel art. Kept separate from `Game` because the
    /// glow is drawn after the overlay PNG while the picture itself is drawn underneath it.
    Glow,
    Shot {
        tex: TexId,
    },
}

#[derive(Copy, Clone)]
struct SpriteProgram {
    prog: gl::types::GLuint,
    u_rect: gl::types::GLint,
    u_colour: gl::types::GLint,
    u_turn: gl::types::GLint,
}

pub struct Sprites {
    canvas: Canvas,
    program: Option<SpriteProgram>,
    program_failed: bool,
    white: gl::types::GLuint,
    textures: Vec<gl::types::GLuint>,
}

impl Sprites {
    pub fn new(canvas: Canvas) -> Result<Self, GfxError> {
        let white = crate::gl::texture(
            1,
            1,
            gl::NEAREST,
            gl::CLAMP_TO_EDGE,
            gl::RGBA,
            Some(&[255u8; 4]),
        );
        Ok(Sprites {
            canvas,
            program: None,
            program_failed: false,
            white,
            textures: Vec::new(),
        })
    }

    fn ensure_program(&mut self) -> Option<SpriteProgram> {
        if let Some(p) = self.program {
            return Some(p);
        }
        if self.program_failed {
            return None;
        }
        match crate::shaders::program(SPRITE_VERT, SPRITE_FRAG) {
            Ok(prog) => {
                let (u_rect, u_colour, u_turn);
                unsafe {
                    gl::UseProgram(prog);
                    gl::Uniform1i(crate::gl::uniform_location(prog, "u_tex"), 0);
                    gl::Uniform2f(
                        crate::gl::uniform_location(prog, "u_target"),
                        self.canvas.w() as f32,
                        self.canvas.h() as f32,
                    );
                    u_rect = crate::gl::uniform_location(prog, "u_rect");
                    u_colour = crate::gl::uniform_location(prog, "u_colour");
                    u_turn = crate::gl::uniform_location(prog, "u_turn");
                }
                let p = SpriteProgram {
                    prog,
                    u_rect,
                    u_colour,
                    u_turn,
                };
                self.program = Some(p);
                Some(p)
            }
            Err(e) => {
                self.program_failed = true;
                eprintln!("slot-gfx: sprite shader unavailable: {e}");
                None
            }
        }
    }

    pub fn create_texture(&mut self, w: u32, h: u32, rgba: &[u8]) -> TexId {
        self.push(w, h, rgba, gl::LINEAR)
    }

    pub fn create_texture_nearest(&mut self, w: u32, h: u32, rgba: &[u8]) -> TexId {
        self.push(w, h, rgba, gl::NEAREST)
    }

    fn push(&mut self, w: u32, h: u32, rgba: &[u8], filter: gl::types::GLenum) -> TexId {
        let tex = crate::gl::texture(w, h, filter, gl::CLAMP_TO_EDGE, gl::RGBA, Some(rgba));
        self.textures.push(tex);
        TexId(self.textures.len() - 1)
    }

    /// Reserve a deleted texture slot so `TexId` indices stay identical when
    /// promoting from the software compositor to OpenGL.
    pub(crate) fn push_deleted(&mut self) -> TexId {
        self.textures.push(0);
        TexId(self.textures.len() - 1)
    }

    /// Delete a texture created by [`Sprites::create_texture`].  The slot
    /// stays in the backing vector (TexId values are never reused), but its GL
    /// name is zeroed so a later draw cannot touch released GL memory.
    pub fn delete_texture(&mut self, id: TexId) {
        let Some(tex) = self.textures.get_mut(id.0) else {
            return;
        };
        if *tex != 0 {
            unsafe { gl::DeleteTextures(1, tex) };
            *tex = 0;
        }
    }

    pub fn update_texture(&mut self, id: TexId, w: u32, h: u32, rgba: &[u8]) {
        let Some(tex) = self.textures.get(id.0) else {
            return;
        };
        if *tex == 0 || rgba.len() < (w * h * 4) as usize {
            return;
        }
        unsafe {
            gl::BindTexture(gl::TEXTURE_2D, *tex);
            gl::PixelStorei(gl::UNPACK_ALIGNMENT, 1);
            gl::TexImage2D(
                gl::TEXTURE_2D,
                0,
                crate::gl::internal_format(gl::RGBA),
                w as i32,
                h as i32,
                0,
                gl::RGBA,
                gl::UNSIGNED_BYTE,
                rgba.as_ptr() as *const std::ffi::c_void,
            );
        }
    }

    pub fn source(&self, id: TexId) -> Option<gl::types::GLuint> {
        self.textures.get(id.0).copied()
    }

    pub fn draw(&mut self, items: &[Draw], quad: &Quad) {
        if !items.iter().any(|item| {
            matches!(
                item,
                Draw::Rect { .. } | Draw::Tex { .. } | Draw::Turned { .. }
            )
        }) {
            return;
        }
        let Some(p) = self.ensure_program() else {
            return;
        };
        unsafe {
            gl::Enable(gl::BLEND);
            gl::BlendFunc(gl::SRC_ALPHA, gl::ONE_MINUS_SRC_ALPHA);
            gl::UseProgram(p.prog);
            gl::ActiveTexture(gl::TEXTURE0);
        }
        for item in items {
            let (x, y, w, h, tex, colour, turn) = match *item {
                Draw::Rect { x, y, w, h, colour } => (x, y, w, h, self.white, colour, 0.0),
                Draw::Tex {
                    x,
                    y,
                    w,
                    h,
                    tex,
                    alpha,
                } => match self.textures.get(tex.0) {
                    Some(t) if *t != 0 => (x, y, w, h, *t, [1.0, 1.0, 1.0, alpha], 0.0),
                    _ => continue,
                },
                Draw::Turned {
                    x,
                    y,
                    w,
                    h,
                    tex,
                    alpha,
                    turn,
                } => match self.textures.get(tex.0) {
                    Some(t) if *t != 0 => (x, y, w, h, *t, [1.0, 1.0, 1.0, alpha], turn),
                    _ => continue,
                },
                Draw::Game | Draw::Glow | Draw::Shot { .. } => continue,
            };
            let (cos, sin) = if turn == 0.0 {
                (1.0, 0.0)
            } else {
                (turn.cos(), turn.sin())
            };
            unsafe {
                gl::BindTexture(gl::TEXTURE_2D, tex);
                gl::Uniform4f(p.u_rect, x, y, w, h);
                gl::Uniform2f(p.u_turn, cos, sin);
                gl::Uniform4f(p.u_colour, colour[0], colour[1], colour[2], colour[3]);
            }
            quad.draw();
        }
        unsafe { gl::Disable(gl::BLEND) };
    }
}

impl Drop for Sprites {
    fn drop(&mut self) {
        unsafe {
            gl::DeleteTextures(self.textures.len() as i32, self.textures.as_ptr());
            gl::DeleteTextures(1, &self.white);
            if let Some(p) = self.program {
                gl::DeleteProgram(p.prog);
            }
        }
    }
}
