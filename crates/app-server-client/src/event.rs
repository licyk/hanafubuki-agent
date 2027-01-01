//! What a subscriber sees: the peer's notifications, one variant per method
//! this plugin carries, with `session.event` bound to its session so a
//! subscriber that follows one session need not filter.

use std::future::Future;
use std::pin::Pin;

use crate::protocol;
use serde_json::Value;

pub use hanafubuki_agent_app_server_protocol::payload::ApprovalDecision;

/// A notification from the server.
#[derive(Clone, Debug, PartialEq)]
pub enum RemoteEvent {
    ExtensionsChanged,
    StatusWidgetsChanged,
    TrajectoryChanged {
        enabled: bool,
    },
    /// Another connection took over this session.
    ControlLost {
        session_id: String,
    },
    /// The session's control mode changed, or its controller did:
    /// `can_write` says whether this connection may write to it now.
    SessionControlChanged {
        session_id: String,
        mode: String,
        can_write: bool,
    },
    /// The server's settings changed (settings, TUI preferences): read them
    /// again when `revision` is newer than the last one seen. A zero revision
    /// means the peer did not send one and the notice must always be read.
    SettingsChanged {
        revision: u64,
    },
    /// The interface state changed (pinned/hidden/seen agents, usage): read
    /// it again when `revision` is newer than the last one seen. A zero
    /// revision means the peer did not send one and the notice must always
    /// be read.
    InterfaceChanged {
        revision: u64,
    },
    /// `session.event`: the Agent reported something in `session_id`. Every
    /// event of every session this connection drives is reported, so a
    /// subscriber that follows one filters by [`Self::session_id`].
    SessionEvent {
        session_id: String,
        event: Value,
    },
    MentionMatches(
        hanafubuki_agent_app_server_protocol::payload::MentionSearchResults<
            hanafubuki_agent_foundation::file_match::FileMatch,
        >,
    ),
    InputChanged {
        receipt: Value,
        session_id: String,
    },
    BackgroundChanged {
        session_id: String,
    },
    /// `session.status`: whether the session is working.
    SessionStatus {
        session_id: String,
        status: Value,
    },
    /// `server.shutdown`: the server is stopping, and says why.
    ServerShutdown {
        reason: Option<String>,
    },
    /// `fs.changed`: a watched document changed, under the id the client
    /// gave that watch.
    FsChanged {
        watch_id: String,
        changed_paths: Vec<String>,
    },
    /// The connection is gone. Nothing will arrive on it until the worker
    /// reconnects, and a caller that was waiting on a turn has to be told:
    /// the turn itself is still running on the peer.
    ConnectionLost {
        reason: String,
    },
}

impl RemoteEvent {
    /// The session this event belongs to, when it names one.
    pub fn session_id(&self) -> Option<&str> {
        match self {
            Self::SessionEvent { session_id, .. }
            | Self::ControlLost { session_id }
            | Self::SessionControlChanged { session_id, .. }
            | Self::InputChanged { session_id, .. }
            | Self::BackgroundChanged { session_id }
            | Self::SessionStatus { session_id, .. } => Some(session_id),
            Self::TrajectoryChanged { .. }
            | Self::ExtensionsChanged
            | Self::StatusWidgetsChanged
            | Self::SettingsChanged { .. }
            | Self::InterfaceChanged { .. }
            | Self::MentionMatches(_)
            | Self::ServerShutdown { .. }
            | Self::FsChanged { .. }
            | Self::ConnectionLost { .. } => None,
        }
    }
}

/// The receipt of an accepted prompt: the peer queued it and named the
/// message. It says nothing about the turn's outcome, which arrives as
/// [`RemoteEvent`]s.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptReceipt {
    pub session_id: String,
    pub turn_id: String,
    pub generation: u64,
}

/// What the peer said it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerInfo {
    pub trajectory: bool,
    pub trajectory_enabled: bool,
    pub rich_history: bool,
    pub extensions: bool,
    pub platform: String,
    pub instance: Option<hanafubuki_agent_app_server_protocol::payload::ServerInstance>,
    pub name: String,
    pub version: String,
}

/// What a connected client is: the peer it reached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteConnection {
    pub server: ServerInfo,
    pub url: String,
}

/// A decision, awaited: an approval waits on a person, and a person is not a
/// synchronous call.
pub type DecisionFuture<'a> = Pin<Box<dyn Future<Output = ApprovalDecision> + Send + 'a>>;

/// Decides an approval the peer asks for. The plugin calls it with the
/// request and answers with one of the three decisions the server accepts.
///
/// Asynchronous for the same reason [`QuestionAnswerer`] is: the peer keeps
/// waiting, and the connection must go on serving it meanwhile — a person
/// deciding at a terminal takes as long as they take. A synchronous decision
/// cannot be made by a person at all, which is what this shape is for.
pub trait ApprovalDecider: Send + Sync {
    /// The outcome for `request`.
    fn decide<'a>(&'a self, request: &'a ApprovalRequest) -> DecisionFuture<'a>;

