//! Display state stored alongside the sessions it describes.
use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::{quarantine_file, write_atomic, AgentSessionId, FileAccess, FileLock};

use serde_json::{json, Map, Value};

pub(crate) const TUI_STATE_FILE: &str = "tui-state.json";
const MAX_STATE_BYTES: u64 = 1024 * 1024;
/// The most sessions whose last showing is kept; the oldest go first.
const MAX_SEEN: usize = 2000;

use hanafubuki_agent_client_types::record_selection;
pub use hanafubuki_agent_client_types::AgentsMarks;

struct StateFile {
    path: PathBuf,
    /// The file as read, its other keys kept as they were.
    document: Map<String, Value>,
    pub(crate) agents: AgentsMarks,
    pub(crate) mention_usage: Vec<String>,
    command_usage: Vec<String>,
    pub(crate) revision: u64,
    /// An entry was not understood: the file is moved aside first.
    lossy: bool,
    /// Why the file, which exists, was not read; it is then never written.
    unreadable: Option<String>,
}

impl StateFile {
    /// The state in `data_dir`, and what was wrong with its file.
    fn load(data_dir: &Path) -> (Self, Option<String>) {
        let path = data_dir.join(TUI_STATE_FILE);
        let mut state = Self {
            path,
            document: Map::new(),
            agents: AgentsMarks::default(),
            mention_usage: Vec::new(),
            command_usage: Vec::new(),
            revision: 0,
            lossy: false,
            unreadable: None,
        };
        let warning = state.read();
        (state, warning)
    }

    fn save_now(&mut self) -> Result<(), String> {
        let bytes = self.prepare()?;
        write_atomic(&self.path, &bytes, FileAccess::Private)
    }
    /// The bytes to write, once a file not wholly understood is moved aside.
    fn prepare(&mut self) -> Result<Vec<u8>, String> {
        if let Some(reason) = &self.unreadable {
            return Err(format!(
                "{TUI_STATE_FILE} was not read, so it is not written: {reason}"
            ));
        }
        if self.lossy {
            quarantine_file(&self.path)?;
            self.lossy = false;
        }
        self.trim_seen();
        let agents = match self.document.remove("agents") {
            Some(Value::Object(mut agents)) => {
                encode(&self.agents, &mut agents);
                agents
            }
            _ => {
                let mut agents = Map::new();
                encode(&self.agents, &mut agents);
                agents
            }
        };
        self.document
            .insert("agents".to_string(), Value::Object(agents));
        self.document
            .insert("mentionUsage".into(), json!(self.mention_usage));
        self.document
            .insert("commandUsage".into(), json!(self.command_usage));
        self.document
            .insert("revision".into(), json!(self.revision));
        serde_json::to_vec_pretty(&self.document)
            .map_err(|error| format!("{TUI_STATE_FILE} was not encoded: {error}"))
    }

    fn trim_seen(&mut self) {
        let seen = &mut self.agents.seen;
        if seen.len() <= MAX_SEEN {
            return;
        }
        let mut times: Vec<u128> = seen.values().copied().collect();
        times.sort_unstable();
        let oldest_kept = times[times.len() - MAX_SEEN];
        seen.retain(|_, time| *time >= oldest_kept);
    }

    /// Reads the file; the warning says what was set aside.
    fn read(&mut self) -> Option<String> {
        let bytes = match read_bounded(&self.path) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return None,
            Err(Unread::Unreadable(reason)) => {
                let warning = format!("{TUI_STATE_FILE} was not read: {reason}");
                self.unreadable = Some(reason);
                return Some(warning);
            }
            Err(Unread::TooLarge) => return self.set_aside("it is too large"),
        };
        let Ok(Value::Object(document)) = serde_json::from_slice(&bytes) else {
            return self.set_aside("it is not a JSON object");
        };
        let (agents, mut lossy) = decode(document.get("agents"));
        for (key, history) in [
            ("mentionUsage", &mut self.mention_usage),
            ("commandUsage", &mut self.command_usage),
        ] {
            let Some(value) = document.get(key) else {
                continue;
            };
            let Some(items) = value.as_array() else {
                lossy = true;
                continue;
            };
            for item in items {
                if let Some(id) = item.as_str() {
                    record_selection(history, id.to_owned());
                } else {
                    lossy = true;
                }
            }
        }
        if let Some(revision) = document.get("revision") {
            match revision.as_u64() {
                Some(revision) => self.revision = revision,
                None => lossy = true,
            }
        }
        self.document = document;
        self.agents = agents;
        self.lossy = lossy;
        None
    }

    fn set_aside(&mut self, reason: &str) -> Option<String> {
        Some(match quarantine_file(&self.path) {
            Ok(_) => format!("{TUI_STATE_FILE} was moved aside into .recovery/: {reason}"),
            Err(error) => {
                self.unreadable = Some(error.clone());
                format!("{TUI_STATE_FILE} could not be moved aside ({reason}): {error}")
            }
        })
    }
}

enum Unread {
    TooLarge,
    Unreadable(String),
}

/// The file's bytes; `None` when there is no file.
fn read_bounded(path: &Path) -> Result<Option<Vec<u8>>, Unread> {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(Unread::Unreadable(error.to_string())),
    };
    if !metadata.is_file() {
        return Err(Unread::Unreadable("it is not a file".to_string()));
    }
    if metadata.len() > MAX_STATE_BYTES {
        return Err(Unread::TooLarge);
    }
    fs::read(path)
        .map(Some)
        .map_err(|error| Unread::Unreadable(error.to_string()))
}

