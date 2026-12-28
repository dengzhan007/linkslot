//! Cross-version link trust: the policy and the per-pair verdicts.
//!
//! A cross-version link is a gpSP link between two *different* ROMs (Ruby on
//! one handheld, Sapphire on the other).  The session refuses that by default,
//! because two different games may also be two incompatible ones.  This module
//! holds the user-facing answer to "may these two carts try?", and the record
//! of what happened the last time they did.
//!
//! The file is the single source of truth for both the device and the Web
//! manager: the device reloads it before every link, the Web page edits the
//! same file.  Writes go through [`mutate`], which re-reads first, so a Web
//! change and a device verdict cannot clobber each other.
//!
//! ```toml
//! schema = 1
//!
//! [policy]
//! cross_version = "ask"   # off | ask | auto
//!
//! [[pair]]
//! a = "<sha256, the smaller>"
//! b = "<sha256, the larger>"
//! mode = "cable"
//! core = "gpsp"
//! state = "allowed"       # allowed | blocked | pending
//! ```
//!
//! Pairs are keyed by the *sorted* pair of ROM digests, so hosting from the
//! other handheld hits the same record.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Where the file lives, relative to the card root.
pub const CONFIG_REL: &str = "linkSlot/Config/link_trust.toml";

/// The most pairs the file keeps; the oldest `last_at` goes first.
pub const MAX_PAIRS: usize = 64;

const SCHEMA: u32 = 1;

/// The host (frontend) build that wrote an entry.  A verdict is only trusted
/// while the app that produced it is still the one running (a fixed emulator
/// bug must not keep a pair blocked forever), so the version is recorded on
/// every write.  LinkPlay's own crate version is only a fallback: the host
/// installs its version once at startup through [`set_app_version`].
static APP_VERSION: OnceLock<String> = OnceLock::new();

/// Install the running frontend's version string. Only the first call wins.
pub fn set_app_version(version: impl Into<String>) {
    let _ = APP_VERSION.set(version.into());
}

fn app_version() -> &'static str {
    APP_VERSION
        .get()
        .map(String::as_str)
        .unwrap_or(env!("CARGO_PKG_VERSION"))
}

/// What the user asked the device to do with cross-version candidates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Policy {
    /// Never attempt a cross-version link; behave exactly like 1.1.29.
    Off,
    /// Ask once for each new pair of carts (the shipped default).
    #[default]
    Ask,
    /// Attempt every eligible pair without asking; the list is a blocklist.
    Auto,
}

impl Policy {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "off" => Some(Self::Off),
            "ask" => Some(Self::Ask),
            "auto" => Some(Self::Auto),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Ask => "ask",
            Self::Auto => "auto",
        }
    }

    /// Whether a pair with no record at all may be attempted without asking.
    pub fn allows_unknown(self) -> bool {
        matches!(self, Self::Auto)
    }
}

/// What the user (or the automatic record) decided about one pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Known to work; `ask` mode attaches without a question.
    Allowed,
    /// The user marked it incompatible; `auto` refuses it.
    Blocked,
    /// The last attempt has no answer yet; the next one asks about it.
    Pending,
}

impl Verdict {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "allowed" => Some(Self::Allowed),
            "blocked" => Some(Self::Blocked),
            "pending" => Some(Self::Pending),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allowed => "allowed",
            Self::Blocked => "blocked",
            Self::Pending => "pending",
        }
    }
}

/// How a cross-version session ended, as the device can observe it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The two games exchanged netpacket data.
    Data,
    /// Attached, ran, but no game data ever crossed.
    NoData,
    /// The socket dropped before the game was really played.
    Network,
    /// This side answered the consent question with "no".
    Refused,
}

impl Outcome {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "data" => Some(Self::Data),
            "no-data" => Some(Self::NoData),
            "network" => Some(Self::Network),
            "refused" => Some(Self::Refused),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Data => "data",
            Self::NoData => "no-data",
            Self::Network => "network",
            Self::Refused => "refused",
        }
    }
}

/// Two ROM digests in a canonical order.  The order is irrelevant to a link:
/// the pair must be recognised whichever handheld hosts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairId {
    pub a: String,
    pub b: String,
}

