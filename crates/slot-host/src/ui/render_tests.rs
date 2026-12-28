use super::*;
use crate::ui::render::{RenderContext, HEIGHT, WIDTH};
use rusqlite::Connection;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

static NEXT_TEMP: AtomicU32 = AtomicU32::new(0);

struct TempRoot(PathBuf);
impl TempRoot {
    fn new(tag: &str) -> Self {
        let n = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "linkdock-ui-render-{}-{tag}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        #[cfg(not(feature = "embedded-font"))]
        {
            let font = path.join("System/linkSlot/assets/fonts/SlotHost-UI.ttf");
            fs::create_dir_all(font.parent().unwrap()).unwrap();
            fs::write(
                &font,
                include_bytes!("../../assets/SlotSimplifiedChinese-ui.ttf"),
            )
            .unwrap();
        }
        TempRoot(path)
    }
}
impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_png(path: &std::path::Path, size: u32, seed: u8) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            rgba.extend_from_slice(&[
                (x * 255 / size) as u8 ^ seed,
                (y * 255 / size) as u8,
                140,
                255,
            ]);
        }
    }
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, size, size);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().unwrap();
        w.write_image_data(&rgba).unwrap();
    }
    fs::write(path, out).unwrap();
}

fn make_library(root: &std::path::Path, empty: bool) {
    let db = library::database_path(root);
    fs::create_dir_all(db.parent().unwrap()).unwrap();
    let conn = Connection::open(&db).unwrap();
    conn.execute_batch(
        "CREATE TABLE carts (rom TEXT, platform TEXT, stem TEXT, title TEXT, cover TEXT);",
    )
    .unwrap();
    if !empty {
        write_png(&root.join("Labels/GBA/ct.png"), 64, 10);
        write_png(&root.join("Labels/GBA/aladdin.png"), 48, 70);
        conn.execute(
            "INSERT INTO carts VALUES ('Roms/GBA/CT.gba','GBA','ct','CT特种部队1','Labels/GBA/ct.png')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO carts VALUES ('Roms/GBA/Aladdin.gba','GBA','aladdin','阿拉丁','Labels/GBA/aladdin.png')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO carts VALUES ('Roms/GBA/NoCover.gba','GBA','nocover','没有封面的游戏',NULL)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO carts VALUES ('Roms/FC/Mario.nes','FC','mario','超级马里奥',NULL)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO carts VALUES ('Roms/Arcade/sf2.zip','Arcade','sf2','街头霸王 II',NULL)",
            [],
        )
        .unwrap();
    }
}

fn install_core(root: &std::path::Path, id: &str) {
    library::install_core_artifact(root, id);
}

fn ctx(now: u64) -> RenderContext<'static> {
    RenderContext {
        now_secs: now,
        target: "rgsp",
        external_power: true,
        output_height: 1080,
        input_connected: true,
    }
}

fn avg_luma(rgba: &[u8]) -> f64 {
    rgba.chunks_exact(4)
        .map(|p| 0.2126 * f64::from(p[0]) + 0.7152 * f64::from(p[1]) + 0.0722 * f64::from(p[2]))
        .sum::<f64>()
        / (rgba.len() / 4) as f64
}

fn write_rgba_png(path: &std::path::Path, width: u32, height: u32, rgba: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, width, height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().unwrap();
        w.write_image_data(rgba).unwrap();
    }
    fs::write(path, out).unwrap();
}

