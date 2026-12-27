//! Device/helper Web backend: a small supervisor around the on-demand
//! `linkslot-web` daemon, plus the same facade methods `App` uses for the
//! in-process server.

pub use slot_card_ops::settings;

pub const PORT_START: u16 = 8080;
pub const PORT_END: u16 = 8089;
pub const DEFAULT_CANVAS: (u32, u32) = (720, 480);
pub use slot_web_proto::BgmRequest;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Mutex;

use slot_web_client::{HostEvent, Supervisor, START_TIMEOUT};
use slot_web_proto::{Init, Reply, BUILD_ID, PROTO_VERSION};

use crate::led::{LedRuntimeSnapshot, PreviewRequest};

fn helper_path() -> Result<PathBuf, String> {
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os("SLOT_WEB_HELPER") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Ok(path);
        }
        return Err(format!("SLOT_WEB_HELPER 指向的文件不存在：{}", path.display()));
    }
    // The device launcher runs linkSlot through ld-linux. `current_exe()`
    // then names the loader, not the frontend, so resolve through the shared
    // loader-aware helper locator before looking beside the executable.
    let exe = slot_card_ops::program_paths::frontend_exe()
        .ok_or_else(|| "无法定位主程序路径".to_string())?;
    let mut dir = exe
        .parent()
        .ok_or_else(|| "主程序没有父目录".to_string())?
        .to_path_buf();
    if dir.file_name().and_then(|name| name.to_str()) == Some("deps") {
        if let Some(parent) = dir.parent() {
            dir = parent.to_path_buf();
        }
    }
    let candidate = dir.join(format!("linkslot-web{}", std::env::consts::EXE_SUFFIX));
    let meta = std::fs::metadata(&candidate)
        .map_err(|_| format!("未找到 Web 组件（linkslot-web）：{}", candidate.display()))?;
    if !meta.is_file() {
        return Err(format!("Web 组件不是普通文件：{}", candidate.display()));
    }
    let _ = meta;
    Ok(candidate)
}

fn media_helper_sibling(web_helper: &std::path::Path) -> Option<String> {
    let sibling = web_helper
        .parent()?
        .join(format!("linkslot-media{}", std::env::consts::EXE_SUFFIX));
    sibling.is_file().then(|| sibling.to_string_lossy().into_owned())
}

/// Handle to a running helper daemon.  Dropping it stops the daemon.
pub struct WebServer {
    inner: Supervisor,
    previews: Mutex<VecDeque<PreviewRequest>>,
}

impl WebServer {
    pub fn start(root: PathBuf) -> Result<WebServer, String> {
        Self::start_with(root, DEFAULT_CANVAS)
    }

    pub fn start_with(root: PathBuf, canvas: (u32, u32)) -> Result<WebServer, String> {
        Self::start_inner(root, canvas, None)
    }

    /// Start the helper using an already-known LAN IPv4 address, avoiding an
    /// extra `slot-wifi.sh status` fork inside the helper when the caller just
    /// learned the IP.
    pub fn start_with_ip(
        root: PathBuf,
        ip: String,
        canvas: (u32, u32),
    ) -> Result<WebServer, String> {
        let trimmed = ip.trim();
        if trimmed.is_empty() {
            return Self::start_with(root, canvas);
        }
        Self::start_inner(root, canvas, Some(trimmed.to_string()))
    }

    fn start_inner(
        root: PathBuf,
        canvas: (u32, u32),
        ip: Option<String>,
    ) -> Result<WebServer, String> {
        let helper = helper_path()?;
        let mut args: Vec<std::ffi::OsString> = vec![
            "--ipc-stdio".into(),
            "--root".into(),
            root.as_os_str().to_owned(),
            "--canvas".into(),
            format!("{}x{}", canvas.0, canvas.1).into(),
            "--port-start".into(),
            PORT_START.to_string().into(),
            "--port-end".into(),
            PORT_END.to_string().into(),
        ];
        if let Some(ip) = ip {
            args.push("--ip".into());
            args.push(ip.into());
        }
        let init = Init {
            root: root.to_string_lossy().into_owned(),
            canvas,
            proto: PROTO_VERSION,
            build_id: BUILD_ID.to_string(),
            developer_mode: crate::linkcfg::read_developer_mode(&root),
            writable: false,
            media_helper: media_helper_sibling(&helper),
        };
        let (inner, _ready) = Supervisor::start(&helper, &args, init, START_TIMEOUT)?;
        Ok(WebServer {
            inner,
            previews: Mutex::new(VecDeque::new()),
        })
    }

    pub fn url(&self) -> &str {
        self.inner.url()
    }

    pub fn port(&self) -> u16 {
        self.inner.port()
    }

    pub fn set_writable(&self, writable: bool) {
        self.inner.set_writable(writable);
    }

    pub fn set_developer_mode(&self, enabled: bool) {
        self.inner.set_developer_mode(enabled);
    }

    pub fn running(&self) -> bool {
        self.inner.running()
    }

    pub fn busy(&self) -> bool {
        self.inner.busy()
    }

    pub fn recently_active(&self, within: std::time::Duration) -> bool {
        self.inner.recently_active(within)
    }

    pub fn take_library_changed(&self) -> bool {
        self.inner.take_library_changed()
    }

    pub fn wallpaper_effects(&self) -> settings::WallpaperEffects {
        self.inner.wallpaper_effects()
    }

    pub fn set_wallpaper_effects(&self, effects: settings::WallpaperEffects) {
        self.inner.set_wallpaper_effects(effects);
    }

    pub fn led_generation(&self) -> u64 {
        self.inner.led_generation()
    }

    pub fn sfx_generation(&self) -> u64 {
        self.inner.sfx_generation()
    }

    pub fn take_led_preview(&self) -> Option<PreviewRequest> {
        self.previews
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pop_front()
    }

    pub fn set_led_runtime(&self, snapshot: LedRuntimeSnapshot) {
        if let Ok(value) = serde_json::to_value(&snapshot) {
            self.inner.set_led_runtime(value);
        }
    }

    /// Helper mode applies clock requests synchronously through IPC; queued
    /// polling methods stay for API compatibility.
    pub fn take_clock_request(&self) -> Option<(i64, i16)> {
        None
    }

    pub fn take_bgm_request(&self) -> Option<BgmRequest> {
        None
    }

    // ---- helper-IPC helpers used by App::poll_web_ipc ----

    pub fn drain_host_events(&mut self) -> Vec<HostEvent> {
        self.inner.drain_host_events()
    }

    pub fn respond_reply(&self, id: u64, reply: Reply) -> Result<(), String> {
        self.inner.respond_reply(id, reply)
    }

    pub fn respond_job(
        &self,
        id: u64,
        granted: bool,
        error: Option<String>,
    ) -> Result<(), String> {
        self.inner.respond_job(id, granted, error)
    }

    pub fn queue_led_preview(&self, request: PreviewRequest) {
        self.previews
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push_back(request);
    }

    pub fn mark_busy(&self, job_id: u64) {
        self.inner.mark_busy(job_id);
    }

    pub fn bump_led_generation(&self) {
        self.inner.bump_led_generation();
    }

    pub fn stop(&mut self) {
        self.inner.stop();
    }
}

impl Drop for WebServer {
    fn drop(&mut self) {
        self.stop();
    }
}
