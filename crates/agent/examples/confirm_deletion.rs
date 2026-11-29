//! An embedding host can mount this definition as an unconfigured capability
//! row in AgentHostPorts::plugins. Run the example to see the rule's scope.
use std::sync::Arc;

use hanafubuki_agent::test_support::mount;
use hanafubuki_agent_approval::{
    ApprovalAction, ApprovalActionKind, ApprovalOrigin, ApprovalRiskClass,
};
use hanafubuki_agent_contracts::{
    AgentSessionOrigin, ApprovalRule, ApprovalRuleRegistry, ApprovalRuleVerdict, Register,
};
use kardia_core::{Context, Inject, PluginDef, Service};

struct ConfirmDeletion;

impl ApprovalRule for ConfirmDeletion {
    fn id(&self) -> &str {
        "confirm-deletion"
    }

    fn evaluate(
        &self,
        _: Option<AgentSessionOrigin>,
        action: &ApprovalAction,
    ) -> Option<ApprovalRuleVerdict> {
        (action.kind == ApprovalActionKind::FileDelete).then_some(ApprovalRuleVerdict::RequireUser)
    }
}

fn confirm_deletion_plugin() -> PluginDef {
    PluginDef::new(|ctx: Context, _| async move {
        ctx.get::<ApprovalRuleRegistry>()?
            .register(Arc::new(ConfirmDeletion))?;
        Ok(())
    })
    .name("confirm-deletion")
    .inject(Inject::new().with(ApprovalRuleRegistry::NAME))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mounted = mount(confirm_deletion_plugin()).await;
    let action = ApprovalAction::from_canonical_bytes(
        ApprovalActionKind::FileDelete,
        ApprovalRiskClass::High,
        ApprovalOrigin::Model,
        "Delete draft.txt".to_owned(),
        b"draft.txt",
    )?;
    let verdict = mounted.rules.snapshot().verdict(None, &action);
    assert_eq!(verdict, Some(ApprovalRuleVerdict::RequireUser));
    println!("With the plugin mounted, deleting draft.txt requires user confirmation.");
    mounted
        .fiber
        .dispose()
        .await
        .map_err(|error| error.to_string())?;
    assert_eq!(mounted.rules.snapshot().verdict(None, &action), None);
    println!("After disposal, the registry has no rule for that action.");
    mounted
        .root
        .fiber()
        .dispose()
        .await
        .map_err(|error| error.to_string())?;
    Ok(())
}
