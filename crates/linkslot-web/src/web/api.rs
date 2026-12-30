//! `/api/**` request handlers.
//!
//! All responses are same-origin JSON (or raw file bytes for `/api/file`).
//! Every mutating endpoint requires the `X-Slot-Web: 1` header (the page sets
//! it) and is refused with 409 while the Slot device is not writable (game or
//! sync in progress).  There is deliberately no authentication: the service is
//! only ever offered on the home LAN.

use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::web::http::{self, HttpError, Method, Request, Response};
use crate::web::paths::{self, PathReject};
use crate::web::saves;
use crate::web::util;
use crate::web::Shared;

/// The CLI sync may legitimately take a while on a slow WebDAV server.
const SYNC_RUN_TIMEOUT_SECS: u64 = 120;
/// A PROPFIND connection test is bounded much tighter than a full sync.
const SYNC_TEST_TIMEOUT_SECS: u64 = 20;
/// `migrate` renames files on the cloud; give it the same budget as a sync.
const SYNC_MAINT_TIMEOUT_SECS: u64 = 120;
/// Larger outputs are truncated in the JSON reply (the firmware log keeps all).
const SYNC_OUTPUT_CHARS: usize = 8000;
const LOG_TAIL_LINES: usize = 200;
const LOG_TAIL_BYTES: u64 = 256 * 1024;
/// The Wi-Fi probe runs a shell script; page polls reuse the answer this long
/// instead of forking one per request.
const NETWORK_CACHE_TTL: Duration = Duration::from_secs(10);
/// The status header's storage numbers walk `States/` and `Saves/`; reuse them
/// briefly so a visible management page does not rescan the card every poll.
const STORAGE_CACHE_TTL: Duration = Duration::from_secs(10);
/// `linksave cache query --json` is spawned at most this often.
const CACHE_QUERY_TTL: Duration = Duration::from_secs(10);
const CACHE_QUERY_TIMEOUT_SECS: u64 = 5;

/// One `/api/**` endpoint: method + exact path + handler.
pub struct Route {
    pub method: Method,
    pub path: &'static str,
    pub handler: fn(&Shared, &Request) -> Response,
}

macro_rules! route {
    ($method:ident, $path:literal, $handler:path) => {
        Route {
            method: Method::$method,
            path: $path,
            handler: $handler,
        }
    };
}

/// The single source of truth for `/api/**`.
///
/// 新增资源 = 加一行；`tests` 会检查没有重复的 (method, path)，并且
/// "路径存在但方法不对" 会得到 405 而不是 404。
pub const ROUTES: &[Route] = &[
    route!(Get, "/api/status", w_status),
    route!(Get, "/api/achievements", super::achievements::list),
    route!(Get, "/api/achievements/public", super::achievements::public),
    route!(Get, "/api/achievements/public/badge", super::achievements::public_badge),
    route!(Get, "/api/achievements/game", super::achievements::game),
    route!(Get, "/api/achievements/badge", super::achievements::badge),
    route!(Get, "/api/saves", w_list_saves),
    route!(Post, "/api/saves/delete", delete_save),
    route!(Post, "/api/saves/upload", super::save_upload::upload),
    route!(Get, "/api/shots", super::shots::list),
    route!(Get, "/api/shots/file", super::shots::file),
    route!(Get, "/api/shots/thumb", super::shots::thumb),
    route!(Post, "/api/shots/delete", super::shots::delete),
    route!(Get, "/api/file", file_get),
    route!(Put, "/api/file", file_put),
    route!(Get, "/api/files", super::files::list),
    route!(Get, "/api/files/download", super::files::download),
    route!(Get, "/api/logs/export", w_logs_export),
    route!(Post, "/api/logs/clear", w_logs_clear),
    route!(Get, "/api/files/view", super::files::view),
    route!(Get, "/api/files/text", super::files::text),
    route!(Post, "/api/files/upload", super::files::upload),
    route!(Post, "/api/files/mkdir", super::files::mkdir),
    route!(Post, "/api/files/rename", super::files::rename),
    route!(Post, "/api/files/move", super::files::move_entry),
    route!(Post, "/api/files/delete", super::files::delete),
    route!(Get, "/api/play/rom", super::play::rom),
    route!(Get, "/api/play/save", super::play::save),
    route!(Put, "/api/play/save", super::play::save_put),
    route!(Get, "/api/roms", w_roms_list),
    route!(Post, "/api/roms/delete", super::roms::delete_many),
    route!(Get, "/api/rom/cover", super::roms::cover),
    route!(Get, "/api/rom/sha256", super::roms::sha256_get),
    route!(Put, "/api/rom/cover", super::roms::cover_put),
    route!(Get, "/api/rom/box-front", super::roms::box_front_get),
    route!(Put, "/api/rom/box-front", super::roms::box_front_put),
    route!(Post, "/api/rom/box-front/delete", super::roms::box_front_delete),
    route!(Get, "/api/rom/intro", super::roms::intro_get),
    route!(Put, "/api/rom/intro", super::roms::intro_put),
    route!(Put, "/api/rom/video", super::roms::video_put),
    route!(Put, "/api/rom/color", super::roms::color_put),
    route!(Put, "/api/rom/model", super::roms::model_put),
    route!(Get, "/api/rom/fronts", super::roms::fronts_get),
    route!(Get, "/api/rom/fronts/index", super::roms::fronts_index),
    route!(Get, "/api/rom/front", super::roms::front_get),
    route!(Get, "/api/rom/front/template", super::roms::front_template),
    route!(Get, "/api/rom/front/default", super::roms::front_default),
    route!(Post, "/api/rom/fronts", super::roms::front_put),
    route!(Put, "/api/rom/fronts/select", super::roms::front_select),
    route!(Post, "/api/rom/fronts/delete", super::roms::front_delete),
    route!(Get, "/api/rom/fronts/project", super::roms::front_project_get),
    route!(Put, "/api/rom/fronts/project", super::roms::front_project_put),
    route!(Post, "/api/rom/fronts/copy", super::roms::front_copy),
    route!(Get, "/api/rom/fronts/export", super::roms::front_export),
    route!(Post, "/api/rom/fronts/import", super::roms::front_import),
    route!(Get, "/api/rom/zip/list", super::zip_import::list),
    route!(Post, "/api/rom/zip/extract", super::zip_import::extract),
    route!(Put, "/api/rom/cheat", super::roms::cheat_put),
    route!(Put, "/api/rom/cheat/upload", super::roms::cheat_upload),
    route!(Put, "/api/rom/guide", super::roms::guide_put),
    route!(Post, "/api/rom/guide", super::roms::guide_set),
    route!(Post, "/api/library/migrate", library_migrate),
    route!(Post, "/api/collection/export", super::collection::export),
    route!(Get, "/api/collection/status", w_collection_status),
    route!(Post, "/api/collection/cancel", w_collection_cancel),
    route!(Post, "/api/collection/upload/start", super::collection::upload_start),
    route!(Put, "/api/collection/upload", super::collection::upload_chunk),
    route!(Post, "/api/collection/upload/finish", super::collection::upload_finish),
    route!(Post, "/api/collection/upload/cancel", w_collection_upload_cancel),
    route!(Post, "/api/rom/add", super::roms::add),
    route!(Post, "/api/rom/delete", super::roms::delete),
    route!(Post, "/api/rom/rename", super::roms::rename),
    route!(Put, "/api/rom", super::roms::rom_put),
    route!(Get, "/api/sync", w_sync_info),
    route!(Post, "/api/sync/config", sync_config),
    route!(Post, "/api/sync/test", sync_test),
    route!(Post, "/api/sync/run", sync_run),
    // Maintenance card: cloud layout migration and a read-only profile dump.
    route!(Get, "/api/sync/profile", sync_profile),
    route!(Post, "/api/sync/migrate", sync_migrate),
    route!(Get, "/api/network", w_network_status),
    route!(Get, "/api/settings", w_settings_info),
    route!(Get, "/api/link/trust", super::link_trust::list),
    route!(Put, "/api/link/trust", super::link_trust::save_policy),
    route!(Post, "/api/link/trust/entry", super::link_trust::save_entry),
    route!(Get, "/api/clock", clock_info),
    route!(Post, "/api/clock", clock_set),
    route!(Get, "/api/backdrops", super::backdrops::list),
    route!(Put, "/api/backdrops", super::backdrops::save),
    route!(Post, "/api/backdrops/delete", super::backdrops::delete),
    route!(Post, "/api/backdrops/reset", super::backdrops::reset),
    route!(Get, "/api/bezel", super::bezels::info),
    route!(Put, "/api/bezel", super::bezels::save),
    route!(Post, "/api/bezel/delete", super::bezels::delete),
    route!(Get, "/api/masks", super::masks::list),
    route!(Put, "/api/masks", super::masks::save),
    route!(Post, "/api/masks/window", super::masks::set_window),
    route!(Post, "/api/masks/delete", super::masks::delete),
    route!(Post, "/api/settings", settings_save),
    route!(Get, "/api/led", super::led::info),
    route!(Post, "/api/led", super::led::save),
    route!(Post, "/api/led/mode", super::led::switch_mode),
    route!(Post, "/api/led/preview", super::led::preview),
    route!(Get, "/api/sfx", super::sfx::info),
    route!(Post, "/api/sfx", super::sfx::save),
    route!(Post, "/api/sfx/mode", super::sfx::switch_mode),
    route!(Put, "/api/sfx/upload", super::sfx::upload),
    route!(Get, "/api/sfx/preview", super::sfx::preview),
    route!(Get, "/api/bgm", super::bgm::info),
    route!(Post, "/api/bgm/settings", super::bgm::save_settings),
    route!(Put, "/api/bgm/upload", super::bgm::upload),
    route!(Get, "/api/bgm/file", super::bgm::file),
    route!(Post, "/api/bgm/delete", super::bgm::delete),
    route!(Get, "/api/boot-intro", super::boot_intro::info),
    route!(Post, "/api/boot-intro", super::boot_intro::save),
    route!(Put, "/api/boot-intro/bios", super::boot_intro::upload_bios),
    route!(Put, "/api/boot-intro/mask", super::boot_intro::upload_mask),
    route!(Get, "/api/i18n", super::i18n::info),
    route!(Get, "/api/network/scan", w_network_scan),
    route!(Post, "/api/crypto/encrypt", crypto_encrypt),
    route!(Get, "/api/crypto/user-key", crypto_user_key_info),
    route!(Post, "/api/crypto/user-key", crypto_user_key_save),
    route!(Post, "/api/crypto/decrypt", crypto_decrypt),
    route!(Post, "/api/network/connect", network_connect),
    route!(Post, "/api/network/save", network_save),
    route!(Post, "/api/network/forget", network_forget),
    route!(Post, "/api/log/level", log_level_set),
    route!(Get, "/api/mods", w_mods_list),
    route!(Get, "/api/mods/docs.zip", super::mod_docs::export),
    route!(Get, "/api/mods/item", super::mods::item),
    route!(Get, "/api/mods/permissions", super::mods::permissions),
    route!(Post, "/api/mods/permissions", super::mods::save_permissions),
    route!(Post, "/api/mods/item", super::mods::save_item),
    route!(Get, "/api/mods/files", super::mods::files),
    route!(Get, "/api/mods/file", super::mods::file_item),
    route!(Post, "/api/mods/file", super::mods::save_file),
    route!(Post, "/api/mods/toggle", super::mods::toggle),
    route!(Post, "/api/mods/delete", super::mods::delete),
    route!(Post, "/api/mods/uninstall", super::mods::uninstall),
    route!(Get, "/api/mods/action", super::mods::action_item),
    route!(Post, "/api/mods/action", super::mods::save_action),
    route!(Post, "/api/mods/action/toggle", super::mods::toggle_action),
    route!(Post, "/api/mods/action/delete", super::mods::delete_action),
    route!(Post, "/api/mods/test", super::mods::test),
    route!(Post, "/api/mods/check", super::mods::check),
    route!(Post, "/api/upgrade", super::upgrade::upload),
    route!(Get, "/api/packs", super::packs::list),
    route!(Post, "/api/packs/install", super::packs::install),
    route!(Post, "/api/packs/remove", super::packs::remove),
    // 应用卡带（`.lsa`）：列表 / 安装（流式 spool）/ 卸载 / 日志 / 封面。
    route!(Get, "/api/apps", super::apps::list),
    route!(Post, "/api/apps/install", super::apps::install),
    route!(Post, "/api/apps/uninstall", super::apps::uninstall),
    route!(Get, "/api/apps/log", super::apps::log),
    route!(Get, "/api/apps/cover", super::apps::cover),
    route!(Get, "/api/apps/files", super::apps::files_list),
    route!(Get, "/api/apps/file", super::apps::file_get),
    route!(Post, "/api/apps/file", super::apps::file_save),
    route!(Post, "/api/apps/file/delete", super::apps::file_delete),
    route!(Get, "/api/upgrade/status", w_upgrade_status),
    route!(Get, "/api/system-update", w_system_update_info),
    route!(Post, "/api/system-update/check", w_system_update_check),
    route!(Post, "/api/system-update/download", w_system_update_download),
    route!(Post, "/api/system-update/install", w_system_update_install),
    route!(Post, "/api/suspend", w_suspend),
    route!(Post, "/api/tianma/start", super::tianma::start),
    route!(Get, "/api/tianma/status", w_tianma_status),
    route!(Post, "/api/tianma/cancel", w_tianma_cancel),
    route!(Post, "/api/gbastation/games", super::gbastation::games),
    route!(Post, "/api/gbastation/start", super::gbastation::start),
    route!(Get, "/api/gbastation/status", w_gbastation_status),
    route!(Post, "/api/gbastation/cancel", w_gbastation_cancel),
];

