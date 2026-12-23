//! Web endpoints for PaperPlane system updates (`ppupdate`, design §4.10).
//!
//! `GET  /api/system-update`            availability and paths
//! `POST /api/system-update/check`      `ppupdate check` (signed file on GAMES)
//! `POST /api/system-update/download`   `ppupdate download --channel stable|beta`
//! `POST /api/system-update/install`    `ppupdate install` for a file in GAMES/Update
//!
//! The app's own zip upgrade stays at `POST /api/upgrade`; these endpoints only
//! exist on PaperPlane images that ship `/usr/sbin/ppupdate`.

use serde_json::json;

use super::http::{Request, Response};
use super::Shared;
use crate::system_update as su;

pub fn info(shared: &Shared) -> Response {
    let _ = shared;
    Response::json(
        200,
        json!({
            "available": su::available(),
            "platform": slot_device::paperplane::platform_name(),
            "ppupdate": su::ppupdate_path().display().to_string(),
            "update_dir": su::UPDATE_DIR,
            "channels": ["stable", "beta"],
        }),
    )
}

pub fn check(shared: &Shared) -> Response {
    match su::check(&shared.root) {
        Ok(su::CheckOutcome::None) => Response::json(200, json!({ "ok": true, "state": "none" })),
        Ok(su::CheckOutcome::Found { version, path }) => Response::json(
            200,
            json!({ "ok": true, "state": "found", "version": version, "path": path }),
        ),
        Ok(su::CheckOutcome::Error(reason)) => Response::json(
            200,
            json!({ "ok": false, "state": "error", "error": reason }),
        ),
        Err(e) => Response::error(500, e),
    }
}

fn channel_from(request: &Request) -> Option<su::Channel> {
    let value: serde_json::Value = if request.body.is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_slice(&request.body).unwrap_or(serde_json::Value::Null)
    };
    let word = value
        .get("channel")
        .and_then(|v| v.as_str())
        .unwrap_or("stable");
    su::Channel::parse(word)
}

pub fn download(shared: &Shared, request: &Request) -> Response {
    let Some(channel) = channel_from(request) else {
        return Response::error(400, "channel 必须是 stable 或 beta");
    };
    match su::download(channel, &shared.root) {
        Ok(su::DownloadOutcome::Done(path)) => Response::json(
            200,
            json!({ "ok": true, "state": "done", "path": path, "channel": channel.as_str() }),
        ),
        Ok(su::DownloadOutcome::Current) => Response::json(
            200,
            json!({ "ok": true, "state": "current", "channel": channel.as_str() }),
        ),
        Ok(su::DownloadOutcome::Error(reason)) => Response::json(
            200,
            json!({ "ok": false, "state": "error", "error": reason, "channel": channel.as_str() }),
        ),
        Err(e) => Response::error(500, e),
    }
}

pub fn install(shared: &Shared, request: &Request) -> Response {
    let value: serde_json::Value = if request.body.is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_slice(&request.body).unwrap_or(serde_json::Value::Null)
    };
    let requested = value.get("path").and_then(|v| v.as_str()).unwrap_or("");
    let path = match su::installable_path(&shared.root, requested) {
        Ok(path) => path,
        Err(e) => return Response::error(400, e),
    };
    match su::install(&path) {
        Ok(su::InstallOutcome::Ready) => Response::json(
            200,
            json!({ "ok": true, "state": "ready", "path": path.display().to_string() }),
        ),
        Ok(su::InstallOutcome::Error(reason)) => Response::json(
            200,
            json!({ "ok": false, "state": "error", "error": reason }),
        ),
        Err(e) => Response::error(500, e),
    }
}
