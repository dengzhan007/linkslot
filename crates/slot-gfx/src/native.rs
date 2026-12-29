//! The handheld display surface on PaperPlane (mainline DRM/KMS + GBM).
//!
//! The rest of the app only ever sees this wrapper behind the `Surface` trait.

use crate::egl::EglLibs;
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

pub struct NativeSurface(Box<KmsSurface>);

/// Result of background display preloading (`EglLibs::load` + `KmsPrepared` so
/// `eglInitialize` overlaps with boot I/O and prebake).
pub struct NativePreload(Box<KmsPrepared>);

impl NativeSurface {
    pub fn backend_name(&self) -> &'static str {
        "kms"
    }

    pub fn probe_panel_size() -> (u32, u32) {
        KmsSurface::probe_panel_size()
    }

    pub fn new() -> Result<Self, GfxError> {
        NativeSurface::new_with_libs(EglLibs::load()?)
    }

    pub fn new_with_libs(libs: EglLibs) -> Result<Self, GfxError> {
        KmsSurface::new_with_libs(libs).map(|s| NativeSurface(Box::new(s)))
    }

    pub fn preload() -> Result<NativePreload, GfxError> {
        let libs = EglLibs::load()?;
        crate::boot_mark::mark("egl libs loaded");
        let diag = PrepareDiag::start();
        let res = KmsSurface::prepare_panel(libs).map(|p| NativePreload(Box::new(p)));
        eprintln!("slot: kms prepare diag: {}", diag.finish());
        res
    }

    pub fn new_with_preload(preload: NativePreload) -> Result<Self, GfxError> {
        KmsSurface::finish_prepared(*preload.0).map(|s| NativeSurface(Box::new(s)))
    }

    /// Open a DRM/KMS surface on the HDMI connector (TV host mode).
    pub fn new_kms_hdmi(libs: EglLibs, size: (u32, u32)) -> Result<Self, GfxError> {
        KmsSurface::new_on(KmsTarget::Hdmi, size, libs).map(|s| NativeSurface(Box::new(s)))
    }

    /// The HDMI output's mode (1280x720 preferred, else 1920x1080) when a TV is
    /// connected; `None` without a DRM HDMI output.
    pub fn probe_hdmi_size() -> Option<(u32, u32)> {
        crate::kms::probe_hdmi_size()
    }

    pub fn claim_master(&self) {
        self.0.claim_master();
    }
}

impl Surface for NativeSurface {
    fn make_current(&mut self) -> Result<(), GfxError> {
        self.0.make_current()
    }

    fn window_size(&self) -> (u32, u32) {
        self.0.window_size()
    }

    fn swap(&mut self) -> Result<(), GfxError> {
        self.0.swap()
    }

    fn proc_address(&self, name: &str) -> *const c_void {
        self.0.proc_address(name)
    }
}