#[test]
fn detail_page_renders_rich_and_empty_frames_with_embedded_font() {
    let tmp = TempRoot::new("detail-frame");
    make_library(&tmp.0, false);
    let info = tmp.0.join("Info/GBA");
    fs::create_dir_all(&info).unwrap();
    let intro = "经典 GBA 战术动作名作，以特种小分队为主角，在多个战区执行潜入、爆破和救援任务。\n\
                 本作操作扎实、关卡紧凑，支持随时切换武器，是掌机时代最受欢迎的军事题材动作游戏之一。\n\
                 主机模式下聚齐了大封面、即时存档与视频简介，进入游戏前就能快速了解作品并选择本次启动方式，\
                 继续上次进度或重新开始一段完整的冒险旅程。";
    fs::write(info.join("ct.txt"), intro).unwrap();
    let resume = tmp.0.join("States/GBA/mgba/ct");
    fs::create_dir_all(&resume).unwrap();
    fs::write(resume.join("resume.state"), b"fake-state").unwrap();

    let mut s = HostSession::load_with_resolution(&tmp.0, HostResolution::P1080).unwrap();
    let library_frame = s.render(&ctx(1_700_000_000));
    assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
    assert!(s.detail_open());

    // Still no video path (only intro + resume exist): X is a no-op and the
    // video card shows the dashed empty state.
    assert_eq!(s.handle_button(Button::Search), UiEffect::None);
    let no_video = s.render(&ctx(1_700_000_000));
    assert_eq!(no_video.len(), 1920 * 1080 * 4);
    assert_ne!(no_video, library_frame);

    // Add a clip file and feed a synthetic first frame to the detail state.
    fs::write(info.join("ct.mp4"), b"placeholder").unwrap();
    drop(s);
    let mut s = HostSession::load_with_resolution(&tmp.0, HostResolution::P1080).unwrap();
    assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
    assert_eq!(s.handle_button(Button::Search), UiEffect::Redraw);
    let (fw, fh) = (640u32, 360u32);
    let mut frame = Vec::with_capacity((fw * fh * 4) as usize);
    for y in 0..fh {
        for x in 0..fw {
            let sky = y < fh / 2;
            let r = if sky { 38 + (y * 80 / fh) as u8 } else { 44 };
            let g = if sky { 46 + (x * 60 / fw) as u8 } else { 84 + (y as u8 / 4) };
            let b = if sky { 70 + (y * 100 / fh) as u8 } else { 52 };
            frame.extend_from_slice(&[r, g, b, 255]);
        }
    }
    s.set_detail_video_frame(frame, fw, fh);
    s.set_detail_video_progress(2_200, 8_800);
    let rich = s.render(&ctx(1_700_000_000));
    assert_eq!(rich.len(), 1920 * 1080 * 4);
    assert_ne!(rich, no_video);
    assert!(avg_luma(&rich) > 5.0);

    // Paused/playing frames are visually distinct, and X playback state is reflected.
    s.handle_button(Button::Search); // pause
    let paused = s.render(&ctx(1_700_000_000));
    assert_ne!(paused, rich);
    s.set_detail_video_progress(4_400, 8_800);
    s.finish_detail_video(8_800, 8_800);
    let ended = s.render(&ctx(1_700_000_000));
    assert_ne!(ended, rich);
    s.handle_button(Button::Back);
    assert!(!s.detail_open());

    // The same detail state also renders at the default 720p output size.
    let mut s720 = HostSession::load(&tmp.0).unwrap();
    assert_eq!(s720.handle_button(Button::Confirm), UiEffect::Redraw);
    let frame_720 = s720.render(&ctx(1_700_000_000));
    assert_eq!(frame_720.len(), (WIDTH * HEIGHT * 4) as usize);

    // Empty state: no resume.state, no video, no intro -> continue disabled.
    let empty_tmp = TempRoot::new("detail-frame-empty");
    make_library(&empty_tmp.0, false);
    let mut empty = HostSession::load_with_resolution(&empty_tmp.0, HostResolution::P1080).unwrap();
    assert_eq!(empty.handle_button(Button::Confirm), UiEffect::Redraw);
    let empty_frame = empty.render(&ctx(1_700_000_000));
    assert_eq!(empty_frame.len(), 1920 * 1080 * 4);
    assert_ne!(empty_frame, rich);

    // Optional screenshot dump used to review the actual native render.
    if let Ok(dir) = std::env::var("LINKDOCK_DETAIL_PREVIEW_DIR") {
        let dir = PathBuf::from(dir);
        write_rgba_png(&dir.join("detail-frame-rich-1080p.png"), 1920, 1080, &rich);
        write_rgba_png(&dir.join("detail-frame-empty-1080p.png"), 1920, 1080, &empty_frame);
        write_rgba_png(&dir.join("detail-frame-no-video-1080p.png"), 1920, 1080, &no_video);
    }

    // Every literal drawn by the detail page must exist in the embedded font.
    let literals = [
        "游戏详情",
        "查看游戏简介与演示视频，选择本次启动方式",
        "游戏库",
        "游戏平台",
        "当前核心",
        "上次启动",
        "即时存档",
        "尚未启动",
        "尚未游玩",
        "暂无即时存档",
        "可用",
        "刚刚",
        "分钟前",
        "小时前",
        "今天",
        "游戏视频",
        "播放视频",
        "暂停视频",
        "重新播放",
        "演示视频",
        "暂无游戏视频",
        "可在 Web 端游戏详情上传 MP4 演示视频",
        "按 X 播放 / 暂停，返回游戏库后自动停止",
        "按 X 暂停视频，返回游戏库后自动停止",
        "开始游戏",
        "A 确认",
        "选择本次启动方式",
        "还没有即时存档，可直接从头开始",
        "继续游戏",
        "重新开始",
        "读取最近即时存档，回到上次游玩进度",
        "游玩一次后，即可从即时存档继续",
        "不读取即时存档，从游戏开头开始",
        "从游戏开头开始新的旅程",
        "首次游玩 · 尚无即时存档",
        "最近存档：",
        "默认",
        "重新开始不会删除即时存档，之后仍可在游戏内继续",
        "进入游戏后，可通过游戏内菜单保存即时存档",
        "游戏简介",
        "暂无游戏简介",
        "可在 Web 端游戏详情上传 TXT 介绍文件，上传后会自动显示在这里",
        "L1 / R1 滚动简介",
        "启动",
        "返回游戏库",
        "选择启动方式",
        "播放 / 暂停视频",
        "滚动简介",
        "↑ ↓",
        "↑↓",
        "·",
    ];
    for ch in literals.concat().chars().filter(|ch| !ch.is_whitespace()) {
        assert!(s.text.has_glyph(ch), "embedded UI font lacks glyph {ch:?}");
    }
}

