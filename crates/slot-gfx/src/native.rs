//! The handheld display surface for the platform we run on.
//!
//! BaseOS uses the vendor fbdev EGL (`FbdevSurface`); PaperPlane (mainline
//! kernel, Mesa) uses DRM/KMS + GBM (`KmsSurface`).  The rest of the app only
//! ever sees this enum behind the `Surface` trait.

use crate::egl::EglLibs;
use crate::fbdev::FbdevSurface;
use crate::kms::{KmsPrepared, KmsSurface, KmsTarget};
use crate::surface::{GfxError, Surface};
use std::collections::HashSet;
use std::ffi::c_void;
use std::time::Instant;

struct PrepareDiag {
    started: Instant,
    stat_before: Option<(u64, u64, u64, u64)>,
    maps_before: HashSet<String>,
}

impl PrepareDiag {
    fn read_stat() -> Option<(u64, u64, u64, u64)> {
        let text = std::fs::read_to_string("/proc/self/stat").ok()?;
        let after_comm = text.rsplit_once(')')?.1;
        let fields: Vec<&str> = after_comm.split_whitespace().collect();
        let minflt = fields.get(7)?.parse().ok()?;
        let majflt = fields.get(9)?.parse().ok()?;
        let utime = fields.get(11)?.parse().ok()?;
        let stime = fields.get(12)?.parse().ok()?;
        Some((minflt, majflt, utime, stime))
    }

    fn read_so_maps() -> HashSet<String> {
        let Ok(text) = std::fs::read_to_string("/proc/self/maps") else {
            return HashSet::new();
        };
        text.lines()
            .filter_map(|l| l.split_whitespace().nth(5))
            .filter(|p| p.starts_with('/') && p.contains(".so"))
            .map(str::to_string)
            .collect()
    }

    fn start() -> Self {
        Self {
            started: Instant::now(),
            stat_before: Self::read_stat(),
            maps_before: Self::read_so_maps(),
        }
    }

    fn finish(self) -> String {
        let wall_ms = self.started.elapsed().as_millis();
        let stat_part = match (self.stat_before, Self::read_stat()) {
            (Some((min0, maj0, u0, s0)), Some((min1, maj1, u1, s1))) => format!(
                "flt=maj{}/min{} ticks=u{}+s{}",
                maj1.saturating_sub(maj0),
                min1.saturating_sub(min0),
                u1.saturating_sub(u0),
                s1.saturating_sub(s0)
            ),
            _ => "stat=?".into(),
        };
        let mut added: Vec<(u64, String)> = Self::read_so_maps()
            .into_iter()
            .filter(|p| !self.maps_before.contains(p))
            .map(|p| {
                let kb = std::fs::metadata(&p).map(|m| m.len() / 1024).unwrap_or(0);
                (kb, p)
            })
            .collect();
        added.sort_by(|a, b| b.0.cmp(&a.0));
        let libs: Vec<String> = added
            .into_iter()
            .take(8)
            .map(|(kb, p)| format!("{p}({kb}K)"))
            .collect();
        format!("wall={wall_ms}ms {stat_part} new_so=[{}]", libs.join(", "))
    }
}

pub enum NativeSurface {
    Fbdev(Box<FbdevSurface>),
    Kms(Box<KmsSurface>),
}

/// Result of background display preloading (`EglLibs::load`, plus `KmsPrepared`
/// on PaperPlane/KMS so `eglInitialize` overlaps with boot I/O and prebake).
pub enum NativePreload {
    EglLibs(EglLibs),
    KmsPrepared(Box<KmsPrepared>),
}

/// True when the environment describes a PaperPlane frontend session.
fn paperplane_session() -> bool {
    let non_empty = |name: &str| {
        std::env::var(name)
            .ok()
            .is_some_and(|v| !v.trim().is_empty())
    };
    std::env::var("SLOT_PLATFORM")
        .ok()
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("paperplane"))
        || non_empty("PAPERPLANE_RUN")
        || non_empty("PAPERPLANE_BUILD_ID")
}

