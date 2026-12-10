//! What a session needs before it can run: the setup a first message still
//! lacks, and a recovered session's model. Both answer the same question —
//! what is not there yet — and both send the person to a different place
//! depending on which half it is.

use hanafubuki_agent_settings_types::AgentProviderRegistrySettings as AgentProviderRegistrySnapshot;

/// What a first message still lacks, each absence sending the person
/// somewhere else: a Provider is added in the settings center's Providers,
/// a model is chosen with `/model` (or by the model policy, which the
/// sessions created afterwards take).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SetupNeeded {
    /// No default Provider: the Providers page is the only place to add one.
    pub(crate) provider: bool,
    /// A Provider, but no model for the first turn: `/model` chooses one.
    pub(crate) model: bool,
}

/// What the interface still needs set up before a session can run a turn.
pub(crate) fn setup_needed(
    registry: &AgentProviderRegistrySnapshot,
    model_override: bool,
) -> SetupNeeded {
    let provider = registry.default_provider_id.is_none();
    SetupNeeded {
        provider,
        // `-m` gives the session its model, so the policy's being empty
        // does not stand in the way.
        model: !provider && !model_override && registry.model_policy.model.trim().is_empty(),
    }
}

/// What the person is told when a Provider is there but no model is: the
/// two ways to choose one do different things.
pub(crate) const MODEL_NOT_CHOSEN: &str = "No model is chosen yet. Pick one with `/model`, \
 or set the model policy in the settings center.";
