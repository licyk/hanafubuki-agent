#[cfg(test)]
use super::Local;
use super::{BackendFuture, Remote};
use hanafubuki_agent_app_server_protocol::{method, payload::SessionIdParams};
use hanafubuki_agent_client_types::{
    AgentBackgroundTasks, AgentTaskAction, AgentTaskView, AgentTerminalTarget,
};
use hanafubuki_agent_execution::{
    AgentBackgroundTerminalSnapshot, AgentBackgroundTerminalStopOutcome, AgentExecutionOutput,
};
use hanafubuki_agent_session_types::AgentSessionId;

pub trait BackgroundBackend {
    fn project_page(
        &self,
        request: hanafubuki_agent_session_types::AgentSessionListRequest,
    ) -> BackendFuture<'_, hanafubuki_agent_client_types::AgentProjectPage>;
    fn live_session_summaries(
        &self,
    ) -> BackendFuture<'_, Vec<hanafubuki_agent_client_types::AgentLiveSession>>;
    fn task_view(&self, root: AgentSessionId) -> BackendFuture<'_, AgentTaskView>;
    fn terminal_output(
        &self,
        root: AgentSessionId,
        target: AgentTerminalTarget,
        offset: u64,
    ) -> BackendFuture<'_, Option<AgentExecutionOutput>>;
    fn control_task(&self, root: AgentSessionId, action: AgentTaskAction) -> BackendFuture<'_, ()>;
    fn terminals(
        &self,
        session: AgentSessionId,
    ) -> BackendFuture<'_, Vec<AgentBackgroundTerminalSnapshot>>;
    fn stop_terminals(
        &self,
        session: AgentSessionId,
    ) -> BackendFuture<'_, AgentBackgroundTerminalStopOutcome>;
}

#[cfg(test)]
impl BackgroundBackend for Local {
    fn project_page(
        &self,
        request: hanafubuki_agent_session_types::AgentSessionListRequest,
    ) -> BackendFuture<'_, hanafubuki_agent_client_types::AgentProjectPage> {
        Box::pin(async move {
            self.agent
                .list_sessions_page(request)
                .map(hanafubuki_agent::group_project_sessions)
                .map_err(|e| e.to_string())
        })
    }
    fn live_session_summaries(
        &self,
    ) -> BackendFuture<'_, Vec<hanafubuki_agent_client_types::AgentLiveSession>> {
        Box::pin(async move { Ok(self.agent.live_session_summaries()) })
    }

    fn task_view(&self, root: AgentSessionId) -> BackendFuture<'_, AgentTaskView> {
        Box::pin(async move { self.agent.task_view(root).await.map_err(|e| e.to_string()) })
    }
    fn terminal_output(
        &self,
        root: AgentSessionId,
        target: AgentTerminalTarget,
        offset: u64,
    ) -> BackendFuture<'_, Option<AgentExecutionOutput>> {
        Box::pin(async move {
            self.agent
                .terminal_output(root, target, offset)
                .map_err(|e| e.to_string())
        })
    }
    fn control_task(&self, root: AgentSessionId, action: AgentTaskAction) -> BackendFuture<'_, ()> {
        Box::pin(async move {
            self.agent
                .control_task(root, action)
                .await
                .map_err(|e| e.to_string())
        })
    }
    fn terminals(
        &self,
        session: AgentSessionId,
    ) -> BackendFuture<'_, Vec<AgentBackgroundTerminalSnapshot>> {
        Box::pin(async move {
            self.agent
                .list_background_terminals(session)
                .map_err(|e| e.to_string())
        })
    }

    fn stop_terminals(
        &self,
        session: AgentSessionId,
    ) -> BackendFuture<'_, AgentBackgroundTerminalStopOutcome> {
        let agent = self.agent.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || agent.stop_background_terminals_confirmed(session))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())
        })
    }
}

impl Remote {
    fn peer_terminal(&self, target: AgentTerminalTarget) -> Result<AgentTerminalTarget, String> {
        Ok(AgentTerminalTarget {
            owner: AgentSessionId::new(self.peer_of(target.owner)?),
            ..target
        })
    }