impl PairId {
    pub fn new(one: &[u8; 32], other: &[u8; 32]) -> Self {
        let (a, b) = if one <= other {
            (one, other)
        } else {
            (other, one)
        };
        Self {
            a: digest_hex(a),
            b: digest_hex(b),
        }
    }
}

/// One remembered pair.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub pair: PairId,
    pub mode: String,
    pub core: String,
    pub verdict: Verdict,
    pub attempts: u32,
    pub last_at: u64,
    pub last_bytes: u64,
    pub last_secs: u64,
    pub first_data_ms: u64,
    pub outcome: Option<Outcome>,
    /// The player's answer to "did it work?", when they gave one.
    pub user_result: Option<bool>,
    pub note: String,
    pub app: String,
}

impl Entry {
    fn fresh(pair: PairId, mode: &str, core: &str) -> Self {
        Self {
            pair,
            mode: mode.to_string(),
            core: core.to_string(),
            verdict: Verdict::Pending,
            attempts: 0,
            last_at: 0,
            last_bytes: 0,
            last_secs: 0,
            first_data_ms: 0,
            outcome: None,
            user_result: None,
            note: String::new(),
            app: app_version().to_string(),
        }
    }
}

/// The policy plus every remembered pair.
#[derive(Clone, Debug, Default)]
pub struct LinkTrust {
    policy: Policy,
    entries: Vec<Entry>,
}

impl LinkTrust {
    /// Read the file; a missing or unreadable file is the shipped default
    /// (`ask`, no pairs), never an error: a broken list must not stop a link.
    pub fn load(root: &Path) -> Self {
        let path = root.join(CONFIG_REL);
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        let file = match toml::from_str::<File>(&text) {
            Ok(file) => file,
            Err(error) => {
                crate::diag::warn(format!(
                    "link: cross-version trust file corrupt ({}): {error}; starting empty",
                    path.display()
                ));
                return Self::default();
            }
        };
        if file.schema > SCHEMA {
            crate::diag::warn(format!(
                "link: cross-version trust schema {} is newer than {SCHEMA}; reading it empty",
                file.schema
            ));
            return Self::default();
        }
        let policy = Policy::parse(&file.policy).unwrap_or_default();
        let entries = file
            .pairs
            .into_iter()
            .filter_map(Entry::from_file)
            .collect();
        let mut trust = Self { policy, entries };
        trust.trim();
        trust
    }

    pub fn policy(&self) -> Policy {
        self.policy
    }

