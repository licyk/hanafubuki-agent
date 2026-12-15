//! A Unix domain socket: frames over a stream, as stdio carries them over a
//! pipe. What reaches the server is the same line protocol either way, so
//! the server does not know a socket from a pipe.
//!
//! A socket needs no credential. It is reached by a path only this user can
//! traverse, and creating that directory is what
//! `hanafubuki_agent_local_socket::prepare_private_socket_directory` is for —
//! the access control lives in the file system rather than in a token.

use std::path::PathBuf;
use std::pin::Pin;

use hanafubuki_agent_app_server_protocol::frame::{Frame, LineDecoder};
use hanafubuki_agent_local_socket::UnixListener;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::Carrier;
use hanafubuki_agent_app_server_protocol::method::METHOD_SERVER_SHUTDOWN;

/// A running listener: it accepts connections until the future it returns
/// with is dropped.
pub struct Listening {
    /// Where it listens.
    pub path: PathBuf,
    /// How many connections stand right now: a process that ends itself when
    /// idle asks this, so it has to fall as a connection ends.
    pub standing: Standing,
    accepting: tokio::task::JoinHandle<()>,
    _binding: std::fs::File,
}

/// How many connections stand right now, shared between the listener, which
/// counts them, and whatever asks whether the process is idle.
pub type Standing = std::sync::Arc<std::sync::atomic::AtomicUsize>;

impl Listening {
    /// Stops accepting; a connection already served ends when its client
    /// closes it.
    pub fn stop(self) {
        self.stop_accepting();
    }

    /// Close a dedicated listener and remove only its stale socket while
    /// this process still owns the binding lock.
    pub(crate) async fn close(self) {
        self.accepting.abort();
        let _ = self.accepting.await;
        if hanafubuki_agent_local_socket::is_stale_socket_path(&self.path)
            .await
            .unwrap_or(false)
        {
            let _ = tokio::fs::remove_file(&self.path).await;
        }
    }

    /// Keep the binding lock until the runtime finishes releasing its data directory.
    pub fn stop_accepting(&self) {
        self.accepting.abort();
    }
}

/// Binds `path` and serves every connection with `serve`, each over a carrier
/// of its own. A path left behind by a server that is gone is removed first;
/// one a live server holds is what `bind` refuses, and that refusal is
/// returned rather than worked around.
pub async fn listen<F, Fut>(path: PathBuf, serve: F) -> Result<Listening, String>
where
    F: Fn(Carrier) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = Result<(), String>> + Send + 'static,
{
    if let Some(directory) = path.parent() {
        // The directory is `prepare_private_socket_directory`'s to create, with
        // the ancestors it needs: on Windows its DACL has to be in place at the
        // moment it is created, and one made here first would only inherit its
        // parent's — which `prepare` then refuses, having no way to repair it.
        hanafubuki_agent_local_socket::prepare_private_socket_directory(directory)
            .await
            .map_err(|error| {
                format!(
                    "the directory {} could not be made private: {error}",
                    directory.display()
                )
            })?;
    }
    // Hold the rendezvous across stale-file cleanup and the full listener lifetime.
    let binding = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_added_extension("lock"))
        .map_err(|e| e.to_string())?;
    binding.try_lock().map_err(|e| {
        format!(
            "the socket {} is already reserved or inaccessible: {e}",
            path.display()
        )
    })?;
    if hanafubuki_agent_local_socket::is_stale_socket_path(&path)
        .await
        .unwrap_or(false)
    {
        // The file is a socket, so nothing but a socket can be behind it; a
        // server that is running holds it and the bind below reports that.
        let _ = std::fs::remove_file(&path);
    }
    let mut listener = UnixListener::bind(&path)
        .await
        .map_err(|error| format!("the app-server could not bind {}: {error}", path.display()))?;
    // The directory is what bounds access, but a socket is also a file: its
    // own mode is narrowed to this user so no other account can open it even
    // if the directory is later given a broader mode.
    restrict_to_owner(&path)?;
    let serve = std::sync::Arc::new(serve);
    let standing: Standing = std::sync::Arc::default();
    let counted = standing.clone();
    let listening_at = path.clone();
    let accepting = tokio::spawn(async move {
        loop {
            let stream = match listener.accept().await {
                Ok(stream) => stream,
                Err(error) => {
                    log::warn!(
                        "the app-server stopped accepting on {}: {error}",
                        listening_at.display()
                    );
                    return;
                }
            };
            // The directory bounds who reaches this socket, on Windows
            // through its DACL and on Unix through its mode, so accepting is
            // all a listener owes a peer. A client that found the path
            // implicitly — rather than being given it — is the side that also
            // asks whose process answered, before it sends a frame.
            let serve = serve.clone();
            let counted = counted.clone();
            counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            tokio::spawn(async move {
                if let Err(error) = converse(stream, serve).await {
                    log::warn!("an app-server socket connection ended: {error}");
                }
                // A connection that ends is no longer standing: the idle
                // clock reads this to tell a busy process from a quiet one.
                counted.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
            });
        }
    });
    Ok(Listening {
        path,
        standing,
        accepting,
        _binding: binding,
    })
}

