//! Built-in task references and approved inter-session collaboration.
mod approval;
mod options;
mod schema;
#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::time::Duration;

use hanafubuki_agent_app_server_protocol::threads::{
    ThreadChange, ThreadListQuery, ThreadPreview, ThreadReadQuery, WaitTarget,
};
use hanafubuki_agent_approval::{ApprovalAction, AuthorizedAction, PermissionRequirement};
use hanafubuki_agent_contracts::tools::arguments::{
    optional_bounded_string, optional_u64, required_bool, required_text, required_u64,
};
use hanafubuki_agent_contracts::{
    object_arguments, verify_tool_approval, AgentActivityAction, AgentMemoryContextEffect,
    AgentToolError, AgentToolHandler, AgentToolPresenter, ApprovalRuleRegistry, Register,
    ToolAvailability, ToolDescriptor, ToolEffect, ToolFuture, ToolInvocation, ToolPlanContext,
    ToolPresenterRegistry, ToolRegistry, ToolResult,
};
use hanafubuki_agent_tool_contracts::{ToolExecutionClass, ToolExposure, ToolName};
use kardia_core::{Context, Inject, PluginDef, Service};
use serde_json::{json, Value};

use crate::service::threads::{ThreadAccess, ThreadSessions};
pub(crate) use options::threads_schema;
use options::{LocalMode, ThreadOptions};
use schema::ThreadTool;

pub(crate) fn threads_plugin(sessions: ThreadSessions) -> PluginDef {
    PluginDef::typed(move |ctx: Context, options: Arc<ThreadOptions>| {
        let sessions = sessions.clone();
        async move {
            let options = tokio::sync::watch::channel(*options).0;
            let updates = options.clone();
            ctx.on_update(move |value: &ThreadOptions| {
                updates.send_replace(*value);
                true
            })?;
            let tools = ctx.get::<ToolRegistry>()?;
            for tool in ThreadTool::ALL {
                tools.register(Arc::new(Handler {
                    tool,
                    sessions: sessions.clone(),
                    options: options.clone(),
                    descriptor: tool.descriptor()?,
                }))?;
            }
            ctx.get::<ApprovalRuleRegistry>()?
                .register(Arc::new(approval::RequireConsent))?;
            ctx.get::<ToolPresenterRegistry>()?
                .register(Arc::new(ThreadPresenter))?;
            ctx.provide_arc_as("threads", Arc::new(sessions))?;
            Ok(())
        }
    })
    .name("threads")
    .provides(["threads"])
    .inject(
        Inject::new()
            .with(ToolRegistry::NAME)
            .with(ToolPresenterRegistry::NAME)
            .with(ApprovalRuleRegistry::NAME),
    )
}

struct Handler {
    tool: ThreadTool,
    sessions: ThreadSessions,
    options: tokio::sync::watch::Sender<ThreadOptions>,
    descriptor: ToolDescriptor,
}

struct ThreadPresenter;

impl AgentToolPresenter for ThreadPresenter {
    fn tools(&self) -> &[&'static str] {
        &[
            "read_thread",
            "list_threads",
            "list_archived_threads",
            "send_message_to_thread",
            "wait_threads",
            "create_thread",
            "fork_thread",
            "set_thread_title",
            "set_thread_archived",
        ]
    }

    fn subject(&self, _: &str, arguments: &Value) -> Option<String> {
        Some(format!("session {}", arguments.get("threadId")?.as_u64()?))
    }
}

fn failed(error: impl ToString) -> AgentToolError {
    AgentToolError::Failed(error.to_string())
}

impl AgentToolHandler for Handler {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn availability(&self, _: &ToolPlanContext) -> ToolAvailability {
        if self.tool.available(&self.options.borrow()) {
            ToolAvailability::Function
        } else {
            ToolAvailability::Omitted
        }
    }

