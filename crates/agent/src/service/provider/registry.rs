use super::{configured_model_facts, resolve_provider_definition, resolve_settings_provider};
use crate::service::AgentApplicationService;
use crate::{
    model_api_protocol, AgentListedModel, AgentModelPolicyWriteRequest, AgentProviderDeleteRequest,
    AgentProviderDraft, AgentProviderEnabledRequest, AgentProviderModelCatalogRequest,
    AgentProviderModelCatalogResult, AgentProviderRegistrySnapshot, AgentProviderWriteRequest,
    ResolvedAgentProvider,
};
use hanafubuki_agent_config::{
    validate_agent_model_policy, AgentModelOverrideSettings, AgentModelPolicySettings,
    AgentProviderRegistrySettings, AgentProviderSettings, AgentSettings,
};
use hanafubuki_agent_kernel::{AgentError, AgentSessionId, ModelCatalogEntry, ModelMetadata};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::Ordering;

// Preserve the previous maximum request fan-out without limiting saved Providers.
const MAX_CONCURRENT_PROVIDER_LISTINGS: usize = 32;

impl AgentApplicationService {
    pub(in crate::service) async fn load_provider_settings(
        &self,
    ) -> Result<AgentProviderRegistrySettings, String> {
        let config = self.config.clone();
        hanafubuki_agent_foundation::blocking::run_blocking_operation(
            self.blocking.as_ref(),
            "agent provider settings read worker",
            move || config.providers(),
        )
        .await?
    }

    pub(in crate::service) async fn load_agent_settings(&self) -> Result<AgentSettings, String> {
        let config = self.config.clone();
        hanafubuki_agent_foundation::blocking::run_blocking_operation(
            self.blocking.as_ref(),
            "agent settings read worker",
            move || config.settings(),
        )
        .await?
    }

    async fn mutate_provider_registry<F>(
        &self,
        expected_revision: u64,
        mutate: F,
    ) -> Result<AgentProviderRegistrySnapshot, String>
    where
        F: FnOnce(&mut AgentProviderRegistrySettings) -> Result<(), String> + Send + 'static,
    {
        let _gate = self.provider_configuration_gate.lock().await;
        let config = self.config.clone();
        hanafubuki_agent_foundation::blocking::run_blocking_operation(
            self.blocking.as_ref(),
            "agent provider settings mutation worker",
            move || {
                config.mutate_providers(expected_revision, |registry| {
                    mutate(registry)?;
                    reconcile_default_provider(registry);
                    Ok(())
                })
            },
        )
        .await?
        .map(public_registry)
    }

    /// The model listing of each Provider asked for (every enabled one when
    /// none is named), read live with bounded concurrency, sorted by name: each
    /// model with what is known of it ([`AgentListedModel`]), or why the
    /// Provider was not listed. `providers.toml` is read once.
    pub async fn list_provider_models(
        &self,
        request: AgentProviderModelCatalogRequest,
    ) -> Result<Vec<AgentProviderModelCatalogResult>, String> {
        if !self.accepting.load(Ordering::Acquire) {
            return Err("Agent service is shutting down".to_string());
        }
        let settings = self.load_provider_settings().await?;
        let provider_ids = if let Some(provider_ids) = request.provider_ids {
            let mut unique = BTreeSet::new();
            for provider_id in &provider_ids {
                if !unique.insert(provider_id.clone()) {
                    return Err("duplicate Agent Provider id in catalog request".into());
                }
            }
            provider_ids
        } else {
            settings
                .providers
                .iter()
                .filter(|provider| provider.enabled)
                .map(|provider| provider.id.clone())
                .collect()
        };
        let names = settings
            .providers
            .iter()
            .map(|provider| (provider.id.clone(), provider.display_name.clone()))
            .collect::<BTreeMap<_, _>>();
        let mut tasks = tokio::task::JoinSet::new();
        let mut provider_ids = provider_ids.into_iter();
        let mut results = Vec::new();
        loop {
            while tasks.len() < MAX_CONCURRENT_PROVIDER_LISTINGS {
                let Some(provider_id) = provider_ids.next() else {
                    break;
                };
                let service = self.clone();
                let display_name = names
                    .get(&provider_id)
                    .cloned()
                    .unwrap_or_else(|| provider_id.clone());
                let resolved = resolve_settings_provider(&settings, &provider_id);
                tasks.spawn(async move {
                    let result = async {
                        let resolved = resolved?;
                        let entries = service.provider_models(&resolved).await?;
                        Ok::<_, String>(service.with_facts(&resolved.definition, entries))
                    }
                    .await;
                    let (models, error) = match result {
                        Ok(models) => (models, None),
                        Err(error) => (Vec::new(), Some(error)),
                    };
                    AgentProviderModelCatalogResult {
                        provider_id,
                        display_name,
                        models,
                        error,
                    }
                });
            }
            let Some(result) = tasks.join_next().await else {
                break;
            };
            results.push(
                result.map_err(|_| "Agent Provider model catalog worker failed".to_string())?,
            );
        }
        results.sort_by(|left, right| {
            left.display_name
                .to_lowercase()
                .cmp(&right.display_name.to_lowercase())
                .then_with(|| left.provider_id.cmp(&right.provider_id))
        });
        Ok(results)
    }

