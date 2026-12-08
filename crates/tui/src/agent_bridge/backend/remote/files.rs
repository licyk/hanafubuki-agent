//! The peer's file system, as the interface reads it: the roots of the
//! workspace a session runs in, one document of it, and one directory. A
//! remote session's files are the peer's, so every answer comes from there
//! and its paths are the peer's paths.

use hanafubuki_agent_app_server_protocol::{FsListResult, FsReadResult, FsRootsResult};

use super::RemoteAgentService;

/// The roots, the primary one first.
pub(super) async fn roots(
    service: &RemoteAgentService,
    peer: Option<u64>,
) -> Result<Vec<std::path::PathBuf>, String> {
    let answer = service.fs_roots(peer).await?;
    let roots: FsRootsResult = super::decode(answer)?;
    Ok(roots
        .roots
        .into_iter()
        .map(std::path::PathBuf::from)
        .collect())
}

/// One document: the path the peer resolved it to, and its bytes.
pub(super) async fn read(
    service: &RemoteAgentService,
    peer: Option<u64>,
    path: &std::path::Path,
) -> Result<(std::path::PathBuf, Vec<u8>), String> {
    let answer = service.fs_read(peer, &path.to_string_lossy(), None).await?;
    let read: FsReadResult = super::decode(answer)?;
    let bytes = base64::Engine::decode(
        &base64::engine::general_purpose::STANDARD,
        read.bytes_base64,
    )
    .map_err(|error| format!("the document did not decode: {error}"))?;
    Ok((std::path::PathBuf::from(read.path), bytes))
}

/// One directory: each entry's path and whether it is a directory.
pub(super) async fn list(
    service: &RemoteAgentService,
    peer: Option<u64>,
    path: &std::path::Path,
) -> Result<Vec<(std::path::PathBuf, bool)>, String> {
    let answer = service.fs_list(peer, &path.to_string_lossy()).await?;
    let listed: FsListResult = super::decode(answer)?;
    Ok(listed
        .entries
        .into_iter()
        .map(|entry| (std::path::PathBuf::from(entry.path), entry.directory))
        .collect())
}

/// The peer's subdirectories of `path`, with no workspace boundary.
pub(super) async fn list_directories(
    service: &RemoteAgentService,
    path: &std::path::Path,
) -> Result<Vec<std::path::PathBuf>, String> {
    let answer = service.list_directories(&path.to_string_lossy()).await?;
    let listed: FsListResult = super::decode(answer)?;
    Ok(listed
        .entries
        .into_iter()
        .filter(|entry| entry.directory)
        .map(|entry| std::path::PathBuf::from(entry.path))
        .collect())
}
