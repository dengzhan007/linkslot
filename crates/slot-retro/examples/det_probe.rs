//! Headless determinism probe for one arcade set, modelled on the two-machine
//! link itself.
//!
//! The link never starts both cores from a cold boot: the host serializes its
//! state, the joiner adopts it, and only then do the two run in lockstep.  A
//! cold-boot comparison would therefore flag games whose boot is not
//! byte-identical (some drivers seed something from the host), which the link
//! simply does not care about.
//!
//! So this tool has two phases:
//!
//! * `save <state>` — boot, run to `--at-frame`, write the state there, then
//!   keep running and print signatures (this is the host end);
//! * `load <state>` — boot, adopt the state, run the same scripted inputs and
//!   print signatures (this is the joiner end).
//!
//! Identical signature lines mean the pair stays in lockstep, which is the one
//! property the whitelist claims.
//!
//! Usage: `det_probe <core> <system_dir> <rom> [frames] [--at-frame N] [--save p | --load p]`

use std::path::PathBuf;

use slot_retro::{ButtonMask, LibretroCore, RetroCore};

fn fnv(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes.iter().step_by(8) {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    hash
}

/// A fixed two-player input script: mostly idle, with short bursts on each pad
/// so the joystick paths are exercised.  Both ends must use the same frame
/// numbers, which is why it is a pure function of the frame.
fn script(frame: u64) -> [ButtonMask; 4] {
    let mut p1 = 0u16;
    let mut p2 = 0u16;
    match (frame / 120) % 4 {
        1 => p1 = ButtonMask::A | ButtonMask::RIGHT,
        2 => p2 = ButtonMask::B | ButtonMask::LEFT,
        3 => {
            p1 = ButtonMask::START;
            p2 = ButtonMask::START;
        }
        _ => {}
    }
    [ButtonMask(p1), ButtonMask(p2), ButtonMask(0), ButtonMask(0)]
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 4 {
        eprintln!("usage: det_probe <core> <system_dir> <rom> [frames] [--at-frame N] [--save p | --load p]");
        std::process::exit(2);
    }
    let core_path = PathBuf::from(&args[1]);
    let system = PathBuf::from(&args[2]);
    let rom = PathBuf::from(&args[3]);
    let mut frames: u64 = 900;
    let mut at: u64 = 120;
    let mut save: Option<PathBuf> = None;
    let mut load: Option<PathBuf> = None;
    let mut canvas: Option<(u32, u32)> = None;
    let mut i = 4;
    while i < args.len() {
        match args[i].as_str() {
            "--at-frame" => {
                if let Some(v) = args.get(i + 1).and_then(|v| v.parse().ok()) {
                    at = v;
                }
                i += 2;
            }
            "--save" => {
                save = args.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            "--load" => {
                load = args.get(i + 1).map(PathBuf::from);
                i += 2;
            }
            "--canvas" => {
                if let Some(v) = args.get(i + 1) {
                    if let Some((w, h)) = v.split_once('x') {
                        if let (Ok(w), Ok(h)) = (w.parse(), h.parse()) {
                            canvas = Some((w, h));
                        }
                    }
                }
                i += 2;
            }
            other => {
                if let Ok(v) = other.parse() {
                    frames = v;
                }
                i += 1;
            }
        }
    }

    let mut core = match LibretroCore::open_with(&core_path, &system, &system) {
        Ok(core) => core,
        Err(error) => {
            println!("load_error core: {error}");
            return;
        }
    };
    if let Some((w, h)) = canvas {
        core.set_canvas(w, h);
    }
    if let Err(error) = core.load(&rom) {
        println!("load_error rom: {error}");
        return;
    }

    let started = std::time::Instant::now();
    let mut first = 0u64;
    if let Some(path) = &load {
        let state = match std::fs::read(path) {
            Ok(state) => state,
            Err(error) => {
                println!("load_error state: {error}");
                return;
            }
        };
        if let Err(error) = core.unserialize(&state) {
            println!("load_error state: {error}");
            return;
        }
        first = at;
    }

    for frame in first..frames {
        if frame == at {
            if let Some(path) = &save {
                match core.serialize() {
                    Ok(state) => {
                        if let Err(error) = std::fs::write(path, &state) {
                            println!("save_error {frame}: {error}");
                        }
                    }
                    Err(error) => println!("serialize_error {frame}: {error}"),
                }
            }
        }
        core.run_frame_pads(script(frame));
        if frame % 60 == 59 && frame >= at {
            match core.serialize() {
                Ok(state) => println!("{frame} state={:016x}", fnv(&state)),
                Err(error) => println!("serialize_error {frame}: {error}"),
            }
        }
    }

    let elapsed = started.elapsed().as_secs_f64();
    let fps = if elapsed > 0.0 { frames as f64 / elapsed } else { 0.0 };
    let video = fnv(core.video_xrgb8888());
    println!(
        "done frames={frames} video={video:016x} fps={fps:.0} geom={:?} polled={:#04x}",
        core.video_geom(),
        core.polled_ports()
    );
}
