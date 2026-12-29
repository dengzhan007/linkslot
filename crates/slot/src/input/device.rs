use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use slot_input::{
    AnalogAxis, AnalogEvent, Btn, InputSource, Millis, RawEvent, SourceEvent, SourceId, SourceInfo,
    SourcedAnalog, SourcedEvent,
};

use super::evdev::{
    abs_info_raw, axis_ordinal, decode, device_name, is_menu_code, node_axis_map, node_identity,
    node_map, normalize_analog, pick_devices, to_raw_map, AxisMap, Ev, Hat, NodeIdentity, PadMap,
    Triggers, EVENT_BYTES, EV_ABS, EV_KEY, EV_SYN,
};
use super::trace;

const DEV: &str = "/dev/input";
const SYS: &str = "/sys/class/input";
const PSY: &str = "/sys/class/power_supply";

const LID_POLL_MS: Millis = 150;
const SCAN_MS: Millis = 1_000;

/// Live-node bookkeeping per source.
///
/// One physical pad may expose more than one evdev node (a pad plus a lid or
/// media node), so `Connected` / `Disconnected` are emitted on the 0 -> 1 and
/// 1 -> 0 transitions of the source's node count.  A node going away must not
/// tear down a source another node still feeds.
#[derive(Default)]
struct SourceTracker {
    active: HashMap<SourceId, usize>,
}

impl SourceTracker {
    /// Register a node for `source`; true when it is the source's first one.
    fn opened(&mut self, source: &SourceId) -> bool {
        let count = self.active.entry(source.clone()).or_insert(0);
        *count += 1;
        *count == 1
    }

    /// Unregister a node for `source`; true when the source's last one is gone.
    fn closed(&mut self, source: &SourceId) -> bool {
        let Some(count) = self.active.get_mut(source) else {
            return false;
        };
        *count = count.saturating_sub(1);
        if *count > 0 {
            return false;
        }
        self.active.remove(source);
        true
    }

    #[cfg(test)]
    fn live(&self, source: &SourceId) -> bool {
        self.active.contains_key(source)
    }
}

/// What identifies the kernel input device currently sitting behind an
/// `eventN` path.
///
/// The path alone is not an identity: when Bluetooth reconnects, the kernel
/// can hand the same `eventN` to another pad, and a stale node can linger
/// until sysfs notices it is gone.  The sysfs target, device number and
/// stable source key together tell a live replacement from the same dead node.
#[derive(Clone, Debug, PartialEq, Eq)]
struct NodeFingerprint {
    rdev: Option<u64>,
    sys_device: Option<PathBuf>,
    source: String,
}

#[derive(Clone, Debug)]
struct KnownNode {
    fingerprint: NodeFingerprint,
    token: u64,
}

fn node_fingerprint(sys: &Path, node: &Path, identity: &NodeIdentity) -> NodeFingerprint {
    let sys_device = node
        .file_name()
        .and_then(|name| std::fs::canonicalize(sys.join(name).join("device")).ok());
    NodeFingerprint {
        rdev: node_rdev(node),
        sys_device,
        source: identity.source().to_string(),
    }
}

#[cfg(unix)]
fn node_rdev(node: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(node).ok().map(|meta| meta.rdev())
}

#[cfg(not(unix))]
fn node_rdev(_node: &Path) -> Option<u64> {
    None
}

/// Linux `ENODEV`.  Kept as the literal so the zombie-node tests also cover
/// this branch on hosts without real evdev nodes.
fn is_enodev(err: &std::io::Error) -> bool {
    err.raw_os_error() == Some(19)
}

