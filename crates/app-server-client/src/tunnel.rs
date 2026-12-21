//! The `tunnel` mode's SSH forward: one `ssh -N -L` child per tunnel, started
//! when an endpoint is first needed and kept while a connection uses it.
//!
//! `ssh -N` prints nothing when its forward is up, so the child's output is
//! diagnostics only. What decides the tunnel is usable is a TCP connection on
//! its loopback port: the same path the client's WebSocket dials next, so a
//! port that accepts a probe accepts the connection.

use std::net::Ipv4Addr;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::{Child, Command};
use tokio::time::Instant;

use crate::config::TunnelConfig;

/// How long the probe waits between attempts while the forward comes up.
const PROBE_INTERVAL: Duration = Duration::from_millis(50);
/// How often a running child is checked for an exit.
const MONITOR_INTERVAL: Duration = Duration::from_millis(200);
/// How often an idle tunnel is looked for.
const SWEEP_INTERVAL: Duration = Duration::from_millis(500);

/// Where a tunnel is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TunnelPhase {
    /// No child: never started, stopped, or stopped after being idle.
    Inactive,
    /// A child was spawned and its forward is being probed.
    Starting,
    /// The loopback port accepts connections.
    Active,
    /// The child could not start, exited, or its forward did not come up. The
    /// next attempt starts a new child.
    Failed,
}

/// A tunnel as it is now, for a host that reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TunnelState {
    pub phase: TunnelPhase,
    /// The loopback port the forward listens on, while it is active.
    pub local_port: Option<u16>,
    /// Why the last attempt failed, while the phase is
    /// [`TunnelPhase::Failed`].
    pub failure: Option<String>,
}

struct Inner {
    phase: TunnelPhase,
    local_port: Option<u16>,
    failure: Option<String>,
    child: Option<Child>,
    /// Identifies the child a task watches: a task spawned for a child that
    /// has since been replaced or stopped leaves it alone.
    generation: u64,
    /// How many connections were handed this tunnel's endpoint.
    leases: usize,
    last_used: Instant,
}

/// An SSH forward to the peer's port on the destination, held open while a
/// connection uses it.
pub struct Tunnel {
    config: TunnelConfig,
    inner: Mutex<Inner>,
    /// Serializes starts, so two callers that need the endpoint at once wait
    /// for one child rather than spawning two.
    gate: tokio::sync::Mutex<()>,
    sweeping: AtomicBool,
    stopped: AtomicBool,
}

impl Tunnel {
    pub fn new(config: TunnelConfig) -> Self {
        Self {
            config,
            inner: Mutex::new(Inner {
                phase: TunnelPhase::Inactive,
                local_port: None,
                failure: None,
                child: None,
                generation: 0,
                leases: 0,
                last_used: Instant::now(),
            }),
            gate: tokio::sync::Mutex::new(()),
            sweeping: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
        }
    }

    /// The forward's state as it is now.
    pub fn state(&self) -> TunnelState {
        let inner = self.inner.lock();
        TunnelState {
            phase: inner.phase,
            local_port: inner.local_port,
            failure: inner.failure.clone(),
        }
    }

    /// The loopback port, starting the forward if it is not up. The returned
    /// lease keeps the tunnel from being stopped as idle until it is dropped.
    pub async fn ensure(self: &Arc<Self>) -> Result<TunnelLease, String> {
        let _gate = self.gate.lock().await;
        if let Some(lease) = self.active_lease() {
            return Ok(lease);
        }
        let generation = self.start().await?;
        self.watch(generation);
        self.active_lease()
            .ok_or_else(|| "the ssh forward is gone".into())
    }

