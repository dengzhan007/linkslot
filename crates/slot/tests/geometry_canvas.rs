//! 游戏画面在新画幅上的默认策略（设计 §6.4 / D6 / D6-1）。
//!
//! 这里钉住的是"决策"，像素表本身由 `slot-gfx` 的 `system` 单测保证：
//! - **720×480 是唯一的历史基线**（方案 B）：GBA 不因 Stretch 而改路；
//!   GB/GBC 的全屏（Stretch）保持 10:9 铺满高度（左右黑边，5341c49）；
//! - 其余面板——640×480、720×720，以及**同比例但更大的 3:2（960×640 等）**——
//!   默认铺满保比；
//! - GB/GBC 在新画幅上按"裁剪后的画面"算目标矩形。
//!
//! 历史：v1.2.0 时按 `Class::Wide` 判定，于是 960×640 这种新 3:2 面板会跟着
//! 720×480 走整数倍，四边留黑。方案 B 之后判定改成"是不是 720×480"。

mod common;

use slot::app::App;
use slot::video_mode::{video_mode_for_on, VideoMode};
use slot_gfx::{Canvas, Class};
use slot_store::Platform;

/// 同比例、比 720×480 大的 3:2 面板。
const NEW_WIDE: Canvas = Canvas::new(960, 640, Class::Wide);

#[test]
fn the_wide_canvas_keeps_the_legacy_picture_rules() {
    slot_ui::with_canvas(Canvas::WIDE, || {
        let d = common::tmp_root_with_carts(&[]);
        let mut app = App::boot(d.path());
        // GBA keeps the v1.1.34 integer behaviour on the Wide baseline.
        app.set_platform(Platform::Gba);
        app.set_video_mode(VideoMode::Stretch);
        assert!(
            !app.picture_fit(),
            "GBA must keep its old stretch behaviour on 720×480"
        );
        assert!(!app.picture_from_picture(), "GBA on Wide");
        // GB/GBC's full-screen keeps the 10:9 picture and fills the height,
        // so they do take the fill path on the Wide baseline too.
        for platform in [Platform::Gb, Platform::Gbc] {
            app.set_platform(platform);
            app.set_video_mode(VideoMode::Stretch);
            assert!(
                app.picture_fit(),
                "{platform:?} full-screen should fill on 720×480"
            );
            assert!(
                app.picture_from_picture(),
                "{platform:?} should fill from the cropped picture"
            );
        }
    });
}

#[test]
fn a_bigger_3_by_2_panel_uses_the_new_rules() {
    // 方案 B：960×640 这类新 3:2 面板不再继承 720×480 的整数倍老路。
    slot_ui::with_canvas(NEW_WIDE, || {
        let d = common::tmp_root_with_carts(&[]);
        let mut app = App::boot(d.path());
        for platform in [
            Platform::Gba,
            Platform::Gb,
            Platform::Gbc,
            Platform::Fc,
            Platform::Sfc,
            Platform::Md,
        ] {
            app.set_platform(platform);
            let mode = VideoMode::default_for(NEW_WIDE);
            assert_eq!(
                mode,
                VideoMode::Stretch,
                "a new 3:2 panel should default to fill"
            );
            app.set_video_mode(mode);
            assert!(app.picture_fit(), "{platform:?} did not fill on 960×640");
        }
        // GB/GBC 按裁剪后的 160×144 算目标矩形，FC/SFC/MD 按 4:3 铺满。
        for platform in [Platform::Gb, Platform::Gbc] {
            app.set_platform(platform);
            assert!(app.picture_from_picture(), "{platform:?} on 960×640");
        }
        for platform in [Platform::Fc, Platform::Sfc, Platform::Md] {
            app.set_platform(platform);
            assert_eq!(
                app.picture_aspect(),
                Some(4.0 / 3.0),
                "{platform:?} should fill 4:3 on a new 3:2 panel"
            );
        }
    });
}