#[test]
fn detail_gpu_layers_composite_to_the_full_page_render() {
    let tmp = TempRoot::new("detail-layer");
    make_library(&tmp.0, false);
    let info = tmp.0.join("Info/GBA");
    fs::create_dir_all(&info).unwrap();
    fs::write(info.join("ct.mp4"), b"placeholder").unwrap();
    let now = 1_700_000_000;
    for (res, page_w, page_h, scale) in [
        (HostResolution::P720, 1280u32, 720u32, 1.0f32),
        (HostResolution::P1080, 1920u32, 1080u32, 1.5f32),
    ] {
        let mut s = HostSession::load_with_resolution(&tmp.0, res).unwrap();
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
        assert_eq!(s.handle_button(Button::Search), UiEffect::Redraw);
        let (fw, fh) = (320u32, 180u32);
        let mut frame = Vec::with_capacity((fw * fh * 4) as usize);
        for y in 0..fh {
            for x in 0..fw {
                frame.extend_from_slice(&[(x * 3) as u8, (y * 5) as u8, 120, 255]);
            }
        }
        s.set_detail_video_frame(frame, fw, fh);
        s.set_detail_video_progress(2_200, 8_800);
        let ctx = RenderContext {
            output_height: res.fb_size().1,
            ..ctx(now)
        };
        let full = s.render(&ctx);
        let base = s.render_detail_base(&ctx);
        let layer = s.render_detail_video_layer().expect("detail layer");
        let page_bytes = (page_w * page_h * 4) as usize;
        assert_eq!(full.len(), page_bytes);
        assert_eq!(base.len(), page_bytes);
        assert_eq!(layer.pixel_w, (layer.w * scale).round() as u32);
        assert_eq!(layer.pixel_h, (layer.h * scale).round() as u32);
        assert_eq!(layer.rgba.len(), (layer.pixel_w * layer.pixel_h * 4) as usize);
        assert!(
            layer.pixel_w * layer.pixel_h < page_w * page_h / 4,
            "video card layer should be much smaller than the full {page_w}x{page_h} page"
        );
        // The GPU quad maps 1:1 onto physical pixels.
        let ox = layer.x * scale;
        let oy = layer.y * scale;
        assert!((ox - ox.round()).abs() < 0.001 && (oy - oy.round()).abs() < 0.001);
        let key = s
            .detail_base_key(now, true, res.fb_size().1, "rgsp")
            .expect("detail base key");
        let key_again = s
            .detail_base_key(now + 1, true, res.fb_size().1, "rgsp")
            .unwrap();
        assert_eq!(key, key_again, "video progress must not invalidate base");
        assert_ne!(
            key,
            s.detail_base_key(now + 60, true, res.fb_size().1, "rgsp")
                .unwrap()
        );

        let mut composite = base.clone();
        let ox = ox.round() as i64;
        let oy = oy.round() as i64;
        for ly in 0..layer.pixel_h as i64 {
            for lx in 0..layer.pixel_w as i64 {
                let dx = ox + lx;
                let dy = oy + ly;
                if dx < 0 || dy < 0 || dx >= page_w as i64 || dy >= page_h as i64 {
                    continue;
                }
                let si = ((ly as u32 * layer.pixel_w + lx as u32) * 4) as usize;
                let di = ((dy as u32 * page_w + dx as u32) * 4) as usize;
                let a = layer.rgba[si + 3];
                if a == 0 {
                    continue;
                }
                if a == 255 {
                    composite[di..di + 4].copy_from_slice(&layer.rgba[si..si + 4]);
                    continue;
                }
                let inv = 255 - u32::from(a);
                for ch in 0..3 {
                    composite[di + ch] = ((u32::from(layer.rgba[si + ch]) * u32::from(a)
                        + u32::from(composite[di + ch]) * inv)
                        / 255) as u8;
                }
                composite[di + 3] = 255;
            }
        }
        let mut max_diff = 0i32;
        let mut big_pixels = 0usize;
        for (a, b) in full.chunks_exact(4).zip(composite.chunks_exact(4)) {
            let diff = (0..3)
                .map(|ch| (i32::from(a[ch]) - i32::from(b[ch])).abs())
                .max()
                .unwrap_or(0);
            max_diff = max_diff.max(diff);
            // Straight-alpha layer compositing rounds once per translucent
            // primitive, so soft shadows/glows can drift a few levels from
            // direct opaque drawing without any visible difference.
            if diff > 16 {
                big_pixels += 1;
            }
        }
        assert!(
            big_pixels < 50,
            "{page_w}x{page_h}: GPU layer composite drifted from full render: max_diff={max_diff}, big_pixels={big_pixels}"
        );
    }
}

#[test]
fn renders_main_dialog_and_empty_frames_at_1280x720() {
    let tmp = TempRoot::new("frames");
    make_library(&tmp.0, false);
    let mut s = HostSession::load(&tmp.0).unwrap();
    let main = s.render(&ctx(1_700_000_000));
    assert_eq!(main.len(), (WIDTH * HEIGHT * 4) as usize);
    // Top accent line has cyan at the left and coral at the right.
    assert!(main[1] > 150 && main[2] > 150);
    let right_idx = ((WIDTH - 1) * 4) as usize;
    assert!(main[right_idx] > 150 && main[right_idx + 1] < 140);
    // Cover was decoded and composited: selected card centre is not background.
    let center = ((350 * WIDTH + 216) * 4) as usize;
    assert!(main[center..center + 3].iter().any(|&v| v > 100));
    let luma_main = avg_luma(&main);

    // Dialog dims the whole screen and adds a bright panel.
    s.dialog = true;
    let dialog = s.render(&ctx(1_700_000_060));
    assert_ne!(main, dialog);
    assert!(avg_luma(&dialog) < luma_main);
    s.dialog = false;

    // Minute change / power change triggers a redraw check.
    assert!(s.needs_redraw(1_700_000_060 + 60, true, 1080));
    assert!(s.needs_redraw(1_700_000_000, false, 1080));
    let rendered_again = s.render(&ctx(1_700_000_060));
    assert!(!s.needs_redraw(1_700_000_060, true, 1080));
    assert_ne!(main, rendered_again);

    // Empty-state rendering also produces a complete frame.
    let empty_tmp = TempRoot::new("empty");
    make_library(&empty_tmp.0, true);
    let mut empty = HostSession::load(&empty_tmp.0).unwrap();
    let empty_frame = empty.render(&ctx(1_700_000_000));
    assert_eq!(empty_frame.len(), (WIDTH * HEIGHT * 4) as usize);
    assert!(empty_frame.iter().any(|&v| v > 100));
}

