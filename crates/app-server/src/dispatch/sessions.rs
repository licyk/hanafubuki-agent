//! The session lifecycle the server answers: which sessions exist, and
//! copying, archiving, restoring and deleting them.
//!
//! Each reads the session's snapshot first, because resolving a session needs
//! its current generation and revision and a client names only the session.

use super::*;
use hanafubuki_agent::AgentSessionParentFilter;
use hanafubuki_agent_app_server_protocol::payload::SessionListParent;

impl AppServer {
    pub(super) async fn create_session(
        &mut self,
        params: Option<Value>,
    ) -> Result<Value, RpcError> {
        let params: SessionCreateParams = decode(params)?;
        let mode = match params.mode.as_deref() {
            None | Some("default") => AgentSessionMode::Default,
            Some("plan") => AgentSessionMode::Plan,
            Some(other) => {
                return Err(RpcError::invalid_params(
                    "mode",
                    format!("`{other}` is neither `default` nor `plan`"),
                ))
            }
        };
        let paths = match params.workspace_roots {
            Some(paths) => paths,
            None => self
                .agent
                .workspace_roots()
                .map_err(RpcError::internal)?
                .into_vec()
                .into_iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect(),
        };
        let snapshot = self
            .agent
            .create_session_with_options(
                mode,
                params.role,
                params.model,
                Some(paths),
                params.instructions_file,
            )
            .await
            .map_err(RpcError::internal)?;
        self.hold(snapshot.id);
        to_value(SessionCreateResult {
            session_id: snapshot.id.value(),
            mode: mode_name(snapshot.mode).to_string(),
            role: snapshot.role,
        })
    }

    /// The session as this Agent has it: what a client reads after creating
    /// one, to fill a header without guessing.
    pub(super) fn session_snapshot(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionIdParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
        let snapshot = self
            .agent
            .snapshot(session_id)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(snapshot)
    }

    pub(super) fn list(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionListParams = decode(params)?;
        let lifecycle = match params.lifecycle.as_deref() {
            None | Some("available") => hanafubuki_agent::AgentSessionLifecycle::Available,
            Some("archived") => hanafubuki_agent::AgentSessionLifecycle::Archived,
            Some(other) => {
                return Err(RpcError::invalid_params(
                    "lifecycle",
                    format!("`{other}` is neither `available` nor `archived`"),
                ))
            }
        };
        let page = self
            .agent
            .list_sessions_page(hanafubuki_agent::AgentSessionListRequest {
                with_turns: params.with_turns,
                page_size: params.page_size.unwrap_or(50),
                cursor: params.cursor,
                lifecycle,
                search: params.search,
                cwd: params.cwd,
                direction: match params.direction.as_deref() {
                    None | Some("descending") => {
                        hanafubuki_agent::AgentHistorySortDirection::Descending
                    }
                    Some("ascending") => hanafubuki_agent::AgentHistorySortDirection::Ascending,
                    Some(other) => {
                        return Err(RpcError::invalid_params(
                            "direction",
                            format!("`{other}` is neither `ascending` nor `descending`"),
                        ))
                    }
                },
                parent: match params.parent {
                    SessionListParent::TopLevel => Default::default(),
                    SessionListParent::ChildrenOf(id) => {
                        AgentSessionParentFilter::ChildrenOf(AgentSessionId::new(id))
                    }
                },
            })
            .map_err(|error| RpcError::internal(error.to_string()))?;
        if params.include_projects {
            return to_value(hanafubuki_agent::group_project_sessions(page));
        }
        to_value(page)
    }

