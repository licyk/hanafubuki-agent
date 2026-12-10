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
) -> Result<FsListResult, String> {
    super::decode(service.fs_list(peer, &path.to_string_lossy()).await?)
}

/// The peer's subdirectories of `path`, with no workspace boundary.
pub(super) async fn list_directories(
    service: &RemoteAgentService,
    path: &std::path::Path,
) -> Result<FsListResult, String> {
    super::decode(service.list_directories(&path.to_string_lossy()).await?)
}

pub(super) async fn document_changes(
    service: std::sync::Arc<RemoteAgentService>,
    peer: Option<u64>,
    path: std::path::PathBuf,
    watch_id: String,
) -> Result<tokio::sync::watch::Receiver<()>, String> {
    let mut events = service.subscribe()?;
    service
        .watch(peer, &path.to_string_lossy(), &watch_id)
        .await?;
    let (changed, changes) = tokio::sync::watch::channel(());
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = changed.closed() => {
                    let _ = service.unwatch(&watch_id).await;
                    return;
                }
                event = events.recv() => match event {
                    Ok(hanafubuki_agent_app_server_client::RemoteEvent::FsChanged { watch_id:id,.. }) if id == watch_id => {changed.send_replace(());}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {changed.send_replace(());}
                    Ok(hanafubuki_agent_app_server_client::RemoteEvent::ConnectionLost{..} | hanafubuki_agent_app_server_client::RemoteEvent::ServerShutdown{..})
                        | Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                    Ok(_) => {}
                }
            }
        }
    });
    Ok(changes)
}

use super::super::{BackendFuture, DocumentBackend};
use hanafubuki_agent_session_types::AgentSessionId;
impl DocumentBackend for super::Remote {
    fn document_link(
        &self,
        session: Option<AgentSessionId>,
        document: std::path::PathBuf,
        link: std::path::PathBuf,
    ) -> BackendFuture<'_, std::path::PathBuf> {
        Box::pin(async move {
            self.service
                .request(
                    hanafubuki_agent_app_server_protocol::method::METHOD_FS_DOCUMENT_LINK,
                    &hanafubuki_agent_app_server_protocol::filesystem::DocumentLinkParams {
                        session_id: session.map(|id| self.peer_of(id)).transpose()?,
                        document: document.to_string_lossy().into_owned(),
                        link: link.to_string_lossy().into_owned(),
                    },
                )
                .await
        })
    }
    fn read_document(
        &self,
        session_id: Option<AgentSessionId>,
        path: std::path::PathBuf,
    ) -> BackendFuture<'_, (std::path::PathBuf, Vec<u8>)> {
        let (service, peer) = (
            self.service.clone(),
            session_id.map(|id| self.peer_of(id)).transpose(),
        );
        Box::pin(async move { read(&service, peer?, &path).await })
    }

    fn resolve_directory(
        &self,
        base: Option<String>,
        path: std::path::PathBuf,
    ) -> BackendFuture<'_, String> {
        Box::pin(async move {
            self.service
                .request(
                    hanafubuki_agent_app_server_protocol::method::METHOD_FS_RESOLVE_DIRECTORY,
                    &hanafubuki_agent_app_server_protocol::filesystem::ResolveDirectoryParams {
                        base,
                        path: path.to_string_lossy().into_owned(),
                    },
                )
                .await
        })
    }

    fn list_directory(
        &self,
        session_id: Option<AgentSessionId>,
        path: std::path::PathBuf,
    ) -> BackendFuture<'_, hanafubuki_agent_app_server_protocol::FsListResult> {
        let (service, peer) = (
            self.service.clone(),
            session_id.map(|id| self.peer_of(id)).transpose(),
        );
        Box::pin(async move { list(&service, peer?, &path).await })
    }

    fn list_directories(
        &self,
        path: std::path::PathBuf,
    ) -> BackendFuture<'_, hanafubuki_agent_app_server_protocol::FsListResult> {
        let service = self.service.clone();
        Box::pin(async move { list_directories(&service, &path).await })
    }

    fn document_changes(
        &self,
        session: Option<AgentSessionId>,
        path: std::path::PathBuf,
        watch_id: String,
    ) -> BackendFuture<'_, tokio::sync::watch::Receiver<()>> {
        let service = self.service.clone();
        let peer = session.map(|id| self.peer_of(id)).transpose();
        Box::pin(async move { document_changes(service, peer?, path, watch_id).await })
    }
}
