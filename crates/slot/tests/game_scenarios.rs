//! 24 场景 PC 验证：3 种画幅 × 8 个机种的游戏画面。
//!
//! 走的是真机同一条链路：`App::frame_size` / `source_rect` / `picture_rec` /
//! `picture_fit` / `picture_aspect` / `arcade_game_rect_for` 全部来自 `App`，
//! 落点用合成器的 `screen_rect*`；只有"把画出来的东西贴进 PNG"是这里补的。
//!
//! 用法（默认只断言、不写文件）：
//! `$env:SLOT_RENDER_DIR='tmp/scenes'; cargo test -p slot --test game_scenarios -- --nocapture`
//!
//! 每张图 = 整块画布：黑底 + 游戏画面（测试图：边框、四角色块、16px 网格、
//! 中心十字、渐变）。边框能看出裁切，网格能看出拉伸。

use std::path::PathBuf;

use slot::app::App;
use slot::video_mode::VideoMode;
use slot_gfx::{Canvas, Class};
use slot_model::Platform;
use slot_store::Cart;

/// 三种"新屏幕"（每比例一块，C2 之后才拿得到原生排版）。
fn canvases() -> [Canvas; 3] {
    [
        Canvas::new(960, 640, Class::Wide),
        Canvas::new(1024, 768, Class::Standard),
        Canvas::new(1024, 1024, Class::Square),
    ]
}

/// 8 个机种，以及核心真正交出来的那一帧（`core_picture` 的口径）。
///
/// 街机侧取 PGM 的 448×224（三国战记那种），NeoGeo 是 320×224；主机侧就是
/// `Platform::frame()`，这里显式写出来是为了让测试自己说明"画的是什么"。
fn platforms() -> Vec<(Platform, (u32, u32))> {
    vec![
        (Platform::Gba, (240, 160)),
        (Platform::Gb, (160, 144)),
        (Platform::Gbc, (160, 144)),
        (Platform::Fc, (256, 224)),
        (Platform::Sfc, (256, 224)),
        (Platform::Md, (320, 224)),
        (Platform::Arcade, (448, 224)),
        (Platform::Neogeo, (320, 224)),
    ]
}

fn cart(platform: Platform) -> Cart {
    Cart {
        platform,
        stem: "demo".to_string(),
        rom: PathBuf::from("Games/demo.zip"),
        label: None,
        title: "DEMO".to_string(),
        code: String::new(),
        shell: None,
        model: Default::default(),
        front: None,
    }
}

fn app_for(platform: Platform, canvas: Canvas, core: (u32, u32)) -> App {
    let mut app = App::new(vec![cart(platform)]);
    app.set_platform(platform);
    // 卡上没有 video_mode.txt 时的默认值（Wide → Actual，新画幅 → Stretch）。
    app.set_video_mode(VideoMode::default_for(canvas.class()));
    if matches!(platform, Platform::Arcade | Platform::Neogeo) {
        app.set_core_picture(Some(core));
    }
    app
}

/// 合成器要的那组参数：目标矩形（画布像素、左上角原点）与源裁切。
struct Scene {
    dest: (f32, f32, f32, f32),
    src: [f32; 4],
    /// 核心纹理的尺寸（= `App::frame_size()`，也就是机种画布）。
    tex: (u32, u32),
    /// 核心真正交出来的帧（贴在纹理里、居中）。
    core: (u32, u32),
}

fn scene(app: &App, canvas: Canvas, core: (u32, u32)) -> Scene {
    let (fw, fh) = app.frame_size();
    let src = app.source_rect();
    let (fit_w, fit_h) = if app.picture_from_picture() {
        (
            (src[2] * fw as f32).round().max(1.0) as u32,
            (src[3] * fh as f32).round().max(1.0) as u32,
        )
    } else {
        (fw, fh)
    };
    // 街机的目标矩形由 `arcade_game_rect` 给出（横向板子时就是这条纯几何函数）。
    let dest = if matches!(app.platform(), Platform::Arcade | Platform::Neogeo) {
        let r = slot::app::arcade_game_rect_for(canvas.w() as f32, canvas.h() as f32);
        (r[0], r[1], r[2], r[3])
    } else if app.picture_fit() {
        match app.picture_aspect() {
            Some(aspect) => slot_gfx::screen_rect_aspect(canvas, aspect, 1.0),
            None => slot_gfx::screen_rect_fit(canvas, fit_w, fit_h, 1.0),
        }
    } else {
        slot_gfx::screen_rect_integer(canvas, fw, fh, 1.0)
    };
    Scene { dest, src, tex: (fw, fh), core }
}

/// 游戏画面的测试图：白边 + 四角色块 + 16px 网格 + 中心十字 + 横向渐变。
fn pattern(w: u32, h: u32) -> Vec<u8> {
    let mut px = vec![0u8; (w * h * 4) as usize];
    let corner = [(255, 64, 64), (64, 255, 64), (64, 64, 255), (255, 224, 64)];
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let edge = x < 2 || y < 2 || x + 2 >= w || y + 2 >= h;
            let grid = x % 16 == 0 || y % 16 == 0;
            let cross = (x as i64 - w as i64 / 2).abs() <= 1 || (y as i64 - h as i64 / 2).abs() <= 1;
            // 16×16 的四角色块，方便看出"某一侧被切掉了多少"。
            let block = 24;
            let quadrant = (x < block || x + block >= w) && (y < block || y + block >= h);
            let c = if edge || quadrant {
                let which = (if y < h / 2 { 0 } else { 2 }) + (if x < w / 2 { 0 } else { 1 });
                let (r, g, b) = corner[which];
                [r, g, b]
            } else if cross {
                [255, 255, 255]
            } else if grid {
                [96, 96, 96]
            } else {
                let t = (x as f32 / w as f32 * 255.0) as u8;
                [t, 40, 255 - t]
            };
            px[i] = c[0];
            px[i + 1] = c[1];
            px[i + 2] = c[2];
            px[i + 3] = 255;
        }
    }
    px
}

