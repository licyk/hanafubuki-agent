//! The `remote` row's configuration (`[pluginOptions.remote]`, or the
//! `RemoteConfig` a host composes directly).

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};

/// The environment variable the token falls back to when the configuration
/// leaves it out, so a deployment need not write a credential to a file.
pub const TOKEN_ENVIRONMENT: &str = "HANAFUBUKI_REMOTE_TOKEN";

/// Every key [`RemoteConfig`] reads, in camelCase: the `remote` row's option
/// schema must offer each one, or a key the configuration accepts can be
/// neither written from the settings center nor set with `config set`.
pub const REMOTE_CONFIG_KEYS: &[&str] = &[
    "mode",
    "url",
    "token",
    "provider",
    "model",
    "reasoningEffort",
    "maxTokens",
    "exposeAsTool",
    "requestTimeoutSeconds",
    "reconnectDelaySeconds",
    "tunnelHost",
    "tunnelDestination",
    "tunnelSsh",
    "tunnelResolveCommand",
    "tunnelUser",
    "tunnelPort",
    "tunnelIdentityFile",
    "tunnelRemotePort",
    "tunnelLocalPort",
    "tunnelOptions",
    "tunnelProbeTimeoutSeconds",
    "tunnelIdleStopSeconds",
];

/// The table's name for the named servers: `[pluginOptions.remote.servers]`,
/// keyed by each server's name. Every value is a [`RemoteConfig`]'s own keys.
pub const SERVERS_KEY: &str = "servers";

/// The port `dsh-ws-transport` serves on by default: what a tunnel forwards to
/// when the configuration names none.
pub const DEFAULT_TUNNEL_REMOTE_PORT: u16 = 8765;

/// How the endpoint is reached.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RemoteMode {
    /// Straight to `url`.
    #[default]
    Direct,
    /// Through an SSH forward this plugin runs, to `tunnel_host`.
    Tunnel,
    /// Through a frame relay at `url`, which forwards to the peer.
    Relay,
    /// To a peer on this machine at its control socket, named by `url` as a
    /// path. The socket's directory is what bounds access, so no token is
    /// sent.
    Socket,
}

impl RemoteMode {
    /// The mode `value` names, or `None` for a name this plugin does not know.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "direct" => Some(Self::Direct),
            "tunnel" => Some(Self::Tunnel),
            "relay" => Some(Self::Relay),
            "socket" => Some(Self::Socket),
            _ => None,
        }
    }

    /// The name the configuration writes.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Tunnel => "tunnel",
            Self::Relay => "relay",
            Self::Socket => "socket",
        }
    }
}

impl<'de> Deserialize<'de> for RemoteMode {
    /// A name this plugin does not know is read as `direct` with a warning:
    /// a configuration that names a mode the build does not have still
    /// reaches the endpoint it names instead of failing the row.
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let name = String::deserialize(deserializer)?;
        Ok(Self::parse(&name).unwrap_or_else(|| {
            log::warn!(
                "the remote mode `{name}` is not one of direct, tunnel, relay or socket; \
                 direct is used"
            );
            Self::Direct
        }))
    }
}