    /// The model catalog of a Provider not yet saved, read as
    /// `list_provider_models` reads a saved one's; nothing is written.
    pub async fn test_provider_draft(
        &self,
        draft: AgentProviderDraft,
    ) -> Result<Vec<ModelCatalogEntry>, String> {
        if !self.accepting.load(Ordering::Acquire) {
            return Err("Agent service is shutting down".to_string());
        }
        // The policy does not reach the catalog request.
        let resolved = resolve_provider_definition(
            draft.into_settings(String::new()),
            &AgentModelPolicySettings::default(),
        )?;
        self.provider_models(&resolved).await
    }

    pub(in crate::service) async fn provider_models(
        &self,
        resolved: &ResolvedAgentProvider,
    ) -> Result<Vec<ModelCatalogEntry>, String> {
        self.core
            .list_provider_models(
                model_api_protocol(resolved.definition.protocol),
                crate::service::model_address(&resolved.definition),
                resolved.credential.clone(),
                resolved.headers.clone(),
                hanafubuki_agent_foundation::cancellation::CancellationToken::default(),
            )
            .await
            .map_err(|error| error.to_string())
    }

    /// `entries`, the listing just read of `provider`, each with what is
    /// known of it: what `model_metadata` gives, with the entry as what was
    /// reported and `provider`'s own settings for the model.
    fn with_facts(
        &self,
        provider: &AgentProviderSettings,
        entries: Vec<ModelCatalogEntry>,
    ) -> Vec<AgentListedModel> {
        let metadata = self.core.resolve_listing(
            &provider.id,
            model_api_protocol(provider.protocol),
            &provider.base_url,
            &entries,
            |model| configured_model_facts(provider, None, model),
        );
        entries
            .into_iter()
            .zip(metadata)
            .map(|(entry, metadata)| AgentListedModel { entry, metadata })
            .collect()
    }

    pub async fn provider_registry_snapshot(
        &self,
    ) -> Result<AgentProviderRegistrySnapshot, String> {
        self.load_provider_settings().await.map(public_registry)
    }

    /// What is known of `model` on the Provider `provider_id`, each fact
    /// with its source: its per-model override (`models."<id>"`, but not
    /// the policy's window), what its refusals taught, what its listing
    /// reported, what models.dev says (when it is on) and the built-in
    /// window. Nothing is known of a Provider whose base URL is not an
    /// endpoint.
    pub async fn model_metadata(
        &self,
        provider_id: &str,
        model: &str,
    ) -> Result<ModelMetadata, String> {
        let registry = self.load_provider_settings().await?;
        let provider = find_provider(&registry, provider_id)?;
        Ok(self
            .core
            .model_metadata(
                &provider.id,
                model_api_protocol(provider.protocol),
                &provider.base_url,
                model,
                &configured_model_facts(provider, None, model),
            )
            .unwrap_or_default())
    }

