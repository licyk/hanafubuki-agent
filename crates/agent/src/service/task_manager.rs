//! Details and controls for the background task manager, rooted at the selected conversation.
use std::collections::BTreeMap;

use hanafubuki_agent_foundation::blocking::run_blocking_operation;
use serde::{Deserialize, Serialize};

use super::AgentApplicationService;
use crate::{
    AgentBackgroundTasks, AgentBackgroundWork, AgentError, AgentExecutionId,
    AgentHistorySortDirection, AgentSessionId, AgentTranscriptPageRequest, ConversationItem,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentTaskView {
    pub tasks: AgentBackgroundTasks,
    pub details: BTreeMap<AgentSessionId, AgentTaskDetails>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentTaskDetails {
    pub task: String,
    pub role: String,
    pub work: AgentBackgroundWork,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AgentTaskAction {
    CloseAgent {
        session_id: AgentSessionId,
    },
    CloseTerminal {
        owner: AgentSessionId,
        execution_id: AgentExecutionId,
    },
    Resume,
}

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
            AgentTaskAction::CloseTerminal {
                owner,
                execution_id,
            } => {
                self.check_task_owner(root, owner)?;
                let service = self.clone();
                run_blocking_operation(self.blocking.as_ref(), "close agent terminal", move || {
                    service.close_background_terminal(owner, execution_id)
                })
                .await
                .map_err(AgentError::Internal)?
            }
            AgentTaskAction::Resume => self.resume_background_wakes(root),
        }
    }

    fn check_task_owner(
        &self,
        root: AgentSessionId,
        mut owner: AgentSessionId,
    ) -> Result<(), AgentError> {
        while owner != root {
            owner = self
                .session_summary(owner)?
                .parent_session_id
                .ok_or_else(|| {
                    AgentError::InvalidInput("the task belongs to another conversation".into())
                })?;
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
