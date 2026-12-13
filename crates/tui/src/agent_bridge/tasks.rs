use hanafubuki_agent_client_types::AgentTaskAction;
use hanafubuki_agent_session_types::AgentSessionId;

use super::AgentBridge;
use crate::app::WorkspaceEvent;
use crate::app_event::{AppEvent, AppEventSender};
use crate::tasks::{TaskAction, TasksEvent};

impl AgentBridge {
    pub(crate) fn read_tasks(
        &self,
        root: AgentSessionId,
        page: uuid::Uuid,
        sender: AppEventSender,
    ) {
        let backend = self.backend.clone();
        self.spawn(async move {
            let result = backend.task_view(root).await;
            sender.send(AppEvent::Workspace(WorkspaceEvent::Tasks(Box::new(
                TasksEvent::Read { page, result },
            ))));
            Ok(None)
        });
    }

    pub(crate) fn task_action(
        &self,
        root: AgentSessionId,
        page: uuid::Uuid,
        action: TaskAction,
        sender: AppEventSender,
    ) {
        let backend = self.backend.clone();
        self.spawn(async move {
            let result = match action {
                TaskAction::CloseAgent(session_id) => {
                    backend
                        .control_task(root, AgentTaskAction::CloseAgent { session_id })
                        .await
                }
                TaskAction::CloseTerminal(terminal) => {
                    backend
                        .control_task(
                            root,
                            AgentTaskAction::CloseTerminal {
                                owner: terminal.owner,
                                execution_id: terminal.execution_id,
                            },
                        )
                        .await
                }
                TaskAction::CloseTerminals => {
                    backend.stop_terminals(root).await.and_then(|outcome| {
                        if outcome.retained.is_empty() {
                            Ok(())
                        } else {
                            Err(format!(
                                "{} terminals could not be stopped",
                                outcome.retained.len()
                            ))
                        }
                    })
                }
                TaskAction::Resume => backend.control_task(root, AgentTaskAction::Resume).await,
                TaskAction::Leave | TaskAction::Open(_) => return Ok(None),
            };
            sender.send(AppEvent::Workspace(WorkspaceEvent::Tasks(Box::new(
                TasksEvent::Done { page, result },
            ))));
            Ok(None)
        });
    }
}