/// Handlers that need only the shared state; adapted to the uniform signature.
fn w_status(shared: &Shared, _r: &Request) -> Response {
    status(shared)
}
fn w_list_saves(shared: &Shared, _r: &Request) -> Response {
    list_saves(shared)
}
fn w_roms_list(shared: &Shared, _r: &Request) -> Response {
    super::roms::list(shared)
}
fn w_tianma_cancel(shared: &Shared, _r: &Request) -> Response {
    super::tianma::cancel(shared)
}
fn w_gbastation_status(shared: &Shared, _r: &Request) -> Response {
    super::gbastation::status(shared)
}
fn w_gbastation_cancel(shared: &Shared, _r: &Request) -> Response {
    super::gbastation::cancel(shared)
}
fn w_logs_export(shared: &Shared, _r: &Request) -> Response {
    super::logs::export(shared)
}

fn w_logs_clear(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        guard_write(shared, request)?;
        Ok(super::logs::clear(shared))
    })();
    handled.unwrap_or_else(|response| response)
}

fn w_collection_status(shared: &Shared, _r: &Request) -> Response {
    super::collection::status(shared)
}
fn w_collection_cancel(shared: &Shared, _r: &Request) -> Response {
    super::collection::cancel(shared)
}
fn w_collection_upload_cancel(shared: &Shared, _r: &Request) -> Response {
    super::collection::upload_cancel(shared)
}
fn w_sync_info(shared: &Shared, _r: &Request) -> Response {
    sync_info(shared)
}
fn w_network_status(shared: &Shared, _r: &Request) -> Response {
    network_status(shared)
}
fn w_settings_info(shared: &Shared, _r: &Request) -> Response {
    settings_info(shared)
}
fn w_network_scan(shared: &Shared, _r: &Request) -> Response {
    network_scan(shared)
}
fn w_mods_list(shared: &Shared, _r: &Request) -> Response {
    super::mods::list(shared)
}
fn w_upgrade_status(shared: &Shared, _r: &Request) -> Response {
    super::upgrade::status(shared)
}
fn w_suspend(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        guard_write(shared, request)?;
        let env = crate::suspend::SuspendEnv::current();
        if !crate::suspend::supported(&env) {
            return Err(Response::error(409, "内核不支持 suspend-to-RAM（/sys/power/state 没有 mem）"));
        }
        match crate::suspend::request(&crate::suspend::run_dir()) {
            Ok(()) => Ok(Response::json(200, json!({ "ok": true, "queued": true }))),
            Err(e) => Err(Response::error(500, format!("无法写入休眠请求：{e}"))),
        }
    })();
    handled.unwrap_or_else(|response| response)
}
fn w_system_update_info(shared: &Shared, _r: &Request) -> Response {
    super::system_update::info(shared)
}
fn w_system_update_check(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        guard_write(shared, request)?;
        Ok(super::system_update::check(shared))
    })();
    handled.unwrap_or_else(|response| response)
}
fn w_system_update_download(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        guard_write(shared, request)?;
        Ok(super::system_update::download(shared, request))
    })();
    handled.unwrap_or_else(|response| response)
}
fn w_system_update_install(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        guard_write(shared, request)?;
        Ok(super::system_update::install(shared, request))
    })();
    handled.unwrap_or_else(|response| response)
}
fn w_tianma_status(shared: &Shared, _r: &Request) -> Response {
    super::tianma::status(shared)
}

fn lookup(method: Method, path: &str) -> Option<&'static Route> {
    ROUTES
        .iter()
        .find(|route| route.method == method && route.path == path)
}

fn known_path(path: &str) -> bool {
    ROUTES.iter().any(|route| route.path == path)
}

fn serialized_write_route(path: &str) -> bool {
    ![
            "/api/sync/",
            "/api/tianma/",
            "/api/gbastation/",
            "/api/collection/export",
            "/api/collection/cancel",
            "/api/collection/upload",
            "/api/upgrade",
            "/api/packs/install",
            "/api/packs/remove",
            "/api/mods/test",
            "/api/mods/check",
            "/api/library/migrate",
        ]
        .iter()
        .any(|prefix| path.starts_with(prefix))
}

/// Dispatch one `/api/**` request.  Static assets are handled by the caller.
pub fn route(shared: &Shared, request: &Request) -> Response {
    let _serial = if matches!(request.method, Method::Put | Method::Post)
        && serialized_write_route(request.path.as_str())
    {
        Some(
            shared
                .write_serial
                .lock()
                .unwrap_or_else(|error| error.into_inner()),
        )
    } else {
        None
    };
    if let Some(route) = lookup(request.method, request.path.as_str()) {
        return (route.handler)(shared, request);
    }
    if known_path(request.path.as_str()) {
        localized_error(shared, 405, "web_api.error.method_not_allowed")
    } else {
        localized_error(shared, 404, "web_api.error.route_not_found")
    }
}


fn http_error(error: HttpError) -> Response {
    Response::error(error.status, error.message)
}

/// User-facing API errors follow `linkSlot/Config/language.txt`, the same setting the
/// device and the management page use.
pub(super) fn localized_error(shared: &Shared, status: u16, key: &'static str) -> Response {
    Response::error(
        status,
        slot_i18n::t(slot_store::read_language(&shared.root), key),
    )
}

pub(super) fn localized_error_args(
    shared: &Shared,
    status: u16,
    key: &'static str,
    args: &[(&str, &str)],
) -> Response {
    Response::error(
        status,
        slot_i18n::t_args(slot_store::read_language(&shared.root), key, args),
    )
}

fn path_error(error: PathReject) -> Response {
    Response::error(error.status, error.message)
}

/// Writes require the page's custom header and a writable device.
pub(super) fn guard_write(shared: &Shared, request: &Request) -> Result<(), Response> {
    if request.header("x-slot-web") != Some("1") {
        return Err(localized_error(shared, 403, "web_api.error.write_header"));
    }
    if !shared.writable() {
        return Err(localized_error(shared, 409, "web_api.error.readonly"));
    }
    Ok(())
}

// ------------------------------------------------------------------ 概览

fn status(shared: &Shared) -> Response {
    let wifi = cached_network(shared);
    let storage = cached_storage(shared);
    let linkslot = shared
        .link_version
        .get_or_init(|| read_link_version(&shared.root))
        .clone();

    let slot_dev = shared
        .slot_dev
        .get_or_init(|| read_slot_dev(&shared.root))
        .clone();
    let engine = crate::sync_engine::caps(&shared.root).map(|caps| {
        json!({
            "version": caps.version,
            "protocol": caps.protocol,
            "modern": caps.modern(),
            // LinkSave ≥ 0.0.4 only: the self-hosted HTTP server backend.
            "http": caps.has("http-backend"),
        })
    });
    Response::json(
        200,
        json!({
            "slot": crate::PROJECT_VERSION,
            "slot_dev": slot_dev,
            "linkslot": linkslot,
            "platform": slot_device::paperplane::platform_name(),
            "paperplane_build": slot_device::paperplane::build_id(),
            "build": {
                "serial": env!("SLOT_GIT_HASH").to_uppercase(),
                "dirty": env!("SLOT_GIT_DIRTY") == "1",
                "date": env!("SLOT_BUILD_DATE"),
            },
            "engine": engine,
            "device": crate::linkcfg::read_device_name(&shared.root),
            "theme": slot_store::Theme::read(&shared.root).preset.as_str(),
            "uptime_secs": shared.started.elapsed().as_secs(),
            "web": {
                "port": shared.port,
                "url": &shared.url,
                "asset_version": super::assets::asset_version(),
            },
            "network": wifi,
            "storage": storage,
            "disk": disk_space(&shared.root),
            "writable": shared.writable(),
            "developer_mode": shared.developer_mode(),
            "collection_folders": true,
        }),
    )
}

/// DEV packages carry an extra `"dev": "dev-NNN"` beside the semantic version
/// in `linkSlot/version.json`.  Only surface it when both the version and the
/// commit identify this running binary; a release package has no `dev`, and a
/// stale manifest left by a binary-only update must not relabel a new build.
fn read_slot_dev(root: &Path) -> Option<String> {
    let raw = std::fs::read(root.join("linkSlot/version.json")).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&raw).ok()?;
    if value.get("version").and_then(|field| field.as_str()) != Some(crate::PROJECT_VERSION) {
        return None;
    }
    let build = crate::build_info::Build::current();
    if build.hash != "unknown" {
        let commit = value.get("commit").and_then(|field| field.as_str())?;
        // Native dev builds embed a 6-char hash; packages record 7 chars.
        if commit.len() < 6
            || (!commit.starts_with(build.hash) && !build.hash.starts_with(commit))
        {
            return None;
        }
    }
    let dev = value.get("dev").and_then(|field| field.as_str())?.trim();
    if dev.len() <= 4
        || dev.len() > 40
        || !dev.starts_with("dev-")
        || !dev
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return None;
    }
    Some(dev.to_string())
}

/// Free/total bytes for the card root; unavailable on non-Unix hosts.
fn disk_space(root: &Path) -> Option<serde_json::Value> {
    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let path = CString::new(root.as_os_str().as_bytes()).ok()?;
        let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(path.as_ptr(), &mut stats) } != 0 {
            return None;
        }
        let total = (stats.f_blocks as u64).saturating_mul(stats.f_frsize as u64);
        let free = (stats.f_bavail as u64).saturating_mul(stats.f_frsize as u64);
        Some(json!({ "free": free, "total": total }))
    }
    #[cfg(not(unix))]
    {
        let _ = root;
        None
    }
}

struct WifiSnapshot {
    connected: bool,
    ssid: Option<String>,
    ip: Option<String>,
}

fn wifi_snapshot(root: &Path) -> WifiSnapshot {
    match crate::wifi_job::status_sync(root) {
        Ok(crate::wifi_job::WifiStatus::Connected { ssid, ip }) => WifiSnapshot {
            connected: true,
            ssid: Some(ssid),
            ip: Some(ip),
        },
        Ok(_) => WifiSnapshot {
            connected: false,
            ssid: None,
            ip: None,
        },
        Err(_) => WifiSnapshot {
            connected: false,
            ssid: None,
            ip: None,
        },
    }
}