#[test]
fn missing_library_shows_helpful_empty_state_without_failing() {
    let tmp = TempRoot::new("missing");
    let mut s = HostSession::load(&tmp.0).unwrap();
    assert_eq!(
        s.library.status(),
        &library::LibraryStatus::Missing
    );
    let frame = s.render(&ctx(1_700_000_000));
    assert_eq!(frame.len(), (WIDTH * HEIGHT * 4) as usize);
}

#[test]
fn placeholder_cover_and_navigation_render_without_panicking() {
    let tmp = TempRoot::new("placeholder");
    make_library(&tmp.0, false);
    let mut s = HostSession::load(&tmp.0).unwrap();
    // Move to the no-cover game and render placeholder card.
    // Recent order with no recents falls back to title order: ct, nocover, aladdin.
    s.handle_button(Button::Right);
    let idx = s.selected_index();
    assert_eq!(s.library.games()[idx].stem, "nocover");
    let frame = s.render(&ctx(1_700_000_000));
    assert_eq!(frame.len(), (WIDTH * HEIGHT * 4) as usize);
    assert!(avg_luma(&frame) > 5.0);
}

#[test]
fn options_page_renders_all_literals_and_moved_selection() {
    let tmp = TempRoot::new("options-frame");
    make_library(&tmp.0, false);
    for id in ["mgba", "gpsp", "arqgba"] {
        install_core(&tmp.0, id);
    }
    let config = tmp.0.join("linkSlot/Config");
    fs::create_dir_all(&config).unwrap();
    fs::write(config.join("selected_core.txt"), "ct = gpsp\n").unwrap();
    let mut s = HostSession::load(&tmp.0).unwrap();
    let main = s.render(&ctx(1_700_000_000));
    assert_eq!(s.handle_button(Button::SwitchCore), UiEffect::Redraw);
    let page = s.options_page.as_ref().expect("TV options page open");
    assert_eq!(page.saved_core, "gpsp");
    assert_eq!(page.cursor, 1);
    let options = s.render(&ctx(1_700_000_000));
    assert_eq!(options.len(), (WIDTH * HEIGHT * 4) as usize);
    assert_ne!(options, main, "options page replaces the shelf frame");
    assert!(avg_luma(&options) > 5.0);

    let literals = [
        "切换核心",
        "搜索游戏",
        "选择运行核心",
        "当前核心",
        "默认核心",
        "高速核心",
        "备用核心",
        "当前使用",
        "可选择",
        "未安装",
        "保存并返回",
        "取消",
        "搜索",
        "选择运行核心后按 A 保存，将在下次启动游戏时生效",
    ];
    for ch in literals.concat().chars().filter(|ch| !ch.is_whitespace()) {
        assert!(s.text.has_glyph(ch), "embedded UI font lacks glyph {ch:?}");
    }

    // Moving the cursor redraws a visibly different highlight.
    assert_eq!(s.handle_button(Button::Right), UiEffect::Redraw);
    assert_eq!(s.options_page.as_ref().unwrap().cursor, 2);
    let moved = s.render(&ctx(1_700_000_060));
    assert_ne!(moved, options);

    // A missing-core fallback card also renders (with its unavailable notice).
    let empty_tmp = TempRoot::new("options-frame-missing");
    make_library(&empty_tmp.0, false);
    let mut missing = HostSession::load(&empty_tmp.0).unwrap();
    assert_eq!(missing.handle_button(Button::SwitchCore), UiEffect::Redraw);
    assert_eq!(missing.handle_button(Button::Confirm), UiEffect::Redraw);
    let fallback = missing.render(&ctx(1_700_000_000));
    assert_eq!(fallback.len(), (WIDTH * HEIGHT * 4) as usize);
    assert_ne!(fallback, main);
}

#[test]
fn search_page_renders_host_style_keyboard_results_and_empty_state() {
    let tmp = TempRoot::new("search-frame");
    make_library(&tmp.0, false);
    for res in [HostResolution::P720, HostResolution::P1080] {
        let mut s = HostSession::load_with_resolution(&tmp.0, res).unwrap();
        let main = s.render(&ctx(1_700_000_000));
        assert_eq!(s.handle_button(Button::Search), UiEffect::Redraw);
        let empty_query = s.render(&ctx(1_700_000_000));
        let expected = (WIDTH as f32 * s.scale()) as usize * (HEIGHT as f32 * s.scale()) as usize * 4;
        assert_eq!(empty_query.len(), expected);
        assert_ne!(empty_query, main, "search overlay replaces the shelf frame");
        assert!(avg_luma(&empty_query) > 5.0);

        // Type "M" via the controller keyboard: A(row0 col0) -> C(col2) -> M(row1 col2).
        assert_eq!(s.handle_button(Button::Right), UiEffect::Redraw);
        assert_eq!(s.handle_button(Button::Right), UiEffect::Redraw);
        assert_eq!(s.handle_button(Button::Down), UiEffect::Redraw);
        assert_eq!(s.handle_button(Button::Confirm), UiEffect::Redraw);
        assert_eq!(s.search.as_ref().unwrap().query, "M");
        let filtered = s.render(&ctx(1_700_000_000));
        assert_ne!(filtered, empty_query);
        assert_eq!(s.handle_button(Button::ToggleView), UiEffect::Redraw);
        assert_eq!(s.search.as_ref().unwrap().focus, SearchFocus::Results);
        let focused = s.render(&ctx(1_700_000_000));
        assert_ne!(focused, filtered);

        // A query with no matches draws the host-style empty state.
        {
            let search = s.search.as_mut().unwrap();
            search.query = "ZZZZ".into();
            search.refresh(&s.library, true);
            search.focus = SearchFocus::Keyboard;
        }
        let no_match = s.render(&ctx(1_700_000_000));
        assert_eq!(no_match.len(), expected);
        assert_ne!(no_match, empty_query);
    }

    // Every literal used by the search page must exist in the embedded font.
    let mut s = HostSession::load(&tmp.0).unwrap();
    assert_eq!(s.handle_button(Button::Search), UiEffect::Redraw);
    let literals = [
        "搜索游戏",
        "输入游戏名、文件名或拼音首字母，选择结果即可定位到游戏",
        "全部机种",
        "输入名称 / 文件名 / 拼音…",
        "X 清空",
        "屏幕键盘",
        "方向键移动",
        "输入",
        "按 Y 或 R1 切到结果",
        "按 Y 或 L1 切回键盘",
        "搜索结果",
        "个",
        "没有匹配的游戏",
        "修改关键字，或按 X 清空搜索",
        "退格",
        "空格",
        "清空",
        "确定",
        "打开",
        "关闭",
        "键盘 / 结果",
        "个匹配",
    ];
    for ch in literals.concat().chars().filter(|ch| !ch.is_whitespace()) {
        assert!(s.text.has_glyph(ch), "embedded UI font lacks glyph {ch:?}");
    }
}

