use super::{configured_model_facts, resolve_session_provider, AgentApplicationService};
use crate::{model_api_protocol, ResolvedAgentProvider};
use hanafubuki_agent_kernel::{
    AgentError, AgentEventBatch, AgentEventSequence, AgentSessionId, AgentSessionListRequest,
    AgentSessionOpenResult, AgentSessionPage, AgentSessionRuntimeSnapshot, AgentToolCallDisplay,
    AgentTranscriptPage, AgentTranscriptPageRequest, AgentTurnPageRequest,
};

impl AgentApplicationService {
    /// The session as the interface reads it, activating one whose process
    /// is gone first: a durable session still on disk answers every
    /// display query instead of failing at its first read. Only this
    /// process's model state is restored, so a query about a session
    /// another Agent process still owns stays refused.
    pub fn snapshot(
        &self,
        session_id: AgentSessionId,
    ) -> Result<AgentSessionRuntimeSnapshot, AgentError> {
        self.activate_session(session_id)?;
        self.core.snapshot(session_id)
    }

    pub fn events_since(
        &self,
        session_id: AgentSessionId,
        after: Option<AgentEventSequence>,
    ) -> Result<AgentEventBatch, AgentError> {
        self.core.events_since(session_id, after)
    }

    pub fn session_summary(
        &self,
        session_id: AgentSessionId,
    ) -> Result<hanafubuki_agent_kernel::AgentSessionSummary, AgentError> {
        self.core.session_summary(session_id)
    }

    pub fn list_sessions_page(
        &self,
        request: AgentSessionListRequest,
    ) -> Result<AgentSessionPage, AgentError> {
        self.core.list_sessions_page(request)
    }

    /// `session_id` with its latest transcript. A session this process has
    /// not loaded — one whose process is gone — is activated first, so that
    /// opening it is what makes it continue to work: reading its history
    /// without doing so left a session that showed everything and failed at
    /// its first turn.
    pub fn open_session(
        &self,
        session_id: AgentSessionId,
        page_size: usize,
    ) -> Result<AgentSessionOpenResult, AgentError> {
        if !self.core.is_session_loaded(session_id) {
            if let Err(error) = self.activate_recovered_session(session_id) {
                // The session is opened as it was before recovery existed,
                // and its first turn says what is wrong: more than an
                // interface that cannot show the conversation at all.
                log::warn!("Agent session {session_id} was not recovered: {error}");
            }
        }
        self.core.open_session(session_id, page_size)
    }

    pub(super) fn activate_session(&self, session_id: AgentSessionId) -> Result<(), AgentError> {
        self.core.activate_session(session_id)
    }

    /// Opening a live session preserves the transport selected for its current work.
    pub fn resume_session(&self, session_id: AgentSessionId) -> Result<bool, AgentError> {
        if self.core.is_session_loaded(session_id) {
            let snapshot = self.core.snapshot(session_id)?;
            return Ok(self
                .config
                .providers()
                .ok()
                .and_then(|registry| resolve_session_provider(&registry, &snapshot.provider_id))
                .is_some());
        }
        self.activate_recovered_session(session_id)
    }

    /// Loads `session_id` and gives it a transport, so a session whose
    /// process is gone can be opened, read and continued. Its own Provider
    /// serves it while that one still exists and is enabled; otherwise the
    /// configured default does. With neither, the session loads with no
    /// model — the state the interface already reports as needing one — and
    /// `false` comes back.
    ///
    /// What this does not do: it does not probe the credential (a network
    /// failure must not fail a recovery, and an expired token says so at the
    /// first real turn), and it does not write the transport's Provider back
    /// into the session: the record keeps the Provider it was created with,
    /// so it is served by it again once that one returns.
    ///
    /// Synchronous on purpose: every caller reaches it from an interface
    /// loop or a protocol handler that cannot await, and the work it does is
    /// the blocking kind (a history read, and the kernel's own blocking
    /// phases).
    pub fn activate_recovered_session(
        &self,
        session_id: AgentSessionId,
    ) -> Result<bool, AgentError> {
        let config = self.recovered_session_config(session_id)?;
        let Some((resolved, provider_id)) = self.recovered_session_provider(&config) else {
            self.activate_session(session_id)?;
            return Ok(false);
        };
        let protocol = model_api_protocol(resolved.definition.protocol);
        let configured_facts = configured_model_facts(
            &resolved.definition,
            resolved.policy.context_window_tokens,
            &config.model,
        );
        self.core.activate_model_session(
            protocol,
            crate::service::model_address(&resolved.definition),
            resolved.credential,
            resolved.headers,
            hanafubuki_agent_kernel::ModelRetryPolicy::default(),
            resolved.policy.compaction_capability,
            configured_facts,
            session_id,
        )?;
        log::info!(
            "Agent session {session_id} recovered on Provider {provider_id} for its next turn"
        );
        Ok(true)
    }

