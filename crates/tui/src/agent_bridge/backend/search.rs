#[cfg(test)]
use super::Local;
use super::{BackendFuture, Remote};
use hanafubuki_agent_app_server_client::RemoteEvent;
use hanafubuki_agent_app_server_protocol::{
    method::METHOD_MENTION_SEARCH, payload::MentionSearchParams,
};
use hanafubuki_agent_foundation::file_match::FileMatch;
use hanafubuki_agent_session_types::AgentSessionId;
use std::sync::Arc;
use tokio::sync::watch;

pub type FileMatches = Arc<dyn Fn(String, Vec<FileMatch>) + Send + Sync>;

pub trait FileSearchBackend {
    fn search_files(
        &self,
        session: Option<AgentSessionId>,
        key: u64,
        queries: watch::Receiver<String>,
        report: FileMatches,
    ) -> BackendFuture<'_, ()>;
}
#[cfg(test)]
impl FileSearchBackend for Local {
    fn search_files(
        &self,
        session: Option<AgentSessionId>,
        _: u64,
        mut queries: watch::Receiver<String>,
        report: FileMatches,
    ) -> BackendFuture<'_, ()> {
        Box::pin(async move {
            let search = self.agent.start_mention_search(
                session,
                Arc::new(
                    move |snapshot: &hanafubuki_agent::mention_search::FileSearchSnapshot| {
                        report(snapshot.query.clone(), snapshot.matches.clone());
                    },
                ),
            )?;
            loop {
                search.update_query(&queries.borrow_and_update());
                if queries.changed().await.is_err() {
                    return Ok(());
                }
            }
        })
    }
}
impl FileSearchBackend for Remote {
    fn search_files(
        &self,
        session: Option<AgentSessionId>,
        key: u64,
        mut queries: watch::Receiver<String>,
        report: FileMatches,
    ) -> BackendFuture<'_, ()> {
        Box::pin(async move {
            let session_id = session.map(|id| self.peer_of(id)).transpose()?;
            let mut events = self.service.subscribe()?;
            let update = |query: String| async move {
                self.service
                    .request::<_, ()>(
                        METHOD_MENTION_SEARCH,
                        &MentionSearchParams {
                            search_id: key,
                            session_id,
                            query,
                        },
                    )
                    .await
            };
            let first = queries.borrow_and_update().clone();
            update(first).await?;
            loop {
                tokio::select! {
                    changed = queries.changed() => {
                        if changed.is_err() { return update(String::new()).await; }
                        let next = queries.borrow_and_update().clone();
                        update(next).await?;
                    }
                    event = events.recv() => match event {
                        Ok(RemoteEvent::MentionMatches(found)) if found.search_id == key => report(found.query,found.matches),
                        Ok(RemoteEvent::ConnectionLost { .. } | RemoteEvent::ServerShutdown { .. })
                            | Err(tokio::sync::broadcast::error::RecvError::Closed) => return Ok(()),
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                            let next = queries.borrow().clone();
                            update(next).await?;
                        }
                        Ok(_) => {}
                    }
                }
            }
        })
    }
}
