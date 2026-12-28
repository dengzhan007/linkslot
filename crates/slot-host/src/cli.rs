//! Command line parsing, exit codes, NDJSON events and reporters.

use crate::ui::UiMode;
use serde::Serialize;
use std::io::Write;

pub const EXIT_OK: i32 = 0;
/// Preconditions not met / platform unsupported (hardware untouched).
pub const EXIT_PRECONDITION: i32 = 2;
/// Enter or display failed and was rolled back.
pub const EXIT_ENTER_FAILED: i32 = 5;
/// Restore failed or the handheld could not be confirmed.
pub const EXIT_RESTORE_FAILED: i32 = 6;
/// An active session exists / lock could not be taken.
pub const EXIT_BUSY: i32 = 7;
/// HDMI output was kept active and handed to linkSlot to launch the selected game.
pub const EXIT_HOST_GAME: i32 = 76;
/// Command line usage error.
pub const EXIT_USAGE: i32 = 64;

/// Default `--hold` seconds (0 means unlimited).
pub const DEFAULT_HOLD_SECONDS: u64 = 15;

pub const USAGE: &str = "\
linkDock v0.1 - temporary handheld menu host for HDMI displays

USAGE:
    linkdock <command> [options]

COMMANDS:
    probe [--json]        Check preconditions without changing hardware or files
    enter [--json] [--hold N] [--ui auto|gba|testcard] [--root PATH]
          [--image PATH] [--allow-battery] [--lease-stdin]
                          Switch the H700 to HDMI, show the GBA menu or test card, then restore
    resume [--json] [--ui auto|gba|testcard] [--root PATH]
                          Re-show the GBA menu on the still-active HDMI output after a host game exits
    leave [--json]        Ask the running session to restore now
    status [--json]       Show runtime state (read-only)
    version [--json]      Print version information
    help                  Show this help

OPTIONS:
    --json         Emit NDJSON events on stdout (logs stay on stderr)
    --hold N       Seconds to stay in host mode before restoring (default 15 for the
                   test card; the interactive GBA menu stays open unless --hold is given)
    --ui MODE      Scene to show: auto (GBA menu when linkSlot's library.db exists,
                   otherwise the test card), gba, or testcard (default auto)
    --root PATH    linkSlot root containing linkSlot/Metadata/library.db
                   (default $SLOT_ROOT or /mnt/sdcard)
    --image PATH   Use this PNG instead of the built-in test card (must be 1280x720)
    --allow-battery
                   Development bench only: allow entering without external power
    --lease-stdin  Also restore when stdin reaches EOF
    -h, --help     Show this help

EXIT CODES:
    0   success
    2   preconditions not met / unsupported platform / restore failed after leave
    5   enter failed and was rolled back
    6   restore failed or handheld could not be confirmed
    7   another session is active / lock not available
    76  HDMI display kept in host mode for linkSlot to launch the selected game
    64  usage error
";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Probe {
        json: bool,
    },
    Enter {
        json: bool,
        hold_seconds: Option<u64>,
        lease_stdin: bool,
        image: Option<String>,
        allow_battery: bool,
        ui: UiMode,
        root: Option<String>,
    },
    Resume {
        json: bool,
        ui: UiMode,
        root: Option<String>,
    },
    Leave {
        json: bool,
    },
    Status {
        json: bool,
    },
    Version {
        json: bool,
    },
    Help,
}

/// Parse arguments *without* argv[0].
pub fn parse(args: &[String]) -> Result<Command, String> {
    let Some(first) = args.first() else {
        return Err("missing command".into());
    };
    match first.as_str() {
        "-h" | "--help" | "help" => {
            if args.len() > 1 {
                return Err(format!("unexpected argument '{}'", args[1]));
            }
            Ok(Command::Help)
        }
        "probe" => parse_flag_only(args, "probe").map(|json| Command::Probe { json }),
        "status" => parse_flag_only(args, "status").map(|json| Command::Status { json }),
        "version" => parse_flag_only(args, "version").map(|json| Command::Version { json }),
        "leave" => parse_flag_only(args, "leave").map(|json| Command::Leave { json }),
        "enter" => parse_enter(&args[1..]),
        "resume" => parse_resume(&args[1..]),
        other if other.starts_with('-') => Err(format!("unknown option '{other}'")),
        other => Err(format!("unknown command '{other}'")),
    }
}

