// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The settings center onto the facade's settings catalog: a read, a write
//! of settings by key, or an action on a collection, each a task of the
//! Agent's runtime that reads the catalog again after it and answers with
//! both. The answer is a workspace event, so it reaches the center
//! whichever conversation has the focus.

use std::sync::Arc;

use hanafubuki_agent_client_types::{
    SettingsActionOutcome, SettingsActionRequest, SettingsCatalog,
};
use hanafubuki_agent_settings_types::{
    AgentProviderRegistrySettings as AgentProviderRegistrySnapshot, AgentTuiPreferences,
    AgentTuiPreferencesPatch, SettingsWrite, SettingsWriteOutcome,
};

use super::AgentBridge;
use crate::app::WorkspaceEvent;
use crate::app_event::{AppCommand, AppEvent};

/// What the center asks.
#[derive(Debug)]
pub(crate) enum CatalogCall {
    Read,
    Write(SettingsWrite),
    Action(SettingsActionRequest),
}

/// What a call did, and the catalog read after it.
#[derive(Debug)]
pub(crate) struct CatalogReply {
    /// The number the center gave the call.
    pub(crate) request: u64,
    pub(crate) outcome: Result<CatalogOutcome, String>,
    pub(crate) catalog: Result<SettingsCatalog, String>,
    /// `[tui]` as the layers resolve it after a write of one of its keys,
    /// for the interface to take.
    pub(crate) preferences: Option<AgentTuiPreferences>,
    /// The Providers after an action on them or on the model policy, for
    /// the interface to know whether a first message can run.
    pub(crate) registry: Option<AgentProviderRegistrySnapshot>,
    /// The named remote servers after a save of one, their tokens read
    /// through `settings/secret`: the interface's `/remote` profile takes
    /// them so a server saved now is reachable without a restart.
    pub(crate) remote_servers: Option<
        std::collections::BTreeMap<String, hanafubuki_agent_app_server_client::RemoteServer>,
    >,
}

#[derive(Debug)]
pub(crate) enum CatalogOutcome {
    Read,
    Written(SettingsWriteOutcome),
    Acted(SettingsActionOutcome),
}

impl AgentBridge {
    pub(crate) fn read_secret(
        &self,
        field: hanafubuki_agent_app_server_protocol::settings::SecretField,
    ) -> Result<Option<String>, String> {
        let backend = self.backend.clone();
        super::workspace::block_on_backend(&self.io, move || async move {
            backend.read_secret(field).await
        })
    }

    /// The interface's preferences (`[tui]`); the defaults when the
    /// configuration cannot be read.
    pub(crate) fn tui_preferences(&self) -> AgentTuiPreferences {
        let backend = self.backend.clone();
        self.io
            .block_on(async move { backend.tui_preferences().await })
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default()
    }

    /// Saves `patch` into the interface's preferences off the loop; the
    /// preferences as the layers then resolve them come back as
    /// [`AppCommand::PreferencesSaved`] with `message`.
    pub(crate) fn save_tui_preferences(&self, patch: AgentTuiPreferencesPatch, message: String) {
        let app_event_tx = self.app_event_tx.clone();
        let backend = self.backend.clone();
        self.io.handle().spawn(async move {
            let saved = backend.write_tui_preferences(patch.clone()).await;
            app_event_tx.send(AppEvent::Command(AppCommand::PreferencesSaved {
                patch,
                message,
                saved,
            }));
        });
    }

    /// Writes `[tui]` settings by key off the loop, each checked by its
    /// spec; `[tui]` as the layers then resolve it comes back as
    /// [`AppCommand::TuiSettingsWritten`] with `message`.
    pub(crate) fn write_tui_settings(&self, write: SettingsWrite, message: String) {
        let app_event_tx = self.app_event_tx.clone();
        let backend = self.backend.clone();
        self.io.handle().spawn(async move {
            let (written, shadowed) = match backend.settings_write(write).await {
                Ok(outcome) => (
                    backend.tui_preferences().await,
                    !outcome.shadowed.is_empty(),
                ),
                Err(error) => (Err(error), false),
            };
            app_event_tx.send(AppEvent::Command(AppCommand::TuiSettingsWritten {
                message,
                written,
                shadowed,
            }));
        });
    }

    /// Runs `call` off the loop; its reply comes back as
    /// [`WorkspaceEvent::Settings`].
    pub(crate) fn catalog_call(&self, request: u64, call: CatalogCall) {
        let app_event_tx = self.app_event_tx.untagged();
        let backend = self.backend.clone();
        self.io.handle().spawn(async move {
            let reply = run(&backend, request, call).await;
            app_event_tx.send(AppEvent::Workspace(WorkspaceEvent::Settings(Box::new(
                reply,
            ))));
        });
    }
}

async fn run(
    backend: &Arc<dyn super::backend::AgentBackend>,
    request: u64,
    call: CatalogCall,
) -> CatalogReply {
    let mut tui_written = false;
    let mut providers_written = false;
    let mut servers_written = false;
    let outcome = match call {
        CatalogCall::Read => Ok(CatalogOutcome::Read),
        CatalogCall::Write(write) => {
            tui_written = write
                .changes
                .iter()
                .any(|change| change.key.starts_with("tui."));
            // A write goes to the driven Agent: the settings center edits
            // whichever Agent the interface is driving.
            backend
                .settings_write(write)
                .await
                .map(CatalogOutcome::Written)
        }
        CatalogCall::Action(action) => {
            providers_written = matches!(action.collection.as_str(), "providers" | "modelPolicy");
            servers_written = action.collection == super::remote_servers::COLLECTION;
            backend
                .settings_action(action)
                .await
                .map(CatalogOutcome::Acted)
        }
    };
    let preferences = match tui_written && outcome.is_ok() {
        true => backend.tui_preferences().await.ok(),
        false => None,
    };
    let registry = match providers_written && outcome.is_ok() {
        true => backend.provider_registry().await.ok(),
        false => None,
    };
    let catalog = backend.settings_catalog().await;
    let remote_servers = match servers_written && outcome.is_ok() {
        true => Some(servers(backend, catalog.as_ref().ok()).await),
        false => None,
    };
    CatalogReply {
        request,
        outcome,
        catalog,
        preferences,
        registry,
        remote_servers,
    }
}

/// The named servers a save left, their tokens read separately: the catalog
/// withholds a secret, so each one that holds a token is asked for it.
async fn servers(
    backend: &Arc<dyn super::backend::AgentBackend>,
    catalog: Option<&SettingsCatalog>,
) -> std::collections::BTreeMap<String, hanafubuki_agent_app_server_client::RemoteServer> {
    let Some(catalog) = catalog else {
        return Default::default();
    };
    let collection = catalog
        .collections
        .iter()
        .find(|collection| collection.id == super::remote_servers::COLLECTION);
    let mut tokens = std::collections::BTreeMap::new();
    for record in collection
        .into_iter()
        .flat_map(|collection| &collection.records)
    {
        if !record.secrets_set.iter().any(|key| key == "token") {
            continue;
        }
        let field = hanafubuki_agent_app_server_protocol::settings::SecretField {
            group: super::remote_servers::COLLECTION.to_string(),
            record: Some(record.id.clone()),
            key: "token".to_string(),
        };
        if let Ok(Some(token)) = backend.read_secret(field).await {
            tokens.insert(record.id.clone(), token);
        }
    }
    super::remote_servers::servers(catalog, |name| tokens.get(name).cloned())
}