    /// What the session `session_id` knows of its model: what is known of
    /// its route with what the person configured for it, and the window
    /// the session has, with its source.
    pub fn session_model_metadata(
        &self,
        session_id: AgentSessionId,
    ) -> Result<ModelMetadata, AgentError> {
        self.activate_session(session_id)?;
        self.core.session_model_metadata(session_id)
    }

    /// Forgets what the Provider `provider_id`'s refusals taught of
    /// `model`, or of each of its models when none is named: a learned
    /// window, a learned "no" to images or to reasoning, and a learned
    /// structured-output rung. A session takes it at its next turn or
    /// response. Returns how many models had something to forget.
    pub async fn forget_learned_model_facts(
        &self,
        provider_id: &str,
        model: Option<&str>,
    ) -> Result<usize, String> {
        let registry = self.load_provider_settings().await?;
        let provider = find_provider(&registry, provider_id)?;
        self.core
            .forget_learned_model_facts(
                model_api_protocol(provider.protocol),
                &provider.base_url,
                model,
            )
            .map_err(|error| error.to_string())
    }

    /// Create or replace one Provider in full.
    ///
    /// A managed connection accepts only its model credential here. Its host
    /// updates the address; the user controls enablement separately.
    pub async fn write_provider(
        &self,
        request: AgentProviderWriteRequest,
    ) -> Result<AgentProviderRegistrySnapshot, String> {
        let requested_id = request.provider_id;
        let draft = request.provider;
        self.mutate_provider_registry(request.expected_revision, move |registry| {
            let provider_id = match requested_id {
                Some(provider_id) => {
                    if !registry
                        .providers
                        .iter()
                        .any(|provider| provider.id == provider_id)
                    {
                        return Err("Agent Provider does not exist".to_string());
                    }
                    provider_id
                }
                None => allocate_provider_id(registry),
            };
            let mut definition = draft.into_settings(provider_id.clone());
            match registry
                .providers
                .iter_mut()
                .find(|provider| provider.id == provider_id)
            {
                // The draft is the connection; the per-model overrides,
                // which only the file sets, stay.
                Some(existing) if existing.managed_by.is_some() => {
                    if existing.display_name != definition.display_name
                        || existing.protocol != definition.protocol
                        || existing.base_url != definition.base_url
                        || existing.enabled != definition.enabled
                        || existing.request_headers != definition.request_headers
                    {
                        return Err("the host manages this Provider's connection".into());
                    }
                    existing.api_token = definition.api_token;
                }
                Some(existing) => {
                    definition.models = std::mem::take(&mut existing.models);
                    *existing = definition;
                }
                None => registry.providers.push(definition),
            }
            Ok(())
        })
        .await
    }

    /// Replace the shared model policy.
    ///
    /// It is registry-level state, so it takes the same revision gate as any
    /// Provider mutation and cannot be written through the generic settings
    /// patch.
    pub async fn write_model_policy(
        &self,
        request: AgentModelPolicyWriteRequest,
    ) -> Result<AgentProviderRegistrySnapshot, String> {
        validate_agent_model_policy(&request.policy)?;
        self.mutate_provider_registry(request.expected_revision, move |registry| {
            if let Some(provider_id) = request.default_provider_id.as_deref() {
                let provider = registry
                    .providers
                    .iter()
                    .find(|provider| provider.id == provider_id)
                    .ok_or_else(|| "Agent Provider does not exist".to_string())?;
                if !eligible_as_default(provider) {
                    return Err("the selected Agent Provider is disabled".to_string());
                }
            }
            registry.default_provider_id = request.default_provider_id;
            registry.model_policy = request.policy;
            Ok(())
        })
        .await
    }

    /// Sets the override of `model` of the Provider `provider_id`
    /// (`models."<model>"`), or removes it (`None`), at the revision read:
    /// the settings page's per-model record.
    pub(in crate::service) async fn write_provider_model(
        &self,
        expected_revision: u64,
        provider_id: String,
        model: String,
        overrides: Option<AgentModelOverrideSettings>,
    ) -> Result<AgentProviderRegistrySnapshot, String> {
        self.mutate_provider_registry(expected_revision, move |registry| {
            let provider = registry
                .providers
                .iter_mut()
                .find(|provider| provider.id == provider_id)
                .ok_or_else(|| "Agent Provider does not exist".to_string())?;
            match overrides {
                Some(overrides) => {
                    provider.models.insert(model, overrides);
                }
                None => {
                    provider.models.remove(&model);
                }
            }
            Ok(())
        })
        .await
    }

