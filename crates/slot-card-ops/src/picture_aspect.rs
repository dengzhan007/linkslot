//! 主机画面（FC / SFC / MD）在新画幅上的显示比例。
//!
//! 新画幅（640×480 / 720×720）默认按 CRT 的 4:3 铺满，这是 v1.2.1 的决定：
//! 256×224 的源帧按 4:3 显示，和当年电视上的观感一致。
//!
//! 但 FC / SFC 的像素本来就比 1:1 宽（8:7），把 256×224（= 8:7）硬拉成 4:3
//! 会让画面比"按像素"再宽 2%。在意这一点的人可以在 Web 设置里改成按源像素
//! 显示；这个开关只在 4:3 的屏上有意义（1:1 方屏上没有 4:3 可选），所以
//! Web 页只在 4:3 画布上显示它。
//!
//! 720×480 的 Wide 画布维持 v1.1.34 的整数倍行为，不受这个设置影响。

use std::path::Path;

pub const FILE_REL: &str = "linkSlot/Config/picture_aspect.txt";

/// 主机画面铺屏时用的显示比例。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ConsoleAspect {
    /// 4:3：CRT 的观感，也是默认值。
    #[default]
    Crt,
    /// 按源像素比例（FC / SFC 的 256×224 就是 8:7，MD 是 320×224 = 10:7）。
    Pixel,
}

impl ConsoleAspect {
    /// 卡上写的值，也是 Web 接口用的值。
    pub fn as_str(self) -> &'static str {
        match self {
            ConsoleAspect::Crt => "4:3",
            ConsoleAspect::Pixel => "8:7",
        }
    }

    pub fn parse(text: &str) -> Option<ConsoleAspect> {
        match text.trim().to_ascii_lowercase().as_str() {
            "4:3" | "43" | "crt" => Some(ConsoleAspect::Crt),
            "8:7" | "87" | "pixel" | "source" => Some(ConsoleAspect::Pixel),
            _ => None,
        }
    }

    /// 目标显示宽高比；`None` = 按源画面的比例（也就是"像素原始比例"）。
    pub fn aspect(self) -> Option<f32> {
        match self {
            ConsoleAspect::Crt => Some(4.0 / 3.0),
            ConsoleAspect::Pixel => None,
        }
    }
}

/// 读卡上的设置；缺文件、读不动、值不认识，一律回默认的 4:3。
pub fn read(root: &Path) -> ConsoleAspect {
    std::fs::read_to_string(root.join(FILE_REL))
        .ok()
        .and_then(|text| ConsoleAspect::parse(&text))
        .unwrap_or_default()
}

pub fn write(root: &Path, aspect: ConsoleAspect) -> std::io::Result<()> {
    let path = root.join(FILE_REL);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // 一行值 + 换行，和 `video_mode.txt` 一样的朴素格式，方便手工改。
    std::fs::write(&path, format!("{}\n", aspect.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_is_the_crt_four_by_three() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(read(d.path()), ConsoleAspect::Crt);
        assert_eq!(ConsoleAspect::default().aspect(), Some(4.0 / 3.0));
    }

    #[test]
    fn the_pixel_choice_asks_for_the_source_ratio() {
        // `None` 让渲染走"按源画面比例"，FC/SFC 的 256×224 就是 8:7。
        assert_eq!(ConsoleAspect::Pixel.aspect(), None);
    }

    #[test]
    fn a_written_choice_round_trips() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), ConsoleAspect::Pixel).unwrap();
        assert_eq!(read(d.path()), ConsoleAspect::Pixel);
        assert_eq!(
            std::fs::read_to_string(d.path().join(FILE_REL)).unwrap(),
            "8:7\n"
        );
        write(d.path(), ConsoleAspect::Crt).unwrap();
        assert_eq!(read(d.path()), ConsoleAspect::Crt);
    }

    #[test]
    fn junk_falls_back_to_the_default() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("linkSlot/Config")).unwrap();
        std::fs::write(d.path().join(FILE_REL), "16:10\n").unwrap();
        assert_eq!(read(d.path()), ConsoleAspect::Crt);
    }

    #[test]
    fn the_two_spellings_parse() {
        assert_eq!(ConsoleAspect::parse("4:3"), Some(ConsoleAspect::Crt));
        assert_eq!(ConsoleAspect::parse(" 8:7 "), Some(ConsoleAspect::Pixel));
        assert_eq!(ConsoleAspect::parse("pixel"), Some(ConsoleAspect::Pixel));
        assert_eq!(ConsoleAspect::parse("crt"), Some(ConsoleAspect::Crt));
        assert_eq!(ConsoleAspect::parse("9:16"), None);
    }
}
