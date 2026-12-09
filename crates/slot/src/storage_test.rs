//! Background WebDAV connection test for the on-device "sync method" screen.
//!
//! The UI must stay responsive while DNS/TLS/network work happens.  This job is
//! deliberately small: bring Wi-Fi up with the card's own script, build a
//! temporary config for one saved profile, ask the sync engine to probe the
//! remote root, and send the result back through a channel.
//!
//! LinkSave 0.0.4 adds `probe` (a `PROPFIND Depth: 0` on the remote root, the
//! same check the removed `net test` did).  Until the card has that engine the
//! probe falls back to a `remote batch` write probe — a `stat` cannot tell a
//! missing `remote_root` from a missing file, but a `PUT` under a missing
//! collection fails, which is exactly the error the settings screen wants.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};

use crate::web::util::{run_with_timeout, run_with_timeout_input, RunOutput};

const TEST_TIMEOUT: Duration = Duration::from_secs(20);
/// Ceiling for the Wi-Fi warm-up that runs before the WebDAV check.
const WIFI_TIMEOUT: Duration = Duration::from_secs(30);
/// Name of the short-lived file the fallback probe writes and deletes.
const PROBE_FILE: &str = "linkSlot-probe.txt";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StorageTestResult {
    pub ok: bool,
    pub message: String,
}

pub struct StorageTestJob {
    rx: Receiver<StorageTestResult>,
}

impl StorageTestJob {
    pub fn try_recv(&self) -> Option<StorageTestResult> {
        match self.rx.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => None,
        }
    }
}

pub fn spawn(root: PathBuf, profile_id: String) -> StorageTestJob {
    let (tx, rx) = channel();
    let _ = std::thread::Builder::new()
        .name("slot-storage-test".into())
        .spawn(move || {
            let result = run(&root, &profile_id);
            let _ = tx.send(result);
        });
    StorageTestJob { rx }
}

fn run(root: &Path, profile_id: &str) -> StorageTestResult {
    if let Err(message) = ensure_network(root) {
        return StorageTestResult { ok: false, message };
    }
    let config = match crate::linkcfg::profile_test_config(root, profile_id) {
        Ok(config) => config,
        Err(message) => {
            return StorageTestResult { ok: false, message };
        }
    };
    match probe_engine(root, Some(config.path()), TEST_TIMEOUT) {
        Ok(outcome) if outcome.ok => StorageTestResult {
            ok: true,
            message: outcome
                .detail
                .unwrap_or_else(|| "同步服务器连接成功".to_string()),
        },
        Ok(outcome) => StorageTestResult {
            ok: false,
            message: outcome
                .detail
                .unwrap_or_else(|| "连接测试失败，请检查同步服务器设置。".to_string()),
        },
        Err(message) => StorageTestResult { ok: false, message },
    }
}

/// Bring Wi-Fi up through the card's own script.
///
/// The card calls `linkslot-net.sh` directly: LinkSave ≥ 0.0.3 no longer has the
/// `net up` subcommand this used to go through.  A card without the script
/// (desktop host) is assumed to be online already.
fn ensure_network(root: &Path) -> Result<(), String> {
    let script = root
        .join(crate::root::SYSTEM_SHELL)
        .join("linkslot-net.sh");
    if !script.is_file() {
        return Ok(());
    }
    let wifi = crate::linkcfg::read_wifi_credentials(root);
    let mut command = Command::new("sh");
    command
        .arg(&script)
        .arg("up")
        .env("SLOT_ROOT", root)
        .env("LINKSLOT_WIFI_SSID", &wifi.ssid)
        .env("LINKSLOT_WIFI_PSK", &wifi.psk)
        .env("LINKSLOT_WIFI_TIMEOUT", wifi.timeout_secs.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|error| format!("无法启动 WiFi 联网：{error}"))?;
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if started.elapsed() < WIFI_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Err(error) => {
                let _ = child.kill();
                return Err(format!("等待 WiFi 联网失败：{error}"));
            }
        }
    };
    let mut stderr = String::new();
    if let Some(mut pipe) = child.stderr.take() {
        let _ = pipe.read_to_string(&mut stderr);
    }
    match status {
        Some(status) if status.success() => Ok(()),
        Some(_) => {
            let detail = last_line(&stderr).unwrap_or_else(|| "无法连接 WiFi".to_string());
            Err(format!("测试前联网失败：{detail}"))
        }
        None => Err(format!(
            "测试前联网超时（{} 秒），请检查 WiFi 设置。",
            WIFI_TIMEOUT.as_secs()
        )),
    }
}