#[test]
fn the_new_canvases_fill_by_default() {
    for canvas in [Canvas::STANDARD, Canvas::SQUARE] {
        slot_ui::with_canvas(canvas, || {
            let d = common::tmp_root_with_carts(&[]);
            let mut app = App::boot(d.path());
            for platform in [
                Platform::Gba,
                Platform::Gb,
                Platform::Gbc,
                Platform::Fc,
                Platform::Sfc,
                Platform::Md,
            ] {
                app.set_platform(platform);
                app.set_video_mode(VideoMode::default_for(canvas));
                assert!(app.picture_fit(), "{platform:?} did not fill on {canvas}");
            }
        });
    }
}

#[test]
fn only_the_handhelds_need_the_cropped_picture_rect() {
    for canvas in [Canvas::STANDARD, Canvas::SQUARE] {
        slot_ui::with_canvas(canvas, || {
            let d = common::tmp_root_with_carts(&[]);
            let mut app = App::boot(d.path());
            for platform in [Platform::Gb, Platform::Gbc] {
                app.set_platform(platform);
                app.set_video_mode(VideoMode::Stretch);
                assert!(
                    app.picture_from_picture(),
                    "{platform:?} must size its rect from the 160×144 picture"
                );
                // "原始比例"仍走整数倍，不裁边。
                app.set_video_mode(VideoMode::Actual);
                assert!(!app.picture_from_picture());
                assert!(!app.picture_fit(), "{platform:?} actual mode");
            }
            for platform in [Platform::Gba, Platform::Fc, Platform::Sfc, Platform::Md] {
                app.set_platform(platform);
                app.set_video_mode(VideoMode::Stretch);
                assert!(
                    !app.picture_from_picture(),
                    "{platform:?} fills its frame, no crop to compensate"
                );
            }
        });
    }
}

#[test]
fn a_card_without_a_video_mode_record_follows_the_canvas_default() {
    let d = common::tmp_root_with_carts(&[]);
    for (canvas, want) in [
        (Canvas::WIDE, VideoMode::Actual),
        (Canvas::STANDARD, VideoMode::Stretch),
        (Canvas::SQUARE, VideoMode::Stretch),
        // 方案 B：同比例但更大的 3:2 面板按新画幅处理。
        (
            Canvas::new(960, 640, Class::Wide),
            VideoMode::Stretch,
        ),
    ] {
        assert_eq!(video_mode_for_on(d.path(), "NoSuchStem", canvas), want);
    }
}

#[test]
fn the_console_aspect_setting_only_changes_the_new_canvases() {
    // Web 设置「4:3 / 8:7」：默认那张卡还是 4:3 铺满；选 8:7 后 FC/SFC 按源像素
    // 比例（256×224 = 8:7 → 640×480 上 549×480），Wide 和 GB/GBA 一律不受影响。
    use slot::picture_aspect::ConsoleAspect;
    for canvas in [Canvas::STANDARD, Canvas::SQUARE] {
        slot_ui::with_canvas(canvas, || {
            let d = common::tmp_root_with_carts(&[]);
            let mut app = App::boot(d.path());
            app.set_platform(Platform::Fc);
            app.set_video_mode(VideoMode::Stretch);
            app.set_console_aspect(ConsoleAspect::Crt);
            assert_eq!(app.picture_aspect(), Some(4.0 / 3.0), "crt default on {canvas}");
            app.set_console_aspect(ConsoleAspect::Pixel);
            assert_eq!(app.picture_aspect(), None, "8:7 falls back to 256×224");
            // 其他机种本来就不按 4:3 铺，设置不影响它们。
            app.set_platform(Platform::Gba);
            assert_eq!(app.picture_aspect(), None);
        });
    }
    // 720×480 的 Wide 永远不看这个设置。
    slot_ui::with_canvas(Canvas::WIDE, || {
        let d = common::tmp_root_with_carts(&[]);
        let mut app = App::boot(d.path());
        app.set_platform(Platform::Fc);
        app.set_video_mode(VideoMode::Stretch);
        for aspect in [ConsoleAspect::Crt, ConsoleAspect::Pixel] {
            app.set_console_aspect(aspect);
            assert_eq!(app.picture_aspect(), None, "Wide ignores the setting");
        }
    });
}