    /// Stops the child. A stopped tunnel does not start another: the row it
    /// belongs to is going away.
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        if let Some(mut child) = self.take_child() {
            let _ = child.start_kill();
        }
    }

    /// Spawns the child and probes its forward.
    async fn start(self: &Arc<Self>) -> Result<u64, String> {
        let local_port = match self.config.local_port {
            0 => free_port().await?,
            fixed => fixed,
        };
        let mut config = self.config.clone();
        if let Some(name) = &config.resolve_name {
            config.remote_socket = Some(resolve_socket(name, &config).await?);
        }
        let generation = self.spawn(&config, local_port)?;
        self.sweep_idle();
        match self.probe(generation, local_port).await {
            Ok(()) => {}
            Err(reason) => {
                self.fail(generation, reason.clone());
                return Err(reason);
            }
        }
        {
            let mut inner = self.inner.lock();
            if inner.generation == generation {
                inner.phase = TunnelPhase::Active;
                inner.local_port = Some(local_port);
            }
        }
        Ok(generation)
    }

    /// Runs the ssh child and hands its output to the log.
    fn spawn(self: &Arc<Self>, config: &TunnelConfig, local_port: u16) -> Result<u64, String> {
        let mut command = Command::new(&config.ssh);
        command
            .args(arguments(config, local_port))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                let reason = format!("the ssh forward was not started: {error}");
                let mut inner = self.inner.lock();
                inner.phase = TunnelPhase::Failed;
                inner.failure = Some(reason.clone());
                inner.local_port = None;
                return Err(reason);
            }
        };
        if let Some(stdout) = child.stdout.take() {
            log_lines(stdout, "stdout");
        }
        if let Some(stderr) = child.stderr.take() {
            log_lines(stderr, "stderr");
        }
        let mut inner = self.inner.lock();
        inner.generation += 1;
        inner.child = Some(child);
        inner.phase = TunnelPhase::Starting;
        inner.failure = None;
        inner.local_port = None;
        Ok(inner.generation)
    }

    /// Waits for `127.0.0.1:<local_port>` to accept a connection, and stops
    /// waiting the moment the child is gone: a forward whose ssh died never
    /// comes up.
    async fn probe(&self, generation: u64, local_port: u16) -> Result<(), String> {
        let seconds = self.config.probe_timeout_seconds.max(1);
        let deadline = Instant::now() + Duration::from_secs(seconds);
        loop {
            if self.stopped.load(Ordering::Acquire) {
                return Err("the remote plugin stopped while its tunnel was starting".to_string());
            }
            if let Some(reason) = self.child_gone(generation)? {
                return Err(reason);
            }
            if TcpStream::connect((Ipv4Addr::LOCALHOST, local_port))
                .await
                .is_ok()
            {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "the ssh forward did not accept a connection on 127.0.0.1:{local_port} \
                     within {seconds} s"
                ));
            }
            tokio::time::sleep(PROBE_INTERVAL).await;
        }
    }

    /// Why the child this attempt started is gone, when it is.
    fn child_gone(&self, generation: u64) -> Result<Option<String>, String> {
        let mut inner = self.inner.lock();
        if inner.generation != generation {
            return Err("the ssh forward was replaced".to_string());
        }
        let Some(child) = inner.child.as_mut() else {
            return Err("the ssh forward is gone".to_string());
        };
        exit_reason(child)
    }

    /// Watches the child: an exit after the forward came up is the tunnel's
    /// failure, not something to reconnect to.
    fn watch(self: &Arc<Self>, generation: u64) {
        let tunnel = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(MONITOR_INTERVAL).await;
                let gone = {
                    let mut inner = tunnel.inner.lock();
                    if inner.generation != generation {
                        return;
                    }
                    match inner.child.as_mut() {
                        Some(child) => exit_reason(child),
                        None => return,
                    }
                };
                match gone {
                    Ok(None) => {}
                    Ok(Some(reason)) | Err(reason) => {
                        log::warn!("{reason}");
                        tunnel.fail(generation, reason);
                        return;
                    }
                }
            }
        });
    }

    /// Starts the idle sweep once per tunnel.
    fn sweep_idle(self: &Arc<Self>) {
        if self.sweeping.swap(true, Ordering::AcqRel) {
            return;
        }
        let tunnel = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(SWEEP_INTERVAL).await;
                if tunnel.stopped.load(Ordering::Acquire) {
                    return;
                }
                tunnel.stop_if_idle();
            }
        });
    }

    /// Stops the child once nothing has used it for `idle_stop_seconds`, so a
    /// client that stopped a session does not leave ssh running for good.
    fn stop_if_idle(&self) {
        let idle = self.config.idle_stop_seconds;
        if idle == 0 {
            return;
        }
        let child = {
            let mut inner = self.inner.lock();
            if inner.leases > 0 || !matches!(inner.phase, TunnelPhase::Active) {
                return;
            }
            if inner.last_used.elapsed() < Duration::from_secs(idle) {
                return;
            }
            let child = inner.child.take();
            inner.phase = TunnelPhase::Inactive;
            inner.local_port = None;
            child
        };
        if let Some(mut child) = child {
            log::info!("the ssh forward was idle for {idle} s; stopping it");
            let _ = child.start_kill();
        }
    }

    /// Marks the child this attempt started as failed, unless it has since
    /// been replaced or stopped.
    fn fail(&self, generation: u64, reason: String) {
        let mut inner = self.inner.lock();
        if inner.generation != generation || inner.child.is_none() {
            return;
        }
        // Dropping the child kills it: `kill_on_drop` reaps it.
        inner.child = None;
        inner.phase = TunnelPhase::Failed;
        inner.local_port = None;
        inner.failure = Some(reason);
    }

    fn take_child(&self) -> Option<Child> {
        let mut inner = self.inner.lock();
        inner.phase = TunnelPhase::Inactive;
        inner.local_port = None;
        inner.child.take()
    }

    // Protect the port lookup and lease count together against idle shutdown.
    fn active_lease(self: &Arc<Self>) -> Option<TunnelLease> {
        let mut inner = self.inner.lock();
        let local_port = inner.local_port?;
        inner.leases += 1;
        inner.last_used = Instant::now();
        Some(TunnelLease {
            tunnel: Arc::clone(self),
            local_port,
        })
    }

    fn release(&self) {
        let mut inner = self.inner.lock();
        inner.leases = inner.leases.saturating_sub(1);
        inner.last_used = Instant::now();
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.stop();
    }
}