/// One engine-level connectivity probe.
///
/// Shared by the device settings screen and the Web settings page so both show
/// the same wording and the same exit-code semantics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeOutcome {
    pub ok: bool,
    pub code: i32,
    pub detail: Option<String>,
    pub output: String,
    pub timed_out: bool,
}

/// Ask the sync engine whether the configured WebDAV target is reachable.
///
/// Tries `linksave probe` first (engine ≥ 0.0.4) and falls back to a
/// `remote batch` write probe on the 0.0.3 engine, which does not know the
/// subcommand yet.
pub fn probe_engine(
    root: &Path,
    config: Option<&Path>,
    timeout: Duration,
) -> Result<ProbeOutcome, String> {
    let mut args = vec!["probe".to_string()];
    push_config(&mut args, config);
    let output = run_with_timeout(crate::sync_job::engine_command(root, &args), timeout)?;
    let combined = output.combined();
    if !unknown_subcommand(&combined, "probe") {
        return Ok(from_line_protocol(output));
    }
    remote_batch_probe(root, config, timeout)
}

fn push_config(args: &mut Vec<String>, config: Option<&Path>) {
    if let Some(path) = config {
        args.push("--config".to_string());
        args.push(path.to_string_lossy().into_owned());
    }
}

/// True when the engine reports that it does not know `name` as a subcommand.
fn unknown_subcommand(text: &str, name: &str) -> bool {
    text.contains("未知命令") && text.contains(&format!("\"{name}\""))
}

fn from_line_protocol(output: RunOutput) -> ProbeOutcome {
    let ok = output.code == Some(0) && !output.timed_out;
    let parsed = parse_result(ok, &output.stdout, &output.stderr);
    ProbeOutcome {
        ok,
        code: output.code.unwrap_or(-1),
        detail: Some(parsed.message),
        output: output.combined(),
        timed_out: output.timed_out,
    }
}

fn remote_batch_probe(
    root: &Path,
    config: Option<&Path>,
    timeout: Duration,
) -> Result<ProbeOutcome, String> {
    let mut args = vec!["remote".to_string(), "batch".to_string()];
    push_config(&mut args, config);
    let output = run_with_timeout_input(
        crate::sync_job::engine_command(root, &args),
        timeout,
        batch_probe_payload().as_bytes(),
    )?;
    let combined = output.combined();
    if output.timed_out {
        return Ok(ProbeOutcome {
            ok: false,
            code: output.code.unwrap_or(-1),
            detail: Some("连接测试超时".to_string()),
            output: combined,
            timed_out: true,
        });
    }
    let Some(reply) = first_put_reply(&output.stdout) else {
        return Ok(ProbeOutcome {
            ok: false,
            code: output.code.unwrap_or(-1),
            detail: Some(
                last_line(&output.stderr).unwrap_or_else(|| "连接测试失败".to_string()),
            ),
            output: combined,
            timed_out: false,
        });
    };
    if reply.ok {
        return Ok(ProbeOutcome {
            ok: true,
            code: 0,
            detail: Some("同步服务器连接成功".to_string()),
            output: combined,
            timed_out: false,
        });
    }
    Ok(ProbeOutcome {
        ok: false,
        code: exit_code_for(reply.error.as_deref()),
        detail: reply.detail.or(reply.error),
        output: combined,
        timed_out: false,
    })
}