    /// Enable or disable one Provider from the list without opening its editor.
    ///
    /// Availability is a property of the Provider rather than of the draft, so
    /// it stays a direct mutation; the default Provider is reconciled by the
    /// same write if this makes it unusable.
    pub async fn set_provider_enabled(
        &self,
        request: AgentProviderEnabledRequest,
    ) -> Result<AgentProviderRegistrySnapshot, String> {
        self.mutate_provider_registry(request.expected_revision, move |registry| {
            let provider = registry
                .providers
                .iter_mut()
                .find(|provider| provider.id == request.provider_id)
                .ok_or_else(|| "Agent Provider does not exist".to_string())?;
            provider.enabled = request.enabled;
            Ok(())
        })
        .await
    }

    pub async fn delete_provider(
        &self,
        request: AgentProviderDeleteRequest,
    ) -> Result<AgentProviderRegistrySnapshot, String> {
        self.mutate_provider_registry(request.expected_revision, move |registry| {
            if find_provider(registry, &request.provider_id)?
                .managed_by
                .is_some()
            {
                return Err("the host manages this Provider".into());
            }
            registry
                .providers
                .retain(|provider| provider.id != request.provider_id);
            Ok(())
        })
        .await
    }
}
impl AgentProviderDraft {
    fn into_settings(self, id: String) -> AgentProviderSettings {
        AgentProviderSettings {
            managed_by: None,
            id,
            display_name: self.display_name.trim().to_string(),
            enabled: self.enabled,
            protocol: self.protocol,
            base_url: self.base_url.trim().to_string(),
            api_token: self.api_token.filter(|token| !token.is_empty()),
            request_headers: self.request_headers,
            models: BTreeMap::new(),
        }
    }
}

fn public_registry(mut registry: AgentProviderRegistrySettings) -> AgentProviderRegistrySnapshot {
    for provider in &mut registry.providers {
        if provider.managed_by.is_some() {
            provider.api_token = None;
        }
    }
    registry
}

fn find_provider<'a>(
    registry: &'a AgentProviderRegistrySettings,
    provider_id: &str,
) -> Result<&'a AgentProviderSettings, String> {
    registry
        .providers
        .iter()
        .find(|provider| provider.id == provider_id)
        .ok_or_else(|| format!("Agent Provider {provider_id} no longer exists"))
}

fn eligible_as_default(provider: &AgentProviderSettings) -> bool {
    provider.enabled
}

/// Keep `defaultProviderId` pointing at something usable after any mutation.
///
/// Disabling or deleting the default Provider would otherwise fail registry
/// validation. Resolving it here keeps that rule in one
/// place instead of asking each caller — including the frontend — to compute a
/// replacement and send it along with the mutation.
pub(super) fn reconcile_default_provider(registry: &mut AgentProviderRegistrySettings) {
    let retained = registry
        .default_provider_id
        .as_deref()
        .and_then(|provider_id| {
            registry
                .providers
                .iter()
                .find(|provider| provider.id == provider_id)
        })
        .is_some_and(eligible_as_default);
    if retained {
        return;
    }
    registry.default_provider_id = registry
        .providers
        .iter()
        .find(|provider| eligible_as_default(provider))
        .map(|provider| provider.id.clone());
}

/// Allocate the lowest unused `provider-N` identifier.
///
/// Identifiers are referenced by persisted sessions, so a deleted Provider's
/// name must not silently come back attached to a different endpoint until the
/// slot is genuinely free.
pub(super) fn allocate_provider_id(registry: &AgentProviderRegistrySettings) -> String {
    let used = registry
        .providers
        .iter()
        .map(|provider| provider.id.as_str())
        .collect::<BTreeSet<_>>();
    // Among one more candidate than existing ids, at least one is unused.
    (1..=used.len() + 1)
        .map(|index| format!("provider-{index}"))
        .find(|candidate| !used.contains(candidate.as_str()))
        .expect("one identifier is free among these candidates")
}
