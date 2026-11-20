//! Flat folder browsing for the cartridge shelf.
//!
//! The scanner already walks `Games/<platform>/` recursively.  This module turns
//! those carts into the shelf's browse sets without touching the full library:
//!
//! ```text
//! 全部
//! 根目录（仅当根目录直接有 ROM）
//! 动作
//! 动作/横版
//! 角色扮演
//! ```
//!
//! Every group counts only the ROMs directly inside its own directory, so one
//! cartridge is never shown twice under two different groups.  A platform is
//! only browsable when at least one subdirectory exists; a platform whose ROMs
//! all sit in its root would otherwise produce two identical sets (`全部` and
//! `根目录`) and folder mode would be a no-op.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Component, Path};

use crate::{scan::sort_key, Cart, Platform};

/// One browse set: all of a platform, its root directory, or one directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderGroup {
    pub platform: Platform,
    /// `None` = 全部, `Some("")` = 根目录, `Some("动作/横版")` = that directory.
    pub path: Option<String>,
    /// Carts directly inside this directory (all carts for `None`).
    pub carts: Vec<Cart>,
}

impl FolderGroup {
    pub fn is_all(&self) -> bool {
        self.path.is_none()
    }

    pub fn is_root(&self) -> bool {
        self.path.as_deref() == Some("")
    }
}

/// Every browse set, ordered by [`Platform::ALL`] and then by
/// `全部` / `根目录` / sorted directory path.
#[derive(Clone, Debug, Default)]
pub struct FolderCatalog {
    pub groups: Vec<FolderGroup>,
}

impl FolderCatalog {
    /// Build from the card root, so a directory name is taken from the real
    /// `Games/<platform>/` prefix.
    pub fn build(root: &Path, carts: &[Cart]) -> FolderCatalog {
        Self::collect(carts, Some(root))
    }

    /// Build without a root.  Used by tests and by `App::new`, where the card
    /// root is not known yet; paths are located by their `Games/<platform>`
    /// components instead.
    pub fn build_from_paths(carts: &[Cart]) -> FolderCatalog {
        Self::collect(carts, None)
    }

    fn collect(carts: &[Cart], root: Option<&Path>) -> FolderCatalog {
        let mut groups = Vec::new();
        for platform in Platform::ALL {
            let platform_carts: Vec<Cart> = carts
                .iter()
                .filter(|cart| cart.platform == platform)
                .cloned()
                .collect();
            if platform_carts.is_empty() {
                continue;
            }
            groups.extend(platform_groups(platform, &platform_carts, root));
        }
        FolderCatalog { groups }
    }

    /// The contiguous range of groups belonging to one platform.
    pub fn range_for(&self, platform: Platform) -> Option<Range<usize>> {
        let start = self
            .groups
            .iter()
            .position(|group| group.platform == platform)?;
        let len = self.groups[start..]
            .iter()
            .take_while(|group| group.platform == platform)
            .count();
        Some(start..start + len)
    }

    pub fn groups_for(&self, platform: Platform) -> &[FolderGroup] {
        match self.range_for(platform) {
            Some(range) => &self.groups[range],
            None => &[],
        }
    }

    /// A platform is browsable when it has at least one ROM subdirectory.
    pub fn is_browsable(&self, platform: Platform) -> bool {
        self.groups_for(platform)
            .iter()
            .any(|group| group.path.as_deref().is_some_and(|path| !path.is_empty()))
    }

    pub fn all_index(&self, platform: Platform) -> Option<usize> {
        Some(self.range_for(platform)?.start)
    }

    pub fn find(&self, platform: Platform, path: Option<&str>) -> Option<usize> {
        let range = self.range_for(platform)?;
        range.clone().find(|index| {
            let group = &self.groups[*index];
            match (group.path.as_deref(), path) {
                (None, None) => true,
                (Some(found), Some(wanted)) => found == wanted,
                _ => false,
            }
        })
    }

    /// The next browsable group in one direction, wrapping across platforms.
    pub fn step(&self, from: usize, direction: i32) -> Option<usize> {
        let count = self.groups.len();
        if count == 0 {
            return None;
        }
        let from = from.min(count - 1) as i32;
        Some((from + direction.signum()).rem_euclid(count as i32) as usize)
    }

    /// The group index whose directory contains `cart.rom`.
    pub fn group_of_cart(&self, cart: &Cart, root: Option<&Path>) -> Option<usize> {
        let path = relative_folder(cart, root)?;
        let index = self.find(cart.platform, Some(&path))?;
        Some(index)
    }

    /// Which group to open for `cart`, falling back to 全部.
    pub fn group_or_all(&self, cart: &Cart, root: Option<&Path>) -> Option<usize> {
        self.group_of_cart(cart, root)
            .or_else(|| self.all_index(cart.platform))
    }
}

