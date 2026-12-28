//! Runtime art + geometry for the single-main PCB core-swap animation.
//!
//! All sprites are derived offline from the existing baked photographic artwork
//! (see `.planning/export_core_swap_assets.py`). Device builds keep these
//! non-first-frame sprites on the card and read them in the background UI-face
//! worker; desktop/test builds still embed them. Only GBA / GB / GBC / SFC
//! expose swap art; FC and MD keep their existing immediate behaviour.

use slot_store::{Core, Platform};

use crate::assets::{face_or_placeholder, UiAsset};
use crate::cart::CartFace;

const GBA_MGBA_OFF: UiAsset = UiAsset::SwapGbaMgbaOff;
const GBA_MGBA_ON: UiAsset = UiAsset::SwapGbaMgbaOn;
const GBA_GPSP_OFF: UiAsset = UiAsset::SwapGbaGpspOff;
const GBA_GPSP_ON: UiAsset = UiAsset::SwapGbaGpspOn;
const GBA_ARQGBA_OFF: UiAsset = UiAsset::SwapGbaArmgbaOff;
const GBA_ARQGBA_ON: UiAsset = UiAsset::SwapGbaArmgbaOn;

const GBC_MGBA_OFF: UiAsset = UiAsset::SwapGbcMgbaOff;
const GBC_MGBA_ON: UiAsset = UiAsset::SwapGbcMgbaOn;
const GBC_GPSP_OFF: UiAsset = UiAsset::SwapGbcGpspOff;
const GBC_GPSP_ON: UiAsset = UiAsset::SwapGbcGpspOn;
const GBC_ARQGBA_OFF: UiAsset = UiAsset::SwapGbcArmgbaOff;
const GBC_ARQGBA_ON: UiAsset = UiAsset::SwapGbcArmgbaOn;

const SFC_SNES9X_OFF: UiAsset = UiAsset::SwapSfcSnes9xOff;
const SFC_SNES9X_ON: UiAsset = UiAsset::SwapSfcSnes9xOn;
const SFC_SUPAFAUST_OFF: UiAsset = UiAsset::SwapSfcSupafaustOff;
const SFC_SUPAFAUST_ON: UiAsset = UiAsset::SwapSfcSupafaustOn;

const SOCKET_PNG: UiAsset = UiAsset::SwapSocketQfp;
const SHADOW_PNG: UiAsset = UiAsset::SwapShadow;
const GLOW_PNG: UiAsset = UiAsset::SwapGlow;
const GBA_BARE_EXT_PNG: UiAsset = UiAsset::GbaExtensionBrightBare;
const SFC_BARE_EXT_PNG: UiAsset = UiAsset::SfcExtensionBare;

/// `(off, on)` transparent QFP sprites for one platform/core, if that platform
/// participates in the swap animation.
pub fn swap_chip(platform: Platform, core: Core) -> Option<(CartFace, CartFace)> {
    let pair = match platform {
        Platform::Gba => match core {
            Core::Mgba => (GBA_MGBA_OFF, GBA_MGBA_ON),
            Core::Gpsp => (GBA_GPSP_OFF, GBA_GPSP_ON),
            Core::Arqgba => (GBA_ARQGBA_OFF, GBA_ARQGBA_ON),
            _ => return None,
        },
        Platform::Gb | Platform::Gbc => match core {
            Core::Mgba => (GBC_MGBA_OFF, GBC_MGBA_ON),
            Core::Gpsp => (GBC_GPSP_OFF, GBC_GPSP_ON),
            Core::Arqgba => (GBC_ARQGBA_OFF, GBC_ARQGBA_ON),
            _ => return None,
        },
        Platform::Sfc => match core {
            Core::Snes9x => (SFC_SNES9X_OFF, SFC_SNES9X_ON),
            Core::Snes => (SFC_SUPAFAUST_OFF, SFC_SUPAFAUST_ON),
            _ => return None,
        },
        _ => return None,
    };
    Some((face_or_placeholder(pair.0), face_or_placeholder(pair.1)))
}

/// Shared empty QFP socket footprint drawn over the baked main chip while it is out.
pub fn socket_face() -> CartFace {
    face_or_placeholder(SOCKET_PNG)
}

pub fn shadow_face() -> CartFace {
    face_or_placeholder(SHADOW_PNG)
}

