//! Large non-first-frame artwork for the device build.
//!
//! Desktop/host builds embed the original pixels, keeping tests and the Windows
//! app self-contained.  The H700 device binary enables `external-assets`: these
//! picker/swap sprites are read lazily from `<card>/System/linkSlot/assets/ui/`
//! and cached for the process lifetime.
//!
//! Normal boot only needs the embedded UI font and first-shelf cartridge art.
//! The optional picker/swap sprites are consumed later by the low-priority
//! "slot-ui-faces" worker (after first frame) or when a picker is opened.
//! `cabinet_wallpaper.png` is deliberately NOT in this table: it is the default
//! first-frame wallpaper when the card has no wallpaper, so it stays embedded.

use std::path::Path;

use crate::cart::CartFace;

macro_rules! define_ui_assets {
    ($( $variant:ident => ($path:literal, $width:literal, $height:literal) ),+ $(,)?) => {
        /// Optional UI art that may live on the card instead of in `.rodata`.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u8)]
        pub enum UiAsset {
            $($variant),+
        }

        impl UiAsset {
            #[cfg(any(test, feature = "external-assets"))]
            const ALL: &'static [UiAsset] = &[$(UiAsset::$variant),+];

            #[cfg(feature = "external-assets")]
            fn index(self) -> usize {
                self as usize
            }

            /// Paths are relative to `<card>/System/linkSlot/assets/ui/`.
            pub fn relative_path(self) -> &'static str {
                match self {
                    $(Self::$variant => $path),+
                }
            }

            /// Native PNG dimensions. Missing/corrupt files use a solid or
            /// transparent placeholder of these dimensions so pixel-indexing
            /// callers stay in bounds.
            pub fn dimensions(self) -> (u32, u32) {
                match self {
                    $(Self::$variant => ($width, $height)),+
                }
            }
        }

        #[cfg(not(feature = "external-assets"))]
        fn embedded(id: UiAsset) -> &'static [u8] {
            match id {
                $(UiAsset::$variant => include_bytes!(concat!("../assets/", $path))),+
            }
        }
    };
}