/// Narrows the socket's own mode to this user.
#[cfg(unix)]
fn restrict_to_owner(path: &std::path::Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|error| format!("{} could not be made owner-only: {error}", path.display()))
}

/// Windows bounds a socket through the directory's DACL, which
/// `prepare_private_socket_directory` established.
#[cfg(windows)]
fn restrict_to_owner(_path: &std::path::Path) -> Result<(), String> {
    Ok(())
}

async fn converse<F, Fut>(
    stream: hanafubuki_agent_local_socket::UnixStream,
    serve: std::sync::Arc<F>,
) -> Result<(), String>
where
    F: Fn(Carrier) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = Result<(), String>> + Send + 'static,
{
    let (mut source, mut sink) = tokio::io::split(stream);
    let (inbound_tx, inbound) = tokio::sync::mpsc::unbounded_channel();
    let (outbound, mut outbound_rx) = tokio::sync::mpsc::unbounded_channel::<Frame>();
    let running: Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send>> =
        Box::pin(async move {
            let mut decoder = LineDecoder::new();
            let mut buffer = vec![0u8; 64 * 1024];
            loop {
                tokio::select! {
                    read = source.read(&mut buffer) => {
                        let read = read
                            .map_err(|error| format!("the socket could not be read: {error}"))?;
                        if read == 0 {
                            return Ok(());
                        }
                        let (frames, skipped) = decoder.push(&buffer[..read]);
                        for reason in skipped {
                            log::warn!("the app-server skipped a frame: {reason}");
                        }
                        for frame in frames {
                            if inbound_tx.send(frame).is_err() {
                                return Ok(());
                            }
                        }
                    }
                    Some(frame) = outbound_rx.recv() => {
                        let line = frame
                            .to_line()
                            .map_err(|error| format!("a frame could not be written: {error}"))?;
                        sink.write_all(line.as_bytes())
                            .await
                            .map_err(|error| format!("the socket could not be written: {error}"))?;
                        sink.flush()
                            .await
                            .map_err(|error| format!("the socket could not be flushed: {error}"))?;
                        if frame.method_name() == Some(METHOD_SERVER_SHUTDOWN) {
                            return Ok(());
                        }
                    }
                    else => return Ok(()),
                }
            }
        });
    let carrier = Carrier {
        management: true,
        inbound,
        outbound,
        running,
    };
    serve(carrier).await
}

/// Where a running daemon's socket lives when the caller names nowhere.
pub fn instance_socket_path(instance: &str) -> Result<PathBuf, String> {
    let name = format!("{}.sock", instance.chars().take(20).collect::<String>());
    #[cfg(unix)]
    let directory = hanafubuki_agent_local_socket::shared_daemon_socket_directory()
        .map_err(|e| e.to_string())?;
    #[cfg(windows)]
    let directory = std::env::temp_dir().join("hanafubuki-agent");
    Ok(directory.join(name))
}
