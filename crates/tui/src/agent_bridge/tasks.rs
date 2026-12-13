use hanafubuki_agent_client_types::AgentTaskAction;
use hanafubuki_agent_session_types::AgentSessionId;

use super::AgentBridge;
use crate::app::WorkspaceEvent;
use crate::app_event::{AppEvent, AppEventSender};
use crate::tasks::TasksEvent;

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
        action: AgentTaskAction,
        sender: AppEventSender,
    ) {
        let backend = self.backend.clone();
        self.spawn(async move {
            let result = backend.control_task(root, action).await;
            sender.send(AppEvent::Workspace(WorkspaceEvent::Tasks(Box::new(
                TasksEvent::Done { page, result },
            ))));
            Ok(None)
        });
    }
}