fn parse_flag_only(args: &[String], name: &str) -> Result<bool, String> {
    let mut json = false;
    for arg in &args[1..] {
        match arg.as_str() {
            "--json" => json = true,
            "-h" | "--help" => return Err(format!("unexpected argument '{arg}' after {name}")),
            other => return Err(format!("unexpected argument '{other}' for {name}")),
        }
    }
    Ok(json)
}

fn parse_enter(args: &[String]) -> Result<Command, String> {
    let mut json = false;
    let mut hold_seconds = None;
    let mut lease_stdin = false;
    let mut image = None;
    let mut allow_battery = false;
    let mut ui = UiMode::Auto;
    let mut root = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--json" => json = true,
            "--lease-stdin" => lease_stdin = true,
            "--allow-battery" => allow_battery = true,
            "--ui" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--ui requires a mode (auto, gba or testcard)".to_string())?;
                ui = value.parse::<UiMode>()?;
                index += 1;
            }
            "--root" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--root requires a path".to_string())?
                    .clone();
                if value.trim().is_empty() {
                    return Err("--root requires a non-empty path".into());
                }
                root = Some(value);
                index += 1;
            }
            "--image" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--image requires a path".to_string())?
                    .clone();
                if value.is_empty() {
                    return Err("--image requires a non-empty path".into());
                }
                image = Some(value);
                index += 1;
            }
            "--hold" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--hold requires a number of seconds".to_string())?;
                let seconds = value
                    .parse::<u64>()
                    .map_err(|_| format!("invalid --hold value '{value}'"))?;
                hold_seconds = Some(seconds);
                index += 1;
            }
            other => return Err(format!("unexpected argument '{other}' for enter")),
        }
        index += 1;
    }
    if image.is_some() && ui == UiMode::Gba {
        return Err("--image cannot be combined with --ui gba".into());
    }
    Ok(Command::Enter {
        json,
        hold_seconds,
        lease_stdin,
        image,
        allow_battery,
        ui,
        root,
    })
}

fn parse_resume(args: &[String]) -> Result<Command, String> {
    let mut json = false;
    let mut ui = UiMode::Auto;
    let mut root = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--json" => json = true,
            "--ui" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--ui requires a mode (auto, gba or testcard)".to_string())?;
                ui = value.parse::<UiMode>()?;
                index += 1;
            }
            "--root" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--root requires a path".to_string())?
                    .clone();
                if value.trim().is_empty() {
                    return Err("--root requires a non-empty path".into());
                }
                root = Some(value);
                index += 1;
            }
            other => return Err(format!("unexpected argument '{other}' for resume")),
        }
        index += 1;
    }
    Ok(Command::Resume { json, ui, root })
}

/// One NDJSON event line.  `event` is the discriminator; `schema` is always
/// the first data field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    Ready {
        schema: u32,
        target: String,
        fb: [u32; 2],
        output: [u32; 2],
        image: String,
        hold_seconds: Option<u64>,
    },
    Leaving {
        schema: u32,
        reason: String,
    },
    Restored {
        schema: u32,
        reason: String,
        output: String,
        panel: [u32; 2],
    },
    Error {
        schema: u32,
        code: String,
        rolled_back: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        reasons: Option<Vec<String>>,
    },
}

impl Event {
    pub fn ready(
        target: impl Into<String>,
        fb: (u32, u32),
        output: (u32, u32),
        image: impl Into<String>,
        hold_seconds: Option<u64>,
    ) -> Event {
        Event::Ready {
            schema: crate::PROTOCOL_SCHEMA,
            target: target.into(),
            fb: [fb.0, fb.1],
            output: [output.0, output.1],
            image: image.into(),
            hold_seconds,
        }
    }