    pub fn set_policy(&mut self, policy: Policy) {
        self.policy = policy;
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn entry(&self, pair: &PairId) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.pair == *pair)
    }

    /// What `ask` should do with this pair.  A verdict is only trusted for the
    /// app build that wrote it: an app update can fix the emulator, so an old
    /// "blocked" or "pending" is asked about again.  "allowed" survives (the
    /// user saw it work).
    pub fn verdict(&self, pair: &PairId) -> Option<Verdict> {
        let entry = self.entry(pair)?;
        let stale = !entry.app.is_empty() && entry.app != app_version();
        if stale && entry.verdict != Verdict::Allowed {
            return Some(Verdict::Pending);
        }
        Some(entry.verdict)
    }

    /// Count an attempt and stamp it.  Returns the entry so the caller can read
    /// the previous verdict (the dialog text needs it).
    pub fn note_attempt(&mut self, pair: &PairId, mode: &str, core: &str, note: &str) {
        let at = now_secs();
        let index = self.upsert(pair, mode, core);
        let entry = &mut self.entries[index];
        entry.attempts = entry.attempts.saturating_add(1);
        entry.last_at = at;
        entry.app = app_version().to_string();
        if !note.is_empty() {
            entry.note = note.to_string();
        }
    }

    /// Finish an attempt: the bytes/duration evidence plus, when the player
    /// answered, the verdict.
    #[allow(clippy::too_many_arguments)]
    pub fn finish_attempt(
        &mut self,
        pair: &PairId,
        mode: &str,
        core: &str,
        outcome: Outcome,
        bytes: u64,
        secs: u64,
        first_data_ms: u64,
        note: &str,
        verdict: Option<Verdict>,
    ) {
        let at = now_secs();
        let index = self.upsert(pair, mode, core);
        let entry = &mut self.entries[index];
        entry.last_at = at;
        entry.last_bytes = bytes;
        entry.last_secs = secs;
        entry.first_data_ms = first_data_ms;
        entry.outcome = Some(outcome);
        entry.app = app_version().to_string();
        if !note.is_empty() {
            entry.note = note.to_string();
        }
        if let Some(verdict) = verdict {
            entry.verdict = verdict;
            entry.user_result = match verdict {
                Verdict::Allowed => Some(true),
                Verdict::Blocked => Some(false),
                Verdict::Pending => None,
            };
        }
    }

    pub fn set_verdict(&mut self, pair: &PairId, verdict: Verdict) {
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.pair == *pair) {
            entry.verdict = verdict;
            entry.last_at = now_secs();
            entry.app = app_version().to_string();
            entry.user_result = match verdict {
                Verdict::Allowed => Some(true),
                Verdict::Blocked => Some(false),
                Verdict::Pending => None,
            };
        }
    }

    pub fn remove(&mut self, pair: &PairId) -> bool {
        let before = self.entries.len();
        self.entries.retain(|entry| entry.pair != *pair);
        self.entries.len() != before
    }

    fn upsert(&mut self, pair: &PairId, mode: &str, core: &str) -> usize {
        if let Some(index) = self.entries.iter().position(|entry| entry.pair == *pair) {
            self.entries[index].mode = mode.to_string();
            self.entries[index].core = core.to_string();
            return index;
        }
        self.entries.push(Entry::fresh(pair.clone(), mode, core));
        self.entries.len() - 1
    }

    fn trim(&mut self) {
        if self.entries.len() <= MAX_PAIRS {
            return;
        }
        self.entries
            .sort_by_key(|entry| std::cmp::Reverse(entry.last_at));
        self.entries.truncate(MAX_PAIRS);
    }

    fn write(&self, root: &Path) -> std::io::Result<()> {
        let file = self.to_file();
        let text = toml::to_string_pretty(&file)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        atomic_write(&root.join(CONFIG_REL), text.as_bytes())
    }

    fn to_file(&self) -> File {
        File {
            schema: SCHEMA,
            policy: self.policy.as_str().to_string(),
            pairs: self.entries.iter().map(Entry::to_file).collect(),
        }
    }
}

/// Read-modify-write the file and hand the new state back.  Every writer (the
/// device's dialogs and the Web manager) goes through this so the two never
/// undo each other; a failed write is a warning, not a reason to fail a link.
pub fn mutate(root: &Path, change: impl FnOnce(&mut LinkTrust)) -> LinkTrust {
    let mut trust = LinkTrust::load(root);
    change(&mut trust);
    trust.trim();
    if let Err(error) = trust.write(root) {
        crate::diag::warn(format!(
            "link: could not save the cross-version trust ({}): {error}",
            root.join(CONFIG_REL).display()
        ));
    }
    trust
}

/// Unix seconds; only used for ordering and display.
pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

#[derive(Serialize, Deserialize, Default)]
struct File {
    #[serde(default)]
    schema: u32,
    #[serde(default)]
    policy: String,
    #[serde(default)]
    pairs: Vec<PairFile>,
}

#[derive(Serialize, Deserialize, Default)]
struct PairFile {
    #[serde(default)]
    a: String,
    #[serde(default)]
    b: String,
    #[serde(default)]
    mode: String,
    #[serde(default)]
    core: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    attempts: u32,
    #[serde(default)]
    last_at: u64,
    #[serde(default)]
    last_bytes: u64,
    #[serde(default)]
    last_secs: u64,
    #[serde(default)]
    first_data_ms: u64,
    #[serde(default)]
    outcome: String,
    #[serde(default)]
    result: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    app: String,
}

impl Entry {
    fn from_file(pair: PairFile) -> Option<Self> {
        if pair.a.is_empty() || pair.b.is_empty() {
            return None;
        }
        Some(Self {
            pair: PairId {
                a: pair.a,
                b: pair.b,
            },
            mode: if pair.mode.is_empty() {
                "cable".into()
            } else {
                pair.mode
            },
            core: if pair.core.is_empty() {
                "gpsp".into()
            } else {
                pair.core
            },
            verdict: Verdict::parse(&pair.state).unwrap_or(Verdict::Pending),
            attempts: pair.attempts,
            last_at: pair.last_at,
            last_bytes: pair.last_bytes,
            last_secs: pair.last_secs,
            first_data_ms: pair.first_data_ms,
            outcome: Outcome::parse(&pair.outcome),
            user_result: match pair.result.as_str() {
                "ok" => Some(true),
                "fail" => Some(false),
                _ => None,
            },
            note: pair.note,
            app: pair.app,
        })
    }