/// Lazy, cached sync-engine version. Tries the canonical `linksave` first,
/// then the transition alias `linkslot_sync`. Never blocks startup; a missing
/// or broken CLI yields `"unknown"` and is not retried.
fn read_link_version(root: &Path) -> String {
    for name in ["linksave", "linkslot_sync"] {
        let executable = root.join(crate::root::SYSTEM_BIN).join(name);
        if !executable.is_file() {
            continue;
        }
        let mut direct = std::process::Command::new(&executable);
        direct.arg("version");
        if let Ok(output) = util::run_with_timeout(direct, Duration::from_secs(2)) {
            let version = parse_version_output(&output.stdout);
            if version != "unknown" {
                return version;
            }
        }
        // FAT32 cards cannot mark files executable: retry through the loader.
        #[cfg(all(unix, target_arch = "aarch64"))]
        {
            let mut loader = std::process::Command::new("/lib/ld-linux-aarch64.so.1");
            loader.arg(&executable).arg("version");
            if let Ok(output) = util::run_with_timeout(loader, Duration::from_secs(2)) {
                let version = parse_version_output(&output.stdout);
                if version != "unknown" {
                    return version;
                }
            }
        }
        // Test fixtures are shell scripts; /bin/sh runs them.
        #[cfg(unix)]
        {
            let mut shell = std::process::Command::new("/bin/sh");
            shell.arg(&executable).arg("version");
            if let Ok(output) = util::run_with_timeout(shell, Duration::from_secs(2)) {
                let version = parse_version_output(&output.stdout);
                if version != "unknown" {
                    return version;
                }
            }
        }
    }
    "unknown".to_string()
}

fn parse_version_output(stdout: &str) -> String {
    for line in stdout.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        // `linkSlot 0.0.2` -> `0.0.2`; otherwise keep the first line.
        let token = line.split_whitespace().find(|token| {
            let token = token.trim_start_matches('v');
            token.contains('.')
                && token
                    .chars()
                    .next()
                    .map(|ch| ch.is_ascii_digit())
                    .unwrap_or(false)
        });
        return util::truncate_chars(token.unwrap_or(line).trim_start_matches('v'), 64);
    }
    "unknown".to_string()
}

// ------------------------------------------------------------------ 存档

fn list_saves(shared: &Shared) -> Response {
    let scan = saves::scan(&shared.root);
    Response::json(200, saves::units_value(&scan))
}

fn delete_save(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        guard_write(shared, request)?;
        let raw = http::query_param(request, "path").map_err(http_error)?;
        let raw = raw.ok_or_else(|| Response::error(400, "缺少 path 参数"))?;
        let safe = paths::validate(&raw).map_err(path_error)?;
        let extension = safe.extension();
        if !matches!(extension.as_str(), "state" | "sav" | "srm") {
            return Err(Response::error(400, "只允许删除 .state、.sav 或 .srm 存档"));
        }
        let target = paths::resolve_read(&shared.root, &safe).map_err(path_error)?;
        std::fs::remove_file(&target).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                Response::error(404, "存档不存在")
            } else {
                Response::error(500, "删除存档失败")
            }
        })?;

        // A state archive has a sibling thumbnail.  Delete it with the state;
        // a missing thumbnail is normal and is never an error.
        let mut thumbnail_removed = false;
        if extension == "state" {
            let thumbnail = target.with_extension("png");
            if let Ok(metadata) = std::fs::symlink_metadata(&thumbnail) {
                if metadata.is_file() || metadata.file_type().is_symlink() {
                    if std::fs::remove_file(&thumbnail).is_ok() {
                        thumbnail_removed = true;
                    }
                }
            }
        }

        Ok(Response::json(
            200,
            json!({
                "ok": true,
                "path": &safe.rel,
                "thumbnail_removed": thumbnail_removed,
            }),
        ))
    })();
    handled.unwrap_or_else(|response| response)
}

fn file_get(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        let raw = http::query_param(request, "path").map_err(http_error)?;
        let raw = raw.ok_or_else(|| Response::error(400, "缺少 path 参数"))?;
        let safe = paths::validate(&raw).map_err(path_error)?;
        let target = paths::resolve_read(&shared.root, &safe).map_err(path_error)?;
        let metadata =
            std::fs::metadata(&target).map_err(|_| Response::error(404, "文件不存在"))?;
        if metadata.len() > http::MAX_BODY_BYTES as u64 {
            return Err(Response::error(413, "文件过大，无法通过网页读取"));
        }
        let bytes = std::fs::read(&target).map_err(|_| Response::error(500, "读取文件失败"))?;
        let content_type = if safe.is_image() {
            "image/png"
        } else {
            "application/octet-stream"
        };
        // Thumbnails are shown inline; everything else downloads as an
        // attachment with a UTF-8 filename (Chinese save names work).
        let disposition = if safe.is_image() {
            "inline"
        } else {
            "attachment"
        };
        Ok(Response::new(200, content_type, bytes)
            .with_header(
                "Content-Disposition",
                http::content_disposition(disposition, safe.file_name()),
            )
            .with_header("Cache-Control", "no-store"))
    })();
    handled.unwrap_or_else(|response| response)
}

fn file_put(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        guard_write(shared, request)?;
        let raw = http::query_param(request, "path").map_err(http_error)?;
        let raw = raw.ok_or_else(|| Response::error(400, "缺少 path 参数"))?;
        let safe = paths::validate(&raw).map_err(path_error)?;
        if request.body.len() > shared.upload_limit() {
            let mb = (shared.upload_limit() / (1024 * 1024)).max(1);
            return Err(Response::error(413, format!("上传内容超过 {mb}MB 限制")));
        }
        let target = paths::resolve_write(&shared.root, &safe).map_err(path_error)?;
        paths::atomic_upload(&target, &request.body).map_err(|err| Response::error(500, err))?;
        Ok(Response::json(
            200,
            json!({
                "ok": true,
                "path": &safe.rel,
                "size": request.body.len(),
            }),
        ))
    })();
    handled.unwrap_or_else(|response| response)
}

// ------------------------------------------------------------------ 云同步

fn settings_info(shared: &Shared) -> Response {
    let clock = crate::linkcfg::read_clock_settings(&shared.root);
    Response::json(
        200,
        json!({
            "max_upload_mb": super::settings::upload_mb(&shared.root),
            "default_max_upload_mb": super::settings::DEFAULT_UPLOAD_MB,
            "min_upload_mb": super::settings::MIN_UPLOAD_MB,
            "max_limit_mb": super::settings::MAX_UPLOAD_MB,
            "app_file_max_mb": super::settings::app_file_mb(&shared.root),
            "default_app_file_max_mb": super::settings::DEFAULT_APP_FILE_MB,
            "min_app_file_max_mb": super::settings::MIN_APP_FILE_MB,
            "max_app_file_max_mb": super::settings::MAX_APP_FILE_MB,
            // 单次请求（整包一次 POST）还有一道内存硬顶：分块上传不受它限制。
            "max_body_mb": super::http::MAX_BODY_BYTES / (1024 * 1024),
            "upgrade_max_mb": crate::upgrade::MAX_ZIP_BYTES / (1024 * 1024),
            "upload_limit_bytes": shared.upload_limit(),
            "auto_sync_time": clock.auto_sync_time,
            "force_network_time": clock.force_network_time,
            "timezone_explicit": clock.timezone_explicit,
            "utc_offset_min": slot_store::read_slot_state(&shared.root).utc_offset_min,
            // FC 的 fceumm「无精灵限制」：Web 页写入卡上的 core-options.txt，
            // 掌机在进入游戏时读取（运行中的 FC 也会在约一秒内切换）。
            "fc_no_sprite_limit": slot_store::fc_no_sprite_limit(&shared.root),
            // 开机进书架时后台自动连 WiFi（Fast-Resume 直接进游戏不连）。
            "auto_connect_on_boot": crate::linkcfg::read(&shared.root).wifi.auto_connect_on_boot,
            "wallpaper_parallax": super::settings::wallpaper_effects(&shared.root).parallax,
            "wallpaper_vignette": super::settings::wallpaper_effects(&shared.root).vignette,
            // 主机模式（电视模式）游戏画面右上角的 FPS 叠加；默认关闭。
            "host_show_fps": crate::host_settings::show_fps(&shared.root),
            "fastrom_cache": super::settings::fastrom_cache(&shared.root),
            // 主机画面（FC/SFC/MD）铺屏用 4:3 还是按源像素。只有 4:3 的屏才有
            // 这个选择，页面靠 `canvas` 判断要不要显示它。
            "picture_aspect": crate::picture_aspect::read(&shared.root).as_str(),
            "canvas": { "width": shared.canvas.0, "height": shared.canvas.1 },
            // 只有装了街机平台包的卡，才该在「添加游戏」里看到 Arcade / NeoGeo；
            // 没装时这两个目录根本不会被扫描，传进去也上不了书架。
            "hosted_platforms": slot_store::platform_packs::active_platforms(&shared.root)
                .iter()
                .map(|platform| platform.dir_name())
                .collect::<Vec<_>>(),
            // The device and this page share `linkSlot/Config/language.txt`; the page
            // reads it here so it can show which language is in force.
            "language": slot_store::read_language(&shared.root).code(),
            "languages": slot_i18n::Language::ALL
                .iter()
                .map(|language| json!({
                    "code": language.code(),
                    "label": language.menu_label(),
                }))
                .collect::<Vec<_>>(),
        }),
    )
}

