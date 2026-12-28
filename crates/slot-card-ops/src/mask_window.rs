//! 遮罩的「自定义画面窗口」：Web 遮罩编辑器和实机渲染共用的同一份规则。
//!
//! 每张遮罩可以在 PNG 旁边放一个同名 JSON：
//!
//! ```json
//! { "version": 1, "canvas": { "width": 640, "height": 480 },
//!   "picture": { "x": 0, "y": 0, "w": 640, "h": 427 } }
//! ```
//!
//! `picture` 是游戏画面在画布上的目标矩形（画布像素、左上原点）。没有
//! JSON、读不动、字段非法、或者是为另一块画布做的，一律当作「自动居中」，
//! 保持没有这个功能之前的行为。只有六台卡带机的遮罩参与；街机 / NeoGeo
//! 的画面矩形由机台大屏固定，ONS 没有遮罩目录。

use std::path::{Path, PathBuf};

use slot_model::Platform;

pub const VERSION: u32 = 1;
pub const MIN_SIDE: u32 = 48;

/// 画面窗口：画布像素、左上原点。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Picture {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// 一份合法的 sidecar 内容：保存时的画布 + 画面窗口。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Window {
    pub canvas: (u32, u32),
    pub picture: Picture,
}

/// 校验失败的原因（Web 用它生成提示，设备静默回退）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PictureError {
    InvalidCanvas,
    TooSmall,
    OutOfCanvas,
}

impl std::fmt::Display for PictureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PictureError::InvalidCanvas => write!(f, "画布尺寸无效"),
            PictureError::TooSmall => write!(f, "画面窗口太小（最小 {MIN_SIDE}×{MIN_SIDE}）"),
            PictureError::OutOfCanvas => write!(f, "画面窗口超出画布"),
        }
    }
}

impl std::error::Error for PictureError {}

/// 只有六台卡带机的遮罩参与自定义画面窗口。
pub fn platform_supported(platform: Platform) -> bool {
    matches!(
        platform,
        Platform::Fc | Platform::Gb | Platform::Gbc | Platform::Sfc | Platform::Gba | Platform::Md
    )
}

/// `GBA01.png` / `GBA01.PNG` / `中文遮罩.png` → 同目录 `.json`；不是 PNG 名字 → None。
pub fn sidecar_path(dir: &Path, mask_file: &str) -> Option<PathBuf> {
    let stem = strip_png(mask_file)?;
    Some(dir.join(format!("{stem}.json")))
}

fn strip_png(name: &str) -> Option<&str> {
    let bytes = name.as_bytes();
    if bytes.len() <= 4 {
        return None;
    }
    let tail = &bytes[bytes.len() - 4..];
    if tail[0] != b'.'
        || !tail[1].eq_ignore_ascii_case(&b'p')
        || !tail[2].eq_ignore_ascii_case(&b'n')
        || !tail[3].eq_ignore_ascii_case(&b'g')
    {
        return None;
    }
    // 最后 4 个字节是 ASCII，切出来的前缀一定是字符边界。
    Some(&name[..bytes.len() - 4])
}

/// 窗口是否落在画布内、且不小于 `MIN_SIDE`。
pub fn validate(picture: Picture, canvas: (u32, u32)) -> Result<(), PictureError> {
    let (cw, ch) = canvas;
    if cw == 0 || ch == 0 {
        return Err(PictureError::InvalidCanvas);
    }
    if picture.w < MIN_SIDE || picture.h < MIN_SIDE {
        return Err(PictureError::TooSmall);
    }
    if picture.w > cw || picture.h > ch {
        return Err(PictureError::OutOfCanvas);
    }
    let fits_x = picture.x.checked_add(picture.w).is_some_and(|right| right <= cw);
    let fits_y = picture.y.checked_add(picture.h).is_some_and(|bottom| bottom <= ch);
    if !fits_x || !fits_y {
        return Err(PictureError::OutOfCanvas);
    }
    Ok(())
}

/// 解析整份 JSON；任何字段不合法都返回 None。
pub fn parse(text: &str) -> Option<Window> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let object = value.as_object()?;
    if object.get("version")?.as_u64()? != VERSION as u64 {
        return None;
    }
    let canvas = object.get("canvas")?.as_object()?;
    let cw = u32::try_from(canvas.get("width")?.as_u64()?).ok()?;
    let ch = u32::try_from(canvas.get("height")?.as_u64()?).ok()?;
    if cw == 0 || ch == 0 {
        return None;
    }
    let picture = object.get("picture")?.as_object()?;
    let picture = Picture {
        x: u32::try_from(picture.get("x")?.as_u64()?).ok()?,
        y: u32::try_from(picture.get("y")?.as_u64()?).ok()?,
        w: u32::try_from(picture.get("w")?.as_u64()?).ok()?,
        h: u32::try_from(picture.get("h")?.as_u64()?).ok()?,
    };
    validate(picture, (cw, ch)).ok()?;
    Some(Window {
        canvas: (cw, ch),
        picture,
    })
}

