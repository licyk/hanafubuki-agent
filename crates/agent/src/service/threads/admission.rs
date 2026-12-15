//! Grant checks are repeated by the receiver regardless of what a client
//! displayed to its user. The receiver never takes its identity, target
//! workspace policy or subsequent tool permissions from the remote caller.
use std::time::Duration;

use super::super::AgentApplicationService;
use super::*;
use hanafubuki_agent_app_server_protocol::threads::{
    ThreadCall, ThreadChange, ThreadCommit, ThreadPreview, ThreadReply, ThreadRequest,
};
use hanafubuki_agent_kernel::{AgentThreadOrigin, AgentTurnId};

impl AgentApplicationService {
    pub async fn handle_thread_call(
        &self,
        grant: &ThreadGrant,
        method: &str,
        call: ThreadCall,
        cancel: CancellationToken,
    ) -> std::result::Result<ThreadReply, String> {
        if method != call.request.method() || !grant.rights.allows(method) {
            return Err("Thread operation is not authorized".into());
        }
        self.thread_handshake(grant).await?;
        let sessions = self.thread_sessions().await?;
        let access = ThreadAccess {
            source: AgentSessionId::new(call.source_thread_id),
            node: Some(grant.remote_id.clone()),
            shared: grant.shared.clone(),
            read: grant.rights.read,
            create_workspaces: grant.create_workspaces.clone(),
        };
        sessions
            .accept(grant, access, call.request, cancel)
            .await
            .map_err(|e| e.to_string())
    }
}

impl ThreadSessions {
    async fn accept(
        &self,
        grant: &ThreadGrant,
        access: ThreadAccess,
        request: ThreadRequest,
        cancel: CancellationToken,
    ) -> Result<ThreadReply> {
        match request {
            ThreadRequest::List(query) => {
                check_page(query.page_size)?;
                Ok(ThreadReply::List(self.list(access, query, cancel).await?))
            }
            ThreadRequest::Read(query) => {
                check_page(query.page_size)?;
                Ok(ThreadReply::Read(self.read(access, query, cancel).await?))
            }
            ThreadRequest::Receipt {
                thread_id,
                operation_id,
            } => {
                let service = self.clone();
                let receipt = self
                    .blocking
                    .run("read thread delivery receipt", move || {
                        let observed = service.observe(
                            &access,
                            AgentSessionId::new(thread_id),
                            Some(&operation_id),
                        )?;
                        service
                            .view(&observed, Some(&operation_id))
                            .map(|view| view.receipt)
                    })
                    .await??;
                Ok(ThreadReply::Receipt(receipt.map(|mut receipt| {
                    receipt.turn_id = None;
                    receipt
                })))
            }
            ThreadRequest::Wait {
                targets,
                timeout_ms,
            } => {
                let mut result = self
                    .wait(access, targets, Duration::from_millis(timeout_ms), cancel)
                    .await?;
                for view in &mut result.threads {
                    project(view, grant, false);
                }
                Ok(ThreadReply::Wait(result))
            }
            ThreadRequest::Change { change, commit } => {
                self.receive_change(grant, access, change, commit, cancel)
                    .await
            }
        }
    }

    async fn receive_change(
        &self,
        grant: &ThreadGrant,
        access: ThreadAccess,
        change: ThreadChange,
        commit: Option<ThreadCommit>,
        cancel: CancellationToken,
    ) -> Result<ThreadReply> {
        if let ThreadChange::Send { prompt, .. } | ThreadChange::Create { prompt, .. } = &change {
            if prompt.trim().is_empty() || prompt.len() > 64 * 1024 {
                return Err(failed("Invalid thread prompt"));
            }
        }
        let ThreadPreview {
            title,
            workspaces,
            stamp,
        } = self.preview(&access, &change).await?;
        let canonical = serde_json::to_vec(&(
            self.instance.as_bytes(),
            &grant.node_id,
            &grant.remote_id,
            access.source,
            &change,
            &stamp,
        ))
        .map_err(failed)?;
        let expected = hex::encode(Sha256::digest(canonical));
        let Some(commit) = commit else {
            let metadata = grant.rights.list || grant.rights.read;
            return Ok(ThreadReply::Preview(ThreadPreview {
                title: if metadata { title } else { None },
                workspaces: if metadata || matches!(change, ThreadChange::Create { .. }) {
                    workspaces
                } else {
                    Vec::new()
                },
                stamp: expected,
            }));
        };
        if commit.stamp != expected || commit.operation_id.is_empty() || commit.call_id.is_empty() {
            return Err(failed(
                "The approved thread operation changed. Preview and approve again.",
            ));
        }
        let origin = AgentThreadOrigin {
            node_id: access.node.clone(),
            thread_id: access.source,
            turn_id: AgentTurnId::new(commit.turn_id),
            call_id: commit.call_id,
            operation_id: commit.operation_id,
        };
        let creates = matches!(
            change,
            ThreadChange::Create { .. } | ThreadChange::Fork { .. }
        );
        let mut view = self.apply(access, origin, change, stamp, &cancel).await?;
        project(&mut view, grant, creates);
        Ok(ThreadReply::Changed(view))
    }
}

fn check_page(size: usize) -> Result<()> {
    if (1..=50).contains(&size) {
        Ok(())
    } else {
        Err(failed("Choose 1 to 50 threads per page"))
    }
}

fn project(view: &mut ThreadView, grant: &ThreadGrant, created: bool) {
    if created || (!grant.rights.list && !grant.rights.read) {
        view.title = None;
        view.workspace = None;
        view.updated_at = None;
    }
    if created || !grant.rights.wait {
        view.state = ThreadState::Unknown;
        view.cursor.clear();
        if let Some(receipt) = &mut view.receipt {
            receipt.turn_id = None;
        }
    }
}
