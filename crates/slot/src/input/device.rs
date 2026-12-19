use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use slot_input::{
    AnalogAxis, AnalogEvent, Btn, InputSource, Millis, RawEvent, SourceEvent, SourceId, SourceInfo,
    SourcedAnalog, SourcedEvent,
};

use super::evdev::{
    abs_info_raw, axis_ordinal, decode, device_name, node_axis_map, node_identity, node_map,
    normalize_analog, pick_devices, to_raw_map, AxisMap, Ev, Hat, PadMap, Triggers, EVENT_BYTES,
    EV_ABS, EV_KEY, EV_SYN,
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

pub struct DeviceInput {
    pending: Arc<Mutex<Vec<SourceEvent>>>,
    hall: Option<PathBuf>,
    lid_shut: Option<bool>,
    next_lid_poll: Millis,
    dev: PathBuf,
    sys: PathBuf,
    trace: Option<Arc<Trace>>,
    known: Arc<Mutex<HashSet<PathBuf>>>,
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
        let input = DeviceInput {
            pending: Arc::new(Mutex::new(Vec::new())),
            hall: find_hall(Path::new(PSY)),
            lid_shut: None,
            next_lid_poll: 0,
            dev: dev.to_path_buf(),
            sys: sys.to_path_buf(),
            trace,
            known: Arc::new(Mutex::new(HashSet::new())),
            sources: Arc::new(Mutex::new(SourceTracker::default())),
            catalog: Arc::new(Mutex::new(HashMap::new())),
            next_scan: 0,
        };
        input.scan();
        input
    }

    /// Open any node that appeared since the last scan.  Bluetooth pads only
    /// create their evdev node after the connection succeeds, which can be
    /// minutes after boot.
    fn scan(&self) {
        for node in pick_devices(&self.dev, &self.sys) {
            {
                let mut known = self.known.lock().unwrap_or_else(|e| e.into_inner());
                if !known.insert(node.clone()) {
                    continue;
                }
            }
            let identity = node_identity(&self.sys, &node);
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
                        &thread_source,
                        &queue,
                        trace.as_deref(),
                        map,
                        axis_map,
                    );
                    known
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&path);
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
                self.known
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&node);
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
    let mut file = match File::open(node) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("slot: input {}: {e}", node.display());
            return;
        }
    };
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

        let map = AxisMap::for_node(PadMap::Vendor, "3c");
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
}