/// A tunnel endpoint in use: the local port, kept up until this is dropped.
pub struct TunnelLease {
    tunnel: Arc<Tunnel>,
    local_port: u16,
}

impl TunnelLease {
    /// The loopback port the forward listens on.
    pub fn local_port(&self) -> u16 {
        self.local_port
    }
}

impl Drop for TunnelLease {
    fn drop(&mut self) {
        self.tunnel.release();
    }
}

/// The endpoint the client dials through `port`: the path the configured url
/// names, carried over because the transport serves at that path.
pub(crate) fn local_url(url: &str, port: u16) -> String {
    // A URL that is a path (or a name resolved to one) names the peer's
    // socket on the far side; the local end of the forward is the loopback
    // stream, not a WebSocket path.
    let url = url.trim();
    if !url.starts_with("ws://") && !url.starts_with("wss://") {
        return format!("ws://127.0.0.1:{port}/");
    }
    let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    let path = match rest.find('/') {
        Some(index) => &rest[index..],
        None => "",
    };
    format!("ws://127.0.0.1:{port}{path}")
}

/// The ssh arguments the forward is started with: the forward first, then the
/// destination's own details, then the caller's, then the destination.
fn arguments(config: &TunnelConfig, local_port: u16) -> Vec<String> {
    let mut args = vec!["-N".to_string(), "-L".to_string()];
    // A socket on the far side is a path the login session opens there:
    // `-L [bind_address:]port:remote_socket`, with no host part.
    match &config.remote_socket {
        Some(socket) => args.push(format!("127.0.0.1:{local_port}:{socket}")),
        // The forward's destination is read **on the far side**, so it is not
        // `config.host`: that is the machine ssh logs into, and a name like
        // `build-box` does not resolve there. It is the peer as `host` can reach
        // it — its loopback unless the configuration names another.
        None => args.push(format!(
            "127.0.0.1:{local_port}:{}:{}",
            bracket(&config.destination),
            config.remote_port
        )),
    }
    args.extend(destination_args(config));
    args.push(config.host.clone());
    args
}

