//! Web API endpoints for linkOS LED scene & profile control.
//!
//! - `GET  /api/led`         -> returns config, defaults, and live runtime snapshot
//! - `POST /api/led`         -> validates & saves full `LedConfig`, triggers live reload
//! - `POST /api/led/mode`    -> quick-switches `active_profile_id`, triggers live reload
//! - `POST /api/led/preview` -> previews custom LED states on device for N seconds


use serde_json::json;

use crate::led::{self, LedConfig, PreviewRequest};
use crate::web::http::{self, Request, Response};
use crate::web::Shared;

fn unavailable() -> Response {
    Response::error(
        409,
        "当前系统未检测到可用的 sysfs 指示灯接口：指示灯按默认关闭接管生效",
    )
}

pub fn info(shared: &Shared, _request: &Request) -> Response {
    let config = led::effective_config(&shared.root);
    let runtime = shared
        .led_runtime
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    Response::json(
        200,
        json!({
            "available": led::led_available(),
            "config": config,
            "defaults": LedConfig::default(),
            "runtime": runtime,
        }),
    )
}

pub fn save(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        super::api::guard_write(shared, request)?;
        if !led::led_available() {
            return Err(unavailable());
        }
        let value = http::json_body(request)
            .map_err(|error| Response::error(error.status, error.message))?;
        let cfg: LedConfig = serde_json::from_value(value)
            .map_err(|error| Response::error(400, format!("LED 配置格式无效：{error}")))?;
        let saved = led::write_config(&shared.root, &cfg)
            .map_err(|error| Response::error(500, error))?;
        shared
            .bump_led_generation()
            .map_err(|error| Response::error(503, format!("通知 LED 重载失败：{error}")))?;
        Ok(Response::json(
            200,
            json!({
                "ok": true,
                "config": saved,
            }),
        ))
    })();
    handled.unwrap_or_else(|r| r)
}

pub fn switch_mode(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        super::api::guard_write(shared, request)?;
        if !led::led_available() {
            return Err(unavailable());
        }
        let value = http::json_body(request)
            .map_err(|error| Response::error(error.status, error.message))?;
        let profile_id = value
            .get("profile_id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Response::error(400, "缺少 profile_id"))?;
        let mut cfg = led::read_config(&shared.root);
        if !cfg.profiles.iter().any(|p| p.id == profile_id) {
            return Err(Response::error(404, "指定的 LED 模式不存在"));
        }
        cfg.active_profile_id = profile_id.to_string();
        let saved = led::write_config(&shared.root, &cfg)
            .map_err(|error| Response::error(500, error))?;
        shared
            .bump_led_generation()
            .map_err(|error| Response::error(503, format!("通知 LED 重载失败：{error}")))?;
        Ok(Response::json(
            200,
            json!({
                "ok": true,
                "active_profile_id": saved.active_profile_id,
                "config": saved,
            }),
        ))
    })();
    handled.unwrap_or_else(|r| r)
}

pub fn preview(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        super::api::guard_write(shared, request)?;
        if !led::led_available() {
            return Err(unavailable());
        }
        let value = http::json_body(request)
            .map_err(|error| Response::error(error.status, error.message))?;
        let req: PreviewRequest = serde_json::from_value(value)
            .map_err(|error| Response::error(400, format!("预览参数无效：{error}")))?;
        shared
            .submit_led_preview(req)
            .map_err(|error| Response::error(503, format!("提交 LED 预览失败：{error}")))?;
        Ok(Response::json(200, json!({ "ok": true })))
    })();
    handled.unwrap_or_else(|r| r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::test_support::{json_request, request, test_shared, with_slot_header};

    #[test]
    fn led_endpoints_follow_sysfs_led_availability() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let mut custom = LedConfig::default();
        custom.enabled = true;
        custom.active_profile_id = "night".to_string();
        let saved = led::write_config(&root, &custom).unwrap();
        let config_path = root.join(led::FILE_REL);
        let persisted = std::fs::read(&config_path).unwrap();
        let shared = test_shared(root.clone());

        let info = super::info(&shared, &request(crate::web::http::Method::Get, "/api/led", ""));
        assert_eq!(info.status, 200);
        let value: serde_json::Value = serde_json::from_slice(&info.body).unwrap();
        let available = led::led_available();
        assert_eq!(value["available"], available);
        assert_eq!(value["defaults"], serde_json::to_value(LedConfig::default()).unwrap());

        if !available {
            assert_eq!(value["config"], serde_json::to_value(LedConfig::default()).unwrap());
            assert_eq!(std::fs::read(&config_path).unwrap(), persisted);

            let save = super::save(
                &shared,
                &with_slot_header(json_request(
                    crate::web::http::Method::Post,
                    "/api/led",
                    serde_json::to_value(&saved).unwrap(),
                )),
            );
            assert_eq!(save.status, 409, "{}", String::from_utf8_lossy(&save.body));
            let switch = super::switch_mode(
                &shared,
                &with_slot_header(json_request(
                    crate::web::http::Method::Post,
                    "/api/led/mode",
                    serde_json::json!({ "profile_id": "daily" }),
                )),
            );
            assert_eq!(switch.status, 409);
            let preview = super::preview(
                &shared,
                &with_slot_header(json_request(
                    crate::web::http::Method::Post,
                    "/api/led/preview",
                    serde_json::json!({}),
                )),
            );
            assert_eq!(preview.status, 409);
            assert!(shared.led_preview.lock().unwrap().is_none());
            assert_eq!(std::fs::read(&config_path).unwrap(), persisted);
        } else {
            assert_eq!(value["config"], serde_json::to_value(&saved).unwrap());
            let bad = super::save(
                &shared,
                &with_slot_header(json_request(
                    crate::web::http::Method::Post,
                    "/api/led",
                    serde_json::json!({ "unexpected": true }),
                )),
            );
            assert_eq!(bad.status, 400);
        }
        assert_eq!(led::read_config(&root), saved);
    }
}
