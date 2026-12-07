// Modified from OpenAI Codex (Apache-2.0).

//! What each platform has to supply: a listener, a stream, and the two
//! directory questions that decide whether a rendezvous path is safe to use.
//! The public surface above is the same either way.

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub(crate) use unix::{
    bind_listener, connect_stream, is_stale_socket_path, prepare_private_socket_directory,
    Listener, Stream,
};

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::{
    bind_listener, connect_stream, is_stale_socket_path, prepare_private_socket_directory,
    Listener, Stream,
};
