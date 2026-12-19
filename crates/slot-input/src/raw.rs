use std::fmt;

#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Btn {
    Up,
    Down,
    Left,
    Right,
    A,
    B,
    X,
    Y,
    L1,
    R1,
    L2,
    R2,
    Start,
    Select,
    Menu,
    VolUp,
    VolDown,
    Power,
    Lid,
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum RawEvent {
    Down(Btn),
    Up(Btn),
}

pub type Millis = u64;

/// Where an input event came from.
///
/// The built-in pad is a single source; every external controller is keyed by
/// the stable identity the kernel exposes (`uniq`/`phys`/vendor:product), never
/// by its `/dev/input/eventN` number.  A reconnected Bluetooth pad then keeps
/// its profile and player slot across event-node changes.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum SourceId {
    Builtin,
    External(String),
}

impl SourceId {
    pub fn builtin() -> Self {
        SourceId::Builtin
    }

    pub fn external(key: impl Into<String>) -> Self {
        let mut key = key.into();
        if key.trim().is_empty() {
            key = "hid:unknown".to_string();
        }
        SourceId::External(key)
    }

    pub fn is_builtin(&self) -> bool {
        matches!(self, SourceId::Builtin)
    }

    /// The stable key stored in controller profiles: `builtin` or an external
    /// identity such as `bt:B1:3B:A9:BE:7B:4A`.
    pub fn key(&self) -> &str {
        match self {
            SourceId::Builtin => "builtin",
            SourceId::External(key) => key,
        }
    }
}

impl fmt::Display for SourceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.key())
    }
}

/// Display metadata for a connected source.  `id` is the long-lived identity;
/// the rest is only used to describe the pad and create its first profile.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SourceInfo {
    pub id: SourceId,
    pub name: String,
    pub vendor: u16,
    pub product: u16,
}

impl SourceInfo {
    pub fn builtin() -> Self {
        SourceInfo {
            id: SourceId::builtin(),
            name: "内置手柄".to_string(),
            vendor: 0,
            product: 0,
        }
    }

    pub fn external(id: SourceId, name: impl Into<String>, vendor: u16, product: u16) -> Self {
        SourceInfo {
            id,
            name: name.into(),
            vendor,
            product,
        }
    }

    pub fn is_builtin(&self) -> bool {
        self.id.is_builtin()
    }
}

/// One raw button edge together with the controller that produced it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SourcedEvent {
    pub source: SourceId,
    pub event: RawEvent,
}

/// One analog stick axis.  The value is the kernel's `EV_ABS` value clamped to
/// the libretro `-32768..=32767` range.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum AnalogAxis {
    LeftX,
    LeftY,
    RightX,
    RightY,
}

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct AnalogEvent {
    pub axis: AnalogAxis,
    pub value: i16,
}

/// One analog axis sample together with the controller that produced it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SourcedAnalog {
    pub source: SourceId,
    pub event: AnalogEvent,
}

/// What a source-aware input backend delivers: a controller appearing, one of
/// its button edges, or it going away.  Disconnect is what releases a pad's
/// held buttons, so it is never inferred from silence.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum SourceEvent {
    Connected(SourceInfo),
    Event(SourcedEvent),
    Analog(SourcedAnalog),
    Disconnected(SourceId),
}

pub trait InputSource {
    fn poll(&mut self, now: Millis) -> Vec<RawEvent>;

    /// Source-aware drain.
    ///
    /// The default keeps every existing implementation (host keyboard/mouse
    /// pads, test scripts) on the built-in pad, so `poll` stays the only
    /// method they need.  `DeviceInput` overrides this and tags each node.
    fn poll_events(&mut self, now: Millis) -> Vec<SourceEvent> {
        self.poll(now)
            .into_iter()
            .map(|event| {
                SourceEvent::Event(SourcedEvent {
                    source: SourceId::builtin(),
                    event,
                })
            })
            .collect()
    }

    /// Metadata for a source that is currently connected, when the backend
    /// tracks it independently of the one-shot `Connected` event.
    ///
    /// A raw [`Self::poll`] by one screen may consume the lifecycle event
    /// before a second consumer needs the display name (host mode desktop →
    /// game frontend). Source-aware backends keep this lookup available so the
    /// second consumer can announce the controller by its real name.
    fn source_info(&self, _source: &SourceId) -> Option<SourceInfo> {
        None
    }

    /// All sources the backend currently knows as connected.
    fn known_sources(&self) -> Vec<SourceInfo> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Script(Vec<RawEvent>);

    impl InputSource for Script {
        fn poll(&mut self, _now: Millis) -> Vec<RawEvent> {
            std::mem::take(&mut self.0)
        }
    }

    #[test]
    fn the_default_source_aware_drain_wraps_poll_as_the_builtin_pad() {
        let mut script = Script(vec![RawEvent::Down(Btn::A), RawEvent::Up(Btn::A)]);
        assert_eq!(
            script.poll_events(0),
            vec![
                SourceEvent::Event(SourcedEvent {
                    source: SourceId::builtin(),
                    event: RawEvent::Down(Btn::A),
                }),
                SourceEvent::Event(SourcedEvent {
                    source: SourceId::builtin(),
                    event: RawEvent::Up(Btn::A),
                }),
            ]
        );
    }

    #[test]
    fn external_source_ids_are_stable_keys() {
        let one = SourceId::external("bt:B1:3B:A9:BE:7B:4A");
        let two = SourceId::external("bt:B1:3B:A9:BE:7B:4A");
        assert_eq!(one, two);
        assert_eq!(one.to_string(), "bt:B1:3B:A9:BE:7B:4A");
        assert!(!one.is_builtin());
        assert_eq!(SourceId::builtin().to_string(), "builtin");
    }
}
