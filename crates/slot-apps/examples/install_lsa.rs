//! `.lsa` 安装冒烟工具：把打包脚本产出的应用卡带装进一个临时 root，
//! 再用 `catalog::scan` 复核它出现在货架上且可启动。
//!
//! 用法：
//!   cargo run -p slot-apps --example install_lsa -- <linkSlot-root> <path-to.lsa> [current-version]

use std::path::PathBuf;
use std::process::ExitCode;

use slot_apps::catalog;
use slot_apps::package;

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(root) = args.next() else {
        eprintln!("usage: install_lsa <linkSlot-root> <path-to.lsa> [current-version]");
        return ExitCode::from(2);
    };
    let Some(lsa) = args.next() else {
        eprintln!("usage: install_lsa <linkSlot-root> <path-to.lsa> [current-version]");
        return ExitCode::from(2);
    };
    let current_version = args.next().unwrap_or_else(|| "1.5.1".to_string());
    let root = PathBuf::from(root);
    let lsa = PathBuf::from(lsa);

    let outcome = match package::install_from_file(&root, &lsa, &current_version) {
        Ok(outcome) => outcome,
        Err(error) => {
            eprintln!("[install_lsa] FAILED: {error}");
            return ExitCode::from(1);
        }
    };
    println!(
        "[install_lsa] installed id={} version={} updated={} elf={:?} bytes={}",
        outcome.manifest.id,
        outcome.manifest.version,
        outcome.updated,
        outcome.elf,
        outcome.installed_bytes
    );

    let catalog = catalog::scan(&root, &current_version);
    let Some(entry) = catalog.get(&outcome.manifest.id) else {
        eprintln!(
            "[install_lsa] FAILED: catalog::scan did not find {} (broken={:?})",
            outcome.manifest.id, catalog.broken
        );
        return ExitCode::from(1);
    };
    if !entry.compatible {
        eprintln!("[install_lsa] FAILED: entry is not compatible with linkSlot v{current_version}");
        return ExitCode::from(1);
    }
    match catalog::resolve_program(entry) {
        Ok(program) => println!(
            "[install_lsa] catalog: id={} name={} compatible={} cover={} program={}",
            entry.id,
            entry.manifest.name,
            entry.compatible,
            entry
                .cover
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "<none>".to_string()),
            program.display()
        ),
        Err(error) => {
            eprintln!("[install_lsa] FAILED: resolve_program: {error}");
            return ExitCode::from(1);
        }
    }
    if !catalog.broken.is_empty() {
        eprintln!("[install_lsa] FAILED: broken entries: {:?}", catalog.broken);
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}