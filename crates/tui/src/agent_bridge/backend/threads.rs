//! A preview is a read-only query on the current authenticated controller.
//! Peer-local session numbers stay scoped to the selected node.
#[cfg(test)]
use super::Local;
use super::{BackendFuture, Remote};
use hanafubuki_agent_app_server_protocol::{
    method,
    threads::{ThreadList, ThreadProgressParams, ThreadSearchParams, ThreadView},
};

pub trait ThreadBackend {
    fn inspect_thread(&self, params: ThreadProgressParams) -> BackendFuture<'_, ThreadView>;
    fn search_peer_threads(&self, params: ThreadSearchParams) -> BackendFuture<'_, ThreadList>;
}

#[cfg(test)]
impl ThreadBackend for Local {
    fn inspect_thread(&self, params: ThreadProgressParams) -> BackendFuture<'_, ThreadView> {
        Box::pin(async move { self.agent.inspect_thread(params).await })
    }

    fn search_peer_threads(&self, params: ThreadSearchParams) -> BackendFuture<'_, ThreadList> {
        Box::pin(async move { self.agent.search_peer_threads(params).await })
    }
}

impl ThreadBackend for Remote {
    fn inspect_thread(&self, params: ThreadProgressParams) -> BackendFuture<'_, ThreadView> {
        Box::pin(async move {
            self.service
                .request(method::METHOD_SESSION_THREAD_PROGRESS, &params)
                .await
        })
    }

    fn search_peer_threads(&self, params: ThreadSearchParams) -> BackendFuture<'_, ThreadList> {
        Box::pin(async move {
            self.service
                .request(method::METHOD_SESSION_THREAD_SEARCH, &params)
                .await
        })
    }
}