/// Whether the DRM/KMS backend should be used.  `SLOT_DISPLAY` (`kms` or
/// `fbdev`) overrides the platform default for debugging.
pub fn prefer_kms() -> bool {
    match std::env::var("SLOT_DISPLAY") {
        Ok(v) if v.trim().eq_ignore_ascii_case("kms") || v.trim().eq_ignore_ascii_case("gbm") => {
            true
        }
        Ok(v) if v.trim().eq_ignore_ascii_case("fbdev") || v.trim().eq_ignore_ascii_case("fb0") => {
            false
        }
        _ => paperplane_session(),
    }
}

impl NativeSurface {
    pub fn is_kms(&self) -> bool {
        matches!(self, NativeSurface::Kms(_))
    }

    pub fn backend_name(&self) -> &'static str {
        if self.is_kms() {
            "kms"
        } else {
            "fbdev"
        }
    }

    pub fn probe_panel_size() -> (u32, u32) {
        if prefer_kms() {
            KmsSurface::probe_panel_size()
        } else {
            FbdevSurface::probe_panel_size()
        }
    }

    pub fn new() -> Result<Self, GfxError> {
        NativeSurface::new_with_libs(EglLibs::load()?)
    }

    pub fn new_with_libs(libs: EglLibs) -> Result<Self, GfxError> {
        if prefer_kms() {
            KmsSurface::new_with_libs(libs).map(|s| NativeSurface::Kms(Box::new(s)))
        } else {
            FbdevSurface::new_with_libs(libs).map(|s| NativeSurface::Fbdev(Box::new(s)))
        }
    }

    pub fn preload() -> Result<NativePreload, GfxError> {
        let libs = EglLibs::load()?;
        crate::boot_mark::mark("egl libs loaded");
        if prefer_kms() {
            let diag = PrepareDiag::start();
            let res = KmsSurface::prepare_panel(libs)
                .map(|p| NativePreload::KmsPrepared(Box::new(p)));
            eprintln!("slot: kms prepare diag: {}", diag.finish());
            res
        } else {
            Ok(NativePreload::EglLibs(libs))
        }
    }

    pub fn new_with_preload(preload: NativePreload) -> Result<Self, GfxError> {
        match preload {
            NativePreload::KmsPrepared(prepared) => {
                KmsSurface::finish_prepared(*prepared).map(|s| NativeSurface::Kms(Box::new(s)))
            }
            NativePreload::EglLibs(libs) => NativeSurface::new_with_libs(libs),
        }
    }

    /// Open a DRM/KMS surface on the HDMI connector (TV host mode on
    /// PaperPlane, where the vendor disp ioctls do not exist).
    pub fn new_kms_hdmi(libs: EglLibs, size: (u32, u32)) -> Result<Self, GfxError> {
        KmsSurface::new_on(KmsTarget::Hdmi, size, libs).map(|s| NativeSurface::Kms(Box::new(s)))
    }

    /// The HDMI output's host mode (1280x720 preferred, else 1920x1080), when
    /// a TV is connected; `None` without a DRM HDMI output (or on BaseOS).
    pub fn probe_hdmi_size() -> Option<(u32, u32)> {
        crate::kms::probe_hdmi_size()
    }

    /// Lock the presentation to vblank where the backend needs it explicitly:
    /// the fbdev EGL swap can tear on BaseOS, while the KMS backend already
    /// waits for the page-flip event in `swap`.
    pub fn set_vblank_sync(&mut self, enabled: bool) {
        if let NativeSurface::Fbdev(s) = self {
            s.set_vblank_sync(enabled);
        }
    }

    pub fn claim_master(&self) {
        if let NativeSurface::Kms(s) = self {
            s.claim_master();
        }
    }
}

impl Surface for NativeSurface {
    fn make_current(&mut self) -> Result<(), GfxError> {
        match self {
            NativeSurface::Fbdev(s) => s.make_current(),
            NativeSurface::Kms(s) => s.make_current(),
        }
    }

    fn window_size(&self) -> (u32, u32) {
        match self {
            NativeSurface::Fbdev(s) => s.window_size(),
            NativeSurface::Kms(s) => s.window_size(),
        }
    }

    fn swap(&mut self) -> Result<(), GfxError> {
        match self {
            NativeSurface::Fbdev(s) => s.swap(),
            NativeSurface::Kms(s) => s.swap(),
        }
    }

    fn proc_address(&self, name: &str) -> *const c_void {
        match self {
            NativeSurface::Fbdev(s) => s.proc_address(name),
            NativeSurface::Kms(s) => s.proc_address(name),
        }
    }
}
