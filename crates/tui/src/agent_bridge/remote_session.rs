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
//! `/remote local` drives this machine's Agent again. The session shown is
//! the driven Agent's, so switching away leaves it where it ran. A peer that
//! dropped keeps its sessions — and their turns — running, so reaching the
//! same peer again takes back over the session this interface was in.

use std::sync::Arc;

use hanafubuki_agent::{AgentApplicationService, AgentSessionId, RemoteAgentService, RemoteConfig};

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
            let local: Arc<dyn AgentBackend> =
                Arc::new(Local::new(self.agent.clone(), self.runtime.clone()));
            // This machine's Agent is where this machine's sessions are; a
            // peer's session stays on the peer.
            return self.reply(AgentReply::RemoteConnected {
                backend: local,
                reached: None,
            });
        }
        // The peer already reached, when it is this one: reusing its backend
        // is what makes rejoining possible, because the peer's session ids
        // are only mapped to this interface's by that backend.
        if let Some(backend) = self
            .peers
            .iter()
            .find(|peer| peer.url == url)
            .map(|peer| peer.backend.clone())
        {
            let same = Arc::ptr_eq(&self.backend, &backend);
            let reached = url.to_string();
            let app_event_tx = self.app_event_tx.clone();
            self.spawn_with(move |runtime| async move {
                let _ = &runtime;
                if let Err(error) = backend.reconnect().await {
                    app_event_tx.send(AppEvent::AgentReply(AgentReply::Failed(format!(
                        "the peer at {reached} was not reached: {error}"
                    ))));
                    return Ok(());
                }
                app_event_tx.send(AppEvent::AgentReply(AgentReply::RemoteConnected {
                    backend,
                    reached: Some(reached),
                }));
                Ok(())
            });
            // Whether the session shown belongs to that peer is for
            // `RemoteConnected` to decide: it knows what was driving.
            let _ = same;
            return None;
        }
        let app_event_tx = self.app_event_tx.clone();
        let agent = self.agent.clone();
        let approvals = self.peer_approvals.clone();
        let questions = self.peer_questions.clone();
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
            // The person decides the peer's approvals here: the decider
            // hands each to the overlay and waits, which is why it had to be
            // asynchronous. Questions stay dismissed until their own wiring
            // lands, so the peer is not told it can ask one.
            let decider = Arc::new(super::approvals::PeerDecider {
                approvals: approvals.clone(),
                events: app_event_tx.clone(),
            });
            let answerer = Arc::new(super::approvals::PeerAnswerer {
                questions: questions.clone(),
                events: app_event_tx.clone(),
            });
            let service = Arc::new(RemoteAgentService::new(
                config,
                decider,
                answerer,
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
            app_event_tx.send(AppEvent::AgentReply(AgentReply::RemoteConnected {
                backend: remote,
                reached: Some(url),
            }));
            Ok(())
        });
        None
    }
}

impl AgentBridge {
    pub(crate) fn drives(&self, source: &Arc<dyn AgentBackend>) -> bool {
        Arc::ptr_eq(&self.backend, source)
    }

    pub(super) fn reload_session(&mut self, session: AgentSessionId) -> Option<TurnUpdate> {
        if self.session_id != Some(session) {
            return None;
        }
        match self.open(session) {
            Ok(opened) => self.reply(AgentReply::SessionOpened(opened)),
            Err(error) => Some(TurnUpdate::Error(error)),
        }
    }

    /// The interface drives `backend` from here on, and reaches `reached`
    /// through it when it is a peer.
    ///
    /// A session the Agent now driven had is taken back over, so the
    /// interface rejoins what it kept running; one it never had stays with
    /// the Agent it was made against, and the next message makes a new
    /// session where the interface now drives.
    pub(super) fn connected(
        &mut self,
        backend: Arc<dyn AgentBackend>,
        reached: Option<String>,
    ) -> TurnUpdate {
        let had_it = self
            .session_id
            .filter(|_| Arc::ptr_eq(&self.backend, &backend));
        if let Some(url) = reached {
            match self.peers.iter_mut().find(|peer| peer.url == url) {
                Some(peer) => peer.backend = backend.clone(),
                None => self.peers.push(super::ReachedPeer {
                    url,
                    backend: backend.clone(),
                }),
            }
        }
        self.backend = backend;
        // A `/cd` remembered for one peer's next session is that peer's
        // directory, not this one's: switching to another Agent — or back to
        // this machine — must not move a session there.
        self.pending_remote_workspace = None;
        self.turn = None;
        self.turn_running = false;
        match had_it {
            Some(session_id) => self.reconnected(session_id),
            None => {
                self.session_id = None;
                TurnUpdate::Notice(format!("driving {}", self.backend.label()))
            }
        }
    }

    /// Takes `session_id` back over on the Agent the interface now drives.
    ///
    /// A peer keeps a session — and a turn — running while no connection
    /// carries it, so this rejoins the session rather than starting from an
    /// empty conversation: the peer is asked to resume it, its transcript is
    /// read back into the view, and what the turn is doing now is what the
    /// status line shows. When the peer no longer has the session, the
    /// interface says so instead of showing a conversation it cannot follow.
    pub(super) fn reconnected(&mut self, session_id: AgentSessionId) -> TurnUpdate {
        let backend = self.backend.clone();
        let reconnected = super::workspace::block_on_backend(&self.agent, move || async move {
            backend.reconnect().await
        });
        let label = self.backend.label();
        let failure = |error: String| {
            TurnUpdate::Error(format!(
                "driving {label}, but the session was not taken back over: {error}"
            ))
        };
        if let Err(error) = reconnected {
            self.session_id = None;
            return failure(error);
        }
        self.session_id = Some(session_id);
        self.load_session_status();
        if !self.watch_only {
            self.read_child_requests();
        }
        match self.open(session_id) {
            Ok(opened) => {
                self.reply(AgentReply::SessionOpened(opened))
                    .unwrap_or(TurnUpdate::Notice(format!(
                        "driving {label}, in session {session_id}"
                    )))
            }
            Err(error) => {
                self.session_id = None;
                failure(error)
            }
        }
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