fn settings_save(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        guard_write(shared, request)?;
        let value = http::json_body(request)
            .map_err(|error| Response::error(error.status, error.message))?;
        // The page posts only what it changed, so both fields are optional —
        // but an empty body is still a client error.
        let language = match value.get("language") {
            None => None,
            Some(field) => {
                let saved = slot_store::read_language(&shared.root);
                let Some(raw) = field.as_str() else {
                    let message = slot_i18n::t(saved, "web_api.error.language_missing");
                    return Err(Response::error(400, message));
                };
                let Some(parsed) = slot_i18n::Language::parse(raw) else {
                    let message = slot_i18n::t_args(
                        saved,
                        "web_api.error.language_unknown",
                        &[("code", raw)],
                    );
                    return Err(Response::error(400, message));
                };
                Some(parsed)
            }
        };
        let upload = match value.get("max_upload_mb") {
            None => None,
            Some(field) => {
                let Some(raw) = field.as_u64() else {
                    return Err(localized_error(shared, 400, "web_api.error.missing_max_upload"));
                };
                let Ok(mb) = u16::try_from(raw) else {
                    return Err(localized_error(shared, 400, "web_api.error.max_upload_range"));
                };
                Some(mb)
            }
        };
        let force_time = match value.get("force_network_time") {
            None => None,
            Some(field) => Some(field.as_bool().ok_or_else(|| {
                localized_error(shared, 400, "web_api.error.invalid_force_time")
            })?),
        };
        let auto_time = match value.get("auto_sync_time") {
            None => None,
            Some(field) => Some(field.as_bool().ok_or_else(|| {
                localized_error(shared, 400, "web_api.error.invalid_auto_time")
            })?),
        };
        let fc_no_sprite_limit = match value.get("fc_no_sprite_limit") {
            None => None,
            Some(field) => Some(
                field
                    .as_bool()
                    .ok_or_else(|| localized_error(shared, 400, "web_api.error.invalid_fc_sprite"))?,
            ),
        };
        let picture_aspect = match value.get("picture_aspect") {
            None => None,
            Some(field) => {
                let Some(raw) = field.as_str() else {
                    return Err(localized_error(
                        shared,
                        400,
                        "web_api.error.invalid_picture_aspect",
                    ));
                };
                Some(crate::picture_aspect::ConsoleAspect::parse(raw).ok_or_else(|| {
                    localized_error(shared, 400, "web_api.error.invalid_picture_aspect")
                })?)
            }
        };
        let auto_connect_on_boot = match value.get("auto_connect_on_boot") {
            None => None,
            Some(field) => Some(field.as_bool().ok_or_else(|| {
                localized_error(shared, 400, "web_api.error.invalid_auto_connect")
            })?),
        };
        let wallpaper_parallax = match value.get("wallpaper_parallax") {
            None => None,
            Some(field) => Some(
                field
                    .as_bool()
                    .ok_or_else(|| Response::error(400, "wallpaper_parallax 必须是布尔值"))?,
            ),
        };
        let wallpaper_vignette = match value.get("wallpaper_vignette") {
            None => None,
            Some(field) => Some(
                field
                    .as_bool()
                    .ok_or_else(|| Response::error(400, "wallpaper_vignette 必须是布尔值"))?,
            ),
        };
        let host_show_fps = match value.get("host_show_fps") {
            None => None,
            Some(field) => Some(field.as_bool().ok_or_else(|| {
                localized_error(shared, 400, "web_api.error.invalid_host_show_fps")
            })?),
        };
        let fastrom_cache = match value.get("fastrom_cache") {
            None => None,
            Some(field) => Some(field.as_bool().ok_or_else(|| {
                localized_error(shared, 400, "web_api.error.invalid_fastrom_cache")
            })?),
        };
        let app_file_max_mb = match value.get("app_file_max_mb") {
            None => None,
            Some(field) => {
                let Some(raw) = field.as_u64() else {
                    return Err(Response::error(400, "app_file_max_mb 必须是整数"));
                };
                let Ok(mb) = u16::try_from(raw) else {
                    return Err(Response::error(400, format!(
                        "应用文件上限必须在 {}–{} MB 之间",
                        super::settings::MIN_APP_FILE_MB,
                        super::settings::MAX_APP_FILE_MB
                    )));
                };
                if !(super::settings::MIN_APP_FILE_MB..=super::settings::MAX_APP_FILE_MB).contains(&mb) {
                    return Err(Response::error(400, format!(
                        "应用文件上限必须在 {}–{} MB 之间",
                        super::settings::MIN_APP_FILE_MB,
                        super::settings::MAX_APP_FILE_MB
                    )));
                }
                Some(mb)
            }
        };
        if language.is_none()
            && upload.is_none()
            && auto_time.is_none()
            && force_time.is_none()
            && fc_no_sprite_limit.is_none()
            && picture_aspect.is_none()
            && auto_connect_on_boot.is_none()
            && wallpaper_parallax.is_none()
            && wallpaper_vignette.is_none()
            && host_show_fps.is_none()
            && fastrom_cache.is_none()
            && app_file_max_mb.is_none()
        {
            // `{}` or a body of unrelated keys: nothing was asked to be saved,
            // which is not "a missing language parameter".
            let message = slot_i18n::t(
                slot_store::read_language(&shared.root),
                "web_api.error.settings_empty",
            );
            return Err(Response::error(400, message));
        }
        if let Some(language) = language {
            slot_store::write_language(&shared.root, language)
                .map_err(|error| Response::error(400, error))?;
        }
        if let Some(mb) = upload {
            super::settings::write_upload_mb(&shared.root, mb)
                .map_err(|error| Response::error(400, error))?;
            shared.set_upload_limit(mb as usize * 1024 * 1024);
        }
        if auto_time.is_some() || force_time.is_some() {
            let mut settings = crate::linkcfg::read_clock_settings(&shared.root);
            if let Some(auto) = auto_time {
                settings.auto_sync_time = auto;
                if !auto {
                    settings.force_network_time = false;
                }
            }
            if let Some(force) = force_time {
                // An older client may send only force_network_time=true.
                // Forced sync is a mode of automatic sync, so asking for it
                // also turns the master switch on. An explicit auto=false in
                // the same request wins and ignores the contradictory force.
                if force && auto_time != Some(false) {
                    settings.auto_sync_time = true;
                }
                settings.force_network_time = force && settings.auto_sync_time;
            }
            crate::linkcfg::write_clock_settings(&shared.root, &settings)
                .map_err(|error| Response::error(400, error))?;
        }
        if let Some(on) = fc_no_sprite_limit {
            slot_store::set_fc_no_sprite_limit(&shared.root, on)
                .map_err(|error| Response::error(400, error))?;
        }
        if let Some(aspect) = picture_aspect {
            crate::picture_aspect::write(&shared.root, aspect)
                .map_err(|error| Response::error(400, error.to_string()))?;
        }
        if let Some(on) = auto_connect_on_boot {
            crate::linkcfg::write_wifi_auto_connect(&shared.root, on)
                .map_err(|error| Response::error(400, error))?;
        }
        if wallpaper_parallax.is_some() || wallpaper_vignette.is_some() {
            let mut effects = super::settings::wallpaper_effects(&shared.root);
            if let Some(on) = wallpaper_parallax {
                effects.parallax = on;
            }
            if let Some(on) = wallpaper_vignette {
                effects.vignette = on;
            }
            super::settings::write_wallpaper_effects(&shared.root, effects)
                .map_err(|error| Response::error(400, error))?;
            shared
                .set_wallpaper_effects(effects)
                .map_err(|error| Response::error(503, format!("同步壁纸效果失败：{error}")))?;
        }
        if let Some(on) = host_show_fps {
            crate::host_settings::write_show_fps(&shared.root, on)
                .map_err(|error| Response::error(400, error))?;
        }
        if let Some(mb) = app_file_max_mb {
            super::settings::write_app_file_mb(&shared.root, mb)
                .map_err(|error| Response::error(400, error))?;
        }
        if let Some(on) = fastrom_cache {
            super::settings::write_fastrom_cache(&shared.root, on)
                .map_err(|error| Response::error(400, error))?;
            if !on {
                super::settings::clear_fastrom_cache(&shared.root);
            }
        }
        let effects = super::settings::wallpaper_effects(&shared.root);
        let clock = crate::linkcfg::read_clock_settings(&shared.root);
        Ok(Response::json(
            200,
            json!({
                "ok": true,
                "max_upload_mb": super::settings::upload_mb(&shared.root),
                "app_file_max_mb": super::settings::app_file_mb(&shared.root),
                "wallpaper_parallax": effects.parallax,
                "wallpaper_vignette": effects.vignette,
                "host_show_fps": crate::host_settings::show_fps(&shared.root),
                "fastrom_cache": super::settings::fastrom_cache(&shared.root),
                "max_body_mb": super::http::MAX_BODY_BYTES / (1024 * 1024),
                "upgrade_max_mb": crate::upgrade::MAX_ZIP_BYTES / (1024 * 1024),
                "upload_limit_bytes": shared.upload_limit(),
                "language": slot_store::read_language(&shared.root).code(),
                "auto_sync_time": clock.auto_sync_time,
                "force_network_time": clock.force_network_time,
                "timezone_explicit": clock.timezone_explicit,
                "utc_offset_min": slot_store::read_slot_state(&shared.root).utc_offset_min,
                "fc_no_sprite_limit": slot_store::fc_no_sprite_limit(&shared.root),
                "auto_connect_on_boot": crate::linkcfg::read(&shared.root).wifi.auto_connect_on_boot,
                "picture_aspect": crate::picture_aspect::read(&shared.root).as_str(),
                "canvas": { "width": shared.canvas.0, "height": shared.canvas.1 },
            }),
        ))
    })();
    handled.unwrap_or_else(|response| response)
}

/// `GET /api/clock`: current system time and the offset the device uses.
fn clock_info(shared: &Shared, _request: &Request) -> Response {
    let settings = crate::linkcfg::read_clock_settings(&shared.root);
    let offset_min = slot_store::read_slot_state(&shared.root).utc_offset_min;
    let utc = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0);
    Response::json(
        200,
        json!({
            "utc": utc,
            "offset_min": offset_min,
            "auto_sync_time": settings.auto_sync_time,
            "timezone_explicit": settings.timezone_explicit,
            "force_network_time": settings.force_network_time,
        }),
    )
}

/// `POST /api/clock`: ask the app to set the clock and offset.  The app owns
/// the live `Power` and `SlotState`, so the request is queued and applied on
/// the next frame; writing `slot.state` here directly would be overwritten.
fn clock_set(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        guard_write(shared, request)?;
        let value = http::json_body(request)
            .map_err(|error| Response::error(error.status, error.message))?;
        let utc = value
            .get("utc")
            .and_then(Value::as_i64)
            .ok_or_else(|| Response::error(400, "缺少 utc"))?;
        let offset = value
            .get("offset_min")
            .and_then(Value::as_i64)
            .ok_or_else(|| Response::error(400, "缺少 offset_min"))?;
        // 2020-01-01 .. 2100-01-01, matching the device's own clock floor.
        if !(1_577_836_800..=4_102_444_800).contains(&utc) {
            return Err(Response::error(400, "设备时间超出允许范围"));
        }
        let min = i64::from(slot_store::UTC_OFFSET_MIN);
        let max = i64::from(slot_store::UTC_OFFSET_MAX);
        if !(min..=max).contains(&offset) {
            return Err(Response::error(400, "时区偏移超出范围"));
        }
        let offset = offset as i16;
        shared
            .submit_clock(utc, offset)
            .map_err(|error| Response::error(503, format!("设置时间失败：{error}")))?;
        Ok(Response::json(
            200,
            json!({
                "ok": true,
                "queued": true,
                "utc": utc,
                "offset_min": offset,
            }),
        ))
    })();
    handled.unwrap_or_else(|response| response)
}

fn sync_info(shared: &Shared) -> Response {
    let config = crate::linkcfg::read(&shared.root);
    let caches = read_caches(&shared.root, &config);
    // Two writers: the frontend's own diagnostics (`linkSlot.log`) and LinkSave
    // (0.0.3 moved its file from `linkSlot.log` to `linksave.log`).  Show both
    // so the page does not look empty just because the engine's name changed.
    let logs = shared.root.join("linkSlot/Logs");
    let mut log_tail = util::tail_lines(&logs.join("linkSlot.log"), LOG_TAIL_LINES, LOG_TAIL_BYTES);
    let engine_tail = util::tail_lines(&logs.join("linksave.log"), LOG_TAIL_LINES, LOG_TAIL_BYTES);
    if !engine_tail.is_empty() {
        if !log_tail.is_empty() {
            log_tail.push(String::new());
            log_tail.push("--- linksave ---".to_string());
        }
        log_tail.extend(engine_tail);
    }
    let storages: Vec<Value> = config
        .storages
        .iter()
        .map(|profile| {
            json!({
                "id": &profile.id,
                "name": &profile.name,
                "kind": &profile.kind,
                "url": &profile.url,
                "remote_root": &profile.remote_root,
                "username": &profile.username,
                "password_set": profile.password_set,
                "ca_cert": &profile.ca_cert,
                "insecure": profile.insecure,
            })
        })
        .collect();
    Response::json(
        200,
        json!({
            "webdav": {
                "kind": &config.webdav.kind,
                "url": &config.webdav.url,
                "remote_root": &config.webdav.remote_root,
                "username": &config.webdav.username,
                "password_set": config.webdav.password_set,
                "ca_cert": &config.webdav.ca_cert,
                "insecure": config.webdav.insecure,
            },
            "active_storage": &config.active_storage,
            "storages": storages,
            "storages_warning": &config.storages_warning,
            "keep_remote": config.webdav.keep_remote,
            "caches": caches,
            "log_tail": log_tail,
            "log_level": crate::linkcfg::read_log_level(&shared.root).as_str(),
        }),
    )
}

fn read_caches(root: &Path, config: &crate::linkcfg::LinkConfig) -> Vec<Value> {
    read_caches_with_engine(root, config, || engine_caches(root))
}

