//! Browsing and watching documents on the serving Agent.
use super::BackendFuture;
use hanafubuki_agent_session_types::AgentSessionId;
pub trait DocumentBackend {
    fn document_link(
        &self,
        session: Option<AgentSessionId>,
        document: std::path::PathBuf,
        link: std::path::PathBuf,
    ) -> BackendFuture<'_, std::path::PathBuf>;
    /// One document of it, and one of its directories.
    fn read_document(
        &self,
        session_id: Option<AgentSessionId>,
        path: std::path::PathBuf,
    ) -> BackendFuture<'_, (std::path::PathBuf, Vec<u8>)>;
    fn resolve_directory(
        &self,
        base: Option<String>,
        path: std::path::PathBuf,
    ) -> BackendFuture<'_, String>;

    fn list_directory(
        &self,
        session_id: Option<AgentSessionId>,
        path: std::path::PathBuf,
    ) -> BackendFuture<'_, hanafubuki_agent_app_server_protocol::FsListResult>;

    /// The directories `path` holds, files left out and no workspace
    /// boundary, so `/cd`'s picker can reach any directory a session could
    /// be moved to. [`Self::list_directory`] stays inside the workspace: a
    /// conversation's documents are not the same question as where it could
    /// work.
    fn list_directories(
        &self,
        path: std::path::PathBuf,
    ) -> BackendFuture<'_, hanafubuki_agent_app_server_protocol::FsListResult>;

    /// Follows a document where it lives, under `watch_id`; a change comes
    /// back as the connection's `fs.changed`.
    fn document_changes(
        &self,
        session: Option<AgentSessionId>,
        path: std::path::PathBuf,
        watch_id: String,
    ) -> BackendFuture<'_, tokio::sync::watch::Receiver<()>>;
}

#[cfg(test)]
impl DocumentBackend for super::Local {
    fn document_link(
        &self,
        session: Option<AgentSessionId>,
        document: std::path::PathBuf,
        link: std::path::PathBuf,
    ) -> BackendFuture<'_, std::path::PathBuf> {
        Box::pin(async move { self.agent.resolve_document_link(session, &document, &link) })
    }
    fn read_document(
        &self,
        session_id: Option<AgentSessionId>,
        path: std::path::PathBuf,
    ) -> BackendFuture<'_, (std::path::PathBuf, Vec<u8>)> {
        let document = self.agent.read_workspace_document(
            session_id,
            &path,
            hanafubuki_agent_client_types::MAXIMUM_SOURCE_IMAGE_BYTES,
        );
        Box::pin(async move {
            let document = document?;
            Ok((document.path, document.bytes))
        })
    }

    fn resolve_directory(
        &self,
        base: Option<String>,
        path: std::path::PathBuf,
    ) -> BackendFuture<'_, String> {
        Box::pin(async move {
            self.agent
                .resolve_working_directory(base.as_deref().map(std::path::Path::new), &path)
                .map(|p| p.native_text().to_string())
        })
    }

    fn list_directory(
        &self,
        session_id: Option<AgentSessionId>,
        path: std::path::PathBuf,
    ) -> BackendFuture<'_, hanafubuki_agent_app_server_protocol::FsListResult> {
        let listed = self
            .agent
            .browse_workspace_directory(session_id, &path)
            .map(listing);
        Box::pin(async move { listed })
    }

    fn list_directories(
        &self,
        path: std::path::PathBuf,
    ) -> BackendFuture<'_, hanafubuki_agent_app_server_protocol::FsListResult> {
        let listed = self.agent.list_directories(&path).map(listing);
        Box::pin(async move { listed })
    }

    fn document_changes(
        &self,
        session: Option<AgentSessionId>,
        path: std::path::PathBuf,
        watch_id: String,
    ) -> BackendFuture<'_, tokio::sync::watch::Receiver<()>> {
        let agent = self.agent.clone();
        let _ = watch_id;
        Box::pin(async move {
            let (changed, changes) = tokio::sync::watch::channel(());
            let signal = changed.clone();
            let watch = tokio::task::spawn_blocking(move || {
                agent.watch_workspace_document(session, &path, move || {
                    signal.send_replace(());
                })
            })
            .await
            .map_err(|e| e.to_string())??;
            tokio::spawn(async move {
                changed.closed().await;
                drop(watch)
            });
            Ok(changes)
        })
    }
}
#[cfg(test)]
fn listing(
    list: hanafubuki_agent::AgentDirectoryListing,
) -> hanafubuki_agent_app_server_protocol::FsListResult {
    use hanafubuki_agent_app_server_protocol::{FsEntry, FsListResult};
    FsListResult {
        path: list.path.display().to_string(),
        parent: list.parent.map(|p| p.display().to_string()),
        entries: list
            .entries
            .into_iter()
            .map(|e| FsEntry {
                name: e
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                path: e.path.display().to_string(),
                directory: e.directory,
            })
            .collect(),
    }
}
