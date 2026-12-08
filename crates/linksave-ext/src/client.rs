//! Client for the `linksave` binary: the NDJSON batch API and `resolve`.
//!
//! LinkSaveExt never speaks WebDAV itself. Save traffic goes through
//! `linksave remote batch`; unit identity comes from `linksave resolve`.

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};

use crate::error::{ErrorKind, LinkError, Result};
use crate::Target;

/// Where the LinkSave binary lives on this card / host.
pub struct Client {
    bin: PathBuf,
    root: PathBuf,
    config: Option<PathBuf>,
}

/// One `remote batch` reply.
#[derive(Clone, Debug, Default)]
pub struct Entry {
    pub ok: bool,
    pub missing: bool,
    pub body: Option<Vec<u8>>,
    pub error: Option<String>,
    pub detail: Option<String>,
    /// The raw reply, for operation-specific fields (`deleted`, `outcome`,
    /// `entries`, `entry`).
    pub raw: Value,
}

impl Entry {
    /// Human readable "error" or "detail" for warnings.
    pub fn message(&self) -> String {
        if self.ok {
            return String::new();
        }
        match (&self.detail, &self.error) {
            (Some(detail), Some(error)) => format!("{error}：{detail}"),
            (Some(detail), None) => detail.clone(),
            (None, Some(error)) => error.clone(),
            (None, None) => "未知错误".to_string(),
        }
    }
}

impl Client {
    /// Locate the binary: `LINKSAVE_CLI`, then the card layout, then `PATH`.
    pub fn locate(root: &Path, config: Option<&Path>) -> Result<Client> {
        let bin = std::env::var_os("LINKSAVE_CLI")
            .map(PathBuf::from)
            .filter(|path| path.is_file())
            .or_else(|| {
                ["linksave", "linkslot_sync"].iter().find_map(|name| {
                    let candidate = root.join("System/linkSlot/bin").join(name);
                    candidate.is_file().then_some(candidate)
                })
            })
            .or_else(|| {
                std::env::var_os("PATH").and_then(|path| {
                    std::env::split_paths(&path)
                        .map(|dir| dir.join("linksave"))
                        .find(|candidate| candidate.is_file())
                })
            })
            .ok_or_else(|| {
                LinkError::new(
                    ErrorKind::Config,
                    "找不到 linksave 二进制（LINKSAVE_CLI / System/linkSlot/bin/linksave）",
                )
            })?;
        Ok(Client {
            bin,
            root: root.to_path_buf(),
            config: config.map(Path::to_path_buf),
        })
    }

    /// Explicit binary, for tests.
    pub fn with_bin(bin: impl Into<PathBuf>, root: impl Into<PathBuf>) -> Client {
        Client {
            bin: bin.into(),
            root: root.into(),
            config: None,
        }
    }

    pub fn bin(&self) -> &Path {
        &self.bin
    }

    fn fill(&self, command: &mut Command, args: &[OsString]) {
        for arg in args {
            command.arg(arg);
        }
        if let Some(config) = &self.config {
            command.arg("--config").arg(config);
        }
    }

