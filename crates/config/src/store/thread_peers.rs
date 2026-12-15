//! The owner's cross-process thread grants. No project, profile or plugin
//! layer participates in this file.

use std::net::SocketAddr;

use hanafubuki_agent_app_server_client::{RemoteConfig, RemoteMode};
use hanafubuki_agent_foundation::file_lock::FileLock;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{load, AgentConfig};

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ThreadDirectory {
    pub revision: u64,
    pub active_node_id: Option<String>,
    pub nodes: Vec<ThreadNode>,
    pub peers: Vec<ThreadPeer>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct ThreadNode {
    pub node_id: String,
    pub name: String,
    pub enabled: bool,
    pub socket_enabled: bool,
    pub socket_path: String,
    pub websocket_enabled: bool,
    pub websocket_address: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct ThreadPeer {
    pub name: String,
    pub display_name: String,
    pub local_node: String,
    pub node_id: String,
    pub enabled: bool,
    pub allow_outgoing: bool,
    pub socket_path: String,
    pub connection: RemoteConfig,
    pub outgoing: ThreadRights,
    pub allow_incoming: bool,
    pub token_digest: Option<String>,
    pub incoming: ThreadRights,
    pub all_threads: bool,
    pub shared_threads: Vec<String>,
    pub create_workspaces: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct ThreadRights {
    pub list: bool,
    pub read: bool,
    pub wait: bool,
    pub send: bool,
    pub create: bool,
    pub fork: bool,
    pub rename: bool,
    pub archive: bool,
}

impl AgentConfig {
    /// Authorization is checked against the current owner file even when a
    /// different runtime is editing it. Never cache a grant in the settings layer.
    pub fn thread_directory(&self) -> Result<ThreadDirectory, String> {
        let file = &self.inner.thread_peers_file;
        if !file
            .path()
            .try_exists()
            .map_err(|error| error.to_string())?
        {
            return Ok(ThreadDirectory::default());
        }
        let _guard = self.thread_edit_lock()?;
        self.load_threads()
    }

    /// The default private socket directory is separate from settings.
    pub fn thread_socket_path(&self, node_id: &str) -> String {
        self.inner
            .thread_peers_file
            .path()
            .with_file_name("thread-sockets")
            .join(format!(
                "{}.sock",
                node_id.chars().take(12).collect::<String>()
            ))
            .display()
            .to_string()
    }

    pub fn update_thread_directory<T>(
        &self,
        expected_revision: u64,
        edit: impl FnOnce(&mut ThreadDirectory) -> Result<T, String>,
    ) -> Result<T, String> {
        let _guard = self.thread_edit_lock()?;
        let mut directory = self.load_threads()?;
        if directory.revision != expected_revision {
            return Err("Thread settings changed. Refresh to compare with your draft.".into());
        }
        let result = edit(&mut directory)?;
        directory.validate()?;
        directory.revision += 1;
        self.inner.thread_peers_file.write(&directory)?;
        Ok(result)
    }

    // ConfigFile's publish lock also serves automatic repair. Serialize
    // read/repair/edit as a unit above it so two processes cannot both win.
    fn thread_edit_lock(&self) -> Result<FileLock, String> {
        FileLock::exclusive(
            &self
                .inner
                .thread_peers_file
                .path()
                .with_extension("edit.lock"),
        )
        .map_err(|error| error.to_string())
    }

    fn load_threads(&self) -> Result<ThreadDirectory, String> {
        load(
            &self.inner.thread_peers_file,
            ThreadDirectory::default,
            decode,
            None,
        )
        .map(|loaded| loaded.value)
    }
}

impl ThreadDirectory {
    pub fn node(&self, id: &str) -> Option<&ThreadNode> {
        self.nodes.iter().find(|node| node.node_id == id)
    }

    fn validate(&self) -> Result<(), String> {
        for (index, node) in self.nodes.iter().enumerate() {
            node.validate(&self.nodes[..index])?;
        }
        if self
            .active_node_id
            .as_ref()
            .is_some_and(|id| self.node(id).is_none())
        {
            return Err("Unknown startup node".into());
        }
        for (index, peer) in self.peers.iter().enumerate() {
            peer.validate(self, &self.peers[..index])?;
        }
        Ok(())
    }
}

fn valid_hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

impl ThreadNode {
    fn validate(&self, others: &[Self]) -> Result<(), String> {
        if !valid_hex(&self.node_id, 32) || self.name.trim().is_empty() {
            return Err("A thread node needs a name and a generated ID".into());
        }
        if others
            .iter()
            .any(|other| other.name == self.name || other.node_id == self.node_id)
        {
            return Err("Thread node names and IDs must be unique".into());
        }
        if self.socket_enabled && self.socket_path.trim().is_empty() {
            return Err("Enter a private socket path".into());
        }
        if self.websocket_enabled
            && !self
                .websocket_address
                .parse::<SocketAddr>()
                .is_ok_and(|address| address.ip().is_loopback())
        {
            return Err("A thread listener needs a loopback address and port".into());
        }
        Ok(())
    }
}

impl ThreadPeer {
    fn validate(&self, directory: &ThreadDirectory, others: &[Self]) -> Result<(), String> {
        if directory.node(&self.local_node).is_none() {
            return Err("Choose a local node for this peer".into());
        }
        if !valid_hex(&self.node_id, 32) || self.node_id == self.local_node {
            return Err("Enter another node's stable ID".into());
        }
        if self.name.trim().is_empty()
            || others.iter().any(|other| {
                other.name == self.name
                    || (other.local_node == self.local_node && other.node_id == self.node_id)
            })
        {
            return Err("Use a unique peer name and pair these nodes only once".into());
        }
        if self
            .token_digest
            .as_deref()
            .is_some_and(|value| !valid_hex(value, 64))
        {
            return Err("Invalid thread credential digest".into());
        }
        if self
            .shared_threads
            .iter()
            .any(|value| !value.parse::<u64>().is_ok_and(|id| id > 0))
        {
            return Err("Choose valid session IDs to share".into());
        }
        if self.allow_outgoing {
            self.endpoint().validate_thread_endpoint()?;
        }
        Ok(())
    }

    pub fn endpoint(&self) -> RemoteConfig {
        let mut config = self.connection.clone();
        config.url = match config.mode {
            RemoteMode::Socket => self.socket_path.clone(),
            RemoteMode::Tunnel => "ws://127.0.0.1/".into(),
            _ => return config,
        };
        config
    }

    pub fn can_dial(&self) -> bool {
        self.enabled
            && self.allow_outgoing
            && self
                .connection
                .token
                .as_deref()
                .is_some_and(|token| !token.trim().is_empty())
    }
}

fn decode(document: &Map<String, Value>) -> (ThreadDirectory, Vec<String>) {
    let mut repairs = Vec::new();
    let mut directory = ThreadDirectory::default();
    if let Some(revision) = document.get("revision") {
        if let Some(value) = revision.as_u64() {
            directory.revision = value;
        } else {
            repairs.push("reset an invalid thread revision".into());
        }
    }
    for (index, value) in entries(document, "nodes", &mut repairs).iter().enumerate() {
        match serde_json::from_value::<ThreadNode>(value.clone()) {
            Ok(node) if node.validate(&directory.nodes).is_ok() => directory.nodes.push(node),
            _ => repairs.push(format!("removed invalid thread node #{}", index + 1)),
        }
    }
    if let Some(value) = document.get("activeNodeId") {
        if let Some(node) = value.as_str().and_then(|id| directory.node(id)) {
            directory.active_node_id = Some(node.node_id.clone());
        } else {
            repairs.push("cleared unknown startup node".into());
        }
    }
    for (index, value) in entries(document, "peers", &mut repairs).iter().enumerate() {
        // The ordinary remote plugin tolerates and logs unknown modes. A
        // private grant cannot fall back to a different transport.
        let invalid_mode = value
            .pointer("/connection/mode")
            .is_some_and(|mode| mode.as_str().and_then(RemoteMode::parse).is_none());
        if let Some(peer) = (!invalid_mode)
            .then(|| serde_json::from_value::<ThreadPeer>(value.clone()).ok())
            .flatten()
            .filter(|peer| peer.validate(&directory, &directory.peers).is_ok())
        {
            directory.peers.push(peer);
        } else {
            repairs.push(format!("removed invalid thread peer #{}", index + 1));
        }
    }
    (directory, repairs)
}

fn entries<'a>(
    document: &'a Map<String, Value>,
    key: &str,
    repairs: &mut Vec<String>,
) -> &'a [Value] {
    match document.get(key) {
        Some(Value::Array(entries)) => entries,
        None => &[],
        _ => {
            repairs.push(format!("ignored an invalid {key} list"));
            &[]
        }
    }
}

#[cfg(test)]
mod tests;