    pub(super) fn fork(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionForkParams = decode(params)?;
        let session_id = self.controlled(params.session_id)?;
        let snapshot = self
            .agent
            .snapshot(session_id)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        // Forking at the head copies the whole conversation and restores no
        // prompt; forking before a turn puts that turn's prompt back.
        let (forked, restored_prompt) = if params.at_head {
            let outcome = self
                .agent
                .fork_session_at_head(hanafubuki_agent::AgentSessionHeadForkRequest {
                    source_session_id: session_id,
                    source_generation: snapshot.generation,
                    source_revision: snapshot.revision,
                })
                .map_err(RpcError::internal)?;
            (outcome.session.id, None)
        } else {
            let before_turn = params.before_turn_id.ok_or_else(|| {
                RpcError::invalid_params("beforeTurnId", "a fork not at the head names its turn")
            })?;
            let outcome = self
                .agent
                .fork_session_before_turn(hanafubuki_agent::AgentSessionForkRequest {
                    source_session_id: session_id,
                    source_generation: snapshot.generation,
                    source_revision: snapshot.revision,
                    before_turn_id: parse_turn(&before_turn)?,
                })
                .map_err(RpcError::internal)?;
            (outcome.session.id, Some(outcome.restored_prompt))
        };
        self.hold(forked);
        to_value(SessionForkResult {
            session_id: forked.value(),
            restored_prompt,
        })
    }

    pub(super) fn archive(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionIdParams = decode(params)?;
        let session_id = self.controlled(params.session_id)?;
        let snapshot = self
            .agent
            .snapshot(session_id)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        self.agent
            .archive_session(session_id, snapshot.generation, snapshot.revision)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        Ok(Value::Object(serde_json::Map::new()))
    }

    pub(super) fn restore(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionIdParams = decode(params)?;
        let session_id = self.controlled(params.session_id)?;
        let summary = self
            .agent
            .session_summary(session_id)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        self.agent
            .restore_session(session_id, summary.generation, summary.revision)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        Ok(Value::Object(serde_json::Map::new()))
    }

    pub(super) fn delete(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionIdParams = decode(params)?;
        let session_id = self.controlled(params.session_id)?;
        let snapshot = self
            .agent
            .snapshot(session_id)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        self.agent
            .delete_session_confirmed(session_id, snapshot.generation, snapshot.revision)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        Ok(Value::Object(serde_json::Map::new()))
    }

    pub(super) fn set_working_directory(
        &mut self,
        params: Option<Value>,
    ) -> Result<Value, RpcError> {
        let params: SessionWorkingDirectorySetParams = decode(params)?;
        let session_id = self.controlled(params.session_id)?;
        let snapshot = self
            .agent
            .snapshot(session_id)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        let roots = self
            .agent
            .session_workspace_roots(session_id)
            .map_err(RpcError::internal)?;
        let path = self
            .agent
            .resolve_working_directory(Some(roots.primary()), std::path::Path::new(&params.path))
            .map_err(RpcError::internal)?;
        self.agent
            .set_session_workspace(hanafubuki_agent::AgentSessionWorkspaceRequest {
                session_id,
                generation: snapshot.generation,
                revision: snapshot.revision,
                paths: std::iter::once(path.native_text().to_string())
                    .chain(params.additional_roots)
                    .collect(),
            })
            .map_err(|error| RpcError::internal(error.to_string()))?;
        let roots = self
            .agent
            .session_workspace_roots(session_id)
            .map_err(RpcError::internal)?;
        to_value(serde_json::json!({ "cwd": roots.primary(), "roots": roots.roots() }))
    }

    pub(super) fn working_directory(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionIdParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
        let summary = self
            .agent
            .session_summary(session_id)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(serde_json::json!({ "cwd": summary.cwd }))
    }

    pub(super) fn events(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionEventsParams = decode(params)?;
        let session_id = self.subscribed(params.session_id)?;
        let after = params
            .from_sequence
            .map(hanafubuki_agent::AgentEventSequence::new);
        let batch = self
            .agent
            .events_since(session_id, after)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(batch)
    }
    pub(super) fn file_references(&self, params: Option<Value>) -> Result<Value, RpcError> {
        let request: hanafubuki_agent::AgentTranscriptPageRequest = decode(params)?;
        self.known(request.session_id.value())?;
        to_value(
            self.agent
                .file_references(request)
                .map_err(RpcError::internal)?,
        )
    }
    pub(super) fn presented_page(&self, params: Option<Value>) -> Result<Value, RpcError> {
        let request: hanafubuki_agent::AgentTranscriptPageRequest = decode(params)?;
        if request.direction != hanafubuki_agent::AgentHistorySortDirection::Descending {
            return Err(RpcError::invalid_params(
                "direction",
                "presented pages read newest history first",
            ));
        }
        let id = self.known(request.session_id.value())?;
        let side = self
            .agent
            .snapshot(id)
            .map_err(|e| RpcError::internal(e.to_string()))?
            .origin
            == Some(hanafubuki_agent::AgentSessionOrigin::Side);
        let older = request.cursor.is_some();
        let page = self
            .agent
            .read_transcript_page(request)
            .map_err(|e| RpcError::internal(e.to_string()))?;
        let page = self
            .agent
            .present_transcript_page(id, page, side, older)
            .map_err(|e| RpcError::internal(e.to_string()))?;
        if self.capabilities.rich_history {
            return to_value(page);
        }
        classic_presented_page(page)
    }

