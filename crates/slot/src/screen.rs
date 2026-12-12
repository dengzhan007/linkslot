//! Which canvas the frontend draws on.
//!
//! One decision, taken once, at boot: a panel whose ratio is 3:2 / 4:3 / 1:1 and
//! which is at least as large as that class's reference size gets a native canvas
//! of **its own size** (1024×768 → a 1024×768 `standard` canvas), so the picture
//! is drawn 1:1 with no scaling. Everything else keeps the Wide baseline and the
//! old "scale to fit" path. `SLOT_CANVAS` overrides the choice so a desktop
//! window can render any layout.

use slot_gfx::{Canvas, Class};

/// The canvas for a panel. `SLOT_CANVAS` (`640x480`, `square`, `1024x768`, …) wins.
pub fn boot_canvas(panel: (u32, u32)) -> Canvas {
    let forced = std::env::var("SLOT_CANVAS")
        .ok()
        .and_then(|value| Canvas::parse(&value));
    Canvas::for_panel(panel, forced)
}

/// The token the log line prints, e.g. `720x480 (wide)`.
pub fn describe(canvas: Canvas) -> String {
    format!("{}x{} ({})", canvas.w(), canvas.h(), canvas.class().name())
}

/// Every canvas we claim to support, for the QA harness.
pub fn all() -> &'static [Canvas] {
    &Canvas::ALL
}

/// Parse a `Class` back out of a name (`wide` / `standard` / `square`).
pub fn class_from_name(name: &str) -> Option<Class> {
    Class::parse(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_three_panels_get_their_native_canvas() {
        assert_eq!(boot_canvas((720, 480)), Canvas::WIDE);
        assert_eq!(boot_canvas((640, 480)), Canvas::STANDARD);
        assert_eq!(boot_canvas((720, 720)), Canvas::SQUARE);
    }

    /// 同比例、更大的面板拿到与面板同尺寸的原生画布。
    #[test]
    fn a_bigger_panel_of_the_same_ratio_is_native() {
        assert_eq!(
            boot_canvas((1280, 960)),
            Canvas::new(1280, 960, Class::Standard)
        );
        assert_eq!(
            boot_canvas((1024, 768)),
            Canvas::new(1024, 768, Class::Standard)
        );
        assert_eq!(
            boot_canvas((1024, 1024)),
            Canvas::new(1024, 1024, Class::Square)
        );
        // 装不下排版的小面板、以及别的比例，仍走缩放。
        assert_eq!(boot_canvas((480, 320)), Canvas::WIDE);
        assert_eq!(boot_canvas((1280, 720)), Canvas::WIDE);
    }

    #[test]
    fn the_log_line_names_the_canvas() {
        assert_eq!(describe(Canvas::SQUARE), "720x720 (square)");
        assert_eq!(describe(Canvas::STANDARD), "640x480 (standard)");
        assert_eq!(class_from_name("square"), Some(Class::Square));
    }
}