#[derive(Clone, Deserialize, Serialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteConfig {
    /// Identity returned by local daemon discovery. Only the launcher sets this.
    #[serde(skip)]
    pub expected_instance: Option<String>,
    /// How the peer is reached.
    pub mode: RemoteMode,
    /// The peer's WebSocket endpoint, `ws://host:port/path`: where `direct`
    /// and `relay` connect, and where `tunnel` takes its path from.
    pub url: String,
    /// The bearer credential; `None` reads [`TOKEN_ENVIRONMENT`].
    pub token: Option<String>,
    /// The provider and model the peer's runtime serves.
    pub provider: String,
    pub model: String,
    /// The reasoning effort and output limit the peer is asked to run with.
    pub reasoning_effort: Option<String>,
    pub max_tokens: Option<u64>,
    /// Whether the peer may ask a person a question.
    /// Whether driving the peer is offered to the model as a tool. Off: the
    /// host API is the default way to reach a peer, and a tool that reaches
    /// one is a decision an operator makes rather than one they inherit.
    pub expose_as_tool: bool,
    /// How long a request waits for its response before it fails.
    pub request_timeout_seconds: u64,
    /// How long to wait before reconnecting after the connection drops.
    pub reconnect_delay_seconds: u64,
    /// The `tunnel` mode's SSH destination: the machine ssh logs into.
    pub tunnel_host: String,
    /// Where that forward lands, as `tunnelHost` reads it. Unset is the
    /// peer's own loopback, which is where it listens.
    pub tunnel_destination: Option<String>,
    /// The ssh program: the system's by default, another when the deployment
    /// keeps ssh outside `PATH`.
    pub tunnel_ssh: String,
    /// How a `tunnel:` endpoint that names no path is turned into the
    /// socket's path on the far side: a command ssh runs there, its one line
    /// of output being the path. Empty runs `hanafubuki-agent daemon socket`
    /// from the far side's `PATH`.
    pub tunnel_resolve_command: String,
    /// The login name; `None` leaves it to `~/.ssh/config`.
    pub tunnel_user: Option<String>,
    /// The SSH port; `None` leaves it to ssh's own default.
    pub tunnel_port: Option<u16>,
    /// The key file; `None` leaves the choice to ssh's configuration and
    /// agent, so no credential is written to this file.
    pub tunnel_identity_file: Option<String>,
    /// The peer's port on `tunnel_host`.
    pub tunnel_remote_port: u16,
    /// The loopback port the forward listens on; `0` has one picked.
    pub tunnel_local_port: u16,
    /// Further ssh arguments, appended after the ones this plugin writes.
    pub tunnel_options: Vec<String>,
    /// How long the forward is given to accept a connection.
    pub tunnel_probe_timeout_seconds: u64,
    /// How long a tunnel no connection uses is kept; `0` keeps it.
    pub tunnel_idle_stop_seconds: u64,
    /// The named servers a person can switch between (`servers.<name>`),
    /// each a full endpoint of its own keys. Empty when none is configured.
    pub servers: BTreeMap<String, RemoteServer>,
}

/// One named server under `[pluginOptions.remote.servers.<name>]`: the
/// endpoint fields of [`RemoteConfig`] without the list itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteServer {
    /// How the peer is reached.
    pub mode: RemoteMode,
    /// The peer's WebSocket endpoint, `ws://host:port/path`.
    pub url: String,
    /// The bearer credential; `None` reads [`TOKEN_ENVIRONMENT`].
    pub token: Option<String>,
    /// The provider and model the peer's runtime serves.
    pub provider: String,
    pub model: String,
    /// The reasoning effort and output limit the peer is asked to run with.
    pub reasoning_effort: Option<String>,
    pub max_tokens: Option<u64>,
    /// How long a request waits for its response before it fails.
    pub request_timeout_seconds: u64,
    /// How long to wait before reconnecting after the connection drops.
    pub reconnect_delay_seconds: u64,
    /// The `tunnel` mode's SSH destination: the machine ssh logs into.
    pub tunnel_host: String,
    /// Where that forward lands, as `tunnelHost` reads it.
    pub tunnel_destination: Option<String>,
    /// The ssh program.
    pub tunnel_ssh: String,
    /// The `tunnel:` resolve command.
    pub tunnel_resolve_command: String,
    /// The login name; `None` leaves it to `~/.ssh/config`.
    pub tunnel_user: Option<String>,
    /// The SSH port; `None` leaves it to ssh's own default.
    pub tunnel_port: Option<u16>,
    /// The key file.
    pub tunnel_identity_file: Option<String>,
    /// The peer's port on `tunnel_host`.
    pub tunnel_remote_port: u16,
    /// The loopback port the forward listens on; `0` has one picked.
    pub tunnel_local_port: u16,
    /// Further ssh arguments.
    pub tunnel_options: Vec<String>,
    /// How long the forward is given to accept a connection.
    pub tunnel_probe_timeout_seconds: u64,
    /// How long a tunnel no connection uses is kept; `0` keeps it.
    pub tunnel_idle_stop_seconds: u64,
}

