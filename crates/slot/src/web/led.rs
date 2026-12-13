//! Web API endpoints for linkOS LED scene & profile control.
//!
//! - `GET  /api/led`         -> returns config, defaults, and live runtime snapshot
//! - `POST /api/led`         -> validates & saves full `LedConfig`, triggers live reload
//! - `POST /api/led/mode`    -> quick-switches `active_profile_id`, triggers live reload
//! - `POST /api/led/preview` -> previews custom LED states on device for N seconds

use std::sync::atomic::Ordering;

use serde_json::json;

use crate::led::{self, LedConfig, PreviewRequest};
use crate::web::http::{self, Request, Response};
use crate::web::Shared;

pub fn info(shared: &Shared, _request: &Request) -> Response {
    let config = led::read_config(&shared.root);
    let runtime = shared
        .led_runtime
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    Response::json(
        200,
        json!({
            "available": led::baseos_led_available(),
            "config": config,
            "defaults": LedConfig::default(),
            "runtime": runtime,
        }),
    )
}

pub fn save(shared: &Shared, request: &Request) -> Response {
    let handled = (|| -> Result<Response, Response> {
        super::api::guard_write(shared, request)?;
        let value = http::json_body(request)
            .map_err(|error| Response::error(error.status, error.message))?;
        let cfg: LedConfig = serde_json::from_value(value)
            .map_err(|error| Response::error(400, format!("LED 配置格式无效：{error}")))?;
        let saved = led::write_config(&shared.root, &cfg)
            .map_err(|error| Response::error(500, error))?;
        shared.led_generation.fetch_add(1, Ordering::Release);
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
        shared.led_generation.fetch_add(1, Ordering::Release);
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
        let value = http::json_body(request)
            .map_err(|error| Response::error(error.status, error.message))?;
        let req: PreviewRequest = serde_json::from_value(value)
            .map_err(|error| Response::error(400, format!("预览参数无效：{error}")))?;
        if let Ok(mut slot) = shared.led_preview.lock() {
            *slot = Some(req);
        }
        Ok(Response::json(200, json!({ "ok": true })))
    })();
    handled.unwrap_or_else(|r| r)
}
