// Modified from OpenAI Codex (Apache-2.0).

//! The socket a host on this machine reaches, where the platform has one:
//! a path bound by `tokio::net::UnixListener`, made private by mode bits.

use std::io;
use std::io::ErrorKind;
use std::io::Result as IoResult;
use std::os::unix::fs::FileTypeExt;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use tokio::fs;
use tokio::net::UnixListener;
use tokio::net::UnixStream;

/// Owner-only access keeps the control socket directory private while
/// preserving owner traversal and socket path creation.
const SOCKET_DIR_MODE: u32 = 0o700;
const SOCKET_DIR_PERMISSION_BITS: u32 = 0o777;

pub(crate) type Stream = UnixStream;

pub(crate) struct Listener(UnixListener);

pub(crate) async fn prepare_private_socket_directory(socket_dir: &Path) -> IoResult<()> {
    // The caller passes a rendezvous path, not a tree: a nested default under a
    // runtime directory a fresh login has not made yet still has to be usable.
    if let Some(parent) = socket_dir.parent() {
        fs::create_dir_all(parent).await?;
    }
    let mut dir_builder = fs::DirBuilder::new();
    dir_builder.mode(SOCKET_DIR_MODE);
    match dir_builder.create(socket_dir).await {
        Ok(()) => return Ok(()),
        Err(err) if err.kind() == ErrorKind::AlreadyExists => {}
        Err(err) => return Err(err),
    }

    let metadata = fs::symlink_metadata(socket_dir).await?;
    if !metadata.is_dir() {
        return Err(io::Error::new(
            ErrorKind::AlreadyExists,
            format!(
                "socket directory path exists and is not a directory: {}",
                socket_dir.display()
            ),
        ));
    }

    let permissions = metadata.permissions();
    // The SSH-over-UDS control socket is reachable by path, so the
    // rendezvous directory must be owner-traversable while denying
    // group/other access; exact 0700 fixes insecure modes and unusable
    // owner-only modes like 0600.
    if permissions.mode() & SOCKET_DIR_PERMISSION_BITS != SOCKET_DIR_MODE {
        fs::set_permissions(socket_dir, std::fs::Permissions::from_mode(SOCKET_DIR_MODE)).await?;
    }

    Ok(())
}

pub(crate) async fn bind_listener(socket_path: &Path) -> IoResult<Listener> {
    UnixListener::bind(socket_path).map(Listener)
}

impl Listener {
    pub(crate) async fn accept(&mut self) -> IoResult<Stream> {
        self.0.accept().await.map(|(stream, _addr)| stream)
    }
}

pub(crate) async fn connect_stream(socket_path: &Path) -> IoResult<Stream> {
    match UnixStream::connect(socket_path).await {
        Err(err) if err.kind() == ErrorKind::InvalidInput => {
            // The advertised path may exceed sun_path even when its symlink
            // target is a short socket path. Resolve it before retrying.
            UnixStream::connect(fs::canonicalize(socket_path).await?).await
        }
        result => result,
    }
}

pub(crate) async fn is_stale_socket_path(socket_path: &Path) -> IoResult<bool> {
    Ok(fs::symlink_metadata(socket_path)
        .await?
        .file_type()
        .is_socket())
}
