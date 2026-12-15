use super::*;
use crate::session_driver::Discard;
use crate::AgentWorkspaceRoots;
use hanafubuki_agent_app_server_protocol::threads::{ThreadChange, ThreadPreview};
use hanafubuki_agent_kernel::{
    AgentSessionHeadForkRequest, AgentSessionTitleRenameRequest, AgentThreadOrigin,
};

impl ThreadSessions {
    pub(crate) async fn preview(
        &self,
        access: &ThreadAccess,
        change: &ThreadChange,
    ) -> Result<ThreadPreview> {
        if let ThreadChange::Create { workspace, .. } = change {
            let roots = self.creation_roots(access, workspace.as_deref()).await?;
            let workspaces = roots
                .roots()
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect::<Vec<String>>();
            return Ok(ThreadPreview {
                title: None,
                stamp: stamp(&workspaces)?,
                workspaces,
            });
        }
        let id = AgentSessionId::new(change.target().ok_or_else(unavailable)?);
        let view = self.destination(access, id).await?;
        let workspaces: Vec<_> = view.workspace.into_iter().collect();
        let stamp = if matches!(change, ThreadChange::Send { .. }) {
            stamp(&workspaces)?
        } else {
            view.cursor
        };
        Ok(ThreadPreview {
            title: view.title,
            workspaces,
            stamp,
        })
    }

    async fn creation_roots(
        &self,
        access: &ThreadAccess,
        selected: Option<&str>,
    ) -> Result<AgentWorkspaceRoots> {
        if access.node.is_some() {
            let selected = match (selected, access.create_workspaces.as_slice()) {
                (Some(value), choices) => choices.iter().find(|choice| choice.as_str() == value),
                (None, [only]) => Some(only),
                _ => None,
            }
            .ok_or_else(|| failed("Choose one workspace authorized by this thread node"))?
            .clone();
            return self
                .blocking
                .run("resolve approved thread workspace", move || {
                    AgentWorkspaceRoots::resolve_session([selected]).map_err(failed)
                })
                .await?;
        }
        if selected.is_some() {
            return Err(unavailable());
        }
        self.driver
            .workspace_roots_async(access.source)
            .await
            .map_err(failed)
    }

    pub(crate) async fn apply(
        &self,
        access: ThreadAccess,
        origin: AgentThreadOrigin,
        change: ThreadChange,
        expected: String,
        cancel: &CancellationToken,
    ) -> Result<ThreadView> {
        if cancel.is_cancelled() {
            return Err(AgentToolError::Cancelled);
        }
        match change {
            ThreadChange::Create { prompt, workspace } => {
                let roots = self.creation_roots(&access, workspace.as_deref()).await?;
                let workspaces = roots
                    .roots()
                    .iter()
                    .map(|p| p.to_string_lossy())
                    .collect::<Vec<_>>();
                verify(&expected, &stamp(&workspaces)?)?;
                let driver = self.driver.clone();
                let stop = cancel.clone();
                let id = self
                    .blocking
                    .run("create thread", move || {
                        if stop.is_cancelled() {
                            return Err(AgentToolError::Cancelled);
                        }
                        driver.create_main(roots).map_err(failed)
                    })
                    .await??;
                let view = self.created(id).await;
                Ok(self
                    .send(view.clone(), origin, prompt, cancel)
                    .await
                    .unwrap_or_else(|error| ThreadView {
                        delivery_error: Some(error.to_string()),
                        ..view
                    }))
            }
            ThreadChange::Send { thread_id, prompt } => {
                let view = self
                    .destination(&access, AgentSessionId::new(thread_id))
                    .await?;
                verify(
                    &expected,
                    &stamp(&view.workspace.iter().collect::<Vec<_>>())?,
                )?;
                self.send(view, origin, prompt, cancel).await
            }
            other => {
                let service = self.clone();
                let stop = cancel.clone();
                self.blocking
                    .run("manage thread", move || {
                        service.manage(access, other, expected, stop)
                    })
                    .await?
            }
        }
    }

    fn manage(
        &self,
        access: ThreadAccess,
        change: ThreadChange,
        expected: String,
        cancel: CancellationToken,
    ) -> Result<ThreadView> {
        let id = AgentSessionId::new(change.target().ok_or_else(unavailable)?);
        if access.is_self(id) {
            return Err(unavailable());
        }
        let observed = self.observe(&access, id, None)?;
        verify(&expected, &self.view(&observed, None)?.cursor)?;
        let summary = observed.summary;
        if summary
            .latest_turn_phase
            .is_some_and(|phase| !phase.is_terminal())
        {
            return Err(failed("Wait for the target to finish before managing it"));
        }
        if cancel.is_cancelled() {
            return Err(AgentToolError::Cancelled);
        }
        self.core.activate_session(id).map_err(failed)?;
        let (generation, revision) = (summary.generation, summary.revision);
        let result = match change {
            ThreadChange::Fork { .. } => {
                if summary.latest_turn_phase != Some(AgentTurnPhase::Completed) {
                    return Err(failed(
                        "A fork needs a completed turn at the head of the source",
                    ));
                }
                self.driver
                    .fork_session_at_head(AgentSessionHeadForkRequest {
                        source_session_id: id,
                        source_generation: generation,
                        source_revision: revision,
                    })
                    .map_err(failed)?
                    .session
                    .id
            }
            ThreadChange::Rename { title, .. } => {
                self.core
                    .rename_session(
                        AgentSessionTitleRenameRequest {
                            session_id: id,
                            generation,
                            revision,
                            title,
                        },
                        &Discard,
                    )
                    .map_err(failed)?;
                self.wakes.feed.hint(id);
                id
            }
            ThreadChange::Archive { archived, .. } => {
                if archived {
                    self.driver.archive_session(id, generation, revision)
                } else {
                    self.core.restore_session(id, generation, revision)
                }
                .map_err(failed)?;
                id
            }
            _ => return Err(unavailable()),
        };
        let observation = self.core.observe_thread(result, None).map_err(failed)?;
        self.view(&observation, None)
    }

    async fn created(&self, id: AgentSessionId) -> ThreadView {
        let service = self.clone();
        let observed = self
            .blocking
            .run("inspect new thread", move || {
                let observed = service.core.observe_thread(id, None).map_err(failed)?;
                service.view(&observed, None)
            })
            .await;
        match observed {
            Ok(Ok(view)) => view,
            _ => ThreadView {
                address: ThreadAddress {
                    thread_id: id.value(),
                    ..Default::default()
                },
                state: ThreadState::Unknown,
                cursor: String::new(),
                workspace: None,
                title: None,
                updated_at: None,
                receipt: None,
                delivery_error: None,
                outcome: None,
                answer: None,
            },
        }
    }
}

fn stamp(value: &impl serde::Serialize) -> Result<String> {
    Ok(hex::encode(Sha256::digest(
        serde_json::to_vec(value).map_err(failed)?,
    )))
}

fn verify(expected: &str, current: &str) -> Result<()> {
    if expected == current {
        Ok(())
    } else {
        Err(failed("Thread target changed. Review the operation again."))
    }
}
