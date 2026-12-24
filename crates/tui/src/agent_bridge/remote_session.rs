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

use hanafubuki_agent_session_types::AgentSessionId;

use super::backend::{AgentBackend, Remote};
use super::{AgentBridge, AgentReply, TurnUpdate};
use crate::app_event::AppEvent;
use crate::commands::maintenance::ServerVersion;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum InputTarget {
    Session(AgentSessionId),
    Welcome(Option<String>),
}

impl InputTarget {
    pub(crate) fn session_id(&self) -> Option<AgentSessionId> {
        match self {
            Self::Session(id) => Some(*id),
            Self::Welcome(_) => None,
        }
    }
}

impl AgentBridge {
    /// The names of the configured servers, for `/remote`'s completion.
    pub(crate) fn remote_server_names(&self) -> Vec<String> {
        self.connection_profile
            .server_names()
            .map(str::to_owned)
            .collect()
    }

    /// Whether the interface drives this machine's Agent: only then is its
    /// connection profile the one `/remote <name>` resolves against, since
    /// a peer's servers are the peer's own.
    pub(crate) fn drives_local(&self) -> bool {
        self.active_endpoint.is_none()
    }

    /// The named servers the driven Agent now has: what `/remote <name>`
    /// resolves against, and what its completion offers.
    pub(crate) fn replace_remote_servers(
        &mut self,
        servers: std::collections::BTreeMap<
            String,
            hanafubuki_agent_app_server_client::RemoteServer,
        >,
    ) {
        self.connection_profile.servers = servers;
    }

    pub(crate) fn input_target(&self) -> InputTarget {
        self.session_id
            .map(InputTarget::Session)
            .unwrap_or_else(|| InputTarget::Welcome(self.active_endpoint.clone()))
    }

    /// Drives the peer `url` names — a configured server's name, or an
    /// endpoint — or this machine's Agent again for `local`; with no
    /// argument, says which Agent is being driven.
    pub(super) fn remote(&mut self, url: Option<String>) -> Option<TurnUpdate> {
        let Some(url) = url else {
            return Some(TurnUpdate::Session(super::SessionReply::Endpoint(format!(
                "driving {}",
                self.backend.label()
            ))));
        };
        let url = url.trim();
        let (target, named) = match url {
            "local" => (None, None),
            name if self.connection_profile.names_server(name) => {
                let endpoint = self
                    .connection_profile
                    .endpoint_named(name)
                    .map(|endpoint| endpoint.url.clone());
                (endpoint, Some(name.to_owned()))
            }
            other => (Some(other.to_owned()), None),
        };
        if self.active_endpoint == target && self.backend.stopped_reason().is_none() {
            return Some(TurnUpdate::Session(super::SessionReply::Endpoint(format!(
                "driving {}",
                self.backend.label()
            ))));
        }
        let existing = self
            .peers
            .iter()
            .find(|p| p.url == target)
            .map(|p| p.backend.clone());
        let launcher = self.local_daemon.clone();
        let app_event_tx = self.app_event_tx.clone();
        let profile = self.connection_profile.clone();
        let approvals = self.peer_approvals.clone();
        let questions = self.peer_questions.clone();
        let runtime = Arc::new(self.io.handle().clone());
        self.spawn(async move {
            let connect = async {
                if let Some(backend) = existing {
                    backend.reconnect().await?;
                    return Ok::<_, String>(backend);
                }
                let config = match (&target, &named) {
                    (Some(_), Some(name)) => profile
                        .endpoint_named(name)
                        .ok_or_else(|| format!("no server is configured as `{name}`"))?,
                    (Some(url), None) => profile.for_endpoint(url, false),
                    (None, _) => {
                        let launch = launcher.ok_or("this host has no local daemon")?;
                        tokio::task::spawn_blocking(move || launch())
                            .await
                            .map_err(|e| e.to_string())??
                    }
                };
                let remote =
                    Remote::interactive(config, approvals, questions, app_event_tx.clone());
                remote.client().connect().await?;
                remote.start_events(app_event_tx, &runtime)?;
                Ok(remote as Arc<dyn AgentBackend>)
            };
            let reply = match connect.await {
                Ok(backend) => AgentReply::RemoteConnected {
                    backend,
                    reached: target,
                },
                Err(why) => AgentReply::Update(Box::new(TurnUpdate::SwitchFailed(format!(
                    "the peer was not reached: {why}"
                )))),
            };
            Ok(Some(reply))
        });
        Some(TurnUpdate::Switching)
    }
}

impl AgentBridge {
    pub(crate) fn server_version(&self) -> Option<ServerVersion> {
        let server = self.backend.server_info()?;
        let local = self.active_endpoint.is_none() && self.local_daemon.is_some();
        let restart = self.restart_local_daemon.as_ref().filter(|_| local);
        Some(ServerVersion {
            version: server.version,
            local,
            restart_pid: server
                .instance
                .filter(|_| restart.is_some())
                .map(|instance| instance.pid),
            allow_force: restart.is_some_and(|restart| restart.allow_force),
        })
    }

    pub(crate) fn maintenance(
        &self,
        action: crate::TuiMaintenanceAction,
        local_version: Option<crate::TuiLocalCliVersion>,
    ) {
        let backend = self.backend.clone();
        let tx = self.app_event_tx.untagged().for_backend(&backend);
        self.spawn_with(move |_| async move {
            let report = backend.maintenance(action).await.map(Arc::new);
            // A private daemon may have been launched from a different installation.
            let version = match local_version {
                Some(probe) if report.as_ref().is_ok_and(|report| report.code == 0) => {
                    tokio::task::spawn_blocking(move || probe())
                        .await
                        .ok()
                        .flatten()
                }
                _ => None,
            };
            tx.send(AppEvent::Maintenance(
                crate::commands::maintenance::Event::Finished(action, report, version),
            ));
            Ok(())
        });
    }

