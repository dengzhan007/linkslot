//! Slot's built-in Web management service.
//!
//! A std-only HTTP/1.1 server started in-process by the Slot frontend.  It
//! serves one embedded single-page app (overview / game library / saves / file
//! browser / cloud sync / Lua scripts / Wi-Fi / about) plus a small JSON API so
//! a phone or PC on the same LAN can browse, edit covers and replace ROMs.  There is no
//! authentication by design; the service is only reachable from the home
//! network and all writes additionally require the `X-Slot-Web: 1` header sent
//! by the embedded page.
//!
//! Lifecycle (owned by `App`):
//!
//! ```ignore
//! let mut web = WebServer::start(root)?;   // device: Wi-Fi + IPv4; desktop: PC LAN or loopback
//! web.set_writable(false);                 // game or sync running
//! // ...
//! web.stop();                              // also happens on Drop
//! ```

mod achievements;
mod api;
mod apps;
mod arcade_zip;
mod assets;
mod files;
mod gbastation;
pub(crate) mod http;
mod i18n;
mod led;
mod link_trust;
mod logs;
mod masks;
mod backdrops;
mod bezels;
mod bgm;
mod boot_intro;
mod sfx;
mod mod_docs;
mod mods;
mod modui;
mod packs;
mod play;
pub(crate) mod roms;
mod saves;
mod save_upload;
mod shots;
pub(crate) mod upgrade;
mod system_update;
pub(crate) mod zip_import;
mod tianma;
mod collection;

#[cfg(test)]
mod tests;

use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use http::{Method, Request, Response};
pub use slot_card_ops::{paths, settings, util};
pub use slot_web_proto::BgmRequest;
use slot_web_proto::{Message, Reply, StateRequest};

/// First port tried by [`WebServer::start`].
pub const PORT_START: u16 = 8080;
/// Last port tried by [`WebServer::start`].
pub const PORT_END: u16 = 8089;
/// Connections served concurrently; further clients get a 503.
const MAX_CONNECTIONS: usize = 8;
/// Socket read/write timeout for one request.
const IO_TIMEOUT: Duration = Duration::from_secs(10);
/// The canvas used when the caller cannot name one (tests, the QA harness).
///
/// The UI hands the real canvas to [`WebServer::start_with`]; the per-machine
/// mask editor needs it because a mask is authored at exactly the size the
/// frontend draws it at, which differs per panel.
pub const DEFAULT_CANVAS: (u32, u32) = (720, 480);

/// Cached `/api/roms` answer: `(generation, language, built_at, json)`.
type LibraryCacheEntry = (u64, slot_i18n::Language, Instant, Vec<u8>);

