mod bezel;
mod boot_mark;
mod canvas;
mod draw;
#[cfg(unix)]
mod egl;
#[cfg(unix)]
mod fbdev;
mod fbo;
mod four_pass;
mod ghost;
mod glow;
pub use ghost::{FrameBlend, Lcd};
mod gl;
mod grade;
#[cfg(target_os = "macos")]
mod headless;
#[cfg(feature = "host")]
mod host;
#[cfg(unix)]
mod kms;
mod lcd3x;
#[cfg(unix)]
mod native;
mod panel;
mod pipeline;
mod power;
mod program_cache;
mod quad;
mod shaders;
mod surface;
mod system;

pub use bezel::{framed, lifted_rect, screen_rect};
pub use boot_mark::set_boot_hook;
pub use canvas::{Canvas, Class};
pub use draw::{Draw, TexId};
#[cfg(unix)]
pub use egl::EglLibs;
#[cfg(unix)]
pub use fbdev::FbdevSurface;
#[cfg(unix)]
pub use kms::{KmsDumbDisplay, KmsSurface, KmsTarget};
#[cfg(unix)]
pub use native::{NativePreload, NativeSurface};
pub use fbo::{canvas_size, canvas_size_wide, Compositor, BACKDROP};
pub use grade::{blue_light_gain, BLUE_LIGHT_MAX};
#[cfg(target_os = "macos")]
pub use headless::HeadlessSurface;
#[cfg(feature = "host")]
pub use host::HostSurface;
pub use lcd3x::{
    halftone_bloom, halftone_weight, lcd3x_factors, lcd3x_mask, ScreenEffect, HALFTONE_BLEND,
    HALFTONE_GAMMA, HALFTONE_SHINE,
};
pub use panel::{egl_error, panel_mode, panel_size};
pub use pipeline::WHOLE_TEXTURE;
pub use program_cache::set_program_cache;
pub use power::{
    screen_brightness, screen_rect as screen_rect_integer, screen_rect_aspect, screen_rect_fit,
    screen_rect_fit_wide, screen_rect_wide, screen_scale, screen_width,
};
pub use surface::{
    blit_rect, blit_rect_fit, blit_rect_fit_wide, blit_rect_wide, fit_rect, fit_rect_wide,
    fit_scale, fit_scale_wide, output, rotate_ccw, rotate_cw, GfxError, Output, Surface, OUT_H,
    OUT_W,
};
pub use system::{
    base_rect, base_rect_aspect, base_rect_fit, base_rect_fit_wide, base_rect_wide, scale_for,
    scale_for_wide,
};
