//! The receiving runtime owns every session operation. Reads and waits
//! never call resume or acquire the writer. Only an approved write may
//! activate a historical session.
mod admission;
mod node;
pub(crate) use node::ThreadRuntime;
pub use node::{ThreadGrant, ThreadListeners, ThreadNode, ThreadTransport};
mod administration;
mod delivery;
mod peers;
pub(crate) use peers::ThreadRoute;
mod preview;
mod query;
mod wait;

use std::sync::Arc;

use hanafubuki_agent_app_server_protocol::threads::{
    Delivery, ThreadAddress, ThreadReceipt, ThreadState, ThreadView,
};
use hanafubuki_agent_contracts::{AgentToolError, BlockingService};
use hanafubuki_agent_foundation::blocking::BlockingOperationPort;
use hanafubuki_agent_foundation::cancellation::CancellationToken;
use hanafubuki_agent_kernel::{
    AgentHistorySortDirection, AgentService, AgentSessionId, AgentSessionLifecycle,
    AgentSessionMode, AgentThreadObservation, AgentThreadOperation, AgentTurnPhase,
    ConversationItem,
};
use sha2::{Digest, Sha256};

use crate::conversation_reader::AgentConversationReader;
use crate::session_driver::AgentSessionDriver;
use crate::wake::Wakes;

type Result<T> = std::result::Result<T, AgentToolError>;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct ThreadOptions {
    pub local_mode: LocalMode,
    pub peer_tools: bool,
}

#[derive(Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum LocalMode {
    #[default]
    Reference,
    Collaborate,
    Manage,
}

#[derive(Clone)]
pub(crate) struct ThreadSessions {
    pub(crate) options: tokio::sync::watch::Sender<ThreadOptions>,
    core: AgentService,
    driver: AgentSessionDriver,
    reader: AgentConversationReader,
    wakes: Wakes,
    blocking: Arc<BlockingService>,
    instance: uuid::Uuid,
}

#[derive(Clone)]
pub(crate) struct ThreadAccess {
    pub source: AgentSessionId,
    pub node: Option<String>,
    pub shared: Option<Vec<u64>>,
    pub create_workspaces: Vec<String>,
    pub read: bool,
}

impl ThreadAccess {
    pub(crate) fn local(source: AgentSessionId) -> Self {
        Self {
            source,
            node: None,
            shared: None,
            create_workspaces: Vec::new(),
            read: true,
        }
    }

    fn visible(&self, id: AgentSessionId) -> bool {
        self.shared
            .as_ref()
            .is_none_or(|ids| ids.contains(&id.value()))
    }

    fn is_self(&self, id: AgentSessionId) -> bool {
        self.node.is_none() && self.source == id
    }
}

fn failed(error: impl ToString) -> AgentToolError {
    AgentToolError::Failed(error.to_string())
}

fn unavailable() -> AgentToolError {
    failed("Thread unavailable or outside the shared sessions")
}

impl ThreadSessions {
    pub(crate) fn new(
        core: AgentService,
        driver: AgentSessionDriver,
        reader: AgentConversationReader,
        wakes: Wakes,
        blocking: Arc<dyn BlockingOperationPort>,
    ) -> Self {
        Self {
            options: tokio::sync::watch::channel(ThreadOptions::default()).0,
            instance: driver.threads.instance,
            core,
            driver,
            reader,
            wakes,
            blocking: Arc::new(BlockingService::new(blocking)),
        }
    }

    fn observe(
        &self,
        access: &ThreadAccess,
        id: AgentSessionId,
        operation: Option<&str>,
    ) -> Result<AgentThreadObservation> {
        if !access.visible(id) {
            return Err(unavailable());
        }
        self.core
            .observe_thread(
                id,
                operation.map(|operation_id| AgentThreadOperation {
                    node_id: access.node.as_deref(),
                    thread_id: access.source,
                    operation_id,
                }),
            )
            .map_err(|_| unavailable())
    }

