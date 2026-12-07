//! The `remote` row: provides the [`RemoteAgentService`] under the row's own
//! name and under `remoteAgent`, and a scoped worker that keeps the
//! connection up, reconnecting after a drop until the plugin stops.
//!
//! Two keys, one instance: `remoteAgent` is the name a host's plugin reads
//! from its context, and the row's own name is what a caller outside kardia
//! resolves it by (`ModuleHost::service` reads the live binding under the
//! row's name, as it does for every other row's service). The facade's
//! `remote_agent` uses the second.

use std::sync::Arc;
use std::time::Duration;

use hanafubuki_agent_contracts::{spawn_scoped_worker, CancellationToken, PluginFaults};
use kardia_core::{Context, Disposer, Inject, PluginDef, Service};

use hanafubuki_agent_contracts::ToolRegistry;

use crate::config::RemoteConfig;
use crate::event::{ApprovalDecider, RejectAll};
use crate::question::{DismissAll, QuestionAnswerer};
use crate::service::{RemoteAgentService, REMOTE_AGENT_SERVICE};

/// The plugin's name, which is also the row's.
pub const REMOTE_PLUGIN: &str = "remote";

/// The `remote` row, whose configuration comes from the row itself, deciding
/// approvals with `decider` and answering the peer's questions with
/// `answerer`.
pub fn remote_plugin(
    decider: Arc<dyn ApprovalDecider>,
    answerer: Arc<dyn QuestionAnswerer>,
) -> PluginDef {
    PluginDef::typed(move |ctx: Context, options: Arc<RemoteConfig>| {
        let decider = decider.clone();
        let answerer = answerer.clone();
        async move {
            let delay = Duration::from_secs(options.reconnect_delay_seconds.max(1));
            let service = RemoteAgentService::new(
                (*options).clone(),
                decider,
                answerer,
                CancellationToken::default(),
            );
            let provided = Arc::new(service.clone());
            ctx.provide_arc_as(REMOTE_AGENT_SERVICE, provided.clone())?;
            ctx.provide_arc_as(REMOTE_PLUGIN, provided.clone())?;
            // Driving the peer is the host API by default. Offering it to the
            // model as well is a decision an operator makes, so the tool is
            // registered only when the row says so.
            if options.expose_as_tool {
                use hanafubuki_agent_contracts::{Register, ToolRegistry};
                let tools = ctx.get::<ToolRegistry>()?;
                tools.register(Arc::new(
                    crate::tool::RemoteAgentTool::new(provided).map_err(kardia_core::Error::new)?,
                ))?;
            }
            // The connection outlives a single request: the worker opens it,
            // reconnects after a drop, and is cancelled when the row stops.
            let connection = service.clone();
            spawn_scoped_worker(&ctx, "remote-connection", move |cancellation| async move {
                loop {
                    // A connection that fails is logged once per attempt: a
                    // silent retry loop looks exactly like a peer that never
                    // answers, and the reason it failed is the only thing
                    // that tells the two apart.
                    if let Err(error) = connection.connect().await {
                        log::warn!("the remote row could not connect: {error}");
                    }
                    // The read loop owns the socket from here; this worker
                    // only retries until a connection stands and again after
                    // one is lost.
                    while connection.connected().is_some() {
                        if cancellation.is_cancelled() {
                            return;
                        }
                        tokio::time::sleep(delay).await;
                    }
                    if cancellation.is_cancelled() {
                        return;
                    }
                    // The peer kept the sessions running while this side was
                    // away, so taking them back over is where their turns
                    // pick up: the answer carries what was missed, and it
                    // goes to the same listeners the live events do.
                    let _ = connection.resume_driven().await;
                    tokio::time::sleep(delay).await;
                }
            })?;
            let _ = ctx.defer("remote connection", Disposer::new(move || service.stop()));
            Ok(())
        }
    })
    .name(REMOTE_PLUGIN)
    .provides([REMOTE_AGENT_SERVICE, REMOTE_PLUGIN])
    .inject(
        Inject::new()
            .with(PluginFaults::NAME)
            // The registry is what an exposed tool is registered in; a row
            // that does not expose one simply never asks for it.
            .with(ToolRegistry::NAME),
    )
}

/// The `remote` row that grants no approval and dismisses every question.
pub fn remote_plugin_rejecting() -> PluginDef {
    remote_plugin(Arc::new(RejectAll), Arc::new(DismissAll))
}
