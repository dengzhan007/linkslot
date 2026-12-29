//! PaperPlane system update API.
//!
//! OTA policy (linkSlot OS 1.5.2+): PaperPlane's signed `.update` files remain the
//! **internal L1 transport**, but they must never be installed straight from an
//! HTTP request. The Web UI only *stages* a package via `/api/upgrade`; the actual
//! `ppupdate install` runs from the handheld-side confirmation flow
//! (`slot_card_ops::os_upgrade`) after physical button input on the device.
//! The legacy PaperPlane online download / direct install endpoints below stay
//! registered only so callers get an explicit `409` instead of a silent 404, and
//! they never spawn `ppupdate`.

use serde_json::json;

use crate::web::http::{Request, Response};
use crate::web::Shared;
use slot_card_ops::system_update as su;

const WEB_DIRECT_UPDATE_MESSAGE: &str = "为避免误刷系统，网页端不再直接下载或安装 PaperPlane 系统更新。请在「设置 → 维护 → 上传系统更新」上传 linkSlot OS 升级包，并在掌机端「M → 系统 → 维护与更新 → 安装更新」确认安装。";

fn web_direct_update_disabled() -> Response {
    Response::json(
        409,
        json!({
            "ok": false,
            "code": "system_update_web_disabled",
            "error": WEB_DIRECT_UPDATE_MESSAGE,
        }),
    )
}

pub(super) fn info(shared: &Shared) -> Response {
    let signed_baseline = slot_device::paperplane::is_linkslot_os();
    Response::json(
        200,
        json!({
            "available": su::available(),
            "signed_baseline": signed_baseline,
            "linkslot_os": signed_baseline,
            "offline_only": true,
            "platform": slot_device::paperplane::platform_name(),
            "update_dir": su::UPDATE_DIR,
            "upgrade": crate::upgrade::status_value(&shared.root),
        }),
    )
}

pub(super) fn check(_shared: &Shared) -> Response {
    // Reading GAMES/Update locally is harmless, but the Web page does not call
    // this endpoint; keep it closed so no Web route drives PaperPlane's updater
    // outside the upload -> handheld-confirm pipeline.
    web_direct_update_disabled()
}

pub(super) fn download(_shared: &Shared, _request: &Request) -> Response {
    // Downloading PaperPlane's official update from the Internet would fetch a
    // package signed by PaperPlane's keys (not trusted on our signed baseline),
    // or re-introduce the official menu. Always reject.
    web_direct_update_disabled()
}

pub(super) fn install(_shared: &Shared, _request: &Request) -> Response {
    // Critical: never call su::install here. Even with X-Slot-Web: 1 this is an
    // unauthenticated local-network HTTP request; running `ppupdate install`
    // straight from it would flash an A/B slot without physical confirmation.
    web_direct_update_disabled()
}

#[cfg(test)]
mod tests {
    use crate::web::http::Method;
    use crate::web::test_support::{
        body_json, request, test_shared, with_slot_header,
    };

    struct EnvGuard {
        key: &'static str,
        prev: Option<std::ffi::OsString>,
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            unsafe {
                match self.prev.take() {
                    Some(value) => std::env::set_var(self.key, value),
                    None => std::env::remove_var(self.key),
                }
            }
        }
    }

    #[test]
    fn web_system_update_routes_never_spawn_ppupdate() {
        // Serialize the env mutation among ourselves via a static lock.
        static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("Update")).unwrap();
        let marker = root.join("ppupdate-was-called.marker");
        let fake_bin = root.join("fake-ppupdate.sh");
        std::fs::write(
            &fake_bin,
            format!("#!/bin/sh\ntouch '{}'\necho ready\nexit 0\n", marker.display()),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&fake_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let prev = std::env::var_os("PP_PPUPDATE");
        unsafe { std::env::set_var("PP_PPUPDATE", &fake_bin) };
        let _guard = EnvGuard {
            key: "PP_PPUPDATE",
            prev,
        };

        let shared = test_shared(root.to_path_buf());
        let update_file = root.join("Update/paperplane-rg34xx-0.2.0.update");
        std::fs::write(&update_file, b"fake").unwrap();

        // Authenticated header present: still hard 409 for all three mutating endpoints.
        for (path, body) in [
            ("/api/system-update/check", ""),
            ("/api/system-update/download", "{\"channel\":\"stable\"}"),
            (
                "/api/system-update/install",
                "{\"path\":\"Update/paperplane-rg34xx-0.2.0.update\"}",
            ),
        ] {
            let mut req = with_slot_header(request(Method::Post, path, ""));
            req.body = body.as_bytes().to_vec();
            let response = crate::web::route(&shared, &req);
            assert_eq!(response.status, 409, "{path}: {}", String::from_utf8_lossy(&response.body));
            let json = body_json(&response);
            assert_eq!(json["ok"], false);
            assert_eq!(json["code"], "system_update_web_disabled");
            assert!(!marker.exists(), "ppupdate ran from {path}!");
        }

        // Without X-Slot-Web header the write guard rejects with 403 even earlier.
        for path in [
            "/api/system-update/check",
            "/api/system-update/download",
            "/api/system-update/install",
        ] {
            let req = request(Method::Post, path, "");
            let response = crate::web::route(&shared, &req);
            assert_eq!(response.status, 403, "{path}");
        }

        // GET info never runs ppupdate either and exposes the baseline flag + upgrade status.
        let info = body_json(&crate::web::route(
            &shared,
            &request(Method::Get, "/api/system-update", ""),
        ));
        assert_eq!(info["offline_only"], true);
        assert!(info["upgrade"]["state"].is_string());
        assert!(info["signed_baseline"].is_boolean());
        assert!(!marker.exists(), "ppupdate ran from info!");

        // The mod bridge whitelist in app.js must not grant capabilities for upgrade routes.
        let app_js = include_str!("static/app.js");
        let start = app_js.find("function modCapabilityFor(").unwrap();
        let end = app_js[start..].find("\n  function ").map(|i| start + i).unwrap_or(app_js.len());
        let bridge_fn = &app_js[start..end];
        assert!(!bridge_fn.contains("system-update"));
        assert!(!bridge_fn.contains("/api/upgrade"));
    }
}
