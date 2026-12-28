//! CJK-capable text rasterisation for the host-mode UI using the wide
//! GB2312/ASCII UI subset deliberately kept wide for the native TV interface.

use fontdue::{Font, FontSettings};
use std::collections::HashMap;
use std::path::Path;

use super::canvas::Canvas;

/// Card-relative path of the wide host UI face used by the device build when
/// the embedded font feature is off.
pub const HOST_UI_FONT_REL: &str = "System/linkSlot/assets/fonts/SlotHost-UI.ttf";

/// Wide Noto Sans SC subset carrying ASCII, GB2312 and the UI literals for
/// `slot-host`'s native TV/desktop UI.  It started as a copy of linkSlot's
/// `slot-ui/assets/SlotSimplifiedChinese-ui.ttf`, but it is intentionally kept
/// wide: the native TV UI has no full-face boot fade chain, so shrinking this
/// asset to the translations/source subset would leave dynamic titles and
/// pages permanently missing glyphs.
#[cfg(feature = "embedded-font")]
const EMBEDDED_FONT: &[u8] = include_bytes!("../../assets/SlotSimplifiedChinese-ui.ttf");

#[derive(Debug)]
pub enum TextError {
    Font(String),
}

impl std::fmt::Display for TextError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TextError::Font(msg) => write!(f, "font parse failed: {msg}"),
        }
    }
}

impl std::error::Error for TextError {}

pub struct TextRenderer {
    font: Font,
    cache: HashMap<(char, u32), (fontdue::Metrics, Vec<u8>)>,
}

impl TextRenderer {
    /// Desktop/test default: parse the embedded wide face with the original
    /// settings.  Device builds disable `embedded-font` and use
    /// [`TextRenderer::from_file`] with the card asset instead.
    #[cfg(feature = "embedded-font")]
    pub fn new() -> Result<Self, TextError> {
        Self::from_bytes(EMBEDDED_FONT)
    }

