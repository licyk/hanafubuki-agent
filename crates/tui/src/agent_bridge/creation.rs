//! The first operation needs a session with the chosen working tree and permissions.
//! A failed setup leaves a real session, which a later explicit submission reuses.
use super::{permissions, AgentBridge, AgentReply, TurnEnd, TurnUpdate};
use crate::app_event::{AgentCommand, AppEvent, Op};
use crate::user_message::UserMessage;
use hanafubuki_agent_session_types::{
    AgentSessionId, AgentSessionMode, AgentSessionTitleRenameRequest,
};

impl AgentBridge {
    pub(super) fn create_session(&mut self, waiting: Vec<Op>) {
        self.creating = Some(waiting);
        let backend = self.backend.clone();
        let model = self.model.clone();
        let role = self.role.clone();
        let roots = self.workspace_roots_override().map(|roots| {
            roots
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect()
        });
        let title = self.pending_title.take();
        let worktree = self.pending_worktree.clone();
        let instructions_file = self.launch_instructions.clone();
        let tx = self.app_event_tx.clone();
        let existing = self.session_id;
        let (permission, sandbox) = self.pending_permissions;
        self.io.handle().spawn(async move {
            let id = if let Some(session) = existing {
                session
            } else {
                match backend
                    .create_session(
                        AgentSessionMode::Default,
                        role,
                        model,
                        roots,
                        instructions_file,
                    )
                    .await
                {
                    Ok(id) => id,
                    Err(error) => {
                        tx.send(AppEvent::AgentReply(AgentReply::SessionNotCreated(error)));
                        return;
                    }
                }
            };
            // An explicit /clear NAME rename requires the current generation and
            // revision. Ordinary creation can submit directly with the returned ID.
            if let Some(title) = title {
                let rename = async {
                    let snapshot = backend.read_snapshot(id).await?;
                    backend
                        .rename_session(AgentSessionTitleRenameRequest {
                            session_id: id,
                            generation: snapshot.generation,
                            revision: snapshot.revision,
                            title,
                        })
                        .await
                };
                if let Err(error) = rename.await {
                    tx.send(AppEvent::AgentReply(AgentReply::Failed(format!(
                        "the session was not named: {error}"
                    ))));
                }
            }
            let setup = async {
                permissions::apply_modes(backend.as_ref(), id, permission, sandbox).await?;
                if let Some(path) = worktree {
                    backend.worktree_bind(id, path.clone()).await.map_err(|e| {
                        format!(
                            "the session was not bound to the worktree {}: {e}",
                            path.display()
                        )
                    })?;
                }
                Ok(())
            }
            .await;
            tx.send(AppEvent::AgentReply(AgentReply::SessionCreated(id, setup)));
        });
    }

    pub(super) fn session_created(
        &mut self,
        id: AgentSessionId,
        setup: Result<(), String>,
    ) -> Option<TurnUpdate> {
        self.pending_remote_workspace = None;
        self.session_id = Some(id);
        self.replay = Default::default();
        self.setup_failed = setup.is_err();
        if let Err(error) = setup {
            self.load_session_status(None);
            let number = self.backend.thread_id(id).unwrap_or(id.value());
            return self.creation_failed(format!(
                "Session {number} was created but setup failed. Nothing was sent. Submit again to retry setup in this session. {error}"
            ));
        }
        self.pending_worktree = None;
        for op in self.creating.take().unwrap_or_default() {
            if let Some(update) = self.submit(op) {
                self.app_event_tx
                    .send(AppEvent::AgentReply(AgentReply::Update(Box::new(update))));
            }
        }
        self.load_session_status(None);
        None
    }

    pub(super) fn creation_failed(&mut self, error: String) -> Option<TurnUpdate> {
        let mut drafts = Vec::new();
        let mut plan = None;
        for op in self.not_created(&error).unwrap_or_default() {
            match op {
                Op::Command(AgentCommand::EnterPlan(message)) => plan = Some(message),
                Op::UserInput(message) => drafts.push(message),
                Op::UserShellCommand(command) => {
                    drafts.push(UserMessage::from_text(format!("!{command}")))
                }
                Op::QueueInput { id, .. } => {
                    self.app_event_tx
                        .send(AppEvent::AgentReply(AgentReply::Update(Box::new(
                            TurnUpdate::InputError(id, error.clone(), true),
                        ))));
                }
                _ => {}
            }
        }
        if let Some(message) = plan {
            return Some(TurnUpdate::PlanEntered(message, Err(error)));
        }
        if drafts.is_empty() {
            Some(TurnUpdate::Error(error))
        } else {
            Some(TurnUpdate::Ended(TurnEnd::NotStarted {
                error,
                draft: UserMessage::join(drafts),
            }))
        }
    }
}