    pub(super) fn tool_display(&self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: hanafubuki_agent_app_server_protocol::payload::ToolDisplayParams =
            decode(params)?;
        let id = self.known(params.session_id)?;
        let found = self
            .agent
            .tool_display_at(
                id,
                params.turn_id.map(AgentTurnId::new),
                &params.call_id,
                None,
            )
            .map_err(|e| RpcError::internal(e.to_string()))?;
        to_value(found.map(|(_, display)| display))
    }
    /// One page of the session's transcript, which the interface replays.
    pub(super) fn history_transcript(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let request: hanafubuki_agent::AgentTranscriptPageRequest = decode(params)?;
        let page = self
            .agent
            .read_transcript_page(request)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(page)
    }

    /// The composer's recent inputs. Older clients expect a list of strings.
    pub(super) fn history_recent_messages(
        &mut self,
        params: Option<Value>,
    ) -> Result<Value, RpcError> {
        let params: RecentMessagesParams = decode(params)?;
        if params.include_origin {
            return to_value(
                self.agent
                    .recent_user_inputs(params.maximum, params.after)
                    .map_err(|error| RpcError::internal(error.to_string()))?,
            );
        }
        let messages = self
            .agent
            .recent_user_messages(params.maximum, params.after)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(messages)
    }

    /// Renames the session, as `/rename` does on this machine.
    pub(super) fn session_rename(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let request: hanafubuki_agent::AgentSessionTitleRenameRequest = decode(params)?;
        self.controlled(request.session_id.value())?;
        let summary = self
            .agent
            .rename_session(request, &Discard)
            .map_err(RpcError::internal)?;
        to_value(summary)
    }

    /// Forks the session before a turn, so its message can be edited, as the
    /// backtrack view does on this machine.
    pub(super) fn session_edit_from_turn(
        &mut self,
        params: Option<Value>,
    ) -> Result<Value, RpcError> {
        let params: EditFromTurnParams = decode(params)?;
        let session_id = self.controlled(params.session_id)?;
        let edited = self
            .agent
            .edit_from_turn(session_id, parse_turn(&params.turn_id)?)
            .map_err(RpcError::internal)?;
        self.hold(edited.session.id);
        to_value(edited)
    }

    pub(super) fn settle_question(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let answer: QuestionAnswer = decode(params)?;
        let session_id = self.controlled(answer.session_id)?;
        // The answer goes to the turn that is waiting for it, as a local
        // one's does. Without this the slot was settled and the kernel never
        // learned the answers, which left the question open on the server
        // while the client believed it had answered.
        let answers: Vec<hanafubuki_agent::AgentUserInputAnswer> = if answer.cancelled {
            Vec::new()
        } else {
            serde_json::from_value(answer.answers.unwrap_or(Value::Null)).map_err(|error| {
                RpcError::invalid_params("answers", format!("the answers were not read: {error}"))
            })?
        };
        self.agent
            .resolve_user_input(
                session_id,
                parse_turn(&answer.turn_id)?,
                parse_generation(answer.generation)?,
                parse_user_input(&answer.request_id)?,
                answers,
            )
            .map_err(RpcError::internal)?;
        Ok(Value::Object(serde_json::Map::new()))
    }