fn platform_groups(platform: Platform, carts: &[Cart], root: Option<&Path>) -> Vec<FolderGroup> {
    let mut root_carts = Vec::new();
    let mut directories: BTreeMap<String, Vec<Cart>> = BTreeMap::new();
    for cart in carts {
        match relative_folder(cart, root) {
            Some(path) if path.is_empty() => root_carts.push(cart.clone()),
            Some(path) => directories.entry(path).or_default().push(cart.clone()),
            // A path outside `Games/<platform>/` still belongs to 全部, but it
            // cannot be placed in a directory group.
            None => {}
        }
    }
    if directories.is_empty() {
        return Vec::new();
    }
    let mut groups = Vec::with_capacity(directories.len() + 2);
    groups.push(FolderGroup {
        platform,
        path: None,
        carts: carts.to_vec(),
    });
    if !root_carts.is_empty() {
        groups.push(FolderGroup {
            platform,
            path: Some(String::new()),
            carts: root_carts,
        });
    }
    let mut directories: Vec<(String, Vec<Cart>)> = directories.into_iter().collect();
    directories.sort_by(|(left, _), (right, _)| {
        sort_key(left)
            .cmp(&sort_key(right))
            .then_with(|| left.cmp(right))
    });
    for (path, carts) in directories {
        groups.push(FolderGroup {
            platform,
            path: Some(path),
            carts,
        });
    }
    groups
}

/// `None` = 全部, `Some("")` = root, `Some("动作")` = a subdirectory.
pub fn relative_folder(cart: &Cart, root: Option<&Path>) -> Option<String> {
    let parent = cart.rom.parent()?;
    if let Some(root) = root {
        let dir = root.join("Games").join(cart.platform.dir_name());
        if let Ok(relative) = parent.strip_prefix(&dir) {
            return normalize(relative);
        }
    }
    relative_from_components(&cart.rom, cart.platform)
}

fn relative_from_components(rom: &Path, platform: Platform) -> Option<String> {
    let components: Vec<Component> = rom.components().collect();
    let wanted = platform.dir_name();
    let mut at = None;
    for index in 0..components.len() {
        let is_games = matches!(&components[index], Component::Normal(name) if name.to_string_lossy().eq_ignore_ascii_case("Games"));
        let is_platform = index + 1 < components.len()
            && matches!(&components[index + 1], Component::Normal(name) if name.to_string_lossy().eq_ignore_ascii_case(wanted));
        if is_games && is_platform {
            at = Some(index + 1);
        }
    }
    let at = at.or_else(|| {
        components.iter().position(|component| {
            matches!(component, Component::Normal(name) if name.to_string_lossy().eq_ignore_ascii_case(wanted))
        })
    })?;
    // The last component is the ROM file itself; everything between the
    // platform directory and the file is the folder path.
    let end = components.len().saturating_sub(1).max(at + 1);
    normalize_parts(&components[at + 1..end])
}

fn normalize(path: &Path) -> Option<String> {
    normalize_parts(&path.components().collect::<Vec<_>>())
}

