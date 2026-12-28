//! Arcade BIOS presence probe shared with package tests.

use std::path::Path;

use slot_model::Platform;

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
