//! `slot` → `launch.sh` → `linkslot --supervise-app` 的交接文件约定。
//!
//! 与主机模式（`exit 75` + `/run/linkdock.request`）同构：
//!
//! - 退出码 [`EXIT_APP_REQUEST`] = 74；
//! - 请求文件 `<run>/linkslot-app.request`（key=value 行文本，shell 用 `sed` 可读）；
//! - 监督进程状态目录 `<run>/linkslot-app/`（`ctl.sock`、`session.json`）；
//! - 结果文件 `<run>/linkslot-app.result.json`（[`crate::result::SessionResult`]）。
//!
//! `<run>` 默认 `/run`，测试/开发用 `AGS_RUN` 覆盖（与 `linkdock.rs::run_root` 一致）。

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const EXIT_APP_REQUEST: i32 = 74;
pub const REQUEST_SCHEMA: u32 = 1;
/// `launch.sh` 需要导出 `SLOT_APP_HANDOFF=1`，`slot` 才允许发起交接（防止旧启动器把 74 当崩溃）。
pub const HANDOFF_ENV: &str = "SLOT_APP_HANDOFF";

pub const STATE_DIR_NAME: &str = "linkslot-app";
pub const REQUEST_FILE_NAME: &str = "linkslot-app.request";
pub const RESULT_FILE_NAME: &str = "linkslot-app.result.json";
pub const SESSION_FILE_NAME: &str = "session.json";
pub const SOCKET_FILE_NAME: &str = "ctl.sock";

fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|s| !s.trim().is_empty())
}

/// 运行目录的父目录：`AGS_RUN` 或 `/run`。
pub fn run_root() -> PathBuf {
    non_empty(std::env::var("AGS_RUN").ok())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/run"))
}

pub fn state_dir_in(run_root: &Path) -> PathBuf {
    run_root.join(STATE_DIR_NAME)
}

pub fn request_path_in(run_root: &Path) -> PathBuf {
    run_root.join(REQUEST_FILE_NAME)
}

pub fn result_path_in(run_root: &Path) -> PathBuf {
    run_root.join(RESULT_FILE_NAME)
}

pub fn state_dir() -> PathBuf {
    state_dir_in(&run_root())
}

pub fn request_path() -> PathBuf {
    request_path_in(&run_root())
}

pub fn result_path() -> PathBuf {
    result_path_in(&run_root())
}

pub fn socket_path() -> PathBuf {
    state_dir().join(SOCKET_FILE_NAME)
}

pub fn session_path() -> PathBuf {
    state_dir().join(SESSION_FILE_NAME)
}

/// 当前启动器是否声明支持应用卡带交接。
pub fn handoff_enabled() -> bool {
    std::env::var(HANDOFF_ENV).map(|v| v.trim() == "1").unwrap_or(false)
}

/// 发起交接时写入的请求。字段全部为无换行的单行文本。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchRequest {
    pub schema: u32,
    pub app_id: String,
    pub root: String,
    pub request_id: String,
}

impl LaunchRequest {
    pub fn new(app_id: &str, root: &str) -> Self {
        let millis = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        LaunchRequest {
            schema: REQUEST_SCHEMA,
            app_id: app_id.to_string(),
            root: root.to_string(),
            request_id: format!("{}-{}", std::process::id(), millis),
        }
    }

