//! Phase 5b-2「街机存档路径 + 六键映射」的**独立验收**（QA）。
//!
//! 只放测试代码，由 `lib.rs` 的 `#[cfg(test)] mod arcade_save_qa;` 挂进来。
//!
//! 契约（lead 定稿）：
//! - `save_paths(root, platform, stem, core) -> SavePaths { sram, state_dir }`；
//!   `sram` = `Saves/<平台目录>/<stem>.sav`（文件），`state_dir` =
//!   `States/<平台目录>/<核心>/<stem>/`（**ring 目录**，一个目录放多个 slot）。
//!   两者都调生产同一段逻辑（`persist::sav_path` / `slot_store::state_dir`），
//!   所以这里断的就是生产实际会写的位置。
//! - 六键顺序 `B1..B6 = B, Y, A, X, L1, R1`，`ARCADE_BUTTONS` 是唯一来源。
//!
//! 为什么值得单测：街机与卡带的同名 stem 一旦路径重叠，就会**互相覆盖存档**；
//! 六键顺序错会让"拳/跳"对调——两者在设备上都不容易被发现。

use std::path::{Path, PathBuf};

use slot_retro::ButtonMask;
use slot_store::{Core, Platform};

use crate::arcade::{arcade_buttons, arcade_pad, save_paths, ARCADE_BUTTONS};
use slot_input::Btn;