    fn to_file(&self) -> PairFile {
        PairFile {
            a: self.pair.a.clone(),
            b: self.pair.b.clone(),
            mode: self.mode.clone(),
            core: self.core.clone(),
            state: self.verdict.as_str().into(),
            attempts: self.attempts,
            last_at: self.last_at,
            last_bytes: self.last_bytes,
            last_secs: self.last_secs,
            first_data_ms: self.first_data_ms,
            outcome: self
                .outcome
                .map(|outcome| outcome.as_str().to_string())
                .unwrap_or_default(),
            result: match self.user_result {
                Some(true) => "ok".into(),
                Some(false) => "fail".into(),
                None => String::new(),
            },
            note: self.note.clone(),
            app: self.app.clone(),
        }
    }
}

// ---------------------------------------------------------------------------
// Local helpers (LinkPlay has no dependency on the frontend's store crate)
// ---------------------------------------------------------------------------

/// Lower-case hex of a 32-byte digest.
fn digest_hex(digest: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

static SEQ: AtomicU64 = AtomicU64::new(0);

/// Replace `path` atomically: write a sibling temp file, sync it, rename over
/// the target and sync the directory.  Creates the parent directory first.
fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = temp_path(path);
    match write_then_rename(&tmp, path, bytes) {
        Ok(()) => {}
        Err(error) => {
            let _ = std::fs::remove_file(&tmp);
            return Err(error);
        }
    }
    sync_dir(path);
    Ok(())
}

fn sync_dir(path: &Path) {
    if let Some(dir) = path.parent() {
        if let Ok(d) = std::fs::File::open(dir) {
            let _ = d.sync_all();
            #[cfg(target_os = "linux")]
            unsafe {
                libc::syncfs(std::os::fd::AsRawFd::as_raw_fd(&d));
            }
        }
    }
}