pub struct DeviceInput {
    pending: Arc<Mutex<Vec<SourceEvent>>>,
    hall: Option<PathBuf>,
    lid_shut: Option<bool>,
    next_lid_poll: Millis,
    dev: PathBuf,
    sys: PathBuf,
    trace: Option<Arc<Trace>>,
    /// Nodes currently owned by a reader thread, or remembered as dead
    /// (`ENODEV`) zombies so the one-second scan does not keep retrying them.
    known: Arc<Mutex<HashMap<PathBuf, KnownNode>>>,
    next_token: AtomicU64,
    sources: Arc<Mutex<SourceTracker>>,
    /// Connected source metadata, independent of the one-shot `Connected`
    /// events in `pending`. Host desktop polling consumes those events before
    /// the game frontend exists; this catalog lets the later consumer recover
    /// the real controller name instead of falling back to `bt:...`.
    catalog: Arc<Mutex<HashMap<SourceId, SourceInfo>>>,
    next_scan: Millis,
}

impl DeviceInput {
    pub fn open(root: &Path) -> Self {
        DeviceInput::open_in(Path::new(DEV), Path::new(SYS), root, trace::enabled())
    }

    pub fn open_in(dev: &Path, sys: &Path, root: &Path, trace: bool) -> Self {
        let trace = trace.then(|| Trace::start(root, dev, sys)).flatten();
        DeviceInput::open_traced(dev, sys, trace)
    }

    fn open_traced(dev: &Path, sys: &Path, trace: Option<Arc<Trace>>) -> Self {
        let input = DeviceInput::new(dev, sys, trace);
        input.scan();
        input
    }

    fn new(dev: &Path, sys: &Path, trace: Option<Arc<Trace>>) -> Self {
        DeviceInput {
            pending: Arc::new(Mutex::new(Vec::new())),
            hall: find_hall(Path::new(PSY)),
            lid_shut: None,
            next_lid_poll: 0,
            dev: dev.to_path_buf(),
            sys: sys.to_path_buf(),
            trace,
            known: Arc::new(Mutex::new(HashMap::new())),
            next_token: AtomicU64::new(1),
            sources: Arc::new(Mutex::new(SourceTracker::default())),
            catalog: Arc::new(Mutex::new(HashMap::new())),
            next_scan: 0,
        }
    }

    /// Open any node that appeared since the last scan.  Bluetooth pads only
    /// create their evdev node after the connection succeeds, which can be
    /// minutes after boot.
    fn scan(&self) {
        self.scan_with(
            |node| File::open(node),
            |node| node_identity(&self.sys, node),
        );
    }

