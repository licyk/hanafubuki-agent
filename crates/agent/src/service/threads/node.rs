//! One stable startup identity per runtime. Only the address selection is
//! frozen. Removing a node, turning it off or withdrawing access takes
//! effect on open connections too.
use hanafubuki_agent_app_server_protocol::threads::{
    ThreadHandshake, ThreadRights, THREAD_PROTOCOL_VERSION,
};
pub use hanafubuki_agent_config::thread_peers::ThreadNode;
use hanafubuki_agent_config::{thread_peers::ThreadDirectory, AgentConfig};
use hanafubuki_agent_foundation::blocking::run_blocking_operation;
use parking_lot::Mutex;
use std::sync::Arc;

use super::super::AgentApplicationService;

#[derive(Clone, Debug, Default)]
pub struct ThreadListeners {
    pub socket: Option<std::result::Result<String, String>>,
    pub websocket: Option<std::result::Result<String, String>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ThreadTransport {
    Socket,
    WebSocket,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ThreadGrant {
    pub(super) node_id: String,
    pub(super) remote_id: String,
    pub(super) transport: ThreadTransport,
    pub(super) rights: ThreadRights,
    pub(super) shared: Option<Vec<u64>>,
    pub(super) create_workspaces: Vec<String>,
    token_digest: String,
}

impl ThreadGrant {
    pub fn token_digest(&self) -> &str {
        &self.token_digest
    }
}

#[derive(Clone)]
pub(crate) struct ThreadRuntime {
    pub(super) instance: uuid::Uuid,
    pub(super) config: AgentConfig,
    state: Arc<Mutex<NodeState>>,
    pub(super) peers: super::peers::Links,
    pub(crate) changes: tokio::sync::watch::Sender<()>,
}

#[derive(Default)]
struct NodeState {
    node: Option<ThreadNode>,
    listeners: ThreadListeners,
}

impl ThreadRuntime {
    pub(crate) fn new(config: AgentConfig) -> Self {
        Self {
            instance: uuid::Uuid::new_v4(),
            config,
            peers: Default::default(),
            state: Arc::default(),
            changes: tokio::sync::watch::channel(()).0,
        }
    }

    pub(crate) fn status(&self) -> (Option<ThreadNode>, ThreadListeners) {
        let state = self.state.lock();
        (state.node.clone(), state.listeners.clone())
    }

    pub(crate) fn selected(&self) -> Option<ThreadNode> {
        self.state.lock().node.clone()
    }
}

impl AgentApplicationService {
    /// Select an existing identity for this launch without changing another
    /// runtime's startup preference. A daemon client never calls this.
    pub async fn select_thread_node(
        &self,
        name: Option<&str>,
    ) -> Result<Option<ThreadNode>, String> {
        let directory = self.thread_directory().await?;
        let selection = match name {
            Some(name) => Some(
                directory
                    .nodes
                    .iter()
                    .find(|node| node.name == name)
                    .ok_or("Unknown thread node. Add it in settings first.")?,
            ),
            None => directory
                .active_node_id
                .as_ref()
                .and_then(|id| directory.node(id)),
        };
        let node = selection.filter(|node| node.enabled).cloned();
        if name.is_some() && node.is_none() {
            return Err("The selected thread node is disabled".into());
        }
        let mut state = self.driver.threads.state.lock();
        if state.node.is_some() {
            return Err("A thread node is already selected for this runtime".into());
        }
        state.node = node.clone();
        drop(state);
        self.driver.threads.refresh_peers(&directory);
        Ok(node)
    }

    pub fn thread_listeners(&self) -> ThreadListeners {
        self.driver.threads.status().1
    }

    pub fn report_thread_listeners(&self, listeners: ThreadListeners) {
        self.driver.threads.state.lock().listeners = listeners;
    }

    pub fn subscribe_thread_settings(&self) -> tokio::sync::watch::Receiver<()> {
        self.driver.threads.changes.subscribe()
    }

    pub(crate) async fn thread_directory(&self) -> Result<ThreadDirectory, String> {
        let config = self.driver.threads.config.clone();
        run_blocking_operation(
            self.blocking.as_ref(),
            "read current thread settings",
            move || config.thread_directory(),
        )
        .await?
    }

    pub async fn thread_listening_enabled(&self) -> bool {
        let Some(node) = self.driver.threads.selected() else {
            return false;
        };
        self.thread_sessions().await.is_ok()
            && self
                .thread_directory()
                .await
                .is_ok_and(|d| d.node(&node.node_id).is_some_and(|n| n.enabled))
    }

    pub async fn thread_grants(
        &self,
        transport: ThreadTransport,
    ) -> Result<Vec<ThreadGrant>, String> {
        self.thread_sessions().await?;
        let selected = self
            .driver
            .threads
            .selected()
            .ok_or("No thread node selected")?;
        let directory = self.thread_directory().await?;
        let node = directory
            .node(&selected.node_id)
            .filter(|node| node.enabled)
            .ok_or("Thread node disabled")?;
        let enabled = match transport {
            ThreadTransport::Socket => selected.socket_enabled && node.socket_enabled,
            ThreadTransport::WebSocket => selected.websocket_enabled && node.websocket_enabled,
        };
        if !enabled {
            return Err("Thread listener disabled".into());
        }
        Ok(directory
            .peers
            .iter()
            .filter(|peer| peer.local_node == node.node_id && peer.enabled && peer.allow_incoming)
            .filter_map(|peer| {
                Some(ThreadGrant {
                    transport,
                    node_id: node.node_id.clone(),
                    remote_id: peer.node_id.clone(),
                    token_digest: peer.token_digest.clone()?,
                    rights: peer.incoming,
                    shared: (!peer.all_threads).then(|| {
                        peer.shared_threads
                            .iter()
                            .filter_map(|value| value.parse().ok())
                            .collect()
                    }),
                    create_workspaces: peer.create_workspaces.clone(),
                })
            })
            .collect())
    }

    pub async fn thread_handshake(&self, grant: &ThreadGrant) -> Result<ThreadHandshake, String> {
        if !self.thread_grants(grant.transport).await?.contains(grant) {
            return Err("Thread permission changed. Reconnect to check access.".into());
        }
        Ok(ThreadHandshake {
            version: THREAD_PROTOCOL_VERSION,
            node_id: grant.node_id.clone(),
            instance_id: self.driver.threads.instance.simple().to_string(),
            permissions: grant.rights,
        })
    }
}