#[test]
fn the_picture_table_matches_the_design() {
    // 设计 §6.4 的像素表：宽、高按画布算，比例保持。
    let cases = [
        (Canvas::STANDARD, (160u32, 144u32), (533.0, 480.0)),
        (Canvas::STANDARD, (256, 224), (549.0, 480.0)),
        (Canvas::STANDARD, (320, 224), (640.0, 448.0)),
        (Canvas::SQUARE, (160, 144), (720.0, 648.0)),
        (Canvas::SQUARE, (256, 224), (720.0, 630.0)),
        (Canvas::SQUARE, (320, 224), (720.0, 504.0)),
        (Canvas::SQUARE, (240, 160), (720.0, 480.0)),
    ];
    for (canvas, (w, h), want) in cases {
        let (_, _, rw, rh) = slot_gfx::base_rect_fit(canvas, w, h);
        assert_eq!(
            (rw.round(), rh.round()),
            want,
            "{w}×{h} on {canvas} is not the designed rect"
        );
    }
    // GBA 在 4:3 上铺满宽度，交给 3:2 的黑边在上下。
    let (_, y, w, h) = slot_gfx::base_rect_fit(Canvas::STANDARD, 240, 160);
    assert_eq!((w.round(), h.round()), (640.0, 427.0));
    assert!((y - 26.5).abs() < 1.0);
}

#[test]
fn an_arcade_picture_is_never_cropped() {
    // 街机 / NeoGeo 的画布就是游戏画面；`picture()` 是 PCB 贴纸尺寸，拿它裁
    // UV 会把顶上那行血条和两侧一起切掉。Wide 以前默认 Actual，整幅直通，
    // 所以这个问题只在 640×480 / 720×720 的默认 Stretch 上露出来。
    for canvas in [Canvas::WIDE, Canvas::STANDARD, Canvas::SQUARE] {
        slot_ui::with_canvas(canvas, || {
            let d = common::tmp_root_with_carts(&[]);
            let mut app = App::boot(d.path());
            for platform in [Platform::Arcade, Platform::Neogeo] {
                app.set_platform(platform);
                for mode in [VideoMode::Actual, VideoMode::Stretch] {
                    app.set_video_mode(mode);
                    assert_eq!(
                        app.source_rect(),
                        [0.0, 0.0, 1.0, 1.0],
                        "{platform:?} in {mode:?} on {canvas} was cropped"
                    );
                }
            }
        });
    }
}

#[test]
fn an_arcade_board_loses_its_padded_margin_but_not_its_picture() {
    // wrapper 把核心帧居中塞进机种画布：512×256 的柜子画布装 320×224 的板子，
    // 四周都补黑。铺屏要裁掉补边（否则压进 4:3 会变窄），但不能碰画面本身
    // （否则顶上的 HUD 就没了）。
    const FW: f32 = 512.0;
    const FH: f32 = 256.0;
    for canvas in [Canvas::WIDE, Canvas::STANDARD, Canvas::SQUARE] {
        slot_ui::with_canvas(canvas, || {
            let d = common::tmp_root_with_carts(&[]);
            let mut app = App::boot(d.path());
            app.set_platform(Platform::Arcade);
            app.set_core_picture(Some((320, 224)));
            assert_eq!(
                app.source_rect(),
                [96.0 / FW, 16.0 / FH, 320.0 / FW, 224.0 / FH],
                "a 320-wide board on {canvas} keeps its margins"
            );
            // A board that is shorter as well: both axes lose their margin.
            app.set_core_picture(Some((256, 192)));
            assert_eq!(app.source_rect(), [128.0 / FW, 32.0 / FH, 256.0 / FW, 192.0 / FH]);
            // 三国战记那类 448×224 的 PGM 板子：画布必须装得下它，右边不能被切。
            app.set_core_picture(Some((448, 224)));
            assert_eq!(
                app.source_rect(),
                [32.0 / FW, 16.0 / FH, 448.0 / FW, 224.0 / FH],
                "the 448-wide board must keep its full width"
            );
            // A board that fills the canvas: nothing to crop.
            app.set_core_picture(Some((512, 256)));
            assert_eq!(app.source_rect(), [0.0, 0.0, 1.0, 1.0]);
            // No frame yet: draw the whole canvas rather than guessing.
            app.set_core_picture(None);
            assert_eq!(app.source_rect(), [0.0, 0.0, 1.0, 1.0]);
            // NeoGeo's canvas is already its board size.
            app.set_platform(Platform::Neogeo);
            app.set_core_picture(Some((320, 224)));
            assert_eq!(app.source_rect(), [0.0, 0.0, 1.0, 1.0]);
        });
    }
}