fn read_caches_with_engine(
    root: &Path,
    config: &crate::linkcfg::LinkConfig,
    query_engine: impl FnOnce() -> Option<Vec<Value>>,
) -> Vec<Value> {
    // The engine owns the cache format; asking it keeps this page working when
    // the on-disk shape changes.  A card without a loadable config (or with an
    // engine from before `cache query`) falls back to reading the files, so the
    // list never goes blank just because the probe failed.
    let files = cache_files(root, config);
    // When no storage URL is configured, LinkSave rejects `cache query` with
    // `webdav.url 不能为空` and appends an error to `linksave.log` on every page
    // poll.  The local file view already handles unconfigured/mismatched
    // remotes, so do not spawn the engine in that case.
    if config.webdav.url.trim().is_empty() {
        return files;
    }
    if let Some(mut units) = query_engine() {
        // LinkSave 0.0.4 added a `kind` field to the cache's remote reference
        // but `cache query` compares the raw struct, so every entry written by
        // 0.0.3 (no `kind`) reports `remote_match: false` even though the sync
        // engine itself treats a missing kind as `webdav` (cache.rs
        // `remote_matches`).  Recompute only those negatives from the files, so
        // an upgrade does not paint the whole list as "remote changed".
        for unit in &mut units {
            if unit["remote_match"] == true {
                continue;
            }
            let same_unit = files.iter().find(|file| {
                let kind_matches = match (unit["kind"].as_str(), file["kind"].as_str()) {
                    // Some engines omit `kind` from `cache query`; fall back to
                    // the unit identity then (a state has a core, a sav has not).
                    (None, _) | (_, None) => true,
                    (Some(left), Some(right)) => left == right,
                };
                kind_matches
                    && file["platform"] == unit["platform"]
                    && file["game"] == unit["game"]
                    && file["emulator"] == unit["emulator"]
            });
            if let Some(file) = same_unit {
                unit["remote_match"] = file["remote_match"].clone();
            }
        }
        return units;
    }
    files
}

/// Parse `linkSlot/Config/cache/*.json` without the engine (fallback + the
/// remote-match authority for caches written before the `kind` field existed).
fn cache_files(root: &Path, config: &crate::linkcfg::LinkConfig) -> Vec<Value> {
    let mut caches = Vec::new();
    let dir = root.join("linkSlot/Config/cache");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return caches;
    };
    let current_url = config.webdav.url.trim();
    let current_root = config.webdav.remote_root.trim();
    let current_kind = normalized_remote_kind(&config.webdav.kind);
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|extension| extension.to_str()) != Some("json") {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        // Corrupt or foreign cache files are skipped, never fatal.
        let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
            continue;
        };
        let unit = &value["unit"];
        let platform = unit["platform"].as_str().unwrap_or("");
        // Engine-written caches keep the core at the top level; only the old
        // frontend-side fixture kept it inside `unit`.
        let emulator = value["core"]
            .as_str()
            .or_else(|| unit["emulator"].as_str())
            .unwrap_or("");
        let game = unit["game"].as_str().unwrap_or("");
        if platform.is_empty() && emulator.is_empty() && game.is_empty() {
            continue;
        }
        let cache_kind = normalized_remote_kind(value["remote"]["kind"].as_str().unwrap_or(""));
        let remote_matches = value["remote"]["url"].as_str() == Some(current_url)
            && value["remote"]["remote_root"].as_str() == Some(current_root)
            && cache_kind == current_kind;
        caches.push(json!({
            "kind": value["kind"].as_str().unwrap_or(""),
            "platform": platform,
            "emulator": emulator,
            "game": game,
            "version": value["version"].as_u64().unwrap_or(0),
            "synced_at": value["synced_at"].as_str().unwrap_or(""),
            "remote_match": remote_matches,
        }));
    }
    caches.sort_by(|left, right| {
        right["synced_at"]
            .as_str()
            .unwrap_or("")
            .cmp(left["synced_at"].as_str().unwrap_or(""))
    });
    caches
}

/// Cache `remote.kind` semantics: empty means `webdav` (LinkSave 0.0.4).
fn normalized_remote_kind(kind: &str) -> &str {
    let kind = kind.trim();
    if kind.is_empty() {
        "webdav"
    } else {
        kind
    }
}

/// `linksave cache query --json`, cached for [`CACHE_QUERY_TTL`].
///
/// `None` means "use the files": the probe is an optimisation, never a
/// requirement (missing config, engine too old, timeout, bad JSON).
fn engine_caches(root: &Path) -> Option<Vec<Value>> {
    engine_caches_with(root, || {
        let args = vec![
            "cache".to_string(),
            "query".to_string(),
            "--json".to_string(),
        ];
        let output = util::run_with_timeout(
            crate::sync_job::engine_command(root, &args),
            Duration::from_secs(CACHE_QUERY_TIMEOUT_SECS),
        )
        .ok()?;
        if output.timed_out {
            return None;
        }
        let value = last_json_line(&output.combined())?;
        if value["ok"] != true {
            return None;
        }
        value["data"]["units"].as_array().map(|units| cache_view(units))
    })
}

/// Shared cache + single-flight runner for `engine_caches`.
///
/// Both `Some` (success) and `None` (failure) are cached for [`CACHE_QUERY_TTL`]
/// and the single-flight lock is held across cache check and query so
/// concurrent HTTP threads cannot spawn overlapping `linksave` processes that
/// interleave writes to `linksave.log`.
fn engine_caches_with(
    root: &Path,
    query: impl FnOnce() -> Option<Vec<Value>>,
) -> Option<Vec<Value>> {
    type Entry = (Instant, Option<Vec<Value>>);
    static CACHE: OnceLock<Mutex<std::collections::HashMap<std::path::PathBuf, Entry>>> =
        OnceLock::new();
    static QUERY_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(std::collections::HashMap::new()));
    let _flight = QUERY_LOCK.get_or_init(|| Mutex::new(())).lock().ok()?;
    if let Ok(guard) = cache.lock() {
        if let Some((at, units)) = guard.get(root) {
            if at.elapsed() < CACHE_QUERY_TTL {
                return units.clone();
            }
        }
    }
    let result = query();
    if let Ok(mut guard) = cache.lock() {
        guard.retain(|_, (at, _)| at.elapsed() < CACHE_QUERY_TTL);
        guard.insert(root.to_path_buf(), (Instant::now(), result.clone()));
    }
    result
}

/// Map the engine's unit list to the shape the page already renders.
fn cache_view(units: &[Value]) -> Vec<Value> {
    let mut out = Vec::with_capacity(units.len());
    for unit in units {
        let platform = unit["platform"].as_str().unwrap_or("");
        let game = unit["game"].as_str().unwrap_or("");
        if platform.is_empty() && game.is_empty() {
            continue;
        }
        // `state` is scoped by core; a battery save has no core (`core: null`).
        let emulator = if unit["kind"].as_str() == Some("state") {
            unit["core"].as_str().unwrap_or("")
        } else {
            ""
        };
        out.push(json!({
            "platform": platform,
            "emulator": emulator,
            "game": game,
            "version": unit["version"].as_u64().unwrap_or(0),
            "synced_at": unit["synced_at"].as_str().unwrap_or(""),
            "remote_match": unit["remote_match"].as_bool().unwrap_or(false),
        }));
    }
    out
}

/// The last NDJSON object in a command's output (`--json` replies), skipping
/// human-readable stderr lines.
fn last_json_line(text: &str) -> Option<Value> {
    text.lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Value>(line.trim()).ok())
        .next()
}

/// The active profile, read-only: the maintenance card's "profile" dump.
fn sync_profile(shared: &Shared, _request: &Request) -> Response {
    let args = vec![
        "profile".to_string(),
        "show".to_string(),
        "--json".to_string(),
    ];
    let output = match util::run_with_timeout(
        crate::sync_job::engine_command(&shared.root, &args),
        Duration::from_secs(CACHE_QUERY_TIMEOUT_SECS),
    ) {
        Ok(output) => output,
        Err(error) => {
            return Response::error(
                500,
                format!("无法启动同步引擎：{}", util::summarize(&error, 200)),
            );
        }
    };
    if output.timed_out {
        return Response::error(500, "读取 profile 超时，已终止".to_string());
    }
    let combined = output.combined();
    let value = last_json_line(&combined).unwrap_or_else(|| json!({}));
    Response::json(
        200,
        json!({
            "ok": value["ok"] == true,
            "code": output.code.unwrap_or(-1),
            "detail": value["detail"],
            "data": value["data"],
            "output": util::truncate_chars(&combined, SYNC_OUTPUT_CHARS),
        }),
    )
}

/// `linksave migrate`'s argv; the dry run is the safe default in the UI.
fn migrate_args(dry_run: bool) -> Vec<String> {
    let mut args = vec!["migrate".to_string()];
    if dry_run {
        args.push("--dry-run".to_string());
    }
    args.push("--json".to_string());
    args
}

/// `linksave migrate [--dry-run]`: rename the cloud's legacy `battery.sav`.
fn sync_migrate(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        guard_write(shared, request)?;
        let Some(_lease) = shared.try_begin_busy() else {
            return Err(localized_error(shared, 409, "web_api.error.sync_busy"));
        };
        let value = http::json_body(request).unwrap_or_else(|_| json!({}));
        let dry_run = value
            .get("dry_run")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        if let Some(problem) = crate::sync_engine::incompatible(&shared.root) {
            return Err(Response::error(400, problem));
        }
        let args = migrate_args(dry_run);
        let output = util::run_with_timeout(
            crate::sync_job::engine_command(&shared.root, &args),
            Duration::from_secs(SYNC_MAINT_TIMEOUT_SECS),
        )
        .map_err(|error| {
            Response::error(
                500,
                format!("无法启动云端迁移：{}", util::summarize(&error, 200)),
            )
        })?;
        if output.timed_out {
            return Err(Response::error(
                500,
                format!("云端迁移超时（{SYNC_MAINT_TIMEOUT_SECS} 秒），已终止"),
            ));
        }
        let combined = output.combined();
        let result = last_json_line(&combined).unwrap_or_else(|| json!({}));
        let detail = result["detail"]
            .as_str()
            .map(str::to_string)
            .or_else(|| cli_detail(&combined));
        Ok(Response::json(
            200,
            json!({
                "ok": result["ok"] == true,
                "code": output.code.unwrap_or(-1),
                "result": result["result"],
                "dry_run": dry_run,
                "detail": detail,
                "data": result["data"],
                "output": util::truncate_chars(&combined, SYNC_OUTPUT_CHARS),
            }),
        ))
    })();
    handled.unwrap_or_else(|response| response)
}

/// Explicit one-shot import of legacy `Metadata/*.json` sidecars.  The normal
/// boot path never looks at sidecars; this endpoint is called by the migration
/// mod's Web UI after the user clicks the button.
fn library_migrate(shared: &Shared, request: &Request) -> Response {
    if let Err(response) = guard_write(shared, request) {
        return response;
    }
    match slot_store::cart_meta::migrate_sidecars(&shared.root) {
        Ok(report) => {
            shared.touch_library_changed();
            Response::json(200, serde_json::to_value(report).unwrap_or_else(|_| serde_json::json!({})))
        }
        Err(error) => Response::error(500, format!("元数据迁移失败：{error}")),
    }
}

