#[cfg(unix)]
use std::ffi::{c_int, c_ulong, c_void};
use std::fs;
use std::io::Write;
#[cfg(unix)]
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::cpufreq::CpuFreq;
use crate::{Battery, Charge, CpuPerformanceMode, LedState, Platform, RepairResult};

/// 亮度档位上限：0 = 关背光，1..=19 有效（共 20 档，和 `slot_store::BRIGHTNESS_MAX` 一致）。
const TOP_STEP: u32 = 19;

const BACKLIGHT_FLOOR: f64 = 8.0 / 255.0;

const BACKLIGHT_CURVE: f64 = 1.75;

/// PaperPlane 主线 `pwm-backlight` 内核驱动已内置 CIE 1931 感知曲线（实测约 x^2.42）。
/// 用户态改为线性步进避免双重伽马叠加，下限取 15%（`~375/2499`，实机约 `1.0%` PWM）
/// 以保留比 BaseOS（`3.1%`）更暗的夜间低亮档位。
const NONLINEAR_BACKLIGHT_FLOOR: f64 = 0.15;

const DEV_INPUT: &str = "/dev/input";

const RUN_DIR: &str = "/run";

const CARD_LOG: &str = "/data/slot-card.log";

const REPAIR_SCRIPT: &str = "repair.sh";

const FSCK_EXFAT: &str = "fsck.exfat";

const REPAIR_STAGE: &str = "/tmp/slot-repair";

const REPAIR_RESULT: &str = "/data/slot-repair.result";

const WIFI_MODULE: &str = "8821cs";

const WIFI_UNLOAD_WAIT: Duration = Duration::from_secs(5);

const KERNEL_LINES: usize = 40;

pub fn uptime_seconds(s: &str) -> Option<String> {
    let first = s.split_whitespace().next()?;
    if !first.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return None;
    }
    if !first.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(first.to_string())
}

pub fn record_first_frame(run: &Path, uptime: &str) {
    let marker = run.join("boot-first-frame");
    let again = marker.exists();
    if !again {
        let _ = fs::write(&marker, format!("{uptime}\n"));
    }
    let label = if again {
        "first-frame-again"
    } else {
        "first-frame"
    };
    if let Ok(mut f) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(run.join("boot-trace"))
    {
        let _ = writeln!(f, "{uptime} {label}");
    }
}

pub fn trace_first_frame() {
    let Ok(raw) = fs::read_to_string("/proc/uptime") else {
        return;
    };
    let Some(up) = uptime_seconds(&raw) else {
        return;
    };
    record_first_frame(Path::new(RUN_DIR), &up);
}

const EV_FF: u16 = 0x15;
const FF_RUMBLE: u16 = 0x50;
#[cfg(unix)]
const EVIOCSFF: c_ulong = 0x4030_4580;

const DISPDBG_MAX: u32 = 255;

enum Backlight {
    Class(PathBuf),
    Dispdbg(PathBuf),
}

enum Led {
    Multi(PathBuf),
    Mono { dir: PathBuf, max: u32 },
}

pub struct DevicePlatform {
    root: PathBuf,
    sysfs: PathBuf,
    backlight: Option<Backlight>,
    max_brightness: u32,
    backlight_nonlinear: bool,
    battery: Option<PathBuf>,
    rtc: Option<PathBuf>,
    motor: Option<Motor>,
    led: Option<Led>,
    cpufreq: CpuFreq,
    /// PaperPlane's `PAPERPLANE_REQUEST` file: when set, poweroff/reboot are
    /// requested from the PaperPlane boot script instead of running the
    /// `poweroff`/`reboot` commands ourselves.
    paperplane_request: Option<PathBuf>,
}

impl DevicePlatform {
    pub fn new(root: PathBuf) -> Self {
        DevicePlatform::probe(Path::new("/sys"), root)
    }

