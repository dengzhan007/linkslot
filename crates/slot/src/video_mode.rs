use std::path::Path;

use slot_gfx::WHOLE_TEXTURE;
use slot_store::{ini, Platform};

pub const VIDEO_MODE_FILE: &str = "linkSlot/Config/video_mode.txt";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum VideoMode {
    #[default]
    Actual,
    /// GB/GBC: crop the padded canvas to the picture and fill the height,
    /// keeping the picture's own aspect (side bars stay).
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
    /// **720×480 是唯一的历史基线**，保持 v1.1.34 的"整数倍"观感；其余面板
    /// （4:3、1:1，以及同比例但更大的 3:2，例如 960×640）都默认铺满保比——
    /// 整数倍在更大的屏上会让画面反而变小（GBA 在 640 上只有 2 倍 = 480×320），
    /// 而且 GB/FC 那类会四边留黑。
    pub fn default_for(canvas: slot_ui::Canvas) -> VideoMode {
        if canvas.is_legacy_wide() {
            VideoMode::Actual
        } else {
            VideoMode::Stretch
        }
    }
}

pub fn video_mode_for(root: &Path, stem: &str) -> VideoMode {
    video_mode_for_on(root, stem, slot_ui::Canvas::WIDE)
}

/// 按画布取默认值：卡上没记录时用 [`VideoMode::default_for`]。
pub fn video_mode_for_on(root: &Path, stem: &str, canvas: slot_ui::Canvas) -> VideoMode {
    ini::value(root, VIDEO_MODE_FILE, stem)
        .as_deref()
        .and_then(VideoMode::parse)
        .unwrap_or_else(|| VideoMode::default_for(canvas))
}

pub fn write_video_mode(root: &Path, stem: &str, mode: VideoMode) -> std::io::Result<()> {
    ini::write(root, VIDEO_MODE_FILE, stem, mode.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_arcade_canvas_is_never_cropped_to_its_pcb_sticker() {
        // 384×224 的街机画布、240×163 的贴纸尺寸：按贴纸裁会切掉上下各 30px
        // （顶上的血条）和两侧各 72px。两种模式都必须整幅直通。
        for platform in [Platform::Arcade, Platform::Neogeo] {
            for mode in [VideoMode::Actual, VideoMode::Stretch] {
                assert_eq!(
                    source_rect(platform, mode),
                    WHOLE_TEXTURE,
                    "{platform:?} {mode:?} must keep the whole frame"
                );
            }
        }
    }

    #[test]
    fn the_handhelds_still_crop_their_padded_frame() {
        // GB / GBC 的 240×160 帧里只有中间 160×144 是画面；全屏（Stretch）
        // 时裁到画面，再按画面比例铺满高度。
        let src = source_rect(Platform::Gb, VideoMode::Stretch);
        assert_eq!(src, [40.0 / 240.0, 8.0 / 160.0, 160.0 / 240.0, 144.0 / 160.0]);
        assert_eq!(source_rect(Platform::Gb, VideoMode::Actual), WHOLE_TEXTURE);
        // 帧与画面等大的机种不裁。
        for platform in [Platform::Gba, Platform::Fc, Platform::Sfc, Platform::Md] {
            assert_eq!(source_rect(platform, VideoMode::Stretch), WHOLE_TEXTURE);
        }
    }
}

pub fn source_rect(platform: Platform, mode: VideoMode) -> [f32; 4] {
    // 街机 / NeoGeo 的画布**就是**游戏画面：它们的 `picture()` 是 PCB 贴纸的
    // 尺寸（240×163），不是画面框。拿它裁 UV 会把最上面那行 HUD 和两侧一起
    // 切掉。以前只有 Wide 画布、默认 Actual，整幅直通；v1.2.0 起 4:3 / 1:1
    // 默认 Stretch，这条裁剪才露出来（见 `App::picture_rect` 里同样的豁免）。
    if matches!(platform, Platform::Arcade | Platform::Neogeo) {
        return WHOLE_TEXTURE;
    }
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
