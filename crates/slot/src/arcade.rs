//! 街机 / NeoGeo 主界面的状态（纯逻辑，不碰 `Draw`，可以脱离窗口单测）。
//!
//! 这一层只回答四个问题：**哪些板**（平台 + 筛选）、**选第几块**、**筛选条有哪些
//! 项**、**BIOS 在不在**。柜子怎么画、PCB 怎么摆属于 `slot-ui`，与这里无关。

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

use slot_store::arcade_dat::Catalog;
use slot_input::Btn;
use slot_store::{Cart, Platform};

/// 筛选条最多显示几个机板（`全部` 之外）；再多就挤不下顶栏了。
pub const MAX_SYSTEMS: usize = 5;

/// 一屏同时可见的 PCB 块数。
pub const WINDOW: usize = 3;

/// 封面网格的列数 / 行数 / 每页卡片数。
pub const GRID_COLS: usize = 3;
pub const GRID_ROWS: usize = 2;
pub const GRID_PAGE: usize = GRID_COLS * GRID_ROWS;

/// 网格里一张**卡带**的绘制宽度（高度跟着格子走）。
///
/// 封面是高宽相等的方图：卡片宽 97 去掉左右各 1px 的边框、再留 12px 标题条
/// 和 3px 金手指，剩下的封面区正好接近 95×95，封面不会左右留缝、也不会被拉宽。
pub const GRID_CARD_W: f32 = 97.0;

/// 插板动画时长（秒）：从卡槽到 attract 的消磁闪白。
pub const INSERT_SECS: f32 = 0.180;

/// 卡带落槽动画时长（秒）：从 PCB 架位落到卡槽，金手指先入。
pub const DOCK_SECS: f32 = 0.340;

/// 取消时卡带升出槽口、回到架位的时长（秒）。
pub const UNDOCK_SECS: f32 = 0.200;

/// 投币**限流**窗口（秒）：上一枚的 `coin_t` 还在倒数时拒绝下一次投币。
pub const COIN_SECS: f32 = 0.240;

/// 投币**动画**时长（秒）：金币落下 → 入槽火花 → 门框余光 → 「+1」淡出。
/// 比 [`COIN_SECS`] 长：连投手感仍按 0.24 s 判，动画自己慢慢收尾。
pub const COIN_ANIM_SECS: f32 = 0.550;

/// 最多累计几个 credit（面板上是两位数，9 是设计稿的上限）。
pub const MAX_CREDITS: u8 = 9;

/// `tick` 的 `dt` 上限。掉帧后一帧就可能跑完整个插板动画，插值会"跳"过去；
/// 夹住上限保证动画至少跨几帧。
pub const MAX_TICK: f32 = 0.05;

/// 阶段的**无载荷拷贝**：给 `ArcadeView` 当签名用。
///
/// `Stage` 里带着 `t` / `coin_t` / `blink` 这些每帧变量，放进视图会让"视图变了
/// 才重建纹理"每帧都成立；这里只留类别。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ArcadeStage {
    #[default]
    Main,
    /// 卡带正在从架位落到卡槽。
    Dock,
    /// 卡带正在升出卡槽。
    Undock,
    Inserting,
    Attract,
}

/// 街机主界面的阶段。
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stage {
    /// 浏览封面网格（卡槽是空的，卡带还在架上）。
    Main,
    /// 卡带落槽动画中（`t` 秒，0..[`DOCK_SECS`]）；落定后自动通电进入 attract。
    Dock { t: f32 },
    /// 卡带升出卡槽（`t` 秒，0..[`UNDOCK_SECS`]）。
    Undock { t: f32 },
    /// 卡槽通电：CRT 消磁闪白（`t` 秒，0..[`INSERT_SECS`]）。
    Inserting { t: f32 },
    /// 机台就绪：CRT 显示 attract，等投币 / START。
    Attract {
        credits: u8,
        /// 投币 token 的上浮计时，`> 0` 时画 token。
        coin_t: f32,
        /// 投币动画的剩余时间（0..[`COIN_ANIM_SECS`]）：金币 / 火花 / 余光都按它推进。
        coin_anim: f32,
        /// `INSERT COIN` 的闪烁相位（秒，取模 2.0；`< 0.5` 时亮）。
        blink: f32,
    },
}

impl Stage {
    pub fn kind(&self) -> ArcadeStage {
        match self {
            Stage::Main => ArcadeStage::Main,
            Stage::Dock { .. } => ArcadeStage::Dock,
            Stage::Undock { .. } => ArcadeStage::Undock,
            Stage::Inserting { .. } => ArcadeStage::Inserting,
            Stage::Attract { .. } => ArcadeStage::Attract,
        }
    }
}

/// 主界面的筛选：全部，或某个机板（`CPS-2` / `NEOGEO` …）。
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum ArcadeFilter {
    All,
    System(String),
}

impl ArcadeFilter {
    /// 顶栏 chip 上显示的文字；`None` 表示"按语言取 `全部`"。
    pub fn system(&self) -> Option<&str> {
        match self {
            ArcadeFilter::All => None,
            ArcadeFilter::System(name) => Some(name.as_str()),
        }
    }
}

/// 启动一套街机板所需要的一切（纯数据，`session` 拿它去开核心）。
///
/// 抽成纯函数的原因：真实核心在街机机上跑不了（宿主是 Windows，核心是
/// aarch64 Linux `.so`），"路径 / BIOS 目录 / canvas 选对了"只能用纯函数验，
/// 真实启动留给 Phase 7 真机。
#[derive(Clone, Debug, PartialEq)]
pub struct LaunchPlan {
    /// 交给核心的 cart：`rom` 指向 `Games/<平台>/<stem>.zip`。
    pub cart: Cart,
    /// 覆盖给核心的 system/BIOS 目录；`None` = 用默认的 `BIOS/`。
    pub system_dir: Option<PathBuf>,
    /// 载入前告知核心的帧尺寸。真实尺寸由 `av_info` 在 load 后给（Phase 7 真机核）。
    pub canvas: (u32, u32),
}

/// 街机包把 BIOS 放在 `BIOS/fbneo/`（`neogeo.zip` 等），模拟器默认目录是
/// `BIOS/`。
pub const FBNEO_BIOS_DIR: &str = "BIOS/fbneo";
/// 模拟器的默认 system 目录。
pub const DEFAULT_BIOS_DIR: &str = "BIOS";

/// The BIOS file FBNeo must find in the system directory to run NeoGeo at all.
const NEOGEO_BIOS_FILE: &str = "neogeo.zip";

/// The file a cabinet set lives in.
///
/// The shelf walks `Games/<platform>` recursively, so a card may keep sets flat
/// (`Games/Arcade/<stem>.zip`) or sorted into category folders
/// (`Games/Arcade/4P/<stem>.zip`).  The core gets whatever the scan would have
/// found, and a missing file still resolves to the flat path so the error
/// message names the usual place.
pub fn rom_path(root: &Path, platform: Platform, stem: &str) -> PathBuf {
    let flat = root
        .join("Games")
        .join(platform.dir_name())
        .join(format!("{stem}.zip"));
    if flat.is_file() {
        return flat;
    }
    match find_rom(&root.join("Games").join(platform.dir_name()), stem) {
        Some(found) => found,
        None => flat,
    }
}

/// Depth-first search for `<stem>.zip` under a platform folder.
fn find_rom(dir: &Path, stem: &str) -> Option<PathBuf> {
    let want = format!("{stem}.zip");
    let mut pending = vec![dir.to_path_buf()];
    while let Some(folder) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            match entry.file_type() {
                // Sub-folders are the point: a sorted card must still launch.
                Ok(kind) if kind.is_dir() => pending.push(path),
                Ok(_) => {
                    let matches = path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.eq_ignore_ascii_case(&want));
                    if matches {
                        return Some(path);
                    }
                }
                Err(_) => {}
            }
        }
    }
    None
}

