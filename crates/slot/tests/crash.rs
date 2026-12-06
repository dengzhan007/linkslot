#![cfg(unix)]
// The crash handler is a Unix signal trampoline; this test only exists there.
use std::os::unix::process::ExitStatusExt;
use std::process::Command;

const CHILD: &str = "SLOT_CRASH_CHILD";

#[test]
fn a_crash_says_where_it_happened_and_still_dies_by_its_signal() {
    if std::env::var_os(CHILD).is_some() {
        slot::crash::install();
        std::thread::Builder::new()
            .name("slot-emu".into())
            .spawn(|| unsafe { std::ptr::read_volatile(8 as *const u8) })
            .unwrap()
            .join()
            .ok();
        return;
    }
    let out = Command::new(std::env::current_exe().unwrap())
        .args([
            "a_crash_says_where_it_happened_and_still_dies_by_its_signal",
            "--exact",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&out.stderr);
    let line = log
        .lines()
        .find(|l| l.starts_with("slot: crash: "))
        .unwrap_or_else(|| panic!("no crash line in the log:\n{log}"));
    assert!(
        line.contains("SIGSEGV") || line.contains("SIGBUS"),
        "{line}"
    );
    // The handler runs async-signal-safe now: it reports the numeric thread
    // id and the raw pc/lr instead of `pthread_getname_np` + `dladdr`, and
    // those addresses get symbolised offline (`addr2line`).
    assert!(line.contains("in thread "), "{line}");
    assert!(line.contains("addr 0x8 "), "{line}");
    assert!(line.contains(" pc 0x"), "{line}");
    assert!(
        matches!(out.status.signal(), Some(11) | Some(10)),
        "the process did not die by its signal, so no core is kept: {:?}",
        out.status
    );
}
