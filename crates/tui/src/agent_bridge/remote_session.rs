//! `/remote`: the interface drives the Agent another installation serves.
//!
//! The `remote` row is this repository's client of the app-server protocol,
//! so once connected the interface's own calls go to the peer: a session is
//! made there, every event it reports arrives as the `AgentEvent` the widget
//! already renders, and the session shown is the peer's.
//!
//! Only the endpoint comes from the argument. The token, the mode and the
//! forward come from `[pluginOptions.remote]`, which is where a deployment
//! writes the credential — a command line is the wrong place for it.
//!
//! `/remote local` drives this machine's Agent again. Both directions reset
//! what is shown the same way (`AgentReply::RemoteConnected`), because the
//! session the interface was in belongs to the Agent it is leaving.

use std::sync::Arc;

use hanafubuki_agent::{AgentApplicationService, RemoteAgentService, RemoteConfig};

use super::backend::{AgentBackend, Local, Remote};
use super::{AgentBridge, AgentReply, TurnUpdate};
use crate::app_event::AppEvent;

impl AgentBridge {
    /// Drives the peer `url` names, or this machine's Agent again for
    /// `local`; with no argument, says which Agent is being driven.
    pub(super) fn remote(&mut self, url: Option<String>) -> Option<TurnUpdate> {
        let Some(url) = url else {
            return Some(TurnUpdate::Notice(format!(
                "driving {}",
                self.backend.label()
            )));
        };
        let url = url.trim();
        if url == "local" {
            // Already here: the session stays, since nothing changed.
            if !self.backend.is_remote() {
                return Some(TurnUpdate::Notice("driving local".to_string()));
            }
            let local: Arc<dyn AgentBackend> = Arc::new(Local::new(self.agent.clone()));
            return self.reply(AgentReply::RemoteConnected(local));
        }
        let app_event_tx = self.app_event_tx.clone();
        let agent = self.agent.clone();
        let url = url.to_string();
        self.spawn_with(move |runtime| async move {
            let _ = &runtime;
            let config = match remote_config(&agent, &url).await {
                Ok(config) => config,
                Err(error) => {
                    app_event_tx.send(AppEvent::AgentReply(AgentReply::Failed(error)));
                    return Ok(());
                }
            };
            let service = Arc::new(RemoteAgentService::rejecting(
                config,
                hanafubuki_agent::AgentCancellationToken::default(),
            ));
            if let Err(error) = service.connect().await {
                app_event_tx.send(AppEvent::AgentReply(AgentReply::Failed(format!(
                    "the peer was not reached: {error}"
                ))));
                return Ok(());
            }
            let events = match service.subscribe() {
                Ok(events) => events,
                Err(error) => {
                    app_event_tx.send(AppEvent::AgentReply(AgentReply::Failed(format!(
                        "the peer's events: {error}"
                    ))));
                    return Ok(());
                }
            };
            let remote = Arc::new(Remote::new(service));
            super::backend::forward(events, remote.clone(), app_event_tx.clone());
            app_event_tx.send(AppEvent::AgentReply(AgentReply::RemoteConnected(remote)));
            Ok(())
        });
        None
    }
}

/// The row's configuration with `url` in place of its endpoint.
async fn remote_config(agent: &AgentApplicationService, url: &str) -> Result<RemoteConfig, String> {
    let view = agent.settings_view().await?;
    // Each key the row declares, by the name it writes, then read as the
    // row's own configuration.
    let mut options = serde_json::Map::new();
    for key in hanafubuki_agent::REMOTE_CONFIG_KEYS {
        if let Some(value) = view.settings.plugin_options.value("remote", key) {
            options.insert((*key).to_string(), value.clone());
        }
    }
    let mut config: RemoteConfig = serde_json::from_value(serde_json::Value::Object(options))
        .map_err(|error| format!("`[pluginOptions.remote]` could not be read: {error}"))?;
    config.url = url.to_string();
    Ok(config)
}