fn write_then_rename(tmp: &Path, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut f = std::fs::File::create(tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(tmp, path)
}

fn temp_path(path: &Path) -> PathBuf {
    const NAME_MAX: usize = 255;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let tail = format!(".{}.{seq}.tmp", std::process::id());
    let mut room = NAME_MAX.saturating_sub(tail.len() + 1).min(name.len());
    while room > 0 && !name.is_char_boundary(room) {
        room -= 1;
    }
    let tmp = format!(".{}{tail}", &name[..room]);
    match path.parent() {
        Some(dir) => dir.join(tmp),
        None => PathBuf::from(tmp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_root() -> std::path::PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "slot-link-trust-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn digest(byte: u8) -> [u8; 32] {
        [byte; 32]
    }

    #[test]
    fn a_pair_does_not_depend_on_which_side_hosts() {
        let forwards = PairId::new(&digest(1), &digest(2));
        let backwards = PairId::new(&digest(2), &digest(1));
        assert_eq!(forwards, backwards);
        assert!(forwards.a < forwards.b, "the pair must be canonical");
    }

    #[test]
    fn the_policy_defaults_to_ask_and_round_trips_every_mode() {
        let root = temp_root();
        let trust = LinkTrust::load(&root);
        assert_eq!(trust.policy(), Policy::Ask);
        assert!(!trust.policy().allows_unknown());

        for (mode, expected) in [
            ("off", Policy::Off),
            ("ask", Policy::Ask),
            ("auto", Policy::Auto),
        ] {
            let trust = mutate(&root, |trust| trust.set_policy(expected));
            assert_eq!(trust.policy(), expected);
            assert_eq!(LinkTrust::load(&root).policy(), expected, "{mode}");
        }
    }

    #[test]
    fn a_missing_or_corrupt_file_loads_as_the_shipped_default() {
        let root = temp_root();
        assert_eq!(LinkTrust::load(&root).policy(), Policy::Ask);
        assert!(LinkTrust::load(&root).entries().is_empty());

        std::fs::create_dir_all(root.join("linkSlot/Config")).unwrap();
        std::fs::write(root.join(CONFIG_REL), b"this is not toml \x00\n").unwrap();
        let trust = LinkTrust::load(&root);
        assert_eq!(trust.policy(), Policy::Ask);
        assert!(trust.entries().is_empty());
    }

    #[test]
    fn the_web_and_the_device_keep_each_others_changes() {
        let root = temp_root();
        let pair = PairId::new(&digest(1), &digest(2));

        mutate(&root, |trust| trust.set_policy(Policy::Auto));
        mutate(&root, |trust| {
            trust.note_attempt(&pair, "cable", "gpsp", "RUBY ↔ SAPP")
        });
        let trust = LinkTrust::load(&root);
        assert_eq!(trust.policy(), Policy::Auto, "the web policy survived");
        assert_eq!(trust.entry(&pair).map(|entry| entry.attempts), Some(1));

        mutate(&root, |trust| trust.set_policy(Policy::Ask));
        let trust = LinkTrust::load(&root);
        assert_eq!(
            trust.verdict(&pair),
            Some(Verdict::Pending),
            "the record survived"
        );
    }

    #[test]
    fn an_old_verdict_is_asked_again_after_an_app_update_but_not_allowed() {
        let root = temp_root();
        let pair = PairId::new(&digest(3), &digest(4));
        mutate(&root, |trust| {
            trust.note_attempt(&pair, "cable", "gpsp", "");
            trust.set_verdict(&pair, Verdict::Blocked);
            // Pretend the verdict came from an older build.
            if let Some(entry) = trust.entries.iter_mut().find(|e| e.pair == pair) {
                entry.app = "0.0.0".into();
            }
        });
        let trust = LinkTrust::load(&root);
        assert_eq!(
            trust.verdict(&pair),
            Some(Verdict::Pending),
            "a fixed emulator must not stay blocked by an old verdict"
        );

        mutate(&root, |trust| {
            trust.set_verdict(&pair, Verdict::Allowed);
            if let Some(entry) = trust.entries.iter_mut().find(|e| e.pair == pair) {
                entry.app = "0.0.0".into();
            }
        });
        assert_eq!(
            LinkTrust::load(&root).verdict(&pair),
            Some(Verdict::Allowed),
            "a pair the user saw work stays allowed"
        );
    }

    #[test]
    fn the_list_keeps_the_newest_pairs_only() {
        let root = temp_root();
        mutate(&root, |trust| {
            for index in 0..(MAX_PAIRS as u64 + 10) {
                let pair = PairId::new(&digest(1), &digest((index % 250) as u8 + 1));
                trust.note_attempt(&pair, "cable", "gpsp", "");
                if let Some(entry) = trust.entries.iter_mut().find(|e| e.pair == pair) {
                    entry.last_at = index;
                }
            }
        });
        let trust = LinkTrust::load(&root);
        assert_eq!(trust.entries().len(), MAX_PAIRS);
        assert!(
            trust.entries().iter().all(|entry| entry.last_at >= 10),
            "the oldest attempts were the ones dropped"
        );
    }

    #[test]
    fn finishing_an_attempt_keeps_the_evidence_and_the_verdict() {
        let root = temp_root();
        let pair = PairId::new(&digest(5), &digest(6));
        mutate(&root, |trust| {
            trust.finish_attempt(
                &pair,
                "cable",
                "gpsp",
                Outcome::NoData,
                0,
                41,
                0,
                "RUBY ↔ SAPP",
                Some(Verdict::Blocked),
            )
        });
        let trust = LinkTrust::load(&root);
        let entry = trust.entry(&pair).expect("the pair was saved");
        assert_eq!(entry.attempts, 0, "finishing is not a new attempt");
        assert_eq!(entry.outcome, Some(Outcome::NoData));
        assert_eq!(entry.last_secs, 41);
        assert_eq!(entry.verdict, Verdict::Blocked);
        assert_eq!(trust.verdict(&pair), Some(Verdict::Blocked));
    }

    #[test]
    fn removing_a_pair_forgets_it() {
        let root = temp_root();
        let pair = PairId::new(&digest(7), &digest(8));
        mutate(&root, |trust| {
            trust.note_attempt(&pair, "cable", "gpsp", "");
            trust.remove(&pair);
        });
        assert!(LinkTrust::load(&root).verdict(&pair).is_none());
    }
}
