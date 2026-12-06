//! The `remote` row: provides the [`RemoteAgentService`] under `remoteAgent`
//! and a scoped worker that keeps the connection up, reconnecting after a
//! drop until the plugin stops.

use std::sync::Arc;
use std::time::Duration;

use hanafubuki_agent_contracts::{spawn_scoped_worker, CancellationToken, PluginFaults};
use kardia_core::{Context, Disposer, Inject, PluginDef, Service};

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
            ctx.provide_arc_as(REMOTE_AGENT_SERVICE, Arc::new(service.clone()))?;
            // The connection outlives a single request: the worker opens it,
            // reconnects after a drop, and is cancelled when the row stops.
            let connection = service.clone();
            spawn_scoped_worker(&ctx, "remote-connection", move |cancellation| async move {
                loop {
                    let _ = connection.connect().await;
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
                    tokio::time::sleep(delay).await;
                }
            })?;
            let _ = ctx.defer(
                "remote connection",
                Disposer::new(move || service.disconnect()),
            );
            Ok(())
        }
    })
    .name(REMOTE_PLUGIN)
    .provides([REMOTE_AGENT_SERVICE])
    .inject(Inject::new().with(PluginFaults::NAME))
}

/// The `remote` row that grants no approval and dismisses every question.
pub fn remote_plugin_rejecting() -> PluginDef {
    remote_plugin(Arc::new(RejectAll), Arc::new(DismissAll))
}