    fn scan_with<O, I>(&self, mut open: O, mut identity_of: I)
    where
        O: FnMut(&Path) -> std::io::Result<File>,
        I: FnMut(&Path) -> NodeIdentity,
    {
        for node in pick_devices(&self.dev, &self.sys) {
            let identity = identity_of(&node);
            let fingerprint = node_fingerprint(&self.sys, &node, &identity);
            let token = self.next_token.fetch_add(1, Ordering::Relaxed);
            {
                let mut known = self.known.lock().unwrap_or_else(|e| e.into_inner());
                if known
                    .get(&node)
                    .is_some_and(|entry| entry.fingerprint == fingerprint)
                {
                    continue;
                }
                known.insert(
                    node.clone(),
                    KnownNode {
                        fingerprint: fingerprint.clone(),
                        token,
                    },
                );
            }

            // Open before publishing anything: a dead node that fails here
            // must never appear in the catalog or as a Connected event.
            let file = match open(&node) {
                Ok(file) => file,
                Err(e) => {
                    self.open_failed(&node, token, &fingerprint, &e, &mut identity_of);
                    continue;
                }
            };

            // The kernel can recycle eventN while we were opening it.  Only
            // publish the source if sysfs still describes the same pad and
            // the same node instance after the open.
            let identity_after = identity_of(&node);
            let fingerprint_after = node_fingerprint(&self.sys, &node, &identity_after);
            if fingerprint_after != fingerprint || identity_after.source() != identity.source() {
                eprintln!(
                    "slot: input {}: node identity changed while opening; retrying",
                    node.display()
                );
                drop(file);
                self.release_known(&node, token);
                continue;
            }

            let source = identity.source();
            let info = identity.source_info();
            let first = self
                .sources
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .opened(&source);
            self.catalog
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(source.clone(), info.clone());
            if first {
                self.pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(SourceEvent::Connected(info));
            }
            eprintln!(
                "slot: input {} ({}, source {})",
                node.display(),
                device_name(&self.sys, &node),
                source
            );
            quicken_poll(&self.sys, &node);
            let queue = self.pending.clone();
            let known = self.known.clone();
            let sources = self.sources.clone();
            let catalog = self.catalog.clone();
            let trace = self.trace.clone();
            let map = node_map(&self.sys, &node);
            let axis_map = node_axis_map(&self.sys, &node, map);
            let name = node.display().to_string();
            let path = node.clone();
            let thread_source = source.clone();
            let spawned = std::thread::Builder::new()
                .name(format!("slot-input-{name}"))
                .spawn(move || {
                    read_node(
                        &path,
                        file,
                        &thread_source,
                        &queue,
                        trace.as_deref(),
                        map,
                        axis_map,
                    );
                    {
                        let mut known = known.lock().unwrap_or_else(|e| e.into_inner());
                        if known.get(&path).is_some_and(|entry| entry.token == token) {
                            known.remove(&path);
                        }
                    }
                    let last = sources
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .closed(&thread_source);
                    if last {
                        catalog
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .remove(&thread_source);
                        queue
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .push(SourceEvent::Disconnected(thread_source));
                    }
                });
            if let Err(e) = spawned {
                eprintln!("slot: input {name}: {e}");
                self.release_known(&node, token);
                if self
                    .sources
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .closed(&source)
                {
                    self.catalog
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&source);
                    self.pending
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push(SourceEvent::Disconnected(source));
                }
            }
        }
    }

    fn open_failed<I>(
        &self,
        node: &Path,
        token: u64,
        before: &NodeFingerprint,
        err: &std::io::Error,
        identity_of: &mut I,
    ) where
        I: FnMut(&Path) -> NodeIdentity,
    {
        eprintln!("slot: input {}: {err}", node.display());
        let identity_after = identity_of(node);
        let fingerprint_after = node_fingerprint(&self.sys, node, &identity_after);
        if is_enodev(err) && fingerprint_after == *before {
            // A real dead node: keep the known entry so future scans skip it
            // until its sysfs device or device number changes.
            return;
        }
        self.release_known(node, token);
    }

    fn release_known(&self, node: &Path, token: u64) {
        let mut known = self.known.lock().unwrap_or_else(|e| e.into_inner());
        if known.get(node).is_some_and(|entry| entry.token == token) {
            known.remove(node);
        }
    }
}

const POLL_MS: u32 = 10;

fn quicken_poll(sys: &Path, node: &Path) {
    let Some(name) = node.file_name() else {
        return;
    };
    let attr = sys.join(name).join("device/poll");
    let Some(now) = std::fs::read_to_string(&attr)
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
    else {
        return;
    };
    if now > POLL_MS {
        match std::fs::write(&attr, POLL_MS.to_string()) {
            Ok(()) => eprintln!(
                "slot: input {}: poll {now} ms -> {POLL_MS} ms",
                node.display()
            ),
            Err(e) => eprintln!("slot: input {}: poll: {e}", node.display()),
        }
    }
}

const STICK_PRESS: i32 = 10_000;
const STICK_RELEASE: i32 = 6_500;

/// Many emulated games are digital-only, so the physical left stick also drives
/// the D-pad.  A small hysteresis window avoids direction chatter at the edge.
#[derive(Default)]
struct StickDpad {
    left: bool,
    right: bool,
    up: bool,
    down: bool,
}

