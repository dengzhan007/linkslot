//! 三画幅整屏 face 出图（开发用，默认不写文件）。
//!
//! 用法：`SLOT_RENDER_DIR=tmp/render cargo test -p slot-ui --test render_canvases`
//! 输出 `<页面>_<宽>x<高>.png`，用于肉眼比对方屏/4:3 的排版。

use std::path::PathBuf;

use slot_gfx::Canvas;
use slot_ui::conflict::{conflict_face, ConflictDirection, ConflictPage, ConflictUnitView, ConflictView};
use slot_ui::sync_menu::{sync_menu_face, SyncMenuRow, SyncMenuView};
use slot_ui::{guide, keyboard, navigation, search, Language, UndoFace};

fn write(dir: &PathBuf, name: &str, canvas: Canvas, face: &UndoFace) {
    let path = dir.join(format!("{name}_{}x{}.png", canvas.w(), canvas.h()));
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

fn conflict_view(page: ConflictPage) -> ConflictView {
    let unit = |version: u32| ConflictUnitView {
        cloud_line: format!("cloud v{version} · RG34XX-A · 10-22 21:03 · 1 file"),
        local_line: format!("local v{} · device · 10-22 21:12 · 1 file", version + 1),
        reason: "cloud newer".to_string(),
        locked: false,
    };
    ConflictView {
        pages: vec![ConflictPage::All, ConflictPage::State, ConflictPage::Sav],
        page,
        direction: ConflictDirection::Download,
        state: Some(unit(7)),
        sav: Some(unit(9)),
        locked_state: false,
        locked_sav: false,
        error: None,
        notice: None,
        syncing: false,
    }
}

#[test]
fn render_every_canvas() {
    let Ok(dir) = std::env::var("SLOT_RENDER_DIR") else {
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("render dir");
    let lang = Language::ZhCn;
    let rows = vec![
        "语言".to_string(),
        "WiFi 连接".to_string(),
        "显示".to_string(),
        "关于".to_string(),
    ];

    for canvas in Canvas::ALL {
        slot_ui::with_canvas(canvas, || {
            let face = navigation::panel("设置", &rows, 1, lang);
            write(&dir, "nav", canvas, &face);
            let face = conflict_face(&conflict_view(ConflictPage::All), lang);
            write(&dir, "conflict", canvas, &face);
            let face = keyboard::panel(0, "WiFi 密码", &[], lang);
            write(&dir, "keyboard", canvas, &face);
            let face = guide::page_face(
                "攻略",
                &[
                    "第一行：攻略正文在这里折行显示。".to_string(),
                    "第二行：方屏上应该能多显示几行。".to_string(),
                ],
                0,
                0,
                0,
                1,
                lang,
            );
            write(&dir, "guide", canvas, &face);
            let face = search::results_face(
                "mario",
                &[
                    (slot_store::Platform::Gba, "Super Mario Advance".to_string()),
                    (slot_store::Platform::Fc, "Super Mario Bros".to_string()),
                ],
                0,
                0,
                lang,
            );
            write(&dir, "search", canvas, &face);
            let face = slot_ui::about_face(
                &slot_ui::AboutFields {
                    serial: "160C4",
                    date: "2026-12-06",
                    dirty: false,
                    device: "Anbernic RG34XX",
                },
                lang,
            );
            write(&dir, "about", canvas, &face);
            let face = slot_ui::quick_background_face();
            write(&dir, "quick", canvas, &face);

            let rows = [
                SyncMenuRow {
                    name: "主 NAS",
                    detail: "https://nas.example/dav · 已保存密码",
                    active: true,
                    password_set: true,
                },
                SyncMenuRow {
                    name: "备用 NAS",
                    detail: "https://backup.example/dav · 已保存密码",
                    active: false,
                    password_set: true,
                },
                SyncMenuRow {
                    name: "公司盘",
                    detail: "https://work.example/dav · 需要密码",
                    active: false,
                    password_set: false,
                },
                SyncMenuRow {
                    name: "家里旧盘",
                    detail: "https://old.example/dav · 已保存密码",
                    active: false,
                    password_set: true,
                },
                SyncMenuRow {
                    name: "测试服务器",
                    detail: "https://test.example/dav · 已保存密码",
                    active: false,
                    password_set: true,
                },
            ];
            let view = SyncMenuView {
                rows: &rows,
                selected: 1,
                test_ready: true,
                testing: false,
                active: true,
                can_switch: true,
                status: Some("上次同步 2 分钟前"),
                error: None,
                needs_setup: false,
            };
            let face = sync_menu_face(&view, lang);
            write(&dir, "sync", canvas, &face);

            let seats = [
                slot_ui::room_panel::RoomSeatView {
                    seat: 1,
                    name: "主机".to_string(),
                    status: "已就绪".to_string(),
                    tag: "主机".to_string(),
                    accent: true,
                    state: slot_ui::room_panel::RoomSeatState::Ready,
                },
                slot_ui::room_panel::RoomSeatView {
                    seat: 2,
                    name: "玩家二".to_string(),
                    status: "已就绪".to_string(),
                    tag: String::new(),
                    accent: false,
                    state: slot_ui::room_panel::RoomSeatState::Ready,
                },
                slot_ui::room_panel::RoomSeatView {
                    seat: 3,
                    ..Default::default()
                },
                slot_ui::room_panel::RoomSeatView {
                    seat: 4,
                    ..Default::default()
                },
            ];
            let actions = [
                slot_ui::room_panel::RoomActionView {
                    key: "A".to_string(),
                    label: "开始".to_string(),
                    primary: true,
                },
                slot_ui::room_panel::RoomActionView {
                    key: "Y".to_string(),
                    label: "对传".to_string(),
                    primary: false,
                },
                slot_ui::room_panel::RoomActionView {
                    key: "B".to_string(),
                    label: "返回".to_string(),
                    primary: false,
                },
            ];
            let room = slot_ui::room_panel::RoomPanelView {
                title: "对传房间".to_string(),
                subtitle: "同一热点下，插着同一张卡".to_string(),
                badge: "2 / 4".to_string(),
                badge_warm: false,
                cards: seats.to_vec(),
                actions: actions.to_vec(),
                action: String::new(),
                status: "等待玩家加入…".to_string(),
                hint: "B 返回游戏".to_string(),
                selected: 0,
                capacity: 4,
            };
            let face = slot_ui::room_panel::room_panel(&room);
            write(&dir, "room", canvas, &face);
        });
    }
}
