//! Headless commands attached to an existing daemon use its session and process owners.
use super::answers::{Answers, ApprovePolicy};
use super::output::Output;
use crate::cli::GlobalArgs;
use crate::exit::{CANCELLED, FAILURE, SUCCESS, UNANSWERED};
use hanafubuki_agent::{
    AgentBackgroundTasks, AgentEvent, AgentEventBatch, AgentEventKind, AgentSessionId,
    AgentSessionRuntimeSnapshot, AgentTurnTerminalReason, AgentWakeState,
};
use hanafubuki_agent_app_server_client as client;
use hanafubuki_agent_app_server_protocol::{
    method, payload::TurnIdentity, SessionCreateParams, SessionIdParams,
};
use std::sync::Arc;
use tokio::sync::{broadcast, mpsc, oneshot};

enum Interaction {
    Approval(
        client::ApprovalRequest,
        oneshot::Sender<client::ApprovalDecision>,
    ),
    Question(
        client::QuestionRequest,
        oneshot::Sender<client::QuestionOutcome>,
    ),
}

struct Terminal(mpsc::UnboundedSender<Interaction>);

impl client::ApprovalDecider for Terminal {
    fn decide<'a>(&'a self, request: &'a client::ApprovalRequest) -> client::DecisionFuture<'a> {
        let (send, receive) = oneshot::channel();
        let _ = self.0.send(Interaction::Approval(request.clone(), send));
        Box::pin(async move { receive.await.unwrap_or(client::ApprovalDecision::Deny) })
    }
}
impl client::QuestionAnswerer for Terminal {
    fn answer<'a>(&'a self, request: &'a client::QuestionRequest) -> client::AnswerFuture<'a> {
        let (send, receive) = oneshot::channel();
        let _ = self.0.send(Interaction::Question(request.clone(), send));
        Box::pin(async move { receive.await.unwrap_or(client::QuestionOutcome::Cancelled) })
    }
}

pub(super) async fn run(
    global: &GlobalArgs,
    target: client::RemoteConfig,
    prompt: String,
    policy: ApprovePolicy,
    output: &mut dyn Output,
) -> Result<u8, String> {
    let (send, mut requests) = mpsc::unbounded_channel();
    let terminal = Arc::new(Terminal(send));
    let service =
        client::RemoteAgentService::new(target, terminal.clone(), terminal, Default::default());
    service.connect().await?;
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let roots = std::iter::once(cwd.join(global.cd.as_deref().unwrap_or(&cwd)))
        .chain(global.add_dirs.iter().map(|p| cwd.join(p)))
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let id = service
        .create_session_with_options(SessionCreateParams {
            model: global.model.clone(),
            instructions_file: global
                .instructions_file
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
            role: global.role.clone(),
            workspace_roots: Some(roots),
            ..Default::default()
        })
        .await?;
    if let Some(mode) = global.permission_mode {
        service
            .set_session_permission_mode(id, mode.key_value())
            .await?;
    }
    let mut events = service.subscribe()?;
    let mut run = Run {
        service: &service,
        session: id,
        sequence: 0,
        turn: None,
        answers: Answers::new(policy),
        output,
        unanswered: false,
        finished: None,
    };
    run.output.session(AgentSessionId::new(id));
    service.prompt(id, &prompt).await?;
    loop {
        tokio::select! {
            event=events.recv()=> match event {
                Ok(client::RemoteEvent::SessionEvent {session_id,event}) if session_id==id.to_string() => {
                    let event: AgentEvent=serde_json::from_value(event).map_err(|e| e.to_string())?;
                    if event.sequence.value()>run.sequence+1 { run.catch_up().await?; }
                    run.consume(&event);
                }
                Ok(client::RemoteEvent::ConnectionLost{reason}) => return Err(format!("session {id} lost its connection: {reason}")),
                Ok(client::RemoteEvent::ServerShutdown {..}) => return Err(format!("server shut down during session {id}")),
                Err(broadcast::error::RecvError::Lagged(_)) => run.catch_up().await?,
                Err(broadcast::error::RecvError::Closed) => return Err("daemon event stream closed".into()),
                Ok(_) => {}
            },
            Some(request)=requests.recv() => run.answer(request).await?,
            interrupt=tokio::signal::ctrl_c()=> {
                interrupt.map_err(|e| e.to_string())?;
                if run.finished.is_some() {run.close_background().await?;return Ok(CANCELLED);}
                let turn=run.turn.clone();
                service.cancel_turn(id,turn).await?;
            }
        }
        if let Some(code) = run.finished {
            if code == CANCELLED {
                run.close_background().await?;
            }
            if code != SUCCESS || run.settled().await? {
                service.stop();
                return Ok(code);
            }
        }
    }
}

struct Run<'a> {
    service: &'a client::RemoteAgentService,
    session: u64,
    sequence: u64,
    turn: Option<TurnIdentity>,
    answers: Answers,
    output: &'a mut dyn Output,
    unanswered: bool,
    finished: Option<u8>,
}