/// State shared by the listener and every connection thread.
pub struct Shared {
    pub(crate) root: PathBuf,
    pub(crate) writable: AtomicBool,
    /// Opt-in developer mode: lifts the Web file browser's Config/System and
    /// symlink/root protections. Booted from the card's saved setting and kept
    /// live in sync with the handheld menu by [`WebServer::set_developer_mode`].
    developer_mode: AtomicBool,
    /// True while a web-triggered linkSlot sync is running.  The device UI
    /// reads this so it cannot start a game in the middle of a sync.
    pub(crate) busy: Arc<AtomicBool>,
    /// Set when the Web page replaces a ROM or cover.  The shelf re-reads the
    /// library and rebuilds its cart faces when the Web menu closes.
    pub(crate) library_changed: Arc<AtomicBool>,
    stop: AtomicBool,
    active: AtomicUsize,
    /// Elapsed seconds since `started` of the most recent HTTP request, or
    /// `u64::MAX` if no request has been served yet.
    last_request_secs: AtomicU64,
    pub(crate) started: Instant,
    pub(crate) port: u16,
    pub(crate) url: String,
    /// Lazily resolved `linkSlot version` (2 s cap, cached for the session).
    pub(crate) link_version: OnceLock<String>,
    /// DEV build label from `linkSlot/version.json`, only when its base version
    /// and commit match this running binary. Release builds store `None`.
    pub(crate) slot_dev: OnceLock<Option<String>>,
    /// Lazily resolved `mods=1` marker from `linkSlot version`, cached like
    /// `link_version` so the script page never re-spawns the CLI.
    pub(crate) mods_supported: OnceLock<bool>,
    pub(crate) tianma_status: Arc<Mutex<crate::tianma::Status>>,
    pub(crate) tianma_cancel: Arc<AtomicBool>,
    pub(crate) gbastation_status: Arc<Mutex<crate::gbastation::Status>>,
    pub(crate) gbastation_cancel: Arc<AtomicBool>,
    pub(crate) collection_status: Arc<Mutex<crate::collection::Status>>,
    pub(crate) collection_cancel: Arc<AtomicBool>,
    pub(crate) collection_upload: Arc<Mutex<Option<crate::collection::Upload>>>,
    /// Largest request body accepted by the HTTP layer, in bytes.
    pub(crate) upload_limit: AtomicUsize,
    pub(crate) wallpaper_parallax: AtomicBool,
    pub(crate) wallpaper_vignette: AtomicBool,
    pub(crate) led_generation: AtomicU64,
    pub(crate) sfx_generation: AtomicU64,
    pub(crate) led_preview: Mutex<Option<crate::led::PreviewRequest>>,
    pub(crate) led_runtime: Mutex<crate::led::LedRuntimeSnapshot>,
    /// Bumped whenever the Web page changes the library, so the browser's
    /// game list can be reused instead of rescanning the card per request.
    pub(crate) library_generation: Arc<AtomicU64>,
    /// Last `/api/roms` answer, keyed by library generation and language.
    pub(crate) library_cache: Mutex<Option<LibraryCacheEntry>>,
    /// `(built_at, network json)`: the Wi-Fi probe forks a script, so page
    /// polls must not reach it every time.
    pub(crate) network_cache: Mutex<Option<(Instant, serde_json::Value)>>,
    /// `(built_at, storage json)`: the saves walk touches the whole card, so
    /// the status header reuses it for a few seconds.
    pub(crate) storage_cache: Mutex<Option<(Instant, serde_json::Value)>>,
    /// Clock request from `POST /api/clock`; the app applies it on its next
    /// frame so the live `Power`/`SlotState` stay authoritative instead of two
    /// writers racing over `slot.state`.
    pub(crate) clock_request: Mutex<Option<(i64, i16)>>,
    /// Live background-music switches from `POST /api/bgm/settings`; the app
    /// applies them to its authoritative `SlotState` on the next frame.
    pub(crate) bgm_request: Mutex<Option<bgm::BgmRequest>>,
    /// The canvas the frontend draws on (720×480 / 640×480 / 720×720).  A mask
    /// is authored at exactly this size, so the editor and the upload check
    /// both need it.
    pub(crate) canvas: (u32, u32),
    /// Some when this process is the on-demand `linkslot-web` daemon talking
    /// to the main process; None for the in-process desktop/test backend.
    pub(crate) remote: Option<Arc<crate::ipc::Remote>>,
    pub(crate) next_job: AtomicU64,
    pub(crate) policy_seq: AtomicU64,
    /// Serializes short mutating requests inside the daemon; long jobs are
    /// excluded so their cancel endpoints stay reachable.
    pub(crate) write_serial: Mutex<()>,
}

impl Shared {
    fn new(root: PathBuf, ip: &str, port: u16, canvas: (u32, u32)) -> Arc<Shared> {
        Self::build(root, ip, port, canvas, None, true, None)
    }

    pub fn new_remote(
        root: PathBuf,
        ip: &str,
        port: u16,
        canvas: (u32, u32),
        remote: Arc<crate::ipc::Remote>,
        writable: bool,
        developer_mode: Option<bool>,
    ) -> Arc<Shared> {
        let shared = Self::build(root, ip, port, canvas, Some(remote), writable, developer_mode);
        if let Some(remote) = &shared.remote {
            remote.attach(&shared);
        }
        shared
    }

