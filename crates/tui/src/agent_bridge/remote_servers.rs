//! The named remote servers (`[pluginOptions.remote.servers.<name>]`) the
//! settings center edits, and what a peer offers for a record's provider
//! and model.
//!
//! The servers live in the driven Agent's configuration. A save reaches the
//! running `remote` row at once; the interface's own copy — what
//! `/remote <name>` resolves against and what its completion offers — is
//! the connection profile built at launch. The names (and their tokens,
//! which the catalog withholds from an ordinary view) are read back after
//! a save and put into that profile.

use std::collections::BTreeMap;

use hanafubuki_agent_app_server_client::{RemoteAgentService, RemoteConfig, RemoteServer};
use hanafubuki_agent_client_types::SettingsCatalog;
use serde_json::Value;

use super::AgentBridge;
use crate::app::WorkspaceEvent;
use crate::app_event::AppEvent;

/// The collection id the catalog offers the named servers under.
pub(crate) const COLLECTION: &str = "remoteServers";

/// The servers `catalog` holds, each record's token supplied by `token`.
/// A record the catalog cannot read as a server is left out, so one bad
/// record never hides the rest.
pub(crate) fn servers(
    catalog: &SettingsCatalog,
    token: impl Fn(&str) -> Option<String>,
) -> BTreeMap<String, RemoteServer> {
    let Some(collection) = catalog
        .collections
        .iter()
        .find(|collection| collection.id == COLLECTION)
    else {
        return BTreeMap::new();
    };
    let mut servers = BTreeMap::new();
    for record in &collection.records {
        let mut fields: serde_json::Map<String, Value> = record
            .values
            .iter()
            .map(|(key, value)| (key.clone(), value.to_json()))
            .collect();
        if record.secrets_set.iter().any(|key| key == "token") {
            if let Some(token) = token(&record.id) {
                fields.insert("token".to_string(), Value::String(token));
            }
        }
        if let Ok(server) = serde_json::from_value::<RemoteServer>(Value::Object(fields)) {
            servers.insert(record.id.clone(), server);
        }
    }
    servers
}

/// One choice a named server offers for a record's `provider` or `model`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ServerChoice {
    /// What the field is set to: a Provider's id, or a model's id.
    pub(crate) value: String,
    pub(crate) label: String,
    /// Why it cannot be chosen, when it cannot.
    pub(crate) disabled: Option<String>,
}

/// What a named server answered: its Providers, or the models of one of
/// them, read over a connection of the record's own.
#[derive(Debug)]
pub(crate) struct ServerOptions {
    pub(crate) server: String,
    /// `None`: the server's Providers; `Some(provider)`: that Provider's
    /// models.
    pub(crate) provider: Option<String>,
    pub(crate) result: Result<Vec<ServerChoice>, String>,
}

/// Connects to the server `config` names for one question — its Providers,
/// or one Provider's models — and stops the connection again. A server
/// that cannot be reached says why, which the caller shows beside the
/// field while still taking a typed id.
pub(crate) async fn probe(
    config: RemoteConfig,
    provider: Option<String>,
) -> Result<Vec<ServerChoice>, String> {
    let service = RemoteAgentService::rejecting(config, Default::default());
    let result = async {
        service.connect().await?;
        match provider {
            None => providers(&service).await,
            Some(provider) => models(&service, provider).await,
        }
    }
    .await;
    service.stop();
    result
}

async fn providers(service: &RemoteAgentService) -> Result<Vec<ServerChoice>, String> {
    let value = service.providers_registry().await?;
    let registry: hanafubuki_agent_settings_types::AgentProviderRegistrySettings =
        serde_json::from_value(value).map_err(|error| error.to_string())?;
    Ok(registry
        .providers
        .into_iter()
        .map(|provider| ServerChoice {
            value: provider.id,
            label: provider.display_name,
            disabled: (!provider.enabled).then(|| "The Provider is disabled".to_string()),
        })
        .collect())
}

async fn models(
    service: &RemoteAgentService,
    provider: String,
) -> Result<Vec<ServerChoice>, String> {
    let params = hanafubuki_agent_app_server_protocol::payload::ProviderModelsParams {
        provider_ids: Some(vec![provider]),
    };
    let catalogs: Vec<hanafubuki_agent_client_types::AgentProviderModelCatalogResult> = service
        .request(
            hanafubuki_agent_app_server_protocol::method::METHOD_PROVIDERS_MODELS,
            &params,
        )
        .await?;
    let catalog = catalogs
        .into_iter()
        .next()
        .ok_or_else(|| "the Provider listed no catalog".to_string())?;
    if let Some(error) = catalog.error {
        return Err(error);
    }
    Ok(catalog
        .models
        .into_iter()
        .map(|model| ServerChoice {
            value: model.entry.id.clone(),
            label: model.entry.id,
            disabled: None,
        })
        .collect())
}

impl AgentBridge {
    /// Asks `server` what it offers for a record's Provider (`provider`
    /// `None`) or model (`Some(provider)`), off the loop, and sends the
    /// answer as [`WorkspaceEvent::ServerOptions`]. The server's endpoint is
    /// the one the interface's profile holds for it, so a server saved in
    /// this session can be asked at once.
    pub(crate) fn ask_server(
        &self,
        server: String,
        provider: Option<String>,
    ) -> Result<(), String> {
        let config = self
            .connection_profile
            .endpoint_named(&server)
            .ok_or_else(|| format!("no server is configured as `{server}`"))?;
        let tx = self.app_event_tx.untagged();
        let runtime = self.io.handle().clone();
        runtime.spawn(async move {
            let result = probe(config, provider.clone()).await;
            tx.send(AppEvent::Workspace(WorkspaceEvent::ServerOptions(
                ServerOptions {
                    server,
                    provider,
                    result,
                },
            )));
        });
        Ok(())
    }
}
