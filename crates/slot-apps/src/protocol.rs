//! 监督进程 ↔ 应用的会话协议（JSON Lines，v1）。
//!
//! 传输：Unix 域 socket（`/run/linkslot-app/ctl.sock`），监督进程是 server，
//! 应用（或 `slot-app-runtime`）是 client；每条消息一行 JSON，必须带 `"t"`
//! 与 `"v": 1`。未知字段忽略；未知 `t` 返回 [`Parsed::UnknownType`] 记日志
//! 后忽略；`v != 1` 返回 [`Parsed::VersionMismatch`]，由调用方拒绝。
//!
//! 硬约束：收到 `grant` 之前，应用不得打开显示 / 输入 / 音频设备；`ready`
//! 只表示"纯 CPU 准备完成"，监督进程收到后才停止绘制并释放设备。

use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u32 = 1;
pub const MESSAGE_VERSION: u32 = 1;
/// 单条消息（一行）的最大字节数；超过即判非法，防止应用写爆监督进程内存。
pub const MAX_LINE_BYTES: usize = 8 * 1024;

fn default_v() -> u32 {
    MESSAGE_VERSION
}

/// 应用 → 监督进程。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum AppToSupervisor {
    Hello {
        #[serde(default = "default_v")]
        v: u32,
        #[serde(default)]
        protocol: u32,
        #[serde(default)]
        pid: Option<u32>,
    },
    Progress {
        #[serde(default = "default_v")]
        v: u32,
        stage: String,
        #[serde(default)]
        done: Option<u64>,
        #[serde(default)]
        total: Option<u64>,
    },
    Ready {
        #[serde(default = "default_v")]
        v: u32,
    },
    FirstFrame {
        #[serde(default = "default_v")]
        v: u32,
    },
}

/// 监督进程 → 应用。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum SupervisorToApp {
    Grant {
        #[serde(default = "default_v")]
        v: u32,
        app_id: String,
        data_dir: String,
        canvas_w: u32,
        canvas_h: u32,
    },
    Exit {
        #[serde(default = "default_v")]
        v: u32,
        grace_ms: u64,
    },
    Reject {
        #[serde(default = "default_v")]
        v: u32,
        reason: String,
    },
}

/// 解析结果：正常消息、未知类型（忽略）、协议版本过新。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Parsed<T> {
    Message(T),
    UnknownType(String),
    VersionMismatch(u32),
}

fn parse_line<T: for<'de> Deserialize<'de>>(line: &str) -> Result<Parsed<T>, String> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Err("空行不是合法消息".into());
    }
    if trimmed.len() > MAX_LINE_BYTES {
        return Err(format!("协议消息超过 {MAX_LINE_BYTES} 字节限制"));
    }
    let value: serde_json::Value =
        serde_json::from_str(trimmed).map_err(|e| format!("协议消息不是有效的 JSON：{e}"))?;
    let Some(object) = value.as_object() else {
        return Err("协议消息必须是 JSON 对象".into());
    };
    let Some(kind) = object.get("t").and_then(|v| v.as_str()).map(str::to_string) else {
        return Err("协议消息缺少 t 字段".into());
    };
    let version = object.get("v").and_then(|v| v.as_u64()).unwrap_or(0);
    if version > MESSAGE_VERSION as u64 {
        return Ok(Parsed::VersionMismatch(version as u32));
    }
    if version != MESSAGE_VERSION as u64 {
        return Err(format!("协议消息版本无效：{version}（应为 {MESSAGE_VERSION}）"));
    }
    // 已知类型才反序列化；未知类型保留 `t` 供调用方记日志后忽略。
    let known = matches!(
        kind.as_str(),
        "hello" | "progress" | "ready" | "first_frame" | "grant" | "exit" | "reject"
    );
    if !known {
        return Ok(Parsed::UnknownType(kind));
    }
    let message = serde_json::from_value::<T>(value)
        .map_err(|e| format!("协议消息 {kind} 字段错误：{e}"))?;
    Ok(Parsed::Message(message))
}

pub fn parse_app_line(line: &str) -> Result<Parsed<AppToSupervisor>, String> {
    parse_line(line)
}