    fn build(
        root: PathBuf,
        ip: &str,
        port: u16,
        canvas: (u32, u32),
        remote: Option<Arc<crate::ipc::Remote>>,
        writable: bool,
        developer_mode: Option<bool>,
    ) -> Arc<Shared> {
        let upload_limit = settings::upload_bytes(&root);
        let wp_effects = settings::wallpaper_effects(&root);
        let developer_mode =
            developer_mode.unwrap_or_else(|| crate::linkcfg::read_developer_mode(&root));
        Arc::new(Shared {
            root,
            writable: AtomicBool::new(writable),
            developer_mode: AtomicBool::new(developer_mode),
            busy: Arc::new(AtomicBool::new(false)),
            library_changed: Arc::new(AtomicBool::new(false)),
            stop: AtomicBool::new(false),
            active: AtomicUsize::new(0),
            last_request_secs: AtomicU64::new(u64::MAX),
            started: Instant::now(),
            port,
            url: format!("http://{ip}:{port}"),
            link_version: OnceLock::new(),
            slot_dev: OnceLock::new(),
            mods_supported: OnceLock::new(),
            tianma_status: Arc::new(Mutex::new(crate::tianma::Status::default())),
            tianma_cancel: Arc::new(AtomicBool::new(false)),
            gbastation_status: Arc::new(Mutex::new(crate::gbastation::Status::default())),
            gbastation_cancel: Arc::new(AtomicBool::new(false)),
            collection_status: Arc::new(Mutex::new(crate::collection::Status::default())),
            collection_cancel: Arc::new(AtomicBool::new(false)),
            collection_upload: Arc::new(Mutex::new(None)),
            upload_limit: AtomicUsize::new(upload_limit),
            wallpaper_parallax: AtomicBool::new(wp_effects.parallax),
            wallpaper_vignette: AtomicBool::new(wp_effects.vignette),
            led_generation: AtomicU64::new(0),
            sfx_generation: AtomicU64::new(0),
            led_preview: Mutex::new(None),
            led_runtime: Mutex::new(crate::led::LedRuntimeSnapshot::default()),
            library_generation: Arc::new(AtomicU64::new(1)),
            library_cache: Mutex::new(None),
            network_cache: Mutex::new(None),
            storage_cache: Mutex::new(None),
            clock_request: Mutex::new(None),
            bgm_request: Mutex::new(None),
            canvas,
            remote,
            next_job: AtomicU64::new(1),
            policy_seq: AtomicU64::new(0),
            write_serial: Mutex::new(()),
        })
    }

    pub(crate) fn writable(&self) -> bool {
        self.writable.load(Ordering::Relaxed)
    }

    pub(crate) fn developer_mode(&self) -> bool {
        self.developer_mode.load(Ordering::Relaxed)
    }

    pub(crate) fn set_developer_mode(&self, enabled: bool) {
        self.developer_mode.store(enabled, Ordering::Relaxed);
    }

    pub(crate) fn apply_policy(&self, policy: slot_web_proto::Policy) -> Result<(), String> {
        let previous = self.policy_seq.load(Ordering::Acquire);
        if policy.seq <= previous {
            return Ok(());
        }
        self.policy_seq.store(policy.seq, Ordering::Release);
        self.writable.store(policy.writable, Ordering::Release);
        self.set_developer_mode(policy.developer_mode);
        self.wallpaper_parallax
            .store(policy.wallpaper.parallax, Ordering::Release);
        self.wallpaper_vignette
            .store(policy.wallpaper.vignette, Ordering::Release);
        self.led_generation
            .store(policy.led_generation, Ordering::Release);
        self.sfx_generation
            .store(policy.sfx_generation, Ordering::Release);
        if !policy.led_runtime.is_null() {
            if let Ok(snapshot) = serde_json::from_value(policy.led_runtime) {
                let mut slot = self
                    .led_runtime
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                *slot = snapshot;
            }
        }
        Ok(())
    }

    /// Stop accepting requests, cancel long jobs and wake blocked `accept()`.
    pub fn request_shutdown_for_daemon(&self) {
        self.request_shutdown();
    }

    pub fn request_shutdown(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.tianma_cancel.store(true, Ordering::Release);
        self.gbastation_cancel.store(true, Ordering::Release);
        self.collection_cancel.store(true, Ordering::Release);
        // No loopback self-connect: PaperPlaneOS keeps `lo` down.  `serve()`
        // always switches its listener to non-blocking and polls the stop flag.
    }

    pub(crate) fn library_notifier(&self) -> LibraryNotifier {
        LibraryNotifier {
            changed: self.library_changed.clone(),
            generation: self.library_generation.clone(),
            remote: self.remote.clone(),
        }
    }

    pub(crate) fn touch_library_changed(&self) {
        self.library_notifier().mark();
    }

    #[cfg(test)]
    pub(crate) fn is_busy(&self) -> bool {
        self.busy.load(Ordering::Acquire)
    }

