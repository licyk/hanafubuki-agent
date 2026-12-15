//! Explicit read-only lookups from a trusted host. A recorded target is
//! resolved by stable identity even when an alias changes owners.
use super::super::AgentApplicationService;
use super::*;
use hanafubuki_agent_app_server_protocol::threads::{
    ThreadCall, ThreadList, ThreadListQuery, ThreadProgressParams, ThreadReply, ThreadRequest,
    ThreadSearchParams, WaitTarget,
};

impl AgentApplicationService {
    pub async fn inspect_thread(
        &self,
        params: ThreadProgressParams,
    ) -> std::result::Result<ThreadView, String> {
        let source = AgentSessionId::new(params.source_thread_id);
        let Some(node) = params.target.node_id else {
            return self
                .thread_progress(
                    source,
                    AgentSessionId::new(params.target.thread_id),
                    params.operation_id,
                )
                .await;
        };
        let sessions = self.thread_sessions().await?;
        sessions.local(source).await.map_err(|e| e.to_string())?;
        let route = sessions.enabled_peer(|r| r.node_id == node)?;
        if !route.permissions.wait && !(route.permissions.send && params.operation_id.is_some()) {
            return Err("This peer has not granted progress access. Review outgoing wait permissions and the receiving grant.".into());
        }
        let target = WaitTarget {
            thread_id: params.target.thread_id,
            operation_id: params.operation_id,
            after_cursor: None,
        };
        let targets = [target];
        let cancel = CancellationToken::default();
        let result = sessions.peer_wait(source, &route, &targets, 0, &cancel);
        sessions
            .while_enabled(result)
            .await?
            .threads
            .pop()
            .ok_or_else(|| "No thread result".into())
    }

    /// Search only an explicitly named peer. The ordinary local task picker
    /// never broadcasts its search text to configured addresses.
    pub async fn search_peer_threads(
        &self,
        params: ThreadSearchParams,
    ) -> std::result::Result<ThreadList, String> {
        let sessions = self.thread_sessions().await?;
        sessions
            .local(AgentSessionId::new(params.source_thread_id))
            .await
            .map_err(|e| e.to_string())?;
        let route = sessions.enabled_peer(|r| r.peer == params.peer)?;
        let call = ThreadCall {
            source_thread_id: params.source_thread_id,
            request: ThreadRequest::List(ThreadListQuery {
                page_size: 50,
                search: (!params.search.is_empty()).then_some(params.search),
                ..Default::default()
            }),
        };
        let cancel = CancellationToken::default();
        match sessions
            .while_enabled(sessions.exchange(&route, call, &cancel))
            .await?
        {
            ThreadReply::List(threads) => Ok(threads),
            _ => Err("Expected a thread list".into()),
        }
    }
}

impl ThreadSessions {
    fn enabled_peer(
        &self,
        matches: impl FnMut(&ThreadRoute) -> bool,
    ) -> std::result::Result<ThreadRoute, String> {
        if !self.options.borrow().peer_tools {
            return Err("Paired thread tools are disabled.".into());
        }
        self.runtime()
            .routes()
            .into_iter()
            .find(matches)
            .ok_or_else(|| "No active outbound pairing for this node. Check Thread peers.".into())
    }

    async fn while_enabled<T>(
        &self,
        request: impl std::future::Future<Output = Result<T>>,
    ) -> std::result::Result<T, String> {
        let mut options = self.options.subscribe();
        if !options.borrow().peer_tools {
            return Err("Paired thread tools are disabled.".into());
        }
        tokio::select! {
            value=request=>value.map_err(|e|e.to_string()),
            _=options.changed()=>Err("Thread settings changed. Check the current permissions.".into()),
        }
    }
}
