//! `/api/apps/**`：应用卡带（`.lsa`）的列表、安装、卸载、日志与封面。
//!
//! 安装体走 [`crate::web::http::read_request_with_spools`] 的 `/api/apps/install`
//! 流式落盘路径（`linkSlot/apps/.incoming/`），[`install`] 直接从临时文件读取 ZIP，
//! 不把整包放进内存。应用运行期间 `slot` 已退出、本 helper 随之停止，所以这里
//! 只需在安装/卸载前确认 `/run/linkslot-app/` 没有存活的会话。

use std::io::Cursor;
use std::path::Path;

use serde_json::{json, Value};

use crate::web::http::{self, Request, Response};
use crate::web::Shared;

/// `GET /api/apps/log` 最多返回的尾部字节数（与设计稿的 64 KB 一致）。
const LOG_TAIL_MAX: u64 = 64 * 1024;
const LOG_TAIL_DEFAULT: u64 = LOG_TAIL_MAX;

/// 正在运行（或残留）的应用会话：`session.json` 记录的进程组仍存活。
fn active_session() -> Option<slot_apps::handoff::SessionFile> {
    let session = slot_apps::handoff::SessionFile::read(&slot_apps::handoff::session_path())?;
    let pgid = session.pgid?;
    if pgid <= 0 {
        return None;
    }
    #[cfg(unix)]
    {
        let rc = unsafe { libc::kill(-pgid, 0) };
        let alive = rc == 0
            || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
        alive.then_some(session)
    }
    #[cfg(not(unix))]
    {
        Some(session)
    }
}

fn reject_if_running(shared: &Shared, id: Option<&str>) -> Result<(), Response> {
    let Some(session) = active_session() else {
        return Ok(());
    };
    let same = id.is_none_or(|id| id == session.app_id);
    if !same {
        return Ok(());
    }
    let _ = shared;
    Err(Response::error(
        409,
        format!("应用「{}」正在运行，弹出卡带后再试", session.app_id),
    ))
}

fn dir_size(path: &Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                stack.push(entry.path());
            } else if kind.is_file() {
                if let Ok(meta) = entry.metadata() {
                    total = total.saturating_add(meta.len());
                }
            }
        }
    }
    total
}

fn app_view(entry: &slot_apps::catalog::AppEntry) -> Value {
    let manifest = &entry.manifest;
    // 清单 version 只允许字母数字与 `._+-`，无需百分号编码。
    let cover = entry
        .cover
        .as_ref()
        .map(|_| format!("/api/apps/cover?id={}&v={}", entry.id, manifest.version));
    json!({
        "id": entry.id,
        "name": manifest.name,
        "version": manifest.version,
        "author": manifest.author,
        "description": manifest.description,
        "permissions": manifest.permissions.iter().map(|p| p.as_str()).collect::<Vec<_>>(),
        "cover": cover,
        "has_data": entry.has_data,
        "compatible": entry.compatible,
        "min_app_version": manifest.min_app_version,
        "launch_budget_ms": manifest.launch_budget_ms(),
        "entry": {
            "program": manifest.entry.program,
            "args": manifest.entry.args,
        },
        "size_bytes": dir_size(&entry.dir),
        "data_bytes": dir_size(&entry.data_dir),
    })
}

/// `GET /api/apps`：已安装应用、坏清单条目与当前版本。
pub(crate) fn list(shared: &Shared, _request: &Request) -> Response {
    let catalog = slot_apps::catalog::scan(&shared.root, crate::PROJECT_VERSION);
    let apps: Vec<Value> = catalog.apps.iter().map(app_view).collect();
    let broken: Vec<Value> = catalog
        .broken
        .iter()
        .map(|item| json!({ "id": item.id, "error": item.error }))
        .collect();
    let running = active_session().map(|session| session.app_id);
    Response::json(
        200,
        json!({
            "apps": apps,
            "broken": broken,
            "current": crate::PROJECT_VERSION,
            "running": running,
        }),
    )
}