    pub(crate) async fn local(&self, source: AgentSessionId) -> Result<ThreadAccess> {
        // No child, ephemeral conversation or Review can borrow the authority
        // of its parent, including when its role happens to expose this tool.
        let core = self.core.clone();
        self.blocking
            .run("check thread caller", move || {
                core.observe_thread(source, None)
            })
            .await?
            .map_err(|_| failed("Collaboration requires a persistent top-level session"))?;
        Ok(ThreadAccess::local(source))
    }

    fn state(&self, observation: &AgentThreadObservation) -> ThreadState {
        let s = &observation.summary;
        let id = s.session_id;
        if s.lifecycle == AgentSessionLifecycle::Archived {
            return ThreadState::Archived;
        }
        if observation.other_writer {
            return ThreadState::HeldElsewhere;
        }
        if observation.waiting_for_approval {
            return ThreadState::WaitingForApproval;
        }
        match s.latest_turn_phase {
            Some(phase) if !observation.loaded && !phase.is_terminal() => ThreadState::Unknown,
            Some(AgentTurnPhase::WaitingForUserInput) => ThreadState::WaitingForUser,
            Some(phase) if !phase.is_terminal() => ThreadState::Running,
            _ if self.wakes.pauses.pause(id).is_some() => ThreadState::Paused,
            _ if s.mode == AgentSessionMode::Plan => ThreadState::Plan,
            _ if self.wakes.is_deferred(id)
                || s.compaction
                    .as_ref()
                    .is_some_and(|c| !c.status.is_terminal()) =>
            {
                ThreadState::Deferred
            }
            _ if !self.driver.wakes_on_background_tasks() => ThreadState::WakeDisabled,
            _ => ThreadState::Idle,
        }
    }

    fn view(
        &self,
        observed: &AgentThreadObservation,
        operation: Option<&str>,
    ) -> Result<ThreadView> {
        let summary = &observed.summary;
        let state = self.state(observed);
        let receipt = operation.map(|op| {
            let stored = observed.receipt.as_ref();
            let turn_id = stored.and_then(|r| r.turn_id).map(|id| id.value());
            let delivery = match stored {
                None => Delivery::Unknown,
                Some(_) if turn_id.is_some() => Delivery::Consumed,
                Some(r) if r.delivering => Delivery::Delivering,
                Some(_) => Delivery::Queued,
            };
            ThreadReceipt {
                operation_id: op.into(),
                delivery,
                turn_id,
            }
        });
        let cursor = hex::encode(Sha256::digest(
            serde_json::to_vec(&(
                self.instance.as_bytes(),
                summary.session_id,
                summary.generation,
                summary.revision,
                summary.updated_at,
                observed.last_wake_sequence,
                state,
                &receipt,
            ))
            .map_err(failed)?,
        ));
        Ok(ThreadView {
            address: ThreadAddress {
                thread_id: summary.session_id.value(),
                ..Default::default()
            },
            state,
            cursor,
            title: summary.title.as_ref().map(|t| t.value.clone()),
            workspace: summary.cwd.clone(),
            updated_at: Some(summary.updated_at as u64),
            receipt,
            outcome: None,
            answer: None,
            delivery_error: None,
        })
    }
}

impl super::AgentApplicationService {
    pub(crate) async fn thread_sessions(&self) -> std::result::Result<Arc<ThreadSessions>, String> {
        self.host.ensure_started().await;
        self.host.service::<ThreadSessions>("threads")
    }

    /// Inspect a local delivery from its sender's history without switching
    /// the host to the target or attaching a second controller.
    pub async fn thread_progress(
        &self,
        source: AgentSessionId,
        target: AgentSessionId,
        operation_id: Option<String>,
    ) -> std::result::Result<ThreadView, String> {
        let sessions = self.thread_sessions().await?;
        let access = sessions.local(source).await.map_err(|e| e.to_string())?;
        let request = hanafubuki_agent_app_server_protocol::threads::WaitTarget {
            thread_id: target.value(),
            operation_id,
            after_cursor: None,
        };
        sessions
            .wait(
                access,
                vec![request],
                std::time::Duration::ZERO,
                CancellationToken::default(),
            )
            .await
            .map_err(|e| e.to_string())?
            .threads
            .pop()
            .ok_or_else(|| "No thread result".into())
    }
}
