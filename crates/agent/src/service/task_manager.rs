//! Details and controls for the background task manager, rooted at the selected conversation.
use std::collections::BTreeMap;

use hanafubuki_agent_execution::{AgentExecutionError, AgentExecutionOutput};
use hanafubuki_agent_foundation::blocking::run_blocking_operation;

use super::AgentApplicationService;
use crate::{
    AgentError, AgentHistorySortDirection, AgentSessionId, AgentTranscriptPageRequest,
    ConversationItem,
};

pub use hanafubuki_agent_client_types::{
    AgentTaskAction, AgentTaskDetails, AgentTaskView, AgentTerminalTarget,
};

impl AgentApplicationService {
    pub async fn task_view(&self, root: AgentSessionId) -> Result<AgentTaskView, AgentError> {
        let service = self.clone();
        run_blocking_operation(self.blocking.as_ref(), "agent task manager", move || {
            let tasks = service.wakes.tasks(&service.driver, root, true)?;
            let mut details = BTreeMap::new();
            for agent in &tasks.agents {
                let id = agent.session_id;
                details.insert(
                    id,
                    AgentTaskDetails {
                        task: service.first_assigned_task(id)?,
                        role: service
                            .snapshot(id)?
                            .role
                            .unwrap_or_else(|| "default".into()),
                        work: service.background_status(id)?.work,
                    },
                );
            }
            Ok(AgentTaskView { tasks, details })
        })
        .await
        .map_err(AgentError::Internal)?
    }

    /// Read retained output from a terminal in this conversation's tree.
    /// A disposed execution has no remaining buffer.
    pub fn terminal_output(
        &self,
        root: AgentSessionId,
        target: AgentTerminalTarget,
        offset: u64,
    ) -> Result<Option<AgentExecutionOutput>, AgentError> {
        self.check_task_owner(root, target.owner)?;
        let scope = super::background_terminals::background_terminal_scope(target.owner)?;
        match self.executions.read_background_output(
            &scope,
            target.execution_id,
            target.generation,
            offset,
        ) {
            Ok(output) => Ok(Some(output)),
            Err(AgentExecutionError::NotFound) => Ok(None),
            Err(_) => Err(AgentError::Protocol(
                "Cannot read output for this terminal.".into(),
            )),
        }
    }

    pub async fn control_task(
        &self,
        root: AgentSessionId,
        action: AgentTaskAction,
    ) -> Result<(), AgentError> {
        match action {
            AgentTaskAction::CloseAgent { session_id } => {
                self.check_task_owner(root, session_id)?;
                self.close_subagent(session_id).await
            }
            AgentTaskAction::CloseTerminal(target) => {
                self.stop_task_terminals(root, vec![target]).await
            }
            AgentTaskAction::CloseRootTerminals { targets } => {
                self.stop_task_terminals(root, targets).await
            }
            AgentTaskAction::Resume => self.resume_background_wakes(root),
        }
    }

    async fn stop_task_terminals(
        &self,
        root: AgentSessionId,
        targets: Vec<AgentTerminalTarget>,
    ) -> Result<(), AgentError> {
        let service = self.clone();
        run_blocking_operation(self.blocking.as_ref(), "stop task terminals", move || {
            service.stop_selected_terminals(root, targets)
        })
        .await
        .map_err(AgentError::Internal)?
    }

    pub(super) fn check_task_owner(
        &self,
        root: AgentSessionId,
        mut owner: AgentSessionId,
    ) -> Result<(), AgentError> {
        let mut direct = true;
        while owner != root {
            let summary = self.session_summary(owner)?;
            let allowed = match summary.origin {
                Some(crate::AgentSessionOrigin::Subagent) => true,
                Some(crate::AgentSessionOrigin::Side) => {
                    direct && summary.parent_session_id == Some(root)
                }
                _ => false,
            };
            owner = summary
                .parent_session_id
                .filter(|_| allowed)
                .ok_or_else(|| {
                    AgentError::InvalidInput("the task belongs to another conversation".into())
                })?;
            direct = false;
        }
        Ok(())
    }

    fn first_assigned_task(&self, session_id: AgentSessionId) -> Result<String, AgentError> {
        let mut request = AgentTranscriptPageRequest {
            session_id,
            page_size: 64,
            cursor: None,
            direction: AgentHistorySortDirection::Ascending,
            through_revision: None,
        };
        loop {
            let page = self.read_transcript_page(request.clone())?;
            // A fork inherits its parent's user messages before its own assignment.
            if let Some(task) = page.items.into_iter().find_map(|item| match item.content {
                ConversationItem::UserMessage { text, .. }
                    if item.source_session_id == session_id =>
                {
                    Some(text)
                }
                _ => None,
            }) {
                return Ok(task);
            }
            let Some(cursor) = page.newer_cursor else {
                return Ok(String::new());
            };
            request.cursor = Some(cursor);
            request.through_revision = Some(page.through_revision);
        }
    }
}
