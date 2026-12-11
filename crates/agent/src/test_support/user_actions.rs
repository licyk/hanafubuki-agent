use crate::{extensions::*, AgentPluginDescriptor, AgentPluginGroup, AgentPluginRow};
use hanafubuki_agent_contracts::Register;
use kardia_core::{Context, Inject, PluginDef, Service};
use std::sync::Arc;

pub fn summary_row(
    invoke: impl Fn(ActionContext) -> ActionFuture + Send + Sync + 'static,
) -> (AgentPluginRow, AgentPluginDescriptor) {
    let invoke = Arc::new(invoke);
    let plugin = PluginDef::new(move |ctx: Context, _| {
        let invoke = invoke.clone();
        async move {
            ctx.get::<UserActionRegistry>()?.register(UserAction {
                descriptor: ActionDescriptor {
                    status_field: None,
                    status_pages: vec![],
                    id: ActionId {
                        owner: "reports".into(),
                        local_id: "summary".into(),
                    },
                    title: "Summary".into(),
                    input: ActionInput::None,
                    placements: vec![ActionPlacement::Slash],
                },
                invoke,
            })?;
            Ok(())
        }
    })
    .name("reports")
    .inject(Inject::new().with(UserActionRegistry::NAME));
    (
        AgentPluginRow::unconfigured(AgentPluginGroup::Capability, plugin),
        AgentPluginDescriptor::new("reports", "Test reports"),
    )
}
