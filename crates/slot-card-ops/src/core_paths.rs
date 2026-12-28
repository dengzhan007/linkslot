//! Candidate libretro core paths (copied from `slot::core::candidates`, no
//! emulator/UI dependency; used only by the boot-intro BIOS bake).

use std::path::{Path, PathBuf};

use slot_store::Core;

const CORE_ENV: &str = "SLOT_CORE";

pub fn dylib_name(core: Core) -> String {
    format!(
        "{}_libretro.{}",
        core.spec().dylib,
        std::env::consts::DLL_EXTENSION
    )
}

fn exe_core_paths(exe: &Path, name: &str) -> Vec<PathBuf> {
    let Some(dir) = exe.parent() else {
        return Vec::new();
    };
    if dir.file_name() == Some(std::ffi::OsStr::new("deps")) {
        return Vec::new();
    }
    vec![dir.join(name), dir.join("vendor").join(name)]
}

pub fn candidates(root: &Path, core: Core) -> Vec<PathBuf> {
    if let Some(named) = std::env::var_os(CORE_ENV) {
        return vec![PathBuf::from(named)];
    }
    let name = dylib_name(core);
    let mut out = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        out.extend(exe_core_paths(&exe, &name));
    }
    out.push(root.join("System/linkSlot/cores").join(&name));
    out
}
