//! `/effort` and its keys onto the facade: what is known of the session's
//! model, which the efforts offered are drawn from, and the session's
//! effort set, or stepped a level (Alt+, and Alt+.).

use hanafubuki_agent_foundation::agent_settings::ModelReasoningEffort;
use hanafubuki_agent_model_api::ModelMetadata;
use hanafubuki_agent_session_types::AgentSessionRuntimeSnapshot;

use super::{AgentBridge, AgentReply, TurnUpdate};
use crate::model_facts::{step_effort, EffortStep};

/// How often a step refused (another step set the effort first) is taken
/// again.
/// How many times a step retries: a running turn stages commits of its own,
/// and a change waits for each to settle.
const STEP_ATTEMPTS: usize = 8;

/// What `/effort` and its keys ask of the Agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EffortCall {
    /// What the efforts are offered from.
    List,
    /// The session's effort; `None`: the Provider's default.
    Set(Option<ModelReasoningEffort>),
    SetPlan(Option<ModelReasoningEffort>),
    /// The effort a level up (`raise`) or down among those offered.
    Step {
        raise: bool,
    },
}

/// What `/effort` offers: the session's model, its effort, and what is
/// known of the model, which the efforts are drawn from.
#[derive(Debug)]
pub(crate) struct EffortChoices {
    pub(crate) model: String,
    pub(crate) current: Option<ModelReasoningEffort>,
    pub(crate) metadata: ModelMetadata,
}

impl AgentBridge {
    pub(super) fn effort_call(&mut self, call: EffortCall) -> Result<(), String> {
        let session = self.current()?;
        match call {
            EffortCall::List => {
                let backend = self.backend.clone();
                self.spawn(async move {
                    let selected = session.selected_model();
                    let metadata = selected_model_metadata(&*backend, &session).await?;
                    Ok(Some(AgentReply::Update(Box::new(
                        TurnUpdate::EffortChoices(EffortChoices {
                            model: selected.model,
                            current: selected.reasoning_effort,
                            metadata,
                        }),
                    ))))
                })
            }
            EffortCall::SetPlan(effort) => {
                let backend = self.backend.clone();
                self.spawn(async move {
                    let registry = backend.provider_registry().await?;
                    backend
                        .settings_action(hanafubuki_agent_client_types::SettingsActionRequest {
                            collection: "modelPolicy".into(),
                            record: Some("policy".into()),
                            action: "save".into(),
                            expected_revision: Some(registry.revision),
                            values: [("planReasoningEffort".into(), serde_json::json!(effort))]
                                .into_iter()
                                .collect(),
                        })
                        .await?;
                    Ok(Some(AgentReply::Update(Box::new(
                        TurnUpdate::EffortUnchanged(format!(
                            "Plan reasoning preference: {}",
                            effort.as_ref().map_or("automatic", |value| value.as_str())
                        )),
                    ))))
                })
            }
            EffortCall::Set(effort) => {
                let backend = self.backend.clone();
                self.spawn(async move { set_effort(backend, session, effort).await })
            }
            EffortCall::Step { raise } => {
                let backend = self.backend.clone();
                self.spawn(async move {
                    // Steps sent quicker than they are set (a key held) race:
                    // the one refused for a stale revision steps again from the
                    // effort the other set.
                    let mut attempts = 0;
                    let reader = backend.clone();
                    loop {
                        // The session is the driven Agent's, so each attempt
                        // reads the effort it now holds from there.
                        let session = reader.read_snapshot(session.id).await?;
                        let selected = session.selected_model();
                        let known = selected_model_metadata(&*reader, &session)
                            .await?
                            .known_reasoning();
                        let current = selected
                            .reasoning_effort
                            .as_ref()
                            .map(|effort| effort.as_str());
                        let effort = match step_effort(&known, current, raise) {
                            EffortStep::To(effort) => effort,
                            EffortStep::Stays(why) => {
                                return Ok(Some(AgentReply::Update(Box::new(
                                    TurnUpdate::EffortUnchanged(why),
                                ))))
                            }
                        };
                        match set_effort(backend.clone(), session, Some(effort)).await {
                            Err(_) if attempts < STEP_ATTEMPTS => attempts += 1,
                            result => return result,
                        }
                    }
                })
            }
        }
        Ok(())
    }
}

/// What is known of the model `session` would run: the one it is switching
/// to, or its own. The facts are the driven Agent's, since they are what its
/// turns are sized and reasoned with.
pub(super) async fn selected_model_metadata(
    backend: &dyn super::backend::AgentBackend,
    session: &AgentSessionRuntimeSnapshot,
) -> Result<ModelMetadata, String> {
    use hanafubuki_agent_app_server_protocol::payload::ModelMetadataParams;
    let switching = session.pending_selection.as_ref().filter(|selected| {
        selected.model != session.model || selected.provider_id != session.provider_id
    });
    let params = match switching {
        Some(selected) => ModelMetadataParams {
            provider_id: Some(selected.provider_id.clone()),
            model: Some(selected.model.clone()),
            session_id: None,
        },
        None => ModelMetadataParams {
            session_id: Some(session.id.value()),
            ..ModelMetadataParams::default()
        },
    };
    backend.model_metadata(params).await
}

async fn set_effort(
    backend: std::sync::Arc<dyn super::backend::AgentBackend>,
    session: AgentSessionRuntimeSnapshot,
    effort: Option<ModelReasoningEffort>,
) -> Result<Option<AgentReply>, String> {
    let session = backend
        .set_session_effort(session, effort)
        .await
        .map_err(|error| format!("the reasoning effort was not changed: {error}"))?;
    Ok(Some(AgentReply::Update(Box::new(
        TurnUpdate::EffortChanged(session.selected_model().reasoning_effort),
    ))))
}