/// `POST /api/apps/install`：body 就是 `.lsa` 本体（生产路径已在 HTTP 层落盘）。
pub(crate) fn install(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        super::api::guard_write(shared, request)?;
        reject_if_running(shared, None)?;
        if request.body_file.is_none() && request.body.is_empty() {
            return Err(Response::error(400, "缺少应用包内容"));
        }
        let outcome = match request.body_file.as_deref() {
            Some(path) => slot_apps::package::install_from_file(
                &shared.root,
                path,
                crate::PROJECT_VERSION,
            ),
            None => slot_apps::package::install_from_reader(
                &shared.root,
                Cursor::new(&request.body[..]),
                crate::PROJECT_VERSION,
            ),
        }
        .map_err(|message| Response::error(400, message))?;
        // 装完立刻重扫：新应用要马上出现在货架的「应用」架与 Web 列表里。
        shared.touch_library_changed();
        let view = slot_apps::catalog::load(&shared.root, &outcome.manifest.id, crate::PROJECT_VERSION)
            .ok()
            .map(|entry| app_view(&entry));
        let elf = match outcome.elf {
            slot_apps::ElfKind::Dynamic => "dynamic",
            slot_apps::ElfKind::Static => "static",
        };
        Ok(Response::json(
            200,
            json!({
                "ok": true,
                "id": outcome.manifest.id,
                "updated": outcome.updated,
                "installed_bytes": outcome.installed_bytes,
                "elf": elf,
                "app": view,
            }),
        ))
    })();
    handled.unwrap_or_else(|response| response)
}

/// `POST /api/apps/uninstall`：`{"id": "...", "delete_data": false}`。
pub(crate) fn uninstall(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        super::api::guard_write(shared, request)?;
        let value = super::mods::json_request(request)?;
        let id = value
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| Response::error(400, "缺少应用 id"))?;
        slot_apps::manifest::validate_id(id).map_err(|message| Response::error(400, message))?;
        let delete_data = match value.get("delete_data") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(flag)) => *flag,
            Some(_) => return Err(Response::error(400, "delete_data 必须是布尔值")),
        };
        reject_if_running(shared, Some(id))?;
        let outcome = slot_apps::package::uninstall(&shared.root, id, delete_data)
            .map_err(|message| Response::error(400, message))?;
        shared.touch_library_changed();
        Ok(Response::json(
            200,
            json!({
                "ok": true,
                "id": outcome.id,
                "removed_app": outcome.removed_app,
                "removed_data": outcome.removed_data,
            }),
        ))
    })();
    handled.unwrap_or_else(|response| response)
}

fn query_id(request: &Request) -> Result<String, Response> {
    let raw = http::query_param(request, "id")
        .map_err(|error| Response::error(error.status, error.message))?
        .unwrap_or_default();
    let id = raw.trim().to_string();
    if id.is_empty() {
        return Err(Response::error(400, "缺少应用 id"));
    }
    slot_apps::manifest::validate_id(&id).map_err(|message| Response::error(400, message))?;
    Ok(id)
}

/// 读文件尾部 `tail` 字节；不是 UTF-8 的字节用替换字符。
fn read_tail(path: &Path, tail: u64) -> std::io::Result<(Vec<u8>, u64)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let start = len.saturating_sub(tail);
    file.seek(SeekFrom::Start(start))?;
    let mut buf = Vec::with_capacity((len - start).min(tail) as usize);
    file.read_to_end(&mut buf)?;
    Ok((buf, len))
}

