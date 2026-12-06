//! 画布：UI 的 1:1 像素坐标系。
//!
//! v1.2.0 之前整个前端只有一套坐标：`720×480`。多分辨率机型的做法不是把
//! 720×480 放大/缩小，而是**给每种面板选一张原生画布**（见 `.planning/
//! DESIGN-v1.2.0-SCREEN.md` §3）：
//!
//! | 面板 | 画布 | Class |
//! |---|---|---|
//! | 720×480（RG34XX） | 720×480 | [`Class::Wide`]（3:2，基线） |
//! | 640×480（RG35XX+/40XX） | 640×480 | [`Class::Standard`]（4:3） |
//! | 720×720（CubeXX） | 720×720 | [`Class::Square`]（1:1） |
//!
//! 只认这三档：面板尺寸**精确匹配**才启用原生画布，其余面板（宿主窗口
//! 拉伸、PC 四开的 480×320、外接 1280×960）继续走"等比缩放"的老路径，
//! 行为与 v1.1.34 一致。

/// 画幅：决定排版表（锚点、分栏、行数）的三种形状。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Class {
    /// 3:2，720×480（RG34XX，基线）。
    Wide,
    /// 4:3，640×480（RG35XX+ / RG40XX / RG35XXSP）。
    Standard,
    /// 1:1，720×720（RG CubeXX）。
    Square,
}

impl Class {
    pub const ALL: [Class; 3] = [Class::Wide, Class::Standard, Class::Square];

    /// 稳定名字，日志/调试用。
    pub const fn name(self) -> &'static str {
        match self {
            Class::Wide => "wide",
            Class::Standard => "standard",
            Class::Square => "square",
        }
    }

    pub fn parse(text: &str) -> Option<Class> {
        match text.trim().to_ascii_lowercase().as_str() {
            "wide" | "720x480" => Some(Class::Wide),
            "standard" | "640x480" => Some(Class::Standard),
            "square" | "720x720" => Some(Class::Square),
            _ => None,
        }
    }
}

/// 一张画布：宽、高、画幅。
///
/// 用三张常量而不是任意尺寸，是为了让排版表可以穷举、可以测试（见设计
/// 文档 D1）。`w()/h()` 是 `const fn`，编译期就能进 `const` 上下文。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct Canvas {
    w: u32,
    h: u32,
    class: Class,
}

impl Canvas {
    /// 基线画布：720×480（RG34XX），也是所有历史数值的坐标系。
    pub const WIDE: Canvas = Canvas {
        w: 720,
        h: 480,
        class: Class::Wide,
    };
    /// 4:3 画布：640×480。
    pub const STANDARD: Canvas = Canvas {
        w: 640,
        h: 480,
        class: Class::Standard,
    };
    /// 方屏画布：720×720。
    pub const SQUARE: Canvas = Canvas {
        w: 720,
        h: 720,
        class: Class::Square,
    };

    pub const ALL: [Canvas; 3] = [Canvas::WIDE, Canvas::STANDARD, Canvas::SQUARE];

    pub const fn new(w: u32, h: u32, class: Class) -> Canvas {
        Canvas { w, h, class }
    }

    pub const fn w(self) -> u32 {
        self.w
    }

    pub const fn h(self) -> u32 {
        self.h
    }

    pub const fn class(self) -> Class {
        self.class
    }

    /// 面板尺寸精确等于某张画布时返回它；近似尺寸（641×480）不算。
    pub fn native(panel: (u32, u32)) -> Option<Canvas> {
        Canvas::ALL.into_iter().find(|c| (c.w, c.h) == panel)
    }

    /// 是不是 3:2 的 Wide 基线（720×480）。4:3 遮罩的老路径只给它用。
    pub const fn is_wide(self) -> bool {
        matches!(self.class, Class::Wide)
    }

    /// 画布是否就是这块面板（也就是 1:1 出屏）。
    pub fn is_native(self, panel: (u32, u32)) -> bool {
        (self.w, self.h) == panel
    }

    /// 面板 → 画布。
    ///
    /// `forced` 来自 `SLOT_CANVAS`（QA / 截图 / 在没有真机的情况下验证排版），
    /// 已经解析好传进来；解析失败的数字在调用点被忽略。不认识的尺寸回落
    /// [`Canvas::WIDE`]，与 v1.1.34 的行为一致。
    pub fn for_panel(panel: (u32, u32), forced: Option<Canvas>) -> Canvas {
        forced
            .or_else(|| Canvas::native(panel))
            .unwrap_or(Canvas::WIDE)
    }

    /// 解析 `SLOT_CANVAS`：`720x480` / `640x480` / `720x720` / `wide` /
    /// `standard` / `square`（大小写无关）。
    pub fn parse(text: &str) -> Option<Canvas> {
        let text = text.trim().to_ascii_lowercase();
        match text.as_str() {
            "wide" => return Some(Canvas::WIDE),
            "standard" => return Some(Canvas::STANDARD),
            "square" => return Some(Canvas::SQUARE),
            _ => {}
        }
        let (w, h) = text.split_once('x')?;
        let (w, h) = (w.trim().parse::<u32>().ok()?, h.trim().parse::<u32>().ok()?);
        Canvas::ALL.into_iter().find(|c| (c.w, c.h) == (w, h))
    }
}

impl std::fmt::Display for Canvas {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}x{} ({})", self.w, self.h, self.class.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_three_panels_map_to_their_own_canvas() {
        assert_eq!(Canvas::native((720, 480)), Some(Canvas::WIDE));
        assert_eq!(Canvas::native((640, 480)), Some(Canvas::STANDARD));
        assert_eq!(Canvas::native((720, 720)), Some(Canvas::SQUARE));
    }

    #[test]
    fn a_nearly_matching_panel_is_not_native() {
        assert_eq!(Canvas::native((641, 480)), None);
        assert_eq!(Canvas::native((640, 481)), None);
        assert_eq!(Canvas::native((480, 320)), None);
        assert_eq!(Canvas::native((1280, 960)), None);
    }

    #[test]
    fn an_unknown_panel_falls_back_to_the_wide_baseline() {
        assert_eq!(Canvas::for_panel((1280, 960), None), Canvas::WIDE);
        assert_eq!(Canvas::for_panel((720, 720), None), Canvas::SQUARE);
    }

    #[test]
    fn the_environment_override_wins_and_is_parsed_in_both_spellings() {
        assert_eq!(
            Canvas::for_panel((1280, 960), Canvas::parse("640x480")),
            Canvas::STANDARD
        );
        assert_eq!(Canvas::parse("720X720"), Some(Canvas::SQUARE));
        assert_eq!(Canvas::parse(" square "), Some(Canvas::SQUARE));
        assert_eq!(Canvas::parse("800x600"), None);
        assert_eq!(Canvas::parse("720x480x"), None);
    }

    #[test]
    fn native_means_the_canvas_is_the_panel() {
        assert!(Canvas::WIDE.is_native((720, 480)));
        assert!(!Canvas::WIDE.is_native((720, 720)));
        assert!(Canvas::SQUARE.is_native((720, 720)));
    }

    #[test]
    fn the_class_names_round_trip() {
        assert_eq!(Class::parse("Wide"), Some(Class::Wide));
        assert_eq!(Class::parse("640x480"), Some(Class::Standard));
        assert_eq!(Class::Square.name(), "square");
    }
}
