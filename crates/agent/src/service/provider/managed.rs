use super::model_address;
use super::registry::reconcile_default_provider;
use crate::{
    model_api_protocol, AgentApplicationService, AgentContributionSource, AgentModelProtocol,
    AgentProviderSettings,
};
use hanafubuki_agent_foundation::blocking::run_blocking_operation;
use hanafubuki_agent_kernel::ModelEndpointLease;
use sha2::{Digest, Sha256};

/// The part of a Provider that its embedding application supplies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentManagedProvider {
    pub source: AgentContributionSource,
    pub display_name: String,
    pub protocol: AgentModelProtocol,
    pub base_url: String,
}

/// Hold while this exact service is ready. Dropping the binding revokes
/// requests without losing the user's model choices and credentials.
#[derive(Debug)]
#[must_use = "keep the binding while the endpoint is alive"]
pub struct AgentProviderBinding {
    pub provider_id: String,
    _lease: ModelEndpointLease,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentManagedProviderStatus {
    pub provider_id: String,
    pub active: bool,
    pub enabled: bool,
    pub has_api_token: bool,
}

impl AgentApplicationService {
    /// Bind a ready endpoint on this Agent instance. A second owner cannot take
    /// over a live binding. Release the old binding before changing the address.
    pub async fn bind_managed_provider(
        &self,
        connection: AgentManagedProvider,
    ) -> Result<AgentProviderBinding, String> {
        let _gate = self.provider_configuration_gate.lock().await;
        let config = self.config.clone();
        let core = self.core.clone();
        run_blocking_operation(
            self.blocking.as_ref(),
            "bind managed model service",
            move || {
                let current = config.providers()?;
                let existing = current
                    .providers
                    .iter()
                    .find(|p| p.managed_by.as_ref() == Some(&connection.source));
                let provider_id = existing
                    .map(|p| p.id.clone())
                    .unwrap_or_else(|| source_id(&connection.source));
                let lease = core
                    .bind_model_endpoint(
                        provider_id.clone(),
                        model_api_protocol(connection.protocol),
                        &connection.base_url,
                    )
                    .map_err(|e| e.to_string())?;
                if existing.is_none_or(|p| !connection.matches(p)) {
                    config.mutate_providers(current.revision, |registry| {
                        if let Some(provider) =
                            registry.providers.iter_mut().find(|p| p.id == provider_id)
                        {
                            if provider.managed_by.as_ref() != Some(&connection.source) {
                                return Err("a different Provider owns that identifier".into());
                            }
                            provider.display_name = connection.display_name;
                            provider.base_url = connection.base_url;
                            provider.protocol = connection.protocol;
                        } else {
                            registry.providers.push(AgentProviderSettings {
                                id: provider_id.clone(),
                                managed_by: Some(connection.source),
                                display_name: connection.display_name,
                                protocol: connection.protocol,
                                base_url: connection.base_url,
                                api_token: None,
                                enabled: true,
                                request_headers: Vec::new(),
                                models: Default::default(),
                            });
                        }
                        Ok(())
                    })?;
                }
                Ok(AgentProviderBinding {
                    provider_id,
                    _lease: lease,
                })
            },
        )
        .await?
    }

    pub async fn managed_provider_status(
        &self,
        source: &AgentContributionSource,
    ) -> Result<Option<AgentManagedProviderStatus>, String> {
        let registry = self.load_provider_settings().await?;
        Ok(registry
            .providers
            .iter()
            .find(|p| p.managed_by.as_ref() == Some(source))
            .map(|p| AgentManagedProviderStatus {
                provider_id: p.id.clone(),
                active: self
                    .core
                    .model_endpoint(model_api_protocol(p.protocol), model_address(p))
                    .is_ok(),
                enabled: p.enabled,
                has_api_token: p.api_token.is_some(),
            }))
    }

    /// Remove only the row supplied by this exact source. A service stop
    /// alone should drop its binding instead.
    pub async fn remove_managed_provider(
        &self,
        source: AgentContributionSource,
    ) -> Result<bool, String> {
        let _gate = self.provider_configuration_gate.lock().await;
        let config = self.config.clone();
        let core = self.core.clone();
        run_blocking_operation(
            self.blocking.as_ref(),
            "remove managed model service",
            move || {
                let registry = config.providers()?;
                let Some(provider) = registry
                    .providers
                    .iter()
                    .find(|p| p.managed_by.as_ref() == Some(&source))
                else {
                    return Ok(false);
                };
                if core
                    .model_endpoint(
                        model_api_protocol(provider.protocol),
                        model_address(provider),
                    )
                    .is_ok()
                {
                    return Err(
                        "release the live model service before removing its Provider".into(),
                    );
                }
                config.mutate_providers(registry.revision, |current| {
                    current
                        .providers
                        .retain(|p| p.managed_by.as_ref() != Some(&source));
                    reconcile_default_provider(current);
                    Ok(())
                })?;
                Ok(true)
            },
        )
        .await?
    }
}

impl AgentManagedProvider {
    fn matches(&self, provider: &AgentProviderSettings) -> bool {
        self.base_url == provider.base_url
            && self.protocol == provider.protocol
            && self.display_name == provider.display_name
    }
}

// Stable across reinstalls and distinct from reusable user Provider numbers.
// Encode the owner length so the two strings have an unambiguous boundary.
fn source_id(source: &AgentContributionSource) -> String {
    let digest = Sha256::new()
        .chain_update((source.owner.len() as u64).to_be_bytes())
        .chain_update(source.owner.as_bytes())
        .chain_update(source.id.as_bytes())
        .finalize();
    super::super::digest_hex(digest.into())
}