/// `GET /api/apps/log?id=&tail=`：`apps-data/<id>/logs/app.log` 尾部。
pub(crate) fn log(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        let id = query_id(request)?;
        // 日志属于用户数据：应用本体被删但数据保留时也允许查看。
        if !slot_apps::catalog::app_data_dir(&shared.root, &id).is_dir() {
            return Err(Response::error(404, format!("没有该应用的数据目录：{id}")));
        }
        let tail = match http::query_param(request, "tail") {
            Ok(Some(raw)) => raw.trim().parse::<u64>().unwrap_or(LOG_TAIL_DEFAULT),
            _ => LOG_TAIL_DEFAULT,
        }
        .clamp(1, LOG_TAIL_MAX);
        let path = slot_apps::catalog::log_file(&shared.root, &id);
        match read_tail(&path, tail) {
            Ok((bytes, total)) => {
                let text = String::from_utf8_lossy(&bytes).into_owned();
                Ok(Response::json(
                    200,
                    json!({
                        "id": id,
                        "exists": true,
                        "size": total,
                        "tail": tail,
                        "log": text,
                    }),
                ))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Response::json(
                200,
                json!({ "id": id, "exists": false, "size": 0, "tail": tail, "log": "" }),
            )),
            Err(error) => Err(Response::error(500, format!("读取应用日志失败：{error}"))),
        }
    })();
    handled.unwrap_or_else(|response| response)
}

fn cover_response(bytes: Vec<u8>) -> Response {
    let is_png = bytes.starts_with(b"\x89PNG\r\n\x1a\n");
    let content_type = if is_png {
        "image/png"
    } else {
        "application/octet-stream"
    };
    Response::new(200, content_type, bytes).with_header("Cache-Control", "no-cache")
}

/// `GET /api/apps/cover?id=`：应用封面（`cover.png`）；没有封面返回 404。
pub(crate) fn cover(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        let id = query_id(request)?;
        let entry = slot_apps::catalog::load(&shared.root, &id, crate::PROJECT_VERSION)
            .map_err(|message| Response::error(404, message))?;
        let Some(path) = entry.cover else {
            return Err(Response::error(404, "该应用没有封面"));
        };
        // 复核封面仍在应用目录内（防 symlink 指到目录外）。
        let dir = entry
            .dir
            .canonicalize()
            .map_err(|_| Response::error(404, "应用目录不存在"))?;
        let real = path
            .canonicalize()
            .map_err(|_| Response::error(404, "封面文件不存在"))?;
        if !real.starts_with(&dir) {
            return Err(Response::error(404, "封面文件不在应用目录内"));
        }
        let bytes = std::fs::read(&real)
            .map_err(|error| Response::error(500, format!("读取封面失败：{error}")))?;
        Ok(cover_response(bytes))
    })();
    handled.unwrap_or_else(|response| response)
}

/// `/apps` 独立页面的内嵌资源（不走 disk_assets：增量升级只替换 `bin/linkslot`
/// 时页面也不会丢）。`href="/apps"` 与 `/api/apps*` 同源。
const PAGE_HTML: &str = include_str!("static/apps.html");
const PAGE_CSS: &str = include_str!("static/apps.css");
const PAGE_JS: &str = include_str!("static/apps.js");