    /// Whether a person is there to decide. The handshake declares exactly
    /// this, so `true` and "always says no" cannot both be true: a client
    /// that cannot ask declares that it cannot, and the peer refuses locally
    /// instead of spending a round trip on a question nobody will see.
    fn answers(&self) -> bool {
        true
    }
}

/// An approval the server asked for: what is being approved, and which turn
/// is waiting on it.
#[derive(Clone, Debug, PartialEq)]
pub struct ApprovalRequest {
    pub display_session_id: Option<u64>,
    pub expires_at_ms: u64,
    pub session_id: String,
    pub turn_id: String,
    pub generation: u64,
    pub request_id: String,
    /// What is being approved, as the Agent described it.
    pub action: Value,
    pub offers_allow_for_session: bool,
}

/// Refuses every approval. A client with no decider composes this, so an
/// unattended one never grants an operation by omission.
#[derive(Debug, Default)]
pub struct RejectAll;

impl ApprovalDecider for RejectAll {
    fn decide<'a>(&'a self, _request: &'a ApprovalRequest) -> DecisionFuture<'a> {
        Box::pin(async { ApprovalDecision::Deny })
    }

    /// Nobody is there: `Deny` is this decider's answer, not a person's.
    fn answers(&self) -> bool {
        false
    }
}

/// The event a notification carries, or none for a method this plugin does
/// not carry.
pub(crate) fn notification_event(frame: &protocol::IncomingFrame) -> Option<RemoteEvent> {
    let method = frame.method.as_deref()?;
    let params = frame.params.clone()?;
    match method {
        protocol::method::METHOD_SESSION_EVENT => {
            let parsed: protocol::SessionEventParams = serde_json::from_value(params).ok()?;
            Some(RemoteEvent::SessionEvent {
                session_id: parsed.session_id.to_string(),
                event: parsed.event,
            })
        }
        protocol::method::METHOD_INPUT_CHANGED => Some(RemoteEvent::InputChanged {
            session_id: params.get("sessionId")?.as_u64()?.to_string(),
            receipt: params.get("receipt")?.clone(),
        }),
        protocol::method::METHOD_BACKGROUND_CHANGED => {
            let parsed: protocol::SessionIdParams = serde_json::from_value(params).ok()?;
            Some(RemoteEvent::BackgroundChanged {
                session_id: parsed.session_id.to_string(),
            })
        }
        protocol::method::METHOD_SESSION_CONTROL_LOST => {
            let parsed: protocol::SessionIdParams = serde_json::from_value(params).ok()?;
            Some(RemoteEvent::ControlLost {
                session_id: parsed.session_id.to_string(),
            })
        }
        protocol::method::METHOD_SESSION_CONTROL_CHANGED => {
            let parsed: hanafubuki_agent_app_server_protocol::payload::SessionControlChangedParams =
                serde_json::from_value(params).ok()?;
            Some(RemoteEvent::SessionControlChanged {
                session_id: parsed.session_id.to_string(),
                mode: serde_json::to_value(parsed.mode)
                    .ok()
                    .and_then(|value| value.as_str().map(str::to_string))
                    .unwrap_or_default(),
                can_write: parsed.can_write,
            })
        }
        protocol::method::METHOD_SETTINGS_CHANGED => Some(RemoteEvent::SettingsChanged {
            revision: params.get("revision").and_then(Value::as_u64).unwrap_or(0),
        }),
        protocol::method::METHOD_INTERFACE_CHANGED => Some(RemoteEvent::InterfaceChanged {
            revision: params.get("revision").and_then(Value::as_u64).unwrap_or(0),
        }),
        protocol::method::METHOD_SESSION_STATUS => {
            let parsed: protocol::SessionStatusParams = serde_json::from_value(params).ok()?;
            Some(RemoteEvent::SessionStatus {
                session_id: parsed.session_id.to_string(),
                status: serde_json::to_value(parsed.status).unwrap_or(Value::Null),
            })
        }
        protocol::method::METHOD_SERVER_SHUTDOWN => Some(RemoteEvent::ServerShutdown {
            reason: params
                .get("reason")
                .and_then(Value::as_str)
                .map(str::to_string),
        }),
        protocol::method::METHOD_TRAJECTORY_CHANGED => Some(RemoteEvent::TrajectoryChanged {
            enabled: params.get("enabled")?.as_bool()?,
        }),
        protocol::method::METHOD_EXTENSIONS_CHANGED => Some(RemoteEvent::ExtensionsChanged),
        protocol::method::METHOD_STATUS_WIDGETS_CHANGED => Some(RemoteEvent::StatusWidgetsChanged),
        protocol::method::METHOD_MENTION_MATCHES => Some(RemoteEvent::MentionMatches(
            serde_json::from_value(params).ok()?,
        )),
        protocol::method::METHOD_FS_CHANGED => {
            let watch_id = params.get("watchId")?.as_str()?.to_string();
            let changed_paths = params
                .get("changedPaths")
                .and_then(Value::as_array)
                .map(|paths| {
                    paths
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            Some(RemoteEvent::FsChanged {
                watch_id,
                changed_paths,
            })
        }
        _ => None,
    }
}
