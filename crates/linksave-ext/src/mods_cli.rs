//! `linksave-ext mods ...`: the Lua runtime commands.
//!
//! Output keeps the line contract the frontend already parses
//! (`LINKSLOT_RESULT=` / `LINKSLOT_DETAIL=` / `LINKSLOT_CHOICE=`), so switching
//! the binary does not change the mods glue on the linkSlot side.

use std::io::Write;
use std::path::PathBuf;

use serde_json::{json, Value};

use crate::client::Client;
use crate::config::Config;
use crate::error::ErrorKind;
use crate::mods::{self, ManualStatus};
use crate::report::Reporter;
use crate::unit::Unit;

struct Args {
    root: PathBuf,
    config: Option<PathBuf>,
    json: bool,
    verbose: bool,
    id: Option<String>,
    action: Option<String>,
    profile: Option<String>,
    platform: Option<String>,
    emulator: Option<String>,
    game: Option<String>,
    choices: Vec<(String, String)>,
}

/// `linksave-ext mods <subcommand> ...`
pub fn run(argv: &[String]) -> i32 {
    let (sub, rest) = match argv.split_first() {
        Some((sub, rest)) => (sub.as_str(), rest),
        None => {
            eprintln!("linksave-ext: mods 需要子命令 list/check/test/run/boot");
            return 3;
        }
    };
    let args = match Args::parse(rest) {
        Ok(args) => args,
        Err(message) => {
            eprintln!("linksave-ext: {message}");
            return 3;
        }
    };
    match sub {
        "list" => list(&args),
        "check" => check(&args),
        "test" => test(&args),
        "run" => run_manual(&args),
        "boot" => boot(&args),
        other => {
            eprintln!(
                "linksave-ext: 未知的 mods 子命令 {other:?}（支持 list/check/test/run/boot）"
            );
            3
        }
    }
}

impl Args {
    fn parse(args: &[String]) -> Result<Args, String> {
        let mut parsed = Args {
            root: PathBuf::from(
                std::env::var_os("SLOT_ROOT").unwrap_or_else(|| "/mnt/sdcard".into()),
            ),
            config: None,
            json: false,
            verbose: false,
            id: None,
            action: None,
            profile: None,
            platform: None,
            emulator: None,
            game: None,
            choices: Vec::new(),
        };
        let mut iter = args.iter();
        while let Some(arg) = iter.next() {
            match arg.as_str() {
                "--root" => parsed.root = PathBuf::from(take(&mut iter, "--root")?),
                "--config" => parsed.config = Some(PathBuf::from(take(&mut iter, "--config")?)),
                "--id" => parsed.id = Some(take(&mut iter, "--id")?),
                "--action" => parsed.action = Some(take(&mut iter, "--action")?),
                "--profile" => parsed.profile = Some(take(&mut iter, "--profile")?),
                "--platform" => parsed.platform = Some(take(&mut iter, "--platform")?),
                "--emulator" => parsed.emulator = Some(take(&mut iter, "--emulator")?),
                "--game" => parsed.game = Some(take(&mut iter, "--game")?),
                "--choice" => {
                    let value = take(&mut iter, "--choice")?;
                    let Some((key, option)) = value.split_once('=') else {
                        return Err("--choice 需要 key=option".to_string());
                    };
                    parsed.choices.retain(|(existing, _)| existing != key);
                    parsed.choices.push((key.to_string(), option.to_string()));
                }
                "--json" => parsed.json = true,
                "--verbose" | "-v" => parsed.verbose = true,
                other => return Err(format!("未知参数 {other:?}")),
            }
        }
        Ok(parsed)
    }

    fn client(&self) -> Result<Client, String> {
        Client::locate(&self.root, self.config.as_deref())
            .map_err(|error| error.message().to_string())
    }

    fn config(&self) -> Config {
        self.client()
            .and_then(|client| client.config_show().map_err(|e| e.message().to_string()))
            .unwrap_or_else(|_| Config::placeholder())
    }

    fn unit(&self) -> Result<Unit, String> {
        let platform = self.platform.as_deref().ok_or("缺少 --platform")?;
        let emulator = self.emulator.as_deref().ok_or("缺少 --emulator")?;
        let game = self.game.as_deref().ok_or("缺少 --game")?;
        Unit::new(platform, emulator, game).map_err(|error| error.message().to_string())
    }
}

fn take<'a, I>(iter: &mut I, flag: &str) -> Result<String, String>
where
    I: Iterator<Item = &'a String>,
{
    iter.next()
        .cloned()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("{flag} 需要一个值"))
}