/// `/apps` 页面与它的 CSS/JS；其他路径返回 `None` 交给 `assets`。
pub(crate) fn static_asset(path: &str) -> Option<Response> {
    let (content_type, body) = match path {
        "/apps" | "/apps/" | "/apps/index.html" => ("text/html; charset=utf-8", PAGE_HTML),
        "/apps/app.css" => ("text/css; charset=utf-8", PAGE_CSS),
        "/apps/app.js" => ("application/javascript; charset=utf-8", PAGE_JS),
        _ => return None,
    };
    Some(Response::text(200, content_type, body).with_header("Cache-Control", "no-cache"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::test_support::{body_json, request, test_shared, with_slot_header};
    use crate::web::http::Method;

    fn lsa_bytes(id: &str) -> Vec<u8> {
        use std::io::Write;
        let mut out = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut out);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            let manifest = format!(
                r#"{{"schema":1,"id":"{id}","name":"Echo {id}","version":"1.0.0","author":"tester","description":"demo","permissions":["display","input"],"entry":{{"program":"bin/echo"}}}}"#
            );
            zip.start_file("app.json", opts).unwrap();
            zip.write_all(manifest.as_bytes()).unwrap();
            zip.start_file("bin/echo", opts).unwrap();
            zip.write_all(&elf_aarch64(true)).unwrap();
            zip.finish().unwrap();
        }
        out.into_inner()
    }

    fn elf_aarch64(dynamic: bool) -> Vec<u8> {
        let mut out = vec![0u8; 64 + 56 * 2];
        out[0..4].copy_from_slice(b"\x7fELF");
        out[4] = 2;
        out[5] = 1;
        out[6] = 1;
        out[16..18].copy_from_slice(&3u16.to_le_bytes()); // ET_DYN
        out[18..20].copy_from_slice(&183u16.to_le_bytes()); // EM_AARCH64
        out[20..24].copy_from_slice(&1u32.to_le_bytes());
        out[32..40].copy_from_slice(&(64u64).to_le_bytes()); // e_phoff
        out[52..54].copy_from_slice(&64u16.to_le_bytes()); // e_ehsize
        out[54..56].copy_from_slice(&56u16.to_le_bytes()); // e_phentsize
        out[56..58].copy_from_slice(&2u16.to_le_bytes()); // e_phnum
        out[64..68].copy_from_slice(&1u32.to_le_bytes()); // PT_LOAD
        out[64 + 56..64 + 60].copy_from_slice(&3u32.to_le_bytes()); // PT_INTERP
        if !dynamic {
            out[64 + 56..64 + 60].copy_from_slice(&1u32.to_le_bytes()); // second PT_LOAD
        }
        out
    }

    fn install_request(root: &std::path::Path, payload: Vec<u8>) -> Request {
        // 走和 serve_connection 一样的 spool：body 落盘，body_file 指向临时文件。
        let dir = slot_apps::catalog::incoming_dir(root);
        let mut raw = format!(
            "POST /api/apps/install HTTP/1.1\r\nX-Slot-Web: 1\r\nContent-Length: {}\r\n\r\n",
            payload.len()
        )
        .into_bytes();
        raw.extend_from_slice(&payload);
        let routes = [http::SpoolRoute {
            route: "/api/apps/install",
            limit: http::MAX_APP_SPOOL_BYTES,
            dir: &dir,
        }];
        http::read_request_with_spools(&mut Cursor::new(raw), http::PACK_BODY_BYTES, &routes).unwrap()
    }

    #[test]
    fn install_then_list_shows_the_app() {
        let card = tempfile::tempdir().unwrap();
        let shared = test_shared(card.path().to_path_buf());
        let response = install(&shared, &install_request(card.path(), lsa_bytes("echo")));
        assert_eq!(response.status, 200, "{}", String::from_utf8_lossy(&response.body));
        let body = body_json(&response);
        assert_eq!(body["ok"], true);
        assert_eq!(body["id"], "echo");
        assert_eq!(body["elf"], "dynamic");
        assert_eq!(body["updated"], false);
        assert!(body["installed_bytes"].as_u64().unwrap() > 0);

        let list = body_json(&list(&shared, &request(Method::Get, "/api/apps", "")));
        assert_eq!(list["current"], crate::PROJECT_VERSION);
        assert_eq!(list["apps"].as_array().unwrap().len(), 1);
        assert_eq!(list["apps"][0]["id"], "echo");
        assert_eq!(list["apps"][0]["name"], "Echo echo");
        assert_eq!(list["apps"][0]["permissions"], json!(["display", "input"]));
        assert_eq!(list["apps"][0]["cover"], Value::Null);
        assert_eq!(list["running"], Value::Null);
        // 上传用的 `.incoming` 临时文件已随 Request Drop 删除。
        let leftovers = std::fs::read_dir(slot_apps::catalog::incoming_dir(card.path()))
            .map(|it| it.count())
            .unwrap_or(0);
        assert_eq!(leftovers, 0);
    }

    #[test]
    fn install_requires_write_header_and_writable_device() {
        let card = tempfile::tempdir().unwrap();
        let shared = test_shared(card.path().to_path_buf());
        let mut req = install_request(card.path(), lsa_bytes("echo"));
        req.headers.remove("x-slot-web");
        assert_eq!(install(&shared, &req).status, 403);

        shared.writable.store(false, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(install(&shared, &install_request(card.path(), lsa_bytes("echo"))).status, 409);
    }

    #[test]
    fn install_accepts_in_memory_body_too() {
        let card = tempfile::tempdir().unwrap();
        let shared = test_shared(card.path().to_path_buf());
        let mut req = with_slot_header(request(Method::Post, "/api/apps/install", ""));
        req.body = lsa_bytes("tiny");
        let response = install(&shared, &req);
        assert_eq!(response.status, 200, "{}", String::from_utf8_lossy(&response.body));
        assert_eq!(body_json(&response)["elf"], "dynamic");
    }

    #[test]
    fn invalid_package_is_rejected_and_does_not_touch_the_card() {
        let card = tempfile::tempdir().unwrap();
        let shared = test_shared(card.path().to_path_buf());
        let req = install_request(card.path(), b"not a zip".to_vec());
        let response = install(&shared, &req);
        assert_eq!(response.status, 400);
        assert!(body_json(&response)["error"].as_str().unwrap().contains(".lsa"));
        assert!(!slot_apps::catalog::app_dir(card.path(), "echo").exists());
    }

    #[test]
    fn update_keeps_user_data_and_uninstall_respects_delete_data() {
        let card = tempfile::tempdir().unwrap();
        let shared = test_shared(card.path().to_path_buf());
        assert_eq!(install(&shared, &install_request(card.path(), lsa_bytes("echo"))).status, 200);
        let data = slot_apps::catalog::log_file(card.path(), "echo");
        std::fs::create_dir_all(data.parent().unwrap()).unwrap();
        std::fs::write(&data, b"line1\nline2\n").unwrap();

        // 更新：updated=true，数据文件保留。
        let again = body_json(&install(&shared, &install_request(card.path(), lsa_bytes("echo"))));
        assert_eq!(again["updated"], true);
        assert_eq!(std::fs::read_to_string(&data).unwrap(), "line1\nline2\n");
        assert!(body_json(&list(&shared, &request(Method::Get, "/api/apps", "")))["apps"][0]["has_data"] == true);

        // 默认卸载：应用本体删除，数据保留。
        let mut req = with_slot_header(request(Method::Post, "/api/apps/uninstall", ""));
        req.body = serde_json::to_vec(&json!({"id": "echo"})).unwrap();
        let first = uninstall(&shared, &req);
        assert_eq!(first.status, 200, "{}", String::from_utf8_lossy(&first.body));
        let first = body_json(&first);
        assert_eq!(first["removed_app"], true);
        assert_eq!(first["removed_data"], false);
        assert!(!slot_apps::catalog::app_dir(card.path(), "echo").exists());
        assert!(data.exists());

        // 重装后数据原位还在；再带着 delete_data=true 卸载。
        assert_eq!(install(&shared, &install_request(card.path(), lsa_bytes("echo"))).status, 200);
        let mut req = with_slot_header(request(Method::Post, "/api/apps/uninstall", ""));
        req.body = serde_json::to_vec(&json!({"id": "echo", "delete_data": true})).unwrap();
        let second = body_json(&uninstall(&shared, &req));
        assert_eq!(second["removed_app"], true);
        assert_eq!(second["removed_data"], true);
        assert!(!slot_apps::catalog::app_data_dir(card.path(), "echo").exists());
    }

    #[test]
    fn uninstall_validates_id_and_delete_data_type() {
        let card = tempfile::tempdir().unwrap();
        let shared = test_shared(card.path().to_path_buf());
        for (body, status) in [
            (json!({}), 400),
            (json!({"id": "../escape"}), 400),
            (json!({"id": "echo", "delete_data": "yes"}), 400),
            (json!({"id": "missing"}), 400),
        ] {
            let mut req = with_slot_header(request(Method::Post, "/api/apps/uninstall", ""));
            req.body = serde_json::to_vec(&body).unwrap();
            assert_eq!(uninstall(&shared, &req).status, status, "{body}");
        }
    }

    #[test]
    fn log_returns_tail_or_empty_when_missing() {
        let card = tempfile::tempdir().unwrap();
        let shared = test_shared(card.path().to_path_buf());
        assert_eq!(log(&shared, &request(Method::Get, "/api/apps/log", "id=echo")).status, 404);
        std::fs::create_dir_all(slot_apps::catalog::logs_dir(card.path(), "echo")).unwrap();
        std::fs::write(slot_apps::catalog::log_file(card.path(), "echo"), b"").unwrap();
        let empty = body_json(&log(&shared, &request(Method::Get, "/api/apps/log", "id=echo")));
        assert_eq!(empty["exists"], true);
        assert_eq!(empty["log"], "");

        let mut text = String::new();
        for i in 0..200 {
            text.push_str(&format!("line {i:03}\n"));
        }
        std::fs::write(slot_apps::catalog::log_file(card.path(), "echo"), text.as_bytes()).unwrap();
        let full = body_json(&log(&shared, &request(Method::Get, "/api/apps/log", "id=echo")));
        assert_eq!(full["log"], text);
        let tail = body_json(&log(&shared, &request(Method::Get, "/api/apps/log", "id=echo&tail=20")));
        assert_eq!(tail["log"], text[text.len() - 20..]);
        assert_eq!(tail["size"], text.len());
        // 非法 id 与非法 tail。
        assert_eq!(log(&shared, &request(Method::Get, "/api/apps/log", "id=../x")).status, 400);
        let clamped = body_json(&log(&shared, &request(Method::Get, "/api/apps/log", "id=echo&tail=999999")));
        assert_eq!(clamped["tail"], LOG_TAIL_MAX);
    }

    #[test]
    fn apps_page_and_assets_are_embedded() {
        let page = static_asset("/apps").expect("page");
        assert_eq!(page.status, 200);
        let html = String::from_utf8_lossy(&page.body);
        assert!(html.contains("/apps/app.js"));
        assert!(html.contains("第三方应用以系统权限运行"));
        assert!(PAGE_JS.contains("/api/apps/install"));
        assert!(PAGE_JS.contains("X-Slot-Web"));
        assert!(PAGE_JS.contains("/api/apps/uninstall"));
        assert!(PAGE_JS.contains("/api/apps/log"));
        assert_eq!(static_asset("/apps/app.css").unwrap().content_type, "text/css; charset=utf-8");
        assert_eq!(static_asset("/apps/app.js").unwrap().content_type, "application/javascript; charset=utf-8");
        assert_eq!(static_asset("/apps/index.html").unwrap().status, 200);
        assert!(static_asset("/apps/other").is_none());
        assert!(static_asset("/").is_none());
    }

    #[test]
    fn cover_serves_png_only_for_installed_apps_with_cover() {
        let card = tempfile::tempdir().unwrap();
        let shared = test_shared(card.path().to_path_buf());
        // 手工放一个带封面的应用目录。
        let dir = slot_apps::catalog::app_dir(card.path(), "demo");
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(
            dir.join("app.json"),
            r#"{"schema":1,"id":"demo","name":"Demo","version":"1.0.0","entry":{"program":"bin/run"}}"#,
        )
        .unwrap();
        std::fs::write(dir.join("bin/run"), elf_aarch64(false)).unwrap();
        assert_eq!(cover(&shared, &request(Method::Get, "/api/apps/cover", "id=demo")).status, 404);
        let png = b"\x89PNG\r\n\x1a\nrest".to_vec();
        std::fs::write(dir.join("cover.png"), &png).unwrap();
        let response = cover(&shared, &request(Method::Get, "/api/apps/cover", "id=demo"));
        assert_eq!(response.status, 200);
        assert_eq!(response.content_type, "image/png");
        assert_eq!(response.body, png);
        assert_eq!(cover(&shared, &request(Method::Get, "/api/apps/cover", "id=nope")).status, 404);
        assert_eq!(cover(&shared, &request(Method::Get, "/api/apps/cover", "")).status, 400);
    }
}