impl StickDpad {
    fn feed(&mut self, axis: AnalogAxis, value: i16) -> Vec<RawEvent> {
        let mut out = Vec::new();
        match axis {
            AnalogAxis::LeftX => {
                if value < 0 {
                    set_dpad(&mut out, &mut self.right, false, Btn::Right);
                    let active = self.left;
                    let want = i32::from(value).abs() >= threshold(active);
                    set_dpad(&mut out, &mut self.left, want, Btn::Left);
                } else if value > 0 {
                    set_dpad(&mut out, &mut self.left, false, Btn::Left);
                    let active = self.right;
                    let want = i32::from(value) >= threshold(active);
                    set_dpad(&mut out, &mut self.right, want, Btn::Right);
                } else {
                    set_dpad(&mut out, &mut self.left, false, Btn::Left);
                    set_dpad(&mut out, &mut self.right, false, Btn::Right);
                }
            }
            AnalogAxis::LeftY => {
                if value < 0 {
                    set_dpad(&mut out, &mut self.down, false, Btn::Down);
                    let active = self.up;
                    let want = i32::from(value).abs() >= threshold(active);
                    set_dpad(&mut out, &mut self.up, want, Btn::Up);
                } else if value > 0 {
                    set_dpad(&mut out, &mut self.up, false, Btn::Up);
                    let active = self.down;
                    let want = i32::from(value) >= threshold(active);
                    set_dpad(&mut out, &mut self.down, want, Btn::Down);
                } else {
                    set_dpad(&mut out, &mut self.up, false, Btn::Up);
                    set_dpad(&mut out, &mut self.down, false, Btn::Down);
                }
            }
            AnalogAxis::RightX | AnalogAxis::RightY => {}
        }
        out
    }
}

fn threshold(active: bool) -> i32 {
    if active {
        STICK_RELEASE
    } else {
        STICK_PRESS
    }
}

fn set_dpad(out: &mut Vec<RawEvent>, active: &mut bool, want: bool, btn: Btn) {
    if *active != want {
        *active = want;
        out.push(if want {
            RawEvent::Down(btn)
        } else {
            RawEvent::Up(btn)
        });
    }
}

fn read_node(
    node: &Path,
    mut file: File,
    source: &SourceId,
    queue: &Mutex<Vec<SourceEvent>>,
    trace: Option<&Trace>,
    map: PadMap,
    axis_map: AxisMap,
) {
    let label = node
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| node.display().to_string());
    let mut hat = Hat::default();
    let mut triggers = Triggers::default();
    let mut stick_dpad = StickDpad::default();
    let analog_info = [
        axis_map
            .raw_for(AnalogAxis::LeftX)
            .and_then(|code| abs_info_raw(&file, code))
            .unwrap_or_default(),
        axis_map
            .raw_for(AnalogAxis::LeftY)
            .and_then(|code| abs_info_raw(&file, code))
            .unwrap_or_default(),
        axis_map
            .raw_for(AnalogAxis::RightX)
            .and_then(|code| abs_info_raw(&file, code))
            .unwrap_or_default(),
        axis_map
            .raw_for(AnalogAxis::RightY)
            .and_then(|code| abs_info_raw(&file, code))
            .unwrap_or_default(),
    ];
    let mut buf = [0u8; EVENT_BYTES * 16];
    loop {
        let read = match file.read(&mut buf) {
            Ok(0) => return,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => {
                eprintln!("slot: input {}: {e}", node.display());
                return;
            }
        };
        let mut events = Vec::new();
        let mut analog = Vec::new();
        for ev in buf[..read].chunks_exact(EVENT_BYTES).filter_map(decode) {
            if crate::menu_diag::enabled() && ev.kind == EV_KEY && is_menu_code(ev.code, map) {
                crate::menu_diag::log(
                    "raw-evdev",
                    format!(
                        "node={label} source={source} code=0x{:x} value={} map={map:?}",
                        ev.code, ev.value
                    ),
                );
            }
            if let Some(trace) = trace {
                trace.event(&label, ev);
            }
            if (ev.kind == EV_KEY && ev.value == 1) || (ev.kind == EV_ABS && ev.value != 0) {
                crate::latency::read();
            }
            if ev.kind == EV_ABS {
                if let Some(axis) = axis_map.analog(ev.code) {
                    let value = normalize_analog(ev.value, analog_info[axis_ordinal(axis)]);
                    events.extend(stick_dpad.feed(axis, value));
                    analog.push(SourceEvent::Analog(SourcedAnalog {
                        source: source.clone(),
                        event: AnalogEvent { axis, value },
                    }));
                    continue;
                }
            }
            match ev.kind {
                EV_ABS => {
                    events.extend(hat.feed(ev));
                    if map == PadMap::Standard {
                        events.extend(triggers.feed(ev));
                    }
                }
                _ => events.extend(to_raw_map(ev, map)),
            }
        }
        if events.is_empty() && analog.is_empty() {
            continue;
        }
        let mut queue = queue.lock().unwrap_or_else(|e| e.into_inner());
        queue.extend(events.into_iter().map(|event| {
            // The lid switch belongs to the built-in chassis, whichever node
            // happens to report it.
            let source = if matches!(event, RawEvent::Down(Btn::Lid) | RawEvent::Up(Btn::Lid)) {
                SourceId::builtin()
            } else {
                source.clone()
            };
            SourceEvent::Event(SourcedEvent { source, event })
        }));
        queue.extend(analog);
    }
}