impl Run<'_> {
    fn consume(&mut self, event: &AgentEvent) {
        if event.session_id.value() != self.session || event.sequence.value() <= self.sequence {
            return;
        }
        self.sequence = event.sequence.value();
        self.output.event(event);
        self.output.async_questions(event);
        match &event.kind {
            AgentEventKind::TurnStarted { .. } => {
                self.finished = None;
                self.turn = event.turn_id.map(|id| TurnIdentity {
                    turn_id: id.to_string(),
                    generation: event.generation.value(),
                });
            }
            AgentEventKind::TurnCompleted { .. } => self.finished = Some(SUCCESS),
            AgentEventKind::TurnCancelled { .. } if self.unanswered => {
                self.finished = Some(UNANSWERED)
            }
            AgentEventKind::TurnCancelled {
                reason: AgentTurnTerminalReason::UserInterrupted,
            } => self.finished = Some(CANCELLED),
            AgentEventKind::TurnFailed { .. } | AgentEventKind::TurnCancelled { .. } => {
                self.finished = Some(FAILURE)
            }
            _ => {}
        }
    }
    async fn catch_up(&mut self) -> Result<(), String> {
        let batch: AgentEventBatch = serde_json::from_value(
            self.service
                .events(self.session, Some(self.sequence))
                .await?,
        )
        .map_err(|e| e.to_string())?;
        if batch.truncated {
            return Err(format!(
                "session {} exceeded the retained event journal; reopen its transcript",
                self.session
            ));
        }
        for event in &batch.events {
            self.consume(event);
        }
        Ok(())
    }
    async fn answer(&mut self, interaction: Interaction) -> Result<(), String> {
        let (sid, rid) = match &interaction {
            Interaction::Approval(req, _) => (&req.session_id, &req.request_id),
            Interaction::Question(req, _) => (&req.session_id, &req.request_id),
        };
        let session = sid.parse::<u64>().map_err(|e| e.to_string())?;
        let batch: AgentEventBatch =
            serde_json::from_value(self.service.events(session, None).await?)
                .map_err(|e| e.to_string())?;
        let asker = (session != self.session).then(|| session.to_string());
        if asker.is_none() {
            for event in &batch.events {
                self.consume(event);
            }
        }
        let request_id = rid.parse::<u64>().map_err(|e| e.to_string())?;
        match interaction {
            Interaction::Approval(_, answer) => {
                let request = batch
                    .events
                    .iter()
                    .rev()
                    .find_map(|event| match &event.kind {
                        AgentEventKind::ApprovalRequested { request }
                            if request.request_id.value() == request_id =>
                        {
                            Some(request)
                        }
                        _ => None,
                    });
                let decision = request.map(|request| {
                    let tool = batch
                        .events
                        .iter()
                        .rev()
                        .find_map(|event| match &event.kind {
                            AgentEventKind::ToolStarted { call_id, name, .. }
                                if *call_id == request.operation_id =>
                            {
                                Some(name.as_str())
                            }
                            _ => None,
                        });
                    self.answers
                        .approval(request, tool, asker.as_deref(), self.output)
                });
                let _ = answer.send(match decision {
                    Some(hanafubuki_agent::ApprovalUserDecision::AllowOnce) => {
                        client::ApprovalDecision::AllowOnce
                    }
                    Some(hanafubuki_agent::ApprovalUserDecision::AllowForSession) => {
                        client::ApprovalDecision::AllowForSession
                    }
                    _ => client::ApprovalDecision::Deny,
                });
            }
            Interaction::Question(_, answer) => {
                let answers = batch
                    .events
                    .iter()
                    .rev()
                    .find_map(|event| match &event.kind {
                        AgentEventKind::UserInputRequested { request }
                            if request.request_id.value() == request_id =>
                        {
                            Some(request)
                        }
                        _ => None,
                    })
                    .and_then(|request| {
                        self.answers
                            .questions(request, asker.as_deref(), self.output)
                    });
                let outcome = match answers {
                    Some(answers) => client::QuestionOutcome::Answered(
                        serde_json::to_value(answers).map_err(|e| e.to_string())?,
                    ),
                    None => {
                        self.unanswered |= session == self.session;
                        client::QuestionOutcome::Cancelled
                    }
                };
                let _ = answer.send(outcome);
            }
        }
        Ok(())
    }
    async fn tasks(&self) -> Result<AgentBackgroundTasks, String> {
        serde_json::from_value(self.service.background_tasks(self.session).await?)
            .map_err(|e| e.to_string())
    }
    async fn settled(&self) -> Result<bool, String> {
        let tasks = self.tasks().await?;
        if tasks.wake != AgentWakeState::On {
            return Ok(true);
        }
        if !tasks.work.is_empty() || tasks.pending_wake_events > 0 {
            return Ok(false);
        }
        let snapshot: AgentSessionRuntimeSnapshot =
            serde_json::from_value(self.service.snapshot(self.session).await?)
                .map_err(|e| e.to_string())?;
        Ok(snapshot.turn.is_some_and(|turn| {
            turn.phase.is_terminal()
                && self
                    .turn
                    .as_ref()
                    .is_some_and(|seen| seen.turn_id == turn.id.to_string())
        }))
    }
    async fn close_background(&self) -> Result<(), String> {
        use hanafubuki_agent_app_server_protocol::payload::BackgroundControlParams;
        for child in self.tasks().await?.agents.into_iter().filter(|child| {
            child.parent_session_id.value() == self.session
                && matches!(
                    child.status,
                    hanafubuki_agent::AgentSubagentState::Running
                        | hanafubuki_agent::AgentSubagentState::Waiting
                )
        }) {
            self.service
                .request::<_, ()>(
                    method::METHOD_BACKGROUND_CONTROL,
                    &BackgroundControlParams {
                        session_id: self.session,
                        action: hanafubuki_agent::AgentTaskAction::CloseAgent {
                            session_id: child.session_id,
                        },
                    },
                )
                .await?;
        }
        self.service
            .request::<_, serde_json::Value>(
                method::METHOD_BACKGROUND_STOP_TERMINALS,
                &SessionIdParams {
                    session_id: self.session,
                },
            )
            .await?;
        Ok(())
    }
}
