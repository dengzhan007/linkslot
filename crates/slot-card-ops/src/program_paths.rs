//! Locate the running frontend executable and helpers installed beside it.
//!
//! The H700 launcher explicitly invokes the dynamic loader:
//! `/lib/ld-linux-aarch64.so.1 /mnt/sdcard/.../linkslot`.  In that case Linux
//! reports `ld-linux` from `/proc/self/exe`, not the frontend binary.  Deriving
//! the helper directory from `current_exe()` alone then looks beside the system
//! loader (`/usr/lib/aarch64-linux-gnu/linkslot-web`), where no helper exists.
//!
//! Keep this resolution in one place so `linkslot-web`, `linkslot-media` and
//! future sibling helpers all agree with the card layout.  This is used only
//! when a cold-path helper is requested; it does not run on the normal boot
//! path.

use std::path::{Path, PathBuf};

fn is_dynamic_loader(exe: &Path) -> bool {
    let Some(name) = exe.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    name.starts_with("ld-linux")
        || name.starts_with("ld-musl")
        || name == "ld.so"
        || name.starts_with("ld.so.")
        || name == "linker"
        || name == "linker64"
}

/// When the kernel was asked to run a dynamic loader, the real program is the
/// first argument (`/proc/self/cmdline`: loader, program, program args...).
fn loader_program_from(cmdline: &[u8]) -> Option<PathBuf> {
    let mut fields = cmdline.split(|byte| *byte == 0);
    let _argv0 = fields.next()?;
    let program = fields.next()?;
    if program.is_empty() || program.first() == Some(&b'-') {
        return None;
    }
    #[cfg(unix)]
    {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;
        Some(PathBuf::from(OsString::from_vec(program.to_vec())))
    }
    #[cfg(not(unix))]
    {
        std::str::from_utf8(program).ok().map(PathBuf::from)
    }
}

/// Pure resolver used by [`frontend_exe`] and unit tests.
///
/// * A normal executable path is returned unchanged.
/// * If `current_exe` is a dynamic loader, the real program is taken from the
///   NUL-separated kernel command line (relative paths use `current_dir`).
/// * If that is unavailable, the card layout
///   `<SLOT_ROOT>/System/linkSlot/bin/linkslot` is the final fallback.
/// * A loader path is never returned as if it were the frontend: callers need a
///   clear "cannot locate main program" error rather than a wrong helper path.
fn resolve_frontend_exe(
    current_exe: Option<&Path>,
    cmdline: Option<&[u8]>,
    slot_root: Option<&Path>,
    current_dir: Option<&Path>,
) -> Option<PathBuf> {
    let current = current_exe?;
    if !is_dynamic_loader(current) {
        return Some(current.to_path_buf());
    }
    if let Some(program) = cmdline.and_then(loader_program_from) {
        let candidate = if program.is_absolute() {
            Some(program)
        } else {
            current_dir.map(|dir| dir.join(program))
        };
        if let Some(candidate) = candidate.filter(|path| path.is_file()) {
            return Some(candidate);
        }
    }
    if let Some(root) = slot_root {
        let candidate = root.join("System/linkSlot/bin/linkslot");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Real executable of this process, resolving through an explicit dynamic
/// loader invocation to the frontend binary it was asked to run.
pub fn frontend_exe() -> Option<PathBuf> {
    let current = std::env::current_exe().ok();
    #[cfg(target_os = "linux")]
    let cmdline = std::fs::read("/proc/self/cmdline").ok();
    #[cfg(not(target_os = "linux"))]
    let cmdline: Option<Vec<u8>> = None;
    let slot_root = std::env::var_os("SLOT_ROOT").map(PathBuf::from);
    let current_dir = std::env::current_dir().ok();
    resolve_frontend_exe(
        current.as_deref(),
        cmdline.as_deref(),
        slot_root.as_deref(),
        current_dir.as_deref(),
    )
}

/// Directory containing the real frontend executable; helpers live here too.
pub fn frontend_dir() -> Option<PathBuf> {
    frontend_exe().and_then(|exe| exe.parent().map(Path::to_path_buf))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn cmdline(argv: &[&std::ffi::OsStr]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for arg in argv {
            bytes.extend_from_slice(arg.to_string_lossy().as_bytes());
            bytes.push(0);
        }
        bytes
    }

    #[test]
    fn normal_executable_is_not_reinterpreted_through_cmdline() {
        let exe = Path::new("/mnt/sdcard/System/linkSlot/bin/linkslot");
        let other = Path::new("/tmp/not-the-exe");
        assert_eq!(
            resolve_frontend_exe(
                Some(exe),
                Some(b"/lib/ld-linux.so.2\0/tmp/not-the-exe\0"),
                None,
                None
            ),
            Some(exe.to_path_buf())
        );
        assert_eq!(
            resolve_frontend_exe(Some(other), None, None, None),
            Some(other.to_path_buf())
        );
    }

    #[test]
    fn explicit_loader_resolves_the_program_argument_not_ld_linux() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("linkslot");
        fs::write(&bin, b"test").unwrap();
        let loader = Path::new("/usr/lib/aarch64-linux-gnu/ld-linux-aarch64.so.1");
        let raw = cmdline(&[
            std::ffi::OsStr::new("/lib/ld-linux-aarch64.so.1"),
            bin.as_os_str(),
            std::ffi::OsStr::new("--host-restore"),
        ]);
        assert_eq!(
            resolve_frontend_exe(Some(loader), Some(&raw), None, None),
            Some(bin)
        );
    }

    #[test]
    fn loader_with_relative_program_uses_current_directory() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("linkslot");
        fs::write(&bin, b"test").unwrap();
        let loader = Path::new("/lib/ld-musl-aarch64.so.1");
        let raw = cmdline(&[
            std::ffi::OsStr::new("ld-musl-aarch64.so.1"),
            std::ffi::OsStr::new("linkslot"),
        ]);
        assert_eq!(
            resolve_frontend_exe(Some(loader), Some(&raw), None, Some(dir.path())),
            Some(bin)
        );
    }

    #[test]
    fn loader_falls_back_to_the_card_bin_directory_when_cmdline_is_unusable() {
        let root = tempfile::tempdir().unwrap();
        let bin_dir = root.path().join("System/linkSlot/bin");
        fs::create_dir_all(&bin_dir).unwrap();
        let bin = bin_dir.join("linkslot");
        fs::write(&bin, b"test").unwrap();
        let loader = Path::new("/usr/lib/aarch64-linux-gnu/ld-linux-aarch64.so.1");
        assert_eq!(
            resolve_frontend_exe(Some(loader), None, Some(root.path()), None),
            Some(bin)
        );
        assert_eq!(
            resolve_frontend_exe(
                Some(loader),
                Some(b"/lib/ld-linux-aarch64.so.1\0--bogus-option\0"),
                Some(root.path()),
                None,
            ),
            Some(root.path().join("System/linkSlot/bin/linkslot"))
        );
    }

    #[test]
    fn loader_is_never_returned_as_the_frontend() {
        let loader = Path::new("/usr/lib/aarch64-linux-gnu/ld-linux-aarch64.so.1");
        assert_eq!(resolve_frontend_exe(Some(loader), None, None, None), None);
        assert_eq!(
            resolve_frontend_exe(Some(loader), Some(b""), None, None),
            None
        );
    }
}
