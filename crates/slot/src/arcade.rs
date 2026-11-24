//! 街机 / NeoGeo 主界面的状态（纯逻辑，不碰 `Draw`，可以脱离窗口单测）。
//!
//! 这一层只回答四个问题：**哪些板**（平台 + 筛选）、**选第几块**、**筛选条有哪些
//! 项**、**BIOS 在不在**。柜子怎么画、PCB 怎么摆属于 `slot-ui`，与这里无关。

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::Path;

use slot_store::arcade_dat::Catalog;
use slot_store::{Cart, Platform};

/// 筛选条最多显示几个机板（`全部` 之外）；再多就挤不下顶栏了。
pub const MAX_SYSTEMS: usize = 5;

/// 一屏同时可见的 PCB 块数。
pub const WINDOW: usize = 3;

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

/// 主界面的按键。与平台按键的映射放在 `app.rs`，这里只关心语义。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ArcadeKey {
    Left,
    Right,
    /// X：切换筛选。
    Filter,
    /// Y：切换当前板的收藏。
    Favorite,
    /// B：返回书架。
    Back,
    /// A / START / MENU：本阶段无动作。
    Insert,
    Service,
}

/// 一次按键产生的语义结果。`app.rs` 据此改 `Phase` 或调收藏 API。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ArcadeAction {
    None,
    /// A：本阶段 no-op，但保留语义位给 Phase 5 的"插板"。
    Insert,
    /// Y：收藏当前板。
    Favorite,
    /// B：回书架。
    Back,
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

/// 判定某个机种此刻的 BIOS 状态。
pub fn bios_state(root: &Path, platform: Platform) -> BiosState {
    if platform != Platform::Neogeo {
        return BiosState::NotRequired;
    }
    for rel in BIOS_PATHS {
        let path = root.join(rel);
        // `symlink_metadata`：目录、符号链接、0 字节的空壳都不算"有 BIOS"。
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_file() && meta.len() > 0 {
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

/// 主界面状态机。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArcadeScreen {
    pub platform: Platform,
    pub filter: ArcadeFilter,
    /// 当前选中的板，是该平台 + 当前筛选后的下标。
    pub index: usize,
}

impl ArcadeScreen {
    pub fn new(platform: Platform) -> ArcadeScreen {
        ArcadeScreen {
            platform,
            filter: ArcadeFilter::All,
            index: 0,
        }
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
            .take(MAX_SYSTEMS)
            .map(|(system, _)| system.to_string())
            .collect()
    }

    /// 循环下一块；空列表保持 0。
    pub fn select_next(&mut self, len: usize) {
        if len == 0 {
            self.index = 0;
        } else {
            self.index = (self.index + 1) % len;
        }
    }

    pub fn select_prev(&mut self, len: usize) {
        if len == 0 {
            self.index = 0;
        } else {
            self.index = (self.index + len - 1) % len;
        }
    }

    /// 夹到 `0..len`；列表变短后（换筛选、库刷新）不会越界。
    pub fn set_index(&mut self, index: usize, len: usize) {
        self.index = if len == 0 { 0 } else { index.min(len - 1) };
    }

    /// `全部 → 各机板 → 全部`；切换后回到第一块。
    pub fn cycle_filter(&mut self, systems: &[String]) {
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

    /// 当前筛选下第 `index` 块板（没有就 `None`）。
    pub fn current<'a>(&self, catalog: &Catalog, carts: &'a [Cart]) -> Option<&'a Cart> {
        self.boards(catalog, carts).get(self.index).copied()
    }

    /// 一块按键，返回语义动作；**只在这个结构上改状态**，不碰 `Phase`。
    ///
    /// `boards` 是当前筛选下的板数（`boards().len()`），`systems` 来自
    /// [`ArcadeScreen::systems`]，两者都由调用方先算好——这样这里可以脱离卡片
    /// 与 `Draw` 单测。
    pub fn key(
        &mut self,
        key: ArcadeKey,
        boards: usize,
        systems: &[String],
    ) -> ArcadeAction {
        match key {
            ArcadeKey::Left => {
                self.select_prev(boards);
                ArcadeAction::None
            }
            ArcadeKey::Right => {
                self.select_next(boards);
                ArcadeAction::None
            }
            ArcadeKey::Filter => {
                self.cycle_filter(systems);
                ArcadeAction::None
            }
            ArcadeKey::Favorite => ArcadeAction::Favorite,
            ArcadeKey::Back => ArcadeAction::Back,
            ArcadeKey::Insert => ArcadeAction::Insert,
            ArcadeKey::Service => ArcadeAction::None,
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
    fn selection_wraps_at_both_ends() {
        let mut screen = ArcadeScreen::new(Platform::Arcade);
        screen.select_prev(3);
        assert_eq!(screen.index, 2, "从第一块往回走要绕到末尾");
        screen.select_next(3);
        assert_eq!(screen.index, 0, "从末尾往前走要绕回第一块");
        screen.select_next(3);
        assert_eq!(screen.index, 1);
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
        assert_eq!(screen.key(ArcadeKey::Favorite, 3, &systems), ArcadeAction::Favorite);
        assert_eq!(screen.key(ArcadeKey::Back, 3, &systems), ArcadeAction::Back);
        assert_eq!(screen.key(ArcadeKey::Insert, 3, &systems), ArcadeAction::Insert);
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
}