#[test]
fn grid_view_renders_compact_cards_pages_and_partial_last_page() {
    let tmp = TempRoot::new("grid-frame");
    make_library(&tmp.0, false);
    // Extend the 3 cover-bearing fixture rows to 25 games (page 2 holds 7).
    let conn = Connection::open(library::database_path(&tmp.0)).unwrap();
    for i in 0..22 {
        conn.execute(
            "INSERT INTO carts VALUES (?1,'GBA',?2,?3,NULL)",
            rusqlite::params![
                format!("extra{i}.gba"),
                format!("extra{i}"),
                format!("Extra {i}")
            ],
        )
        .unwrap();
    }
    drop(conn);
    let mut s = HostSession::load(&tmp.0).unwrap();
    assert_eq!(s.library.games().len(), 25);
    let shelf = s.render(&ctx(1_700_000_000));
    assert_eq!(s.handle_button(Button::ToggleView), UiEffect::Redraw);
    assert_eq!(s.view_mode(), library::ViewMode::Grid);
    let grid = s.render(&ctx(1_700_000_000));
    assert_eq!(grid.len(), (WIDTH * HEIGHT * 4) as usize);
    assert_ne!(grid, shelf, "Y switches to the compact grid layout");
    assert!(avg_luma(&grid) > 5.0);

    for ch in "封面货架紧凑网格核心第页切换视图"
        .chars()
        .filter(|ch| !ch.is_whitespace())
    {
        assert!(s.text.has_glyph(ch), "embedded UI font lacks glyph {ch:?}");
    }

    // Index 19 lands on page 2 (indices 18..24, a partial last row).
    s.selected = 19;
    let page2 = s.render(&ctx(1_700_000_060));
    assert_eq!(page2.len(), (WIDTH * HEIGHT * 4) as usize);
    assert_ne!(page2, grid);
    assert!(avg_luma(&page2) > 5.0);

    // Switching back restores the shelf without losing the selected game.
    let selected_stem = s.library.games()[s.selected].stem.clone();
    assert_eq!(s.handle_button(Button::ToggleView), UiEffect::Redraw);
    assert_eq!(s.view_mode(), library::ViewMode::Shelf);
    assert_eq!(s.library.games()[s.selected].stem, selected_stem);
    let shelf_again = s.render(&ctx(1_700_000_060));
    assert_eq!(shelf_again.len(), (WIDTH * HEIGHT * 4) as usize);
    assert_ne!(shelf_again, page2);
}

#[test]
fn platform_tabs_render_all_handheld_platforms_and_empty_states() {
    let tmp = TempRoot::new("platform-frames");
    make_library(&tmp.0, false);
    {
        let db = library::database_path(&tmp.0);
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "INSERT INTO carts VALUES ('Roms/GB/tetris.gb','GB','tetris','俄罗斯方块',NULL);
             INSERT INTO carts VALUES ('Roms/GBC/crystal.gbc','GBC','crystal','宝可梦 水晶',NULL);
             INSERT INTO carts VALUES ('Roms/SFC/smw.sfc','SFC','smw','超级马里奥世界',NULL);
             INSERT INTO carts VALUES ('Roms/MD/sonic.md','MD','sonic','索尼克',NULL);",
        )
        .unwrap();
    }
    let mut s = HostSession::load(&tmp.0).unwrap();
    let mut frames = Vec::new();
    let gba = s.render(&ctx(1_700_000_000));
    frames.push(gba);

    for (platform, stem) in [
        (HostPlatform::Gb, "tetris"),
        (HostPlatform::Gbc, "crystal"),
        (HostPlatform::Fc, "mario"),
        (HostPlatform::Sfc, "smw"),
        (HostPlatform::Md, "sonic"),
        (HostPlatform::Arcade, "sf2"),
    ] {
        assert_eq!(s.handle_button(Button::NextPlatform), UiEffect::Redraw);
        assert_eq!(s.platform(), platform);
        assert_eq!(s.current_stem(), Some(stem));
        let frame = s.render(&ctx(1_700_000_000));
        assert_eq!(frame.len(), (WIDTH * HEIGHT * 4) as usize);
        assert_ne!(
            frame,
            *frames.last().unwrap(),
            "{platform:?} tab must replace the previous shelf"
        );
        frames.push(frame);
    }

    assert_eq!(s.handle_button(Button::NextPlatform), UiEffect::Redraw);
    assert_eq!(s.platform(), HostPlatform::Neogeo);
    assert!(s.library.is_empty());
    let empty = s.render(&ctx(1_700_000_000));
    assert_eq!(empty.len(), (WIDTH * HEIGHT * 4) as usize);
    assert_ne!(empty, *frames.last().unwrap(), "NeoGeo empty state is its own frame");

    let literals = "GBAGBGBCFCSFCMD街机NEO切换机种还没有游戏平台包请先在掌机模式通过启用并导入再重新进入主机模式";
    for ch in literals.chars().filter(|ch| !ch.is_whitespace()) {
        assert!(s.text.has_glyph(ch), "embedded UI font lacks glyph {ch:?}");
    }
}

