// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

//! `/mode`: the list of the session's modes, the current one marked.

use hanafubuki_agent_session_types::AgentSessionMode;

use super::{CommandContext, CommandSpec};
use crate::app_event::{AgentCommand, AppEvent, Op};
use crate::bottom_pane::{SelectionItem, SelectionViewParams};

pub(crate) static MODE: CommandSpec = CommandSpec {
    name: "mode",
    aliases: &[],
    description: "switch between default and plan mode",
    inline_args: false,
    during_task: false,
    needs_session: true,
    dispatch,
};

pub(crate) static PLAN: CommandSpec = CommandSpec {
    name: "plan",
    aliases: &[],
    description: "enter plan mode, plan a task or act on a proposal",
    inline_args: true,
    during_task: false,
    needs_session: true,
    dispatch: |context, args| {
        context.send(AppEvent::Op(Op::Command(AgentCommand::EnterPlan(
            crate::user_message::UserMessage::from_text(args),
        ))))
    },
};

pub(crate) fn offer(
    context: &mut CommandContext<'_>,
    request: hanafubuki_agent_session_types::AgentPlanImplementationRequest,
    usage: String,
) {
    use hanafubuki_agent_app_server_protocol::plan::PlanTarget;
    let items = [
        ("Implement in this session", Some(PlanTarget::Current)),
        (
            "Implement in a new session with only the plan",
            Some(PlanTarget::Fresh),
        ),
        ("Stay in Plan mode", None),
    ]
    .into_iter()
    .map(|(name, target)| SelectionItem {
        name: name.into(),
        dismiss_on_select: true,
        actions: vec![Box::new(move |tx| {
            if let Some(target) = target {
                tx.send(AppEvent::Op(Op::Command(AgentCommand::ImplementPlan(
                    request, target,
                ))));
            }
        })],
        ..Default::default()
    })
    .collect();
    context.show_selection_view(SelectionViewParams {
        title: Some("Implement this plan?".into()),
        subtitle: Some(usage),
        items,
        ..Default::default()
    });
}

fn dispatch(context: &mut CommandContext<'_>, _args: &str) {
    let current = context.mode();
    let items = [AgentSessionMode::Default, AgentSessionMode::Plan]
        .into_iter()
        .map(|mode| SelectionItem {
            name: mode_name(mode).to_string(),
            description: Some(
                match mode {
                    AgentSessionMode::Default => "the Agent works on the task",
                    AgentSessionMode::Plan => {
                        "explore and propose a plan using the session permissions"
                    }
                }
                .to_string(),
            ),
            is_current: mode == current,
            actions: vec![Box::new(move |tx| {
                tx.send(AppEvent::Op(Op::Command(AgentCommand::SetMode(mode))))
            })],
            dismiss_on_select: true,
            ..Default::default()
        })
        .collect();
    context.show_selection_view(SelectionViewParams {
        title: Some("Select Mode".to_string()),
        subtitle: Some("Switch the mode of this session.".to_string()),
        items,
        ..Default::default()
    });
}

pub(crate) fn mode_name(mode: AgentSessionMode) -> &'static str {
    match mode {
        AgentSessionMode::Default => "default",
        AgentSessionMode::Plan => "plan",
    }
}