/// The two NDJSON operations of the fallback probe: write one short file under
/// `remote_root` and delete it again.  A `PUT` does not create parent
/// collections, so a wrong `remote_root` shows up as a server error instead of
/// being silently created (which is what `mkdir` would do).
fn batch_probe_payload() -> String {
    let put = json!({
        "op": "put",
        "path": PROBE_FILE,
        "body": STANDARD.encode(b"linkSlot probe"),
    });
    let delete = json!({"op": "delete", "path": PROBE_FILE});
    format!("{put}\n{delete}\n")
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct BatchReply {
    ok: bool,
    error: Option<String>,
    detail: Option<String>,
}

fn first_put_reply(stdout: &str) -> Option<BatchReply> {
    stdout
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|value| value["op"] == "put")
        .map(|value| BatchReply {
            ok: value["ok"] == true,
            error: value["error"].as_str().map(str::to_string),
            detail: value["detail"].as_str().map(str::to_string),
        })
}

/// LinkSave's exit codes: `3` = configuration, `1` = network/WebDAV.
fn exit_code_for(error: Option<&str>) -> i32 {
    match error {
        Some("config") => 3,
        _ => 1,
    }
}

fn last_line(text: &str) -> Option<String> {
    text.lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_string)
}

fn parse_result(success: bool, stdout: &str, stderr: &str) -> StorageTestResult {
    let detail = stdout
        .lines()
        .find_map(|line| line.trim().strip_prefix("LINKSLOT_DETAIL="))
        .map(str::trim)
        .filter(|detail| !detail.is_empty())
        .map(str::to_string)
        .or_else(|| last_line(stderr))
        .or_else(|| last_line(stdout));
    if success {
        StorageTestResult {
            ok: true,
            message: detail.unwrap_or_else(|| "同步服务器连接成功".to_string()),
        }
    } else {
        StorageTestResult {
            ok: false,
            message: detail.unwrap_or_else(|| "连接测试失败，请检查同步服务器设置。".to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_successful_test_reads_the_cli_detail() {
        let result = parse_result(
            true,
            "LINKSLOT_RESULT=ok\nLINKSLOT_DETAIL=同步服务器连接成功（HTTP 207）\n",
            "",
        );
        assert!(result.ok);
        assert!(result.message.contains("HTTP 207"));
    }

    #[test]
    fn a_failed_test_keeps_the_actionable_reason() {
        let result = parse_result(
            false,
            "LINKSLOT_RESULT=error\nLINKSLOT_DETAIL=远程根目录不存在（HTTP 404），请检查 remote_root\n",
            "",
        );
        assert!(!result.ok);
        assert!(result.message.contains("远程根目录不存在"));
    }

    #[test]
    fn the_fallback_only_fires_for_an_unknown_subcommand() {
        assert!(unknown_subcommand(
            "LINKSLOT_DETAIL=未知命令 \"probe\"（支持 sync/push/pull/status/net/config）",
            "probe"
        ));
        assert!(!unknown_subcommand(
            "LINKSLOT_RESULT=error\nLINKSLOT_DETAIL=远程根目录不存在（HTTP 404）",
            "probe"
        ));
        assert!(!unknown_subcommand("LINKSLOT_RESULT=ok", "probe"));
    }

    #[test]
    fn the_batch_probe_puts_then_deletes_one_probe_file() {
        let payload = batch_probe_payload();
        let ops: Vec<Value> = payload
            .lines()
            .map(|line| serde_json::from_str(line).expect("valid json"))
            .collect();
        assert_eq!(ops.len(), 2);
        assert_eq!(ops[0]["op"], "put");
        assert_eq!(ops[0]["path"], PROBE_FILE);
        assert_eq!(ops[1]["op"], "delete");
        assert_eq!(ops[1]["path"], PROBE_FILE);
    }

    #[test]
    fn a_missing_remote_root_is_a_server_error_not_a_success() {
        let reply = first_put_reply(
            r#"{"op":"put","ok":false,"error":"server","detail":"远程根目录不存在（HTTP 404），请检查 remote_root"}"#,
        )
        .expect("reply");
        assert!(!reply.ok);
        assert_eq!(reply.error.as_deref(), Some("server"));
        assert_eq!(exit_code_for(reply.error.as_deref()), 1);
        assert!(reply.detail.unwrap_or_default().contains("404"));
    }

    #[test]
    fn configuration_failures_keep_the_config_exit_code() {
        assert_eq!(exit_code_for(Some("config")), 3);
        assert_eq!(exit_code_for(Some("net")), 1);
        assert_eq!(exit_code_for(None), 1);
    }
}
