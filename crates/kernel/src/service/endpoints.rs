use super::{AgentError, AgentService, ModelApiProtocol, ModelEndpoint};
use hanafubuki_agent_model_api::ModelEndpointLease;
use parking_lot::RwLock;
use std::collections::HashMap;

/// A stored address alone does not authorize connections to a temporary service.
#[derive(Clone, Copy)]
pub struct ModelAddress<'a> {
    pub base_url: &'a str,
    pub binding: Option<&'a str>,
}

impl<'a> From<&'a str> for ModelAddress<'a> {
    fn from(base_url: &'a str) -> Self {
        Self {
            base_url,
            binding: None,
        }
    }
}

impl<'a> From<&'a String> for ModelAddress<'a> {
    fn from(base_url: &'a String) -> Self {
        base_url.as_str().into()
    }
}

#[derive(Default)]
pub(super) struct ModelBindings(RwLock<HashMap<String, (ModelApiProtocol, ModelEndpoint)>>);

impl AgentService {
    /// The caller retains the lease for the lifetime of its endpoint.
    pub fn bind_model_endpoint(
        &self,
        binding: String,
        protocol: ModelApiProtocol,
        base_url: &str,
    ) -> Result<ModelEndpointLease, AgentError> {
        let (endpoint, lease) = parse(base_url)?.leased();
        let mut bindings = self.inner.model_bindings.0.write();
        bindings.retain(|_, (_, endpoint)| endpoint.is_active());
        match bindings.entry(binding) {
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert((protocol, endpoint));
                Ok(lease)
            }
            std::collections::hash_map::Entry::Occupied(_) => Err(AgentError::InvalidInput(
                "a model service already holds this binding".into(),
            )),
        }
    }

    pub fn model_endpoint(
        &self,
        protocol: ModelApiProtocol,
        address: ModelAddress<'_>,
    ) -> Result<ModelEndpoint, AgentError> {
        let parsed = parse(address.base_url)?;
        let Some(binding) = address.binding else {
            return Ok(parsed);
        };
        let bindings = self.inner.model_bindings.0.read();
        let Some((bound_protocol, endpoint)) = bindings.get(binding) else {
            return Err(unavailable());
        };
        if protocol != *bound_protocol || !endpoint.is_active() || !endpoint.same_address(&parsed) {
            return Err(unavailable());
        }
        Ok(endpoint.clone())
    }
}

fn parse(base_url: &str) -> Result<ModelEndpoint, AgentError> {
    ModelEndpoint::parse(base_url).map_err(|error| AgentError::InvalidInput(error.to_string()))
}

fn unavailable() -> AgentError {
    AgentError::InvalidInput(
        "the managed model provider is unavailable. Check that the service is running and provider registration is enabled, or choose another provider.".into(),
    )
}

#[cfg(test)]
mod tests;
