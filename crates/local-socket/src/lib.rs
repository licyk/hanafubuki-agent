// Modified from OpenAI Codex (Apache-2.0).

//! A Unix domain socket, on every platform: the rendezvous a host on this
//! machine reaches the Agent by, rather than a port.
//!
//! The surface is the same everywhere — bind a listener, connect a stream,
//! and two questions about the directory the path lives in. What differs is
//! underneath: Unix uses `tokio::net` and mode bits, Windows goes through
//! `uds_windows` and restricts access with a DACL.
//!
//! Two properties are load-bearing and are checked here rather than left to
//! a caller. A rendezvous directory must be one only this user can reach
//! ([`prepare_private_socket_directory`]), and on Windows the peer must be
//! the same user and no more privileged ([`UnixStream::ensure_non_elevated_peer`]).
//! A listener does not ask the second: its directory already bounds who
//! reaches it, so the peer check is the client's, for a path it found itself
//! rather than one it was given.

#[cfg(unix)]
mod daemon_directory;
#[cfg(unix)]
pub use daemon_directory::{
    prepare_shared_daemon_socket_directory, shared_daemon_socket_directory,
};

mod platform;
mod socket;

#[cfg(windows)]
pub use socket::validate_private_socket_path;
pub use socket::{
    is_stale_socket_path, prepare_private_socket_directory, UnixListener, UnixStream,
};

#[cfg(test)]
mod tests;

#[cfg(windows)]
mod windows_peer;
#[cfg(windows)]
pub use windows_peer::ensure_daemon_launcher;
#[cfg(windows)]
mod windows_security;
#[cfg(windows)]
mod windows_socket_validation;
