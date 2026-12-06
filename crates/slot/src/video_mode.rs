use std::path::Path;

use slot_gfx::WHOLE_TEXTURE;
use slot_store::{ini, Platform};

pub const VIDEO_MODE_FILE: &str = "linkSlot/Config/video_mode.txt";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum VideoMode {
    #[default]
    Actual,
    /// GB/GBC: crop the padded canvas to the picture and stretch it to fill.
    /// FC/SFC/MD: fill the height with the source aspect, keeping side bars
    /// (L1).
    Stretch,
}

impl VideoMode {
    pub fn as_str(self) -> &'static str {
        match self {
            VideoMode::Actual => "actual",
            VideoMode::Stretch => "stretch",
        }
    }

    pub fn parse(s: &str) -> Option<VideoMode> {
        match s.trim().to_ascii_lowercase().as_str() {
            "actual" => Some(VideoMode::Actual),
            "stretch" => Some(VideoMode::Stretch),
            _ => None,
        }
    }

    /// 没有 per-ROM 记录时的默认值（玩家选过的仍优先）。
    ///
    /// 720×480 保持 v1.1.34 的"整数倍"观感；4:3 与 1:1 画布上整数倍会让画面
    /// 反而变小（GBA 在 640 上只有 2 倍 = 480×320），所以默认铺满保比。
    pub fn default_for(class: slot_ui::Class) -> VideoMode {
        match class {
            slot_ui::Class::Wide => VideoMode::Actual,
            slot_ui::Class::Standard | slot_ui::Class::Square => VideoMode::Stretch,
        }
    }
}

pub fn video_mode_for(root: &Path, stem: &str) -> VideoMode {
    video_mode_for_on(root, stem, slot_ui::Class::Wide)
}

/// 按画幅取默认值：卡上没记录时用 [`VideoMode::default_for`]。
pub fn video_mode_for_on(root: &Path, stem: &str, class: slot_ui::Class) -> VideoMode {
    ini::value(root, VIDEO_MODE_FILE, stem)
        .as_deref()
        .and_then(VideoMode::parse)
        .unwrap_or_else(|| VideoMode::default_for(class))
}

pub fn write_video_mode(root: &Path, stem: &str, mode: VideoMode) -> std::io::Result<()> {
    ini::write(root, VIDEO_MODE_FILE, stem, mode.as_str())
}

pub fn source_rect(platform: Platform, mode: VideoMode) -> [f32; 4] {
    // The canvas the core hands over, not a fixed 240x160: an FC frame is
    // 256x224 and its picture fills it, so the two rects coincide there and
    // "stretch" selects the same source; the fit is done by the destination
    // rect instead (see `App::picture_fit`).
    let (fw, fh) = platform.frame();
    let (w, h) = platform.picture();
    if mode == VideoMode::Actual || (w, h) == (fw, fh) {
        return WHOLE_TEXTURE;
    }
    let x = fw.saturating_sub(w) / 2;
    let y = fh.saturating_sub(h) / 2;
    [
        x as f32 / fw as f32,
        y as f32 / fh as f32,
        w as f32 / fw as f32,
        h as f32 / fh as f32,
    ]
}