fn sync_config(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        guard_write(shared, request)?;
        let value = http::json_body(request).map_err(http_error)?;
        if let Some(profiles) = value.get("profiles").and_then(Value::as_array) {
            let active = http::json_string(&value, "active").unwrap_or_default();
            let mut edits = Vec::with_capacity(profiles.len());
            for profile in profiles {
                edits.push(storage_edit(profile)?);
            }
            if edits.is_empty() {
                return Err(Response::error(400, "至少保留一个同步方式"));
            }
            crate::linkcfg::save_storages(
                &shared.root,
                active.trim(),
                &edits,
                http::json_bool(&value, "keep_remote", false),
            )
            .map_err(|err| {
                Response::error(
                    400,
                    format!("保存同步方式失败：{}", util::summarize(&err, 300)),
                )
            })?;
            return Ok(Response::json(200, json!({ "ok": true })));
        }

        let url = http::json_string(&value, "url").unwrap_or_default();
        let url = url.trim().to_string();
        if !url.is_empty() && !(url.starts_with("http://") || url.starts_with("https://")) {
            return Err(Response::error(
                400,
                "同步地址需以 http:// 或 https:// 开头",
            ));
        }
        // Empty / missing password means "keep the stored one"; the separate
        // clear_password switch sends Some("") down to linkcfg to erase it.
        let typed_password = match http::json_string(&value, "password") {
            Some(password) if !password.is_empty() => Some(password),
            _ => None,
        };
        let password = if http::json_bool(&value, "clear_password", false) {
            Some(String::new())
        } else {
            typed_password
        };
        let edit = crate::linkcfg::WebdavEdit {
            kind: http::json_string(&value, "kind").unwrap_or_else(|| "webdav".to_string()),
            url,
            remote_root: http::json_string(&value, "remote_root").unwrap_or_default(),
            username: http::json_string(&value, "username").unwrap_or_default(),
            password,
            ca_cert: http::json_string(&value, "ca_cert").unwrap_or_default(),
            insecure: http::json_bool(&value, "insecure", false),
            keep_remote: http::json_bool(&value, "keep_remote", false),
        };
        crate::linkcfg::write_webdav(&shared.root, edit).map_err(|err| {
            Response::error(
                500,
                format!("保存同步设置失败：{}", util::summarize(&err, 300)),
            )
        })?;
        Ok(Response::json(200, json!({ "ok": true })))
    })();
    handled.unwrap_or_else(|response| response)
}

fn storage_edit(value: &Value) -> Result<crate::linkcfg::StorageEdit, Response> {
    // Empty password means keep the stored one; clear_password erases it.
    let typed_password = match value.get("password").and_then(Value::as_str) {
        Some(password) if !password.is_empty() => Some(password.to_string()),
        _ => None,
    };
    let password = if value
        .get("clear_password")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        Some(String::new())
    } else {
        typed_password
    };
    Ok(crate::linkcfg::StorageEdit {
        id: value
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string(),
        name: value
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string(),
        kind: value
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("webdav")
            .trim()
            .to_string(),
        url: value
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string(),
        remote_root: value
            .get("remote_root")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string(),
        username: value
            .get("username")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string(),
        password,
        ca_cert: value
            .get("ca_cert")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string(),
        insecure: value
            .get("insecure")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

struct TestConfig {
    dir: std::path::PathBuf,
    path: std::path::PathBuf,
}

impl Drop for TestConfig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Write a temporary config containing the form values, so "test connection"
/// tests what is on screen without persisting it.  The temp directory is
/// removed when the response leaves this handler.
fn write_test_config(root: &Path, value: &Value) -> Result<TestConfig, Response> {
    let url = value
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    let remote_root = value
        .get("remote_root")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    let remote_root = if remote_root.is_empty() {
        "/linkSlot".to_string()
    } else {
        remote_root
    };
    let username = value
        .get("username")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    let typed_password = value
        .get("password")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let clear = value
        .get("clear_password")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let id = value.get("id").and_then(Value::as_str).unwrap_or_default();
    let password = if clear {
        String::new()
    } else if !typed_password.is_empty() {
        typed_password.to_string()
    } else {
        crate::linkcfg::storage_password(root, id).unwrap_or_default()
    };

    let mut webdav = toml::Table::new();
    let kind = crate::linkcfg::normalize_kind(
        value
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    )
    .map_err(|err| Response::error(400, err))?;
    webdav.insert("kind".to_string(), toml::Value::String(kind));
    webdav.insert("url".to_string(), toml::Value::String(url));
    webdav.insert("remote_root".to_string(), toml::Value::String(remote_root));
    webdav.insert("username".to_string(), toml::Value::String(username));
    webdav.insert("password".to_string(), toml::Value::String(password));
    webdav.insert(
        "ca_cert".to_string(),
        toml::Value::String(
            value
                .get("ca_cert")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string(),
        ),
    );
    webdav.insert(
        "insecure".to_string(),
        toml::Value::Boolean(
            value
                .get("insecure")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        ),
    );
    let mut sync = toml::Table::new();
    sync.insert("timeout_secs".to_string(), toml::Value::Integer(20));
    let mut doc = toml::Table::new();
    doc.insert("webdav".to_string(), toml::Value::Table(webdav));
    doc.insert("sync".to_string(), toml::Value::Table(sync));
    let text = toml::to_string(&doc)
        .map_err(|error| Response::error(500, format!("生成测试配置失败：{error}")))?;

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("slot-web-test-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir)
        .map_err(|error| Response::error(500, format!("创建测试配置目录失败：{error}")))?;
    let path = dir.join("config.toml");
    std::fs::write(&path, text)
        .map_err(|error| Response::error(500, format!("写入测试配置失败：{error}")))?;
    Ok(TestConfig { dir, path })
}

fn sync_test(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        guard_write(shared, request)?;
        let Some(_lease) = shared.try_begin_busy() else {
            return Err(localized_error(shared, 409, "web_api.error.sync_busy"));
        };

        let value = http::json_body(request).unwrap_or_else(|_| json!({}));
        let kind = crate::linkcfg::normalize_kind(
            value
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        )
        .map_err(|err| Response::error(400, err))?;
        if kind == "http" {
            // The linksave-server backend only exists in LinkSave ≥ 0.0.4.  An
            // older engine would ignore `[webdav].kind` and talk WebDAV to the
            // server URL, so fail with the real reason instead of a WebDAV error.
            if let Some(caps) = crate::sync_engine::caps(&shared.root) {
                if !caps.has("http-backend") {
                    return Err(Response::error(
                        400,
                        "卡内 LinkSave 引擎不支持「LinkSave 服务器」同步（需要 0.0.4+，请升级卡包）",
                    ));
                }
            }
        }
        let mut test_config = None;
        let url = http::json_string(&value, "url").unwrap_or_default();
        if !url.trim().is_empty() {
            test_config = Some(write_test_config(&shared.root, &value)?);
        }

        // The engine owns WebDAV/TLS; the connection test is its probe (with a
        // `remote batch` fallback on engines from before `probe` existed).
        let config = test_config.as_ref().map(|config| config.path.clone());
        let outcome = crate::storage_test::probe_engine(
            &shared.root,
            config.as_deref(),
            &kind,
            Duration::from_secs(SYNC_TEST_TIMEOUT_SECS),
        )
        .map_err(|err| {
            Response::error(
                500,
                format!("无法启动同步连接测试：{}", util::summarize(&err, 200)),
            )
        })?;
        if outcome.timed_out {
            return Err(Response::error(
                500,
                format!("同步连接测试超时（{SYNC_TEST_TIMEOUT_SECS} 秒），已终止"),
            ));
        }
        let code = outcome.code;
        let combined = &outcome.output;
        let detail = outcome.detail.clone().or_else(|| cli_detail(combined));
        let hint = test_hint(code, detail.as_deref(), &value, &shared.root);
        Ok(Response::json(
            200,
            json!({
                "ok": outcome.ok,
                "code": code,
                "output": util::truncate_chars(combined, SYNC_OUTPUT_CHARS),
                "detail": detail,
                "hint": hint,
            }),
        ))
    })();
    handled.unwrap_or_else(|response| response)
}

/// Pull the CLI's machine-readable reason out of stdout, falling back to the
/// last human-readable line so a Web user sees the real WebDAV failure instead
/// of only "connection failed".
fn cli_detail(output: &str) -> Option<String> {
    for line in output.lines() {
        if let Some(detail) = line.trim().strip_prefix("LINKSLOT_DETAIL=") {
            if !detail.trim().is_empty() {
                return Some(detail.trim().to_string());
            }
        }
    }
    output
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_string)
}

fn test_hint(code: i32, detail: Option<&str>, value: &Value, root: &Path) -> String {
    let http = value
        .get("kind")
        .and_then(Value::as_str)
        .is_some_and(|kind| kind.trim() == "http");
    let noun = if http { "LinkSave 服务器" } else { "WebDAV" };
    if code == 0 {
        return format!("{noun} 连接正常，可以执行云同步。");
    }
    let detail = detail.unwrap_or_default();
    if detail.contains("远程根目录不存在") || detail.contains("HTTP 404") {
        let remote_root = value
            .get("remote_root")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|root| !root.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| crate::linkcfg::read(root).webdav.remote_root);
        return if http {
            format!(
                "服务器上的命名空间「{}」不存在：请确认 linksave-server 的 -root 目录可写，或先同步一次让引擎自动创建。",
                if remote_root.is_empty() {
                    "/linkSlot"
                } else {
                    &remote_root
                }
            )
        } else {
            format!(
                "远程根目录「{}」不存在：请先在 WebDAV/坚果云中创建这个文件夹，或把远程根目录改成已存在的文件夹。",
                if remote_root.is_empty() {
                    "/linkSlot"
                } else {
                    &remote_root
                }
            )
        };
    }
    if detail.is_empty() {
        return match code {
            3 => format!("配置错误：请检查 {noun} 地址、远程根目录和证书设置。"),
            _ => "连接失败：请检查地址、远程根目录、用户名/密码、证书和网络。".to_string(),
        };
    }
    // 认证失败最常见的原因是卡上根本没存密码（旧卡升级后第一次保存时清空、
    // 或用户只填了用户名）。这时让用户去核对"密码错没错"没用——直接说清楚
    // 密码框是空的，比引擎的通用文案更容易照着做。
    if detail.contains("认证失败") || detail.contains("HTTP 401") {
        let id = value.get("id").and_then(Value::as_str).unwrap_or_default();
        let typed = value
            .get("password")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let stored = crate::linkcfg::storage_password(root, id).unwrap_or_default();
        if typed.is_empty() && stored.is_empty() {
            return format!(
                "卡上还没有保存 {noun} 密码：请在「密码」框重新输入应用密码，点「保存设置」后再测试。"
            );
        }
    }
    if code == 3 || detail.contains("配置错误") {
        format!("配置错误：{detail}")
    } else {
        detail.to_string()
    }
}

fn sync_run(shared: &Shared, request: &Request) -> Response {
    let Some(_lease) = shared.try_begin_busy() else {
        return localized_error(shared, 409, "web_api.error.sync_busy");
    };
    let handled = (|| -> Result<Response, Response> {
        guard_write(shared, request)?;
        // A card can still carry the pre-split engine (or one whose defaults
        // changed); say so instead of letting it reject `--profile` with a bare
        // "未知参数".
        if let Some(problem) = crate::sync_engine::incompatible(&shared.root) {
            return Err(Response::error(400, problem));
        }
        let value = http::json_body(request).map_err(http_error)?;
        let platform = required_field(&value, "platform")?;
        let emulator = required_field(&value, "emulator")?;
        let game = required_field(&value, "game")?;
        validate_sync_field("platform", &platform)?;
        validate_sync_field("emulator", &emulator)?;
        validate_sync_field("game", &game)?;

        // The CLI is invoked through /bin/sh by sync_job; arguments are passed
        // as argv (never a shell command string), so Chinese names are safe.
        let sync_request =
            crate::sync_job::SyncRequest::new(platform, emulator, game, shared.root.clone())
                .with_shared_core_build();
        let command = crate::sync_job::system_command(&sync_request);
        let output = util::run_with_timeout(command, Duration::from_secs(SYNC_RUN_TIMEOUT_SECS))
            .map_err(|err| {
                Response::error(500, format!("无法启动同步：{}", util::summarize(&err, 200)))
            })?;
        if output.timed_out {
            return Err(Response::error(
                500,
                format!(
                    "同步超时（{SYNC_RUN_TIMEOUT_SECS} 秒），已终止。请稍后重试或回到设备查看。"
                ),
            ));
        }
        let code = output.code.unwrap_or(-1);
        let combined = output.combined();
        let hint = match code {
            2 if combined.contains("state-format") => Some(
                "云端即时存档来自旧版本或其它核心构建：请到设备上选择导入方向（覆盖前会自动备份）。",
            ),
            2 => Some("检测到冲突：请回到设备上的 Slot 同步界面选择覆盖方向。"),
            3 => Some("配置错误：请检查同步方式设置后重试。"),
            _ => None,
        };
        Ok(Response::json(
            200,
            json!({
                "ok": code == 0,
                "code": code,
                "output": util::truncate_chars(&combined, SYNC_OUTPUT_CHARS),
                "hint": hint,
            }),
        ))
    })();
    handled.unwrap_or_else(|response| response)
}

