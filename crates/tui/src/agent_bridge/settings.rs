// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! `/warnings` and the memory store's page onto the facade's calls: the
//! warnings the Agent keeps (the configuration's recoveries and layers, the
//! roles, the plugins, MCP, the hooks, the panics), and the memory's
//! status, the session's contribution and the reset. Memory's settings are
//! the settings center's. What a call found comes back as a
//! [`SettingsReply`]; a failure names the command.

pub(crate) use hanafubuki_agent_foundation::diagnostic::{Warning, WarningSource};
use hanafubuki_agent_memory::AgentMemoryStatus;
use hanafubuki_agent_session_types::{AgentMemoryContributionMode, AgentSessionId};

use super::{AgentBridge, AgentReply, TurnUpdate};
use crate::render::highlight::{self, ThemeCatalog};

/// Memory as its page shows it.
#[derive(Clone, Debug)]
pub(crate) struct MemoriesState {
    /// `memory.enabled`.
    pub(crate) enabled: bool,
    /// The store's status, or why it could not be read.
    pub(crate) status: Result<AgentMemoryStatus, String>,
    /// The session's contribution and its revision; `None` with no session.
    pub(crate) contribution: Option<(AgentMemoryContributionMode, u64)>,
    /// What the last change did, for the panel's note.
    pub(crate) note: Option<String>,
}

/// What `/warnings` and the memory store's page ask of the Agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SettingsCall {
    Warnings,
    Themes(uuid::Uuid),
    Memories,
    /// Turns the session's contribution on or off, at the revision read.
    SetContribution {
        enabled: bool,
        revision: u64,
    },
    /// Empties the memory store at the generation read.
    ResetMemory {
        generation: u64,
    },
}

impl SettingsCall {
    fn command(&self) -> &'static str {
        match self {
            Self::Warnings => "warnings",
            Self::Themes(_) => "theme",
            _ => "memories",
        }
    }
}

#[derive(Debug)]
pub(crate) enum SettingsReply {
    /// The Agent's warnings, for the interface to add its own to.
    Warnings(Vec<Warning>),
    Themes(uuid::Uuid, Result<ThemeCatalog, String>),
    Memories(Box<MemoriesState>),
    Failed {
        command: &'static str,
        error: String,
    },
}

impl AgentBridge {
    pub(super) fn settings_call(&mut self, call: SettingsCall) {
        let command = call.command();
        let session = self.session_id;
        let backend = self.backend.clone();
        self.spawn(async move {
            let reply = run(&*backend, session, call)
                .await
                .unwrap_or_else(|error| SettingsReply::Failed { command, error });
            Ok(Some(AgentReply::Update(Box::new(TurnUpdate::Settings(
                reply,
            )))))
        });
    }

    pub(crate) fn read_startup_warnings(&self, id: uuid::Uuid, local: Vec<String>) {
        let backend = self.backend.clone();
        let events = self.app_event_tx.clone();
        self.io.handle().spawn(async move {
            let warnings = backend
                .warnings(true)
                .await
                .unwrap_or_else(|error| vec![Warning::new(WarningSource::Configuration, error)]);
            events.send(crate::app_event::AppEvent::Workspace(
                crate::app::WorkspaceEvent::StartupWarnings(id, local, warnings),
            ));
        });
    }

    /// What the configuration's reads found, at once: for the count the
    /// interface shows at start, and to read again when the settings change
    /// on another connection.
    pub(crate) fn config_warnings(&self) -> Vec<Warning> {
        let backend = self.backend.clone();
        super::workspace::block_on_backend(
            &self.io,
            move || async move { backend.warnings(true).await },
        )
        .unwrap_or_else(|error| vec![Warning::new(WarningSource::Configuration, error)])
    }
}

async fn run(
    backend: &dyn super::backend::AgentBackend,
    session: Option<AgentSessionId>,
    call: SettingsCall,
) -> Result<SettingsReply, String> {
    let note = match call {
        SettingsCall::Warnings => {
            return Ok(SettingsReply::Warnings(backend.warnings(false).await?))
        }
        SettingsCall::Themes(request) => {
            return Ok(SettingsReply::Themes(request, read_themes(backend).await))
        }
        SettingsCall::Memories => None,
        SettingsCall::SetContribution { enabled, revision } => {
            let session = session.ok_or("there is no session yet")?;
            backend
                .set_memory_contribution(session, revision, enabled)
                .await?;
            None
        }
        SettingsCall::ResetMemory { generation } => {
            backend.reset_memory(generation).await?;
            Some("Memory was reset: the memories and their sources are gone.".to_string())
        }
    };
    // The store is the driven Agent's: a peer's memories are its own.
    let enabled = backend.settings_view().await?.memory_enabled;
    let contribution = match session {
        Some(session) => Some(contribution_of(
            backend.memory_contribution(session).await?,
        )?),
        None => None,
    };
    Ok(SettingsReply::Memories(Box::new(MemoriesState {
        enabled,
        status: backend.memory_status().await,
        contribution,
        note,
    })))
}

/// The panel's pair from what the backend reports.
fn contribution_of(
    result: hanafubuki_agent_app_server_protocol::payload::MemoryContributionResult,
) -> Result<(AgentMemoryContributionMode, u64), String> {
    let mode = serde_json::from_value(serde_json::Value::String(result.mode))
        .map_err(|error| format!("the contribution was not read: {error}"))?;
    Ok((mode, result.revision))
}

impl AgentBridge {
    pub(crate) fn interface_state(&self) -> crate::tui_state::TuiState {
        crate::tui_state::TuiState::start(
            self.backend.clone(),
            &self.io,
            self.app_event_tx.untagged(),
        )
    }

    /// The server's interface state as it is now, for installing it into the
    /// running [`crate::tui_state::TuiState`] (`install_interface_state`).
    pub(crate) fn read_interface_state(
        &self,
    ) -> hanafubuki_agent_client_types::AgentInterfaceState {
        let backend = self.backend.clone();
        super::workspace::block_on_backend(&self.io, move || async move {
            backend.interface_state().await
        })
        .unwrap_or_else(|error| hanafubuki_agent_client_types::AgentInterfaceState {
            warning: Some(error),
            ..Default::default()
        })
    }

    /// The server's Provider registry as it is now, for the setups it
    /// decides; `None` when the server could not be asked.
    pub(crate) fn provider_registry(
        &self,
    ) -> Option<hanafubuki_agent_settings_types::AgentProviderRegistrySettings> {
        let backend = self.backend.clone();
        super::workspace::block_on_backend(&self.io, move || async move {
            backend.provider_registry().await
        })
        .ok()
    }
}

async fn read_themes(backend: &dyn super::backend::AgentBackend) -> Result<ThemeCatalog, String> {
    let files = backend.interface_themes().await?;
    tokio::task::spawn_blocking(move || highlight::parse_themes(files))
        .await
        .map_err(|e| e.to_string())
}

pub(super) async fn startup_themes(
    backend: &dyn super::backend::AgentBackend,
    name: Option<&str>,
) -> Result<Option<ThemeCatalog>, String> {
    if highlight::needs_custom_theme(name) {
        read_themes(backend).await.map(Some)
    } else {
        Ok(None)
    }
}

impl AgentBridge {
    pub(crate) fn configure_themes(&self, name: Option<&str>) -> Option<String> {
        let backend = self.backend.clone();
        let selected = name.map(str::to_owned);
        let catalog = super::workspace::block_on_backend(&self.io, move || async move {
            startup_themes(&*backend, selected.as_deref()).await
        });
        highlight::configure_theme(name, catalog)
    }
}