pub fn glow_face() -> CartFace {
    face_or_placeholder(GLOW_PNG)
}

/// Companion board with every bay empty (GBA bright-emerald / SFC sage plate).
pub fn bare_extension(platform: Platform) -> Option<CartFace> {
    match platform {
        Platform::Gba => Some(face_or_placeholder(GBA_BARE_EXT_PNG)),
        Platform::Sfc => Some(face_or_placeholder(SFC_BARE_EXT_PNG)),
        _ => None,
    }
}

/// Rest-space geometry for one platform's single-main swap.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct SwapGeometry {
    /// Main socket chip center / rest size (logical 720×480 pixels).
    pub main_center: (f32, f32),
    pub main_size: (f32, f32),
    /// Companion board bays 0 (upper) and 1 (lower): chip centers and rest size.
    pub bay_centers: [(f32, f32); 2],
    pub bay_size: (f32, f32),
    /// Opaque socket-footprint rectangle (x, y, w, h) covering the baked main QFP.
    pub socket_rect: (f32, f32, f32, f32),
    /// LED lens offset from the main chip center (for the touchdown bloom).
    pub led_offset: (f32, f32),
    /// Resting alpha of an unfocused standby module on the companion board.
    pub standby_alpha: f32,
}

impl SwapGeometry {
    /// Full rest rectangle of a chip pose centered at `(cx, cy)` with size `(w, h)`.
    pub fn rect_at(&self, cx: f32, cy: f32, w: f32, h: f32) -> (f32, f32, f32, f32) {
        (cx - w / 2.0, cy - h / 2.0, w, h)
    }
}

/// Geometry for the approved platforms (GBA, GB, GBC, SFC); `None` for FC/MD.
pub fn swap_geometry(platform: Platform) -> Option<SwapGeometry> {
    match platform {
        Platform::Gba => {
            let main = (crate::gba_picker::BRIGHT_U1_CENTER_X, crate::gba_picker::BRIGHT_U1_CENTER_Y);
            let bays = [
                (
                    crate::gba_picker::BRIGHT_EXPANSION_CENTER_X,
                    crate::gba_picker::BRIGHT_BAY_CENTERS_Y[0],
                ),
                (
                    crate::gba_picker::BRIGHT_EXPANSION_CENTER_X,
                    crate::gba_picker::BRIGHT_BAY_CENTERS_Y[1],
                ),
            ];
            Some(SwapGeometry {
                main_center: main,
                main_size: (85.0, 88.0),
                bay_centers: bays,
                bay_size: (63.0, 67.0),
                socket_rect: (main.0 - 48.0, main.1 - 49.0, 96.0, 98.0),
                led_offset: (0.0, 21.5),
                standby_alpha: crate::gba_picker::STANDBY_REST_ALPHA,
            })
        }
        Platform::Gbc => Some(SwapGeometry {
            main_center: (222.8, 264.5),
            main_size: (68.8, 77.0),
            bay_centers: [(500.8, 212.4), (500.8, 301.5)],
            bay_size: (66.5, 69.0),
            socket_rect: (222.8 - 39.0, 264.5 - 43.0, 78.0, 86.0),
            led_offset: (0.0, 15.0),
            standby_alpha: crate::gbc_picker::STANDBY_REST_ALPHA,
        }),
        Platform::Gb => Some(SwapGeometry {
            main_center: (239.2, 207.8),
            main_size: (68.2, 76.2),
            bay_centers: [(486.2, 212.4), (486.2, 301.5)],
            bay_size: (66.5, 69.0),
            socket_rect: (239.2 - 39.0, 207.8 - 43.0, 78.0, 86.0),
            led_offset: (0.0, 15.0),
            standby_alpha: crate::gb_picker::STANDBY_REST_ALPHA,
        }),
        Platform::Sfc => Some(SwapGeometry {
            main_center: (266.0, 242.0),
            main_size: (83.0, 78.4),
            bay_centers: [(624.5, 207.0), (623.4, 275.0)],
            bay_size: (61.0, 60.0),
            socket_rect: (266.0 - 47.5, 242.0 - 44.2, 95.0, 88.4),
            led_offset: (0.0, 20.5),
            standby_alpha: crate::sfc_picker::STANDBY_REST_ALPHA,
        }),
        _ => None,
    }
}