/// 序列化成落盘文本（pretty + 末尾换行），方便手工查看和修改。
pub fn encode(canvas: (u32, u32), picture: Picture) -> String {
    let value = serde_json::json!({
        "version": VERSION,
        "canvas": { "width": canvas.0, "height": canvas.1 },
        "picture": { "x": picture.x, "y": picture.y, "w": picture.w, "h": picture.h },
    });
    let mut text = serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".to_string());
    text.push('\n');
    text
}

/// 读指定遮罩的画面窗口。文件缺失 / 非法 / 画布不一致 → None（自动居中）。
///
/// 不打印日志：Web 列表会对每张遮罩调用它，日志由设备端调用方决定要不要打。
pub fn read(dir: &Path, mask_file: &str, canvas: (u32, u32)) -> Option<Picture> {
    let path = sidecar_path(dir, mask_file)?;
    let text = std::fs::read_to_string(path).ok()?;
    let window = parse(&text)?;
    if window.canvas != canvas {
        return None;
    }
    Some(window.picture)
}

/// 写/删 sidecar。`None` = 删除（忽略 NotFound）；`Some` = 校验后原子写。
pub fn write(
    dir: &Path,
    mask_file: &str,
    canvas: (u32, u32),
    picture: Option<Picture>,
) -> std::io::Result<()> {
    let Some(path) = sidecar_path(dir, mask_file) else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "不是遮罩 PNG 文件名",
        ));
    };
    let Some(picture) = picture else {
        return match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        };
    };
    validate(picture, canvas).map_err(|error| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, error.to_string())
    })?;
    std::fs::create_dir_all(dir)?;
    let temp = path.with_extension("json.tmp");
    let write_result = std::fs::write(&temp, encode(canvas, picture))
        .and_then(|()| std::fs::rename(&temp, &path));
    if write_result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    write_result
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANVAS: (u32, u32) = (640, 480);

    fn gba_top_picture() -> Picture {
        Picture {
            x: 0,
            y: 0,
            w: 640,
            h: 427,
        }
    }

    #[test]
    fn sidecar_path_sits_next_to_the_png() {
        let dir = Path::new("Overlay/GBA");
        assert_eq!(
            sidecar_path(dir, "GBA01.png").as_deref(),
            Some(Path::new("Overlay/GBA/GBA01.json"))
        );
        assert_eq!(
            sidecar_path(dir, "GBA01.PNG").as_deref(),
            Some(Path::new("Overlay/GBA/GBA01.json"))
        );
        assert_eq!(
            sidecar_path(dir, "中文 遮罩.png").as_deref(),
            Some(Path::new("Overlay/GBA/中文 遮罩.json"))
        );
        assert_eq!(sidecar_path(dir, "notes.txt"), None);
        assert_eq!(sidecar_path(dir, ".png"), None);
        assert_eq!(sidecar_path(dir, "遮罩"), None);
        // 非 PNG 的多字节名字不能触发切片 panic。
        assert_eq!(sidecar_path(dir, "遮罩.txt"), None);
    }

    #[test]
    fn only_the_six_cartridge_platforms_are_supported() {
        for platform in [
            Platform::Fc,
            Platform::Gb,
            Platform::Gbc,
            Platform::Sfc,
            Platform::Gba,
            Platform::Md,
        ] {
            assert!(platform_supported(platform), "{platform:?}");
        }
        for platform in [Platform::Arcade, Platform::Neogeo, Platform::Ons] {
            assert!(!platform_supported(platform), "{platform:?}");
        }
    }

    #[test]
    fn write_read_round_trip_and_clear() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read(dir.path(), "GBA01.png", CANVAS), None);

        let picture = gba_top_picture();
        write(dir.path(), "GBA01.png", CANVAS, Some(picture)).unwrap();
        let text = std::fs::read_to_string(dir.path().join("GBA01.json")).unwrap();
        assert!(text.contains("\"version\": 1"), "{text}");
        assert!(text.contains("\"width\": 640"), "{text}");
        assert_eq!(read(dir.path(), "GBA01.png", CANVAS), Some(picture));

        // 再清掉：文件删除，重复清不报错。
        write(dir.path(), "GBA01.png", CANVAS, None).unwrap();
        assert!(!dir.path().join("GBA01.json").exists());
        assert_eq!(read(dir.path(), "GBA01.png", CANVAS), None);
        write(dir.path(), "GBA01.png", CANVAS, None).unwrap();
    }

    #[test]
    fn write_refuses_an_invalid_window() {
        let dir = tempfile::tempdir().unwrap();
        let tiny = Picture {
            x: 0,
            y: 0,
            w: 47,
            h: 400,
        };
        assert!(write(dir.path(), "GBA01.png", CANVAS, Some(tiny)).is_err());
        assert!(!dir.path().join("GBA01.json").exists());
    }

    #[test]
    fn validate_checks_bounds_and_minimum_size() {
        assert_eq!(validate(gba_top_picture(), CANVAS), Ok(()));
        assert_eq!(
            validate(Picture { x: 0, y: 0, w: 48, h: 48 }, CANVAS),
            Ok(())
        );
        assert_eq!(
            validate(Picture { x: 0, y: 0, w: 640, h: 480 }, CANVAS),
            Ok(())
        );
        assert_eq!(
            validate(Picture { x: 0, y: 0, w: 47, h: 480 }, CANVAS),
            Err(PictureError::TooSmall)
        );
        assert_eq!(
            validate(Picture { x: 0, y: 0, w: 640, h: 0 }, CANVAS),
            Err(PictureError::TooSmall)
        );
        assert_eq!(
            validate(Picture { x: 1, y: 0, w: 640, h: 480 }, CANVAS),
            Err(PictureError::OutOfCanvas)
        );
        assert_eq!(
            validate(Picture { x: 0, y: 54, w: 640, h: 427 }, CANVAS),
            Err(PictureError::OutOfCanvas)
        );
        assert_eq!(
            validate(Picture { x: 0, y: u32::MAX, w: 48, h: 48 }, CANVAS),
            Err(PictureError::OutOfCanvas)
        );
        assert_eq!(
            validate(gba_top_picture(), (0, 480)),
            Err(PictureError::InvalidCanvas)
        );
    }

    #[test]
    fn parse_rejects_garbage_and_bad_values() {
        assert_eq!(parse("{"), None);
        assert_eq!(parse("[]"), None);
        assert_eq!(parse("null"), None);
        assert_eq!(parse("{}"), None);

        let good = encode(CANVAS, gba_top_picture());
        assert!(parse(&good).is_some());

        let replace = |from: &str, to: &str| good.replace(from, to);
        // 版本不认识
        assert_eq!(parse(&replace("\"version\": 1", "\"version\": 2")), None);
        // 缺画布
        assert_eq!(parse(&replace("\"width\": 640", "\"width\": 0")), None);
        // 浮点、负数、字符串都不算整数
        assert_eq!(parse(&replace("\"w\": 640", "\"w\": 640.5")), None);
        assert_eq!(parse(&replace("\"x\": 0", "\"x\": -1")), None);
        assert_eq!(parse(&replace("\"h\": 427", "\"h\": \"427\"")), None);
        // 超出画布 / 太小
        assert_eq!(parse(&replace("\"w\": 640", "\"w\": 700")), None);
        assert_eq!(parse(&replace("\"h\": 427", "\"h\": 47")), None);
        assert_eq!(parse(&replace("\"y\": 0", "\"y\": 54")), None);
        // 多余的字段忽略。
        let extra = good.replace("\"version\": 1", "\"version\": 1, \"note\": \"ok\"");
        assert_eq!(parse(&extra).map(|w| w.picture), Some(gba_top_picture()));
    }

    #[test]
    fn a_window_saved_for_another_canvas_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "GBA01.png", CANVAS, Some(gba_top_picture())).unwrap();
        assert_eq!(read(dir.path(), "GBA01.png", CANVAS), Some(gba_top_picture()));
        assert_eq!(read(dir.path(), "GBA01.png", (720, 720)), None);
    }

    #[test]
    fn a_corrupt_file_reads_as_none() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("GBA01.json"), b"{broken").unwrap();
        assert_eq!(read(dir.path(), "GBA01.png", CANVAS), None);
        std::fs::write(dir.path().join("GBA01.json"), b"{\"version\":1}").unwrap();
        assert_eq!(read(dir.path(), "GBA01.png", CANVAS), None);
    }
}