fn normalize_parts(parts: &[Component]) -> Option<String> {
    let mut out: Vec<String> = Vec::new();
    for part in parts {
        match part {
            Component::CurDir => {}
            Component::Normal(name) => {
                let name = name.to_str()?;
                if name.is_empty() {
                    continue;
                }
                if name.starts_with('.') {
                    return None;
                }
                out.push(name.to_string());
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(out.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn cart(stem: &str, relative: &str) -> Cart {
        Cart {
            platform: Platform::Gba,
            stem: stem.to_string(),
            rom: PathBuf::from(format!("Games/GBA/{relative}/{stem}.gba")),
            label: None,
            title: String::new(),
            code: String::new(),
            shell: None,
            model: Default::default(),
            front: None,
        }
    }

    fn root_cart(stem: &str) -> Cart {
        Cart {
            platform: Platform::Gba,
            stem: stem.to_string(),
            rom: PathBuf::from(format!("Games/GBA/{stem}.gba")),
            label: None,
            title: String::new(),
            code: String::new(),
            shell: None,
            model: Default::default(),
            front: None,
        }
    }

    fn labels(catalog: &FolderCatalog, platform: Platform) -> Vec<Option<String>> {
        catalog
            .groups_for(platform)
            .iter()
            .map(|group| group.path.clone())
            .collect()
    }

    #[test]
    fn plans_the_all_root_and_direct_subdirectory_sets() {
        let carts = vec![
            root_cart("龙珠"),
            cart("阿拉丁", "动作"),
            cart("合金弹头", "动作/横版"),
            cart("黄金太阳", "角色扮演"),
        ];
        let catalog = FolderCatalog::build_from_paths(&carts);
        assert_eq!(
            labels(&catalog, Platform::Gba),
            vec![
                None,
                Some(String::new()),
                Some("动作".into()),
                Some("动作/横版".into()),
                Some("角色扮演".into())
            ]
        );
    }

    #[test]
    fn groups_count_only_their_own_directory() {
        let carts = vec![
            root_cart("龙珠"),
            cart("阿拉丁", "动作"),
            cart("合金弹头", "动作/横版"),
            cart("黄金太阳", "角色扮演"),
        ];
        let catalog = FolderCatalog::build_from_paths(&carts);
        let index = |path: Option<&str>| catalog.find(Platform::Gba, path).unwrap();
        assert_eq!(catalog.groups[index(None)].carts.len(), 4);
        assert_eq!(catalog.groups[index(Some(""))].carts.len(), 1);
        assert_eq!(catalog.groups[index(Some("动作"))].carts.len(), 1);
        assert_eq!(catalog.groups[index(Some("动作/横版"))].carts.len(), 1);
        assert_eq!(catalog.groups[index(Some("角色扮演"))].carts.len(), 1);
    }

    #[test]
    fn a_nested_directory_never_counts_as_its_parent() {
        let carts = vec![cart("合金弹头", "动作/横版"), cart("阿拉丁", "动作")];
        let catalog = FolderCatalog::build_from_paths(&carts);
        let action = catalog.find(Platform::Gba, Some("动作")).unwrap();
        let carts: Vec<&str> = catalog.groups[action]
            .carts
            .iter()
            .map(|cart| cart.stem.as_str())
            .collect();
        assert_eq!(carts, vec!["阿拉丁"]);
    }

    #[test]
    fn root_roms_only_are_not_a_browsable_platform() {
        let carts = vec![root_cart("龙珠"), root_cart("火影")];
        let catalog = FolderCatalog::build_from_paths(&carts);
        assert!(catalog.groups.is_empty());
        assert!(!catalog.is_browsable(Platform::Gba));
        assert_eq!(catalog.all_index(Platform::Gba), None);
    }

    #[test]
    fn an_empty_library_has_no_groups() {
        let catalog = FolderCatalog::build_from_paths(&[]);
        assert!(catalog.groups.is_empty());
        assert_eq!(catalog.step(0, 1), None);
    }

    #[test]
    fn the_same_stem_in_two_folders_stays_two_carts() {
        let carts = vec![cart("同名", "动作"), cart("同名", "角色扮演")];
        let catalog = FolderCatalog::build_from_paths(&carts);
        let action = catalog.find(Platform::Gba, Some("动作")).unwrap();
        let role = catalog.find(Platform::Gba, Some("角色扮演")).unwrap();
        assert_eq!(catalog.groups[action].carts.len(), 1);
        assert_eq!(catalog.groups[role].carts.len(), 1);
        assert_ne!(
            catalog.groups[action].carts[0].rom,
            catalog.groups[role].carts[0].rom
        );
        assert_eq!(catalog.groups[0].carts.len(), 2);
    }

    #[test]
    fn platforms_keep_their_declared_order_and_cycle_across_them() {
        let mut gb = cart("俄罗斯方块", "益智");
        gb.platform = Platform::Gb;
        gb.rom = PathBuf::from("Games/GB/益智/俄罗斯方块.gb");
        let carts = vec![cart("阿拉丁", "动作"), gb];
        let catalog = FolderCatalog::build_from_paths(&carts);
        let gba = catalog.range_for(Platform::Gba).unwrap();
        let gb_range = catalog.range_for(Platform::Gb).unwrap();
        assert!(gba.end <= gb_range.start);
        let last_gba = gba.end - 1;
        assert_eq!(catalog.step(last_gba, 1), Some(gb_range.start));
        assert_eq!(catalog.step(gb_range.start, -1), Some(last_gba));
        assert_eq!(catalog.step(0, -1), Some(catalog.groups.len() - 1));
    }

    #[test]
    fn directories_sort_by_the_shelf_order_not_by_raw_bytes() {
        let carts = vec![cart("A", "zeta"), cart("B", "Alpha"), cart("C", "动作")];
        let catalog = FolderCatalog::build_from_paths(&carts);
        let paths: Vec<Option<&str>> = catalog
            .groups
            .iter()
            .map(|group| group.path.as_deref())
            .collect();
        assert_eq!(paths, vec![None, Some("Alpha"), Some("动作"), Some("zeta")]);
        let _ = catalog;
    }

    #[test]
    fn a_rom_outside_games_still_appears_in_all() {
        let mut outside = root_cart("局外");
        outside.rom = PathBuf::from("Elsewhere/局外.gba");
        let carts = vec![cart("阿拉丁", "动作"), outside];
        let catalog = FolderCatalog::build_from_paths(&carts);
        assert_eq!(catalog.groups[0].carts.len(), 2);
        assert_eq!(catalog.groups.len(), 2);
    }

    #[test]
    fn a_root_relative_path_normalises_to_the_same_folder() {
        let carts = vec![cart("阿拉丁", "动作")];
        let absolute = FolderCatalog::build_from_paths(&carts);
        let relative = FolderCatalog::build(
            Path::new("."),
            &[Cart {
                rom: PathBuf::from("Games/GBA/动作/阿拉丁.gba"),
                ..carts[0].clone()
            }],
        );
        assert_eq!(absolute.groups, relative.groups);
    }
}