pub fn parse_supervisor_line(line: &str) -> Result<Parsed<SupervisorToApp>, String> {
    parse_line(line)
}

/// 编码为一行（带结尾换行符），直接写入 socket。
pub fn encode_line<T: Serialize>(message: &T) -> String {
    let mut text = serde_json::to_string(message).unwrap_or_else(|_| "{}".to_string());
    text.push('\n');
    text
}

impl AppToSupervisor {
    /// `hello` 的协议版本是否受支持。
    pub fn protocol_supported(&self) -> bool {
        match self {
            AppToSupervisor::Hello { protocol, .. } => *protocol == PROTOCOL_VERSION,
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_app_messages() {
        let hello = AppToSupervisor::Hello {
            v: 1,
            protocol: 1,
            pid: Some(42),
        };
        let line = encode_line(&hello);
        assert!(line.ends_with('\n'));
        assert_eq!(parse_app_line(&line).unwrap(), Parsed::Message(hello));

        let ready = AppToSupervisor::Ready { v: 1 };
        assert_eq!(
            parse_app_line(&encode_line(&ready)).unwrap(),
            Parsed::Message(ready)
        );

        let progress = AppToSupervisor::Progress {
            v: 1,
            stage: "resources".into(),
            done: Some(67),
            total: Some(108),
        };
        assert_eq!(
            parse_app_line(&encode_line(&progress)).unwrap(),
            Parsed::Message(progress)
        );
    }

    #[test]
    fn accepts_handwritten_json_and_ignores_extra_fields() {
        let parsed = parse_app_line(r#"{"t":"first_frame","v":1,"extra":true}"#).unwrap();
        assert_eq!(
            parsed,
            Parsed::Message(AppToSupervisor::FirstFrame { v: 1 })
        );
        // 字段顺序无关。
        let parsed = parse_app_line(r#"{"v":1,"t":"hello","protocol":1}"#).unwrap();
        assert!(matches!(parsed, Parsed::Message(AppToSupervisor::Hello { .. })));
    }

    #[test]
    fn unknown_type_is_reported_separately() {
        assert_eq!(
            parse_app_line(r#"{"t":"heartbeat","v":1}"#).unwrap(),
            Parsed::UnknownType("heartbeat".into())
        );
        assert_eq!(
            parse_supervisor_line(r#"{"t":"ping","v":1}"#).unwrap(),
            Parsed::UnknownType("ping".into())
        );
    }

    #[test]
    fn version_mismatch_and_malformed_lines() {
        assert_eq!(
            parse_app_line(r#"{"t":"hello","v":2,"protocol":2}"#).unwrap(),
            Parsed::VersionMismatch(2)
        );
        assert!(parse_app_line(r#"{"t":"hello","v":0}"#).is_err());
        assert!(parse_app_line("not json").is_err());
        assert!(parse_app_line("[1,2]").is_err());
        assert!(parse_app_line("").is_err());
        assert!(parse_app_line(r#"{"v":1}"#).is_err());
        let huge = format!(r#"{{"t":"progress","v":1,"stage":"{}"}}"#, "x".repeat(MAX_LINE_BYTES));
        assert!(parse_app_line(&huge).is_err());
    }

    #[test]
    fn protocol_version_is_checked() {
        let ok = AppToSupervisor::Hello { v: 1, protocol: 1, pid: None };
        assert!(ok.protocol_supported());
        let bad = AppToSupervisor::Hello { v: 1, protocol: 2, pid: None };
        assert!(!bad.protocol_supported());
    }

    #[test]
    fn supervisor_messages_round_trip() {
        let grant = SupervisorToApp::Grant {
            v: 1,
            app_id: "demo".into(),
            data_dir: "/x/apps-data/demo".into(),
            canvas_w: 720,
            canvas_h: 480,
        };
        assert_eq!(
            parse_supervisor_line(&encode_line(&grant)).unwrap(),
            Parsed::Message(grant)
        );
        let exit = SupervisorToApp::Exit { v: 1, grace_ms: 2000 };
        assert_eq!(
            parse_supervisor_line(&encode_line(&exit)).unwrap(),
            Parsed::Message(exit)
        );
    }
}