//! Per-game square box fronts (retail box artwork).
//!
//! A box front is separate from the cartridge label (`Labels/`) and from the
//! custom front faces (`linkSlot/Fronts/`): it is the full square box art shown
//! on the Web game detail page.  Files live next to the ROM in
//! `BoxFronts/<platform>/<stem>.<ext>`, one image per game.  Uploads are
//! normalised to a 512x512 PNG; images copied to the card by hand may also be
//! JPEG or WebP and are served as-is inside the square frame.

use std::path::{Path, PathBuf};

use crate::Platform;

pub const DIR: &str = "BoxFronts";
/// Uploaded box fronts are centre-cropped and stored at this square size.
pub const SIZE: u32 = 512;
pub const MAX_BYTES: usize = 8 * 1024 * 1024;
/// Card-side formats, in lookup order.  The first existing file wins.
pub const EXTENSIONS: [&str; 4] = ["png", "jpg", "jpeg", "webp"];

pub fn dir(root: &Path, platform: Platform) -> PathBuf {
    root.join(DIR).join(platform.dir_name())
}

pub fn path(root: &Path, platform: Platform, stem: &str, extension: &str) -> PathBuf {
    dir(root, platform).join(format!("{stem}.{extension}"))
}

/// Every supported box-front file that currently exists for `stem`, in lookup
/// order.  Symlinks are ignored so a card cannot point the reader elsewhere.
pub fn existing(root: &Path, platform: Platform, stem: &str) -> Vec<PathBuf> {
    EXTENSIONS
        .iter()
        .map(|extension| path(root, platform, stem, extension))
        .filter(|path| regular_file(path))
        .collect()
}

/// The box front shown for `stem`: PNG first, then JPEG / WebP fallbacks.
pub fn resolve(root: &Path, platform: Platform, stem: &str) -> Option<PathBuf> {
    EXTENSIONS
        .iter()
        .map(|extension| path(root, platform, stem, extension))
        .find(|path| regular_file(path))
}

fn regular_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|meta| meta.file_type().is_file())
        .unwrap_or(false)
}

/// Whether `path` carries one of the image extensions a box front may use.
pub fn is_supported(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            EXTENSIONS
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
}

pub fn content_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        _ => "application/octet-stream",
    }
}

/// Remove every box-front variant owned by `stem`.  Returns whether anything
/// was deleted; a missing file is not an error.
pub fn remove(root: &Path, platform: Platform, stem: &str) -> std::io::Result<bool> {
    let mut removed = false;
    for path in existing(root, platform, stem) {
        std::fs::remove_file(&path)?;
        removed = true;
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_png_wins_over_hand_copied_jpeg_and_webp_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("BoxFronts/GBA")).unwrap();
        std::fs::write(root.join("BoxFronts/GBA/Game.webp"), b"webp").unwrap();
        assert_eq!(
            resolve(root, Platform::Gba, "Game").unwrap(),
            root.join("BoxFronts/GBA/Game.webp")
        );
        std::fs::write(root.join("BoxFronts/GBA/Game.jpg"), b"jpg").unwrap();
        assert_eq!(
            resolve(root, Platform::Gba, "Game").unwrap(),
            root.join("BoxFronts/GBA/Game.jpg")
        );
        std::fs::write(root.join("BoxFronts/GBA/Game.png"), b"png").unwrap();
        assert_eq!(
            resolve(root, Platform::Gba, "Game").unwrap(),
            root.join("BoxFronts/GBA/Game.png")
        );
        assert_eq!(existing(root, Platform::Gba, "Game").len(), 3);
        assert!(resolve(root, Platform::Gb, "Game").is_none());
    }

    #[test]
    fn removing_one_game_leaves_other_artwork_alone() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("BoxFronts/GBA")).unwrap();
        std::fs::write(root.join("BoxFronts/GBA/Game.png"), b"png").unwrap();
        std::fs::write(root.join("BoxFronts/GBA/Game.jpg"), b"jpg").unwrap();
        std::fs::write(root.join("BoxFronts/GBA/Other.png"), b"other").unwrap();
        assert!(remove(root, Platform::Gba, "Game").unwrap());
        assert!(!root.join("BoxFronts/GBA/Game.png").exists());
        assert!(!root.join("BoxFronts/GBA/Game.jpg").exists());
        assert!(root.join("BoxFronts/GBA/Other.png").is_file());
        assert!(!remove(root, Platform::Gba, "Game").unwrap());
    }

    #[test]
    fn only_supported_image_extensions_are_accepted() {
        assert!(is_supported(Path::new("BoxFronts/GBA/Game.PNG")));
        assert!(is_supported(Path::new("BoxFronts/GBA/Game.jpeg")));
        assert!(is_supported(Path::new("BoxFronts/GBA/Game.webp")));
        assert!(!is_supported(Path::new("BoxFronts/GBA/Game.gif")));
        assert!(!is_supported(Path::new("BoxFronts/GBA/Game.exe")));
        assert_eq!(content_type(Path::new("a.jpg")), "image/jpeg");
        assert_eq!(content_type(Path::new("a.WEBP")), "image/webp");
    }
}