    /// Spawn the engine. A FAT32 card cannot carry an executable bit, so the
    /// direct spawn fails there; retry through the aarch64 dynamic loader.
    fn spawn(&self, args: &[OsString]) -> std::io::Result<std::process::Child> {
        let mut direct = Command::new(&self.bin);
        self.fill(&mut direct, args);
        direct
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        match direct.spawn() {
            Ok(child) => Ok(child),
            Err(first) => {
                #[cfg(all(unix, target_arch = "aarch64"))]
                {
                    let mut loader = Command::new("/lib/ld-linux-aarch64.so.1");
                    loader.arg(&self.bin);
                    self.fill(&mut loader, args);
                    loader
                        .stdin(Stdio::piped())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::piped());
                    if let Ok(child) = loader.spawn() {
                        return Ok(child);
                    }
                }
                Err(first)
            }
        }
    }

    /// Run the engine to completion with no stdin (`resolve`, `config show`).
    fn run(&self, args: &[OsString]) -> Result<std::process::Output> {
        let mut child = self.spawn(args).map_err(|err| {
            LinkError::new(
                ErrorKind::Fs,
                format!("无法启动 {}：{err}", self.bin.display()),
            )
        })?;
        drop(child.stdin.take());
        child.wait_with_output().map_err(|err| {
            LinkError::new(
                ErrorKind::Fs,
                format!("等待 {} 失败：{err}", self.bin.display()),
            )
        })
    }

    /// Resolve one unit through `linksave resolve --json`.
    pub fn resolve(
        &self,
        platform: &str,
        emulator: &str,
        game: &str,
        rom: Option<&Path>,
    ) -> Result<Target> {
        let mut args: Vec<OsString> = vec![
            "resolve".into(),
            "--platform".into(),
            platform.into(),
            "--emulator".into(),
            emulator.into(),
            "--game".into(),
            game.into(),
            "--root".into(),
            self.root.clone().into_os_string(),
            "--json".into(),
        ];
        if let Some(rom) = rom {
            args.push("--rom".into());
            args.push(rom.into());
        }
        let output = self.run(&args)?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let result = stdout
            .lines()
            .rev()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .find(|value| value["event"] == "result")
            .ok_or_else(|| {
                LinkError::new(
                    ErrorKind::Server,
                    format!(
                        "linksave resolve 没有返回结果（退出码 {:?}）：{}",
                        output.status.code(),
                        String::from_utf8_lossy(&output.stderr).trim()
                    ),
                )
            })?;
        if result["ok"] != true {
            return Err(LinkError::new(
                ErrorKind::Config,
                result["detail"]
                    .as_str()
                    .unwrap_or("resolve 失败")
                    .to_string(),
            ));
        }
        let data = &result["data"];
        let text = |value: &Value, key: &str| -> Result<String> {
            value[key]
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| LinkError::new(ErrorKind::Server, format!("resolve 缺少 {key}")))
        };
        Ok(Target {
            platform: text(&data["unit"], "platform")?,
            emulator: text(&data["unit"], "emulator")?,
            game: text(&data["unit"], "game")?,
            rom_sha256: text(&data["unit"], "rom_sha256")?,
            state_dir: PathBuf::from(text(&data["local"], "state_dir")?),
            game_dir: text(&data["remote"], "game_dir")?,
            device_id: text(data, "device_id")?,
        })
    }

    /// Read the configuration through `linksave config show --json`.
    pub fn config_show(&self) -> Result<crate::config::Config> {
        let args: Vec<OsString> = vec![
            "config".into(),
            "show".into(),
            "--root".into(),
            self.root.clone().into_os_string(),
            "--json".into(),
        ];
        let output = self.run(&args)?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let result = stdout
            .lines()
            .rev()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .find(|value| value["event"] == "result")
            .ok_or_else(|| {
                LinkError::new(
                    ErrorKind::Server,
                    format!(
                        "linksave config show 没有返回结果（退出码 {:?}）",
                        output.status.code()
                    ),
                )
            })?;
        crate::config::Config::from_show(&result["data"])
    }

    /// Run one NDJSON batch. Replies are returned in request order.
    pub fn call(&self, ops: &[Value]) -> Result<Vec<Entry>> {
        let args: Vec<OsString> = vec![
            "remote".into(),
            "batch".into(),
            "--root".into(),
            self.root.clone().into_os_string(),
        ];
        let mut child = self.spawn(&args).map_err(|err| {
            LinkError::new(
                ErrorKind::Fs,
                format!("无法启动 {}：{err}", self.bin.display()),
            )
        })?;
        {
            let stdin = child
                .stdin
                .as_mut()
                .ok_or_else(|| LinkError::new(ErrorKind::Fs, "remote batch 的 stdin 不可用"))?;
            for op in ops {
                writeln!(stdin, "{op}").map_err(|err| {
                    LinkError::new(ErrorKind::Fs, format!("写入 batch 失败：{err}"))
                })?;
            }
        }
        drop(child.stdin.take());
        let output = child.wait_with_output().map_err(|err| {
            LinkError::new(ErrorKind::Fs, format!("等待 remote batch 失败：{err}"))
        })?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut entries = Vec::with_capacity(ops.len());
        for line in stdout.lines().filter(|line| !line.trim().is_empty()) {
            let value: Value = serde_json::from_str(line).map_err(|err| {
                LinkError::new(
                    ErrorKind::Server,
                    format!("remote batch 返回了非 JSON 行：{line:?}（{err}）"),
                )
            })?;
            let body = value["body"]
                .as_str()
                .map(|text| {
                    STANDARD.decode(text).map_err(|err| {
                        LinkError::new(
                            ErrorKind::Server,
                            format!("remote batch 的 body 不是合法 base64：{err}"),
                        )
                    })
                })
                .transpose()?;
            entries.push(Entry {
                ok: value["ok"] == true,
                missing: value["missing"] == true,
                body,
                error: value["error"].as_str().map(str::to_string),
                detail: value["detail"].as_str().map(str::to_string),
                raw: value,
            });
        }
        if entries.len() != ops.len() {
            return Err(LinkError::new(
                ErrorKind::Server,
                format!(
                    "remote batch 返回 {} 条结果，期望 {} 条（退出码 {:?}）：{}",
                    entries.len(),
                    ops.len(),
                    output.status.code(),
                    String::from_utf8_lossy(&output.stderr).trim()
                ),
            ));
        }
        Ok(entries)
    }

    /// Run a single operation against one storage (default: the active one).
    pub fn call_one(&self, mut op: Value, storage: Option<&str>) -> Result<Entry> {
        if let Some(storage) = storage.filter(|storage| !storage.trim().is_empty()) {
            if let Value::Object(map) = &mut op {
                map.insert("storage".to_string(), json!(storage));
            }
        }
        let mut entries = self.call(&[op])?;
        Ok(entries.remove(0))
    }

    /// One `get`; `None` means "the file does not exist".
    pub fn get(&self, path: &str) -> Result<Option<Vec<u8>>> {
        let entries = self.call(&[get_op(path)])?;
        let entry = &entries[0];
        if !entry.ok {
            return Err(LinkError::new(
                ErrorKind::Server,
                format!("读取 {path} 失败：{}", entry.message()),
            ));
        }
        Ok(if entry.missing {
            None
        } else {
            entry.body.clone()
        })
    }

    /// One `put`.
    pub fn put(&self, path: &str, bytes: &[u8]) -> Result<()> {
        let entries = self.call(&[put_op(path, bytes)])?;
        let entry = &entries[0];
        if !entry.ok {
            return Err(LinkError::new(
                ErrorKind::Server,
                format!("写入 {path} 失败：{}", entry.message()),
            ));
        }
        Ok(())
    }
}