// ---------------------------------------------------------------------------
// list / check / test
// ---------------------------------------------------------------------------

fn list(args: &Args) -> i32 {
    let entries = match slot_mods::list(&args.root) {
        Ok(entries) => entries,
        Err(error) => return fail(ErrorKind::Config, &error.to_string()),
    };
    if args.json {
        let values: Vec<Value> = entries
            .iter()
            .map(|entry| {
                let actions = slot_mods::read_mod(&args.root, &entry.id)
                    .map(|detail| {
                        detail
                            .actions
                            .iter()
                            .map(|action| {
                                json!({
                                    "id": action.id,
                                    "name": action.name,
                                    "timing": action.timing.map(|timing| timing.as_str()),
                                    "timing_label": action.timing.map(|timing| timing.label()),
                                    "enabled": action.enabled,
                                    "order": action.order,
                                    "boot_delay_minutes": action.boot_delay_minutes,
                                    "error": action.error,
                                })
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                json!({
                    "id": entry.id,
                    "name": entry.name,
                    "version": entry.version,
                    "author": if entry.author.trim().is_empty() { "无作者信息" } else { entry.author.trim() },
                    "enabled": entry.enabled,
                    "action_count": entry.action_count,
                    "error": entry.error,
                    "updated_at": entry.updated_at,
                    "actions": actions,
                })
            })
            .collect();
        match serde_json::to_string(&values) {
            Ok(text) => {
                println!("{text}");
                emit(
                    "ok",
                    "none",
                    &format!("{} 个 mod（JSON 已输出）", entries.len()),
                    None,
                    None,
                )
            }
            Err(error) => fail(ErrorKind::Config, &format!("无法序列化 mods 列表：{error}")),
        }
    } else {
        for entry in &entries {
            println!(
                "{}  v{}  {}  {}  {} 个动作",
                entry.id,
                entry.version,
                if entry.enabled { "启用" } else { "停用" },
                entry.name,
                entry.action_count
            );
        }
        emit(
            "ok",
            "none",
            &format!("{} 个 mod", entries.len()),
            None,
            None,
        )
    }
}

fn check(args: &Args) -> i32 {
    let Some(id) = args.id.as_deref() else {
        return fail(ErrorKind::Config, "mods check 需要 --id <mod id>");
    };
    if let Some(action_id) = args.action.as_deref() {
        let detail = match slot_mods::read_action(&args.root, id, action_id) {
            Ok(detail) => detail,
            Err(error) => {
                return fail(
                    ErrorKind::Config,
                    &format!("动作 {id}/{action_id} 无效：{error}"),
                )
            }
        };
        return match mods::check_source(&detail.content, &format!("{id}/{action_id}")) {
            Ok(()) => emit(
                "ok",
                "none",
                &format!("动作 {id}/{action_id} 语法检查通过"),
                None,
                None,
            ),
            Err(error) => fail(
                ErrorKind::Config,
                &format!("动作 {id}/{action_id} 语法错误：{error}"),
            ),
        };
    }
    let detail = match slot_mods::read_mod(&args.root, id) {
        Ok(detail) => detail,
        Err(error) => return fail(ErrorKind::Config, &format!("mod {id} 无效：{error}")),
    };
    for action in &detail.actions {
        if !action.enabled {
            continue;
        }
        if let Some(error) = &action.error {
            return fail(
                ErrorKind::Config,
                &format!("动作 {id}/{} 无效：{error}", action.id),
            );
        }
        let action_detail = match slot_mods::read_action(&args.root, id, &action.id) {
            Ok(detail) => detail,
            Err(error) => {
                return fail(
                    ErrorKind::Config,
                    &format!("无法读取动作 {id}/{}：{error}", action.id),
                )
            }
        };
        if let Err(error) =
            mods::check_source(&action_detail.content, &format!("{id}/{}", action.id))
        {
            return fail(
                ErrorKind::Config,
                &format!("动作 {id}/{} 语法错误：{error}", action.id),
            );
        }
    }
    emit(
        "ok",
        "none",
        &format!("mod {id} 的 {} 个动作语法检查通过", detail.actions.len()),
        None,
        None,
    )
}

fn test(args: &Args) -> i32 {
    let Some(profile) = args.profile.as_deref() else {
        return fail(ErrorKind::Config, "mods test 需要 --profile <同步方式id>");
    };
    let client = match args.client() {
        Ok(client) => client,
        Err(message) => return fail(ErrorKind::Config, &message),
    };
    // A missing marker file is a healthy answer; only a transport failure means
    // the profile is unusable.
    match client.call_one(crate::client::stat_op(".linkslot-probe"), Some(profile)) {
        Ok(entry) if entry.ok => emit(
            "ok",
            "none",
            &format!("同步方式「{profile}」可访问"),
            None,
            None,
        ),
        Ok(entry) => fail_str(
            entry.error.as_deref().unwrap_or("server"),
            &format!("同步方式「{profile}」不可用：{}", entry.message()),
        ),
        Err(error) => fail(error.kind(), error.message()),
    }
}

// ---------------------------------------------------------------------------
// run / boot
// ---------------------------------------------------------------------------

fn run_manual(args: &Args) -> i32 {
    let unit = match args.unit() {
        Ok(unit) => unit,
        Err(message) => return fail(ErrorKind::Config, &message),
    };
    let config = args.config();
    let device_id = config.device_id().to_string();
    let mut rep = Reporter::new(args.verbose);
    let summary = mods::run_manual(
        &args.root,
        &config,
        &unit,
        &device_id,
        &args.choices,
        args.id.as_deref(),
        args.action.as_deref(),
        &mut rep,
    );
    let direction = summary.direction.map(|direction| direction.as_str());
    match summary.status {
        ManualStatus::Ok => {
            let code = emit("ok", "none", &summary.detail, direction, None);
            if let Some(direction) = direction {
                println!("LINKSLOT_SAV_RESULT=ok");
                println!("LINKSLOT_SAV_DIRECTION={direction}");
            }
            code
        }
        ManualStatus::Noop => emit("noop", "none", &summary.detail, direction, None),
        ManualStatus::Choice => {
            let Some(request) = summary.choice.as_ref() else {
                return fail(ErrorKind::Server, "mod 请求了选择但没有提供选项");
            };
            let value = serde_json::to_value(request).unwrap_or_else(|_| json!({}));
            emit("choice", "none", &summary.detail, direction, Some(&value))
        }
        ManualStatus::Error => emit(
            "error",
            summary.error.as_str(),
            &summary.detail,
            direction,
            None,
        ),
    }
}

fn boot(args: &Args) -> i32 {
    let Some(id) = args.id.as_deref() else {
        return fail(ErrorKind::Config, "mods boot 需要 --id <mod id>");
    };
    let Some(action) = args.action.as_deref() else {
        return fail(ErrorKind::Config, "mods boot 需要 --action <action id>");
    };
    let config = args.config();
    let device_id = config.device_id().to_string();
    let mut rep = Reporter::new(args.verbose);
    match mods::run_boot(&args.root, &config, id, action, &device_id, &mut rep) {
        Ok(report) => emit(
            "ok",
            "none",
            &format!("开机动作 {id}/{action} 执行完成（{} 个脚本）", report.ran),
            None,
            None,
        ),
        Err(message) => fail(ErrorKind::Server, &message),
    }
}

// ---------------------------------------------------------------------------
// output helpers
// ---------------------------------------------------------------------------

fn fail(kind: ErrorKind, detail: &str) -> i32 {
    fail_str(kind.as_str(), detail)
}

fn fail_str(kind: &str, detail: &str) -> i32 {
    emit("error", kind, detail, None, None)
}

/// Emit the line contract the frontend parses; returns the process exit code.
fn emit(
    result: &str,
    error: &str,
    detail: &str,
    direction: Option<&str>,
    choice: Option<&Value>,
) -> i32 {
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let _ = writeln!(out, "LINKSLOT_ACTION=mods");
    let _ = writeln!(out, "LINKSLOT_RESULT={result}");
    if let Some(direction) = direction {
        let _ = writeln!(out, "LINKSLOT_DIRECTION={direction}");
    }
    let _ = writeln!(out, "LINKSLOT_ERROR={error}");
    let _ = writeln!(out, "LINKSLOT_DETAIL={}", one_line(detail));
    if let Some(choice) = choice {
        if let Ok(json) = serde_json::to_string(choice) {
            let _ = writeln!(out, "LINKSLOT_CHOICE={json}");
        }
    }
    let _ = out.flush();
    let _ = writeln!(std::io::stderr(), "linksave-ext: {detail}");
    match result {
        "ok" | "noop" | "choice" => 0,
        _ => exit_code(error),
    }
}

fn exit_code(error: &str) -> i32 {
    match error {
        "net" | "auth" | "cert" | "clock" | "server" | "timeout" => 1,
        "config" => 3,
        _ => 4,
    }
}

fn one_line(text: &str) -> String {
    text.chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .trim()
        .to_string()
}
