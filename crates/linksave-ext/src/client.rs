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

/// Flags every LinkSave call on a linkSlot card needs: the built-in `linkslot`
/// profile (`States/`, `Saves/`, `Games/` and the ring of save states) and the
/// card's private data directory (`linkSlot`, where the config, cache, sync
/// locks and device id live).
///
/// LinkSave 0.0.3 defaults to its neutral `generic` profile and `<root>/linksave`,
/// so omitting these reads the wrong save paths and misses the card's config.
const ENGINE_GLOBAL_ARGS: [&str; 4] = ["--profile", "linkslot", "--data-dir", "linkSlot"];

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
        let client = Client {
            bin,
            root: root.to_path_buf(),
            config: config.map(Path::to_path_buf),
        };
        client.check_engine()?;
        Ok(client)
    }

    /// Refuse an engine from before the LinkSave split with an actionable
    /// message instead of letting it reject `--profile` as an unknown argument.
    ///
    /// A binary that cannot answer `version --json` is not a verdict: the real
    /// call that follows reports its own error.
    fn check_engine(&self) -> Result<()> {
        let args: Vec<OsString> = vec!["version".into(), "--json".into()];
        let Ok(output) = self.run(&args) else {
            return Ok(());
        };
        let text = String::from_utf8_lossy(&output.stdout);
        let Some(value) = text
            .lines()
            .rev()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .next()
        else {
            return Ok(());
        };
        let features: Vec<&str> = value["features"]
            .as_array()
            .map(|items| items.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        if features.is_empty() {
            return Ok(());
        }
        if features.contains(&"profile") && features.contains(&"data-dir") {
            return Ok(());
        }
        Err(LinkError::new(
            ErrorKind::Config,
            format!(
                "同步引擎版本过旧（{}）；本版需要 LinkSave ≥ 0.0.3，请重装整包",
                value["version"].as_str().unwrap_or("未知")
            ),
        ))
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

    /// Root passed to the engine (`--root`); also where local companion-state
    /// locks live.
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn fill(&self, command: &mut Command, args: &[OsString]) {
        // The engine reads argv[1] as the command, so its "generic" flags have to
        // follow the subcommand — the same order the frontend builds in
        // `SyncRequest::argv`.  Putting `--profile` first made every call die
        // with `未知命令 "--profile"`: `post-sync` (playtime + achievements)
        // and `mods test` then failed silently, because their stderr is not
        // kept anywhere.
        for arg in args {
            command.arg(arg);
        }
        command.args(ENGINE_GLOBAL_ARGS);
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

    /// `put` after ensuring the target's full parent directory exists.
    ///
    /// WebDAV requires every collection on the path to exist before a file can
    /// be created. Creating only the platform directory is not enough for
    /// `<platform>/<sha>/achievements.json`: the per-game directory may not
    /// exist yet (for example a game with local unlocks but no cloud save).
    /// The mkdir and put travel in one batch, so they share one engine process
    /// and the mkdir always runs first.
    pub fn put_with_parents(&self, path: &str, bytes: &[u8]) -> Result<()> {
        let ops = write_ops(&[(path.to_string(), bytes.to_vec())]);
        let entries = self.call(&ops)?;
        for entry in entries {
            if !entry.ok {
                return Err(LinkError::new(
                    ErrorKind::Server,
                    format!("写入 {path} 失败：{}", entry.message()),
                ));
            }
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

/// Build a write batch that creates every target's full parent directory
/// first. Relative paths only (the engine rejects anything else); a top-level
/// file such as `achievements.json` has no parent operation. Duplicate parent
/// directories (several files of one platform/game) are created only once.
pub fn write_ops(puts: &[(String, Vec<u8>)]) -> Vec<Value> {
    let mut ops = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for (path, _) in puts {
        if let Some((parent, _)) = path.rsplit_once('/') {
            if !parent.is_empty() && seen.insert(parent.to_string()) {
                ops.push(mkdir_op(parent));
            }
        }
    }
    for (path, bytes) in puts {
        ops.push(put_op(path, bytes));
    }
    ops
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

    #[test]
    fn write_batches_create_each_full_parent_before_any_put() {
        let puts = vec![
            ("achievements.json".to_string(), b"global".to_vec()),
            ("GBA/aaaa/achievements.json".to_string(), b"game-a".to_vec()),
            ("GBA/bbbb/achievements.json".to_string(), b"game-b".to_vec()),
            (
                "GBA/aaaa/achievements.json".to_string(),
                b"game-a-newer".to_vec(),
            ),
        ];
        let ops = write_ops(&puts);
        assert_eq!(ops.len(), 6, "2 parent mkdirs + 4 puts: {ops:?}");
        assert_eq!(
            ops[..2],
            [
                json!({"op": "mkdir", "path": "GBA/aaaa"}),
                json!({"op": "mkdir", "path": "GBA/bbbb"}),
            ],
            "the whole platform/game path must exist, once, before writes"
        );
        assert_eq!(ops[2]["op"], "put");
        assert_eq!(ops[2]["path"], "achievements.json");
        assert_eq!(ops[3]["path"], "GBA/aaaa/achievements.json");
        assert_eq!(ops[4]["path"], "GBA/bbbb/achievements.json");
        assert_eq!(ops[5]["path"], "GBA/aaaa/achievements.json");
        let first_put = ops.iter().position(|op| op["op"] == "put").unwrap();
        assert!(
            ops[..first_put].iter().all(|op| op["op"] == "mkdir"),
            "no file write may run before its parent mkdir"
        );
        assert!(
            ops[..first_put].iter().all(|op| {
                op["op"] != "mkdir"
                    || !op["path"]
                        .as_str()
                        .unwrap()
                        .ends_with("aaaa/achievements.json")
            }),
            "a file path must never be created as a directory"
        );
    }

    #[test]
    fn a_root_level_file_needs_no_parent_mkdir() {
        let ops = write_ops(&[("achievements.json".to_string(), vec![1])]);
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0]["op"], "put");
    }

    /// The engine's defaults are neutral since LinkSave 0.0.3; every call must
    /// name the card's profile and private data directory explicitly.
    #[cfg(unix)]
    #[test]
    fn every_engine_call_names_the_card_profile_and_data_dir() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!(
            "linksave-ext-argv-{}-{}",
            std::process::id(),
            crate::util::unique_suffix()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let args_file = dir.join("args.txt");
        let bin = dir.join("linksave");
        std::fs::write(
            &bin,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\nprintf '%s\\n' '{{\"action\":\"version\",\"protocol\":1,\"version\":\"0.0.3\",\"features\":[\"sync\",\"profile\",\"data-dir\"]}}'\n",
                args_file.display()
            ),
        )
        .expect("write fake engine");
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).expect("chmod");

        let client = Client::with_bin(&bin, &dir);
        let _ = client.config_show();
        let recorded = std::fs::read_to_string(&args_file).unwrap_or_default();
        let recorded: Vec<&str> = recorded.lines().collect();
        // The command must come first: the engine resolves argv[1] as the
        // subcommand and rejects a leading `--profile` outright.
        assert_eq!(recorded.first().copied(), Some("config"), "argv was {recorded:?}");
        assert!(
            recorded.windows(2).any(|pair| pair == ["--profile", "linkslot"]),
            "argv was {recorded:?}"
        );
        assert!(
            recorded
                .windows(2)
                .any(|pair| pair == ["--data-dir", "linkSlot"]),
            "argv was {recorded:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