impl Default for RemoteServer {
    fn default() -> Self {
        Self {
            mode: RemoteMode::Direct,
            url: String::new(),
            token: None,
            provider: String::new(),
            model: String::new(),
            reasoning_effort: None,
            max_tokens: None,
            request_timeout_seconds: 60,
            reconnect_delay_seconds: 2,
            tunnel_host: String::new(),
            tunnel_destination: None,
            tunnel_ssh: "ssh".to_string(),
            tunnel_resolve_command: String::new(),
            tunnel_user: None,
            tunnel_port: None,
            tunnel_identity_file: None,
            tunnel_remote_port: DEFAULT_TUNNEL_REMOTE_PORT,
            tunnel_local_port: 0,
            tunnel_options: Vec::new(),
            tunnel_probe_timeout_seconds: 10,
            tunnel_idle_stop_seconds: 300,
        }
    }
}

impl std::fmt::Debug for RemoteConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteConfig")
            .field("mode", &self.mode)
            .field("endpoint", &crate::endpoint::label(&self.url, self.mode))
            .finish_non_exhaustive()
    }
}

impl Default for RemoteConfig {
    fn default() -> Self {
        Self {
            expected_instance: None,
            mode: RemoteMode::Direct,
            url: String::new(),
            token: None,
            provider: String::new(),
            model: String::new(),
            reasoning_effort: None,
            max_tokens: None,
            expose_as_tool: false,
            request_timeout_seconds: 60,
            reconnect_delay_seconds: 2,
            tunnel_host: String::new(),
            tunnel_destination: None,
            tunnel_ssh: "ssh".to_string(),
            tunnel_resolve_command: String::new(),
            tunnel_user: None,
            tunnel_port: None,
            tunnel_identity_file: None,
            tunnel_remote_port: DEFAULT_TUNNEL_REMOTE_PORT,
            tunnel_local_port: 0,
            tunnel_options: Vec::new(),
            tunnel_probe_timeout_seconds: 10,
            tunnel_idle_stop_seconds: 300,
            servers: BTreeMap::new(),
        }
    }
}

impl RemoteConfig {
    /// The configured servers by name: what `/remote <name>` and `--connect
    /// <name>` switch between.
    pub fn server_names(&self) -> impl Iterator<Item = &str> {
        self.servers.keys().map(String::as_str)
    }

    /// The endpoint a named server stands for, or `None` when no server has
    /// that name. A named server is its own endpoint: it does not inherit
    /// the top-level `[pluginOptions.remote]`'s values, so a change to the
    /// default can never redirect a name.
    pub fn endpoint_named(&self, name: &str) -> Option<Self> {
        let server = self.servers.get(name)?;
        Some(RemoteConfig::from_server(server))
    }

    /// The endpoint `server` stands for, as a configuration of its own: the
    /// same conversion [`Self::endpoint_named`] makes, for a record read
    /// back from the settings catalog.
    pub fn from_server(server: &RemoteServer) -> Self {
        Self {
            expected_instance: None,
            mode: server.mode,
            url: server.url.clone(),
            token: server.token.clone(),
            provider: server.provider.clone(),
            model: server.model.clone(),
            reasoning_effort: server.reasoning_effort.clone(),
            max_tokens: server.max_tokens,
            expose_as_tool: false,
            request_timeout_seconds: server.request_timeout_seconds,
            reconnect_delay_seconds: server.reconnect_delay_seconds,
            tunnel_host: server.tunnel_host.clone(),
            tunnel_destination: server.tunnel_destination.clone(),
            tunnel_ssh: server.tunnel_ssh.clone(),
            tunnel_resolve_command: server.tunnel_resolve_command.clone(),
            tunnel_user: server.tunnel_user.clone(),
            tunnel_port: server.tunnel_port,
            tunnel_identity_file: server.tunnel_identity_file.clone(),
            tunnel_remote_port: server.tunnel_remote_port,
            tunnel_local_port: server.tunnel_local_port,
            tunnel_options: server.tunnel_options.clone(),
            tunnel_probe_timeout_seconds: server.tunnel_probe_timeout_seconds,
            tunnel_idle_stop_seconds: server.tunnel_idle_stop_seconds,
            servers: BTreeMap::new(),
        }
    }

