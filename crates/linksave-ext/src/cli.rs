//! Command line dispatch for `linksave-ext`.
//!
//! Commands:
//! - `version` — capability string (`linksave-ext <v> post-sync=1`);
//! - `post-sync` — playtime merge + achievements sync, called by the frontend
//!   after a successful `linksave sync`;
//! - `mods ...` — reserved; the mods runtime has not been ported yet.

use std::path::PathBuf;

use crate::achievements;
use crate::client::Client;
use crate::playtime;
use crate::report::Reporter;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub const USAGE: &str = "\
用法：
  linksave-ext version
  linksave-ext post-sync --platform <P> --emulator <E> --game <G> --root <DIR>
                         [--config <FILE>] [--rom <ROM>] [--verbose]
";

struct Options {
    platform: String,
    emulator: String,
    game: String,
    root: PathBuf,
    config: Option<PathBuf>,
    rom: Option<PathBuf>,
    verbose: bool,
}

pub fn run() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match dispatch(&args) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("linksave-ext: {message}");
            3
        }
    }
}

fn dispatch(args: &[String]) -> Result<i32, String> {
    match args.first().map(String::as_str) {
        Some("version") => {
            // `post-sync=1` lets the host probe the capability without parsing
            // the version number.
            println!("linksave-ext {VERSION} post-sync=1");
            Ok(0)
        }
        Some("post-sync") => post_sync(&args[1..]),
        Some("mods") => Err("mods 运行时尚未迁移到 linksave-ext（阶段 B 后续）".to_string()),
        Some(other) => Err(format!("未知命令 {other:?}\n{USAGE}")),
        None => {
            print!("{USAGE}");
            Ok(2)
        }
    }
}

fn post_sync(args: &[String]) -> Result<i32, String> {
    let options = Options::parse(args)?;
    let mut rep = Reporter::new(options.verbose);
    let client = Client::locate(&options.root, options.config.as_deref())
        .map_err(|error| error.to_string())?;
    let target = client
        .resolve(
            &options.platform,
            &options.emulator,
            &options.game,
            options.rom.as_deref(),
        )
        .map_err(|error| error.to_string())?;
    // Both steps are best-effort: a failure is a warning, not an error, so a
    // broken achievement/playtime file can never affect the save result.
    playtime::sync(&client, &target, &mut rep);
    achievements::sync(&client, &options.root, &mut rep);
    Ok(0)
}

impl Options {
    fn parse(args: &[String]) -> Result<Options, String> {
        let mut platform = None;
        let mut emulator = None;
        let mut game = None;
        let mut root = None;
        let mut config = None;
        let mut rom = None;
        let mut verbose = false;

        let mut iter = args.iter();
        while let Some(arg) = iter.next() {
            let mut value = |flag: &str| -> Result<String, String> {
                iter.next()
                    .cloned()
                    .ok_or_else(|| format!("{flag} 需要一个值"))
            };
            match arg.as_str() {
                "--platform" => platform = Some(value("--platform")?),
                "--emulator" => emulator = Some(value("--emulator")?),
                "--game" => game = Some(value("--game")?),
                "--root" => root = Some(PathBuf::from(value("--root")?)),
                "--config" => config = Some(PathBuf::from(value("--config")?)),
                "--rom" => rom = Some(PathBuf::from(value("--rom")?)),
                "--verbose" | "-v" => verbose = true,
                other => return Err(format!("未知参数 {other:?}")),
            }
        }

        Ok(Options {
            platform: platform.ok_or("缺少 --platform")?,
            emulator: emulator.ok_or("缺少 --emulator")?,
            game: game.ok_or("缺少 --game")?,
            root: root.ok_or("缺少 --root")?,
            config,
            rom,
            verbose,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_post_sync_arguments() {
        let args: Vec<String> = [
            "--platform",
            "GBA",
            "--emulator",
            "mgba",
            "--game",
            "合金弹头",
            "--root",
            "/mnt/sdcard",
            "--verbose",
        ]
        .iter()
        .map(|value| value.to_string())
        .collect();
        let options = Options::parse(&args).unwrap();
        assert_eq!(options.platform, "GBA");
        assert_eq!(options.game, "合金弹头");
        assert_eq!(options.root, PathBuf::from("/mnt/sdcard"));
        assert!(options.verbose);
        assert!(Options::parse(&["--platform".to_string()]).is_err());
    }
}
