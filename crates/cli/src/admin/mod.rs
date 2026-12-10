//! Chooses the owner of the standalone data directory for live administration.
mod packages;
mod services;
use crate::{agent, cli::GlobalArgs, daemon, exit::Failure};
use hanafubuki_agent::AgentHandle;
use hanafubuki_agent_app_server::ManagementAction;
use hanafubuki_agent_app_server_client::RemoteAgentService;
use hanafubuki_agent_runtime::ContainedRuntime;
use serde::de::DeserializeOwned;

#[derive(Clone)]
pub(crate) enum Admin {
    Embedded(AgentHandle),
    Daemon {
        io: ContainedRuntime,
        service: RemoteAgentService,
    },
}
pub(crate) fn with_admin<T>(
    global: &GlobalArgs,
    command: impl FnOnce(&Admin) -> Result<T, Failure>,
) -> Result<T, Failure> {
    if let Some(admin) = running(global)? {
        return command(&admin);
    }
    agent::with_agent(global, |handle| command(&Admin::Embedded(handle.clone())))
}
pub(crate) fn running(global: &GlobalArgs) -> Result<Option<Admin>, Failure> {
    let io = daemon::client_runtime()?;
    let Some(target) = io.block_on(daemon::running_target(global))? else {
        return Ok(None);
    };
    let io = ContainedRuntime::start("admin-client").map_err(Failure::new)?;
    let service = RemoteAgentService::rejecting(target, Default::default());
    io.handle()
        .block_on(service.connect())
        .map_err(Failure::new)?;
    Ok(Some(Admin::Daemon { io, service }))
}
pub(crate) fn block_on<T, E, F>(
    admin: &Admin,
    operation: impl FnOnce(Admin) -> F,
) -> Result<T, Failure>
where
    F: std::future::Future<Output = Result<T, E>> + Send + 'static,
    T: Send + 'static,
    E: ToString + Send + 'static,
{
    admin
        .runtime()
        .block_on(operation(admin.clone()))
        .map_err(|e| Failure::new(e.to_string()))?
        .map_err(|e| Failure::new(e.to_string()))
}
impl Admin {
    pub(crate) fn runtime(&self) -> &ContainedRuntime {
        match self {
            Self::Embedded(h) => h.runtime(),
            Self::Daemon { io, .. } => io,
        }
    }
    pub(crate) async fn apply<T: DeserializeOwned>(
        &self,
        action: ManagementAction,
    ) -> Result<T, String> {
        match self {
            Self::Embedded(h) => decode(action.apply(h).await?),
            Self::Daemon { service, .. } => {
                service
                    .request(
                        hanafubuki_agent_app_server_protocol::method::METHOD_MANAGEMENT_APPLY,
                        &action,
                    )
                    .await
            }
        }
    }
}
fn decode<T: DeserializeOwned>(value: serde_json::Value) -> Result<T, String> {
    serde_json::from_value(value).map_err(|e| e.to_string())
}