define_ui_assets! {
    GbStage => ("gb/stage.png", 1388, 1500),
    GbcStage => ("gbc/stage.png", 1443, 1634),
    GbaStage => ("gba/stage.png", 744, 418),
    FcStage => ("fc/stage.png", 1440, 960),
    SfcStage => ("sfc/stage.png", 912, 552),
    MdStage => ("md/stage.png", 1536, 1137),
    GbaExtension => ("gba/extension.png", 340, 472),
    GbaExtensionBright => ("gba/extension_bright.png", 300, 474),
    GbaExtensionBrightArmgbaMgba => ("gba/extension_bright_armgba_mgba.png", 300, 474),
    GbaExtensionBrightMgbaGpsp => ("gba/extension_bright_mgba_gpsp.png", 300, 474),
    GbaExtensionBrightOnlyGpsp => ("gba/extension_bright_only_gpsp.png", 300, 474),
    GbaExtensionBrightOnlyArmgba => ("gba/extension_bright_only_armgba.png", 300, 474),
    GbaExtensionBrightOnlyMgbaTop => ("gba/extension_bright_only_mgba_top.png", 300, 474),
    GbaExtensionBrightOnlyMgbaBottom => ("gba/extension_bright_only_mgba_bottom.png", 300, 474),
    GbaExtensionBrightBare => ("gba/extension_bright_bare.png", 300, 474),
    GbaExtensionBrightLeds => ("gba/extension_bright_leds.png", 300, 474),
    GbaStageLeds => ("gba/stage_leds.png", 744, 418),
    GbaStageLedCloud => ("gba/stage_led_cloud.png", 744, 418),
    GbaStageLedCloudSweep => ("gba/stage_led_cloud_sweep.png", 1872, 34),
    GbaStageShellMask => ("gba/stage_shell_mask.png", 744, 418),
    GbaChip => ("gba/chip.png", 59, 41),
    GbaSocket => ("gba/socket.png", 64, 46),
    GbcExtension => ("gbc/extension.png", 392, 856),
    GbcExtArmgba => ("gbc/ext_armgba.png", 292, 280),
    GbcExtGpsp => ("gbc/ext_gpsp.png", 284, 280),
    GbcExtGpspBlank => ("gbc/ext_gpsp_blank.png", 284, 280),
    GbcStageShellMask => ("gbc/stage_shell_mask.png", 1443, 1634),
    GbcChipLabelMgba => ("gbc/chip_label_mgba.png", 248, 112),
    GbcChipLabelBlank => ("gbc/chip_label_blank.png", 248, 112),
    SfcExtension => ("sfc/extension.png", 340, 472),
    SfcExtensionSnes9x => ("sfc/extension_snes9x.png", 340, 472),
    SfcExtensionBare => ("sfc/extension_bare.png", 340, 472),
    SfcStageShellMask => ("sfc/stage_shell_mask.png", 912, 552),
    SfcChipSnes9x => ("sfc/chip_snes9x.png", 291, 235),
    SfcChipSupafaust => ("sfc/chip_supafaust.png", 291, 235),
    FcExtension => ("fc/extension.png", 420, 664),
    FcStageShellMask => ("fc/stage_shell_mask.png", 1440, 960),
    MdExtension => ("md/extension.png", 476, 716),
    MdCloudGba => ("md/cloud_gba.png", 168, 158),
    MdChipBase => ("md/chip_base.png", 324, 264),
    MdSocketBase => ("md/socket_base.png", 252, 183),
    SwapGbaArmgbaOff => ("swap/gba_armgba_off.png", 137, 146),
    SwapGbaArmgbaOn => ("swap/gba_armgba_on.png", 137, 146),
    SwapGbaGpspOff => ("swap/gba_gpsp_off.png", 132, 134),
    SwapGbaGpspOn => ("swap/gba_gpsp_on.png", 132, 134),
    SwapGbaMgbaOff => ("swap/gba_mgba_off.png", 137, 146),
    SwapGbaMgbaOn => ("swap/gba_mgba_on.png", 137, 146),
    SwapGbcArmgbaOff => ("swap/gbc_armgba_off.png", 240, 248),
    SwapGbcArmgbaOn => ("swap/gbc_armgba_on.png", 240, 248),
    SwapGbcGpspOff => ("swap/gbc_gpsp_off.png", 232, 236),
    SwapGbcGpspOn => ("swap/gbc_gpsp_on.png", 232, 236),
    SwapGbcMgbaOff => ("swap/gbc_mgba_off.png", 396, 443),
    SwapGbcMgbaOn => ("swap/gbc_mgba_on.png", 396, 443),
    SwapGlow => ("swap/glow.png", 128, 64),
    SwapSfcSnes9xOff => ("swap/sfc_snes9x_off.png", 249, 235),
    SwapSfcSnes9xOn => ("swap/sfc_snes9x_on.png", 249, 235),
    SwapSfcSupafaustOff => ("swap/sfc_supafaust_off.png", 249, 235),
    SwapSfcSupafaustOn => ("swap/sfc_supafaust_on.png", 249, 235),
    SwapShadow => ("swap/shadow.png", 128, 128),
    SwapSocketQfp => ("swap/socket_qfp.png", 256, 256),
}

#[cfg(feature = "external-assets")]
const PACK_MAGIC: &[u8; 8] = b"LSUIOPK1";
#[cfg(feature = "external-assets")]
const PACK_FILE: &str = "optional-ui.pak";

impl UiAsset {
    /// The six large picker stages load only when their picker opens.  All
    /// other optional art is baked by the post-first-frame UI worker and is
    /// stored in one sequentially-read pack instead of dozens of small files.
    pub fn is_packed(self) -> bool {
        !matches!(
            self,
            Self::GbStage
                | Self::GbcStage
                | Self::GbaStage
                | Self::FcStage
                | Self::SfcStage
                | Self::MdStage
        )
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
    use super::{embedded, AssetError, UiAsset};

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

    use super::{AssetError, UiAsset, PACK_FILE, PACK_MAGIC};

    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    static CACHE: [OnceLock<Result<Vec<u8>, AssetError>>; UiAsset::ALL.len()] =
        [const { OnceLock::new() }; UiAsset::ALL.len()];
    static PACK: OnceLock<Result<Vec<u8>, AssetError>> = OnceLock::new();

    /// Point the provider at `<card>/System/linkSlot/assets/ui`. Called once
    /// at device startup, before any UI face can be requested.
    pub fn install_root(root: &Path) -> bool {
        ROOT.set(root.to_path_buf()).is_ok()
    }

    fn read_asset(id: UiAsset, root: &Path) -> Result<Vec<u8>, AssetError> {
        let relative = id.relative_path();
        let path = root.join(relative);
        let shown = path.display().to_string();
        std::fs::read(&path).map_err(|error| AssetError {
            path: shown.clone(),
            reason: error.to_string(),
        })
    }

    fn load_pack(root: &Path) -> Result<&'static [u8], AssetError> {
        let path = root.join(PACK_FILE);
        let shown = path.display().to_string();
        let cached = PACK.get_or_init(|| {
            std::fs::read(&path).map_err(|error| AssetError {
                path: shown.clone(),
                reason: error.to_string(),
            })
        });
        match cached {
            Ok(bytes) => Ok(bytes.as_slice()),
            Err(error) => Err(error.clone()),
        }
    }