fn required_field(value: &Value, key: &str) -> Result<String, Response> {
    match value.get(key).and_then(|field| field.as_str()) {
        Some(text) if !text.trim().is_empty() => Ok(text.trim().to_string()),
        _ => Err(Response::error(400, format!("缺少 {key} 参数"))),
    }
}

fn validate_sync_field(label: &str, value: &str) -> Result<(), Response> {
    if value.trim().is_empty() {
        return Err(Response::error(400, format!("{label} 不能为空")));
    }
    if value.len() > 128 {
        return Err(Response::error(400, format!("{label} 过长")));
    }
    if value.contains('/') || value.contains('\\') || value.contains('\0') {
        return Err(Response::error(400, format!("{label} 含非法字符")));
    }
    if value == "." || value == ".." {
        return Err(Response::error(400, format!("{label} 不合法")));
    }
    Ok(())
}

fn log_level_set(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        guard_write(shared, request)?;
        let value = http::json_body(request).map_err(http_error)?;
        let raw = required_field(&value, "level")?;
        let level = crate::linkcfg::LogLevel::parse(&raw)
            .ok_or_else(|| localized_error(shared, 400, "web_api.error.log_level"))?;
        crate::linkcfg::write_log_level(&shared.root, level)
            .map_err(|error| Response::error(500, error))?;
        Ok(Response::json(
            200,
            json!({ "ok": true, "level": level.as_str() }),
        ))
    })();
    handled.unwrap_or_else(|response| response)
}

// ------------------------------------------------------------------ 加密

/// The mod bridge adds `X-Slot-Mod`; official callers use the `app` scope.
fn crypto_scope(request: &Request) -> String {
    request
        .header("x-slot-mod")
        .filter(|id| slot_mods::validate_id(id).is_ok())
        .map(|id| format!("mod:{id}"))
        .unwrap_or_else(|| "app".to_string())
}

fn crypto_request(
    shared: &Shared,
    request: &Request,
    decrypt: bool,
) -> Response {
    let handled = (|| -> Result<Response, Response> {
        guard_write(shared, request)?;
        let value = http::json_body(request).map_err(http_error)?;
        let field = if decrypt { "token" } else { "text" };
        let text = http::json_string(&value, field)
            .ok_or_else(|| Response::error(400, format!("缺少 {field} 参数")))?;
        let key = http::json_string(&value, "key").filter(|key| !key.is_empty());
        let scope = crypto_scope(request);
        let result = if decrypt {
            slot_mods::crypto::decrypt(&shared.root, &text, &scope, key.as_deref())
        } else {
            slot_mods::crypto::encrypt(&shared.root, &text, &scope, key.as_deref())
        }
        .map_err(|error| Response::error(400, error))?;
        Ok(Response::json(
            200,
            if decrypt {
                json!({ "text": result })
            } else {
                json!({ "token": result })
            },
        ))
    })();
    handled.unwrap_or_else(|response| response)
}

fn crypto_user_key_info(shared: &Shared, _request: &Request) -> Response {
    let configured = slot_mods::crypto::user_key(&shared.root)
        .map(|key| key.is_some())
        .unwrap_or(false);
    Response::json(200, json!({ "configured": configured }))
}

fn crypto_user_key_save(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        guard_write(shared, request)?;
        let value = http::json_body(request).map_err(http_error)?;
        let key = http::json_string(&value, "key").unwrap_or_default();
        slot_mods::crypto::set_user_key(&shared.root, Some(key.as_str()))
            .map_err(|error| Response::error(400, error))?;
        Ok(Response::json(
            200,
            json!({ "ok": true, "configured": !key.trim().is_empty() }),
        ))
    })();
    handled.unwrap_or_else(|response| response)
}

fn crypto_encrypt(shared: &Shared, request: &Request) -> Response {
    crypto_request(shared, request, false)
}

fn crypto_decrypt(shared: &Shared, request: &Request) -> Response {
    crypto_request(shared, request, true)
}

// ------------------------------------------------------------------ 网络

fn network_status(shared: &Shared) -> Response {
    let saved: Vec<Value> = crate::linkcfg::read_saved_wifi(&shared.root)
        .into_iter()
        .map(|network| {
            json!({
                "ssid": network.ssid,
                "password_set": network.password_set,
            })
        })
        .collect();
    let wifi = cached_network(shared);
    Response::json(
        200,
        json!({
            "connected": wifi["connected"],
            "ssid": wifi["ssid"],
            "ip": wifi["ip"],
            "saved": saved,
        }),
    )
}

/// `{connected, ssid, ip}` from the Wi-Fi probe, cached for
/// [`NETWORK_CACHE_TTL`].  A probe error folds to "disconnected": the page
/// polls this often and a transient script failure should not paint an error.
fn cached_network(shared: &Shared) -> Value {
    let now = Instant::now();
    if let Ok(cache) = shared.network_cache.lock() {
        if let Some((at, value)) = cache.as_ref() {
            if now.duration_since(*at) < NETWORK_CACHE_TTL {
                return value.clone();
            }
        }
    }
    let snapshot = wifi_snapshot(&shared.root);
    let value = json!({
        "connected": snapshot.connected,
        "ssid": snapshot.ssid,
        "ip": snapshot.ip,
    });
    if let Ok(mut cache) = shared.network_cache.lock() {
        *cache = Some((now, value.clone()));
    }
    value
}

/// Drop the short-lived Wi-Fi status cache after a connection change, so the
/// next status/forget call cannot keep using the previous SSID for up to 10 s.
fn invalidate_network_cache(shared: &Shared) {
    if let Ok(mut cache) = shared.network_cache.lock() {
        *cache = None;
    }
}

/// Storage numbers for the status header, cached for [`STORAGE_CACHE_TTL`].
fn cached_storage(shared: &Shared) -> Value {
    let now = Instant::now();
    if let Ok(cache) = shared.storage_cache.lock() {
        if let Some((at, value)) = cache.as_ref() {
            if now.duration_since(*at) < STORAGE_CACHE_TTL {
                return value.clone();
            }
        }
    }
    let scan = saves::scan(&shared.root);
    let value = saves::storage_value(&scan);
    if let Ok(mut cache) = shared.storage_cache.lock() {
        *cache = Some((now, value.clone()));
    }
    value
}

fn network_scan(shared: &Shared) -> Response {
    let mut wifi = crate::wifi_job::SystemWifi::new(shared.root.clone());
    match wifi.scan() {
        Ok(networks) => {
            // One row per SSID (keep the strongest BSS for duplicate names).
            let mut strongest: std::collections::BTreeMap<String, crate::wifi_job::WifiNetwork> =
                std::collections::BTreeMap::new();
            for network in networks {
                strongest
                    .entry(network.ssid.clone())
                    .and_modify(|existing| {
                        if network.signal > existing.signal {
                            *existing = network.clone();
                        }
                    })
                    .or_insert(network);
            }
            let mut list: Vec<_> = strongest.into_values().collect();
            list.sort_by(|left, right| right.signal.cmp(&left.signal));
            let rows: Vec<Value> = list
                .iter()
                .map(|network| {
                    json!({
                        "ssid": &network.ssid,
                        "signal": network.signal,
                        "secured": network.secured,
                    })
                })
                .collect();
            Response::json(200, json!({ "networks": rows }))
        }
        Err(error) => Response::error(
            500,
            format!("扫描网络失败：{}", util::summarize(&error, 200)),
        ),
    }
}

/// `POST /api/network/save`: store credentials for a future connection without
/// touching the current link.  The device chooses one of the saved networks
/// later, which is useful when preparing the handheld for a new location.
fn network_save(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        guard_write(shared, request)?;
        let value = http::json_body(request).map_err(http_error)?;
        let ssid = required_field(&value, "ssid")?;
        if ssid.len() > 128 || ssid.contains('\0') || ssid.contains('\n') || ssid.contains('\r') {
            return Err(localized_error(shared, 400, "web_api.error.wifi_ssid_invalid"));
        }
        let psk = http::json_string(&value, "psk").unwrap_or_default();
        if psk.len() > 128 || psk.contains('\0') || psk.contains('\n') || psk.contains('\r') {
            return Err(localized_error(shared, 400, "web_api.error.wifi_password_invalid"));
        }
        crate::linkcfg::write_wifi(&shared.root, &ssid, &psk).map_err(|error| {
            Response::error(500, format!("保存 WiFi 失败：{}", util::summarize(&error, 300)))
        })?;
        Ok(Response::json(
            200,
            json!({
                "ok": true,
                "ssid": ssid,
                "saved": true,
                "hint": "已保存；不会切换当前网络，掌机可在设备 WiFi 列表中选择它。",
            }),
        ))
    })();
    handled.unwrap_or_else(|response| response)
}

/// `POST /api/network/forget`: drop a saved network's credentials. The current
/// connection is never touched; the connected SSID is rejected.
fn network_forget(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        guard_write(shared, request)?;
        let value = http::json_body(request).map_err(http_error)?;
        let ssid = required_field(&value, "ssid")?;
        if ssid.len() > 128 || ssid.contains('\0') || ssid.contains('\n') || ssid.contains('\r') {
            return Err(localized_error(shared, 400, "web_api.error.wifi_ssid_invalid"));
        }
        let current = cached_network(shared);
        let connected = current
            .get("connected")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if connected && current.get("ssid").and_then(Value::as_str) == Some(ssid.as_str()) {
            return Err(localized_error(
                shared,
                409,
                "web_api.error.wifi_forget_current",
            ));
        }
        let removed = crate::linkcfg::forget_saved_wifi(&shared.root, &ssid).map_err(|error| {
            Response::error(
                500,
                format!("忘记 WiFi 失败：{}", util::summarize(&error, 300)),
            )
        })?;
        if !removed {
            return Err(localized_error_args(
                shared,
                404,
                "web_api.error.wifi_saved_missing",
                &[("ssid", ssid.as_str())],
            ));
        }
        Ok(Response::json(200, json!({ "ok": true, "ssid": ssid })))
    })();
    handled.unwrap_or_else(|response| response)
}