#[test]
fn host_transition_assets_render_layers_and_selected_cover_rect() {
    let tmp = TempRoot::new("transition-assets");
    make_library(&tmp.0, false);
    let mut s = HostSession::load(&tmp.0).unwrap();
    assert_eq!(s.selected_cover_rect(), [64.0, 199.0, 304.0, 304.0]);

    let assets = s.transition_assets(&ctx(1_700_000_000));
    assert_eq!(assets.card.len(), (WIDTH * HEIGHT * 4) as usize);
    assert_eq!(assets.cover.width, 480);
    assert_eq!(assets.cover.height, 480);
    assert_eq!(assets.cover.rgba.len(), 480 * 480 * 4);
    // The cover layer is straight-alpha RGBA: corners are transparent, the
    // cover centre is opaque.
    assert_eq!(assets.cover.rgba[3], 0);
    assert_eq!(assets.cover.rgba[2 * 4 + 3], 0);
    let centre = ((240 * 480 + 240) * 4) as usize;
    assert_eq!(assets.cover.rgba[centre + 3], 255);
    // The SVG-style alpha layers carry real transparency for the GPU to blend.
    assert!(assets.band.rgba.chunks_exact(4).any(|p| p[3] > 200));
    assert!(assets.band.rgba.chunks_exact(4).any(|p| p[3] == 0));
    assert_eq!(assets.percent.len(), 11);
    assert!(assets.pill_return.width > 40);
    assert!(assets.card.iter().any(|&v| v > 200));

    // Grid view moves the selected cover rect to the tile position.
    assert_eq!(s.handle_button(Button::ToggleView), UiEffect::Redraw);
    let rect = s.selected_cover_rect();
    let (start_x, _) = render::grid_geometry();
    assert_eq!(rect[2], render::GRID_TILE);
    assert!(rect[0] >= start_x);
}

#[test]
fn native_1080p_renders_frames_menu_and_layers_at_1920x1080() {
    let tmp = TempRoot::new("native-1080p");
    make_library(&tmp.0, false);
    let mut s = HostSession::load_with_resolution(&tmp.0, HostResolution::P1080).unwrap();
    assert_eq!(s.resolution(), HostResolution::P1080);
    assert_eq!(s.scale(), 1.5);
    assert_eq!(s.resolution.fb_size(), (1920, 1080));

    let frame = s.render(&ctx(1_700_000_000));
    assert_eq!(frame.len(), 1920 * 1080 * 4);
    assert!(avg_luma(&frame) > 5.0);

    // The host M menu stays readable at 1080p and includes the resolution row.
    assert_eq!(s.handle_button(Button::Exit), UiEffect::Redraw);
    assert_eq!(s.handle_button(Button::Down), UiEffect::Redraw);
    assert_eq!(s.handle_button(Button::Down), UiEffect::Redraw);
    assert_eq!(s.menu_cursor(), 2);
    assert_eq!(
        s.handle_button(Button::Left),
        UiEffect::SwitchResolution(HostResolution::P720)
    );
    assert!(s.menu_open());
    let menu_frame = s.render(&ctx(1_700_000_000));
    assert_eq!(menu_frame.len(), 1920 * 1080 * 4);
    assert_ne!(menu_frame, frame);

    // Transition assets are backed by scaled textures while keeping logical
    // 1280x720 layout dimensions for draw lists.
    let assets = s.transition_assets(&ctx(1_700_000_000));
    assert_eq!(assets.card.len(), 1920 * 1080 * 4);
    assert_eq!(assets.cover.width, 480);
    assert_eq!(assets.cover.pixel_width, 720);
    assert_eq!(assets.cover.rgba.len(), 720 * 720 * 4);
    assert_eq!(assets.band.width, transition::BAND_W);
    assert_eq!(assets.band.pixel_height, (transition::BAND_H as f32 * 1.5) as u32);
    assert_eq!(
        assets.band.rgba.len(),
        (assets.band.pixel_width * assets.band.pixel_height * 4) as usize
    );

    // A 720p session still renders exactly 1280x720.
    let mut s720 = HostSession::load(&tmp.0).unwrap();
    assert_eq!(s720.render(&ctx(1_700_000_000)).len(), 1280 * 720 * 4);
}

