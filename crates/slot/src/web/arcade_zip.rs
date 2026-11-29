//! Check arcade ZIPs before they reach the card.
//!
//! FBNeo finds a set's ROMs in one of two places inside the archive: at the
//! root, or under a folder that carries the set name (`1941j.zip` →
//! `1941j/…`).  A curated pack that merges regional variants into one file
//! often ships neither — `ddonpach.zip` carries only `ddonpacha/` and
//! `ddonpachj/` — and the core reports `No romset found`, leaving the board on
//! an error screen.  The import refuses that layout with a reason instead of
//! silently storing a set that cannot boot.
//!
//! Rewriting the archive (stripping the folders) is deliberately **not** done:
//! a clone container flattened under the parent's name still lacks the parent's
//! ROMs (measured against the real core: `1941j/` rebuilt as `1941.zip` fails),
//! and a rewritten archive loses the duplicate names a CRC match may rely on.

use std::io::Cursor;

use slot_store::Platform;

/// How the set's ROMs sit inside the upload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Layout {
    /// Not a readable ZIP; the core will complain when the board starts.
    NotZip,
    /// The archive has no files at all.
    Empty,
    /// ROMs at the archive root: a normal MAME/FBNeo set.
    Flat,
    /// ROMs live under a folder named after the set (`1941j/…`).
    SetFolder,
    /// ROMs live only under other folders; the core cannot find them.
    Elsewhere,
}

/// Classify `bytes` for a set called `set` (the upload's file stem).
pub(super) fn layout(set: &str, bytes: &[u8]) -> Layout {
    let mut archive = match zip::ZipArchive::new(Cursor::new(bytes)) {
        Ok(archive) => archive,
        Err(_) => return Layout::NotZip,
    };
    let mut saw_entry = false;
    let mut set_folder = false;
    let mut other_folder = None;
    for index in 0..archive.len() {
        let Ok(entry) = archive.by_index(index) else {
            return Layout::NotZip;
        };
        if entry.is_dir() || junk(entry.name()) {
            continue;
        }
        saw_entry = true;
        let normalized = entry.name().replace('\\', "/");
        let normalized = normalized.trim_start_matches('/');
        let Some((first, rest)) = normalized.split_once('/') else {
            // A root-level file (ROM or readme): the core searches the root.
            return Layout::Flat;
        };
        if rest.trim_matches('/').is_empty() {
            continue;
        }
        if first.eq_ignore_ascii_case(set) {
            set_folder = true;
        } else if other_folder.is_none() {
            other_folder = Some(first.to_string());
        }
    }
    if !saw_entry {
        return Layout::Empty;
    }
    if set_folder {
        return Layout::SetFolder;
    }
    if other_folder.is_some() {
        return Layout::Elsewhere;
    }
    Layout::Empty
}

/// Only arcade ZIP uploads are classified: the other machines take raw ROMs.
pub(super) fn for_upload(platform: Platform, file_name: &str, bytes: &[u8]) -> Option<Layout> {
    if !matches!(platform, Platform::Arcade | Platform::Neogeo) {
        return None;
    }
    let lower = file_name.to_ascii_lowercase();
    let stem = lower.strip_suffix(".zip")?;
    Some(layout(stem, bytes))
}

/// Pacifier files that macOS and some packers leave behind.
fn junk(name: &str) -> bool {
    let name = name.replace('\\', "/");
    let first = name.split('/').next().unwrap_or("");
    let base = name.rsplit('/').next().unwrap_or("");
    first.eq_ignore_ascii_case("__MACOSX")
        || base == ".DS_Store"
        || base.starts_with("._")
        || name.is_empty()
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, data) in entries {
            writer.start_file(*name, options).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn a_root_level_set_is_flat() {
        assert_eq!(
            layout("1941", &zip_of(&[("41_01.bin", b"rom")])),
            Layout::Flat
        );
    }

    #[test]
    fn a_folder_named_after_the_set_is_accepted() {
        assert_eq!(
            layout("1941j", &zip_of(&[("1941j/41_01.bin", b"rom")])),
            Layout::SetFolder
        );
        // The comparison ignores case, like every other set-name check.
        assert_eq!(
            layout("MSLUG", &zip_of(&[("mslug/201-p1.p1", b"rom")])),
            Layout::SetFolder
        );
    }

    #[test]
    fn a_variant_container_the_core_cannot_read_is_flagged() {
        let container = zip_of(&[
            ("ddonpacha/rom.bin", b"asia"),
            ("ddonpachj/rom.bin", b"japan"),
        ]);
        assert_eq!(layout("ddonpach", &container), Layout::Elsewhere);
    }

    #[test]
    fn variant_folders_next_to_root_roms_are_fine() {
        // The 66SLOT 1941.zip: the parent's ROMs at the root, clones in folders.
        let container = zip_of(&[
            ("41_01.bin", b"parent"),
            ("1941j/41_01.bin", b"japan"),
        ]);
        assert_eq!(layout("1941", &container), Layout::Flat);
    }

    #[test]
    fn junk_entries_do_not_decide_the_layout() {
        let container = zip_of(&[
            ("__MACOSX/._1941", b"junk"),
            ("1941/41_01.bin", b"rom"),
        ]);
        assert_eq!(layout("1941", &container), Layout::SetFolder);
    }

    #[test]
    fn a_non_zip_upload_is_not_a_zip() {
        assert_eq!(layout("1941", b"not a zip"), Layout::NotZip);
    }

    #[test]
    fn an_empty_archive_is_empty() {
        assert_eq!(layout("1941", &zip_of(&[])), Layout::Empty);
    }

    #[test]
    fn only_arcade_zip_uploads_are_classified() {
        let container = zip_of(&[("1941j/41_01.bin", b"rom")]);
        assert!(for_upload(Platform::Gba, "game.gba", &container).is_none());
        assert_eq!(
            for_upload(Platform::Arcade, "1941.zip", &container),
            Some(Layout::Elsewhere)
        );
        assert_eq!(
            for_upload(Platform::Neogeo, "mslug.ZIP", &container),
            Some(Layout::Elsewhere)
        );
        assert!(for_upload(Platform::Arcade, "1941.7z", &container).is_none());
    }
}