    /// Claim the shared long-task slot.  Only one sync/import/export may run
    /// at a time; with a daemon the main process grants a global lease.
    pub(crate) fn try_begin_busy(&self) -> Option<BusyLease> {
        if let Some(remote) = self.remote.as_ref() {
            if self.busy.load(Ordering::Acquire) {
                return None;
            }
            let job_id = self.next_job.fetch_add(1, Ordering::AcqRel);
            let request = Message::JobAcquire(slot_web_proto::JobAcquire {
                job_id,
                kind: "web".into(),
            });
            match remote.request(&request, crate::web::supervisor_reply_timeout()) {
                Ok(Message::JobGrant(grant)) if grant.granted => {
                    self.busy.store(true, Ordering::Release);
                    Some(BusyLease {
                        busy: self.busy.clone(),
                        remote: Some(remote.clone()),
                        job_id,
                        kind: "web".into(),
                        released: AtomicBool::new(false),
                    })
                }
                Ok(Message::JobGrant(grant)) => {
                    if let Some(error) = grant.error {
                        eprintln!("slot: web: job lease denied: {error}");
                    }
                    None
                }
                Ok(_) => None,
                Err(error) => {
                    eprintln!("slot: web: job lease failed: {error}");
                    None
                }
            }
        } else if self
            .busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            Some(BusyLease {
                busy: self.busy.clone(),
                remote: None,
                job_id: 0,
                kind: "web".into(),
                released: AtomicBool::new(false),
            })
        } else {
            None
        }
    }

    fn request_reply(&self, request: StateRequest) -> Result<Reply, String> {
        let Some(remote) = self.remote.as_ref() else {
            return Err("当前后端不支持 IPC 状态请求".to_string());
        };
        let message = Message::StateRequest(request);
        match remote.request(&message, crate::web::supervisor_reply_timeout())? {
            Message::Reply(reply) if reply.ok => Ok(reply),
            Message::Reply(reply) => Err(reply
                .error
                .unwrap_or_else(|| "主程序拒绝了该请求".to_string())),
            _ => Err("主程序返回了非 reply 响应".to_string()),
        }
    }

    pub(crate) fn submit_clock(&self, utc: i64, offset: i16) -> Result<(), String> {
        if self.remote.is_some() {
            self.request_reply(StateRequest::ClockSet {
                utc,
                offset_min: offset,
            })
            .map(|_| ())
        } else {
            *self
                .clock_request
                .lock()
                .unwrap_or_else(|error| error.into_inner()) = Some((utc, offset));
            Ok(())
        }
    }

    pub(crate) fn submit_bgm_settings(&self, request: &BgmRequest) -> Result<(), String> {
        if self.remote.is_some() {
            self.request_reply(StateRequest::BgmSettings {
                request: request.clone(),
            })
            .map(|_| ())
        } else {
            let mut pending = self
                .bgm_request
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            match pending.as_mut() {
                Some(current) => current.merge(request.clone()),
                None => *pending = Some(request.clone()),
            }
            Ok(())
        }
    }

    pub(crate) fn upload_limit(&self) -> usize {
        self.upload_limit.load(Ordering::Relaxed)
    }

    pub(crate) fn set_upload_limit(&self, bytes: usize) {
        self.upload_limit.store(bytes, Ordering::Relaxed);
    }

    pub fn take_bgm_request(&self) -> Option<BgmRequest> {
        self.bgm_request
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take()
    }

    pub(crate) fn wallpaper_effects(&self) -> settings::WallpaperEffects {
        settings::WallpaperEffects {
            parallax: self.wallpaper_parallax.load(Ordering::Relaxed),
            vignette: self.wallpaper_vignette.load(Ordering::Relaxed),
        }
    }

    pub(crate) fn set_wallpaper_effects(
        &self,
        effects: settings::WallpaperEffects,
    ) -> Result<(), String> {
        if self.remote.is_some() {
            self.request_reply(StateRequest::WallpaperEffects {
                parallax: effects.parallax,
                vignette: effects.vignette,
            })?;
        }
        self.wallpaper_parallax
            .store(effects.parallax, Ordering::Relaxed);
        self.wallpaper_vignette
            .store(effects.vignette, Ordering::Relaxed);
        Ok(())
    }

    pub(crate) fn bump_led_generation(&self) -> Result<(), String> {
        if self.remote.is_some() {
            self.request_reply(StateRequest::LedChanged).map(|_| ())
        } else {
            self.led_generation.fetch_add(1, Ordering::Release);
            Ok(())
        }
    }

    pub(crate) fn submit_led_preview(
        &self,
        request: crate::led::PreviewRequest,
    ) -> Result<(), String> {
        if self.remote.is_some() {
            let value =
                serde_json::to_value(&request).map_err(|error| error.to_string())?;
            self.request_reply(StateRequest::LedPreview { request: value })
                .map(|_| ())
        } else {
            let mut slot = self
                .led_preview
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            *slot = Some(request);
            Ok(())
        }
    }

    pub(crate) fn bump_sfx_generation(&self) -> Result<(), String> {
        let generation = self.sfx_generation.fetch_add(1, Ordering::AcqRel) + 1;
        if let Some(remote) = self.remote.as_ref() {
            remote
                .notify(&Message::SfxChanged(slot_web_proto::SfxChanged { generation }))
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    pub(crate) fn render_cart_png(
        &self,
        cart: &slot_store::Cart,
        template: bool,
    ) -> Result<Vec<u8>, String> {
        if self.remote.is_none() {
            return Err("当前后端未启用主机端前盖渲染".to_string());
        }
        let reply = self.request_reply(StateRequest::RenderCart {
            cart: cart.clone(),
            template,
        })?;
        let encoded = reply
            .data
            .as_ref()
            .and_then(|data| data.get("png_base64"))
            .and_then(|value| value.as_str())
            .ok_or_else(|| "主程序没有返回渲染图片".to_string())?;
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|error| format!("渲染图片解码失败：{error}"))
    }
}