    /// Whether `text` names one of the configured servers. A name that looks
    /// like an endpoint (a URL or a socket path) is never a server name: it
    /// is what `/remote`, `--connect` have always taken.
    pub fn names_server(&self, text: &str) -> bool {
        !text.is_empty()
            && !text.contains('/')
            && !text.starts_with("tunnel:")
            && self.servers.contains_key(text)
    }

    /// What `/remote <arg>` and `--connect <arg>` resolve `arg` to: a named
    /// server when one has that name, otherwise the endpoint the argument
    /// spells, as `for_endpoint` reads it.
    pub fn resolve_endpoint(&self, arg: &str, launch: bool) -> Self {
        if self.names_server(arg) {
            if let Some(named) = self.endpoint_named(arg) {
                return named;
            }
        }
        self.for_endpoint(arg, launch)
    }

    /// A thread peer never falls back to an environment credential. Only
    /// read the selected transport, so a draft in another mode is inert.
    pub fn validate_thread_endpoint(&self) -> Result<(), String> {
        match self.mode {
            RemoteMode::Direct => {
                let uri = self
                    .url
                    .parse::<tokio_tungstenite::tungstenite::http::Uri>()
                    .map_err(|_| "Invalid thread peer URL")?;
                if uri.scheme_str() != Some("wss")
                    || uri.host().is_none()
                    || uri
                        .authority()
                        .is_some_and(|value| value.as_str().contains('@'))
                    || uri.query().is_some()
                {
                    return Err(
                        "A direct thread endpoint requires wss:// with no credentials or query"
                            .into(),
                    );
                }
            }
            RemoteMode::Socket => {
                if !self.has_endpoint() {
                    return Err("Enter the peer's private socket path".into());
                }
            }
            RemoteMode::Tunnel => {
                let destination = self.tunnel()?.destination;
                if !destination
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())
                {
                    return Err("A thread tunnel must end on the other node's loopback".into());
                }
            }
            RemoteMode::Relay => return Err("Thread peers do not support relay mode".into()),
        }
        if self.request_timeout_seconds == 0 {
            return Err("A thread request timeout must be positive".into());
        }
        Ok(())
    }

    /// Whether the configuration names a peer to connect to.
    pub fn has_endpoint(&self) -> bool {
        !self.url.trim().is_empty()
    }

    /// Reuse credentials and SSH settings only for the endpoint the user configured.
    /// An explicit launch with no saved endpoint may use the environment bearer token.
    pub fn for_endpoint(&self, url: &str, launch: bool) -> Self {
        // `tunnel:<url>` reaches the endpoint through the SSH forward this
        // configuration names: the mode is the one written before the URL,
        // the tunnel's host, port and options stay as configured.
        if let Some(url) = url.strip_prefix("tunnel:") {
            return Self {
                mode: RemoteMode::Tunnel,
                url: url.to_string(),
                token: self.token.clone(),
                ..self.clone()
            };
        }
        if self.url == url {
            return self.clone();
        }
        Self {
            url: url.to_string(),
            token: if launch && self.url.is_empty() {
                None
            } else {
                Some(String::new())
            },
            ..Self::default()
        }
    }

    /// The token the endpoint is opened with: the configured one, else the
    /// environment's; empty when neither names one.
    pub(crate) fn resolved_token(&self) -> String {
        self.token
            .clone()
            .or_else(|| std::env::var(TOKEN_ENVIRONMENT).ok())
            .unwrap_or_default()
    }

    /// The SSH forward this configuration names. Only the `tunnel` mode reads
    /// it, and it is refused here rather than by a child that cannot work:
    /// a destination or a port that was never configured starts no ssh.
    pub fn tunnel(&self) -> Result<TunnelConfig, String> {
        let host = self.tunnel_host.trim();
        if host.is_empty() {
            return Err("the remote mode is tunnel, but no tunnelHost is configured".to_string());
        }
        // A URL that is a path names a socket on `host`: ssh's `-L` can
        // forward to it, and no port is involved.
        let url = self.url.trim();
        let (remote_socket, resolve_name) = if looks_like_socket_path(url) {
            (Some(url.to_string()), None)
        } else if url.starts_with("ws://") || url.starts_with("wss://") || url.is_empty() {
            (None, None)
        } else {
            // A name (no path, no address) is resolved on `host` before the
            // forward: `tunnel:default` asks the far side for its socket.
            (None, Some(url.to_string()))
        };
        if self.tunnel_remote_port == 0 && remote_socket.is_none() && resolve_name.is_none() {
            return Err("the remote mode is tunnel, but tunnelRemotePort is 0".to_string());
        }
        if self.tunnel_ssh.trim().is_empty() {
            return Err("the remote mode is tunnel, but tunnelSsh is empty".to_string());
        }
        Ok(TunnelConfig {
            host: host.to_string(),
            // A name that is blank is no name: the forward lands on the
            // peer's own loopback.
            destination: self
                .tunnel_destination
                .as_ref()
                .map(|destination| destination.trim().to_string())
                .filter(|destination| !destination.is_empty())
                .unwrap_or_else(|| "127.0.0.1".to_string()),
            ssh: self.tunnel_ssh.clone(),
            resolve_name,
            resolve_command: self.tunnel_resolve_command.clone(),
            // The same for the login name: blank means `~/.ssh/config`'s.
            user: self
                .tunnel_user
                .as_ref()
                .map(|user| user.trim().to_string())
                .filter(|user| !user.is_empty()),
            port: self.tunnel_port,
            // A key path left blank is no key path: writing `-i ""` would
            // make ssh warn about a file called nothing and use no key.
            identity_file: self
                .tunnel_identity_file
                .as_ref()
                .map(|path| path.trim().to_string())
                .filter(|path| !path.is_empty()),
            remote_port: self.tunnel_remote_port,
            remote_socket,
            local_port: self.tunnel_local_port,
            options: self.tunnel_options.clone(),
            probe_timeout_seconds: self.tunnel_probe_timeout_seconds,
            idle_stop_seconds: self.tunnel_idle_stop_seconds,
        })
    }
}