    pub(super) fn map_task_ids(&self, tasks: &mut AgentBackgroundTasks) {
        for agent in &mut tasks.agents {
            agent.session_id = self.local_id(agent.session_id.value());
            agent.parent_session_id = self.local_id(agent.parent_session_id.value());
        }
        for terminal in &mut tasks.terminals {
            terminal.owner = self.local_id(terminal.owner.value());
        }
    }
}
impl BackgroundBackend for Remote {
    fn project_page(
        &self,
        request: hanafubuki_agent_session_types::AgentSessionListRequest,
    ) -> BackendFuture<'_, hanafubuki_agent_client_types::AgentProjectPage> {
        Box::pin(async move {
            let mut params = self.list_params(request)?;
            params.include_projects = true;
            let mut page: hanafubuki_agent_client_types::AgentProjectPage = self
                .service
                .request(method::METHOD_SESSION_LIST, &params)
                .await?;
            for row in &mut page.page.sessions {
                self.map_summary(row);
            }
            Ok(page)
        })
    }
    fn live_session_summaries(
        &self,
    ) -> BackendFuture<'_, Vec<hanafubuki_agent_client_types::AgentLiveSession>> {
        Box::pin(async move {
            let mut live: Vec<hanafubuki_agent_client_types::AgentLiveSession> = self
                .service
                .request(method::METHOD_SESSION_LIVE, &())
                .await?;
            for row in &mut live {
                row.session_id = self.local_id(row.session_id.value());
                row.parent = row.parent.map(|id| self.local_id(id.value()));
            }
            Ok(live)
        })
    }
    fn task_view(&self, root: AgentSessionId) -> BackendFuture<'_, AgentTaskView> {
        Box::pin(async move {
            let mut view: AgentTaskView = self
                .service
                .request(
                    method::METHOD_BACKGROUND_TASK_VIEW,
                    &SessionIdParams {
                        session_id: self.peer_of(root)?,
                    },
                )
                .await?;
            self.map_task_ids(&mut view.tasks);
            view.details = view
                .details
                .into_iter()
                .map(|(id, details)| (self.local_id(id.value()), details))
                .collect();
            Ok(view)
        })
    }
    fn terminal_output(
        &self,
        root: AgentSessionId,
        target: AgentTerminalTarget,
        offset: u64,
    ) -> BackendFuture<'_, Option<AgentExecutionOutput>> {
        Box::pin(async move {
            self.service
                .request(
                    method::METHOD_BACKGROUND_TERMINAL_OUTPUT,
                    &hanafubuki_agent_app_server_protocol::payload::TerminalOutputParams {
                        session_id: self.peer_of(root)?,
                        target: self.peer_terminal(target)?,
                        offset,
                    },
                )
                .await
        })
    }

    fn control_task(
        &self,
        root: AgentSessionId,
        mut action: AgentTaskAction,
    ) -> BackendFuture<'_, ()> {
        Box::pin(async move {
            match &mut action {
                AgentTaskAction::CloseAgent { session_id } => {
                    *session_id = AgentSessionId::new(self.peer_of(*session_id)?)
                }
                AgentTaskAction::CloseTerminal(target) => *target = self.peer_terminal(*target)?,
                AgentTaskAction::CloseRootTerminals { targets } => {
                    for target in targets {
                        *target = self.peer_terminal(*target)?;
                    }
                }
                AgentTaskAction::Resume => {}
            }
            self.service
                .request(
                    method::METHOD_BACKGROUND_CONTROL,
                    &hanafubuki_agent_app_server_protocol::payload::BackgroundControlParams {
                        session_id: self.peer_of(root)?,
                        action,
                    },
                )
                .await
        })
    }
    fn terminals(
        &self,
        session: AgentSessionId,
    ) -> BackendFuture<'_, Vec<AgentBackgroundTerminalSnapshot>> {
        Box::pin(async move {
            self.service
                .request(
                    method::METHOD_BACKGROUND_TERMINALS,
                    &SessionIdParams {
                        session_id: self.peer_of(session)?,
                    },
                )
                .await
        })
    }

    fn stop_terminals(
        &self,
        session: AgentSessionId,
    ) -> BackendFuture<'_, AgentBackgroundTerminalStopOutcome> {
        Box::pin(async move {
            self.service
                .request(
                    method::METHOD_BACKGROUND_STOP_TERMINALS,
                    &SessionIdParams {
                        session_id: self.peer_of(session)?,
                    },
                )
                .await
        })
    }
}
