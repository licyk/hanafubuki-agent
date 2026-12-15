use super::*;
use futures_util::stream::{FuturesUnordered, StreamExt};
use hanafubuki_agent_app_server_protocol::threads::{ThreadState, ThreadWait};

impl Handler {
    pub(super) async fn query(&self, call: ToolInvocation) -> Result<ToolResult, AgentToolError> {
        if call.cancellation.is_cancelled() {
            return Err(AgentToolError::Cancelled);
        }
        let args = object_arguments(&call.arguments)?;
        let route = self.route(args)?;
        let access = if self.tool == ThreadTool::Read && route.is_none() {
            ThreadAccess::local(call.context.session_id)
        } else {
            self.sessions.local(call.context.session_id).await?
        };
        let page_size = optional_u64(args, "pageSize", 1, 50)?.unwrap_or(20) as usize;
        let cursor = optional_bounded_string(args, "cursor", 4096)?;
        match self.tool {
            ThreadTool::Read => {
                let query = ThreadReadQuery {
                    thread_id: required_u64(args, "threadId", 1, u64::MAX)?,
                    page_size,
                    cursor,
                    through_revision: optional_u64(args, "throughRevision", 0, u64::MAX)?,
                };
                if let Some(peer) = route {
                    let ThreadReply::Read(page) = self
                        .remote(&peer, &call, ThreadRequest::Read(query))
                        .await?
                    else {
                        return Err(failed("Expected a thread page"));
                    };
                    return output(page);
                }
                output(self.sessions.read(access, query, call.cancellation).await?)
            }
            ThreadTool::List | ThreadTool::Archived => {
                let query = ThreadListQuery {
                    archived: self.tool == ThreadTool::Archived,
                    page_size,
                    cursor,
                    search: optional_bounded_string(args, "search", 4096)?,
                    cwd: optional_bounded_string(args, "cwd", 4096)?,
                };
                if let Some(peer) = route {
                    let ThreadReply::List(page) = self
                        .remote(&peer, &call, ThreadRequest::List(query))
                        .await?
                    else {
                        return Err(failed("Expected a thread list"));
                    };
                    return output(page);
                }
                let peers = if self.sessions.options.borrow().peer_tools {
                    let runtime = self.sessions.runtime();
                    runtime.routes().into_iter().map(|route|{
                        let state=match runtime.last_peer_status(&route.peer){
                            Some(Ok(_))=>"verified",
                            Some(Err(_))=>"unavailable",
                            None=>"untested",
                        };
                        json!({"peer":route.peer,"nodeId":route.node_id,"permissions":route.permissions,"lastConnection":state})
                    }).collect::<Vec<_>>()
                } else {
                    Vec::new()
                };
                if self.tool == ThreadTool::List
                    && !peers.is_empty()
                    && !self.tool.available(&self.sessions.options.borrow())
                {
                    return output(json!({"peers":peers}));
                }
                self.require_local()?;
                let page = self.sessions.list(access, query, call.cancellation).await?;
                if peers.is_empty() {
                    output(page)
                } else {
                    output(
                        json!({"peers":peers,"threads":page.threads,"nextCursor":page.next_cursor}),
                    )
                }
            }
            ThreadTool::Wait => {
                let requests = args
                    .get("threads")
                    .and_then(Value::as_array)
                    .filter(|items| !items.is_empty())
                    .ok_or_else(|| failed("Select at least one thread"))?;
                let mut groups: Vec<Group> = Vec::new();
                for request in requests {
                    let fields = object_arguments(request)?;
                    let peer = self.route(fields)?.or_else(|| route.clone());
                    if peer.is_none() {
                        self.require_local()?;
                    }
                    let target = WaitTarget {
                        thread_id: required_u64(fields, "threadId", 1, u64::MAX)?,
                        operation_id: optional_bounded_string(fields, "operationId", 4096)?,
                        after_cursor: optional_bounded_string(fields, "afterCursor", 4096)?,
                    };
                    if let Some(group) = groups.iter_mut().find(|group| group.peer == peer) {
                        group.targets.push(target);
                    } else {
                        groups.push(Group {
                            peer,
                            targets: vec![target],
                        });
                    }
                }
                let timeout = optional_u64(args, "timeoutMs", 0, u64::MAX)?.unwrap_or(30_000);
                let mut settings = self.sessions.options.subscribe();
                tokio::select! {
                    result=self.wait_all(&call,&access,&groups,timeout)=>output(result?),
                    _=settings.changed()=>Err(failed("Thread settings changed. Check the current permissions.")),
                }
            }
            _ => Err(failed("Use the approved thread action")),
        }
    }

    async fn wait_all(
        &self,
        call: &ToolInvocation,
        access: &ThreadAccess,
        groups: &[Group],
        timeout: u64,
    ) -> Result<ThreadWait, AgentToolError> {
        let mut waits = groups
            .iter()
            .enumerate()
            .map(|(index, group)| async move {
                (index, self.wait_group(call, access, group, timeout).await)
            })
            .collect::<FuturesUnordered<_>>();
        let Some((first, result)) = waits.next().await else {
            return Err(failed("Select at least one thread"));
        };
        drop(waits);
        let mut result = result?;
        // One change ends the wait on every other node. Take fresh snapshots
        // there so a quiet peer cannot stall the whole batch.
        let mut snapshots = groups
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != first)
            .map(|(_, group)| self.wait_group(call, access, group, 0))
            .collect::<FuturesUnordered<_>>();
        while let Some(other) = snapshots.next().await {
            result.threads.extend(other?.threads);
        }
        Ok(result)
    }

    async fn wait_group(
        &self,
        call: &ToolInvocation,
        access: &ThreadAccess,
        group: &Group,
        timeout: u64,
    ) -> Result<ThreadWait, AgentToolError> {
        let Some(peer) = &group.peer else {
            return self
                .sessions
                .wait(
                    access.clone(),
                    group.targets.clone(),
                    Duration::from_millis(timeout),
                    call.cancellation.clone(),
                )
                .await;
        };
        match self
            .sessions
            .peer_wait(
                access.source,
                peer,
                &group.targets,
                timeout,
                &call.cancellation,
            )
            .await
        {
            Ok(wait) => Ok(wait),
            Err(AgentToolError::Cancelled) => Err(AgentToolError::Cancelled),
            Err(error) => {
                let threads = group
                    .targets
                    .iter()
                    .map(|target| {
                        let mut view = peer.status(target.thread_id, ThreadState::Offline, None);
                        view.delivery_error = Some(error.to_string());
                        view
                    })
                    .collect();
                Ok(ThreadWait {
                    threads,
                    timed_out: false,
                })
            }
        }
    }
}

struct Group {
    peer: Option<ThreadRoute>,
    targets: Vec<WaitTarget>,
}