pub fn get_op(path: &str) -> Value {
    json!({"op": "get", "path": path})
}

pub fn put_op(path: &str, bytes: &[u8]) -> Value {
    json!({"op": "put", "path": path, "body": STANDARD.encode(bytes)})
}

pub fn mkdir_op(path: &str) -> Value {
    json!({"op": "mkdir", "path": path})
}

pub fn list_op(path: &str) -> Value {
    json!({"op": "list", "path": path})
}

pub fn stat_op(path: &str) -> Value {
    json!({"op": "stat", "path": path})
}

pub fn delete_op(path: &str) -> Value {
    json!({"op": "delete", "path": path})
}

pub fn move_op(from: &str, to: &str) -> Value {
    json!({"op": "move", "from": from, "to": to})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_report_errors_in_a_readable_way() {
        let entry = Entry {
            ok: false,
            error: Some("net".to_string()),
            detail: Some("TCP 失败".to_string()),
            ..Entry::default()
        };
        assert_eq!(entry.message(), "net：TCP 失败");
    }

    #[test]
    fn ops_are_ndjson_objects() {
        assert_eq!(get_op("a/b").to_string(), r#"{"op":"get","path":"a/b"}"#);
        assert_eq!(
            put_op("a/b", b"hi").to_string(),
            format!(
                r#"{{"body":"{}","op":"put","path":"a/b"}}"#,
                STANDARD.encode(b"hi")
            )
        );
    }
}