    /// Explicit byte injection using the exact `FontSettings` of the original
    /// embedded implementation.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, TextError> {
        let font = Font::from_bytes(
            bytes,
            FontSettings {
                load_substitutions: false,
                ..FontSettings::default()
            },
        )
        .map_err(|err| TextError::Font(err.to_string()))?;
        Ok(TextRenderer {
            font,
            cache: HashMap::new(),
        })
    }

    /// Device host-mode entry: read the wide host face from the card.  Errors
    /// include the path and never silently fall back to the narrow `slot-ui`
    /// subset.
    pub fn from_file(path: &Path) -> Result<Self, TextError> {
        let bytes = std::fs::read(path)
            .map_err(|err| TextError::Font(format!("{}: {err}", path.display())))?;
        Self::from_bytes(&bytes).map_err(|err| match err {
            TextError::Font(message) => TextError::Font(format!("{}: {message}", path.display())),
        })
    }

    pub fn measure(&self, text: &str, px: f32) -> f32 {
        text.chars()
            .map(|ch| self.font.metrics(ch, px).advance_width)
            .sum()
    }

    #[cfg(test)]
    pub(crate) fn has_glyph(&self, ch: char) -> bool {
        self.font.lookup_glyph_index(ch) != 0
    }

    /// Truncate `text` with a trailing ellipsis so it fits within `max_width`.
    pub fn fit(&self, text: &str, px: f32, max_width: f32) -> String {
        if self.measure(text, px) <= max_width {
            return text.to_string();
        }
        let ellipsis = if self.font.lookup_glyph_index('…') != 0 {
            "…"
        } else {
            "..."
        };
        let ell_w = self.measure(ellipsis, px);
        let mut out = String::new();
        let mut width = 0.0;
        for ch in text.chars() {
            let advance = self.font.metrics(ch, px).advance_width;
            if width + advance + ell_w > max_width {
                break;
            }
            out.push(ch);
            width += advance;
        }
        out.push_str(ellipsis);
        out
    }

    /// Draw one line of text with its top-left at `(x, top)`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        canvas: &mut Canvas,
        text: &str,
        x: f32,
        top: f32,
        px: f32,
        color: [u8; 4],
        bold: bool,
    ) {
        // Rasterise glyphs at the canvas's physical pixel size so 1080p mode
        // gets native 1.5x glyph bitmaps instead of an upscaled 720p mask.
        let scale = canvas.scale();
        let physical_px = px * scale;
        let x = x * scale;
        let top = top * scale;
        let ascent = self
            .font
            .horizontal_line_metrics(physical_px)
            .map(|m| m.ascent)
            .unwrap_or(physical_px);
        let baseline = top + ascent;
        let bold_step = scale.round().max(1.0) as i32;
        let mut pen = x;
        for ch in text.chars() {
            let key = (ch, physical_px.to_bits());
            if !self.cache.contains_key(&key) {
                let glyph = self.font.rasterize(ch, physical_px);
                self.cache.insert(key, glyph);
            }
            let (metrics, bitmap) = self.cache.get(&key).unwrap();
            let gx = pen + metrics.xmin as f32;
            let gy = baseline - (metrics.ymin + metrics.height as i32) as f32;
            let gw = metrics.width as i32;
            let gh = metrics.height as i32;
            if gw > 0 && gh > 0 {
                for row in 0..gh {
                    for col in 0..gw {
                        let coverage = bitmap[(row * gw + col) as usize];
                        if coverage == 0 {
                            continue;
                        }
                        let a = ((u16::from(color[3]) * u16::from(coverage)) / 255) as u8;
                        let px_x = gx.round() as i32 + col;
                        let px_y = gy.round() as i32 + row;
                        canvas.blend_pixel(px_x, px_y, color[0], color[1], color[2], a);
                        if bold {
                            canvas.blend_pixel(
                                px_x + bold_step,
                                px_y,
                                color[0],
                                color[1],
                                color[2],
                                a / 2,
                            );
                        }
                    }
                }
            }
            pen += metrics.advance_width;
        }
    }

    /// Draw text centred inside a box; `top = cy - px * 0.82` is a good
    /// approximation for the vertical optical centre of CJK/Latin glyphs in
    /// the embedded Noto subset.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_centered(
        &mut self,
        canvas: &mut Canvas,
        text: &str,
        cx: f32,
        cy: f32,
        px: f32,
        color: [u8; 4],
        bold: bool,
    ) {
        let width = self.measure(text, px);
        self.draw(
            canvas,
            text,
            (cx - width / 2.0).round(),
            cy - px * 0.82,
            px,
            color,
            bold,
        );
    }

    /// Draw left-aligned text whose optical centre is at `cy`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_left_centered(
        &mut self,
        canvas: &mut Canvas,
        text: &str,
        x: f32,
        cy: f32,
        px: f32,
        color: [u8; 4],
        bold: bool,
    ) {
        self.draw(canvas, text, x, cy - px * 0.82, px, color, bold);
    }

    /// Wrap at character boundaries to fit `max_width`; used by the exit
    /// confirmation body copy.
    pub fn wrap(&self, text: &str, px: f32, max_width: f32, max_lines: usize) -> Vec<String> {
        let mut lines = Vec::new();
        let mut current = String::new();
        let mut width = 0.0;
        for ch in text.chars() {
            if ch == '\n' {
                lines.push(std::mem::take(&mut current));
                width = 0.0;
                continue;
            }
            let advance = self.font.metrics(ch, px).advance_width;
            if width + advance > max_width && !current.is_empty() {
                lines.push(std::mem::take(&mut current));
                width = 0.0;
                if lines.len() == max_lines {
                    break;
                }
            }
            current.push(ch);
            width += advance;
        }
        if !current.is_empty() && lines.len() < max_lines {
            lines.push(current);
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    const ASSET_FONT: &[u8] = include_bytes!("../../assets/SlotSimplifiedChinese-ui.ttf");

    fn asset_path() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/SlotSimplifiedChinese-ui.ttf")
    }

    fn test_renderer() -> TextRenderer {
        #[cfg(feature = "embedded-font")]
        {
            TextRenderer::new().unwrap()
        }
        #[cfg(not(feature = "embedded-font"))]
        {
            TextRenderer::from_file(&asset_path()).unwrap()
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "linkslot-host-font-{}-{tag}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn external_font_loads_and_measures_cjk() {
        let renderer = TextRenderer::from_file(&asset_path()).unwrap();
        assert!(renderer.measure("CT特种部队1", 35.0) > 100.0);
        assert!(renderer.measure("退出主机模式？", 25.0) > 100.0);
        assert!(renderer.measure("HDMI · 1080p", 13.0) > 50.0);
    }

    #[test]
    fn from_file_and_from_bytes_match_measurements() {
        let from_file = TextRenderer::from_file(&asset_path()).unwrap();
        let from_bytes = TextRenderer::from_bytes(ASSET_FONT).unwrap();
        for (text, px) in [
            ("CT特种部队1", 35.0),
            ("退出主机模式？", 25.0),
            ("HDMI · 1080p", 13.0),
            ("宝可梦 水晶", 21.0),
            ("Street Fighter II", 17.0),
        ] {
            assert_eq!(
                from_file.measure(text, px),
                from_bytes.measure(text, px),
                "{text} @ {px}"
            );
        }
    }

    #[cfg(feature = "embedded-font")]
    #[test]
    fn external_font_matches_embedded_measurements() {
        let embedded = TextRenderer::new().unwrap();
        let external = TextRenderer::from_file(&asset_path()).unwrap();
        for (text, px) in [
            ("CT特种部队1", 35.0),
            ("退出主机模式？", 25.0),
            ("HDMI · 1080p", 13.0),
            ("宝可梦 水晶", 21.0),
            ("Street Fighter II", 17.0),
        ] {
            assert_eq!(
                embedded.measure(text, px),
                external.measure(text, px),
                "{text} @ {px}"
            );
        }
    }

    #[test]
    fn from_file_reports_missing_empty_and_corrupt_files_with_path() {
        let dir = temp_dir("bad");
        let missing = dir.join("missing.ttf");
        let err = TextRenderer::from_file(&missing).err().unwrap().to_string();
        assert!(
            err.contains("missing.ttf"),
            "missing error lost path: {err}"
        );

        let empty = dir.join("empty.ttf");
        std::fs::write(&empty, []).unwrap();
        let err = TextRenderer::from_file(&empty).err().unwrap().to_string();
        assert!(err.contains("empty.ttf"), "empty error lost path: {err}");

        let corrupt = dir.join("corrupt.ttf");
        std::fs::write(&corrupt, b"not a font").unwrap();
        let err = TextRenderer::from_file(&corrupt).err().unwrap().to_string();
        assert!(
            err.contains("corrupt.ttf"),
            "corrupt error lost path: {err}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fit_truncates_with_ellipsis() {
        let renderer = test_renderer();
        let fitted = renderer.fit("这是一个非常非常非常长的游戏标题需要被截断", 35.0, 200.0);
        assert!(fitted.ends_with('…') || fitted.ends_with("..."));
        assert!(renderer.measure(&fitted, 35.0) <= 220.0);
    }

    #[test]
    fn wrap_breaks_long_copy() {
        let renderer = test_renderer();
        let lines = renderer.wrap(
            "将关闭电视画面并把显示切回掌机内屏。当前游戏进度不会丢失，下次进入主机模式会回到这里。",
            14.0,
            436.0,
            3,
        );
        assert!(!lines.is_empty());
        assert!(lines.len() <= 3);
        for line in &lines {
            assert!(renderer.measure(line, 14.0) <= 436.0 + 1.0);
        }
    }
}