    /// Locate one record in `[magic][u32 count]` followed by repeated
    /// `[u16 name_len][name][u32 data_len][data]`.
    pub(super) fn find_pack_entry(
        pack: &[u8],
        wanted: &str,
    ) -> Result<Option<(usize, usize)>, &'static str> {
        if pack.len() < 12 || &pack[..8] != PACK_MAGIC {
            return Err("可选 UI 资源包头无效");
        }
        let count = u32::from_le_bytes(pack[8..12].try_into().unwrap()) as usize;
        if count > 4096 {
            return Err("可选 UI 资源包条目数异常");
        }
        let mut at = 12usize;
        for _ in 0..count {
            let name_len = usize::from(u16::from_le_bytes(
                pack.get(at..at + 2)
                    .ok_or("资源包条目名长度被截断")?
                    .try_into()
                    .unwrap(),
            ));
            at += 2;
            let name =
                std::str::from_utf8(pack.get(at..at + name_len).ok_or("资源包条目名被截断")?)
                    .map_err(|_| "资源包条目名不是 UTF-8")?;
            at += name_len;
            let size = u32::from_le_bytes(
                pack.get(at..at + 4)
                    .ok_or("资源包条目长度被截断")?
                    .try_into()
                    .unwrap(),
            ) as usize;
            at += 4;
            let end = at.checked_add(size).ok_or("资源包条目长度溢出")?;
            if end > pack.len() {
                return Err("资源包条目数据被截断");
            }
            if name == wanted {
                return Ok(Some((at, end)));
            }
            at = end;
        }
        Ok(None)
    }

    pub fn get(id: UiAsset) -> Result<&'static [u8], AssetError> {
        let Some(root) = ROOT.get() else {
            return Err(AssetError {
                path: id.relative_path().to_string(),
                reason: "外置素材目录尚未初始化".into(),
            });
        };
        if id.is_packed() {
            let pack = load_pack(root)?;
            return match find_pack_entry(pack, id.relative_path()) {
                Ok(Some((start, end))) => Ok(&pack[start..end]),
                Ok(None) => Err(AssetError {
                    path: format!("{PACK_FILE}:{}", id.relative_path()),
                    reason: "资源包中缺少该条目".into(),
                }),
                Err(reason) => Err(AssetError {
                    path: PACK_FILE.into(),
                    reason: reason.into(),
                }),
            };
        }
        let cached = CACHE[id.index()].get_or_init(|| read_asset(id, root));
        match cached {
            Ok(bytes) => Ok(bytes.as_slice()),
            Err(error) => Err(error.clone()),
        }
    }
}

/// Configure `<card>/System/linkSlot/assets/ui` for the external-assets build.
/// A no-op for embedded desktop builds.
pub fn install_root(assets_root: &Path) -> bool {
    storage::install_root(assets_root)
}

/// Return the bytes for `id`, reading and caching them once in device builds.
pub fn get(id: UiAsset) -> Result<&'static [u8], AssetError> {
    storage::get(id)
}

fn placeholder(id: UiAsset, rgba: [u8; 4]) -> CartFace {
    let (w, h) = id.dimensions();
    CartFace {
        rgba: rgba.repeat((w * h) as usize),
        w,
        h,
    }
}

/// Decode optional art, or return a correctly-sized transparent face if the
/// card asset is absent/corrupt. Missing overlays/boards therefore disappear
/// cleanly instead of painting opaque rectangles or panicking.
pub fn face_or_placeholder(id: UiAsset) -> CartFace {
    match get(id) {
        Ok(bytes) => {
            if let Some((rgba, w, h)) = crate::decode_bytes(bytes) {
                return CartFace { rgba, w, h };
            }
            eprintln!(
                "slot-ui: 外置素材解码失败 {}；使用透明占位图",
                id.relative_path()
            );
        }
        Err(error) => eprintln!("slot-ui: 外置素材不可用 {error}；使用透明占位图"),
    }
    placeholder(id, [0, 0, 0, 0])
}

