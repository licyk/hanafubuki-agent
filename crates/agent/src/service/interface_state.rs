//! Display state stored alongside the sessions it describes.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::{quarantine_file, write_atomic, AgentSessionId, FileAccess};
use serde::{Deserialize, Serialize};

use serde_json::{json, Map, Value};

pub(crate) const TUI_STATE_FILE: &str = "tui-state.json";
const MAX_STATE_BYTES: u64 = 1024 * 1024;
/// The most sessions whose last showing is kept; the oldest go first.
const MAX_SEEN: usize = 2000;

/// What the command center keeps of the sessions.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentsMarks {
    pub pinned: BTreeSet<AgentSessionId>,
    pub hidden: BTreeSet<AgentSessionId>,
    /// When each session was last shown (milliseconds since the epoch).
    pub seen: BTreeMap<AgentSessionId, u128>,
}

impl AgentsMarks {
    /// Whether `session_id` changed (`updated_at`) after it was last shown;
    /// one never shown here is not.
    pub fn unread(&self, session_id: AgentSessionId, updated_at: u128) -> bool {
        self.seen
            .get(&session_id)
            .is_some_and(|seen| updated_at > *seen)
    }

    /// Forgets a deleted session.
    pub fn forget(&mut self, session_id: AgentSessionId) {
        self.pinned.remove(&session_id);
        self.hidden.remove(&session_id);
        self.seen.remove(&session_id);
    }
}

struct StateFile {
    path: PathBuf,
    /// The file as read, its other keys kept as they were.
    document: Map<String, Value>,
    pub(crate) agents: AgentsMarks,
    pub(crate) mention_usage: Vec<String>,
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
            lossy: false,
            unreadable: None,
        };
        let warning = state.read();
        (state, warning)
    }

    pub(crate) fn record_mention(&mut self, identity: String) {
        self.mention_usage.push(identity);
        self.mention_usage
            .drain(..self.mention_usage.len().saturating_sub(50));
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
        if let Some(value) = document.get("mentionUsage") {
            if let Some(items) = value.as_array() {
                self.mention_usage = items
                    .iter()
                    .filter_map(|value| match value.as_str() {
                        Some(s) => Some(s.to_owned()),
                        None => {
                            lossy = true;
                            None
                        }
                    })
                    .collect();
                self.mention_usage
                    .drain(..self.mention_usage.len().saturating_sub(50));
            } else {
                lossy = true;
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

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentInterfaceState {
    pub agents: AgentsMarks,
    pub mention_usage: Vec<String>,
    pub warning: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentInterfacePatch {
    pub pinned: Vec<(AgentSessionId, bool)>,
    pub hidden: Vec<(AgentSessionId, bool)>,
    pub seen: Vec<(AgentSessionId, Option<u128>)>,
    pub mention: Option<String>,
}

pub(super) struct InterfaceStorage {
    pub(super) root: PathBuf,
    gate: parking_lot::Mutex<()>,
}
impl InterfaceStorage {
    pub(super) fn new(root: PathBuf) -> Self {
        Self {
            root,
            gate: Default::default(),
        }
    }
}
impl super::AgentApplicationService {
    pub fn interface_state(&self) -> AgentInterfaceState {
        let _guard = self.interface_storage.gate.lock();
        let (state, warning) = StateFile::load(&self.interface_storage.root);
        AgentInterfaceState {
            agents: state.agents,
            mention_usage: state.mention_usage,
            warning,
        }
    }

    pub fn patch_interface_state(&self, patch: AgentInterfacePatch) -> Result<(), String> {
        let _guard = self.interface_storage.gate.lock();
        let (mut state, _) = StateFile::load(&self.interface_storage.root);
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
            state.record_mention(identity);
        }
        state.save_now()
    }
}

#[cfg(test)]
mod tests;