#[test]
fn the_wide_pixels_are_unchanged() {
    // 720×480 的整数倍表（README §2.2）不许动。
    let cases = [
        ((240u32, 160u32), (720.0, 480.0)),
        ((256, 224), (512.0, 448.0)),
        ((320, 224), (640.0, 448.0)),
    ];
    for ((w, h), want) in cases {
        let (_, _, rw, rh) = slot_gfx::base_rect(Canvas::WIDE, w, h);
        assert_eq!((rw, rh), want);
    }
}

/// ONS 核心在 1024×768 的补边画布里上报真实画面（640×480、800×600、
/// 793×446、798×449、960×640…）。前端必须按裁剪后的画面等比适配：
/// 4:3 的老游戏保持原样，宽屏/3:2 的视觉小说不能被拉成 4:3。
#[test]
fn ons_fits_its_reported_picture_without_stretching() {
    let canvases = [
        Canvas::WIDE,
        Canvas::STANDARD,
        Canvas::SQUARE,
        NEW_WIDE,
    ];
    for canvas in canvases {
        slot_ui::with_canvas(canvas, || {
            let d = common::tmp_root_with_carts(&[]);
            let mut app = App::boot(d.path());
            app.set_platform(Platform::Ons);
            app.set_video_mode(VideoMode::Stretch);
            assert!(app.picture_fit(), "{canvas}: ONS must fit its picture");
            assert!(
                app.picture_from_picture(),
                "{canvas}: ONS must size its target from the cropped picture"
            );
            for (w, h) in [
                (640, 480),
                (800, 600),
                (793, 446),
                (798, 449),
                (960, 640),
            ] {
                app.set_core_picture(Some((w, h)));
                let [sx, sy, sw, sh] = app.source_rect();
                let (fw, fh) = app.frame_size();
                assert_eq!((fw, fh), (1024, 768), "ONS padded frame");
                let cw = (sw * fw as f32).round() as u32;
                let ch = (sh * fh as f32).round() as u32;
                assert_eq!((cw, ch), (w, h), "{canvas}: crop is not the picture");
                // Crop is centred in the padded 1024×768 frame.
                assert!((sx - (fw - w) as f32 / 2.0 / fw as f32).abs() < 0.01);
                assert!((sy - (fh - h) as f32 / 2.0 / fh as f32).abs() < 0.01);

                // The compositor computes fit_w/fit_h from source_rect when
                // fit_from_picture is on, then fits that box into the canvas.
                let (_, _, dw, dh) = slot_gfx::screen_rect_fit(canvas, cw, ch, 1.0);
                let want = w as f32 / h as f32;
                assert!(
                    (dw / dh - want).abs() < 0.01,
                    "{canvas}: {w}x{h} displayed as {dw}x{dh}, want aspect {want}"
                );
                let fills_one_axis = dw >= canvas.w() as f32 - 0.5
                    || dh >= canvas.h() as f32 - 0.5;
                assert!(
                    fills_one_axis,
                    "{canvas}: {w}x{h} picture {dw}x{dh} leaves bars on both axes"
                );
            }
        });
    }
}