pub fn launch_plan(root: &Path, platform: Platform, stem: &str, title: &str) -> LaunchPlan {
    let title = if title.trim().is_empty() {
        stem.to_string()
    } else {
        title.trim().to_string()
    };
    if !matches!(platform, Platform::Arcade | Platform::Neogeo) {
        return LaunchPlan {
            cart: Cart {
                platform,
                stem: stem.to_string(),
                rom: PathBuf::new(),
                label: None,
                title,
                code: String::new(),
                shell: None,
                model: Default::default(),
                front: None,
            },
            system_dir: None,
            canvas: platform.frame(),
        };
    }
    // 选 system 目录不能只看"目录是否存在"：FBNeo 自己会在 system 目录下建
    // `fbneo/{cheats,ips,romdata,samples}`，于是第二次开机时 `BIOS/fbneo` 就
    // 存在了——但它里面没有 `neogeo.zip`（那个在 `BIOS/` 根上）。以前据此
    // 切到 `BIOS/fbneo`，NeoGeo 就变成"没有 BIOS 的机台"：游戏能跑，但
    // `retro_serialize_size()` 永远是 0，存档和联机状态交换全部失效。
    //
    // 所以按"哪个目录真的有 BIOS"来选，都没有时才沿用旧的目录存在规则。
    let has_neogeo = |dir: &str| root.join(dir).join(NEOGEO_BIOS_FILE).is_file();
    let folder = if has_neogeo(FBNEO_BIOS_DIR) {
        FBNEO_BIOS_DIR
    } else if has_neogeo(DEFAULT_BIOS_DIR) {
        DEFAULT_BIOS_DIR
    } else if root.join(FBNEO_BIOS_DIR).is_dir() {
        FBNEO_BIOS_DIR
    } else {
        DEFAULT_BIOS_DIR
    };
    LaunchPlan {
        cart: Cart {
            platform,
            stem: stem.to_string(),
            rom: rom_path(root, platform, stem),
            label: None,
            title,
            code: String::new(),
            shell: None,
            model: Default::default(),
            front: None,
        },
        system_dir: Some(root.join(folder)),
        // 街机的 canvas 固定在 `slot_model` 的机台表里（Arcade 512×256、
        // NeoGeo 320×224）；真实尺寸由 `av_info` 在 load 之后覆盖。
        canvas: platform.frame(),
    }
}

/// 街机存档的两条路径。
///
/// **不自己拼路径**：`sram` 来自 `persist::sav_path`、`state_dir` 来自
/// `slot_store::state_dir`——两者都是生产在用的同一段逻辑，避免"测试断言的路径"
/// 与"生产写的路径"漂移。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavePaths {
    /// `<root>/Saves/<平台目录>/<stem>.sav`
    pub sram: PathBuf,
    /// `<root>/States/<平台目录>/<核心>/<stem>/`（ring 目录）
    pub state_dir: PathBuf,
}

/// 核心名**显式传入**（街机侧调用点写 `Core::default_for(platform)`）：不藏进函数里，
/// 是因为同平台多核心时"默认"与"实际"会分叉（见 `slot_store::state_dir` 的注释）。
///
/// 生产侧真正读写用的是 `persist::sav_path` / `App::ring()`，这个函数是给验收
/// 用例与 Phase 6 UI 的只读视图，所以非测试构建里没人调它。
#[allow(dead_code)]
pub(crate) fn save_paths(
    root: &Path,
    platform: Platform,
    core: slot_store::Core,
    stem: &str,
) -> SavePaths {
    SavePaths {
        sram: crate::persist::sav_path(root, platform, stem),
        state_dir: slot_store::state_dir(root, platform, core, stem),
    }
}

/// 六键表（B1..B6）。与 [`ARCADE_BUTTONS`] 同一个来源，给验收与 Phase 6 用。
pub fn arcade_buttons() -> [Btn; 6] {
    ARCADE_BUTTONS
}

/// MAME 习惯的六键顺序：B1..B6。
///
/// 这是**唯一来源**：`arcade_pad` 与绘制/文档都读它。顺序错了会把"拳"和"跳"
/// 对调，而且只看代码几乎发现不了——所以它是一条可以被断言的常量。
pub const ARCADE_BUTTONS: [Btn; 6] = [
    Btn::B,  // B1 轻拳
    Btn::Y,  // B2 重拳
    Btn::A,  // B3 轻脚
    Btn::X,  // B4 重脚
    Btn::L1, // B5
    Btn::R1, // B6
];

/// 街机按键表：六键 + START + SELECT（SELECT 就是投币）。
///
/// `None` = 这个物理键在街机布局里没有作用（L2/R2 等）。
pub fn arcade_pad(btn: Btn) -> Option<u16> {
    use slot_retro::ButtonMask;
    // 位置由表决定：`B1..B6` 分别落到 libretro 的 B/Y/A/X/L/R。
    // 这里**没有第二份 `[Btn::B, Btn::Y, …]` 字面量**——顺序只存在于
    // `ARCADE_BUTTONS`，测试断言它也等于 `PadLayout::Arcade.buttons()`。
    const BITS: [u16; 6] = [
        ButtonMask::B,
        ButtonMask::Y,
        ButtonMask::A,
        ButtonMask::X,
        ButtonMask::L,
        ButtonMask::R,
    ];
    if let Some(slot) = ARCADE_BUTTONS.iter().position(|candidate| *candidate == btn) {
        return Some(BITS[slot]);
    }
    Some(match btn {
        Btn::Start => ButtonMask::START,
        Btn::Select => ButtonMask::SELECT,
        _ => return None,
    })
}

/// 主界面的按键。与平台按键的映射放在 `app.rs`，这里只关心语义。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ArcadeKey {
    Left,
    Right,
    /// ↑/↓：封面网格里换一行。
    Up,
    Down,
    /// X：切换筛选。
    Filter,
    /// B：返回书架。
    Back,
    /// A / START / MENU：本阶段无动作。
    Insert,
    Service,
}

/// 一次按键产生的语义结果。`app.rs` 据此改 `Phase`。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ArcadeAction {
    None,
    /// A：把选中的卡带插进卡槽。
    Insert,
}

/// NeoGeo 的 BIOS 状态（Arcade 永远不需要）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BiosState {
    NotRequired,
    Present,
    Missing,
}

/// BIOS 只看这两条路径（与设计稿一致）；任一是"普通文件且长度 > 0"就算在。
pub const BIOS_PATHS: [&str; 2] = ["BIOS/fbneo/neogeo.zip", "BIOS/neogeo.zip"];

/// 单个 BIOS 相对路径是不是「普通文件且长度 > 0」。
pub fn bios_file_present(root: &Path, rel: &str) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(root.join(rel)) else {
        return false;
    };
    meta.file_type().is_file() && meta.len() > 0
}

/// 判定某个机种此刻的 BIOS 状态。
pub fn bios_state(root: &Path, platform: Platform) -> BiosState {
    if platform != Platform::Neogeo {
        return BiosState::NotRequired;
    }
    for rel in BIOS_PATHS {
        if bios_file_present(root, rel) {
            return BiosState::Present;
        }
    }
    BiosState::Missing
}

/// 3 块一屏的窗口：当前板尽量居中，首尾各留空位，永不越界。
pub fn visible_window(index: usize, len: usize) -> Range<usize> {
    if len == 0 {
        return 0..0;
    }
    let start = index.saturating_sub(1).min(len.saturating_sub(WINDOW));
    start..(start + WINDOW).min(len)
}

/// 封面网格的一页：当前选中项所在的那一页，最后一页可以不满。
pub fn grid_window(index: usize, len: usize) -> Range<usize> {
    if len == 0 {
        return 0..0;
    }
    let start = (index.min(len - 1) / GRID_PAGE) * GRID_PAGE;
    start..(start + GRID_PAGE).min(len)
}

/// 主界面状态机。
///
/// 不做 `Eq`：`Stage::Inserting{t}` / `Attract{coin_t, blink}` 里是浮点，只比较
/// 相等性（`PartialEq`）就够，`Eq` 会逼着把浮点换成定点，得不偿失。
#[derive(Clone, Debug, PartialEq)]
pub struct ArcadeScreen {
    pub platform: Platform,
    pub filter: ArcadeFilter,
    /// 当前选中的板，是该平台 + 当前筛选后的下标。
    pub index: usize,
    pub stage: Stage,
    /// FREE PLAY（默认开）：不投币也能 START；投币仍可听声音。
    pub free_play: bool,
    /// 上一次 START 因为核心缺失失败；CRT 上会挂一行红字。
    /// `insert()` / `start()` 成功 / `back()` 都会清掉。
    pub core_missing: bool,
    /// 简介框：长按 B 进入，↑↓ 逐行滚动，B 退出。
    pub intro_focus: bool,
    /// 简介框的起始行（视图里再夹紧到总行数内）。
    pub intro_scroll: usize,
}

impl ArcadeScreen {
    pub fn new(platform: Platform) -> ArcadeScreen {
        ArcadeScreen {
            platform,
            filter: ArcadeFilter::All,
            index: 0,
            stage: Stage::Main,
            // 默认投币：新卡/新机台先按"每局一枚币"，免费游玩要在服务门里开。
            free_play: false,
            core_missing: false,
            intro_focus: false,
            intro_scroll: 0,
        }
    }

