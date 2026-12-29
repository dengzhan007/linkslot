//! 一次应用会话的退出结果（`/run/linkslot-app.result.json`）。
//!
//! 监督进程在回收完应用进程组后写盘并退出；重新拉起的 `slot` 读到它，
//! 据此在「应用」货架播放弹卡归位动画与轻提示，然后删除文件。

use std::path::Path;

use serde::{Deserialize, Serialize};

pub const RESULT_SCHEMA: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExitReason {
    /// 应用自行退出，退出码 0。
    Normal,
    /// 长按 M 强弹，或弹出卡带宽限内未退出被强制回收。
    Forced,
    /// 非零退出码 / 被信号杀死。
    Crashed,
    /// 首帧前超过启动预算。
    LaunchTimeout,
    /// 首帧前进程退出（或启动前置校验失败）。
    LaunchFailed,
}

impl ExitReason {
    pub fn as_str(self) -> &'static str {
        match self {
            ExitReason::Normal => "normal",
            ExitReason::Forced => "forced",
            ExitReason::Crashed => "crashed",
            ExitReason::LaunchTimeout => "launch_timeout",
            ExitReason::LaunchFailed => "launch_failed",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text.trim() {
            "normal" => Some(ExitReason::Normal),
            "forced" => Some(ExitReason::Forced),
            "crashed" => Some(ExitReason::Crashed),
            "launch_timeout" => Some(ExitReason::LaunchTimeout),
            "launch_failed" => Some(ExitReason::LaunchFailed),
            _ => None,
        }
    }

    /// 回架轻提示的 i18n key；`{name}` 由界面替换成应用显示名。
    pub fn toast_key(self) -> &'static str {
        match self {
            ExitReason::Normal => "device.app.toast.ejected",
            ExitReason::Forced => "device.app.toast.forced",
            ExitReason::Crashed => "device.app.toast.crashed",
            ExitReason::LaunchTimeout => "device.app.toast.launch_timeout",
            ExitReason::LaunchFailed => "device.app.toast.launch_failed",
        }
    }

    /// 非正常结束：回架提示用琥珀色。
    pub fn abnormal(self) -> bool {
        !matches!(self, ExitReason::Normal)
    }
}

/// 由子进程退出状态归类（只用于已进入 Running 或首帧前直接退出的场景）。
pub fn classify_exit(code: Option<i32>, signal: Option<i32>) -> ExitReason {
    if code == Some(0) && signal.is_none() {
        ExitReason::Normal
    } else {
        ExitReason::Crashed
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionResult {
    #[serde(default = "default_schema")]
    pub schema: u32,
    pub app_id: String,
    pub reason: ExitReason,
    #[serde(default)]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub signal: Option<i32>,
    /// 从 spawn 到 `first_frame` 的毫秒数；首帧前结束为 `None`。
    #[serde(default)]
    pub first_frame_ms: Option<u64>,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub finished_at: u64,
    #[serde(default)]
    pub detail: String,
}

fn default_schema() -> u32 {
    RESULT_SCHEMA
}

impl SessionResult {
    pub fn new(app_id: &str, reason: ExitReason) -> Self {
        SessionResult {
            schema: RESULT_SCHEMA,
            app_id: app_id.to_string(),
            reason,
            exit_code: None,
            signal: None,
            first_frame_ms: None,
            duration_ms: 0,
            finished_at: 0,
            detail: String::new(),
        }
    }

    /// 原子写：先写 `<path>.tmp` 再 rename 覆盖目标。
    pub fn write_atomic(&self, path: &Path) -> std::io::Result<()> {
        let text = serde_json::to_vec(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, &text)?;
        match std::fs::rename(&tmp, path) {
            Ok(()) => Ok(()),
            Err(first) => {
                let _ = std::fs::remove_file(path);
                std::fs::rename(&tmp, path).map_err(|second| {
                    let _ = std::fs::remove_file(&tmp);
                    std::io::Error::new(
                        second.kind(),
                        format!("rename {} failed: {first}; retry: {second}", path.display()),
                    )
                })
            }
        }
    }

    pub fn read(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("读取 result 失败：{e}"))?;
        let result: SessionResult =
            serde_json::from_str(&text).map_err(|e| format!("result 不是有效的 JSON：{e}"))?;
        if result.schema != RESULT_SCHEMA {
            return Err(format!("result schema 不支持：{}", result.schema));
        }
        if result.app_id.trim().is_empty() {
            return Err("result 缺少 app_id".into());
        }
        Ok(result)
    }

    /// 读取并删除（`slot` 启动时消费一次）。文件不存在或损坏都返回 `None`，
    /// 损坏的文件也会被顺手清掉，避免每次开机重复报错。
    pub fn take(path: &Path) -> Option<Self> {
        if !path.exists() {
            return None;
        }
        let parsed = Self::read(path);
        let _ = std::fs::remove_file(path);
        match parsed {
            Ok(result) => Some(result),
            Err(error) => {
                eprintln!("slot: app result: {error}");
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reason_mapping_is_stable() {
        for reason in [
            ExitReason::Normal,
            ExitReason::Forced,
            ExitReason::Crashed,
            ExitReason::LaunchTimeout,
            ExitReason::LaunchFailed,
        ] {
            assert_eq!(ExitReason::parse(reason.as_str()), Some(reason));
            assert!(reason.toast_key().starts_with(concat!("device", ".app.toast.")));
        }
        assert_eq!(ExitReason::parse("nope"), None);
        assert!(!ExitReason::Normal.abnormal());
        assert!(ExitReason::Forced.abnormal());
        assert!(ExitReason::LaunchFailed.abnormal());
    }

    #[test]
    fn classify_exit_only_normal_on_zero_code() {
        assert_eq!(classify_exit(Some(0), None), ExitReason::Normal);
        assert_eq!(classify_exit(Some(1), None), ExitReason::Crashed);
        assert_eq!(classify_exit(None, Some(9)), ExitReason::Crashed);
        assert_eq!(classify_exit(Some(0), Some(9)), ExitReason::Crashed);
        assert_eq!(classify_exit(None, None), ExitReason::Crashed);
    }

    #[test]
    fn write_read_take_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("linkslot-app.result.json");
        let mut result = SessionResult::new("demo", ExitReason::Forced);
        result.exit_code = None;
        result.signal = Some(9);
        result.first_frame_ms = Some(812);
        result.duration_ms = 4200;
        result.finished_at = 1_700_000_000;
        result.write_atomic(&path).unwrap();
        assert_eq!(SessionResult::read(&path).unwrap(), result);
        // 覆盖写也要成功（Windows 上 rename 覆盖已存在文件会失败）。
        result.reason = ExitReason::Normal;
        result.write_atomic(&path).unwrap();
        let taken = SessionResult::take(&path).unwrap();
        assert_eq!(taken.reason, ExitReason::Normal);
        assert!(!path.exists());
        assert!(SessionResult::take(&path).is_none());
    }

    #[test]
    fn corrupt_result_is_dropped_by_take() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("result.json");
        std::fs::write(&path, b"{broken").unwrap();
        assert!(SessionResult::take(&path).is_none());
        assert!(!path.exists());
    }
}