    pub fn leaving(reason: impl Into<String>) -> Event {
        Event::Leaving {
            schema: crate::PROTOCOL_SCHEMA,
            reason: reason.into(),
        }
    }

    pub fn restored(reason: impl Into<String>, panel: (u32, u32)) -> Event {
        Event::Restored {
            schema: crate::PROTOCOL_SCHEMA,
            reason: reason.into(),
            output: "lcd".into(),
            panel: [panel.0, panel.1],
        }
    }

    pub fn error(code: impl Into<String>, rolled_back: bool) -> Event {
        Event::Error {
            schema: crate::PROTOCOL_SCHEMA,
            code: code.into(),
            rolled_back,
            message: None,
            reasons: None,
        }
    }

    pub fn with_message(mut self, message: impl Into<String>) -> Event {
        if let Event::Error { message: slot, .. } = &mut self {
            *slot = Some(message.into());
        } else {
            debug_assert!(false, "with_message only applies to error events");
        }
        self
    }

    pub fn with_reasons(mut self, reasons: Vec<String>) -> Event {
        if let Event::Error { reasons: slot, .. } = &mut self {
            *slot = Some(reasons);
        } else {
            debug_assert!(false, "with_reasons only applies to error events");
        }
        self
    }

    pub fn name(&self) -> &'static str {
        match self {
            Event::Ready { .. } => "ready",
            Event::Leaving { .. } => "leaving",
            Event::Restored { .. } => "restored",
            Event::Error { .. } => "error",
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".to_string())
    }
}

/// Where events and logs go.
pub trait Reporter {
    fn event(&mut self, event: &Event);
    fn log(&mut self, message: &str);
}

/// Production reporter: JSON events (when `--json`) to stdout, human log
/// lines `linkdock: ...` to stderr.
pub struct CliReporter {
    json: bool,
}

impl CliReporter {
    pub fn new(json: bool) -> Self {
        CliReporter { json }
    }
}

impl Reporter for CliReporter {
    fn event(&mut self, event: &Event) {
        if self.json {
            let mut out = std::io::stdout().lock();
            let _ = writeln!(out, "{}", event.to_json());
            let _ = out.flush();
        }
    }

    fn log(&mut self, message: &str) {
        let mut err = std::io::stderr().lock();
        let _ = writeln!(err, "linkdock: {message}");
    }
}

/// In-memory reporter for tests.
#[derive(Debug, Default)]
pub struct CaptureReporter {
    pub events: Vec<Event>,
    pub logs: Vec<String>,
}

impl Reporter for CaptureReporter {
    fn event(&mut self, event: &Event) {
        self.events.push(event.clone());
    }