#[test]
fn menu_layer_splits_cached_desktop_base_from_panel() {
    let tmp = TempRoot::new("menu-layer");
    make_library(&tmp.0, false);
    let mut s = HostSession::load(&tmp.0).unwrap();
    let desktop = s.render(&ctx(1_700_000_000));
    assert!(s.render_menu_layer().is_none());

    assert!(s.handle_button(Button::Exit).is_redraw());
    let base = s.render_base(&ctx(1_700_000_000));
    assert_eq!(base, desktop, "base frame must not include the M menu overlay");

    let layer = s.render_menu_layer().unwrap();
    assert_eq!((layer.x, layer.y, layer.w, layer.h), (328.0, 98.0, 624.0, 566.0));
    assert_eq!((layer.pixel_w, layer.pixel_h), (624, 566));
    assert_eq!(layer.rgba.len(), 624 * 566 * 4);
    // Crop corner is transparent; panel interior is opaque.
    assert_eq!(layer.rgba[3], 0);
    let center = ((262 * 624 + 312) * 4) as usize;
    assert!(layer.rgba[center + 3] > 200);

    // Moving the menu cursor only changes the panel layer.
    assert!(s.handle_button(Button::Down).is_redraw());
    let layer2 = s.render_menu_layer().unwrap();
    assert_ne!(layer.rgba, layer2.rgba);
    assert_eq!(s.render_base(&ctx(1_700_000_000)), desktop);

    // Software-compose base + dim + layer2 and compare with the full CPU
    // render: verifies crop bounds, dim colour and straight-alpha export.
    let full = s.render(&ctx(1_700_000_000));
    let mut composed = desktop.clone();
    for px in composed.chunks_exact_mut(4) {
        for c in 0..3 {
            let src = [8u32, 10, 14][c];
            px[c] = ((src * 176 + u32::from(px[c]) * 79) / 255) as u8;
        }
    }
    let ox = layer2.x as usize;
    let oy = layer2.y as usize;
    for row in 0..layer2.pixel_h as usize {
        for col in 0..layer2.pixel_w as usize {
            let si = (row * layer2.pixel_w as usize + col) * 4;
            let a = u32::from(layer2.rgba[si + 3]);
            if a == 0 {
                continue;
            }
            let di = ((oy + row) * WIDTH as usize + ox + col) * 4;
            for c in 0..3 {
                let src = u32::from(layer2.rgba[si + c]);
                let dst = u32::from(composed[di + c]);
                composed[di + c] = ((src * a + dst * (255 - a)) / 255) as u8;
            }
        }
    }
    let mut max_diff = 0u8;
    let mut max_at = (0usize, 0usize, 0usize);
    for (i, (a, b)) in full.iter().zip(composed.iter()).enumerate() {
        let d = a.abs_diff(*b);
        if d > max_diff {
            max_diff = d;
            max_at = ((i / 4) % WIDTH as usize, (i / 4) / WIDTH as usize, i % 4);
        }
    }
    assert!(
        max_diff <= 4,
        "GPU menu composition should match full CPU frame (max diff {max_diff} at x={} y={} c={} full={} composed={})",
        max_at.0, max_at.1, max_at.2,
        full[(max_at.1 * WIDTH as usize + max_at.0) * 4 + max_at.2],
        composed[(max_at.1 * WIDTH as usize + max_at.0) * 4 + max_at.2],
    );
}

/// The transparent-layer fields needed to composite a tile or footer strip in
/// the CPU reference renderer.
struct TestLayer<'a> {
    rgba: &'a [u8],
    x: f32,
    y: f32,
    pixel_w: u32,
    pixel_h: u32,
}

impl<'a> TestLayer<'a> {
    fn tile(layer: &'a render::GridTileLayer) -> Self {
        Self {
            rgba: &layer.rgba,
            x: layer.x,
            y: layer.y,
            pixel_w: layer.pixel_w,
            pixel_h: layer.pixel_h,
        }
    }

    fn footer(layer: &'a render::GridFooterLayer) -> Self {
        Self {
            rgba: &layer.rgba,
            x: layer.x,
            y: layer.y,
            pixel_w: layer.pixel_w,
            pixel_h: layer.pixel_h,
        }
    }
}

fn blend_layer(dest: &mut [u8], dest_w: usize, scale: f32, layer: TestLayer<'_>) {
    let ox = (layer.x * scale).round() as usize;
    let oy = (layer.y * scale).round() as usize;
    for row in 0..layer.pixel_h as usize {
        for col in 0..layer.pixel_w as usize {
            let si = (row * layer.pixel_w as usize + col) * 4;
            let a = u32::from(layer.rgba[si + 3]);
            if a == 0 {
                continue;
            }
            let di = ((oy + row) * dest_w + ox + col) * 4;
            for c in 0..3 {
                let src = u32::from(layer.rgba[si + c]);
                let under = u32::from(dest[di + c]);
                dest[di + c] = ((src * a + under * (255 - a)) / 255) as u8;
            }
        }
    }
}

fn max_channel_diff(a: &[u8], b: &[u8]) -> u8 {
    a.iter()
        .zip(b.iter())
        .map(|(x, y)| x.abs_diff(*y))
        .max()
        .unwrap_or(0)
}

