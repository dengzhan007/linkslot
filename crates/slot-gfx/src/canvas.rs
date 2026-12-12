//! 画布：UI 的 1:1 像素坐标系。
//!
//! v1.2.0 之前整个前端只有一套坐标：`720×480`。多分辨率机型的做法不是把
//! 720×480 放大/缩小，而是**给每块面板配一张与它同尺寸的原生画布**（见
//! `.planning/DESIGN-v1.2.0-SCREEN.md` §3）：
//!
//! | 参考尺寸 | Class | 机型举例 |
//! |---|---|---|
//! | 720×480 | [`Class::Wide`]（3:2，基线） | RG34XX |
//! | 640×480 | [`Class::Standard`]（4:3） | RG35XX+ / RG40XX / RG35XXSP |
//! | 720×720 | [`Class::Square`]（1:1） | RG CubeXX |
//!
//! 画布尺寸**由面板尺寸推导**（[`Canvas::for_panel`]）：只要宽高比是 3:2 / 4:3 / 1:1
//! 之一，画布就等于面板本身，1:1 像素、不缩放——1024×768 或 1024×1024 这类面板
//! 也能拿到原生排版。比例不是这三种的面板（16:9、5:3、4:5…）仍回落 [`Canvas::WIDE`]
//! 的等比缩放路径，与 v1.1.34 一致。
//!
//! [`Canvas::ALL`] 里那三张是**参考尺寸**：测试、金标与 QA 的基准，不参与设备选画布。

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

    /// 面板宽高比 → 画幅。三种比例之外一律 `None`。
    ///
    /// 用整数交叉相乘判断，不碰浮点：`w*3 == h*4` 就是精确的 4:3，
    /// 641×480 这种"差一像素"不算 4:3（它不是真的 4:3 面板）。
    pub fn of_panel(panel: (u32, u32)) -> Option<Class> {
        let (w, h) = panel;
        if w == 0 || h == 0 {
            return None;
        }
        if w == h {
            return Some(Class::Square); // 1:1
        }
        if w.checked_mul(3)? == h.checked_mul(4)? {
            return Some(Class::Standard); // 4:3
        }
        if w.checked_mul(2)? == h.checked_mul(3)? {
            return Some(Class::Wide); // 3:2
        }
        None
    }

    /// 这一画幅排版所依赖的参考尺寸（最小可用尺寸）。
    ///
    /// 布局里的控件是固定像素的，比参考尺寸更小的面板会塞不下——那种面板
    /// （480×320 的 PC 四开窗口、512×384 的小屏）继续走等比缩放。
    pub const fn reference(self) -> (u32, u32) {
        match self {
            Class::Wide => (720, 480),
            Class::Standard => (640, 480),
            Class::Square => (720, 720),
        }
    }

    /// 面板是否装得下这一画幅的排版（宽高都不小于参考尺寸）。
    pub const fn fits(self, panel: (u32, u32)) -> bool {
        let (rw, rh) = self.reference();
        panel.0 >= rw && panel.1 >= rh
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

    /// 参考画布表里精确等于这块面板的那一张；近似尺寸（641×480）不算。
    ///
    /// 设备选画布走 [`Canvas::for_panel`]（按比例），这个函数只剩测试与 QA
    /// 在问"这是不是三张参考尺寸之一"。
    pub fn native(panel: (u32, u32)) -> Option<Canvas> {
        Canvas::ALL.into_iter().find(|c| (c.w, c.h) == panel)
    }

    /// 是不是 3:2 的 Wide 基线（720×480）。4:3 遮罩的老路径只给它用。
    pub const fn is_wide(self) -> bool {
        matches!(self.class, Class::Wide)
    }

    /// 是不是**历史基线**画布：`Wide` 而且就是 720×480。
    ///
    /// 只有它保留 v1.1.34 那套"整数倍、不裁补边"的观感。同比例但更大的 3:2
    /// 面板（960×640 之类）按新画幅处理：铺满、保比、只在一根轴留黑。
    pub const fn is_legacy_wide(self) -> bool {
        matches!(self.class, Class::Wide) && self.w == 720 && self.h == 480
    }

    /// 画布是否就是这块面板（也就是 1:1 出屏）。
    pub fn is_native(self, panel: (u32, u32)) -> bool {
        (self.w, self.h) == panel
    }

    /// 面板 → 画布。
    ///
    /// 宽高比是 3:2 / 4:3 / 1:1 **且不小于该画幅的参考尺寸**时，画布就等于面板
    /// 本身（1024×768 → `Class::Standard` 的 1024×768），1:1 像素、不缩放。
    /// 其它情况（16:9 之类、或 480×320 这种装不下排版的小面板）回落
    /// [`Canvas::WIDE`] 走等比缩放，与 v1.1.34 的行为一致。
    ///
    /// `forced` 来自 `SLOT_CANVAS`（QA / 截图 / 没有真机时验证排版），已经解析好
    /// 传进来；它优先于推导结果，也不受参考尺寸下限限制。
    pub fn for_panel(panel: (u32, u32), forced: Option<Canvas>) -> Canvas {
        if let Some(canvas) = forced {
            return canvas;
        }
        match Class::of_panel(panel) {
            Some(class) if class.fits(panel) => Canvas {
                w: panel.0,
                h: panel.1,
                class,
            },
            _ => Canvas::WIDE,
        }
    }

    /// 解析 `SLOT_CANVAS`：`wide` / `standard` / `square`，或任意 `宽x高`
    /// （宽高比必须是 3:2 / 4:3 / 1:1 之一，大小写无关）。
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
        let class = Class::of_panel((w, h))?;
        Some(Canvas { w, h, class })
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

    /// 三张参考尺寸必须仍然认出自己（零回归的底线）。
    #[test]
    fn the_reference_panels_keep_their_own_canvas() {
        for (panel, canvas) in [
            ((720, 480), Canvas::WIDE),
            ((640, 480), Canvas::STANDARD),
            ((720, 720), Canvas::SQUARE),
        ] {
            let got = Canvas::for_panel(panel, None);
            assert_eq!(got, canvas, "{panel:?} 不再是参考画布了");
            assert_eq!(
                Canvas::native(panel),
                Some(canvas),
                "{panel:?} 丢了参考尺寸身份"
            );
        }
    }

    /// 同比例、不小于参考尺寸：画布直接等于面板，1:1 不缩放。
    #[test]
    fn any_panel_of_the_three_ratios_becomes_its_own_canvas() {
        for (panel, class) in [
            ((960, 640), Class::Wide),
            ((1080, 720), Class::Wide),
            ((1440, 960), Class::Wide),
            ((800, 600), Class::Standard),
            ((960, 720), Class::Standard),
            ((1024, 768), Class::Standard),
            ((1280, 960), Class::Standard),
            ((800, 800), Class::Square),
            ((1024, 1024), Class::Square),
        ] {
            let canvas = Canvas::for_panel(panel, None);
            assert_eq!((canvas.w(), canvas.h()), panel, "{panel:?} 画布尺寸不对");
            assert_eq!(canvas.class(), class, "{panel:?} 画幅判错");
            assert!(canvas.is_native(panel), "{panel:?} 不是原生出屏");
        }
    }

    /// 三种比例之外的面板仍回落 Wide（走等比缩放），行为与 v1.1.34 一致。
    #[test]
    fn another_ratio_falls_back_to_the_wide_baseline() {
        for panel in [(1280, 720), (1000, 700), (480, 640), (0, 480)] {
            assert_eq!(Class::of_panel(panel), None, "{panel:?} 不该被认出来");
            assert_eq!(Canvas::for_panel(panel, None), Canvas::WIDE, "{panel:?}");
        }
    }

    /// 比例对、但比参考尺寸小：布局塞不下，仍走缩放。
    #[test]
    fn a_panel_smaller_than_its_reference_falls_back_to_scaling() {
        for (panel, class) in [
            ((480, 320), Class::Wide),   // PC 四开窗口
            ((512, 384), Class::Standard),
            ((640, 640), Class::Square),
        ] {
            assert_eq!(Class::of_panel(panel), Some(class), "{panel:?} 比例应当认得");
            assert!(!class.fits(panel), "{panel:?} 不该算装得下");
            assert_eq!(
                Canvas::for_panel(panel, None),
                Canvas::WIDE,
                "{panel:?} 应当回落缩放"
            );
        }
    }

    /// 差一像素不算那个比例：641×480 不是 4:3，1696×960 不是 16:9 也不是 3:2。
    #[test]
    fn a_ratio_is_matched_exactly() {
        assert_eq!(Class::of_panel((641, 480)), None);
        assert_eq!(Class::of_panel((640, 481)), None);
        assert_eq!(Class::of_panel((640, 640)), Some(Class::Square));
        assert_eq!(Class::of_panel((1024, 768)), Some(Class::Standard));
        assert_eq!(Class::of_panel((1280, 960)), Some(Class::Standard));
    }

    #[test]
    fn the_environment_override_wins_and_accepts_any_size() {
        assert_eq!(
            Canvas::for_panel((1024, 768), Canvas::parse("640x480")),
            Canvas::STANDARD
        );
        assert_eq!(
            Canvas::for_panel((1280, 720), Canvas::parse("1024x768")),
            Canvas::new(1024, 768, Class::Standard)
        );
        assert_eq!(Canvas::parse("720X720"), Some(Canvas::SQUARE));
        assert_eq!(Canvas::parse(" square "), Some(Canvas::SQUARE));
        assert_eq!(Canvas::parse("1280x960"), Some(Canvas::new(1280, 960, Class::Standard)));
        assert_eq!(Canvas::parse("800x600"), Some(Canvas::new(800, 600, Class::Standard)));
        // 比例不认识 / 格式不对 → 不覆盖
        assert_eq!(Canvas::parse("1000x700"), None);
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
