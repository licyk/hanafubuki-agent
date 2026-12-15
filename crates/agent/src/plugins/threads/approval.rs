use super::*;
use hanafubuki_agent_approval::{ApprovalActionKind, ApprovalOrigin, ApprovalRiskClass};
use hanafubuki_agent_contracts::{
    AgentSessionOrigin, ApprovalRule, ApprovalRuleVerdict, ToolCallContext,
};
use hanafubuki_agent_kernel::AgentThreadOrigin;
use sha2::{Digest, Sha256};

pub(super) struct RequireConsent;

impl ApprovalRule for RequireConsent {
    fn id(&self) -> &str {
        "threads.write"
    }

    fn evaluate(
        &self,
        _: Option<AgentSessionOrigin>,
        action: &ApprovalAction,
    ) -> Option<ApprovalRuleVerdict> {
        (action.kind == ApprovalActionKind::ThreadOperation)
            .then_some(ApprovalRuleVerdict::RequireUser)
    }
}

pub(super) fn origin(context: &ToolCallContext) -> Result<AgentThreadOrigin, AgentToolError> {
    let bytes = serde_json::to_vec(&(
        context.session_id,
        context.turn_id,
        context.session_revision,
        &context.call_id,
    ))
    .map_err(failed)?;
    Ok(AgentThreadOrigin {
        node_id: None,
        thread_id: context.session_id,
        turn_id: context.turn_id,
        call_id: context.call_id.clone(),
        operation_id: hex::encode(Sha256::digest(bytes)),
    })
}

pub(super) fn action(
    source: &AgentThreadOrigin,
    destination: &ThreadView,
    prompt: &str,
) -> Result<ApprovalAction, AgentToolError> {
    let canonical = serde_json::to_vec(&(
        "thread.send",
        source,
        &destination.address,
        &destination.workspace,
        prompt,
    ))
    .map_err(failed)?;
    let address = &destination.address;
    let summary = format!(
        "Send from {} to {} thread {} ({})\nWorkspace: {}\n\n{}",
        source.label(),
        address.peer.as_deref().unwrap_or("local"),
        address.thread_id,
        destination.title.as_deref().unwrap_or("untitled"),
        destination.workspace.as_deref().unwrap_or("host default"),
        prompt
    );
    ApprovalAction::from_canonical_bytes(
        ApprovalActionKind::ThreadOperation,
        ApprovalRiskClass::High,
        ApprovalOrigin::Model,
        summary,
        &canonical,
    )
    .map_err(failed)
}