    /// The configuration `session_id` records, read from the history store.
    fn recovered_session_config(
        &self,
        session_id: AgentSessionId,
    ) -> Result<hanafubuki_agent_kernel::AgentSessionConfig, AgentError> {
        self.core.recovered_session_config(session_id)
    }

    /// The Provider that serves `config`, as a recovered session takes it:
    /// the session's own while it is still configured and enabled, else the
    /// default one.
    fn recovered_session_provider(
        &self,
        config: &hanafubuki_agent_kernel::AgentSessionConfig,
    ) -> Option<(ResolvedAgentProvider, String)> {
        let registry = self.config.providers().ok()?;
        resolve_session_provider(&registry, &config.provider_id)
    }

    /// Prepares `session_id` for a model operation. Every turn, plan
    /// implementation and compaction passes through here, so the plugin host
    /// is started before the kernel plans tools from its registries.
    pub(super) async fn activate_provider_session(
        &self,
        session_id: AgentSessionId,
    ) -> Result<AgentSessionRuntimeSnapshot, String> {
        self.host.ensure_started().await;
        self.driver.activate_provider_session(session_id).await
    }

    /// What the person sent in the top-level sessions, newest first, each
    /// text once, at most `limit` (and at most
    /// [`RECENT_USER_MESSAGES_MAX`](crate::RECENT_USER_MESSAGES_MAX)):
    /// their messages, steers included, and the `!` commands they ran, as
    /// typed (`!` then the command). With `before` (Unix milliseconds),
    /// only what was recorded before it. It reads the history store: call
    /// it off an interface's thread.
    pub fn recent_user_messages(
        &self,
        limit: usize,
        before: Option<u128>,
    ) -> Result<Vec<String>, AgentError> {
        self.core.recent_user_messages(limit, before)
    }

    /// Like `recent_user_messages`, preserving the origin of each input.
    pub fn recent_user_inputs(
        &self,
        limit: usize,
        before: Option<u128>,
    ) -> Result<Vec<crate::AgentRecentInput>, AgentError> {
        self.core.recent_user_inputs(limit, before)
    }

    pub fn read_transcript_page(
        &self,
        request: AgentTranscriptPageRequest,
    ) -> Result<AgentTranscriptPage, AgentError> {
        self.core.read_transcript_page(request)
    }

    pub fn read_turn_page(
        &self,
        request: AgentTurnPageRequest,
    ) -> Result<AgentTranscriptPage, AgentError> {
        self.core.read_turn_page(request)
    }

    /// How the call `call_id` of the session's history is shown, from its
    /// tool's presenter; `None` when the history has no such call. It reads
    /// the history: call it off an interface's thread.
    pub fn tool_display(
        &self,
        session_id: AgentSessionId,
        call_id: &str,
    ) -> Result<Option<AgentToolCallDisplay>, AgentError> {
        self.core.tool_display(session_id, call_id)
    }

    /// How a call, named as history records it (`namespace`, `name`), with
    /// the model's `arguments` and its committed `output` (with the
    /// `displayMetadata` committed beside it) is shown, for a transcript
    /// read already.
    pub fn present_tool_call(
        &self,
        namespace: Option<&str>,
        name: &str,
        arguments: &serde_json::Value,
        output: Option<(
            &hanafubuki_agent_tool_contracts::ToolOutput,
            &crate::AgentToolDisplayMetadata,
        )>,
    ) -> AgentToolCallDisplay {
        self.core
            .present_tool_call(namespace, name, arguments, output)
    }
}