    pub(crate) fn restart_daemon(&self, pid: u32, mode: crate::DaemonRestart) {
        let Some(restart) = self.restart_local_daemon.clone() else {
            return;
        };
        if self.active_endpoint.is_some() || self.local_daemon.is_none() {
            return;
        }
        let sender = self.app_event_tx.clone();
        let backend = self.backend.clone();
        sender.send(AppEvent::AgentReply(AgentReply::Update(Box::new(
            TurnUpdate::Notice(
                match mode {
                    crate::DaemonRestart::Graceful => {
                        "Restarting the local daemon when active work finishes…"
                    }
                    crate::DaemonRestart::Force => {
                        "Interrupting active work and restarting the local daemon…"
                    }
                }
                .into(),
            ),
        ))));
        self.spawn_with(move |_| async move {
            tokio::task::spawn_blocking(move || (restart.run)(pid, mode))
                .await
                .map_err(|e| e.to_string())??;
            // Keep task controls connected during drain, then discard the old handshake.
            backend.disconnect();
            backend.reconnect().await?;
            let version = backend
                .server_info()
                .ok_or("the daemon did not identify itself after reconnecting")?
                .version;
            sender.send(AppEvent::AgentReply(AgentReply::RemoteConnected {
                backend,
                reached: None,
            }));
            sender.send(AppEvent::AgentReply(AgentReply::Update(Box::new(
                TurnUpdate::Notice(format!("Connected to local daemon {version}.")),
            ))));
            Ok(())
        });
    }

    pub(crate) fn drives(&self, source: &Arc<dyn AgentBackend>) -> bool {
        Arc::ptr_eq(&self.backend, source)
    }

    pub(super) fn reload_session(&mut self, session: AgentSessionId) -> Option<TurnUpdate> {
        if self.session_id != Some(session) {
            return None;
        }
        match self.open(session) {
            Ok(opened) => self.reply(AgentReply::SessionOpened(Box::new(opened))),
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
        if let Some(peer) = self
            .peers
            .iter_mut()
            .find(|p| Arc::ptr_eq(&p.backend, &self.backend))
        {
            peer.session = self.session_id;
            peer.roots = self.launch_roots.clone();
        }
        if self.active_endpoint != reached {
            self.launch_instructions = None;
        }
        let had_it = if let Some(peer) = self.peers.iter().find(|p| p.url == reached) {
            self.launch_roots = peer.roots.clone();
            peer.session
        } else {
            self.peers.push(super::ReachedPeer {
                url: reached.clone(),
                backend: backend.clone(),
                session: None,
                roots: Vec::new(),
            });
            self.launch_roots.clear();
            None
        };
        self.active_endpoint = reached;
        self.app_event_tx = self.app_event_tx.for_backend(&backend);
        self.backend = backend;
        self.creating = None;
        self.admitting = None;
        self.setup_failed = false;
        self.pending_title = None;
        self.pending_permissions = (None, None);
        self.pending_worktree = None;
        self.mcp_login = None;
        self.review = None;
        self.denials = Default::default();
        self.children = Default::default();
        self.status = Default::default();
        self.following = None;
        self.waking = None;
        self.missed_wake = false;
        self.pending_remote_workspace = None;
        self.turn = None;
        self.turn_running = false;
        match had_it {
            Some(session_id) => self.reconnected(session_id),
            None => {
                self.session_id = None;
                match self.no_session() {
                    Ok(opened) => self.install_session(opened),
                    Err(error) => TurnUpdate::Error(error),
                }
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
    fn reconnected(&mut self, session_id: AgentSessionId) -> TurnUpdate {
        let label = self.backend.label();
        // The socket is connected, but only session/resume inside open gives
        // it ownership. SessionOpened then loads input receipts and status.
        match self.open(session_id) {
            Ok(opened) => self
                .reply(AgentReply::SessionOpened(Box::new(opened)))
                .unwrap_or(TurnUpdate::Notice(format!(
                    "driving {label}, in session {session_id}"
                ))),
            Err(error) => {
                self.session_id = None;
                TurnUpdate::Error(format!(
                    "driving {label}, but the session was not taken back over: {error}"
                ))
            }
        }
    }
}

impl AgentBridge {
    pub(crate) fn configure_connection(
        &mut self,
        profile: hanafubuki_agent_app_server_client::RemoteConfig,
        endpoint: Option<String>,
        local: Option<crate::TuiLocalDaemon>,
        roots: Vec<std::path::PathBuf>,
    ) {
        self.connection_profile = profile;
        self.active_endpoint = endpoint.clone();
        self.local_daemon = local;
        self.launch_roots = roots.clone();
        self.peers = vec![super::ReachedPeer {
            url: endpoint,
            backend: self.backend.clone(),
            session: None,
            roots,
        }];
    }
    pub(crate) fn exit_session(&self, id: AgentSessionId) -> Result<crate::TuiExitSession, String> {
        let endpoint = self.active_endpoint.as_deref().map(|endpoint| {
            if let Some(name) = self.connection_profile.server_names().find(|name| {
                self.connection_profile
                    .endpoint_named(name)
                    .is_some_and(|named| named.url == endpoint)
            }) {
                name.to_owned()
            } else if endpoint == self.connection_profile.url {
                "configured".into()
            } else if let Ok(mut url) = url::Url::parse(endpoint) {
                url.set_query(None);
                url.set_fragment(None);
                url.to_string()
            } else {
                endpoint.to_owned()
            }
        });
        Ok(crate::TuiExitSession {
            session_id: self.server_session_id(id)?,
            endpoint,
        })
    }
}