    pub fn probe(sysfs: &Path, root: PathBuf) -> Self {
        let paperplane = slot_device::paperplane::is_paperplane();
        let class = first_dir(&sysfs.join("class/backlight"), |d| {
            d.join("brightness").is_file()
        });
        let max_brightness = class
            .as_ref()
            .and_then(|d| read_number(&d.join("max_brightness")))
            .unwrap_or(DISPDBG_MAX);
        let backlight_nonlinear = class
            .as_ref()
            .is_some_and(|d| backlight_is_nonlinear(d, paperplane));
        let backlight = match class {
            Some(dir) => Some(Backlight::Class(dir)),
            None => {
                let dbg = sysfs.join("kernel/debug/dispdbg");
                dbg.join("param")
                    .is_file()
                    .then_some(Backlight::Dispdbg(dbg))
            }
        };
        let battery = first_dir(&sysfs.join("class/power_supply"), is_battery);
        let rtc = first_dir(&sysfs.join("class/rtc"), |_| true);
        let motor = Motor::open(sysfs);
        let leds_dir = sysfs.join("class/leds");
        let led = first_dir(&leds_dir, |d| d.join("multi_intensity").is_file())
            .map(Led::Multi)
            .or_else(|| {
                first_dir(&leds_dir, |d| {
                    if !d.join("brightness").is_file() {
                        return false;
                    }
                    let name = d
                        .file_name()
                        .map(|n| n.to_string_lossy().to_ascii_lowercase())
                        .unwrap_or_default();
                    if name.contains("mmc")
                        || name.contains("kbd")
                        || name.contains("rfkill")
                        || name.contains("phy")
                        || name.contains("wlan")
                        || name.contains("bt")
                    {
                        return false;
                    }
                    name.contains("work") || name.contains("green")
                })
                .map(|dir| {
                    let max = read_number(&dir.join("max_brightness")).unwrap_or(255);
                    Led::Mono { dir, max }
                })
            });
        DevicePlatform {
            root,
            sysfs: sysfs.to_path_buf(),
            backlight,
            max_brightness,
            backlight_nonlinear,
            battery,
            rtc,
            motor,
            led,
            cpufreq: CpuFreq::probe(sysfs),
            paperplane_request: slot_device::paperplane::request_path(),
        }
    }

    /// Hand a power request (`poweroff` / `reboot`) to PaperPlane: blank the
    /// panel, sync the card, release the log fds and write the request file;
    /// the boot script performs the action after the frontend exits.  Never
    /// returns.
    ///
    /// `process::exit` below skips KMS/EGL destructors.  Without blanking the
    /// backlight here, the last rendered frame stays visible for the ~1.6 s
    /// PaperPlane takes to stop Wi-Fi and unmount GAMES, which looks like the
    /// frontend froze on its menu even though it has already exited cleanly.
    fn paperplane_request(&mut self, command: &str) -> ! {
        let path = self
            .paperplane_request
            .clone()
            .expect("paperplane_request called without a request file");
        self.set_backlight(0);
        let _ = Command::new("sync").status();
        release_logs();
        if command.trim() == "poweroff" {
            crate::axp::configure_short_press_power_on(Some(&self.root));
        }
        match slot_device::paperplane::write_request(&path, command) {
            Ok(()) => eprintln!(
                "slot: {command}: PaperPlane request written to {}",
                path.display()
            ),
            Err(e) => eprintln!("slot: {command}: PaperPlane request failed: {e}"),
        }
        std::process::exit(0)
    }

    fn breadcrumb_inner(&self, line: &str, sync: bool) {
        use std::io::Write;
        let dir = self.root.join("linkSlot/Logs");
        let _ = fs::create_dir_all(&dir);
        if let Ok(mut f) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("ags-shutdown-trace.log"))
        {
            let _ = writeln!(f, "{} {line}", self.now());
            if sync {
                let _ = f.sync_all();
            }
        }
    }

    fn breadcrumb(&self, line: &str) {
        self.breadcrumb_inner(line, true);
    }

    pub fn trace_boot(&self) {
        // Avoid fsync on the SD card during boot (can stall 400+ ms while the
        // library scan is running); shutdown/restart paths still sync_all().
        self.breadcrumb_inner("boot: platform up, trace working", false);
    }

    pub fn report(&self) -> String {
        let leaf = |p: &Path| {
            p.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.display().to_string())
        };
        let name = |p: &Option<PathBuf>, absent: &str| match p {
            Some(p) => leaf(p),
            None => absent.to_string(),
        };
        let backlight = match &self.backlight {
            Some(Backlight::Class(dir)) => leaf(dir),
            Some(Backlight::Dispdbg(_)) => "dispdbg".to_string(),
            None => "no backlight".to_string(),
        };
        let motor = match &self.motor {
            Some(m) => format!("motor {}", m.name),
            None => "no motor".to_string(),
        };
        format!(
            "backlight {} (0 to {}), battery {}, {}, {motor}",
            backlight,
            self.max_brightness,
            name(&self.battery, "no battery"),
            name(&self.rtc, "no rtc"),
        )
    }
}