/// Whether `text` is a socket's path on the platform: a `/…` path, or a
/// Windows drive path (`C:\…` or `C:/…`).  Anything else is a name to
/// resolve.
pub(crate) fn looks_like_socket_path(text: &str) -> bool {
    let bytes = text.as_bytes();
    text.starts_with('/')
        || (bytes.len() >= 3
            && bytes[1] == b':'
            && (bytes[2] == b'\\' || bytes[2] == b'/')
            && bytes[0].is_ascii_alphabetic())
}

/// The SSH forward the `tunnel` mode runs, as [`RemoteConfig::tunnel`] read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TunnelConfig {
    /// The machine ssh logs into, as ssh names it.
    pub host: String,
    /// Where the forward lands, read **on `host`**. Loopback by default,
    /// which is where the peer listens; another name serves a peer that is
    /// reachable from `host` but not from here.
    pub destination: String,
    /// The ssh program.
    pub ssh: String,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub identity_file: Option<String>,
    /// The peer's port on `host`.
    pub remote_port: u16,
    /// The peer's Unix socket on `host`, when the URL is a path instead of an
    /// address (`tunnel:/path/to/daemon.sock`): ssh's `-L` forwards the local
    /// loopback port to that socket, and `remote_port` is not used.
    pub remote_socket: Option<String>,
    /// A name (`tunnel:default`) the URL gives instead of a path: ssh runs
    /// `resolve_command` on `host` and its one line of output is the socket
    /// path to forward to.
    pub resolve_name: Option<String>,
    /// The command that turns a name into the socket path on `host`; empty
    /// runs `hanafubuki-agent daemon socket`.
    pub resolve_command: String,
    /// The loopback port to listen on; `0` has one picked.
    pub local_port: u16,
    /// Further ssh arguments.
    pub options: Vec<String>,
    pub probe_timeout_seconds: u64,
    pub idle_stop_seconds: u64,
}

#[cfg(test)]
mod tests;
