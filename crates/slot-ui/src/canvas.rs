//! 排版上下文：当前线程正在往哪张画布上画。
//!
//! `slot-ui` 的每一处坐标、每一张整屏 face 都要知道画布尺寸。v1.2.0 之前
//! 这是编译期常量 `out_w()/out_h()`（全是 720×480），现在换成本模块的
//! [`out_w`]/[`out_h`]。
//!
//! 为什么是 thread-local 而不是全局 `OnceLock`：集成测试并行跑，每个测试
//! 线程可以自己套 [`with_canvas`] 验证别的画幅，互不干扰。设备上只有 UI
//! 线程会光栅化（`label_cache` 之类后台线程只解码图片、不建 face），所以
//! 线程局部就是"整个进程一张画布"。
//!
//! 画布**只在启动时定一次**（设计 D2）：face 纹理都是按画布尺寸光栅化的，
//! 运行期换画布会让所有缓存失效。窗口可以随便拉伸，画布不动。

use std::cell::Cell;

pub use slot_gfx::{Canvas, Class};

thread_local! {
    /// 默认就是基线画布：没接线之前（以及纯 UI 单测里）行为与 v1.1.34 相同。
    static CANVAS: Cell<Canvas> = const { Cell::new(Canvas::WIDE) };
}

/// 当前线程的画布。
pub fn canvas() -> Canvas {
    CANVAS.with(|c| c.get())
}

/// 画布宽（像素）。等价于旧常量 `out_w()`。
pub fn out_w() -> u32 {
    canvas().w()
}

/// 画布高（像素）。等价于旧常量 `out_h()`。
pub fn out_h() -> u32 {
    canvas().h()
}

/// 设定当前线程的画布。设备/宿主在启动时调用一次；测试请用 [`with_canvas`]。
pub fn set_canvas(canvas: Canvas) {
    CANVAS.with(|c| c.set(canvas));
}

/// 在这张画布上跑一段，结束后恢复（测试用）。闭包 panic 也会恢复。
pub fn with_canvas<R>(canvas: Canvas, f: impl FnOnce() -> R) -> R {
    struct Restore(Canvas);
    impl Drop for Restore {
        fn drop(&mut self) {
            set_canvas(self.0);
        }
    }

    let previous = self::canvas();
    set_canvas(canvas);
    let _restore = Restore(previous);
    f()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_canvas_is_the_wide_baseline() {
        assert_eq!(canvas(), Canvas::WIDE);
        assert_eq!((out_w(), out_h()), (720, 480));
    }

    #[test]
    fn with_canvas_restores_the_previous_canvas_even_on_panic() {
        let seen = std::panic::catch_unwind(|| {
            with_canvas(Canvas::SQUARE, || {
                assert_eq!((out_w(), out_h()), (720, 720));
                panic!("boom");
            })
        });
        assert!(seen.is_err());
        assert_eq!(canvas(), Canvas::WIDE);
    }

    #[test]
    fn two_threads_can_hold_different_canvases() {
        let square = std::thread::spawn(|| {
            set_canvas(Canvas::SQUARE);
            (out_w(), out_h())
        });
        let standard = std::thread::spawn(|| {
            set_canvas(Canvas::STANDARD);
            (out_w(), out_h())
        });
        assert_eq!(square.join().unwrap(), (720, 720));
        assert_eq!(standard.join().unwrap(), (640, 480));
        assert_eq!(canvas(), Canvas::WIDE, "another thread leaked its canvas");
    }
}