fn ran(what: &str, result: std::io::Result<std::process::ExitStatus>) {
    match result {
        Ok(status) if status.success() => eprintln!("slot: {what} ok"),
        Ok(status) => eprintln!("slot: {what} {status}"),
        Err(e) => eprintln!("slot: {what}: {e}"),
    }
}

pub fn has_bit(mask: &str, bit: u16) -> bool {
    let words: Vec<&str> = mask.split_whitespace().collect();
    let from_end = usize::from(bit) / 64;
    let Some(word) = words.len().checked_sub(from_end + 1).map(|i| words[i]) else {
        return false;
    };
    u64::from_str_radix(word, 16).is_ok_and(|w| w >> (bit % 64) & 1 == 1)
}

pub fn rumble_node(sysfs: &Path) -> Option<String> {
    let dir = first_dir(&sysfs.join("class/input"), |node| {
        fs::read_to_string(node.join("device/capabilities/ff"))
            .is_ok_and(|ff| has_bit(&ff, FF_RUMBLE))
    })?;
    Some(dir.file_name()?.to_string_lossy().into_owned())
}

pub fn motor_change(strength: u16, running: bool) -> Option<bool> {
    match (strength > 0, running) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        _ => None,
    }
}

struct Motor {
    node: fs::File,
    name: String,
    id: i16,
    running: bool,
}

#[cfg(unix)]
#[repr(C)]
#[derive(Default)]
struct FfTrigger {
    button: u16,
    interval: u16,
}

#[cfg(unix)]
#[repr(C)]
#[derive(Default)]
struct FfReplay {
    length: u16,
    delay: u16,
}

#[cfg(unix)]
#[repr(C)]
#[derive(Default)]
struct FfRumble {
    strong: u16,
    weak: u16,
}

#[cfg(unix)]
#[repr(C)]
struct FfEffect {
    kind: u16,
    id: i16,
    direction: u16,
    trigger: FfTrigger,
    replay: FfReplay,
    _align: u16,
    rumble: FfRumble,
    _tail: [u8; 28],
}

#[repr(C)]
struct FfEvent {
    sec: i64,
    usec: i64,
    kind: u16,
    code: u16,
    value: i32,
}

#[cfg(unix)]
extern "C" {
    fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
    fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
    fn dup2(old: c_int, new: c_int) -> c_int;
}

#[cfg(unix)]
const F_GETFD: c_int = 1;
#[cfg(unix)]
const F_SETFD: c_int = 2;
#[cfg(unix)]
const FD_CLOEXEC: c_int = 1;

#[cfg(unix)]
fn close_on_exec() {
    let Ok(fds) = fs::read_dir("/proc/self/fd") else {
        return;
    };
    let fds: Vec<c_int> = fds
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
        .filter(|fd| *fd > 2)
        .collect();
    for fd in fds {
        unsafe {
            let flags = fcntl(fd, F_GETFD);
            if flags >= 0 {
                fcntl(fd, F_SETFD, flags | FD_CLOEXEC);
            }
        }
    }
}

#[cfg(not(unix))]
fn close_on_exec() {}

