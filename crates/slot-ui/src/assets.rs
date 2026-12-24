//! Large artwork that the device build keeps outside the executable.
//!
//! The normal library/host build embeds the original pixels, keeping tests and
//! the Windows app self-contained.  `external-assets` is enabled only by the
//! H700 device binary: the big picker stages are then read lazily from
//! `<card>/System/linkSlot/assets/ui/` and cached for the process lifetime.
//!
//! These stages are only used after the user opens a core picker.  They are
//! deliberately absent before the first frame, so moving them out of `.rodata`
//! shortens the launcher's sequential pre-read without adding card I/O to boot.

use std::path::Path;

use crate::cart::CartFace;

/// Non-first-frame picker stages currently moved out of the device ELF.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiAsset {
    GbStage,
    GbcStage,
    GbaStage,
    FcStage,
    SfcStage,
    MdStage,
}

impl UiAsset {
    #[cfg(any(test, feature = "external-assets"))]
    const ALL: [UiAsset; 6] = [
        Self::GbStage,
        Self::GbcStage,
        Self::GbaStage,
        Self::FcStage,
        Self::SfcStage,
        Self::MdStage,
    ];

    #[cfg(feature = "external-assets")]
    fn index(self) -> usize {
        Self::ALL.iter().position(|item| *item == self).unwrap_or(0)
    }

    /// Paths are relative to `<card>/System/linkSlot/assets/`.
    pub fn relative_path(self) -> &'static str {
        match self {
            Self::GbStage => "ui/gb/stage.png",
            Self::GbcStage => "ui/gbc/stage.png",
            Self::GbaStage => "ui/gba/stage.png",
            Self::FcStage => "ui/fc/stage.png",
            Self::SfcStage => "ui/sfc/stage.png",
            Self::MdStage => "ui/md/stage.png",
        }
    }

    /// Source PNG dimensions.  A missing/corrupt file degrades to an opaque
    /// placeholder of the original dimensions, keeping pixel-indexing overlays
    /// in the picker modules in bounds (they show a flat plate instead of art).
    pub fn dimensions(self) -> (u32, u32) {
        match self {
            Self::GbStage => (1388, 1500),
            Self::GbcStage => (1443, 1634),
            Self::GbaStage => (744, 418),
            Self::FcStage => (1440, 960),
            Self::SfcStage => (912, 552),
            Self::MdStage => (1536, 1137),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetError {
    pub path: String,
    pub reason: String,
}

impl std::fmt::Display for AssetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.path, self.reason)
    }
}

#[cfg(not(feature = "external-assets"))]
mod storage {
    use super::{AssetError, UiAsset};

    fn embedded(id: UiAsset) -> &'static [u8] {
        match id {
            UiAsset::GbStage => include_bytes!("../assets/gb/stage.png"),
            UiAsset::GbcStage => include_bytes!("../assets/gbc/stage.png"),
            UiAsset::GbaStage => include_bytes!("../assets/gba/stage.png"),
            UiAsset::FcStage => include_bytes!("../assets/fc/stage.png"),
            UiAsset::SfcStage => include_bytes!("../assets/sfc/stage.png"),
            UiAsset::MdStage => include_bytes!("../assets/md/stage.png"),
        }
    }

    pub fn install_root(_root: &std::path::Path) -> bool {
        true
    }

    pub fn get(id: UiAsset) -> Result<&'static [u8], AssetError> {
        Ok(embedded(id))
    }
}

#[cfg(feature = "external-assets")]
mod storage {
    use std::path::{Path, PathBuf};
    use std::sync::OnceLock;

    use super::{AssetError, UiAsset};

    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    static CACHE: [OnceLock<Result<Vec<u8>, AssetError>>; 6] = [const { OnceLock::new() }; 6];

    /// Point the provider at `<card>/System/linkSlot/assets`.  Called once at
    /// device startup, before any UI face can be requested.
    pub fn install_root(root: &Path) -> bool {
        ROOT.set(root.to_path_buf()).is_ok()
    }

    fn read(id: UiAsset, root: &Path) -> Result<Vec<u8>, AssetError> {
        let relative = id.relative_path();
        let path = root.join(relative);
        let shown = path.display().to_string();
        let result = std::fs::read(&path).map_err(|error| AssetError {
            path: shown.clone(),
            reason: error.to_string(),
        });
        if let Err(error) = &result {
            eprintln!("slot-ui: 外置素材不可用 {error}；使用占位图");
        }
        result
    }

    pub fn get(id: UiAsset) -> Result<&'static [u8], AssetError> {
        let Some(root) = ROOT.get() else {
            return Err(AssetError {
                path: id.relative_path().to_string(),
                reason: "外置素材目录尚未初始化".into(),
            });
        };
        let cached = CACHE[id.index()].get_or_init(|| read(id, root));
        match cached {
            Ok(bytes) => Ok(bytes.as_slice()),
            Err(error) => Err(error.clone()),
        }
    }
}

/// Configure the external-asset root.  A no-op for embedded desktop builds.
/// `assets_root` is `<card>/System/linkSlot/assets`.
pub fn install_root(assets_root: &Path) -> bool {
    storage::install_root(assets_root)
}

/// Return the bytes for `id`, reading and caching them once in device builds.
pub fn get(id: UiAsset) -> Result<&'static [u8], AssetError> {
    storage::get(id)
}

/// Decode a picker stage, or return a correctly-sized opaque plate when the
/// card asset is absent/corrupt.  The picker stays usable and never panics.
pub fn stage_face_or_placeholder(id: UiAsset) -> CartFace {
    if let Ok(bytes) = get(id) {
        if let Some((rgba, w, h)) = crate::decode_bytes(bytes) {
            return CartFace { rgba, w, h };
        }
        eprintln!(
            "slot-ui: 外置素材解码失败 {}；使用占位图",
            id.relative_path()
        );
    }
    placeholder_stage(id)
}

fn placeholder_stage(id: UiAsset) -> CartFace {
    let (w, h) = id.dimensions();
    CartFace {
        rgba: vec![56, 50, 48, 255].repeat((w * h) as usize),
        w,
        h,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picker_stage_bytes_are_available() {
        #[cfg(feature = "external-assets")]
        let _asset_root = {
            // Other library tests exercise the embedded layout; this focused
            // test supplies a tiny card-root tree for the real disk path.
            let temp = tempfile::tempdir().unwrap();
            for id in UiAsset::ALL {
                let target = temp.path().join(id.relative_path());
                std::fs::create_dir_all(target.parent().unwrap()).unwrap();
                let source = match id {
                    UiAsset::GbStage => "gb/stage.png",
                    UiAsset::GbcStage => "gbc/stage.png",
                    UiAsset::GbaStage => "gba/stage.png",
                    UiAsset::FcStage => "fc/stage.png",
                    UiAsset::SfcStage => "sfc/stage.png",
                    UiAsset::MdStage => "md/stage.png",
                };
                std::fs::copy(
                    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("assets")
                        .join(source),
                    target,
                )
                .unwrap();
            }
            assert!(install_root(temp.path()));
            temp
        };
        for id in UiAsset::ALL {
            let bytes = get(id).expect("picker stage should be available");
            assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "{id:?}");
        }
    }

    #[test]
    fn missing_stage_falls_back_to_the_original_dimensions() {
        let (w, h) = UiAsset::GbStage.dimensions();
        let face = placeholder_stage(UiAsset::GbStage);
        assert_eq!((face.w, face.h), (w, h));
        assert_eq!(face.rgba.len(), (w * h * 4) as usize);
        assert!(face.rgba.chunks_exact(4).all(|px| px == [56, 50, 48, 255]));
    }
}
