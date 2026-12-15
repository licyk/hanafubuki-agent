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
    change: &ThreadChange,
    preview: &ThreadPreview,
    route: Option<&ThreadRoute>,
) -> Result<ApprovalAction, AgentToolError> {
    let canonical = serde_json::to_vec(&(
        "thread.write",
        source,
        change,
        preview,
        route.map(|r| (&r.peer, &r.node_id, &r.binding)),
    ))
    .map_err(failed)?;
    let target = change
        .target()
        .map(|id| {
            format!(
                "thread {id} ({})",
                preview.title.as_deref().unwrap_or("untitled")
            )
        })
        .unwrap_or_else(|| "a new thread".into());
    let (label, content) = match change {
        ThreadChange::Create { prompt, .. } => ("Create and send", prompt.as_str()),
        ThreadChange::Send { prompt, .. } => ("Send", prompt.as_str()),
        ThreadChange::Fork { .. } => ("Fork at the last completed turn", ""),
        ThreadChange::Rename { title, .. } => ("Rename", title.as_str()),
        ThreadChange::Archive { archived: true, .. } => ("Archive including descendants", ""),
        ThreadChange::Archive {
            archived: false, ..
        } => ("Restore", ""),
    };
    let destination = route.map_or_else(
        || "local".into(),
        |route| format!("{} [{}]", route.peer, route.node_id),
    );
    let workspace = if preview.workspaces.is_empty() {
        "Managed by the receiving node".into()
    } else {
        preview.workspaces.join("\n")
    };
    let summary = format!(
        "{label} from {} to {destination} {target}\nWorkspace: {}\n\n{content}",
        source.label(),
        workspace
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
