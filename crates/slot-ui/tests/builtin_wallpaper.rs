//! 内置展柜壁纸：三画幅都要满屏不透明，板沿始终落在卡带脚线下方。
//!
//! 出图（开发用，默认不写文件）：
//! `SLOT_RENDER_DIR=tmp/render cargo test -p slot-ui --test builtin_wallpaper`

use std::path::Path;

use slot_gfx::Canvas;
use slot_ui::{cabinet_wallpaper_face, cart_line, with_canvas, UndoFace, CART_H};

/// 一行的平均亮度（0..255）。
fn row_lum(face: &UndoFace, y: u32) -> f32 {
    let at = (y * face.w * 4) as usize;
    let row = &face.rgba[at..at + (face.w * 4) as usize];
    let sum: u64 = row
        .chunks(4)
        .map(|px| px[0] as u64 + px[1] as u64 + px[2] as u64)
        .sum();
    sum as f32 / (face.w as f32 * 3.0)
}

/// 板沿：脚线附近相邻两行亮度跳变最大的那一行（墙面 → 暖色板面）。
fn board_edge(face: &UndoFace, foot: f32) -> u32 {
    let from = (foot - 40.0).max(1.0) as u32;
    let to = ((foot + 60.0) as u32).min(face.h - 1);
    let mut best = (0u32, f32::MIN);
    for y in from..=to {
        let jump = row_lum(face, y) - row_lum(face, y - 1);
        if jump > best.1 {
            best = (y, jump);
        }
    }
    best.0
}

fn dump(name: &str, face: &UndoFace) {
    let Ok(dir) = std::env::var("SLOT_RENDER_DIR") else {
        return;
    };
    let dir = Path::new(&dir);
    std::fs::create_dir_all(dir).expect("create render dir");
    let path = dir.join(format!("{name}.png"));
    let file = std::fs::File::create(&path).expect("create png");
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), face.w, face.h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .expect("png header")
        .write_image_data(&face.rgba)
        .expect("png data");
    eprintln!("wrote {}", path.display());
}

#[test]
fn every_canvas_gets_an_opaque_builtin_wallpaper() {
    for canvas in Canvas::ALL {
        with_canvas(canvas, || {
            let face = cabinet_wallpaper_face();
            assert_eq!((face.w, face.h), (canvas.w(), canvas.h()), "{canvas}");
            assert_eq!(face.rgba.len(), (canvas.w() * canvas.h() * 4) as usize);
            assert!(
                face.rgba.chunks(4).all(|px| px[3] == 255),
                "{canvas} 的内置壁纸有透明像素"
            );
            // 照片的墙比纯色地板（#202024，亮度 33）亮得多，这条守住"真的解出图了"。
            assert!(
                row_lum(&face, canvas.h() / 10) > 80.0,
                "{canvas} 的画面像纯色地板而不是墙"
            );
            dump(
                &format!("cabinet_wallpaper_{}x{}", canvas.w(), canvas.h()),
                &face,
            );
        });
    }
}

#[test]
fn the_board_edge_stays_under_the_cartridge_foot() {
    for canvas in Canvas::ALL {
        with_canvas(canvas, || {
            let face = cabinet_wallpaper_face();
            let foot = cart_line(CART_H as f32);
            let edge = board_edge(&face, foot);
            assert!(
                (edge as f32 - (foot + 17.0)).abs() <= 2.0,
                "{canvas}: 板沿落在 {edge}，应该在脚线 {foot} 下方 17 px"
            );
        });
    }
}

#[test]
fn the_board_stays_warm_below_its_edge() {
    for canvas in Canvas::ALL {
        with_canvas(canvas, || {
            let face = cabinet_wallpaper_face();
            let foot = cart_line(CART_H as f32);
            let y = ((foot + 40.0) as u32).min(face.h - 1);
            let at = (y * face.w * 4) as usize;
            let row = &face.rgba[at..at + (face.w * 4) as usize];
            let r: u64 = row.chunks(4).map(|px| px[0] as u64).sum();
            let b: u64 = row.chunks(4).map(|px| px[2] as u64).sum();
            assert!(r > b, "{canvas} 的板面不暖（r={r} b={b}）");
        });
    }
}

/// 720×480 是基线：两条带都 1:1 映射，出厂图应该逐像素不变。
#[test]
fn the_baseline_frame_is_reproduced_one_to_one() {
    with_canvas(Canvas::WIDE, || {
        let face = cabinet_wallpaper_face();
        for (y, expected) in [(92, 160.0), (360, 180.0), (400, 106.0)] {
            let got = row_lum(&face, y);
            assert!(
                (got - expected).abs() < 6.0,
                "第 {y} 行亮度 {got:.1}，原图是 {expected:.1}：基线被缩放过了"
            );
        }
    });
}
