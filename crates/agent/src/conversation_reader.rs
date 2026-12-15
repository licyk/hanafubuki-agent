//! What a side request (a title suggestion, a recap) reads of a session:
//! its user and assistant messages, newest first, and its model on its
//! Provider. The narrow port the `titles` and `recap` plugins reach the
//! kernel's sessions through; every method blocks, so the plugins call
//! them on the `BlockingService`.

use std::ops::ControlFlow;
use std::sync::Arc;

use hanafubuki_agent_config::AgentConfig;
use hanafubuki_agent_kernel::{
    AgentError, AgentHistorySortDirection, AgentService, AgentSessionId,
    AgentSessionRuntimeSnapshot, AgentTranscriptPageRequest, ConversationItem, ModelApiProtocol,
    ModelSession, AGENT_TRANSCRIPT_PAGE_SIZE_MAX,
};

use crate::service::resolve_settings_provider;
use crate::{model_api_protocol, ResolvedAgentProvider};

/// One message of a session's conversation as a side request reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ConversationMessage {
    /// A user's message or steering.
    User(String),
    /// What the model answered, without its reasoning.
    Assistant(String),
}

#[derive(Clone)]
pub(crate) struct AgentConversationReader {
    core: AgentService,
    config: AgentConfig,
}

impl AgentConversationReader {
    pub(crate) fn advisor_permissions(
        &self,
        id: AgentSessionId,
    ) -> Result<(crate::AgentPermissionMode, Option<crate::AgentSandboxMode>), AgentError> {
        let defaults = self.config.settings().map_err(AgentError::Persistence)?;
        Ok((
            self.core
                .session_permission_mode(id)?
                .unwrap_or(defaults.permission_mode),
            self.core
                .session_sandbox_mode(id)?
                .or(defaults.sandbox_mode),
        ))
    }
    pub(crate) fn trusts_project(&self, directory: &std::path::Path) -> Result<bool, String> {
        self.config.trusts_project(directory)
    }

    pub(crate) fn image(
        &self,
        id: AgentSessionId,
        image: &hanafubuki_agent_kernel::AgentImageAttachmentRef,
    ) -> Result<Vec<u8>, AgentError> {
        self.core.read_image_attachment(id, image)
    }

    pub(crate) fn executor_model(
        &self,
        session_id: AgentSessionId,
    ) -> Result<(String, String), AgentError> {
        let snapshot = self.core.snapshot(session_id)?;
        Ok((snapshot.provider_id, snapshot.model))
    }

    pub(crate) fn advisor_model(
        &self,
        provider_id: &str,
        model: &str,
    ) -> Result<(AgentSessionModel, hanafubuki_agent_kernel::ModelMetadata), String> {
        let registry = self.config.providers()?;
        let provider = resolve_settings_provider(&registry, provider_id)?;
        let protocol = model_api_protocol(provider.definition.protocol);
        let mut configured =
            crate::service::configured_model_facts(&provider.definition, None, model);
        if registry.model_policy.input_capabilities.image_input
            == hanafubuki_agent_config::AgentImageInputPolicy::Disabled
        {
            configured.image_input = Some(false);
        }
        let metadata = self
            .core
            .model_metadata(
                provider_id,
                protocol,
                &provider.definition.base_url,
                model,
                &configured,
            )
            .unwrap_or_default();
        Ok((
            AgentSessionModel {
                model: model.into(),
                protocol,
                provider,
                core: self.core.clone(),
            },
            metadata,
        ))
    }

    pub(crate) fn new(core: AgentService, config: AgentConfig) -> Self {
        Self { core, config }
    }

    pub(crate) fn thread_secrets(&self) -> Result<Vec<String>, String> {
        Ok(self
            .config
            .providers()?
            .providers
            .into_iter()
            .flat_map(|provider| {
                provider
                    .api_token
                    .into_iter()
                    .chain(provider.request_headers.into_iter().map(|h| h.value))
            })
            .chain(
                self.config
                    .thread_directory()?
                    .peers
                    .into_iter()
                    .filter_map(|p| p.connection.token),
            )
            .collect())
    }

    pub(crate) fn read_transcript_page(
        &self,
        request: AgentTranscriptPageRequest,
    ) -> Result<hanafubuki_agent_kernel::AgentTranscriptPage, AgentError> {
        // Reading a reference must not acquire the referenced task's runtime lease.
        self.core.read_transcript_page(request)
    }