/// The marks in `agents`, and whether any entry was left out.
fn decode(agents: Option<&Value>) -> (AgentsMarks, bool) {
    let mut lossy = false;
    let mut marks = AgentsMarks::default();
    let Some(agents) = agents else {
        return (marks, lossy);
    };
    let Some(agents) = agents.as_object() else {
        return (marks, true);
    };
    marks.pinned = ids(agents.get("pinned"), &mut lossy);
    marks.hidden = ids(agents.get("hidden"), &mut lossy);
    match agents.get("seen") {
        None => {}
        Some(Value::Object(seen)) => {
            for (id, time) in seen {
                match (id.parse::<u64>(), time.as_u64()) {
                    (Ok(id), Some(time)) => {
                        marks.seen.insert(AgentSessionId::new(id), u128::from(time));
                    }
                    _ => lossy = true,
                }
            }
        }
        Some(_) => lossy = true,
    }
    (marks, lossy)
}

fn ids(value: Option<&Value>, lossy: &mut bool) -> BTreeSet<AgentSessionId> {
    match value {
        None => BTreeSet::new(),
        Some(Value::Array(values)) => values
            .iter()
            .filter_map(|value| {
                let id = value.as_u64().map(AgentSessionId::new);
                *lossy |= id.is_none();
                id
            })
            .collect(),
        Some(_) => {
            *lossy = true;
            BTreeSet::new()
        }
    }
}

fn encode(marks: &AgentsMarks, agents: &mut Map<String, Value>) {
    let ids =
        |set: &BTreeSet<AgentSessionId>| -> Vec<u64> { set.iter().map(|id| id.value()).collect() };
    agents.insert("pinned".to_string(), json!(ids(&marks.pinned)));
    agents.insert("hidden".to_string(), json!(ids(&marks.hidden)));
    let seen: Map<String, Value> = marks
        .seen
        .iter()
        .map(|(id, time)| {
            (
                id.value().to_string(),
                json!(u64::try_from(*time).unwrap_or(u64::MAX)),
            )
        })
        .collect();
    agents.insert("seen".to_string(), Value::Object(seen));
}

pub use hanafubuki_agent_client_types::{AgentInterfacePatch, AgentInterfaceState};

struct Cached {
    file: StateFile,
    warning: Option<String>,
}

pub(super) struct InterfaceStorage {
    pub(super) root: PathBuf,
    cache: parking_lot::Mutex<Option<Cached>>,
}
impl InterfaceStorage {
    pub(super) fn new(root: PathBuf) -> Self {
        Self {
            root,
            cache: Default::default(),
        }
    }

    fn lock_path(&self) -> PathBuf {
        self.root.join(TUI_STATE_FILE).with_extension("lock")
    }

    pub(super) fn state(&self) -> AgentInterfaceState {
        let mut cache = self.cache.lock();
        let cached = cache.get_or_insert_with(|| {
            let (file, warning) = StateFile::load(&self.root);
            Cached { file, warning }
        });
        AgentInterfaceState {
            agents: cached.file.agents.clone(),
            mention_usage: cached.file.mention_usage.clone(),
            command_usage: cached.file.command_usage.clone(),
            warning: cached.warning.clone(),
            revision: cached.file.revision,
        }
    }

    pub(super) fn revision(&self) -> u64 {
        self.state().revision
    }

    pub(super) fn patch(&self, patch: AgentInterfacePatch) -> Result<(), String> {
        let mut cache = self.cache.lock();
        let _write = FileLock::exclusive(&self.lock_path()).map_err(|error| error.to_string())?;
        // Another process sharing the data directory may have written since
        // this one last looked: merge over what is on disk now.
        let (mut state, _) = StateFile::load(&self.root);
        let before = (
            state.agents.clone(),
            state.mention_usage.clone(),
            state.command_usage.clone(),
        );
        for (changes, set) in [
            (patch.pinned, &mut state.agents.pinned),
            (patch.hidden, &mut state.agents.hidden),
        ] {
            for (id, enabled) in changes {
                if enabled {
                    set.insert(id);
                } else {
                    set.remove(&id);
                }
            }
        }
        for (id, time) in patch.seen {
            if let Some(time) = time {
                let current = state.agents.seen.entry(id).or_default();
                *current = (*current).max(time);
            } else {
                state.agents.seen.remove(&id);
            }
        }
        if let Some(identity) = patch.mention {
            record_selection(&mut state.mention_usage, identity);
        }
        if let Some(name) = patch.command {
            record_selection(&mut state.command_usage, name);
        }
        let changed = before.0 != state.agents
            || before.1 != state.mention_usage
            || before.2 != state.command_usage;
        if changed {
            state.revision = state
                .revision
                .checked_add(1)
                .ok_or_else(|| format!("{TUI_STATE_FILE} revision exhausted"))?;
        }
        state.save_now()?;
        *cache = Some(Cached {
            file: state,
            warning: None,
        });
        Ok(())
    }
}
impl super::AgentApplicationService {
    pub fn interface_state(&self) -> AgentInterfaceState {
        self.interface_storage.state()
    }

    pub fn interface_state_revision(&self) -> u64 {
        self.interface_storage.revision()
    }

    pub fn patch_interface_state(&self, patch: AgentInterfacePatch) -> Result<(), String> {
        self.interface_storage.patch(patch)
    }
}

#[cfg(test)]
mod tests;
