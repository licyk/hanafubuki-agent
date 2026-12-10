use std::collections::BTreeMap;

use hanafubuki_agent::{
    AgentHandle, AgentHistorySortDirection, AgentSessionId, AgentTranscriptPageRequest,
    ConversationItem,
};

use super::AgentBridge;
use crate::app::WorkspaceEvent;
use crate::app_event::{AppEvent, AppEventSender};
use crate::tasks::{AgentDetails, TaskAction, TaskView, TasksEvent};

impl AgentBridge {
    pub(crate) fn read_tasks(&self, root: AgentSessionId, sender: AppEventSender) {
        let agent = self.agent.clone();
        let backend = self.backend.clone();
        std::thread::spawn(move || {
            let result = read(&agent, &backend, root);
            sender.send(AppEvent::Workspace(WorkspaceEvent::Tasks(Box::new(
                TasksEvent::Read { root, result },
            ))));
        });
    }

    pub(crate) fn task_action(
        &self,
        root: AgentSessionId,
        action: TaskAction,
        sender: AppEventSender,
    ) {
        let agent = self.agent.clone();
        let backend = self.backend.clone();
        std::thread::spawn(move || {
            let worker = agent.clone();
            let result = match action {
                TaskAction::CloseAgent(id) => agent
                    .runtime()
                    .block_on(async move { worker.close_subagent(id).await })
                    .map_err(|error| hanafubuki_agent::AgentError::Internal(error.to_string()))
                    .and_then(|result| result),
                TaskAction::CloseTerminal(terminal) => {
                    agent.close_background_terminal(terminal.owner, terminal.terminal.execution_id)
                }
                TaskAction::CloseTerminals => {
                    super::workspace::block_on_backend(&agent, move || async move {
                        backend.stop_terminals(root).await
                    })
                    .map_err(hanafubuki_agent::AgentError::Internal)
                    .and_then(|outcome| {
                        if outcome.retained.is_empty() {
                            Ok(())
                        } else {
                            Err(hanafubuki_agent::AgentError::Internal(format!(
                                "{} terminals could not be stopped",
                                outcome.retained.len()
                            )))
                        }
                    })
                }
                TaskAction::Resume => agent.resume_background_wakes(root),
                TaskAction::Leave | TaskAction::Open(_) => return,
            }
            .map_err(|error| error.to_string());
            sender.send(AppEvent::Workspace(WorkspaceEvent::Tasks(Box::new(
                TasksEvent::Done { root, result },
            ))));
        });
    }
}

fn read(
    agent: &AgentHandle,
    backend: &std::sync::Arc<dyn super::backend::AgentBackend>,
    root: AgentSessionId,
) -> Result<TaskView, String> {
    // The tree is the driven Agent's, so it is read there.
    let reader = backend.clone();
    let tasks = super::workspace::block_on_backend(agent, move || async move {
        reader.background_tasks(root).await
    })?;
    let mut details = BTreeMap::new();
    for child in &tasks.agents {
        let reader = backend.clone();
        let child_id = child.session_id;
        let role = super::workspace::block_on_backend(agent, move || async move {
            reader.read_snapshot(child_id).await
        })
        .ok()
        .and_then(|snapshot| snapshot.role)
        .unwrap_or_else(|| "default".into());
        let task = first_task(agent, child.session_id);
        // A subagent's own work is read on this machine only: a peer's
        // subagents report to the peer, which its own interface shows.
        let own = (!backend.is_remote())
            .then(|| agent.background_status(child.session_id).ok())
            .flatten();
        details.insert(
            child.session_id,
            AgentDetails {
                task,
                role,
                work: own.as_ref().map(|status| status.work),
                work_known: own.is_some(),
            },
        );
    }
    Ok(TaskView { tasks, details })
}

fn first_task(agent: &AgentHandle, child: AgentSessionId) -> String {
    let mut request = AgentTranscriptPageRequest {
        session_id: child,
        page_size: 64,
        cursor: None,
        direction: AgentHistorySortDirection::Ascending,
        through_revision: None,
    };
    while let Ok(page) = agent.read_transcript_page(request.clone()) {
        // A fork keeps inherited items' source ids. Its assigned task is
        // the first user message written by this child, possibly pages later.
        if let Some(task) = page.items.into_iter().find_map(|item| match item.content {
            ConversationItem::UserMessage { text, .. } if item.source_session_id == child => {
                Some(text)
            }
            _ => None,
        }) {
            return task;
        }
        let Some(cursor) = page.newer_cursor else {
            break;
        };
        request.cursor = Some(cursor);
        request.through_revision = Some(page.through_revision);
    }
    String::new()
}
