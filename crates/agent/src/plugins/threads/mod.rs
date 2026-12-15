//! Built-in task references and approved inter-session collaboration.
mod approval;
mod options;
mod query;
mod schema;
#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::time::Duration;

use hanafubuki_agent_app_server_protocol::threads::{
    ThreadCall, ThreadChange, ThreadCommit, ThreadListQuery, ThreadPreview, ThreadReadQuery,
    ThreadReply, ThreadRequest, WaitTarget,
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

use crate::service::threads::{ThreadAccess, ThreadRoute, ThreadSessions};
pub(crate) use options::threads_schema;
use options::{LocalMode, ThreadOptions};
use schema::ThreadTool;

pub(crate) fn threads_plugin(sessions: ThreadSessions) -> PluginDef {
    PluginDef::typed(move |ctx: Context, options: Arc<ThreadOptions>| {
        let sessions = sessions.clone();
        async move {
            let options = tokio::sync::watch::channel(*options).0;
            let updates = options.clone();
            let runtime = sessions.runtime().clone();
            let cleanup = runtime.clone();
            let disposed = options.clone();
            let _ = ctx.defer(
                "thread connections",
                kardia_core::Disposer::new(move || {
                    disposed.send_replace(ThreadOptions::default());
                    cleanup.disconnect();
                }),
            );
            ctx.on_update(move |value: &ThreadOptions| {
                if !value.peer_tools {
                    runtime.disconnect();
                }
                updates.send_replace(*value);
                true
            })?;
            let tools = ctx.get::<ToolRegistry>()?;
            for tool in ThreadTool::ALL {
                tools.register(Arc::new(Handler {
                    tool,
                    sessions: sessions.clone(),
                    options: options.clone(),
                    routes: Vec::new(),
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

#[derive(Clone)]
struct Handler {
    tool: ThreadTool,
    sessions: ThreadSessions,
    options: tokio::sync::watch::Sender<ThreadOptions>,
    descriptor: ToolDescriptor,
    routes: Vec<ThreadRoute>,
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

    fn plan_snapshot(&self) -> Option<Arc<dyn AgentToolHandler>> {
        if !self.options.borrow().peer_tools {
            return None;
        }
        let routes = self.sessions.runtime().routes();
        if routes.is_empty() {
            return None;
        }
        let mut planned = self.clone();
        self.tool.expose_peers(&mut planned.descriptor, &routes);
        planned.routes = routes;
        Some(Arc::new(planned))
    }

    fn availability(&self, _: &ToolPlanContext) -> ToolAvailability {
        let options = *self.options.borrow();
        if self.tool.available(&options)
            || (options.peer_tools
                && self
                    .sessions
                    .runtime()
                    .routes()
                    .iter()
                    .any(|peer| self.tool == ThreadTool::List || self.tool.allowed(peer)))
        {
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
                let (_, _, _, action) = self.prepare(call).await?;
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
                let (change, preview, route, expected) = self.prepare(&call).await?;
                verify_tool_approval(Some(&expected), approval.as_ref()).map_err(failed)?;
                let origin = approval::origin(&call.context)?;
                if let Some(route) = route {
                    let commit = ThreadCommit {
                        stamp: preview.stamp,
                        turn_id: origin.turn_id.value(),
                        call_id: origin.call_id,
                        operation_id: origin.operation_id,
                    };
                    let result = self
                        .remote(
                            &route,
                            &call,
                            ThreadRequest::Change {
                                change,
                                commit: Some(commit),
                            },
                        )
                        .await?;
                    return match result {
                        ThreadReply::Changed(view) => output(view),
                        _ => Err(failed("Expected thread operation result")),
                    };
                }
                self.require_local()?;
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
    fn require_local(&self) -> Result<(), AgentToolError> {
        if self.tool.available(&self.options.borrow()) {
            Ok(())
        } else {
            Err(failed("Thread operation disabled in plugin settings"))
        }
    }

    fn route(
        &self,
        args: &serde_json::Map<String, Value>,
    ) -> Result<Option<ThreadRoute>, AgentToolError> {
        let alias = optional_bounded_string(args, "peer", 4096)?;
        let node = optional_bounded_string(args, "nodeId", 4096)?;
        let Some(alias) = alias else {
            if node.is_some() || args.get("peer").is_some_and(|value| !value.is_null()) {
                return Err(failed("Select a configured peer alias for a remote node"));
            }
            return Ok(None);
        };
        if !self.options.borrow().peer_tools {
            return Err(failed("Paired thread tools are disabled"));
        }
        let route = self
            .routes
            .iter()
            .find(|route| {
                route.peer == alias && node.as_ref().is_none_or(|id| id == &route.node_id)
            })
            .filter(|route| self.tool.allowed(route))
            .ok_or_else(|| failed("Unknown peer, changed identity or operation not permitted"))?;
        Ok(Some(route.clone()))
    }

    async fn remote(
        &self,
        peer: &ThreadRoute,
        call: &ToolInvocation,
        request: ThreadRequest,
    ) -> Result<ThreadReply, AgentToolError> {
        let mut settings = self.options.subscribe();
        if !settings.borrow().peer_tools {
            return Err(failed("Paired thread tools are disabled"));
        }
        let args = ThreadCall {
            source_thread_id: call.context.session_id.value(),
            request,
        };
        tokio::select! {
            value=self.sessions.exchange(peer,args,&call.cancellation)=>value,
            _=settings.changed()=>Err(failed("Thread settings changed. Check the current permissions.")),
        }
    }

    async fn prepare(
        &self,
        call: &ToolInvocation,
    ) -> Result<
        (
            ThreadChange,
            ThreadPreview,
            Option<ThreadRoute>,
            ApprovalAction,
        ),
        AgentToolError,
    > {
        if call.cancellation.is_cancelled() {
            return Err(AgentToolError::Cancelled);
        }
        let route = self.route(object_arguments(&call.arguments)?)?;
        let change = self.tool.change(&call.arguments)?;
        let access = self.sessions.local(call.context.session_id).await?;
        let preview = if let Some(route) = &route {
            let reply = self
                .remote(
                    route,
                    call,
                    ThreadRequest::Change {
                        change: change.clone(),
                        commit: None,
                    },
                )
                .await?;
            let ThreadReply::Preview(preview) = reply else {
                return Err(failed("Expected a thread preview"));
            };
            preview
        } else {
            self.require_local()?;
            self.sessions.preview(&access, &change).await?
        };
        let action = approval::action(
            &approval::origin(&call.context)?,
            &change,
            &preview,
            route.as_ref(),
        )?;
        Ok((change, preview, route, action))
    }
}

fn output(value: impl serde::Serialize) -> Result<ToolResult, AgentToolError> {
    serde_json::to_value(value)
        .map(ToolResult::success)
        .map_err(failed)
}
