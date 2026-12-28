#[cfg(not(feature = "host"))]
mod device_app;
#[cfg(all(not(feature = "host"), unix))]
mod host_dock;
#[cfg(feature = "host")]
mod host_app;

fn main() {
    eprintln!("slot: zh-lcd4-r11: entered main");
    slot::boot_time::mark_version();
    slot::boot_time::mark_identity();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--init-root") {
        let Some(dir) = args.get(1) else {
            eprintln!("slot: --init-root needs a directory");
            std::process::exit(2);
        };
        slot::root::ensure(std::path::Path::new(dir));
        return;
    }
    if args.first().map(String::as_str) == Some("--suspend") {
        // Suspend-to-RAM from the shell/tools: runs PaperPlane's ppwifi/ppbt
        // hooks around the /sys/power/state write (design §4.4).
        match slot::suspend::enter(&slot::suspend::SuspendEnv::current()) {
            Ok(()) => return,
            Err(e) => {
                eprintln!("slot: suspend: {e}");
                std::process::exit(1);
            }
        }
    }
    slot::crash::install();
    slot::diag::install_linkplay_logging();

    if args.first().map(String::as_str) == Some("--host")
        || args.first().map(String::as_str) == Some("--host-restore")
    {
        #[cfg(all(not(feature = "host"), unix))]
        {
            let restore = args.first().map(String::as_str) == Some("--host-restore");
            let code = if restore {
                host_dock::restore_host(&args[1..])
            } else {
                host_dock::run_host(&args[1..])
            };
            std::process::exit(code);
        }
        #[cfg(not(all(not(feature = "host"), unix)))]
        {
            eprintln!("slot: host mode is only available in the Linux device build");
            std::process::exit(2);
        }
    }

    if args.first().map(String::as_str) == Some("--supervise-app") {
        #[cfg(all(not(feature = "host"), unix))]
        {
            std::process::exit(slot::app_supervisor::run(&args[1..]));
        }
        #[cfg(not(all(not(feature = "host"), unix)))]
        {
            eprintln!("slot: --supervise-app is only available in the Linux device build");
            std::process::exit(2);
        }
    }

    #[cfg(feature = "host")]
    host_app::run();

    #[cfg(not(feature = "host"))]
    device_app::run();
}