fn network_connect(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        guard_write(shared, request)?;
        let value = http::json_body(request).map_err(http_error)?;
        let ssid = required_field(&value, "ssid")?;
        if ssid.len() > 128 || ssid.contains('\0') || ssid.contains('\n') || ssid.contains('\r') {
            return Err(localized_error(shared, 400, "web_api.error.wifi_ssid_invalid"));
        }
        let saved = value.get("saved").and_then(Value::as_bool).unwrap_or(false);
        let psk = if saved {
            crate::linkcfg::saved_wifi_password(&shared.root, &ssid).ok_or_else(|| {
                localized_error_args(
                    shared,
                    404,
                    "web_api.error.wifi_saved_missing",
                    &[("ssid", ssid.as_str())],
                )
            })?
        } else {
            http::json_string(&value, "psk").unwrap_or_default()
        };
        if psk.len() > 128 || psk.contains('\0') || psk.contains('\n') || psk.contains('\r') {
            return Err(localized_error(shared, 400, "web_api.error.wifi_password_invalid"));
        }
        let mut wifi = crate::wifi_job::SystemWifi::new(shared.root.clone());
        match wifi.connect(&ssid, &psk) {
            Ok(status) => {
                crate::linkcfg::write_wifi(&shared.root, &ssid, &psk).map_err(|error| {
                    Response::error(
                        500,
                        format!(
                            "WiFi 已连接，但保存配置失败：{}",
                            util::summarize(&error, 200)
                        ),
                    )
                })?;
                let (connected, ip) = match status {
                    crate::wifi_job::WifiStatus::Connected { ip, .. } => (true, Some(ip)),
                    _ => (false, None),
                };
                invalidate_network_cache(shared);
                Ok(Response::json(
                    200,
                    json!({
                        "ok": true,
                        "ssid": ssid,
                        "connected": connected,
                        "ip": ip,
                        "hint": "WiFi 切换后设备 IP 可能变化；若本页失去响应，请用设备上显示的新地址访问。",
                    }),
                ))
            }
            Err(error) => Err(Response::error(
                500,
                format!("连接失败：{}", util::summarize(&error, 300)),
            )),
        }
    })();
    handled.unwrap_or_else(|response| response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_link_slot_version_output() {
        assert_eq!(parse_version_output("linkSlot 0.0.2\n"), "0.0.2");
        assert_eq!(parse_version_output("v1.2.3\n"), "1.2.3");
        assert_eq!(parse_version_output("some error"), "some error");
        assert_eq!(parse_version_output(""), "unknown");
    }

    #[test]
    fn sync_field_validation_rejects_separators() {
        assert!(validate_sync_field("game", "宝可梦").is_ok());
        assert!(validate_sync_field("game", "a/b").is_err());
        assert!(validate_sync_field("game", "..").is_err());
        assert!(validate_sync_field("game", "").is_err());
    }

    #[test]
    fn read_caches_skips_corrupt_files_and_flags_remote_mismatch() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let cache_dir = root.join("linkSlot/Config/cache");
        std::fs::create_dir_all(&cache_dir).unwrap();
        std::fs::write(
            cache_dir.join("good.json"),
            r#"{"unit":{"platform":"GBA","emulator":"mgba","game":"宝可梦"},
                 "version":3,"synced_at":"2026-10-21T10:00:00Z",
                 "remote":{"url":"https://nas/dav","remote_root":"/linkSlot"}}"#
                .as_bytes(),
        )
        .unwrap();
        std::fs::write(cache_dir.join("bad.json"), b"not json").unwrap();
        std::fs::write(cache_dir.join("other.json"), br#"{"unit":{}}"#).unwrap();

        let mut config = crate::linkcfg::LinkConfig::default();
        config.webdav.url = "https://nas/dav".to_string();
        config.webdav.remote_root = "/linkSlot".to_string();
        let caches = read_caches(root, &config);
        assert_eq!(caches.len(), 1);
        assert_eq!(caches[0]["game"], "宝可梦");
        assert_eq!(caches[0]["version"], 3);
        assert_eq!(caches[0]["remote_match"], true);

        config.webdav.url = "https://other/dav".to_string();
        let caches = read_caches(root, &config);
        assert_eq!(caches[0]["remote_match"], false);
    }

    #[test]
    fn unconfigured_storage_uses_local_cache_files_without_probing_engine() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let cache_dir = root.join("linkSlot/Config/cache");
        std::fs::create_dir_all(&cache_dir).unwrap();
        std::fs::write(
            cache_dir.join("good.json"),
            r#"{"unit":{"platform":"GBA","emulator":"mgba","game":"宝可梦"},
                 "version":3,"synced_at":"2026-12-29T03:00:00Z",
                 "remote":{"url":"https://nas/dav","remote_root":"/linkSlot"}}"#
                .as_bytes(),
        )
        .unwrap();

        for url in ["", "   "] {
            let mut config = crate::linkcfg::LinkConfig::default();
            config.webdav.url = url.to_string();
            let caches = read_caches_with_engine(root, &config, || {
                panic!("engine cache query must not run without a storage URL")
            });
            assert_eq!(caches.len(), 1);
            assert_eq!(caches[0]["game"], "宝可梦");
        }

        // With a configured storage URL the engine probe is still used.
        let mut config = crate::linkcfg::LinkConfig::default();
        config.webdav.url = "https://nas/dav".to_string();
        let caches = read_caches_with_engine(root, &config, || {
            Some(vec![json!({ "game": "from-engine" })])
        });
        assert_eq!(caches[0]["game"], "from-engine");
    }

    #[test]
    fn engine_cache_query_caches_negative_results_and_isolates_roots() {
        let base = std::env::temp_dir().join(format!(
            "linksave-cache-neg-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let root_a = base.join("a");
        let root_b = base.join("b");
        let calls = std::sync::atomic::AtomicUsize::new(0);

        for _ in 0..3 {
            let got = engine_caches_with(&root_a, || {
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                None
            });
            assert!(got.is_none());
        }
        assert_eq!(
            calls.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "cached failure must suppress repeated engine spawns within TTL"
        );

        // A different root has its own cache entry and can still succeed.
        let got = engine_caches_with(&root_b, || Some(vec![json!({ "game": "ok" })]));
        assert_eq!(got.map(|u| u.len()), Some(1));
    }

    #[test]
    fn engine_cache_query_single_flight_coalesces_concurrent_callers() {
        let root = std::env::temp_dir().join(format!(
            "linksave-cache-flight-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let root = root.clone();
                let calls = calls.clone();
                std::thread::spawn(move || {
                    engine_caches_with(&root, || {
                        calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(30));
                        Some(vec![json!({ "game": "shared" })])
                    })
                })
            })
            .collect();
        for handle in handles {
            let got = handle.join().unwrap().expect("all callers get cached result");
            assert_eq!(got[0]["game"], "shared");
        }
        assert_eq!(
            calls.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "concurrent callers must share one engine invocation"
        );
    }

    #[test]
    fn a_missing_remote_root_gets_an_actionable_message() {
        let value = json!({ "remote_root": "/linkSlot" });
        let output = "LINKSLOT_RESULT=error\nLINKSLOT_DETAIL=远程根目录不存在（HTTP 404），请检查 webdav.remote_root\n";
        let detail = cli_detail(output).expect("detail");
        assert_eq!(
            detail,
            "远程根目录不存在（HTTP 404），请检查 webdav.remote_root"
        );
        let hint = test_hint(1, Some(&detail), &value, Path::new("."));
        assert!(hint.contains("远程根目录「/linkSlot」不存在"), "{hint}");
        assert!(hint.contains("创建这个文件夹"), "{hint}");
    }

    #[test]
    fn an_auth_failure_on_a_passwordless_card_asks_for_the_password() {
        let root = tempfile::tempdir().unwrap();
        let config_dir = root.path().join("linkSlot/Config");
        std::fs::create_dir_all(&config_dir).unwrap();
        std::fs::write(
            config_dir.join("config.toml"),
            "[webdav]\nurl = \"https://dav.jianguoyun.com/dav/\"\nusername = \"me@example.com\"\n",
        )
        .unwrap();
        let value = json!({
            "id": "default",
            "kind": "webdav",
            "url": "https://dav.jianguoyun.com/dav/",
            "remote_root": "/linkSlot",
            "username": "me@example.com",
            "password": ""
        });
        let detail = "认证失败（HTTP 401），请检查 webdav.username/password";
        let hint = test_hint(1, Some(detail), &value, root.path());
        assert!(hint.contains("还没有保存"), "{hint}");
        assert!(hint.contains("重新输入应用密码"), "{hint}");

        // 用户刚输入了密码还 401：说明是密码/账号不匹配，保留引擎的具体原因。
        let typed = json!({
            "id": "default",
            "kind": "webdav",
            "url": "https://dav.jianguoyun.com/dav/",
            "username": "me@example.com",
            "password": "wrong"
        });
        let hint = test_hint(1, Some(detail), &typed, root.path());
        assert!(!hint.contains("还没有保存"), "{hint}");
        assert!(hint.contains("认证失败"), "{hint}");
    }

    #[test]
    fn a_form_test_config_uses_the_typed_values_and_is_removed() {
        let root = tempfile::tempdir().unwrap();
        let value = json!({
            "url": "https://form.example/dav",
            "remote_root": "/form",
            "username": "form-user",
            "password": "form-pass",
            "ca_cert": "",
            "insecure": true
        });
        let config = write_test_config(root.path(), &value).expect("test config");
        let text = std::fs::read_to_string(&config.path).unwrap();
        assert!(text.contains("https://form.example/dav"), "{text}");
        assert!(text.contains("form-user"), "{text}");
        assert!(text.contains("form-pass"), "{text}");
        assert!(text.contains("insecure = true"), "{text}");
        let dir = config.dir.clone();
        drop(config);
        assert!(!dir.exists(), "temporary test config was not removed");
    }
}

#[cfg(test)]
mod route_tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn the_route_table_has_no_duplicates() {
        let mut seen = BTreeSet::new();
        for route in ROUTES {
            let key = (format!("{:?}", route.method), route.path);
            assert!(seen.insert(key.clone()), "duplicate route {key:?}");
        }
        assert!(!ROUTES.is_empty());
    }

    #[test]
    fn every_route_resolves_to_itself() {
        for route in ROUTES {
            let found = lookup(route.method, route.path)
                .unwrap_or_else(|| panic!("{} {} does not resolve", format!("{:?}", route.method), route.path));
            assert_eq!(found.path, route.path);
        }
    }

    #[test]
    fn a_known_path_with_another_method_is_a_405_not_a_404() {
        for route in ROUTES {
            let free = [Method::Get, Method::Post, Method::Put, Method::Head]
                .into_iter()
                .find(|method| lookup(*method, route.path).is_none());
            let Some(method) = free else { continue };
            assert!(
                lookup(method, route.path).is_none() && known_path(route.path),
                "{} {} should be method-not-allowed",
                format!("{method:?}"),
                route.path
            );
        }
    }

    #[test]
    fn an_unknown_path_is_not_known() {
        assert!(!known_path("/api/no-such-route"));
        assert!(lookup(Method::Get, "/api/no-such-route").is_none());
    }
}

#[cfg(test)]
mod maintenance_tests {
    use super::*;

    #[test]
    fn cache_view_maps_engine_units_to_the_page_shape() {
        let units = vec![
            json!({"platform":"GBA","game":"合金弹头","kind":"state","core":"mgba",
                   "version":7,"synced_at":"2026-12-09T10:00:00Z","remote_match":true}),
            json!({"platform":"GBA","game":"合金弹头","kind":"sav","core":null,
                   "version":3,"synced_at":"2026-12-09T09:00:00Z","remote_match":false}),
            // A unit without identity is dropped instead of rendering a blank row.
            json!({"platform":"","game":"","kind":"state","core":"mgba"}),
        ];
        let view = cache_view(&units);
        assert_eq!(view.len(), 2);
        assert_eq!(view[0]["emulator"], "mgba");
        assert_eq!(view[0]["version"], 7);
        assert_eq!(view[0]["remote_match"], true);
        assert_eq!(view[1]["emulator"], "");
        assert_eq!(view[1]["version"], 3);
        assert_eq!(view[1]["remote_match"], false);
    }

    #[test]
    fn last_json_line_ignores_human_output() {
        let text = "linksave: 开始迁移\n{\"action\":\"migrate\",\"ok\":true,\"data\":{\"dry_run\":true}}\nlinksave: 完成\n";
        let value = last_json_line(text).expect("json");
        assert_eq!(value["ok"], true);
        assert_eq!(value["data"]["dry_run"], true);
        assert!(last_json_line("这里没有 JSON").is_none());
    }

    #[test]
    fn migrate_defaults_to_a_dry_run() {
        assert_eq!(migrate_args(true), ["migrate", "--dry-run", "--json"]);
        assert_eq!(migrate_args(false), ["migrate", "--json"]);
    }
}
