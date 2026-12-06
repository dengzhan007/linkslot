//! Reproduce the app's own core-open path headlessly, to find why FBNeo's
//! NeoGeo session reports `serialize_size = 0` in the real app but not in
//! `det_probe`.
//!
//! Usage: `app_probe <root> <platform(Arcade|Neogeo)> <stem>`

use std::path::PathBuf;

use slot_store::{Core, Platform};
use slot_retro::ButtonMask;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 4 {
        eprintln!("usage: app_probe <root> <Arcade|Neogeo> <stem>");
        std::process::exit(2);
    }
    let root = PathBuf::from(&args[1]);
    let platform = match args[2].as_str() {
        "Neogeo" => Platform::Neogeo,
        _ => Platform::Arcade,
    };
    let stem = args[3].clone();
    let resume = args.get(4).map(std::fs::read).and_then(Result::ok);

    let system = Some(root.join("BIOS"));
    if std::env::var_os("PROBE_DOUBLE").is_some() {
        // Open a throw-away instance of the same DLL first.
        let _other = slot::core::open_core_with_system_dir(
            &root,
            Core::Fbneo,
            platform,
            "",
            false,
            None,
            None,
            system.as_deref(),
        );
        println!("second instance opened");
    }
    let mut core = slot::core::open_core_with_system_dir(
        &root,
        Core::Fbneo,
        platform,
        "",
        false,
        None,
        None,
        system.as_deref(),
    )
    .core;

    let rom_path = root
        .join("Games")
        .join(platform.dir_name())
        .join(format!("{stem}.zip"));
    // The app opens the core on the session thread and loads it on the worker
    // thread; do the same here.
    if std::env::var_os("PROBE_WORKER").is_some() {
        // Same start-up through the real EmuHandle, which is what the app uses.
        let ring = std::sync::Arc::new(slot::audio::Ring::new(0));
        let emu = slot::emu::EmuHandle::spawn_with_cheevos(core, rom_path.clone(), ring, None, None, None);
        for _ in 0..200 {
            if emu.state() == slot::emu::CoreState::Ready {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        emu.set_speed(slot::emu::Speed::Normal);
        std::thread::sleep(std::time::Duration::from_millis(1500));
        use slot::persist::Snapshot as _;
        let state = emu.snapshot().state();
        println!(
            "worker state: {:?} published={}",
            state.as_ref().map(|s| s.len()),
            emu.published_count()
        );
        return;
    }
    let _rumble = core.rumble();
    let _net = core.net();
    let worker = std::thread::spawn(move || {
    if let Err(error) = core.load(&rom_path) {
        eprintln!("load failed: {error}");
        return;
    }
    if let Some(state) = resume {
        match core.unserialize(&state) {
            Ok(()) => println!("resume applied"),
            Err(error) => println!("resume failed: {error}"),
        }
    }
    eprintln!("after load: {:?}", core.serialize().map(|s| s.len()));
    for frame in 0..180u32 {
        let pads = if frame % 120 < 20 {
            [ButtonMask(ButtonMask::A), ButtonMask(0), ButtonMask(0), ButtonMask(0)]
        } else {
            [ButtonMask(0); 4]
        };
        core.run_frame_pads(pads);
    }
    match core.serialize() {
        Ok(state) => println!("serialize ok bytes={}", state.len()),
        Err(error) => println!("serialize failed: {error}"),
    }
    });
    worker.join().unwrap();
}