    fn permission<'a>(
        &'a self,
        call: &'a ToolInvocation,
    ) -> ToolFuture<'a, Result<PermissionRequirement<ApprovalAction>, AgentToolError>> {
        Box::pin(async move {
            if self.tool.mutation() {
                let (_, _, action) = self.prepare(call).await?;
                Ok(PermissionRequirement::ReviewRequired(action))
            } else {
                Ok(PermissionRequirement::NotRequired)
            }
        })
    }

    fn invoke(
        &self,
        call: ToolInvocation,
        approval: Option<AuthorizedAction>,
    ) -> ToolFuture<'_, Result<ToolResult, AgentToolError>> {
        Box::pin(async move {
            if self.tool.mutation() {
                let (change, preview, expected) = self.prepare(&call).await?;
                verify_tool_approval(Some(&expected), approval.as_ref()).map_err(failed)?;
                self.check(&call)?;
                let origin = approval::origin(&call.context)?;
                let access = ThreadAccess::local(origin.thread_id);
                return output(
                    self.sessions
                        .apply(access, origin, change, preview.stamp, &call.cancellation)
                        .await?,
                );
            }
            verify_tool_approval(None, approval.as_ref()).map_err(failed)?;
            self.query(call).await
        })
    }
}

impl Handler {
    fn check(&self, call: &ToolInvocation) -> Result<(), AgentToolError> {
        if call.cancellation.is_cancelled() {
            return Err(AgentToolError::Cancelled);
        }
        if !self.tool.available(&self.options.borrow()) {
            return Err(failed("Thread operation disabled in plugin settings"));
        }
        Ok(())
    }

    async fn prepare(
        &self,
        call: &ToolInvocation,
    ) -> Result<(ThreadChange, ThreadPreview, ApprovalAction), AgentToolError> {
        self.check(call)?;
        let change = self.tool.change(&call.arguments)?;
        let access = self.sessions.local(call.context.session_id).await?;
        let preview = self.sessions.preview(&access, &change).await?;
        let action = approval::action(&approval::origin(&call.context)?, &change, &preview)?;
        Ok((change, preview, action))
    }

    async fn query(&self, call: ToolInvocation) -> Result<ToolResult, AgentToolError> {
        self.check(&call)?;
        let args = object_arguments(&call.arguments)?;
        let access = if self.tool == ThreadTool::Read {
            ThreadAccess::local(call.context.session_id)
        } else {
            self.sessions.local(call.context.session_id).await?
        };
        let page_size = optional_u64(args, "pageSize", 1, 50)?.unwrap_or(20) as usize;
        let cursor = optional_bounded_string(args, "cursor", 4096)?;
        match self.tool {
            ThreadTool::Read => output(
                self.sessions
                    .read(
                        access,
                        ThreadReadQuery {
                            thread_id: required_u64(args, "threadId", 1, u64::MAX)?,
                            page_size,
                            cursor,
                            through_revision: optional_u64(args, "throughRevision", 0, u64::MAX)?,
                        },
                        call.cancellation,
                    )
                    .await?,
            ),
            ThreadTool::List | ThreadTool::Archived => output(
                self.sessions
                    .list(
                        access,
                        ThreadListQuery {
                            archived: self.tool == ThreadTool::Archived,
                            page_size,
                            cursor,
                            search: optional_bounded_string(args, "search", 4096)?,
                            cwd: optional_bounded_string(args, "cwd", 4096)?,
                        },
                        call.cancellation,
                    )
                    .await?,
            ),
            ThreadTool::Wait => {
                let mut options = self.options.subscribe();
                let requests = args
                    .get("threads")
                    .and_then(Value::as_array)
                    .filter(|targets| !targets.is_empty())
                    .ok_or_else(|| failed("Select at least one thread"))?;
                let targets = requests
                    .iter()
                    .map(|target| {
                        let args = object_arguments(target)?;
                        Ok(WaitTarget {
                            thread_id: required_u64(args, "threadId", 1, u64::MAX)?,
                            operation_id: optional_bounded_string(args, "operationId", 4096)?,
                            after_cursor: optional_bounded_string(args, "afterCursor", 4096)?,
                        })
                    })
                    .collect::<Result<Vec<_>, AgentToolError>>()?;
                let timeout = Duration::from_millis(
                    optional_u64(args, "timeoutMs", 0, u64::MAX)?.unwrap_or(30_000),
                );
                tokio::select! {
                    result=self.sessions.wait(access,targets,timeout,call.cancellation)=>output(result?),
                    _=options.changed()=>Err(failed("Thread settings changed. Check the current permissions.")),
                }
            }
            _ => Err(failed("Use the approved thread action")),
        }
    }
}

fn output(value: impl serde::Serialize) -> Result<ToolResult, AgentToolError> {
    serde_json::to_value(value)
        .map(ToolResult::success)
        .map_err(failed)
}