struct Trace {
    out: Mutex<File>,
    began: Instant,
}

impl Trace {
    fn start(root: &Path, dev: &Path, sys: &Path) -> Option<Arc<Trace>> {
        let path = root.join(trace::TRACE_FILE);
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let mut file = match File::create(&path) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("slot: {}: {e}", path.display());
                return None;
            }
        };
        for line in trace::survey(dev, sys) {
            let _ = writeln!(file, "{line}");
        }
        let _ = writeln!(file, "--");
        let _ = file.flush();
        Some(Arc::new(Trace {
            out: Mutex::new(file),
            began: Instant::now(),
        }))
    }

    fn event(&self, node: &str, ev: Ev) {
        if ev.kind == EV_SYN {
            return;
        }
        let line = trace::event_line(node, self.began.elapsed().as_millis(), ev);
        let mut out = self.out.lock().unwrap_or_else(|e| e.into_inner());
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
    }
}

impl DeviceInput {
    fn read_lid(&self) -> Option<bool> {
        let raw = std::fs::read_to_string(self.hall.as_ref()?).ok()?;
        match raw.trim() {
            "0" => Some(true),
            "1" => Some(false),
            _ => None,
        }
    }
}

impl InputSource for DeviceInput {
    fn poll(&mut self, now: Millis) -> Vec<RawEvent> {
        self.poll_events(now)
            .into_iter()
            .filter_map(|event| match event {
                SourceEvent::Event(sourced) => Some(sourced.event),
                _ => None,
            })
            .collect()
    }

    fn poll_events(&mut self, now: Millis) -> Vec<SourceEvent> {
        if now >= self.next_scan {
            self.next_scan = now + SCAN_MS;
            self.scan();
        }
        let mut out = std::mem::take(&mut *self.pending.lock().unwrap_or_else(|e| e.into_inner()));
        if self.hall.is_some() && now >= self.next_lid_poll {
            self.next_lid_poll = now + LID_POLL_MS;
            if let Some(shut) = self.read_lid() {
                if self.lid_shut != Some(shut) {
                    self.lid_shut = Some(shut);
                    out.push(SourceEvent::Event(SourcedEvent {
                        source: SourceId::builtin(),
                        event: if shut {
                            RawEvent::Down(Btn::Lid)
                        } else {
                            RawEvent::Up(Btn::Lid)
                        },
                    }));
                }
            }
        }
        out
    }

    fn source_info(&self, source: &SourceId) -> Option<SourceInfo> {
        self.catalog
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(source)
            .cloned()
    }

    fn known_sources(&self) -> Vec<SourceInfo> {
        self.catalog
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect()
    }
}