    /// 离开机台（START 开局 / 开服务门）时给主界面拍的快照。
    ///
    /// 保留**机种 / 筛选 / 光标**——回来时该停在出发那块板上，不是全新机台；
    /// 但卡槽清空（`Main`、无币）、红字与简介框合上：回来是一次干净的待机。
    /// 调用方拿它当"回来时的初值"，阶段要另设（核心启动失败回 `Attract`）。
    pub fn parked(&self) -> ArcadeScreen {
        let mut screen = self.clone();
        screen.stage = Stage::Main;
        screen.core_missing = false;
        screen.intro_focus = false;
        screen.intro_scroll = 0;
        screen
    }

    /// 该平台 + 该筛选下的板子，保持 `carts` 原有顺序（scan 已按 set 名排好）。
    pub fn boards<'a>(&self, catalog: &Catalog, carts: &'a [Cart]) -> Vec<&'a Cart> {
        carts
            .iter()
            .filter(|cart| cart.platform == self.platform)
            .filter(|cart| match &self.filter {
                ArcadeFilter::All => true,
                ArcadeFilter::System(system) => catalog
                    .get(&cart.stem)
                    .or_else(|| catalog.get(&cart.stem.to_ascii_lowercase()))
                    .is_some_and(|entry| entry.system == *system),
            })
            .collect()
    }

    /// 筛选条上的机板名：按出现次数降序，同频按名字升序（结果稳定），最多
    /// [`MAX_SYSTEMS`] 个。`全部` 不在这里——它永远是第一项，由调用方加。
    pub fn systems(&self, catalog: &Catalog, carts: &[Cart]) -> Vec<String> {
        self.systems_all(catalog, carts)
            .into_iter()
            .take(MAX_SYSTEMS)
            .collect()
    }

    /// 和 [`Self::systems`] 同一套排序，但不截断。X 筛选弹窗要展示全部机板，
    /// 主界面不再常驻筛选条，所以弹窗可以用全量列表。
    pub fn systems_all(&self, catalog: &Catalog, carts: &[Cart]) -> Vec<String> {
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for cart in carts.iter().filter(|cart| cart.platform == self.platform) {
            let entry = catalog
                .get(&cart.stem)
                .or_else(|| catalog.get(&cart.stem.to_ascii_lowercase()));
            if let Some(entry) = entry {
                if !entry.system.is_empty() {
                    *counts.entry(entry.system.as_str()).or_default() += 1;
                }
            }
        }
        let mut ranked: Vec<(&str, usize)> = counts.into_iter().collect();
        ranked.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(right.0)));
        ranked
            .into_iter()
            .map(|(system, _)| system.to_string())
            .collect()
    }

    /// 循环下一块；空列表保持 0。
    ///
    /// - `Main`：只移动高亮，不自动落槽（落槽要用户按 A）；
    /// - 其它阶段不响应。
    pub fn select_next(&mut self, len: usize) {
        self.select_step(len, 1);
    }

    pub fn select_prev(&mut self, len: usize) {
        self.select_step(len, -1);
    }

    /// ↑/↓：在封面网格里换一行（一次跨 [`GRID_COLS`] 格）。
    pub fn select_row(&mut self, len: usize, down: bool) {
        self.select_step(
            len,
            if down {
                GRID_COLS as isize
            } else {
                -(GRID_COLS as isize)
            },
        );
    }

    fn select_step(&mut self, len: usize, step: isize) {
        if self.stage.kind() != ArcadeStage::Main {
            return;
        }
        if len == 0 {
            self.index = 0;
            return;
        }
        // 卡带轮播不绕回另一端：第一块再按 ← 停在原地，最后一块再按 →
        // 也停在原地。旧网格的循环选板只在两页之间方便，轮播里会让首尾
        // 视觉跳一大段。
        self.index = (self.index as isize + step).clamp(0, len as isize - 1) as usize;
    }

    /// 夹到 `0..len`；列表变短后（换筛选、库刷新）不会越界。
    pub fn set_index(&mut self, index: usize, len: usize) {
        self.index = if len == 0 { 0 } else { index.min(len - 1) };
    }

    /// `全部 → 各机板 → 全部`；切换后回到第一块。
    pub fn cycle_filter(&mut self, systems: &[String]) {
        if self.stage.kind() != ArcadeStage::Main {
            return;
        }
        let next = match &self.filter {
            ArcadeFilter::All => systems
                .first()
                .map(|system| ArcadeFilter::System(system.clone()))
                .unwrap_or(ArcadeFilter::All),
            ArcadeFilter::System(current) => {
                let position = systems.iter().position(|system| system == current);
                match position {
                    Some(index) if index + 1 < systems.len() => {
                        ArcadeFilter::System(systems[index + 1].clone())
                    }
                    // 已是最后一项（或该项已消失）→ 回到全部。
                    _ => ArcadeFilter::All,
                }
            }
        };
        self.filter = next;
        self.index = 0;
    }

    /// A：把选中的卡带插进卡槽。
    ///
    /// 只有 `Main` 且有板时成立；落槽动画结束后自动通电进入 attract（就绪），
    /// 用户接着按 START 就能开始游戏。
    pub fn insert(&mut self, boards: usize) -> bool {
        if self.stage.kind() != ArcadeStage::Main || boards == 0 {
            return false;
        }
        self.core_missing = false;
        self.stage = Stage::Dock { t: 0.0 };
        true
    }

    /// 主机模式桌面直接启动：跳过掌机端「插板 → 等 attract → 投币 → START」
    /// 的交互，把选中的板直接置为就绪的 `Attract` 并预置 1 个 credit，让随后
    /// 的 `arcade_start()` 能立即开核心；核心启动后这 1 个币会照常补给游戏。
    pub fn prepare_host_launch(&mut self, boards: usize) -> bool {
        if self.stage.kind() != ArcadeStage::Main || boards == 0 {
            return false;
        }
        self.core_missing = false;
        self.intro_focus = false;
        self.intro_scroll = 0;
        self.stage = Stage::Attract {
            credits: 1,
            coin_t: 0.0,
            coin_anim: 0.0,
            blink: 0.0,
        };
        true
    }

    /// 推进动画。`dt` 是秒，且夹在 [`MAX_TICK`] 以内。
    pub fn tick(&mut self, dt: f32) {
        let dt = dt.clamp(0.0, MAX_TICK);
        match &mut self.stage {
            Stage::Main => {}
            Stage::Dock { t } => {
                *t += dt;
                if *t >= DOCK_SECS {
                    // 插卡即就绪：落槽后直接消磁进入 attract，不用再按一次 A。
                    self.stage = Stage::Inserting { t: 0.0 };
                }
            }
            Stage::Undock { t } => {
                *t += dt;
                if *t >= UNDOCK_SECS {
                    self.stage = Stage::Main;
                }
            }
            Stage::Inserting { t } => {
                *t += dt;
                if *t >= INSERT_SECS {
                    // 进 attract 时把上一轮的 token / 闪烁相位清零，避免残留。
                    self.stage = Stage::Attract {
                        credits: 0,
                        coin_t: 0.0,
                        coin_anim: 0.0,
                        blink: 0.0,
                    };
                }
            }
            Stage::Attract {
                coin_t,
                coin_anim,
                blink,
                ..
            } => {
                *blink = (*blink + dt) % 2.0;
                *coin_t = (*coin_t - dt).max(0.0);
                *coin_anim = (*coin_anim - dt).max(0.0);
            }
        }
    }

    /// SELECT：投币。
    ///
    /// 规则（与 QA 的边界用例一致）：
    /// - 只在 `Attract` 生效；
    /// - **限流**：上一枚的 `coin_t` 还在倒数（`> 0`）时拒绝——`coin_t <= 0`
    ///   才接受，接受后重新填满 `COIN_SECS`；所以 `0.240` 恰好可以投第二枚；
    /// - **满员**：`credits == MAX_CREDITS` 时返回 `false`，且**不动 `coin_t`**
    ///   （不占掉限流窗口，玩家松手再按也不算"刚投过"）；
    /// - FREE PLAY 下照常接受、照常计数（设计稿：仍可投币听声音，只是 START
    ///   不消耗）。
    pub fn coin(&mut self) -> bool {
        match &mut self.stage {
            Stage::Attract {
                credits,
                coin_t,
                coin_anim,
                ..
            } => {
                if *credits >= MAX_CREDITS {
                    return false;
                }
                if *coin_t > 0.0 {
                    return false;
                }
                *credits += 1;
                *coin_t = COIN_SECS;
                *coin_anim = COIN_ANIM_SECS;
                true
            }
            _ => false,
        }
    }

    /// START：开始游戏。只在 Attract 生效；FREE PLAY 或有 credit 时成立。
    ///
    /// **不在这里启动核心**（那是 5b）：这里只回答"能不能开"以及扣不扣币。
    pub fn start(&mut self) -> bool {
        let free = self.free_play;
        match &mut self.stage {
            Stage::Attract { credits, .. } => {
                if free {
                    self.core_missing = false;
                    return true;
                }
                if *credits > 0 {
                    *credits -= 1;
                    self.core_missing = false;
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    /// B：就绪态（attract）→ 拔卡回架。
    ///
    /// `Attract` 里按 B 把卡带升出卡槽（回到 `Main` 空槽，重新挑游戏）；`Main`
    /// 里的 B 由 `app` 处理成退出街机（返回 `ArcadeAction::Back`），不在这里。
    pub fn back(&mut self) -> bool {
        match self.stage {
            Stage::Attract { .. } => {
                self.core_missing = false;
                self.stage = Stage::Undock { t: 0.0 };
                true
            }
            _ => false,
        }
    }

    pub fn stage(&self) -> ArcadeStage {
        self.stage.kind()
    }

    /// 现在能不能接受输入。
    ///
    /// 这是"插板动画期间所有输入无效"的**唯一闸门**：调用方（`app`）与验收都看
    /// 它，不必逐键列举。`Main`/`Attract` 为真，`Inserting` 为假。
    pub fn accepts_input(&self) -> bool {
        !self.is_busy()
    }

    pub fn free_play(&self) -> bool {
        self.free_play
    }

    /// 开关 FREE PLAY。关掉之后 `start()` 才会扣币（Phase 6 的服务门也用这里）。
    pub fn set_free_play(&mut self, on: bool) {
        self.free_play = on;
    }

    /// 上一次启动是不是因为核心缺失失败的。
    ///
    /// 字段仍是 `pub`（QA 的用例正在直接读它）；这个方法给 Phase 6 的服务门用，
    /// 将来字段要改名/改私有，调用方不必跟着动。
    pub fn core_missing(&self) -> bool {
        self.core_missing
    }

    /// 记一次"核心缺失"。`app` 在 `on_core_failed()`（且来源是街机）里调。
    pub fn note_core_missing(&mut self) {
        self.core_missing = true;
    }

    /// 已投的币数。只有 `Attract` 里有意义，其它阶段恒 0。
    pub fn credits(&self) -> u8 {
        match self.stage {
            Stage::Attract { credits, .. } => credits,
            _ => 0,
        }
    }

    /// 当前筛选项下标（`0` = 全部），给视图/顶栏 chip 用。
    pub fn filter_index(&self, systems: &[String]) -> usize {
        match self.filter.system() {
            None => 0,
            Some(system) => systems
                .iter()
                .position(|name| name == system)
                .map(|index| index + 1)
                .unwrap_or(0),
        }
    }

    /// 当前筛选下第 `index` 块板（没有就 `None`）。
    pub fn current<'a>(&self, catalog: &Catalog, carts: &'a [Cart]) -> Option<&'a Cart> {
        self.boards(catalog, carts).get(self.index).copied()
    }

    /// 插板 / 落槽 / 升出动画期间不接受任何输入。
    ///
    /// 写在状态机里而不是只写在 `app` 里：这是 `ArcadeScreen` 自己的不变量，
    /// 谁调用都该成立。`Main` / `Attract` 是稳定态，接受输入。
    pub fn is_busy(&self) -> bool {
        matches!(
            self.stage,
            Stage::Dock { .. } | Stage::Undock { .. } | Stage::Inserting { .. }
        )
    }

    /// 一块按键，返回语义动作；**只在这个结构上改状态**，不碰 `Phase`。
    ///
    /// `boards` 是当前筛选下的板数（`boards().len()`），`systems` 来自
    /// [`ArcadeScreen::systems`]，两者都由调用方先算好——这样这里可以脱离卡片
    /// 与 `Draw` 单测。
    ///
    /// `Main` 走这张表；`Dock`/`Undock`/`Inserting`/`Attract` 的键由 `app`
    /// 直接分派到 `insert/coin/start/back`，不经这里。
    pub fn key(
        &mut self,
        key: ArcadeKey,
        boards: usize,
        systems: &[String],
    ) -> ArcadeAction {
        match self.stage.kind() {
            ArcadeStage::Main => match key {
                ArcadeKey::Left => {
                    self.select_prev(boards);
                    ArcadeAction::None
                }
                ArcadeKey::Right => {
                    self.select_next(boards);
                    ArcadeAction::None
                }
                ArcadeKey::Up => {
                    self.select_row(boards, false);
                    ArcadeAction::None
                }
                ArcadeKey::Down => {
                    self.select_row(boards, true);
                    ArcadeAction::None
                }
                ArcadeKey::Filter => {
                    if self.stage.kind() == ArcadeStage::Main {
                        self.cycle_filter(systems);
                    }
                    ArcadeAction::None
                }
                // B 不再退出街机（换机种走 L1/R1），空槽里只吞掉按键。
                ArcadeKey::Back => ArcadeAction::None,
                ArcadeKey::Insert => ArcadeAction::Insert,
                ArcadeKey::Service => ArcadeAction::None,
            },
            _ => ArcadeAction::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slot_store::arcade_dat::Entry;

    fn cart(platform: Platform, stem: &str) -> Cart {
        Cart {
            platform,
            stem: stem.to_string(),
            rom: std::path::PathBuf::from(format!("Games/{}/{stem}.zip", platform.dir_name())),
            label: None,
            title: stem.to_string(),
            code: String::new(),
            shell: None,
            model: Default::default(),
            front: None,
        }
    }

    fn entry(set: &str, system: &str) -> Entry {
        Entry {
            set: set.to_string(),
            title: set.to_uppercase(),
            system: system.to_string(),
            year: String::new(),
            players: 1,
            orientation: Default::default(),
            parent: String::new(),
            is_bios: false,
        }
    }

    fn catalog(platform: Platform, entries: Vec<Entry>) -> Catalog {
        Catalog::from_entries(platform, entries)
    }

    fn arcade_carts() -> Vec<Cart> {
        vec![
            cart(Platform::Arcade, "sf2"),
            cart(Platform::Arcade, "ssf2"),
            cart(Platform::Arcade, "dino"),
            cart(Platform::Neogeo, "mslug"),
        ]
    }

    fn arcade_catalog() -> Catalog {
        catalog(
            Platform::Arcade,
            vec![
                entry("sf2", "CPS-1"),
                entry("ssf2", "CPS-2"),
                entry("dino", "CPS-1"),
            ],
        )
    }

    /// A sorted card keeps sets in category folders; the launch path has to
    /// find the same file the shelf walks to.
    #[test]
    fn a_categorised_rom_is_found_under_its_folder() {
        let root = std::env::temp_dir().join(format!(
            "linkslot-rom-find-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let folder = root.join("Games/Arcade/4P");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("captcomm.zip");
        std::fs::write(&file, b"rom").unwrap();

        let found = rom_path(&root, Platform::Arcade, "captcomm");
        assert_eq!(found, file, "分类目录里的游戏也要能找到");
        assert_eq!(launch_plan(&root, Platform::Arcade, "captcomm", "").cart.rom, file);

        // Flat still wins, and a set that is nowhere keeps the usual path.
        std::fs::write(root.join("Games/Arcade/dino.zip"), b"rom").unwrap();
        assert_eq!(
            rom_path(&root, Platform::Arcade, "dino"),
            root.join("Games/Arcade/dino.zip")
        );
        assert_eq!(
            rom_path(&root, Platform::Arcade, "missing"),
            root.join("Games/Arcade/missing.zip")
        );

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn boards_follow_the_filter() {
        let carts = arcade_carts();
        let catalog = arcade_catalog();
        let mut screen = ArcadeScreen::new(Platform::Arcade);

        let all: Vec<&str> = screen
            .boards(&catalog, &carts)
            .iter()
            .map(|cart| cart.stem.as_str())
            .collect();
        assert_eq!(all, vec!["sf2", "ssf2", "dino"], "全部要按 scan 顺序");

        screen.filter = ArcadeFilter::System("CPS-2".into());
        let cps2: Vec<&str> = screen
            .boards(&catalog, &carts)
            .iter()
            .map(|cart| cart.stem.as_str())
            .collect();
        assert_eq!(cps2, vec!["ssf2"]);

        // 换平台：看不到 Arcade 的板。
        let mut neogeo = ArcadeScreen::new(Platform::Neogeo);
        assert_eq!(neogeo.boards(&catalog, &carts).len(), 1);
        assert_eq!(neogeo.boards(&catalog, &carts)[0].stem, "mslug");
        neogeo.filter = ArcadeFilter::System("CPS-2".into());
        assert!(neogeo.boards(&catalog, &carts).is_empty());
    }

    #[test]
    fn selection_stops_at_both_ends() {
        let mut screen = ArcadeScreen::new(Platform::Arcade);
        screen.select_prev(3);
        assert_eq!(screen.index, 0, "从第一块往回走停在原地");
        screen.select_next(3);
        assert_eq!(screen.index, 1);
        screen.select_next(3);
        assert_eq!(screen.index, 2);
        screen.select_next(3);
        assert_eq!(screen.index, 2, "从末尾往前走停在原地");
        screen.select_next(3);
        assert_eq!(screen.index, 2);
        // 空列表不 panic，下标保持 0。
        screen.set_index(5, 0);
        assert_eq!(screen.index, 0);
        screen.select_next(0);
        assert_eq!(screen.index, 0);
        screen.select_prev(0);
        assert_eq!(screen.index, 0);
        // 列表变短时夹紧。
        screen.set_index(9, 4);
        assert_eq!(screen.index, 3);
    }

    #[test]
    fn cycling_filters_returns_to_all() {
        let carts = arcade_carts();
        let catalog = arcade_catalog();
        let mut screen = ArcadeScreen::new(Platform::Arcade);
        let systems = screen.systems(&catalog, &carts);
        assert_eq!(systems, vec!["CPS-1", "CPS-2"], "按频次降序");

        screen.index = 2;
        screen.cycle_filter(&systems);
        assert_eq!(screen.filter, ArcadeFilter::System("CPS-1".into()));
        assert_eq!(screen.index, 0, "切筛选要回到第一块");

        screen.cycle_filter(&systems);
        assert_eq!(screen.filter, ArcadeFilter::System("CPS-2".into()));

        screen.cycle_filter(&systems);
        assert_eq!(screen.filter, ArcadeFilter::All, "转一圈回到全部");

        // 没有任何 system 时，切换保持 All（不会卡在空筛选里）。
        screen.cycle_filter(&[]);
        assert_eq!(screen.filter, ArcadeFilter::All);
    }

    #[test]
    fn a_missing_dat_keeps_every_board_under_all() {
        let carts = arcade_carts();
        let catalog = Catalog::empty(Platform::Arcade);
        let mut screen = ArcadeScreen::new(Platform::Arcade);

        assert_eq!(screen.boards(&catalog, &carts).len(), 3);
        assert!(
            screen.systems(&catalog, &carts).is_empty(),
            "没有 DAT 就没有筛选条"
        );
        // 空筛选条下切筛选：仍然 All，板子不丢。
        screen.cycle_filter(&screen.systems(&catalog, &carts));
        assert_eq!(screen.filter, ArcadeFilter::All);
        assert_eq!(screen.boards(&catalog, &carts).len(), 3);
    }

    #[test]
    fn neogeo_bios_is_detected_in_both_locations() {
        let card = tempfile::tempdir().unwrap();
        let root = card.path();
        assert_eq!(bios_state(root, Platform::Neogeo), BiosState::Missing);
        assert_eq!(
            bios_state(root, Platform::Arcade),
            BiosState::NotRequired,
            "Arcade 不需要 BIOS"
        );

        // 0 字节的空壳不算。
        std::fs::create_dir_all(root.join("BIOS/neogeo")).unwrap();
        std::fs::write(root.join("BIOS/fbneo/neogeo.zip").join("x"), b"").ok();
        std::fs::create_dir_all(root.join("BIOS/fbneo")).unwrap();
        std::fs::write(root.join("BIOS/fbneo/neogeo.zip"), b"").unwrap();
        assert_eq!(bios_state(root, Platform::Neogeo), BiosState::Missing);

        // 标准位置。
        std::fs::write(root.join("BIOS/fbneo/neogeo.zip"), b"PK\x03\x04 bios").unwrap();
        assert_eq!(bios_state(root, Platform::Neogeo), BiosState::Present);

        // 老位置（直接放 BIOS/ 下）也要认。
        std::fs::remove_file(root.join("BIOS/fbneo/neogeo.zip")).unwrap();
        std::fs::write(root.join("BIOS/neogeo.zip"), b"PK\x03\x04 bios").unwrap();
        assert_eq!(bios_state(root, Platform::Neogeo), BiosState::Present);
    }

    #[test]
    fn the_grid_window_keeps_one_page_of_six() {
        assert_eq!(grid_window(0, 0), 0..0, "empty list");
        assert_eq!(grid_window(0, 5), 0..5, "short first page");
        assert_eq!(grid_window(5, 20), 0..6);
        assert_eq!(grid_window(6, 20), 6..12, "the cursor moved to page 2");
        assert_eq!(grid_window(19, 20), 18..20, "last page is short");
        assert_eq!(grid_window(99, 20), 18..20, "out-of-range cursor");
    }

    #[test]
    fn row_selection_steps_four() {
        let mut screen = ArcadeScreen::new(Platform::Arcade);
        screen.select_row(100, true);
        assert_eq!(screen.index, 3);
        screen.select_row(100, true);
        assert_eq!(screen.index, 6);
        screen.select_row(100, false);
        assert_eq!(screen.index, 3);
        assert_eq!(
            screen.stage(),
            ArcadeStage::Main,
            "Main 里换选中项只移动高亮，不换相位"
        );
    }

    #[test]
    fn the_window_keeps_three_boards_in_view() {
        assert_eq!(visible_window(0, 0), 0..0, "空列表");
        assert_eq!(visible_window(0, 1), 0..1, "只有一块时不越界");
        assert_eq!(visible_window(1, 2), 0..2);
        assert_eq!(visible_window(0, 10), 0..3, "第一块：左边留空");
        assert_eq!(visible_window(1, 10), 0..3, "第二块仍然从 0 起");
        assert_eq!(visible_window(4, 10), 3..6, "中间：选中块居中");
        assert_eq!(visible_window(9, 10), 7..10, "最后一块：右边留空");
    }

    #[test]
    fn keys_map_to_actions_without_touching_the_other_screen() {
        let systems = vec!["CPS-1".to_string(), "CPS-2".to_string()];
        let mut screen = ArcadeScreen::new(Platform::Arcade);
        screen.index = 1;

        assert_eq!(screen.key(ArcadeKey::Left, 3, &systems), ArcadeAction::None);
        assert_eq!(screen.index, 0);
        assert_eq!(screen.key(ArcadeKey::Right, 3, &systems), ArcadeAction::None);
        assert_eq!(screen.index, 1);
        assert_eq!(
            screen.key(ArcadeKey::Back, 3, &systems),
            ArcadeAction::None,
            "B 不再退出街机"
        );
        assert_eq!(
            screen.key(ArcadeKey::Insert, 3, &systems),
            ArcadeAction::Insert,
            "空槽里 A 是插板"
        );
        assert_eq!(
            screen.key(ArcadeKey::Service, 3, &systems),
            ArcadeAction::None,
            "START 本阶段 no-op"
        );
        // A / START / Y / B 都不改选中项与筛选。
        assert_eq!(screen.index, 1);
        assert_eq!(screen.filter, ArcadeFilter::All);

        assert_eq!(screen.key(ArcadeKey::Filter, 3, &systems), ArcadeAction::None);
        assert_eq!(screen.filter, ArcadeFilter::System("CPS-1".into()));
        assert_eq!(screen.index, 0);
    }

    // ---------------------------------------------------------------- 启动计划（5b-1）

    #[test]
    fn the_launch_plan_points_at_the_zip_in_the_platform_folder() {
        let card = tempfile::tempdir().unwrap();
        let root = card.path();
        for platform in [Platform::Arcade, Platform::Neogeo] {
            let plan = launch_plan(root, platform, "mslug", "Metal Slug");
            assert_eq!(plan.cart.platform, platform);
            assert_eq!(plan.cart.stem, "mslug");
            assert_eq!(plan.cart.title, "Metal Slug");
            assert_eq!(plan.cart.code, "", "ZIP 没有卡带代码");
            assert_eq!(
                plan.cart.rom,
                root.join("Games").join(platform.dir_name()).join("mslug.zip"),
                "ROM 必须指向该平台目录下的 zip"
            );
        }
        // 没有标题时退回 stem。
        let plan = launch_plan(root, Platform::Arcade, "sf2", "  ");
        assert_eq!(plan.cart.title, "sf2");
    }

    #[test]
    fn a_fbneo_pack_puts_the_bios_folder_first() {
        let card = tempfile::tempdir().unwrap();
        let root = card.path();

        // 只有 BIOS/neogeo.zip（老布局）→ 退回 BIOS/。
        std::fs::create_dir_all(root.join("BIOS")).unwrap();
        std::fs::write(root.join("BIOS/neogeo.zip"), b"PK").unwrap();
        assert_eq!(
            launch_plan(root, Platform::Neogeo, "mslug", "").system_dir,
            Some(root.join("BIOS"))
        );

        // 什么都没有 → 仍然给 BIOS/（让核心自己报缺，而不是我们不传）。
        std::fs::remove_file(root.join("BIOS/neogeo.zip")).unwrap();
        assert_eq!(
            launch_plan(root, Platform::Neogeo, "mslug", "").system_dir,
            Some(root.join("BIOS"))
        );

        // `BIOS/fbneo` 是个**文件**（不是目录）→ 仍然退回 BIOS/。
        std::fs::write(root.join("BIOS/fbneo"), b"not a dir").unwrap();
        assert_eq!(
            launch_plan(root, Platform::Neogeo, "mslug", "").system_dir,
            Some(root.join("BIOS")),
            "同名文件不能当 BIOS 目录"
        );
        std::fs::remove_file(root.join("BIOS/fbneo")).unwrap();

        // 有 BIOS/fbneo/neogeo.zip → 优先 BIOS/fbneo/。
        std::fs::create_dir_all(root.join("BIOS/fbneo")).unwrap();
        std::fs::write(root.join("BIOS/fbneo/neogeo.zip"), b"PK").unwrap();
        assert_eq!(
            launch_plan(root, Platform::Neogeo, "mslug", "").system_dir,
            Some(root.join("BIOS/fbneo"))
        );
        assert_eq!(
            launch_plan(root, Platform::Arcade, "sf2", "").system_dir,
            Some(root.join("BIOS/fbneo")),
            "街机与 NeoGeo 共用 FBNeo 的 BIOS 目录"
        );
    }

    /// FBNeo 自己会在 system 目录下建 `fbneo/{cheats,ips,romdata,samples}`。
    /// 于是第二次开机时 `BIOS/fbneo` 就存在了，但里面**没有** `neogeo.zip`
    /// （那个在 `BIOS/` 根上）。以前据此切到 `BIOS/fbneo`，NeoGeo 就成了
    /// "没有 BIOS 的机台"：游戏能跑，但 `retro_serialize_size()` 恒为 0，
    /// 存档与联机状态交换全部失效。
    #[test]
    fn an_auto_created_fbneo_folder_does_not_hide_the_bios_zip() {
        let card = tempfile::tempdir().unwrap();
        let root = card.path();
        std::fs::create_dir_all(root.join("BIOS")).unwrap();
        std::fs::write(root.join("BIOS/neogeo.zip"), b"PK").unwrap();
        // 核心第一次运行后自己建出来的目录，只有子文件夹，没有 BIOS。
        for sub in ["cheats", "ips", "romdata", "samples"] {
            std::fs::create_dir_all(root.join("BIOS/fbneo").join(sub)).unwrap();
        }
        assert_eq!(
            launch_plan(root, Platform::Neogeo, "mslug", "").system_dir,
            Some(root.join("BIOS")),
            "有 BIOS 的那一层才是 system 目录"
        );

        // 真把 BIOS 放进 `BIOS/fbneo/` 了，就按旧的偏好用它。
        std::fs::write(root.join("BIOS/fbneo/neogeo.zip"), b"PK").unwrap();
        assert_eq!(
            launch_plan(root, Platform::Neogeo, "mslug", "").system_dir,
            Some(root.join("BIOS/fbneo"))
        );
    }

    #[test]
    fn arcade_and_neogeo_get_their_own_canvas() {
        let card = tempfile::tempdir().unwrap();
        let root = card.path();
        // 与 `slot_model` 的机台表一致；真实尺寸由 `av_info` 在 load 后给。
        // 柜子画布取 512×256 是为了装下 PGM（448×224）这类宽板子——画布比板子
        // 窄的时候 wrapper 会把右边切掉（三国战记就是这么缺的）。
        assert_eq!(
            launch_plan(root, Platform::Arcade, "sf2", "").canvas,
            (512, 256)
        );
        assert_eq!(
            launch_plan(root, Platform::Neogeo, "mslug", "").canvas,
            (320, 224)
        );
    }

    #[test]
    fn core_missing_is_recorded_and_cleared_by_the_next_action() {
        let mut screen = attracted();
        screen.free_play = true;
        screen.note_core_missing();
        assert!(screen.core_missing, "失败要留一行红字");
        // START 成功（FREE PLAY）就清掉。
        assert!(screen.start());
        assert!(!screen.core_missing, "重新开一次应当清掉");

        screen.note_core_missing();
        assert!(screen.back(), "回 Main");
        assert!(!screen.core_missing, "back() 也要清");
    }

    // ---------------------------------------------------------------- 存档 / 按键（5b-2）

    #[test]
    fn arcade_saves_live_under_their_own_platform() {
        let card = tempfile::tempdir().unwrap();
        let root = card.path();
        let arcade = save_paths(root, Platform::Arcade, slot_store::Core::default_for(Platform::Arcade), "sf2");
        let neogeo = save_paths(root, Platform::Neogeo, slot_store::Core::default_for(Platform::Neogeo), "sf2");
        let gba = save_paths(root, Platform::Gba, slot_store::Core::default_for(Platform::Gba), "sf2");

        // 目录名来自 `platform.dir_name()`，与 `Games/` 一致。
        assert_eq!(arcade.sram, root.join("Saves/Arcade/sf2.sav"));
        assert_eq!(neogeo.sram, root.join("Saves/NeoGeo/sf2.sav"));
        assert_eq!(gba.sram, root.join("Saves/GBA/sf2.sav"));
        // 同一个 stem、三个平台，互不覆盖。
        assert_ne!(arcade.sram, neogeo.sram);
        assert_ne!(arcade.sram, gba.sram, "街机存档不能落进卡带目录");
        // 即时存档是 ring 目录：`States/<平台>/<核心>/<stem>/`。
        assert_eq!(arcade.state_dir, root.join("States/Arcade/fbneo/sf2"));
        assert_eq!(gba.state_dir, root.join("States/GBA/mgba/sf2"));
        assert_ne!(arcade.state_dir, gba.state_dir);
    }

    #[test]
    fn the_arcade_pad_maps_six_buttons_and_the_coin_key() {
        // 顺序就是 B1..B6；顺序错了会把"拳"和"跳"对调。
        assert_eq!(
            ARCADE_BUTTONS,
            [Btn::B, Btn::Y, Btn::A, Btn::X, Btn::L1, Btn::R1]
        );
        use slot_retro::ButtonMask;
        assert_eq!(arcade_pad(Btn::B), Some(ButtonMask::B), "B1");
        assert_eq!(arcade_pad(Btn::Y), Some(ButtonMask::Y), "B2");
        assert_eq!(arcade_pad(Btn::A), Some(ButtonMask::A), "B3");
        assert_eq!(arcade_pad(Btn::X), Some(ButtonMask::X), "B4");
        assert_eq!(arcade_pad(Btn::L1), Some(ButtonMask::L), "B5");
        assert_eq!(arcade_pad(Btn::R1), Some(ButtonMask::R), "B6");
        assert_eq!(arcade_pad(Btn::Start), Some(ButtonMask::START));
        assert_eq!(arcade_pad(Btn::Select), Some(ButtonMask::SELECT), "投币");
        // 方向键不在六键表里，但仍是方向。
        assert_eq!(arcade_pad(Btn::Up), None, "方向走另一条分支");
        assert_eq!(arcade_pad(Btn::Menu), None, "MENU 不该被当成游戏键");
    }

    /// 六键顺序只有一份：常量表 == 布局的 `buttons()`。
    #[test]
    fn the_button_table_and_the_layout_share_one_source() {
        use crate::input::PadLayout;
        assert_eq!(arcade_buttons(), ARCADE_BUTTONS);
        assert_eq!(PadLayout::Arcade.buttons(), &ARCADE_BUTTONS[..]);
        assert!(PadLayout::Default.buttons().is_empty(), "卡带没有六键概念");
        // 恰好 6 项、无重复。
        assert_eq!(ARCADE_BUTTONS.len(), 6);
        for (index, btn) in ARCADE_BUTTONS.iter().enumerate() {
            assert!(
                !ARCADE_BUTTONS[index + 1..].contains(btn),
                "{btn:?} 在六键表里出现了两次"
            );
        }
    }

    #[test]
    fn a_cartridge_cart_keeps_the_old_mapping() {
        use crate::input::PadLayout;
        // 方向键：两种布局都必须能走（街机表本身不接管方向，`Pad` 会退回卡带表）。
        let mut default = crate::input::Pad::default();
        default.apply_for(slot_input::Action::GbaDown(Btn::Up), PadLayout::Default);
        let mut arcade = crate::input::Pad::default();
        arcade.apply_for(slot_input::Action::GbaDown(Btn::Up), PadLayout::Arcade);
        assert_eq!(default.mask(), arcade.mask(), "方向键在街机布局里不能丢");
        assert_ne!(arcade.mask(), slot_retro::ButtonMask(0));

        // 六键表只声明那 8 个键：方向与 L2/R2 都不归它管。
        assert_eq!(arcade_pad(Btn::Up), None, "方向走另一条分支");
        assert_eq!(arcade_pad(Btn::L2), None);
        assert_eq!(arcade_pad(Btn::R2), None);

        // 卡带布局不受街机表影响：同一颗键在两张表里落到同一位。
        for btn in [Btn::A, Btn::B, Btn::X, Btn::Y, Btn::L1, Btn::R1, Btn::Start] {
            let mut default = crate::input::Pad::default();
            default.apply_for(slot_input::Action::GbaDown(btn), PadLayout::Default);
            let mut arcade = crate::input::Pad::default();
            arcade.apply_for(slot_input::Action::GbaDown(btn), PadLayout::Arcade);
            assert_eq!(
                default.mask(),
                arcade.mask(),
                "{btn:?} 在两种布局里应当落到同一位"
            );
            assert_ne!(default.mask(), slot_retro::ButtonMask(0));
        }
    }

    #[test]
    fn loading_state_uses_the_same_path_it_saved() {
        let card = tempfile::tempdir().unwrap();
        let root = card.path();
        // 写一份 SRAM 到"生产会读的那个位置"，再用同一个纯函数算回来。
        let plan = save_paths(root, Platform::Arcade, slot_store::Core::default_for(Platform::Arcade), "dino");
        std::fs::create_dir_all(plan.sram.parent().unwrap()).unwrap();
        std::fs::write(&plan.sram, b"SRAM").unwrap();
        assert_eq!(
            crate::persist::read_sav(root, Platform::Arcade, "dino"),
            Some(b"SRAM".to_vec()),
            "读档路径必须与 `save_paths` 算出的写档路径一致"
        );
        // 即时存档目录也走同一个函数。
        assert_eq!(
            save_paths(root, Platform::Arcade, slot_store::Core::default_for(Platform::Arcade), "dino")
                .state_dir,
            slot_store::state_dir(root, Platform::Arcade, slot_store::Core::Fbneo, "dino")
        );
    }

    // ---------------------------------------------------------------- 阶段机（5a）

    /// 插卡后走完落槽 + 消磁：`insert` → Dock → Inserting → Attract（就绪）。
    ///
    /// 注意 `tick` 会夹 `dt` 上限（[`MAX_TICK`]），所以不能一次 `tick(0.5)`
    /// 就跳过去——那正是"掉帧不能一帧跑完动画"的保证。
    fn attracted() -> ArcadeScreen {
        let mut screen = ArcadeScreen::new(Platform::Arcade);
        assert!(screen.insert(1), "Main + 有板 → 开始插卡");
        for _ in 0..60 {
            screen.tick(1.0 / 60.0);
            if screen.stage() == ArcadeStage::Attract {
                return screen;
            }
        }
        panic!("60 帧（1s）还没进 attract");
    }

    #[test]
    fn inserting_the_cart_takes_it_straight_to_the_ready_state() {
        let mut screen = ArcadeScreen::new(Platform::Arcade);
        assert!(screen.insert(3), "Main + 有板 → 开始插卡");
        assert_eq!(screen.stage(), ArcadeStage::Dock);

        // dt 被夹到 MAX_TICK：一帧 0.1s 只推进 0.05s。
        screen.tick(0.1);
        match screen.stage {
            Stage::Dock { t } => assert!((t - MAX_TICK).abs() < 1e-6, "dt 没夹上限：{t}"),
            other => panic!("still docking: {other:?}"),
        }

        // 落槽 0.34s 后**自动**消磁，不用再按一次 A。
        for _ in 0..6 {
            screen.tick(0.05); // 0.05 + 0.30 = 0.35 ≥ 0.34
        }
        assert_eq!(screen.stage(), ArcadeStage::Inserting);

        // 消磁 0.18s → attract（就绪）。
        for _ in 0..4 {
            screen.tick(0.05);
        }
        assert_eq!(screen.stage(), ArcadeStage::Attract, "200ms 之后进 attract");
        match screen.stage {
            Stage::Attract {
                credits,
                coin_t,
                coin_anim,
                blink,
            } => {
                assert_eq!(credits, 0);
                assert_eq!(coin_t, 0.0);
                assert_eq!(coin_anim, 0.0);
                assert_eq!(blink, 0.0);
            }
            _ => panic!("attract"),
        }

        // 没有板的列表插不进去。
        let mut idle = ArcadeScreen::new(Platform::Arcade);
        assert!(!idle.insert(0));
        assert_eq!(idle.stage(), ArcadeStage::Main);

        // 掉帧也要夹住：一帧给 5 秒也只推进 MAX_TICK。
        let mut screen = ArcadeScreen::new(Platform::Arcade);
        screen.insert(1);
        screen.tick(5.0);
        match screen.stage {
            Stage::Dock { t } => assert!(t <= MAX_TICK + 1e-6, "dt 没夹上限：{t}"),
            _ => panic!("一帧不该跑完整个动画"),
        }
    }

    #[test]
    fn no_input_is_accepted_while_the_cart_moves() {
        let mut screen = ArcadeScreen::new(Platform::Arcade);
        screen.index = 1;
        let systems = vec!["CPS-1".to_string()];
        screen.insert(3);
        assert_eq!(screen.stage(), ArcadeStage::Dock);

        assert!(!screen.coin(), "落槽时不能投币");
        assert!(!screen.start(), "落槽时不能开始");
        assert!(!screen.back(), "落槽时不能返回");
        screen.select_next(3);
        assert_eq!(screen.index, 1, "落槽时不能换板");
        screen.cycle_filter(&systems);
        assert_eq!(screen.filter, ArcadeFilter::All, "落槽时不能换筛选");
        assert_eq!(
            screen.key(ArcadeKey::Filter, 3, &systems),
            ArcadeAction::None,
            "落槽时按键表整体失效"
        );
        assert_eq!(screen.index, 1);
        assert_eq!(screen.stage(), ArcadeStage::Dock);
    }

    /// 选板只换高亮：默认不插卡，等用户按 A。
    #[test]
    fn selecting_does_not_insert_by_itself() {
        let mut screen = ArcadeScreen::new(Platform::Arcade);
        assert_eq!(screen.stage(), ArcadeStage::Main);

        screen.select_next(5);
        assert_eq!(screen.stage(), ArcadeStage::Main, "选板不自动插卡");
        for _ in 0..60 {
            screen.tick(1.0 / 60.0);
        }
        assert_eq!(screen.stage(), ArcadeStage::Main, "等多久都不会自己插");
        screen.select_row(5, true);
        assert_eq!(screen.stage(), ArcadeStage::Main);
        assert_eq!(screen.index, 4, "↓ 从 1 跨 3 格到 4");
    }

    /// attract 里 B 先拔卡，拔完回空槽；空槽里 B 不再退出街机。
    #[test]
    fn b_ejects_the_cart() {
        let mut screen = attracted();
        assert!(screen.back(), "attract 里 B 是拔卡");
        assert_eq!(screen.stage(), ArcadeStage::Undock);
        assert_eq!(
            screen.key(ArcadeKey::Back, 3, &[]),
            ArcadeAction::None,
            "拔卡动画中按键表失效"
        );
        for _ in 0..16 {
            screen.tick(1.0 / 60.0);
        }
        assert_eq!(screen.stage(), ArcadeStage::Main);
        assert_eq!(
            screen.key(ArcadeKey::Back, 3, &[]),
            ArcadeAction::None,
            "空槽里 B 不再退出街机（换机种走 L1/R1）"
        );
    }

    /// 卡在槽里（attract）时，←/→ 归机台控制，不再换板。
    #[test]
    fn the_board_list_does_not_move_once_the_cart_is_in() {
        let mut screen = attracted();
        screen.select_next(3);
        assert_eq!(screen.index, 0, "attract 里 ←/→ 不换板");
        assert_eq!(screen.stage(), ArcadeStage::Attract);
    }

    /// 投一枚币并把限流窗口走完（`coin()` 只有在 `coin_t <= 0` 时才接受）。
    fn coin_after_window(screen: &mut ArcadeScreen) -> bool {
        for _ in 0..8 {
            screen.tick(COIN_SECS.max(MAX_TICK) / 8.0);
        }
        screen.coin()
    }

    /// 投币动画比限流窗口长：能连投，但画面上的金币/火花不会互相掐断。
    #[test]
    fn the_coin_animation_outlives_the_rate_limit() {
        let mut screen = attracted();
        assert!(screen.coin());
        match screen.stage {
            Stage::Attract {
                credits,
                coin_t,
                coin_anim,
                ..
            } => {
                assert_eq!(credits, 1);
                assert_eq!(coin_t, COIN_SECS, "限流窗口");
                assert_eq!(coin_anim, COIN_ANIM_SECS, "动画从头开始");
            }
            _ => panic!("attract"),
        }
        assert!(COIN_ANIM_SECS > COIN_SECS, "动画必须比限流窗口长");
        // 限流窗口走完：还能再投，但上一枚的动画仍在放。
        for _ in 0..8 {
            screen.tick(COIN_SECS.max(MAX_TICK) / 8.0);
        }
        match screen.stage {
            Stage::Attract {
                coin_t, coin_anim, ..
            } => {
                assert_eq!(coin_t, 0.0, "限流窗口已经走完");
                assert!(coin_anim > 0.0, "动画还在放");
            }
            _ => panic!("attract"),
        }
        assert!(screen.coin(), "限流窗口过了就能连投");
        // 动画跑完归零（不会停在中间）。
        for _ in 0..24 {
            screen.tick(0.05);
        }
        match screen.stage {
            Stage::Attract { coin_anim, .. } => assert_eq!(coin_anim, 0.0),
            _ => panic!("attract"),
        }
    }

    #[test]
    fn coins_stop_at_nine() {
        let mut screen = attracted();
        for index in 0..MAX_CREDITS {
            assert!(coin_after_window(&mut screen), "第 {} 枚应当被接受", index + 1);
        }
        match screen.stage {
            Stage::Attract { credits, coin_t, .. } => {
                assert_eq!(credits, MAX_CREDITS);
                assert_eq!(coin_t, COIN_SECS, "每次被接受的投币都要重放 token 动画");
            }
            _ => panic!("attract"),
        }
        // 满员之后的三枚：拒绝，且不动 coin_t（不占限流窗口）。
        for _ in 0..3 {
            assert!(!coin_after_window(&mut screen), "满 9 枚后应当拒绝");
        }
        match screen.stage {
            Stage::Attract { credits, coin_t, .. } => {
                assert_eq!(credits, MAX_CREDITS);
                assert_eq!(coin_t, 0.0, "被拒的投币不该重置限流窗口");
            }
            _ => panic!("attract"),
        }
        // Main 里投币无效。
        let mut main = ArcadeScreen::new(Platform::Arcade);
        assert!(!main.coin());
    }

    #[test]
    fn free_play_starts_without_a_credit() {
        let mut screen = attracted();
        screen.free_play = true;
        assert!(screen.free_play(), "免费游玩已开");
        assert!(screen.start(), "FREE PLAY 下不投币也能开");
        match screen.stage {
            Stage::Attract { credits, .. } => assert_eq!(credits, 0, "FREE PLAY 不扣币"),
            _ => panic!("attract"),
        }
        assert_eq!(screen.stage(), ArcadeStage::Attract, "5a 不离开 attract");
    }

    #[test]
    fn a_credit_is_spent_when_the_coin_slot_is_on() {
        let mut screen = attracted();
        screen.free_play = false;
        assert!(!screen.start(), "没币不能开");
        assert_eq!(screen.stage(), ArcadeStage::Attract, "失败要留在 attract");

        assert!(coin_after_window(&mut screen));
        assert!(coin_after_window(&mut screen));
        match screen.stage {
            Stage::Attract { credits, .. } => assert_eq!(credits, 2),
            _ => panic!("attract"),
        }
        assert!(screen.start(), "有币就能开");
        match screen.stage {
            Stage::Attract { credits, .. } => assert_eq!(credits, 1, "START 扣一枚"),
            _ => panic!("attract"),
        }
    }

    #[test]
    fn back_ejects_and_the_next_insert_restarts_with_no_credits() {
        let mut screen = attracted();
        coin_after_window(&mut screen);
        coin_after_window(&mut screen);
        assert!(screen.back());
        assert_eq!(screen.stage(), ArcadeStage::Undock, "先拔卡，不直接跳回列表");
        for _ in 0..16 {
            screen.tick(1.0 / 60.0);
        }
        assert_eq!(screen.stage(), ArcadeStage::Main, "拔完回到空槽列表");
        assert_eq!(screen.credits(), 0, "离开 attract 币数归 0");
        // 再插一次：credits 从 0 起，不带上一轮的币与 token。
        assert!(screen.insert(3));
        for _ in 0..40 {
            screen.tick(1.0 / 60.0);
        }
        match screen.stage {
            Stage::Attract { credits, coin_t, .. } => {
                assert_eq!(credits, 0);
                assert_eq!(coin_t, 0.0);
            }
            other => panic!("insert 后应直接进 attract: {other:?}"),
        }
        // Main 里 back() 无效。
        let mut main = ArcadeScreen::new(Platform::Arcade);
        assert!(!main.back());
    }

    /// 三个公开入口：闸门 / FREE PLAY 开关 / 币数读取。
    #[test]
    fn the_three_accessors_report_the_stage_faithfully() {
        let mut screen = ArcadeScreen::new(Platform::Arcade);
        assert!(screen.accepts_input(), "Main 收输入");
        assert_eq!(screen.credits(), 0);
        assert!(!screen.free_play(), "默认投币游玩");

        // 插卡：Dock + Inserting 全程不收输入，落定后（Attract）收。
        assert!(screen.insert(2));
        assert_eq!(screen.stage(), ArcadeStage::Dock);
        assert!(!screen.accepts_input(), "落槽期间不收输入");
        assert!(screen.is_busy(), "两套闸门必须同向");
        for _ in 0..40 {
            screen.tick(1.0 / 60.0);
        }
        assert_eq!(screen.stage(), ArcadeStage::Attract);
        assert!(screen.accepts_input(), "attract 收输入");

        screen.set_free_play(false);
        assert!(!screen.free_play(), "set_free_play 生效");
        assert_eq!(screen.credits(), 0);
        coin_after_window(&mut screen);
        coin_after_window(&mut screen);
        assert_eq!(screen.credits(), 2, "credits() 能读到 Attract 的币数");
        screen.back();
        assert_eq!(screen.credits(), 0, "离开 attract 后币数归 0");
    }

    #[test]
    fn an_empty_filter_list_shows_no_boards_and_does_not_panic() {
        let carts = arcade_carts();
        let catalog = arcade_catalog();
        let mut screen = ArcadeScreen::new(Platform::Arcade);
        screen.filter = ArcadeFilter::System("CAVE".into());
        assert!(screen.boards(&catalog, &carts).is_empty());
        assert!(screen.current(&catalog, &carts).is_none());
        screen.select_next(0);
        assert_eq!(screen.index, 0);
        assert_eq!(visible_window(0, 0), 0..0);
    }

    /// 开局快照：板与筛选跟着走，卡槽与红字清空。
    #[test]
    fn the_parked_snapshot_keeps_the_board_and_empties_the_slot() {
        let mut screen = attracted();
        coin_after_window(&mut screen);
        screen.filter = ArcadeFilter::System("CPS-2".into());
        screen.index = 7;
        screen.note_core_missing();
        screen.intro_focus = true;
        screen.intro_scroll = 3;
        screen.free_play = false;

        let parked = screen.parked();
        assert_eq!(parked.platform, screen.platform);
        assert_eq!(
            parked.filter,
            ArcadeFilter::System("CPS-2".into()),
            "筛选要跟着回来"
        );
        assert_eq!(parked.index, 7, "光标停在出发那块板");
        assert_eq!(parked.stage(), ArcadeStage::Main, "回来时卡槽是空的");
        assert_eq!(parked.credits(), 0, "上一轮的币不带回来");
        assert!(!parked.core_missing, "红字不留到下一次");
        assert!(!parked.intro_focus);
        assert_eq!(parked.intro_scroll, 0);
        assert!(!parked.free_play, "FREE PLAY 是设置，不是这一局的状态");

        // 快照是拷贝：原屏继续跑动画也不会把快照改掉。
        screen.tick(1.0);
        assert_eq!(screen.stage(), ArcadeStage::Attract);
        assert_eq!(parked.stage(), ArcadeStage::Main);
    }
}
