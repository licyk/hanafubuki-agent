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

use hanafubuki_agent_app_server_client::{
    ApprovalDecider, DismissAll, QuestionAnswerer, RejectAll, RemoteAgentService, RemoteConfig,
};

pub const REMOTE_AGENT_SERVICE: &str = "remoteAgent";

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
            if options.has_endpoint() {
                let connection = service.clone();
                let delay = Duration::from_secs(options.reconnect_delay_seconds.max(1));
                spawn_scoped_worker(&ctx, "remote-connection", move |cancellation| {
                    keep_connected(connection, delay, cancellation)
                })?;
            }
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

async fn keep_connected(
    connection: RemoteAgentService,
    delay: Duration,
    cancellation: CancellationToken,
) {
    loop {
        match connection.connect().await {
            Ok(_) => {
                for (session, error) in connection.resume_driven().await {
                    log::warn!("could not resume remote session {session}: {error}");
                }
            }
            Err(error) => log::warn!("the remote row could not connect: {error}"),
        }
        // The read loop owns the socket. Retry after it drops.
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
}

/// The `remote` row that grants no approval and dismisses every question.
pub fn remote_plugin_rejecting() -> PluginDef {
    remote_plugin(Arc::new(RejectAll), Arc::new(DismissAll))
}