/// 把路径规整成用 `/` 分隔的字符串（Windows 上是 `\`）。
fn shown(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

// ---------------------------------------------------------------- ① 存档文件

/// SRAM 落在 `Saves/<平台目录>/<stem>.sav`。
#[test]
fn the_sram_file_sits_under_its_own_platform() {
    let root = Path::new("/card");
    let arcade = save_paths(root, Platform::Arcade, "mslug");
    assert_eq!(shown(&arcade.sram), "/card/Saves/Arcade/mslug.sav");
    assert_eq!(
        arcade.sram.extension().and_then(|e| e.to_str()),
        Some("sav"),
        "SRAM 应当是 .sav 文件"
    );

    let neogeo = save_paths(root, Platform::Neogeo, "mslug");
    assert_eq!(shown(&neogeo.sram), "/card/Saves/NeoGeo/mslug.sav");
}

// ---------------------------------------------------------------- ② 快照是 ring 目录

/// 即时存档在 `States/<平台目录>/<核心>/<stem>/` —— 是**目录**（ring），不是单文件。
#[test]
fn the_state_ring_is_a_directory_between_the_core_and_the_stem() {
    let root = Path::new("/card");
    let arcade = save_paths(root, Platform::Arcade, "mslug");
    assert_eq!(
        shown(&arcade.state_dir),
        "/card/States/Arcade/fbneo/mslug",
        "街机快照目录应当是 States/<平台>/<核心>/<stem>/"
    );
    assert!(
        arcade.state_dir.extension().is_none(),
        "快照应是目录而不是带扩展名的文件：{:?}",
        arcade.state_dir
    );

    // 卡带侧同样带核心名；核心名由调用方给的 `Core` 决定（生产由平台查表）。
    let gba = save_paths(root, Platform::Gba, "mslug");
    assert_eq!(
        shown(&gba.state_dir),
        format!(
            "/card/States/{}/{}/mslug",
            Platform::Gba.dir_name(),
            Core::default_for(Platform::Gba).as_str()
        )
    );
    assert_ne!(
        shown(&gba.state_dir),
        shown(&arcade.state_dir),
        "同一 stem 的街机与 GBA 快照目录相同（会互相覆盖）"
    );
}

// ---------------------------------------------------------------- ③ 跨平台不撞名

/// 同一个 stem 在所有平台上，SRAM 与快照路径都不得重复——这是"街机不覆盖卡带存档"的最小证据。
#[test]
fn the_same_stem_never_shares_a_path_across_platforms() {
    let root = Path::new("/card");
    let platforms = [
        Platform::Arcade,
        Platform::Neogeo,
        Platform::Gba,
        Platform::Gb,
        Platform::Gbc,
        Platform::Fc,
        Platform::Sfc,
        Platform::Md,
    ];
    let mut srams: Vec<PathBuf> = Vec::new();
    let mut states: Vec<PathBuf> = Vec::new();
    for platform in platforms {
        let paths = save_paths(root, platform, "mslug");
        assert!(
            !srams.contains(&paths.sram),
            "{platform:?} 的 SRAM 路径与前面某个平台重复：{}",
            shown(&paths.sram)
        );
        assert!(
            !states.contains(&paths.state_dir),
            "{platform:?} 的快照路径与前面某个平台重复：{}",
            shown(&paths.state_dir)
        );
        srams.push(paths.sram);
        states.push(paths.state_dir);
    }
    assert_eq!(srams.len(), platforms.len());
    assert_eq!(states.len(), platforms.len());
}

// ---------------------------------------------------------------- ④ stem 原样保留

/// stem 里的空格与大写原样保留：normalize 之后"界面能列出、存档却读不到"。
#[test]
fn the_paths_keep_the_stem_verbatim() {
    let root = Path::new("/card");
    let paths = save_paths(root, Platform::Arcade, "Metal Slug 3");
    assert_eq!(shown(&paths.sram), "/card/Saves/Arcade/Metal Slug 3.sav");
    assert_eq!(
        shown(&paths.state_dir),
        "/card/States/Arcade/fbneo/Metal Slug 3"
    );

    let upper = save_paths(root, Platform::Arcade, "MSLUG");
    assert_eq!(
        shown(&upper.sram),
        "/card/Saves/Arcade/MSLUG.sav",
        "大写 stem 不该被改写成小写"
    );
}

// ---------------------------------------------------------------- ⑤ 不出现双分隔符

/// `root` 带尾斜杠时不许拼出 `//`（`Path::join` 天然满足，手工 `format!` 会露）。
#[test]
fn a_trailing_slash_on_the_root_does_not_produce_double_separators() {
    for root in [Path::new("/card/"), Path::new("/card")] {
        let paths = save_paths(root, Platform::Arcade, "mslug");
        let sram = shown(&paths.sram);
        let state = shown(&paths.state_dir);
        assert!(!sram.contains("//"), "SRAM 路径出现 //：{sram}");
        assert!(!state.contains("//"), "快照路径出现 //：{state}");
    }
}

// ---------------------------------------------------------------- ⑥ 六键顺序

/// `B1..B6 = B, Y, A, X, L1, R1`：顺序错会把"拳"和"跳"对调。
#[test]
fn the_six_arcade_buttons_are_in_panel_order() {
    assert_eq!(
        ARCADE_BUTTONS,
        [Btn::B, Btn::Y, Btn::A, Btn::X, Btn::L1, Btn::R1],
        "街机 6 键的顺序应与面板 B1..B6 一致"
    );

    let mut seen = Vec::new();
    for button in ARCADE_BUTTONS {
        assert!(
            !seen.contains(&button),
            "{button:?} 在 6 键表里出现了两次（两个物理键映射到同一功能）"
        );
        seen.push(button);
    }
    assert_eq!(seen.len(), 6, "街机应当恰好 6 个功能键");

    // Start / Select 不在 6 键表里：它们走投币 / 开始。
    for forbidden in [Btn::Start, Btn::Select] {
        assert!(
            !ARCADE_BUTTONS.contains(&forbidden),
            "{forbidden:?} 不该出现在 6 键表里"
        );
    }
}

/// 每个面板键映射到**各自**的掩码位，且 START/SELECT 单独可用、其余为 `None`。
#[test]
fn the_arcade_pad_maps_each_panel_button_to_its_own_bit() {
    let expected = [
        ButtonMask::B,
        ButtonMask::Y,
        ButtonMask::A,
        ButtonMask::X,
        ButtonMask::L,
        ButtonMask::R,
    ];
    let mut masks: Vec<u16> = Vec::new();
    for (panel, mask) in ARCADE_BUTTONS.iter().zip(expected) {
        let got = arcade_pad(*panel);
        assert_eq!(
            got,
            Some(mask),
            "{panel:?} 应当映射到掩码 {mask:#x}（面板 B{}）",
            masks.len() + 1
        );
        let got = got.expect("上面已断言 Some");
        assert!(
            !masks.contains(&got),
            "两个面板键映射到了同一个掩码位 {got:#x}（会同时触发两个功能）"
        );
        masks.push(got);
    }

    assert_eq!(arcade_pad(Btn::Start), Some(ButtonMask::START));
    assert_eq!(arcade_pad(Btn::Select), Some(ButtonMask::SELECT));

    // 街机布局里没有作用的键：返回 None（方向键由 `Pad` 退回卡带表处理，
    // 所以这里断言 None 不等于"街机不能走方向"）。
    for inert in [Btn::L2, Btn::R2] {
        assert_eq!(arcade_pad(inert), None, "{inert:?} 在街机布局里应当没有作用");
    }
}

// ---------------------------------------------------------------- ⑦ 默认核心与单一来源

/// `save_paths().state_dir` 必须**委托**给 `slot_store::state_dir`（同一段生产逻辑），
/// 核心名按机台表的默认核心解析 —— 不允许出现第二份 `join("States")`。
#[test]
fn the_state_dir_delegates_to_the_single_production_helper() {
    let root = Path::new("/card");
    for platform in [Platform::Arcade, Platform::Neogeo, Platform::Gba] {
        assert_eq!(
            save_paths(root, platform, "mslug").state_dir,
            slot_store::state_dir(root, platform, "mslug"),
            "{platform:?} 的 state_dir 与 slot_store::state_dir 不一致（出现了第二份实现）"
        );
        assert_eq!(
            shown(&save_paths(root, platform, "mslug").state_dir),
            format!(
                "/card/States/{}/{}/mslug",
                platform.dir_name(),
                Core::default_for(platform).as_str()
            ),
            "{platform:?} 的核心名不是机台表的默认核心"
        );
    }
}

/// `arcade_buttons()` 与 `ARCADE_BUTTONS` 必须是同一份数据（布局不许二次手写）。
#[test]
fn the_layout_buttons_come_from_the_same_table() {
    assert_eq!(
        arcade_buttons(),
        ARCADE_BUTTONS,
        "arcade_buttons() 与 ARCADE_BUTTONS 不是同一份数据（布局会与文档/绘制脱节）"
    );
}