/// The ssh arguments that reach `config.host`: the port, login name, key,
/// the options this module always passes and the caller's own.
fn destination_args(config: &TunnelConfig) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(port) = config.port {
        args.push("-p".to_string());
        args.push(port.to_string());
    }
    if let Some(user) = &config.user {
        args.push("-l".to_string());
        args.push(user.clone());
    }
    if let Some(identity) = &config.identity_file {
        args.push("-i".to_string());
        args.push(expand_home(identity));
    }
    // BatchMode keeps ssh from asking for a passphrase on a terminal this
    // process does not have, and ExitOnForwardFailure makes a refused forward
    // an exit rather than a child that runs without one.
    for option in ["BatchMode=yes", "ExitOnForwardFailure=yes"] {
        args.push("-o".to_string());
        args.push(option.to_string());
    }
    args.extend(config.options.iter().cloned());
    args
}

/// Turns a name (`tunnel:default`) into the socket path on `config.host`:
/// ssh runs the resolve command there and its one line of output is the
/// path.
async fn resolve_socket(name: &str, config: &TunnelConfig) -> Result<String, String> {
    let command = match config.resolve_command.trim() {
        "" => DEFAULT_RESOLVE_COMMAND,
        configured => configured,
    };
    let mut args = destination_args(config);
    args.push(config.host.clone());
    args.push(command.to_string());
    let output = Command::new(&config.ssh)
        .args(&args)
        .stdin(Stdio::null())
        .output()
        .await
        .map_err(|error| {
            format!(
                "the socket path could not be resolved on {}: {error}",
                config.host
            )
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "resolving `{name}` on {} failed ({}): {}",
            config.host,
            output.status,
            stderr.trim()
        ));
    }
    let path = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .to_string();
    if !crate::config::looks_like_socket_path(&path) {
        return Err(format!(
            "resolving `{name}` on {} printed no socket path: {path:?}",
            config.host
        ));
    }
    Ok(path)
}

/// What a name resolves with when `tunnelResolveCommand` is empty: the
/// Agent on `config.host`'s `PATH`, asked for its daemon's socket.
const DEFAULT_RESOLVE_COMMAND: &str = "hanafubuki-agent daemon socket";

/// An IPv6 destination, which `-L` takes only in brackets.
fn bracket(host: &str) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_string()
    }
}

/// `~/…` as ssh reads it in a configuration file, so a key file can be
/// written the way a person writes it.
fn expand_home(path: &str) -> String {
    let rest = match path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        Some(rest) => rest,
        None => return path.to_string(),
    };
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    match home {
        Some(home) => std::path::Path::new(&home)
            .join(rest)
            .to_string_lossy()
            .into_owned(),
        None => path.to_string(),
    }
}

/// A loopback port nothing holds: bound to learn it, then released for ssh.
async fn free_port() -> Result<u16, String> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(|error| format!("a loopback port could not be picked: {error}"))?;
    let port = listener
        .local_addr()
        .map_err(|error| format!("the picked port could not be read: {error}"))?
        .port();
    drop(listener);
    Ok(port)
}

/// Why `child` is no longer running, or none while it is.
fn exit_reason(child: &mut Child) -> Result<Option<String>, String> {
    match child.try_wait() {
        Ok(None) => Ok(None),
        Ok(Some(status)) => Ok(Some(format!("the ssh forward exited: {status}"))),
        Err(error) => Err(format!("the ssh forward could not be waited for: {error}")),
    }
}

/// Writes the child's output to the log, a line at a time. It is diagnostics
/// only: `ssh -N` says nothing a decision could rest on.
fn log_lines(stream: impl AsyncRead + Unpin + Send + 'static, label: &'static str) {
    tokio::spawn(async move {
        let mut lines = BufReader::new(stream).lines();
        loop {
            match lines.next_line().await {
                Ok(Some(line)) => log::info!("remote tunnel {label}: {line}"),
                Ok(None) | Err(_) => return,
            }
        }
    });
}

#[cfg(test)]
mod tests;
