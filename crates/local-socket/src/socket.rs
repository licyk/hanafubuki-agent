// Modified from OpenAI Codex (Apache-2.0).

//! The socket itself: a listener a host on this machine connects to, the
//! stream that comes out of it, and the two directory questions — is this
//! rendezvous directory private, is this path a stale socket — that decide
//! whether binding there is safe.

use std::io::Result as IoResult;
use std::path::Path;
use std::pin::Pin;
use std::task::Context;
use std::task::Poll;

use tokio::io::AsyncRead;
use tokio::io::AsyncWrite;
use tokio::io::ReadBuf;

#[cfg(windows)]
pub use crate::windows_socket_validation::validate_private_socket_path;

/// Creates `socket_dir` if needed and restricts it to the current user as
/// supported by the platform (0700 on Unix, a protected user-only DACL on Windows).
/// Windows rejects existing directories unless they already have that owner and DACL;
/// changing permissions cannot revoke access held through preexisting handles.
pub async fn prepare_private_socket_directory(socket_dir: impl AsRef<Path>) -> IoResult<()> {
    crate::platform::prepare_private_socket_directory(socket_dir.as_ref()).await
}

/// Returns whether `socket_path` points at a stale Unix socket rendezvous path.
///
/// On Unix this checks the file type. On Windows, `uds_windows` represents the
/// rendezvous as a regular path, so existence is the only useful stale-path
/// signal available.
pub async fn is_stale_socket_path(socket_path: impl AsRef<Path>) -> IoResult<bool> {
    crate::platform::is_stale_socket_path(socket_path.as_ref()).await
}

/// Async Unix domain socket listener.
pub struct UnixListener {
    inner: crate::platform::Listener,
}

impl UnixListener {
    /// Binds a new listener at `socket_path`.
    pub async fn bind(socket_path: impl AsRef<Path>) -> IoResult<Self> {
        crate::platform::bind_listener(socket_path.as_ref())
            .await
            .map(|inner| Self { inner })
    }

    /// Accepts the next incoming stream.
    pub async fn accept(&mut self) -> IoResult<UnixStream> {
        self.inner.accept().await.map(|inner| UnixStream { inner })
    }
}

/// Async Unix domain socket stream.
pub struct UnixStream {
    inner: crate::platform::Stream,
}

impl UnixStream {
    /// The peer process reported by the kernel for this connected socket.
    pub fn peer_pid(&self) -> IoResult<u32> {
        #[cfg(windows)]
        {
            self.inner.peer_pid()
        }
        #[cfg(unix)]
        {
            self.inner
                .peer_cred()?
                .pid()
                .and_then(|pid| u32::try_from(pid).ok())
                .ok_or_else(|| std::io::Error::other("socket peer PID unavailable"))
        }
    }

    /// Requires the Windows peer to belong to the current user, with neither
    /// process elevated. Call before sending any application data.
    #[cfg(windows)]
    pub fn ensure_non_elevated_peer(&self) -> IoResult<()> {
        self.inner.ensure_non_elevated_peer()
    }

    /// Connects to an implicitly discovered daemon owned by this user.
    pub async fn connect_private(path: &Path) -> IoResult<Self> {
        #[cfg(windows)]
        {
            let (path, _guard) = validate_private_socket_path(path)?;
            let stream = Self::connect(path).await?;
            stream.ensure_non_elevated_peer()?;
            Ok(stream)
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let parent = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
            let metadata = tokio::fs::symlink_metadata(parent).await?;
            if !metadata.is_dir()
                || metadata.mode() & 0o077 != 0
                || metadata.uid() != unsafe { libc::geteuid() }
            {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "daemon socket directory is not private to this user",
                ));
            }
            Self::connect(path).await
        }
    }

    /// Connects to `socket_path`.
    pub async fn connect(socket_path: impl AsRef<Path>) -> IoResult<Self> {
        crate::platform::connect_stream(socket_path.as_ref())
            .await
            .map(|inner| Self { inner })
    }
}

impl AsyncRead for UnixStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<IoResult<()>> {
        Pin::new(&mut self.get_mut().inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for UnixStream {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<IoResult<usize>> {
        Pin::new(&mut self.get_mut().inner).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<IoResult<()>> {
        Pin::new(&mut self.get_mut().inner).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<IoResult<()>> {
        Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
    }
}