    fn log(&mut self, message: &str) {
        self.logs.push(message.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn exit_codes_match_the_contract() {
        assert_eq!(EXIT_OK, 0);
        assert_eq!(EXIT_PRECONDITION, 2);
        assert_eq!(EXIT_ENTER_FAILED, 5);
        assert_eq!(EXIT_RESTORE_FAILED, 6);
        assert_eq!(EXIT_BUSY, 7);
        assert_eq!(EXIT_HOST_GAME, 76);
        assert_eq!(EXIT_USAGE, 64);
    }

    #[test]
    fn parses_basic_commands() {
        assert_eq!(parse(&args(&["probe"])), Ok(Command::Probe { json: false }));
        assert_eq!(
            parse(&args(&["probe", "--json"])),
            Ok(Command::Probe { json: true })
        );
        assert_eq!(
            parse(&args(&["status"])),
            Ok(Command::Status { json: false })
        );
        assert_eq!(
            parse(&args(&["status", "--json"])),
            Ok(Command::Status { json: true })
        );
        assert_eq!(parse(&args(&["leave"])), Ok(Command::Leave { json: false }));
        assert_eq!(
            parse(&args(&["version", "--json"])),
            Ok(Command::Version { json: true })
        );
        assert_eq!(
            parse(&args(&[
                "resume",
                "--json",
                "--ui",
                "gba",
                "--root",
                "/mnt/sdcard"
            ])),
            Ok(Command::Resume {
                json: true,
                ui: UiMode::Gba,
                root: Some("/mnt/sdcard".into()),
            })
        );
        assert_eq!(
            parse(&args(&["resume"])),
            Ok(Command::Resume {
                json: false,
                ui: UiMode::Auto,
                root: None,
            })
        );
        assert_eq!(parse(&args(&["--help"])), Ok(Command::Help));
        assert_eq!(parse(&args(&["help"])), Ok(Command::Help));
    }

    #[test]
    fn parses_enter_options_in_any_order() {
        assert_eq!(
            parse(&args(&["enter"])),
            Ok(Command::Enter {
                json: false,
                hold_seconds: None,
                lease_stdin: false,
                image: None,
                allow_battery: false,
                ui: UiMode::Auto,
                root: None,
            })
        );
        assert_eq!(
            parse(&args(&["enter", "--hold", "0", "--json", "--lease-stdin"])),
            Ok(Command::Enter {
                json: true,
                hold_seconds: Some(0),
                lease_stdin: true,
                image: None,
                allow_battery: false,
                ui: UiMode::Auto,
                root: None,
            })
        );
        assert_eq!(
            parse(&args(&[
                "enter",
                "--image",
                "/tmp/card.png",
                "--allow-battery",
                "--hold",
                "3"
            ])),
            Ok(Command::Enter {
                json: false,
                hold_seconds: Some(3),
                lease_stdin: false,
                image: Some("/tmp/card.png".into()),
                allow_battery: true,
                ui: UiMode::Auto,
                root: None,
            })
        );
        assert_eq!(
            parse(&args(&["enter", "--ui", "gba", "--root", "/mnt/sdcard"])),
            Ok(Command::Enter {
                json: false,
                hold_seconds: None,
                lease_stdin: false,
                image: None,
                allow_battery: false,
                ui: UiMode::Gba,
                root: Some("/mnt/sdcard".into()),
            })
        );
        assert_eq!(
            parse(&args(&["enter", "--ui", "testcard"])),
            Ok(Command::Enter {
                json: false,
                hold_seconds: None,
                lease_stdin: false,
                image: None,
                allow_battery: false,
                ui: UiMode::TestCard,
                root: None,
            })
        );
        assert_eq!(
            parse(&args(&["enter", "--hold=30"])),
            Err("unexpected argument '--hold=30' for enter".into())
        );
    }

    #[test]
    fn rejects_bad_usage() {
        assert!(parse(&args(&[])).is_err());
        assert!(parse(&args(&["--nope"])).is_err());
        assert!(parse(&args(&["frobnicate"])).is_err());
        assert!(parse(&args(&["probe", "--hold", "5"])).is_err());
        assert!(parse(&args(&["status", "extra"])).is_err());
        assert!(parse(&args(&["enter", "--hold"])).is_err());
        assert!(parse(&args(&["enter", "--hold", "abc"])).is_err());
        assert!(parse(&args(&["enter", "--hold", "-1"])).is_err());
        assert!(parse(&args(&["enter", "--hold", "5", "extra"])).is_err());
        assert!(parse(&args(&["enter", "--image"])).is_err());
        assert!(parse(&args(&["enter", "--image", ""])).is_err());
        assert!(parse(&args(&["enter", "--allow-battery", "1"])).is_err());
        assert!(parse(&args(&["enter", "--ui"])).is_err());
        assert!(parse(&args(&["enter", "--ui", "mgba"])).is_err());
        assert!(parse(&args(&["enter", "--root"])).is_err());
        assert!(parse(&args(&["enter", "--root", ""])).is_err());
        assert!(parse(&args(&["enter", "--ui", "gba", "--image", "/tmp/a.png"])).is_err());
        assert!(parse(&args(&["leave", "--lease-stdin"])).is_err());
        assert!(parse(&args(&["resume", "--hold", "5"])).is_err());
        assert!(parse(&args(&["resume", "--ui"])).is_err());
        assert!(parse(&args(&["resume", "--ui", "mgba"])).is_err());
        assert!(parse(&args(&["resume", "--root"])).is_err());
        assert!(parse(&args(&["resume", "--root", ""])).is_err());
        assert!(parse(&args(&["help", "me"])).is_err());
    }

    #[test]
    fn events_serialize_to_the_documented_shapes() {
        let ready = Event::ready("rgsp", (1280, 720), (1920, 1080), "builtin", Some(15));
        let value: Value = serde_json::from_str(&ready.to_json()).unwrap();
        assert_eq!(value["schema"], 1);
        assert_eq!(value["event"], "ready");
        assert_eq!(value["target"], "rgsp");
        assert_eq!(value["fb"], serde_json::json!([1280, 720]));
        assert_eq!(value["output"], serde_json::json!([1920, 1080]));
        assert_eq!(value["image"], "builtin");
        assert_eq!(value["hold_seconds"], 15);

        let leaving = Event::leaving("timeout");
        let value: Value = serde_json::from_str(&leaving.to_json()).unwrap();
        assert_eq!(value["event"], "leaving");
        assert_eq!(value["schema"], 1);
        assert_eq!(value["reason"], "timeout");

        let restored = Event::restored("external_leave", (720, 480));
        let value: Value = serde_json::from_str(&restored.to_json()).unwrap();
        assert_eq!(value["event"], "restored");
        assert_eq!(value["reason"], "external_leave");
        assert_eq!(value["output"], "lcd");
        assert_eq!(value["panel"], serde_json::json!([720, 480]));
    }

    #[test]
    fn error_events_carry_optional_fields_only_when_set() {
        let bare = Event::error("not_h700", true);
        let value: Value = serde_json::from_str(&bare.to_json()).unwrap();
        assert_eq!(value["event"], "error");
        assert_eq!(value["code"], "not_h700");
        assert_eq!(value["rolled_back"], true);
        assert!(value.get("message").is_none());
        assert!(value.get("reasons").is_none());

        let rich = Event::error("precondition", false)
            .with_message("missing prerequisites")
            .with_reasons(vec!["not_h700".into(), "fb0_missing".into()]);
        let value: Value = serde_json::from_str(&rich.to_json()).unwrap();
        assert_eq!(value["message"], "missing prerequisites");
        assert_eq!(
            value["reasons"],
            serde_json::json!(["not_h700", "fb0_missing"])
        );
        assert_eq!(value["rolled_back"], false);
    }

    #[test]
    fn event_names_match_their_variants() {
        assert_eq!(
            Event::ready("rgsp", (1280, 720), (1920, 1080), "builtin", None).name(),
            "ready"
        );
        assert_eq!(Event::leaving("signal").name(), "leaving");
        assert_eq!(Event::restored("timeout", (720, 480)).name(), "restored");
        assert_eq!(Event::error("x", true).name(), "error");
    }

    #[test]
    fn capture_reporter_records_events_and_logs() {
        let mut reporter = CaptureReporter::default();
        reporter.event(&Event::leaving("signal"));
        reporter.log("restoring");
        assert_eq!(reporter.events.len(), 1);
        assert_eq!(reporter.logs, vec!["restoring".to_string()]);
    }

    #[test]
    fn usage_mentions_every_command_and_exit_code() {
        for needle in [
            "probe",
            "enter",
            "leave",
            "status",
            "version",
            "--json",
            "--hold",
            "--ui",
            "--root",
            "--lease-stdin",
            "--image",
            "--allow-battery",
            "64",
            "7",
            "6",
            "5",
            "2",
        ] {
            assert!(USAGE.contains(needle), "usage missing {needle}");
        }
    }
}