pub(crate) fn supervisor_reply_timeout() -> std::time::Duration {
    slot_web_client::REPLY_TIMEOUT
}

/// Portable guard for the global long-task lease: dropping it releases the
/// local busy mirror and (in daemon mode) notifies the main process.
pub(crate) struct BusyLease {
    busy: Arc<AtomicBool>,
    remote: Option<Arc<crate::ipc::Remote>>,
    job_id: u64,
    kind: String,
    released: AtomicBool,
}

impl Drop for BusyLease {
    fn drop(&mut self) {
        if self.released.swap(true, Ordering::AcqRel) {
            return;
        }
        self.busy.store(false, Ordering::Release);
        if let Some(remote) = &self.remote {
            let _ = remote.notify(&Message::JobRelease(slot_web_proto::JobRelease {
                job_id: self.job_id,
                kind: self.kind.clone(),
            }));
        }
    }
}

/// Cloneable notifier used by background job threads so library-change events
/// reach both the local cache generation and the main process.
pub(crate) struct LibraryNotifier {
    changed: Arc<AtomicBool>,
    generation: Arc<AtomicU64>,
    remote: Option<Arc<crate::ipc::Remote>>,
}

impl LibraryNotifier {
    pub(crate) fn mark(&self) {
        self.changed.store(true, Ordering::Release);
        let generation = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        if let Some(remote) = &self.remote {
            let _ = remote.notify(&Message::LibraryChanged(
                slot_web_proto::LibraryChanged { generation },
            ));
        }
    }
}

pub fn host_ipv4() -> Option<String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    // A connected UDP socket asks the OS to pick the outbound interface; no
    // packet is sent.  This is the LAN address a phone on the same network can
    // reach, not the loopback address.
    socket.connect("8.8.8.8:80").ok()?;
    let ip = socket.local_addr().ok()?.ip();
    if ip.is_ipv4() && !ip.is_loopback() {
        Some(ip.to_string())
    } else {
        None
    }
}

/// Handle to the running management server.  Dropping it stops the service.
pub struct WebServer {
    shared: Arc<Shared>,
    accept: Option<JoinHandle<()>>,
}

impl WebServer {
    /// Start the server for `root` (the card root).  Fails with a Chinese
    /// message when Wi-Fi is not connected or no port could be bound.
    ///
    /// Ports 8080–8089 are tried in order; the URL uses the device's Wi-Fi
    /// IPv4 address so the UI can show/print a reachable link.
    pub fn start(root: PathBuf) -> Result<WebServer, String> {
        Self::start_with(root, DEFAULT_CANVAS)
    }

    /// Start the server for `root`, telling it which canvas the frontend draws
    /// on.  Only the mask editor uses it today: a mask is authored at exactly
    /// the canvas size, so the page has to know 640×480 from 720×720.
    pub fn start_with(root: PathBuf, canvas: (u32, u32)) -> Result<WebServer, String> {
        #[cfg(feature = "device")]
        let ip = match crate::wifi_job::status_sync(&root) {
            Ok(crate::wifi_job::WifiStatus::Connected { ip, .. }) if !ip.trim().is_empty() => {
                ip.trim().to_string()
            }
            _ => {
                return Err("请先在 网络 → WiFi 连接 中连接 WiFi".to_string());
            }
        };
        // The desktop host is already on the PC's network and has no
        // slot-wifi.sh.  Advertise the PC's LAN address, with loopback as the
        // offline fallback; the listener itself still binds 0.0.0.0.
        #[cfg(not(feature = "device"))]
        let ip = host_ipv4().unwrap_or_else(|| "127.0.0.1".to_string());
        Self::bind(root, ip, PORT_START..=PORT_END, canvas)
    }