fn unload_wifi() {
    let Ok(mut rmmod) = Command::new("rmmod").arg(WIFI_MODULE).spawn() else {
        return;
    };
    let until = Instant::now() + WIFI_UNLOAD_WAIT;
    while Instant::now() < until {
        if !matches!(rmmod.try_wait(), Ok(None)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn release_logs() {
    #[cfg(unix)]
    if let Ok(null) = fs::OpenOptions::new().write(true).open("/dev/null") {
        unsafe {
            dup2(null.as_raw_fd(), 1);
            dup2(null.as_raw_fd(), 2);
        }
    }
}

fn upload(node: &fs::File, id: i16) -> Option<i16> {
    #[cfg(not(unix))]
    {
        let _ = (node, id);
        None
    }
    #[cfg(unix)]
    {
        let mut effect = FfEffect {
            kind: FF_RUMBLE,
            id,
            direction: 0,
            trigger: FfTrigger::default(),
            replay: FfReplay::default(),
            _align: 0,
            rumble: FfRumble {
                strong: u16::MAX,
                weak: u16::MAX,
            },
            _tail: [0; 28],
        };
        let rc = unsafe {
            ioctl(
                node.as_raw_fd(),
                EVIOCSFF,
                &mut effect as *mut FfEffect as *mut c_void,
            )
        };
        (rc >= 0).then_some(effect.id)
    }
}

impl Motor {
    fn open(sysfs: &Path) -> Option<Motor> {
        let name = rumble_node(sysfs)?;
        let node = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(Path::new(DEV_INPUT).join(&name))
            .map_err(|e| eprintln!("slot: rumble {name}: {e}"))
            .ok()?;
        let Some(id) = upload(&node, -1) else {
            eprintln!("slot: rumble {name}: {}", std::io::Error::last_os_error());
            return None;
        };
        Some(Motor {
            node,
            name,
            id,
            running: false,
        })
    }

    fn play(&mut self, on: bool) {
        if on {
            match upload(&self.node, self.id).or_else(|| upload(&self.node, -1)) {
                Some(id) => self.id = id,
                None => eprintln!(
                    "slot: rumble {}: {}",
                    self.name,
                    std::io::Error::last_os_error()
                ),
            }
        }
        let ev = FfEvent {
            sec: 0,
            usec: 0,
            kind: EV_FF,
            code: self.id as u16,
            value: i32::from(on),
        };
        let bytes = unsafe {
            std::slice::from_raw_parts(&ev as *const FfEvent as *const u8, size_of::<FfEvent>())
        };
        match (&self.node).write_all(bytes) {
            Ok(()) => self.running = on,
            Err(e) => eprintln!("slot: rumble: {e}"),
        }
    }
}

impl Drop for Motor {
    fn drop(&mut self) {
        if self.running {
            self.play(false);
        }
    }
}

fn first_dir(parent: &Path, keep: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let mut names: Vec<PathBuf> = fs::read_dir(parent)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .collect();
    names.sort();
    names.into_iter().find(|p| keep(p))
}

fn is_battery(dir: &Path) -> bool {
    fs::read_to_string(dir.join("type")).is_ok_and(|t| t.trim() == "Battery")
        && dir.join("capacity").is_file()
}

fn read_number(path: &Path) -> Option<u32> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

fn charge_at(dir: &Path) -> Charge {
    let Ok(text) = fs::read_to_string(dir.join("status")) else {
        return Charge::Unknown;
    };
    match text.trim() {
        "Charging" => Charge::Charging,
        "Discharging" => Charge::Discharging,
        "Full" => Charge::Full,
        _ => Charge::Unknown,
    }
}

fn headphones_in(gpio: &str) -> bool {
    gpio.lines()
        .find(|l| l.contains("|Headphone detection"))
        .and_then(|l| l.rsplit_once(')'))
        .is_some_and(|(_, state)| state.split_whitespace().nth(1) == Some("hi"))
}

fn backlight_is_nonlinear(dir: &Path, paperplane: bool) -> bool {
    if paperplane {
        return true;
    }
    fs::read_to_string(dir.join("scale"))
        .is_ok_and(|s| s.trim().eq_ignore_ascii_case("non-linear"))
}

fn backlight_value(step: u8, max: u32, nonlinear_kernel: bool) -> u32 {
    let step = u32::from(step).min(TOP_STEP);
    if step == 0 {
        return 0;
    }
    let t = f64::from(step - 1) / f64::from(TOP_STEP - 1);
    if nonlinear_kernel {
        let floor = (f64::from(max) * NONLINEAR_BACKLIGHT_FLOOR)
            .round()
            .max(1.0);
        let span = f64::from(max) - floor;
        return (floor + span * t).round() as u32;
    }
    let floor = (f64::from(max) * BACKLIGHT_FLOOR).round().max(1.0);
    let span = f64::from(max) - floor;
    (floor + span * t.powf(BACKLIGHT_CURVE)).round() as u32
}

/// Immediately apply a saved brightness step to the panel backlight without
/// probing battery/RTC/motor/LED/cpufreq, so PaperPlane boots drop from
/// U-Boot's 100% default before the BIOS intro or first frame is painted.
pub fn apply_backlight_step(step: u8) {
    let sysfs = Path::new("/sys");
    let paperplane = slot_device::paperplane::is_paperplane();
    let class = first_dir(&sysfs.join("class/backlight"), |d| {
        d.join("brightness").is_file()
    });
    let max_brightness = class
        .as_ref()
        .and_then(|d| read_number(&d.join("max_brightness")))
        .unwrap_or(DISPDBG_MAX);
    let nonlinear = class
        .as_ref()
        .is_some_and(|d| backlight_is_nonlinear(d, paperplane));
    let backlight = match class {
        Some(dir) => Some(Backlight::Class(dir)),
        None => {
            let dbg = sysfs.join("kernel/debug/dispdbg");
            dbg.join("param")
                .is_file()
                .then_some(Backlight::Dispdbg(dbg))
        }
    };
    let Some(backlight) = backlight else {
        return;
    };
    let value = backlight_value(step, max_brightness, nonlinear);
    let write = |file: PathBuf, body: String| {
        if let Err(e) = fs::write(&file, body) {
            eprintln!("slot: {}: {e}", file.display());
        }
    };
    match backlight {
        Backlight::Class(dir) => write(dir.join("brightness"), value.to_string()),
        Backlight::Dispdbg(dir) => {
            write(dir.join("name"), "lcd0".to_string());
            write(dir.join("command"), "setbl".to_string());
            write(dir.join("param"), value.to_string());
            write(dir.join("start"), "1".to_string());
        }
    }
}

impl Platform for DevicePlatform {
    fn headphones(&self) -> bool {
        fs::read_to_string(self.sysfs.join("kernel/debug/gpio")).is_ok_and(|g| headphones_in(&g))
    }

    fn card_read_only(&self) -> bool {
        read_only(&self.root)
    }

    fn card_log(&self) -> Option<PathBuf> {
        // All linkSlot logs live in one directory: `<card>/linkSlot/Logs`.
        // BaseOS had a writable `/data` partition for this; PaperPlane does
        // not, so the card log goes next to the others on GAMES.
        if slot_device::paperplane::is_paperplane() {
            let dir = self.root.join("linkSlot/Logs");
            let _ = fs::create_dir_all(&dir);
            return Some(dir.join("slot-card.log"));
        }
        Some(PathBuf::from(CARD_LOG))
    }

    fn card_kernel_lines(&self) -> Vec<String> {
        Command::new("dmesg")
            .output()
            .map(|o| card_kernel_lines(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or_default()
    }

    fn set_cpu_performance(&mut self, mode: CpuPerformanceMode) {
        self.cpufreq.set(mode);
    }

    fn set_cpu_shelf(&mut self) {
        self.cpufreq.set_shelf();
    }

    fn set_cpu_boost(&mut self) {
        self.cpufreq.set_boost();
    }

    fn set_backlight(&mut self, step: u8) {
        let Some(backlight) = &self.backlight else {
            return;
        };
        let value = backlight_value(step, self.max_brightness, self.backlight_nonlinear);
        let write = |file: PathBuf, body: String| {
            if let Err(e) = fs::write(&file, body) {
                eprintln!("slot: {}: {e}", file.display());
            }
        };
        match backlight {
            Backlight::Class(dir) => write(dir.join("brightness"), value.to_string()),
            Backlight::Dispdbg(dir) => {
                write(dir.join("name"), "lcd0".to_string());
                write(dir.join("command"), "setbl".to_string());
                write(dir.join("param"), value.to_string());
                write(dir.join("start"), "1".to_string());
            }
        }
    }

    fn battery(&self) -> Option<Battery> {
        let dir = self.battery.as_ref()?;
        let percent = read_number(&dir.join("capacity"))?;
        Some(Battery {
            percent: percent.min(100) as u8,
            charge: charge_at(dir),
        })
    }

    fn charge(&self) -> Charge {
        self.battery
            .as_ref()
            .map_or(Charge::Unknown, |dir| charge_at(dir))
    }

    fn set_led(&mut self, state: LedState) {
        let Some(led) = &self.led else {
            return;
        };
        match led {
            Led::Multi(dir) => {
                let (r, g, b) = match state {
                    LedState::Off => (0, 0, 0),
                    LedState::Running | LedState::Charged => (0, 255, 0),
                    LedState::Low => (255, 0, 0),
                    LedState::Charging => (255, 140, 0),
                };
                let _ = fs::write(dir.join("multi_intensity"), format!("{r} {g} {b}\n"));
                let _ = fs::write(dir.join("brightness"), "255\n");
            }
            Led::Mono { dir, max } => {
                let on = !matches!(state, LedState::Off | LedState::Low);
                let value = if on { *max } else { 0 };
                let _ = fs::write(dir.join("brightness"), format!("{value}\n"));
            }
        }
    }

    fn restart(&mut self) -> ! {
        if self.paperplane_request.is_some() {
            self.breadcrumb("restart: handing reboot to PaperPlane");
            self.paperplane_request("reboot");
        }
        self.breadcrumb("restart: reached slot, syncing before the WiFi driver unloads");
        let _ = Command::new("sync").status();
        unload_wifi();
        self.breadcrumb("restart: WiFi driver unloaded or given up on, about to sync");
        let _ = Command::new("sync").status();
        self.breadcrumb("restart: sync returned, about to signal init");
        release_logs();
        // A reboot that never takes leaves the panel dark with the rail still
        // on: try the forceful variants before falling back to a clean power
        // off, so a short press brings the machine back either way.
        let mut tried = Vec::new();
        for (program, args) in [
            ("reboot", &[][..]),
            ("/sbin/reboot", &["-f"][..]),
            ("poweroff", &[][..]),
        ] {
            self.breadcrumb(&format!("restart: trying {program}"));
            match Command::new(program).args(args).status() {
                Ok(status) => {
                    tried.push(format!("{program} {status}"));
                    self.breadcrumb(&format!("restart: {program} returned {status}"));
                }
                Err(error) => {
                    tried.push(format!("{program} {error}"));
                    self.breadcrumb(&format!("restart: {program} failed: {error}"));
                }
            }
            // A real reboot never comes back; give the kernel a moment.
            std::thread::sleep(Duration::from_secs(3));
        }
        eprintln!("slot: restart: nothing worked: {}", tried.join(", "));
        std::thread::sleep(Duration::from_secs(5));
        std::process::exit(0)
    }

    fn repair_card(&mut self) -> ! {
        if self.paperplane_request.is_some() {
            // PaperPlane has no BaseOS repair splash or fsk helper; the card
            // repair flow stays BaseOS-only for now and turns into a restart.
            self.restart()
        }
        let mount = fs::read_to_string("/proc/mounts")
            .ok()
            .and_then(|m| card_mount_in(&m, &self.root));
        match (mount, stage_repair(&self.root, Path::new(REPAIR_STAGE))) {
            (Some(m), Ok(script)) => {
                let _ = (&m, &script);
                close_on_exec();
                #[cfg(unix)]
                {
                    use std::os::unix::process::CommandExt;
                    let e = Command::new("/bin/sh")
                        .arg(&script)
                        .arg(&m.device)
                        .arg(&m.point)
                        .arg(&m.fs)
                        .exec();
                    eprintln!("slot: repair: {e}");
                }
            }
            (None, _) => eprintln!(
                "slot: repair: no block device under {}",
                self.root.display()
            ),
            (_, Err(e)) => eprintln!("slot: repair: {e}"),
        }
        self.restart()
    }

    fn take_repair_result(&mut self) -> Option<RepairResult> {
        take_repair_result(Path::new(REPAIR_RESULT))
    }

    fn poweroff(&mut self) -> ! {
        if self.paperplane_request.is_some() {
            self.breadcrumb("poweroff: handing poweroff to PaperPlane");
            self.paperplane_request("poweroff");
        }
        self.breadcrumb("poweroff: reached slot, syncing before the WiFi driver unloads");
        let _ = Command::new("sync").status();
        unload_wifi();
        self.breadcrumb("poweroff: WiFi driver unloaded or given up on, about to sync");
        let _ = Command::new("sync").status();
        self.breadcrumb("poweroff: sync returned, about to signal init");
        release_logs();
        let _ = Command::new("poweroff").status();
        std::thread::sleep(Duration::from_secs(10));
        std::process::exit(0)
    }

    fn root(&self) -> &Path {
        &self.root
    }

    fn now(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }

    fn set_clock(&mut self, secs: i64) {
        ran(
            "date",
            Command::new("date").arg(format!("-s@{secs}")).status(),
        );
        ran(
            "hwclock",
            Command::new("hwclock").args(["-w", "-u"]).status(),
        );
    }

    fn relink_adb(&mut self) -> bool {
        let gadget = self.sysfs.join("kernel/config/usb_gadget/g1/UDC");
        if !gadget.is_file() {
            return false;
        }
        let Some(udc) = first_dir(&self.sysfs.join("class/udc"), |_| true) else {
            return false;
        };
        let Some(name) = udc.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            return false;
        };
        let _ = fs::write(&gadget, "\n");
        match fs::write(&gadget, &name) {
            Ok(()) => true,
            Err(e) => {
                eprintln!("slot: adb {}: {e}", gadget.display());
                false
            }
        }
    }

    fn set_rumble(&mut self, strength: u16) {
        let Some(motor) = &mut self.motor else {
            return;
        };
        if let Some(on) = motor_change(strength, motor.running) {
            motor.play(on);
        }
    }
}

pub fn read_only(path: &Path) -> bool {
    fs::read_to_string("/proc/mounts").is_ok_and(|m| read_only_in(&m, path))
}

pub fn card_kernel_lines(dmesg: &str) -> Vec<String> {
    let lines: Vec<String> = dmesg
        .lines()
        .filter(|l| {
            let l = l.to_ascii_lowercase();
            l.contains("fat-fs")
                || l.contains("exfat")
                || l.contains("remount")
                || l.contains("i/o error")
                || (l.contains("mmcblk") && (l.contains("error") || l.contains("fail")))
        })
        .map(str::to_owned)
        .collect();
    let skip = lines.len().saturating_sub(KERNEL_LINES);
    lines.into_iter().skip(skip).collect()
}

struct MountLine<'a> {
    device: &'a str,
    point: &'a Path,
    fs: &'a str,
    options: &'a str,
}

fn closest_mount<'a>(mounts: &'a str, path: &Path) -> Option<MountLine<'a>> {
    mounts
        .lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let device = f.next()?;
            let point = Path::new(f.next()?);
            let fs = f.next()?;
            let options = f.next()?;
            path.starts_with(point).then_some(MountLine {
                device,
                point,
                fs,
                options,
            })
        })
        .max_by_key(|m| m.point.as_os_str().len())
}