    pub(super) fn resume(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionResumeParams = decode(params)?;
        let session_id = AgentSessionId::new(params.session_id);
        // A session the server does not have in memory may still be on disk
        // from the process before this one; a session with no file at all is
        // the client's mistake, and both are told apart by this call.
        //
        // The answer to `has_model` is what the client reports as needing a
        // model, so it is part of the answer rather than a separate question.
        let has_model = self
            .agent
            .resume_session(session_id)
            .map_err(|error| match error {
                hanafubuki_agent::AgentError::SessionNotFound => RpcError::invalid_params(
                    "sessionId",
                    format!("session {session_id} was not found"),
                ),
                cause => RpcError::new(
                    hanafubuki_agent_app_server_protocol::error::SESSION_RECOVERY_FAILED,
                    format!("could not activate saved session {session_id}: {cause}"),
                ),
            })?;
        self.hold(session_id);
        let snapshot = self
            .agent
            .snapshot(session_id)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        let sink = self.sink();
        // A connection that just joined gets the pending approval or
        // question again; the subscribers already asked are not asked twice.
        sink.restore_pending(&snapshot, Some(self.connection));
        for child in self.routes.children_of(session_id.value()) {
            if let Ok(child) = self.agent.snapshot(AgentSessionId::new(child)) {
                sink.restore_pending(&child, Some(self.connection));
            }
        }
        // What the client missed, so taking a session over and catching up is
        // one call rather than three.
        let after = params
            .from_sequence
            .map(hanafubuki_agent::AgentEventSequence::new);
        let batch = self
            .agent
            .events_since(session_id, after)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        let events = batch
            .events
            .into_iter()
            .map(|event| serde_json::to_value(event).unwrap_or(Value::Null))
            .collect();
        to_value(SessionResumeResult {
            snapshot: serde_json::to_value(snapshot).unwrap_or(Value::Null),
            events,
            truncated: batch.truncated,
            oldest_available_sequence: batch.oldest_available_sequence.value(),
            next_sequence: batch.next_sequence.value(),
            has_model,
            control: self
                .routes
                .control_state(session_id.value(), self.connection),
        })
    }

    /// `session/control`: shared (every subscriber may write) or exclusive
    /// (the caller becomes the controller, the other subscribers read). Every
    /// subscriber is told its new state; a displaced controller gets
    /// `session.controlLost` too.
    pub(super) fn session_control(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: hanafubuki_agent_app_server_protocol::payload::SessionControlParams =
            decode(params)?;
        let session_id = self.subscribed(params.session_id)?;
        let change = self
            .routes
            .control(session_id.value(), self.connection, params.mode)
            .ok_or_else(|| {
                RpcError::invalid_params(
                    "sessionId",
                    format!(
                        "this connection does not follow session {}",
                        params.session_id
                    ),
                )
            })?;
        change.notify(&self.routes, session_id.value());
        let state = self
            .routes
            .control_state(session_id.value(), self.connection);
        to_value(
            hanafubuki_agent_app_server_protocol::payload::SessionControlResult {
                mode: state.mode,
                can_write: state.can_write,
            },
        )
    }
}

/// A rename reports nothing a client has not asked for: the summary is the
/// answer, and the events it would emit belong to a turn.
struct Discard;

impl hanafubuki_agent::AgentEventSink for Discard {
    fn emit(&self, _event: hanafubuki_agent::AgentEvent) {}
}

/// Protocol 2 before attributed messages. Keep the canonical page cursor even
/// when the page contains only timing metadata.
fn classic_presented_page(page: hanafubuki_agent::AgentPresentedPage) -> Result<Value, RpcError> {
    use hanafubuki_agent::AgentTranscriptEntry;
    let mut items = Vec::with_capacity(page.items.len());
    for item in page.items {
        items.push(match item {
            AgentTranscriptEntry::Assistant { text, .. } => {
                serde_json::json!({"type":"assistant", "value":text})
            }
            AgentTranscriptEntry::FinalAnswer { source, turn, .. } => {
                serde_json::json!({"type":"finalAnswer","value":{"source":source,"turn":turn}})
            }
            AgentTranscriptEntry::Plan { text, .. } => {
                serde_json::json!({"type":"plan","value":text})
            }
            AgentTranscriptEntry::BackgroundUpdates { updates, .. } => {
                serde_json::json!({"type":"backgroundUpdates","value":updates})
            }
            AgentTranscriptEntry::TurnTiming { .. } => continue,
            other => to_value(other)?,
        });
    }
    Ok(
        serde_json::json!({"items":items,"olderCursor":page.older_cursor,"throughRevision":page.through_revision}),
    )
}