#[test]
fn grid_layers_match_full_grid_render_and_only_touch_moved_tiles() {
    let tmp = TempRoot::new("grid-layers");
    make_library(&tmp.0, false);
    // Add enough GBA games to exercise a full 18-tile first page and a partial
    // second page (3 tiles) after the 3 fixture entries.
    {
        let db = library::database_path(&tmp.0);
        let conn = Connection::open(&db).unwrap();
        for i in 0..18 {
            conn.execute(
                "INSERT INTO carts VALUES (?1, 'GBA', ?2, ?3, NULL)",
                rusqlite::params![
                    format!("Roms/GBA/extra{i:02}.gba"),
                    format!("extra{i:02}"),
                    format!("测试游戏{i:02}")
                ],
            )
            .unwrap();
        }
    }

    for res in [HostResolution::P720, HostResolution::P1080] {
        let mut s = HostSession::load_with_resolution(&tmp.0, res).unwrap();
        let c = ctx(1_700_000_000);
        assert!(s.handle_button(Button::ToggleView).is_redraw());
        assert!(s.handle_button(Button::Right).is_redraw());
        let scale = s.scale();
        let dest_w = (WIDTH as f32 * scale).round() as usize;

        let full = s.render(&c);
        let base = s.render_grid_base(&c);
        assert_eq!(full.len(), base.len());
        let (start, end) = s.grid_page_range();
        assert_eq!((start, end), (0, 18));
        let mut composed = base.clone();
        for idx in start..end {
            let layer = s.render_grid_tile_layer(idx).unwrap();
            assert_eq!(layer.pixel_w, (layer.w * scale).round() as u32);
            assert_eq!(layer.pixel_h, (layer.h * scale).round() as u32);
            blend_layer(&mut composed, dest_w, scale, TestLayer::tile(&layer));
        }
        let footer = s.render_grid_footer_layer().unwrap();
        blend_layer(&mut composed, dest_w, scale, TestLayer::footer(&footer));
        let diff = max_channel_diff(&full, &composed);
        assert!(
            diff <= 4,
            "grid layers should match full grid render at {res:?} (max diff {diff})"
        );

        // Moving one game right changes only the old and new selected tile
        // keys plus the footer strip; all other tiles stay cached.
        let keys: Vec<_> = (start..end).map(|i| s.grid_tile_key(i)).collect();
        let footer_key = s.grid_footer_key();
        assert!(s.handle_button(Button::Right).is_redraw());
        let keys2: Vec<_> = (start..end).map(|i| s.grid_tile_key(i)).collect();
        let changed: Vec<usize> = keys
            .iter()
            .zip(keys2.iter())
            .enumerate()
            .filter(|(_, (a, b))| a != b)
            .map(|(i, _)| i)
            .collect();
        assert_eq!(changed, vec![1, 2]);
        assert_ne!(footer_key, s.grid_footer_key());

        // Second page: 3 visible tiles while the base layer is reused.
        s.selected = 20;
        let (start, end) = s.grid_page_range();
        assert_eq!((start, end), (18, 21));
        let full2 = s.render(&c);
        let base2 = s.render_grid_base(&c);
        assert_eq!(base, base2, "grid base must not depend on selection or page");
        let mut composed2 = base2.clone();
        for idx in start..end {
            let layer = s.render_grid_tile_layer(idx).unwrap();
            blend_layer(&mut composed2, dest_w, scale, TestLayer::tile(&layer));
        }
        let footer2 = s.render_grid_footer_layer().unwrap();
        blend_layer(&mut composed2, dest_w, scale, TestLayer::footer(&footer2));
        let diff2 = max_channel_diff(&full2, &composed2);
        assert!(
            diff2 <= 4,
            "second grid page layers should match full render at {res:?} (max diff {diff2})"
        );
    }
}

#[test]
fn grid_transition_layer_renders_host_style_progress_card() {
    let tmp = TempRoot::new("grid-xfer");
    make_library(&tmp.0, false);
    for res in [HostResolution::P720, HostResolution::P1080] {
        let mut s = HostSession::load_with_resolution(&tmp.0, res).unwrap();
        let layer = s.render_grid_transition_layer(2, 3).unwrap();
        assert_eq!(
            layer.rgba.len(),
            layer.pixel_w as usize * layer.pixel_h as usize * 4
        );
        assert!(layer.pixel_w >= layer.w as u32);
        assert!(layer.pixel_h >= layer.h as u32);
        // Panel is centered on the 1280x720 logical frame; the progress track
        // sits inside the panel and the layer corners remain transparent.
        assert!((layer.x + layer.w / 2.0 - WIDTH as f32 / 2.0).abs() <= 1.0);
        assert!((layer.y + layer.h / 2.0 - HEIGHT as f32 / 2.0).abs() <= 8.0);
        assert!(layer.bar_x > layer.x + 20.0);
        assert!(layer.bar_x + layer.bar_w < layer.x + layer.w - 20.0);
        assert!(layer.bar_y > layer.y + layer.h / 2.0);
        let physical = |lx: f32, ly: f32| -> (usize, usize) {
            let scale = layer.pixel_w as f32 / layer.w;
            (
                ((lx - layer.x) * scale) as usize,
                ((ly - layer.y) * scale) as usize,
            )
        };
        let (cx, cy) = physical(WIDTH as f32 / 2.0, 354.0);
        let center = (cy * layer.pixel_w as usize + cx) * 4;
        assert!(
            layer.rgba[center + 3] > 220,
            "panel center must be opaque at {res:?}"
        );
        assert_eq!(layer.rgba[3], 0, "outer layer corner stays transparent");
        let (bx, by) = physical(layer.bar_x + layer.bar_w / 2.0, layer.bar_y + 1.0);
        let track = (by * layer.pixel_w as usize + bx) * 4;
        assert!(layer.rgba[track + 3] > 0, "progress track is drawn");
    }

    let s = HostSession::load(&tmp.0).unwrap();
    assert_eq!(s.grid_page_info(), (1, 1));
    for ch in "正在切换列表正在准备封面第页"
        .chars()
        .filter(|ch| !ch.is_whitespace())
    {
        assert!(s.text.has_glyph(ch), "embedded UI font lacks glyph {ch:?}");
    }
}
