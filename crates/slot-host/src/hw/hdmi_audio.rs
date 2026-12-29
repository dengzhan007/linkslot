//! HDMI audio bring-up for PaperPlane host mode.
//!
//! The PaperPlane kernel for the H700 models builds the Allwinner sunxi_v2
//! HDMI audio stack as loadable modules (`snd_soc_sunxi_ahub_dam`,
//! `snd_soc_sunxi_ahub`, `snd_soc_sunxi_machine`) and does not load them at
//! boot, so `/proc/asound/cards` only lists the analog `Codec` card and every
//! ALSA open falls back to the handheld speaker.  Loading the three modules
//! binds them to the `ahub_dam_plat` / `ahub1_plat` / `ahub1_mach_hdmi` device
//! tree nodes (`soundcard-mach,name = "HDMI"`) and registers the HDMI PCM
//! card, after which linkSlot's `SLOT_AUDIO_HDMI` device chain and the host
//! cartridge switch effects can open it.
//!
//! Loading is idempotent: when an HDMI card is already listed nothing is
//! executed.  The module directory is looked up under `/lib/modules/<uname>`
//! instead of hard-coding the kernel release.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

/// Modules in dependency order: ahub depends on ahub_dam, the machine driver
/// references both the CPU DAI (ahub) and the HDMI codec's DAI.
pub const HDMI_AUDIO_MODULES: [&str; 3] = [
    "snd_soc_sunxi_ahub_dam",
    "snd_soc_sunxi_ahub",
    "snd_soc_sunxi_machine",
];

const CARDS_PROC: &str = "/proc/asound/cards";
const MODULES_ROOT: &str = "/lib/modules";
const AUDIO_MODULE_SUBDIR: &str = "kernel/sound/soc/sunxi_v2";
const CARD_READY_WAIT: Duration = Duration::from_millis(1000);
const CARD_POLL: Duration = Duration::from_millis(50);

/// Card ids in `/proc/asound/cards` whose id or description mentions HDMI.
///
/// Card lines look like ` 1 [HDMI           ]: simple-card - HDMI` or
/// ` 0 [sun50ihdmi     ]: simple-card - ...`: the index precedes the bracketed
/// id and the description follows the colon after the closing bracket.
pub fn hdmi_card_ids_from_proc(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let Some(open) = line.find('[') else {
            continue;
        };
        let Some(close) = line[open..].find(']') else {
            continue;
        };
        let before = line[..open].trim();
        if before.is_empty() || !before.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let id = line[open + 1..open + close].trim();
        if id.is_empty() {
            continue;
        }
        let rest = line[open + close + 1..]
            .trim_start()
            .trim_start_matches(':')
            .trim();
        let hay = format!("{id} {rest}").to_ascii_lowercase();
        if hay.contains("hdmi") && !out.iter().any(|existing| existing == id) {
            out.push(id.to_string());
        }
    }
    out
}

/// Locate `/lib/modules/<release>/kernel/sound/soc/sunxi_v2` without knowing
/// the exact kernel release string.
fn find_audio_module_dir(modules_root: &Path) -> Option<PathBuf> {
    let entries = fs::read_dir(modules_root).ok()?;
    let mut candidates: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path().join(AUDIO_MODULE_SUBDIR))
        .filter(|dir| dir.is_dir())
        .collect();
    candidates.sort();
    candidates.into_iter().next()
}

/// Run `insmod` on one module.  BusyBox at `/bin/insmod` is the PaperPlane
/// rootfs entry; `/bin/busybox insmod` is the fallback when the symlink is
/// missing.  An already-loaded module ("File exists") counts as success.
fn insmod(module: &Path) -> Result<(), String> {
    let attempts: [(&str, &[&str]); 2] = [
        ("/bin/insmod", &[]),
        ("/bin/busybox", &["insmod"]),
    ];
    let mut last = String::from("insmod unavailable");
    for (program, prefix) in attempts {
        let mut cmd = Command::new(program);
        cmd.args(prefix);
        cmd.arg(module);
        match cmd.output() {
            Ok(output) if output.status.success() => return Ok(()),
            Ok(output) => {
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                if stderr.contains("File exists") {
                    return Ok(());
                }
                last = format!("{program}: {stderr}");
            }
            Err(err) => {
                last = format!("{program}: {err}");
            }
        }
    }
    Err(last)
}

/// Make sure the HDMI sound card exists, loading the Allwinner sunxi_v2 audio
/// modules when `/proc/asound/cards` has no HDMI card yet.  Returns whether an
/// HDMI card is present afterwards.
pub fn ensure_hdmi_audio(log: &mut dyn FnMut(&str)) -> bool {
    let present = || -> Option<Vec<String>> {
        let text = fs::read_to_string(CARDS_PROC).ok()?;
        let ids = hdmi_card_ids_from_proc(&text);
        (!ids.is_empty()).then_some(ids)
    };
    if let Some(ids) = present() {
        log(&format!(
            "host: audio: HDMI sound card already present ({})",
            ids.join(", ")
        ));
        return true;
    }
    let Some(dir) = find_audio_module_dir(Path::new(MODULES_ROOT)) else {
        log("host: audio: sunxi HDMI audio modules not found under /lib/modules");
        return false;
    };
    log(&format!(
        "host: audio: loading HDMI audio modules from {}",
        dir.display()
    ));
    for name in HDMI_AUDIO_MODULES {
        let path = dir.join(format!("{name}.ko"));
        if !path.is_file() {
            log(&format!("host: audio: module missing: {}", path.display()));
            continue;
        }
        match insmod(&path) {
            Ok(()) => log(&format!("host: audio: insmod {name} ok")),
            Err(err) => log(&format!("host: audio: insmod {name} failed: {err}")),
        }
    }
    let deadline = Instant::now() + CARD_READY_WAIT;
    loop {
        if let Some(ids) = present() {
            log(&format!(
                "host: audio: HDMI sound card ready ({})",
                ids.join(", ")
            ));
            return true;
        }
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(CARD_POLL);
    }
    log("host: audio: HDMI sound card did not appear after loading sunxi audio modules");
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hdmi_cards_are_found_by_id_or_description() {
        let mainline = " 0 [Codec          ]: sun4i-codec - H616 Audio Codec\n   h616-audio-codec\n 1 [HDMI           ]: simple-card - HDMI\n";
        assert_eq!(hdmi_card_ids_from_proc(mainline), vec!["HDMI"]);
        let legacy = " 0 [sun50ihdmi     ]: simple-card - sun50i-hdmi\n 1 [sun50iaudio    ]: simple-card - sun50i-audio\n";
        assert_eq!(hdmi_card_ids_from_proc(legacy), vec!["sun50ihdmi"]);
        let only_analog = " 0 [Codec          ]: sun4i-codec - H616 Audio Codec\n   h616-audio-codec\n";
        assert!(hdmi_card_ids_from_proc(only_analog).is_empty());
        assert!(hdmi_card_ids_from_proc("").is_empty());
    }
}