    pub fn render(&self) -> String {
        format!(
            "schema={}\napp={}\nroot={}\nrequest_id={}\n",
            self.schema, self.app_id, self.root, self.request_id
        )
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut schema: Option<u32> = None;
        let mut app_id: Option<String> = None;
        let mut root: Option<String> = None;
        let mut request_id = String::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            match key.trim() {
                "schema" => {
                    schema = Some(
                        value
                            .trim()
                            .parse::<u32>()
                            .map_err(|_| format!("请求文件 schema 非法：{}", value.trim()))?,
                    );
                }
                "app" => app_id = Some(value.trim().to_string()),
                "root" => root = Some(value.trim().to_string()),
                "request_id" => request_id = value.trim().to_string(),
                _ => {}
            }
        }
        let schema = schema.ok_or_else(|| "请求文件缺少 schema".to_string())?;
        if schema != REQUEST_SCHEMA {
            return Err(format!("请求文件 schema 不支持：{schema}"));
        }
        let app_id = app_id
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "请求文件缺少 app".to_string())?;
        crate::manifest::validate_id(&app_id).map_err(|e| format!("请求文件 app 非法：{e}"))?;
        let root = root
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "请求文件缺少 root".to_string())?;
        Ok(LaunchRequest {
            schema,
            app_id,
            root,
            request_id,
        })
    }

    pub fn read(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("读取请求文件失败：{e}"))?;
        Self::parse(&text)
    }

    /// 先写 `<path>.tmp` 再 rename 覆盖（与 `linkdock.rs` 的请求写入同法）。
    pub fn write_atomic(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let tmp = path.with_extension("request.tmp");
        std::fs::write(&tmp, self.render())?;
        match std::fs::rename(&tmp, path) {
            Ok(()) => Ok(()),
            Err(first) => {
                let _ = std::fs::remove_file(path);
                std::fs::rename(&tmp, path).map_err(|second| {
                    let _ = std::fs::remove_file(&tmp);
                    io::Error::new(
                        second.kind(),
                        format!("rename {} failed: {first}; retry: {second}", path.display()),
                    )
                })
            }
        }
    }
}

/// 监督进程写入的当前会话状态，用于陈旧会话清理与 Web/日志观察。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionPhase {
    Launching,
    Running,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionFile {
    #[serde(default = "default_schema")]
    pub schema: u32,
    pub app_id: String,
    #[serde(default)]
    pub pid: Option<u32>,
    /// 应用进程组 id（通常等于 pid）；清理时 `kill(-pgid)`。
    #[serde(default)]
    pub pgid: Option<i32>,
    pub phase: SessionPhase,
}

fn default_schema() -> u32 {
    1
}

impl SessionFile {
    pub fn new(app_id: &str, phase: SessionPhase) -> Self {
        SessionFile {
            schema: 1,
            app_id: app_id.to_string(),
            pid: None,
            pgid: None,
            phase,
        }
    }

    pub fn write(&self, path: &Path) -> io::Result<()> {
        let text = serde_json::to_vec(self)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(path, text)
    }

    pub fn read(path: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(path).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn remove(path: &Path) {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_round_trips_key_value_text() {
        let request = LaunchRequest::new("sanguo", "/mnt/sdcard");
        let text = request.render();
        assert!(text.contains("schema=1\n"));
        assert!(text.contains("app=sanguo\n"));
        assert!(text.contains("root=/mnt/sdcard\n"));
        let parsed = LaunchRequest::parse(&text).unwrap();
        assert_eq!(parsed, request);
    }

    #[test]
    fn request_parse_rejects_missing_or_bad_fields() {
        assert!(LaunchRequest::parse("schema=1\nroot=/x\n").is_err());
        assert!(LaunchRequest::parse("schema=1\napp=../x\nroot=/x\n").is_err());
        assert!(LaunchRequest::parse("schema=2\napp=demo\nroot=/x\n").is_err());
        assert!(LaunchRequest::parse("schema=1\napp=demo\n").is_err());
        // 未知键忽略（向前兼容）。
        let ok = LaunchRequest::parse("schema=1\napp=demo\nroot=/x\nfuture=1\n").unwrap();
        assert_eq!(ok.app_id, "demo");
    }

    #[test]
    fn request_write_atomic_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("linkslot-app.request");
        let first = LaunchRequest::new("demo", "/mnt/sdcard");
        first.write_atomic(&path).unwrap();
        let second = LaunchRequest::new("other", "/mnt/sdcard");
        second.write_atomic(&path).unwrap();
        assert_eq!(LaunchRequest::read(&path).unwrap(), second);
        assert!(!path.with_extension("request.tmp").exists());
    }

    #[test]
    fn session_file_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.json");
        let mut session = SessionFile::new("demo", SessionPhase::Launching);
        session.pid = Some(1234);
        session.pgid = Some(1234);
        session.write(&path).unwrap();
        let read = SessionFile::read(&path).unwrap();
        assert_eq!(read.app_id, "demo");
        assert_eq!(read.phase, SessionPhase::Launching);
        assert_eq!(read.pgid, Some(1234));
        SessionFile::remove(&path);
        assert!(SessionFile::read(&path).is_none());
    }
}