fn find_hall(psy: &Path) -> Option<PathBuf> {
    let mut supplies: Vec<PathBuf> = std::fs::read_dir(psy)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .collect();
    supplies.sort();
    supplies
        .into_iter()
        .map(|d| d.join("hallkey"))
        .find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_pad_with_two_nodes_connects_once_and_disconnects_once() {
        let mut tracker = SourceTracker::default();
        let pad = SourceId::external("bt:B1:3B:A9:BE:7B:4A");
        assert!(tracker.opened(&pad));
        assert!(!tracker.opened(&pad), "a second node re-announced the pad");
        assert!(!tracker.closed(&pad), "one node leaving dropped the pad");
        assert!(tracker.live(&pad));
        assert!(tracker.closed(&pad));
        assert!(!tracker.live(&pad));
    }

    #[test]
    fn nodes_of_different_sources_do_not_touch_each_other() {
        let mut tracker = SourceTracker::default();
        let builtin = SourceId::builtin();
        let pad = SourceId::external("bt:aa:bb:cc:dd:ee:ff");
        assert!(tracker.opened(&builtin));
        assert!(tracker.opened(&pad));
        assert!(tracker.closed(&builtin), "the builtin node's last edge");
        assert!(
            tracker.live(&pad),
            "the builtin node leaving dropped the pad"
        );
        assert!(tracker.closed(&pad));
        assert!(!tracker.closed(&builtin), "already gone twice");
        assert!(!tracker.live(&builtin));
    }

    #[test]
    fn closing_an_unknown_node_is_not_a_disconnect() {
        let mut tracker = SourceTracker::default();
        assert!(!tracker.closed(&SourceId::external("bt:unknown")));
    }

    #[test]
    fn the_left_stick_also_drives_the_dpad_with_hysteresis() {
        let mut stick = StickDpad::default();
        assert_eq!(
            stick.feed(AnalogAxis::LeftX, STICK_PRESS as i16),
            [RawEvent::Down(Btn::Right)]
        );
        assert!(stick
            .feed(AnalogAxis::LeftX, (STICK_RELEASE + 1) as i16)
            .is_empty());
        assert_eq!(
            stick.feed(AnalogAxis::LeftX, -(STICK_PRESS as i16)),
            [RawEvent::Up(Btn::Right), RawEvent::Down(Btn::Left)]
        );
        assert_eq!(stick.feed(AnalogAxis::LeftX, 0), [RawEvent::Up(Btn::Left)]);
        assert_eq!(
            stick.feed(AnalogAxis::LeftY, -(STICK_PRESS as i16)),
            [RawEvent::Down(Btn::Up)]
        );
        assert!(stick.feed(AnalogAxis::RightX, 30_000).is_empty());
        assert!(stick.feed(AnalogAxis::RightY, -30_000).is_empty());
        assert_eq!(stick.feed(AnalogAxis::LeftY, 0), [RawEvent::Up(Btn::Up)]);
    }

    #[test]
    fn rotated_h700_axes_drive_analog_and_the_dpad_fallback() {
        use crate::input::evdev::{AbsInfo, AxisMap, PadMap, ABS_RX, ABS_RY, ABS_RZ, ABS_Z};

        let map = AxisMap::for_node(PadMap::PaperPlane, "3c");
        let info = AbsInfo {
            minimum: -4096,
            maximum: 4096,
            flat: 32,
        };
        let mut stick = StickDpad::default();

        let x = map.analog(ABS_Z).expect("raw Z is the left X axis");
        assert_eq!(x, AnalogAxis::LeftX);
        let full = normalize_analog(4096, info);
        assert_eq!(full, i16::MAX);
        assert_eq!(
            stick.feed(x, full),
            [RawEvent::Down(Btn::Right)],
            "pushing the rotated left stick right must act as Right"
        );
        assert_eq!(
            stick.feed(x, normalize_analog(-4096, info)),
            [RawEvent::Up(Btn::Right), RawEvent::Down(Btn::Left)]
        );
        assert_eq!(
            stick.feed(x, normalize_analog(0, info)),
            [RawEvent::Up(Btn::Left)]
        );

        let y = map.analog(ABS_RX).expect("raw RX is the left Y axis");
        assert_eq!(y, AnalogAxis::LeftY);
        assert_eq!(
            stick.feed(y, normalize_analog(4096, info)),
            [RawEvent::Down(Btn::Down)]
        );
        assert_eq!(
            stick.feed(y, normalize_analog(0, info)),
            [RawEvent::Up(Btn::Down)]
        );

        assert_eq!(map.analog(ABS_RY), Some(AnalogAxis::RightX));
        assert_eq!(map.analog(ABS_RZ), Some(AnalogAxis::RightY));
        assert!(
            stick
                .feed(AnalogAxis::RightX, normalize_analog(4096, info))
                .is_empty(),
            "the right stick must not add a second D-pad direction"
        );
    }

    fn write_file(path: &Path, body: &str) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, body).unwrap();
    }

    fn write_pad_attrs(device: &Path, uniq: &str) {
        write_file(&device.join("name"), "Xbox Wireless Controller\n");
        write_file(&device.join("uniq"), uniq);
        write_file(&device.join("phys"), "cc:98:8b:11:22:33\n");
        write_file(&device.join("id/vendor"), "045e\n");
        write_file(&device.join("id/product"), "0b13\n");
        // BTN_SOUTH / 0x130 in the kernel's capability bitmap layout.
        write_file(&device.join("capabilities/key"), "1000000000000 0 0 0 0\n");
        write_file(&device.join("capabilities/abs"), "0\n");
    }

    fn external_pad_fixture(uniq: &str) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let dev = d.path().join("dev/input");
        let sys = d.path().join("sys/class/input");
        write_file(&dev.join("event4"), "");
        write_pad_attrs(&sys.join("event4/device"), uniq);
        (d, dev, sys)
    }

    fn queued(input: &DeviceInput) -> Vec<SourceEvent> {
        std::mem::take(&mut *input.pending.lock().unwrap())
    }

    #[test]
    fn a_failed_open_never_advertises_the_source() {
        let (_d, dev, sys) = external_pad_fixture("b1:3b:a9:be:7b:4a\n");
        let input = DeviceInput::new(&dev, &sys, None);
        let node = dev.join("event4");
        let source = node_identity(&sys, &node).source();
        let mut opens = 0;

        input.scan_with(
            |_| {
                opens += 1;
                Err(std::io::Error::from_raw_os_error(5))
            },
            |node| node_identity(&sys, node),
        );
        assert_eq!(opens, 1);
        assert!(queued(&input).is_empty(), "a failed open emitted Connected");
        assert!(
            input.known_sources().is_empty(),
            "a failed open entered the controller catalog"
        );
        assert!(!input.sources.lock().unwrap().live(&source));

        // A non-ENODEV error is retried on the next scan instead of being
        // permanently remembered as a zombie.
        input.scan_with(
            |_| {
                opens += 1;
                Err(std::io::Error::from_raw_os_error(5))
            },
            |node| node_identity(&sys, node),
        );
        assert_eq!(opens, 2);
        assert!(queued(&input).is_empty());
    }

    #[test]
    fn a_zombie_node_is_retried_only_after_its_fingerprint_changes() {
        let (_d, dev, sys) = external_pad_fixture("b1:3b:a9:be:7b:4a\n");
        let input = DeviceInput::new(&dev, &sys, None);
        let mut opens = 0;

        // First open discovers a dead node and remembers its fingerprint.
        input.scan_with(
            |_| {
                opens += 1;
                Err(std::io::Error::from_raw_os_error(19))
            },
            |node| node_identity(&sys, node),
        );
        assert_eq!(opens, 1);
        assert!(queued(&input).is_empty());
        assert!(input.known_sources().is_empty());

        // Same eventN, same sysfs device and same MAC: do not retry or report
        // it as a new controller every second.
        input.scan_with(
            |_| {
                opens += 1;
                Err(std::io::Error::from_raw_os_error(19))
            },
            |node| node_identity(&sys, node),
        );
        assert_eq!(opens, 1, "the zombie node was retried on every scan");
        assert!(queued(&input).is_empty());

        // The kernel reused event4 for another pad: the fingerprint changes,
        // so the new device gets one fresh attempt.
        write_file(&sys.join("event4/device/uniq"), "eb:f8:1c:43:3d:7f\n");
        input.scan_with(
            |_| {
                opens += 1;
                Err(std::io::Error::from_raw_os_error(19))
            },
            |node| node_identity(&sys, node),
        );
        assert_eq!(opens, 2);
    }

    #[test]
    fn a_node_that_changes_identity_while_opening_is_not_registered_to_the_old_source() {
        let (_d, dev, sys) = external_pad_fixture("b1:3b:a9:be:7b:4a\n");
        let input = DeviceInput::new(&dev, &sys, None);
        let node = dev.join("event4");
        let old_source = node_identity(&sys, &node).source();
        let new_source = SourceId::external("bt:eb:f8:1c:43:3d:7f");
        let mut opens = 0;

        input.scan_with(
            |node| {
                opens += 1;
                let file = File::open(node)?;
                // Simulate eventN being recycled between the identity read
                // and the successful open of the old node.
                write_file(&sys.join("event4/device/uniq"), "eb:f8:1c:43:3d:7f\n");
                Ok(file)
            },
            |node| node_identity(&sys, node),
        );
        assert_eq!(opens, 1);
        assert!(queued(&input).is_empty());
        assert!(input.known_sources().is_empty());
        assert!(!input.sources.lock().unwrap().live(&old_source));
        assert!(!input.sources.lock().unwrap().live(&new_source));

        // The mismatched attempt also released the known entry, so the next
        // scan tries the node again under its new identity.
        input.scan_with(
            |_| {
                opens += 1;
                Err(std::io::Error::from_raw_os_error(19))
            },
            |node| node_identity(&sys, node),
        );
        assert_eq!(opens, 2, "the rejected node stayed in known");
    }

    #[test]
    fn a_stale_reader_cannot_forget_a_newer_owner_of_the_same_event_node() {
        let d = tempfile::tempdir().unwrap();
        let dev = d.path().join("dev/input");
        let sys = d.path().join("sys/class/input");
        let input = DeviceInput::new(&dev, &sys, None);
        let node = dev.join("event4");
        let fingerprint = NodeFingerprint {
            rdev: Some(42),
            sys_device: None,
            source: "bt:b1:3b:a9:be:7b:4a".to_string(),
        };
        input.known.lock().unwrap().insert(
            node.clone(),
            KnownNode {
                fingerprint,
                token: 2,
            },
        );

        input.release_known(&node, 1);
        assert!(
            input.known.lock().unwrap().contains_key(&node),
            "the old reader removed the new registration for the reused eventN"
        );
        input.release_known(&node, 2);
        assert!(!input.known.lock().unwrap().contains_key(&node));
    }

    #[cfg(unix)]
    #[test]
    fn a_new_sysfs_target_changes_the_node_fingerprint() {
        use std::os::unix::fs::symlink;

        let (d, dev, sys) = external_pad_fixture("b1:3b:a9:be:7b:4a\n");
        let device = sys.join("event4/device");
        let old = d.path().join("input20");
        let new = d.path().join("input21");
        std::fs::rename(&device, &old).unwrap();
        write_pad_attrs(&new, "b1:3b:a9:be:7b:4a\n");

        symlink(&old, &device).unwrap();
        let node = dev.join("event4");
        let old_id = node_identity(&sys, &node);
        let old_fp = node_fingerprint(&sys, &node, &old_id);

        std::fs::remove_file(&device).unwrap();
        symlink(&new, &device).unwrap();
        let new_id = node_identity(&sys, &node);
        let new_fp = node_fingerprint(&sys, &node, &new_id);

        assert_eq!(
            old_id.source(),
            new_id.source(),
            "the same MAC should keep the same controller source"
        );
        assert_ne!(
            old_fp, new_fp,
            "a new sysfs input device behind the same eventN must look different"
        );
    }
}