/// Picker stages are opaque photographs; a missing stage shows a neutral plate
/// of the original dimensions so the rest of the picker stays usable.
pub fn stage_face_or_placeholder(id: UiAsset) -> CartFace {
    match get(id) {
        Ok(bytes) => {
            if let Some((rgba, w, h)) = crate::decode_bytes(bytes) {
                return CartFace { rgba, w, h };
            }
            eprintln!(
                "slot-ui: 外置素材解码失败 {}；使用占位图",
                id.relative_path()
            );
        }
        Err(error) => eprintln!("slot-ui: 外置素材不可用 {error}；使用占位图"),
    }
    placeholder(id, [56, 50, 48, 255])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picker_stage_bytes_are_available() {
        #[cfg(feature = "external-assets")]
        let _asset_root = {
            // Other library tests exercise the embedded layout; this focused
            // test supplies a temporary card tree for the real disk path.
            external_test_root()
        };
        for id in UiAsset::ALL {
            let bytes = get(*id).expect("optional art should be available");
            assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "{id:?}");
            let (w, h) = id.dimensions();
            assert_eq!(&bytes[16..24], &[w.to_be_bytes(), h.to_be_bytes()].concat());
        }
    }

    #[test]
    fn missing_stage_is_an_opaque_original_size_plate() {
        let (w, h) = UiAsset::GbStage.dimensions();
        let face = placeholder(UiAsset::GbStage, [56, 50, 48, 255]);
        assert_eq!((face.w, face.h), (w, h));
        assert_eq!(face.rgba.len(), (w * h * 4) as usize);
        assert!(face.rgba.chunks_exact(4).all(|px| px == [56, 50, 48, 255]));
    }

    #[test]
    fn missing_overlay_is_transparent_and_keeps_pixel_coordinates_safe() {
        let (w, h) = UiAsset::SwapGbcMgbaOn.dimensions();
        let face = placeholder(UiAsset::SwapGbcMgbaOn, [0, 0, 0, 0]);
        assert_eq!((face.w, face.h), (w, h));
        assert_eq!(face.rgba.len(), (w * h * 4) as usize);
        assert!(face.rgba.iter().all(|byte| *byte == 0));
    }

    #[cfg(feature = "external-assets")]
    #[test]
    fn packed_reader_rejects_bad_or_truncated_containers() {
        assert!(storage::find_pack_entry(b"bad", "gba/extension.png").is_err());
        let mut bad_count = PACK_MAGIC.to_vec();
        bad_count.extend_from_slice(&1u32.to_le_bytes());
        bad_count.extend_from_slice(&10u16.to_le_bytes());
        assert!(storage::find_pack_entry(&bad_count, "gba/extension.png").is_err());
    }

    #[cfg(feature = "external-assets")]
    fn external_test_root() -> tempfile::TempDir {
        let temp = tempfile::tempdir().unwrap();
        let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
        let packed: Vec<UiAsset> = UiAsset::ALL
            .iter()
            .copied()
            .filter(|id| id.is_packed())
            .collect();
        assert_eq!(packed.len(), 54);
        let mut blob = Vec::new();
        blob.extend_from_slice(PACK_MAGIC);
        blob.extend_from_slice(&(packed.len() as u32).to_le_bytes());
        for id in &packed {
            let name = id.relative_path().as_bytes();
            let data = std::fs::read(assets.join(id.relative_path())).unwrap();
            blob.extend_from_slice(&(name.len() as u16).to_le_bytes());
            blob.extend_from_slice(name);
            blob.extend_from_slice(&(data.len() as u32).to_le_bytes());
            blob.extend_from_slice(&data);
        }
        std::fs::write(temp.path().join(PACK_FILE), blob).unwrap();
        for id in UiAsset::ALL.iter().copied().filter(|id| !id.is_packed()) {
            let target = temp.path().join(id.relative_path());
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::copy(assets.join(id.relative_path()), target).unwrap();
        }
        assert!(install_root(temp.path()));
        temp
    }
}