    /// Start the server using an already-known LAN IPv4 address, avoiding an
    /// extra `slot-wifi.sh status` fork when the caller just learned the IP.
    pub fn start_with_ip(
        root: PathBuf,
        ip: String,
        canvas: (u32, u32),
    ) -> Result<WebServer, String> {
        let trimmed = ip.trim();
        if trimmed.is_empty() {
            return Self::start_with(root, canvas);
        }
        Self::bind(root, trimmed.to_string(), PORT_START..=PORT_END, canvas)
    }

    /// Bind the first free port in `ports` and start the accept thread.
    ///
    /// Kept separate from [`WebServer::start`] so unit tests can serve on
    /// loopback without depending on Wi-Fi.
    fn bind(
        root: PathBuf,
        ip: String,
        ports: std::ops::RangeInclusive<u16>,
        canvas: (u32, u32),
    ) -> Result<WebServer, String> {
        let first = *ports.start();
        let last = *ports.end();
        let mut listener = None;
        let mut last_error = String::new();
        for port in ports {
            match TcpListener::bind(("0.0.0.0", port)) {
                Ok(bound) => {
                    listener = Some(bound);
                    break;
                }
                Err(error) => last_error = error.to_string(),
            }
        }
        let listener =
            listener.ok_or_else(|| format!("Web 端口 {first}-{last} 均不可用：{last_error}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|error| format!("无法设置 Web 监听为非阻塞：{error}"))?;
        let port = listener
            .local_addr()
            .map_err(|error| format!("无法读取 Web 监听端口：{error}"))?
            .port();
        crate::upgrade::cleanup_stale_temps(&root);
        let shared = Shared::new(root, &ip, port, canvas);
        let accept_shared = shared.clone();
        let accept = std::thread::Builder::new()
            .name("slot-web".to_string())
            .spawn(move || accept_loop(listener, accept_shared))
            .map_err(|error| format!("无法启动 Web 服务线程：{error}"))?;
        Ok(WebServer {
            shared,
            accept: Some(accept),
        })
    }

    /// Base URL shown to the user, e.g. `http://192.168.1.42:8080`.
    pub fn url(&self) -> &str {
        &self.shared.url
    }

    /// Bound TCP port.
    pub fn port(&self) -> u16 {
        self.shared.port
    }
    /// Pause/resume all mutating endpoints (game or sync running).
    pub fn set_writable(&self, writable: bool) {
        self.shared.writable.store(writable, Ordering::Relaxed);
    }

    /// Apply a handheld developer-mode toggle to an already running server.
    pub fn set_developer_mode(&self, enabled: bool) {
        self.shared.set_developer_mode(enabled);
    }

    /// True while the accept thread is alive and [`WebServer::stop`] was not
    /// called.
    pub fn running(&self) -> bool {
        self.accept.is_some() && !self.shared.stop.load(Ordering::Acquire)
    }

    /// True while a web-triggered sync is writing saves.  The device UI uses
    /// this to refuse starting a game mid-sync.
    pub fn busy(&self) -> bool {
        self.shared.busy.load(Ordering::Acquire)
    }

    /// True if a request is currently in flight, a long-running Web task is
    /// busy, or any HTTP request was served within `within`.
    pub fn recently_active(&self, within: Duration) -> bool {
        if self.busy() || self.shared.active.load(Ordering::Relaxed) > 0 {
            return true;
        }
        let last = self.shared.last_request_secs.load(Ordering::Relaxed);
        if last == u64::MAX {
            return false;
        }
        self.shared
            .started
            .elapsed()
            .as_secs()
            .saturating_sub(last)
            <= within.as_secs()
    }

    /// True once since the last call if the Web page replaced a cover or ROM.
    /// The device shelf re-reads the library and rebuilds cart faces.
    pub fn take_library_changed(&self) -> bool {
        self.shared.library_changed.swap(false, Ordering::AcqRel)
    }

    /// Take a pending `POST /api/clock` request.  The app applies it with its
    /// live `Power` and `SlotState`, then persists the offset itself.
    pub fn wallpaper_effects(&self) -> settings::WallpaperEffects {
        self.shared.wallpaper_effects()
    }

    pub fn led_generation(&self) -> u64 {
        self.shared.led_generation.load(Ordering::Acquire)
    }

    pub fn sfx_generation(&self) -> u64 {
        self.shared.sfx_generation.load(Ordering::Acquire)
    }

    pub fn take_led_preview(&self) -> Option<crate::led::PreviewRequest> {
        self.shared
            .led_preview
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take()
    }

    pub fn set_led_runtime(&self, snapshot: crate::led::LedRuntimeSnapshot) {
        if let Ok(mut guard) = self.shared.led_runtime.lock() {
            *guard = snapshot;
        }
    }

    pub fn take_clock_request(&self) -> Option<(i64, i16)> {
        self.shared
            .clock_request
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take()
    }

    pub fn take_bgm_request(&self) -> Option<BgmRequest> {
        self.shared.take_bgm_request()
    }

    // ---- compatibility no-ops for the shared App poll path ----
    // The in-process backend has no IPC events; these keep `App::poll_web_ipc`
    // compiling and harmless for the desktop/test server.

    pub fn drain_host_events(&mut self) -> Vec<slot_web_client::HostEvent> {
        Vec::new()
    }

    pub fn respond_reply(&self, _id: u64, _reply: slot_web_proto::Reply) -> Result<(), String> {
        Ok(())
    }

    pub fn respond_job(
        &self,
        _id: u64,
        _granted: bool,
        _error: Option<String>,
    ) -> Result<(), String> {
        Ok(())
    }

    pub fn queue_led_preview(&self, request: crate::led::PreviewRequest) {
        if let Ok(mut slot) = self.shared.led_preview.lock() {
            *slot = Some(request);
        }
    }

    pub fn mark_busy(&self, _job_id: u64) {}

    pub fn bump_led_generation(&self) {
        self.shared.led_generation.fetch_add(1, Ordering::Release);
    }

    pub fn set_wallpaper_effects(&self, effects: settings::WallpaperEffects) {
        let _ = self.shared.set_wallpaper_effects(effects);
    }

    pub fn render_cart_png(
        &self,
        cart: &slot_store::Cart,
        template: bool,
    ) -> Result<Vec<u8>, String> {
        self.shared.render_cart_png(cart, template)
    }

    /// Stop accepting connections and join the accept thread.  Idempotent.
    pub fn stop(&mut self) {
        let Some(accept) = self.accept.take() else {
            return;
        };
        self.shared.stop.store(true, Ordering::SeqCst);
        // `accept_loop` polls a non-blocking listener every 25 ms, so it exits
        // promptly without a loopback self-connect (PaperPlaneOS keeps `lo` down).
        let _ = accept.join();
    }
}

impl Drop for WebServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn accept_loop(listener: TcpListener, shared: Arc<Shared>) {
    loop {
        if shared.stop.load(Ordering::Acquire) {
            break;
        }
        match listener.accept() {
            Ok((mut stream, _peer)) => {
                if shared.stop.load(Ordering::Acquire) {
                    break;
                }
                let _ = stream.set_nonblocking(false);
                if shared.active.load(Ordering::Relaxed) >= MAX_CONNECTIONS {
                    // Too many parallel transfers: answer immediately with 503
                    // instead of queueing (the page shows the Chinese message).
                    http::write_busy(&mut stream);
                    let _ = std::net::TcpStream::shutdown(&stream, std::net::Shutdown::Both);
                    continue;
                }
                shared.active.fetch_add(1, Ordering::Relaxed);
                let connection_shared = shared.clone();
                let spawned = std::thread::Builder::new()
                    .name("slot-web-conn".to_string())
                    .spawn(move || {
                        struct ActiveGuard(Arc<Shared>);
                        impl Drop for ActiveGuard {
                            fn drop(&mut self) {
                                self.0.active.fetch_sub(1, Ordering::Relaxed);
                            }
                        }
                        let _guard = ActiveGuard(connection_shared.clone());
                        serve_connection(stream, &connection_shared);
                    });
                if spawned.is_err() {
                    shared.active.fetch_sub(1, Ordering::Relaxed);
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                if shared.stop.load(Ordering::Acquire) {
                    break;
                }
                // Transient accept error (emfile, aborted handshake, ...).
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

/// Serve connections until `Shared::request_shutdown` stops the loop.
/// Used by the standalone `linkslot-web` daemon.
pub fn serve(listener: TcpListener, shared: Arc<Shared>) {
    // PaperPlaneOS keeps loopback down, so shutdown cannot rely on waking a
    // blocking accept() with a 127.0.0.1 connect.  Always poll non-blockingly.
    if let Err(error) = listener.set_nonblocking(true) {
        eprintln!("slot: web: failed to set listener non-blocking: {error}");
    }
    accept_loop(listener, shared);
}

fn serve_connection(mut stream: std::net::TcpStream, shared: &Arc<Shared>) {
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_nodelay(true);
    // Ordinary whole-body requests keep the in-memory ceiling. Only the
    // upgrade route streams to card storage, where its hard cap is 1024 MiB
    // (still bounded by the user's upload limit). Each handler continues to
    // enforce its own limit too.
    let body_limit = shared.upload_limit().max(http::PACK_BODY_BYTES);
    let upgrade_limit = shared.upload_limit().min(crate::upgrade::MAX_ZIP_BYTES);
    let upgrade_dir = crate::upgrade::upgrade_dir(&shared.root);
    // `.lsa` 应用包和升级包一样流式落盘：整包不进内存，单包硬上限 2 GiB。
    let app_limit = http::MAX_APP_SPOOL_BYTES;
    let app_dir = slot_apps::catalog::incoming_dir(&shared.root);
    let spool_routes = [
        http::SpoolRoute {
            route: "/api/upgrade",
            limit: upgrade_limit,
            dir: &upgrade_dir,
        },
        http::SpoolRoute {
            route: "/api/apps/install",
            limit: app_limit,
            dir: &app_dir,
        },
    ];
    match http::read_request_with_spools(&mut stream, body_limit, &spool_routes) {
        Ok(request) => {
            shared
                .last_request_secs
                .store(shared.started.elapsed().as_secs(), Ordering::Relaxed);
            if let Some(remote) = &shared.remote {
                remote.notify_activity();
            }
            let head_only = request.method == Method::Head;
            let response = route(shared, &request);
            let _ = http::write_response(&mut stream, &response, head_only);
        }
        Err(error) => {
            let response = Response::error(error.status, error.message);
            let _ = http::write_response(&mut stream, &response, false);
        }
    }
    let _ = stream.shutdown(std::net::Shutdown::Both);
}

fn route(shared: &Shared, request: &Request) -> Response {
    localize_error_body(shared, route_inner(shared, request))
}

/// Deep handlers (file browser, ROM editor, mod tooling) still carry a few
/// Chinese detail strings.  In English mode never leak them into the page: keep
/// the status code and replace a CJK `error` with the generic translated one.
fn localize_error_body(shared: &Shared, mut response: Response) -> Response {
    if response.status < 400
        || slot_store::read_language(&shared.root) != slot_i18n::Language::EnUs
    {
        return response;
    }
    let Ok(mut value) = serde_json::from_slice::<serde_json::Value>(&response.body) else {
        return response;
    };
    let Some(error) = value.get("error").and_then(|value| value.as_str()) else {
        return response;
    };
    let has_cjk = error
        .chars()
        .any(|c| ('\u{3000}'..='\u{303f}').contains(&c) || ('\u{4e00}'..='\u{9fff}').contains(&c));
    if !has_cjk {
        return response;
    }
    value["error"] = serde_json::Value::String(slot_i18n::t(
        slot_i18n::Language::EnUs,
        "web_api.error.generic",
    ).to_string());
    if let Ok(body) = serde_json::to_vec(&value) {
        response.body = body;
    }
    response
}

fn route_inner(shared: &Shared, request: &Request) -> Response {
    if request.path == "/api" || request.path.starts_with("/api/") {
        return api::route(shared, request);
    }
    if request.path == "/mod-ui" || request.path.starts_with("/mod-ui/") {
        return modui::route(shared, request);
    }
    if request.path == "/app-ui" || request.path.starts_with("/app-ui/") {
        return apps::ui_route(shared, request);
    }
    match request.method {
        Method::Get | Method::Head => {
            if let Some(response) = apps::static_asset(&request.path) {
                return response;
            }
            let theme = slot_store::Theme::read(&shared.root).preset.as_str();
            assets::route_from_root(&shared.root, &request.path, theme)
        }
        _ => Response::error(405, "不支持的请求方法"),
    }
}

#[cfg(test)]
mod test_support {
    //! Helpers shared by the inline tests in the sibling modules.
    use super::*;

    pub fn test_shared(root: PathBuf) -> Arc<Shared> {
        Shared::new(root, "127.0.0.1", 18080, DEFAULT_CANVAS)
    }

    pub fn request(method: Method, path: &str, query: &str) -> Request {
        Request {
            method,
            path: path.to_string(),
            query: query.to_string(),
            headers: Default::default(),
            body: Vec::new(),
            body_file: None,
        }
    }

    pub fn json_request(method: Method, path: &str, body: serde_json::Value) -> Request {
        let mut request = request(method, path, "");
        request.body = serde_json::to_vec(&body).unwrap();
        request
            .headers
            .insert("content-type".to_string(), "application/json".to_string());
        request
    }

    pub fn with_slot_header(mut request: Request) -> Request {
        request
            .headers
            .insert("x-slot-web".to_string(), "1".to_string());
        request
    }

    /// Parse a JSON response body.
    pub fn body_json(response: &Response) -> serde_json::Value {
        serde_json::from_slice(&response.body).unwrap()
    }
}