    /// Hands `visit` the session's messages, newest first, until it breaks
    /// or the conversation's start; tool calls and their output, reasoning
    /// and context are skipped.
    pub(crate) fn visit_messages(
        &self,
        session_id: AgentSessionId,
        mut visit: impl FnMut(ConversationMessage) -> ControlFlow<()>,
    ) -> Result<(), AgentError> {
        self.core.activate_session(session_id)?;
        let mut cursor = None;
        let mut through_revision = None;
        loop {
            let page = self.core.read_transcript_page(AgentTranscriptPageRequest {
                session_id,
                page_size: AGENT_TRANSCRIPT_PAGE_SIZE_MAX,
                cursor,
                direction: AgentHistorySortDirection::Descending,
                through_revision,
            })?;
            for item in page.items {
                let message = match item.content {
                    ConversationItem::UserMessage { text, .. }
                    | ConversationItem::SteeringMessage { text, .. } => {
                        ConversationMessage::User(text)
                    }
                    ConversationItem::AssistantMessage { text, .. } => {
                        ConversationMessage::Assistant(text)
                    }
                    _ => continue,
                };
                if visit(message).is_break() {
                    return Ok(());
                }
            }
            let Some(older) = page.older_cursor else {
                return Ok(());
            };
            cursor = Some(older);
            // A commit between two pages must not move the window.
            through_revision = Some(page.through_revision);
        }
    }

    /// The text of the session's first user message, read from its
    /// transcript (which a compaction leaves whole); `None` when it has
    /// none.
    pub(crate) fn first_user_message(
        &self,
        session_id: AgentSessionId,
    ) -> Result<Option<String>, AgentError> {
        self.core.activate_session(session_id)?;
        let side = self.core.snapshot(session_id)?.origin
            == Some(hanafubuki_agent_kernel::AgentSessionOrigin::Side);
        let mut cursor = None;
        let mut through_revision = None;
        loop {
            let page = self.core.read_transcript_page(AgentTranscriptPageRequest {
                session_id,
                page_size: AGENT_TRANSCRIPT_PAGE_SIZE_MAX,
                cursor,
                direction: AgentHistorySortDirection::Ascending,
                through_revision,
            })?;
            let first = page
                .items
                .into_iter()
                .filter(|item| !side || item.source_session_id == session_id)
                .find_map(|item| match item.content {
                    ConversationItem::UserMessage { text, .. } => Some(text),
                    _ => None,
                });
            if first.is_some() {
                return Ok(first);
            }
            let Some(newer) = page.newer_cursor else {
                return Ok(None);
            };
            cursor = Some(newer);
            through_revision = Some(page.through_revision);
        }
    }

    /// The session's model on its Provider as the settings now describe it.
    pub(crate) fn session_model(
        &self,
        session_id: AgentSessionId,
    ) -> Result<AgentSessionModel, AgentError> {
        self.core.activate_session(session_id)?;
        let snapshot = self.core.snapshot(session_id)?;
        if snapshot.model.is_empty() {
            return Err(AgentError::Model(
                "No model is selected for this conversation; use /model or choose one in Agent settings"
                    .to_string(),
            ));
        }
        AgentSessionModel::resolve(&self.config, &snapshot, &self.core).map_err(AgentError::Model)
    }
}

/// A session's model on its Provider, for a request outside its
/// conversation.
pub(crate) struct AgentSessionModel {
    pub(crate) model: String,
    protocol: ModelApiProtocol,
    provider: ResolvedAgentProvider,
    /// The kernel whose model metadata a structured request learns from.
    core: AgentService,
}

impl AgentSessionModel {
    /// The model `session` runs on its Provider as `config` now describes
    /// it; a Provider whose protocol changed is refused.
    pub(crate) fn resolve(
        config: &AgentConfig,
        session: &AgentSessionRuntimeSnapshot,
        core: &AgentService,
    ) -> Result<Self, String> {
        let registry = config.providers()?;
        let provider = resolve_settings_provider(&registry, &session.provider_id)?;
        if model_api_protocol(provider.definition.protocol) != session.provider_protocol {
            return Err(format!(
                "Agent Provider {} protocol changed",
                provider.definition.display_name
            ));
        }
        Ok(Self {
            model: session.model.clone(),
            protocol: session.provider_protocol,
            provider,
            core: core.clone(),
        })
    }

    /// A private model session on the session's Provider, outside the
    /// session's own conversation.
    pub(crate) fn model_session(&self) -> Result<Arc<dyn ModelSession>, String> {
        self.core
            .create_private_model_session(
                self.protocol,
                crate::service::model_address(&self.provider.definition),
                self.provider.credential.clone(),
                self.provider.headers.clone(),
                hanafubuki_agent_kernel::ModelRetryPolicy::default(),
                self.core.model_proxy(),
            )
            .map_err(|error| error.to_string())
    }
}