fn write_png(path: &PathBuf, w: u32, h: u32, rgba: &[u8]) {
    let file = std::fs::File::create(path).expect("create png");
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .expect("png header")
        .write_image_data(rgba)
        .expect("png data");
}

/// 把核心帧按 wrapper 的位置画进**机种画布**（居中），再按 `src` 裁、
/// 按 `dest` 铺到屏幕画布上——和 `video_refresh` + `GameLayer::draw_source` 一致。
fn compose(canvas: Canvas, scene: &Scene) -> Vec<u8> {
    let (cw, ch) = (canvas.w(), canvas.h());
    let (tw, th) = scene.tex;
    let mut out = vec![0u8; (cw * ch * 4) as usize];

    // 1) wrapper：核心帧居中放进机种画布（尺寸取 scene.core 在画布内的部分）。
    let core_w = scene.core.0.min(tw);
    let core_h = scene.core.1.min(th);
    let ox = (tw - core_w) / 2;
    let oy = (th - core_h) / 2;
    let game = pattern(core_w, core_h);
    for y in 0..core_h {
        for x in 0..core_w {
            let s = ((y * core_w + x) * 4) as usize;
            let d = (((y + oy) * tw + (x + ox)) * 4) as usize;
            out[d..d + 4].copy_from_slice(&game[s..s + 4]);
        }
    }

    // 2) 源裁切（UV → 机种画布像素）。
    let sx = (scene.src[0] * tw as f32).round() as i64;
    let sy = (scene.src[1] * th as f32).round() as i64;
    let sw = (scene.src[2] * tw as f32).round() as i64;
    let sh = (scene.src[3] * th as f32).round() as i64;

    // 3) 目标矩形（GL 的 y 从底边数，这里换成左上角原点）。
    let (dx, dy, dw, dh) = scene.dest;
    let top = ch as f32 - (dy + dh);

    let mut dst = vec![0u8; (cw * ch * 4) as usize];
    // 黑底，不透明（alpha 0 的 PNG 在查看器里会显示成白色）。
    for px in dst.chunks_exact_mut(4) {
        px[3] = 255;
    }
    let (dw, dh) = (dw.max(1.0), dh.max(1.0));
    for y in 0..dh.ceil() as i64 {
        for x in 0..dw.ceil() as i64 {
            let tx = dx + x as f32;
            let ty = top + y as f32;
            if tx < 0.0 || ty < 0.0 || tx >= cw as f32 || ty >= ch as f32 {
                continue;
            }
            let u = sx + (x as f32 / dw * sw as f32) as i64;
            let v = sy + (y as f32 / dh * sh as f32) as i64;
            if u < 0 || v < 0 || u >= tw as i64 || v >= th as i64 {
                continue;
            }
            let s = ((v as u32 * tw + u as u32) * 4) as usize;
            let d = (((ty as u32) * cw + tx as u32) * 4) as usize;
            dst[d..d + 4].copy_from_slice(&out[s..s + 4]);
        }
    }
    // 目标矩形画一条 1px 白框，方便数黑边宽度。
    let rect = (dx as i64, top as i64, dw as i64, dh as i64);
    for (x, y) in border_pixels(rect) {
        if x >= 0 && y >= 0 && (x as u32) < cw && (y as u32) < ch {
            let d = ((y as u32 * cw + x as u32) * 4) as usize;
            dst[d..d + 3].copy_from_slice(&[255, 255, 0]);
            dst[d + 3] = 255;
        }
    }
    dst
}

fn border_pixels((x, y, w, h): (i64, i64, i64, i64)) -> Vec<(i64, i64)> {
    let mut out = Vec::new();
    for i in 0..w {
        out.push((x + i, y));
        out.push((x + i, y + h - 1));
    }
    for j in 0..h {
        out.push((x, y + j));
        out.push((x + w - 1, y + j));
    }
    out
}

#[test]
fn all_twenty_four_scenes() {
    let dir = std::env::var("SLOT_RENDER_DIR").ok().map(PathBuf::from);
    if let Some(dir) = &dir {
        std::fs::create_dir_all(dir).expect("render dir");
    }
    let mut rows = Vec::new();
    for canvas in canvases() {
        slot_ui::set_canvas(canvas);
        for (platform, core) in platforms() {
            let app = app_for(platform, canvas, core);
            let scene = scene(&app, canvas, core);
            let (dx, dy, dw, dh) = scene.dest;
            let px = compose(canvas, &scene);
            let name = format!(
                "{:?}_{}x{}.png",
                platform,
                canvas.w(),
                canvas.h()
            );
            if let Some(dir) = &dir {
                write_png(&dir.join(&name), canvas.w(), canvas.h(), &px);
            }
            let bars =
                (canvas.w() as f32 - dw, canvas.h() as f32 - dh);
            rows.push(format!(
                "{:?} {:>9} dest {:>6.1},{:>6.1} {:>6.0}x{:>6.0}  src {:.3},{:.3} {:.3}x{:.3}  黑边 {:.0}x{:.0}",
                platform,
                format!("{}x{}", canvas.w(), canvas.h()),
                dx,
                dy,
                dw,
                dh,
                scene.src[0],
                scene.src[1],
                scene.src[2],
                scene.src[3],
                bars.0,
                bars.1
            ));
        }
    }
    for row in &rows {
        eprintln!("{row}");
    }
    assert_eq!(rows.len(), 24, "应当正好 24 个场景");
}