pub fn read_only_in(mounts: &str, path: &Path) -> bool {
    closest_mount(mounts, path).is_some_and(|m| m.options.split(',').any(|o| o == "ro"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardMount {
    pub device: String,
    pub point: PathBuf,
    pub fs: String,
}

pub fn card_mount_in(mounts: &str, path: &Path) -> Option<CardMount> {
    let m = closest_mount(mounts, path)?;
    m.device.starts_with("/dev/").then(|| CardMount {
        device: m.device.to_owned(),
        point: m.point.to_path_buf(),
        fs: m.fs.to_owned(),
    })
}

pub fn stage_repair(root: &Path, stage: &Path) -> std::io::Result<PathBuf> {
    let shell = root.join(slot_model::layout::SYSTEM_SHELL);
    let bin = root.join(slot_model::layout::SYSTEM_BIN);
    fs::create_dir_all(stage)?;
    let script = stage.join(REPAIR_SCRIPT);
    fs::copy(shell.join(REPAIR_SCRIPT), &script)?;
    let fsck = bin.join(FSCK_EXFAT);
    if fsck.exists() {
        let staged = stage.join(FSCK_EXFAT);
        fs::copy(&fsck, &staged)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&staged, fs::Permissions::from_mode(0o755))?;
        }
    }
    Ok(script)
}

pub fn take_repair_result(file: &Path) -> Option<RepairResult> {
    let text = fs::read_to_string(file).ok()?;
    let _ = fs::remove_file(file);
    Some(match text.trim() {
        "repaired" => RepairResult::Repaired,
        "clean" => RepairResult::Clean,
        _ => RepairResult::Failed,
    })
}
