use std::path::{Path, PathBuf};

/// Overlays bundled with the card (assets shipped by the app / card package).
pub const BEZELS: &str = "System/linkSlot/assets/bezels";
/// Overlays uploaded from the Web settings page.
pub const USER: &str = "linkSlot/Bezel";

fn dims(path: &Path) -> Option<(u32, u32)> {
    if !path.extension()?.eq_ignore_ascii_case("png") {
        return None;
    }
    let (w, h) = path.file_stem()?.to_str()?.split_once('x')?;
    let (w, h) = (w.parse::<u32>().ok()?, h.parse::<u32>().ok()?);
    (w > 0 && h > 0).then_some((w, h))
}

/// The overlay in `dir` whose aspect ratio matches the panel best.
fn pick_in(dir: &Path, panel: (u32, u32)) -> Option<PathBuf> {
    let mut fits: Vec<((u32, u32), PathBuf)> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| !slot_store::is_hidden(path))
        .filter_map(|path| Some((dims(&path)?, path)))
        .filter(|((w, h), _)| {
            u64::from(*w) * u64::from(panel.1) == u64::from(*h) * u64::from(panel.0)
        })
        .collect();
    fits.sort_by_key(|((w, _), path)| (w.abs_diff(panel.0), path.clone()));
    fits.into_iter().next().map(|(_, path)| path)
}

/// Pick the screen overlay for `panel`: a user upload wins over the bundled
/// assets; within each set the closest matching width is used.
pub fn pick(root: &Path, panel: (u32, u32)) -> Option<PathBuf> {
    pick_in(&root.join(USER), panel).or_else(|| pick_in(&root.join(BEZELS), panel))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_user_overlay_wins_over_the_bundled_one() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(USER)).unwrap();
        std::fs::create_dir_all(dir.path().join(BEZELS)).unwrap();
        std::fs::write(dir.path().join(BEZELS).join("960x720.png"), b"bundled").unwrap();
        std::fs::write(dir.path().join(USER).join("960x720.png"), b"user").unwrap();
        assert_eq!(
            pick(dir.path(), (960, 720)),
            Some(dir.path().join(USER).join("960x720.png"))
        );
        std::fs::remove_file(dir.path().join(USER).join("960x720.png")).unwrap();
        assert_eq!(
            pick(dir.path(), (960, 720)),
            Some(dir.path().join(BEZELS).join("960x720.png"))
        );
    }

    #[test]
    fn a_mismatched_aspect_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(USER)).unwrap();
        std::fs::write(dir.path().join(USER).join("1280x720.png"), b"x").unwrap();
        assert_eq!(pick(dir.path(), (960, 720)), None);
    }
}
