//! `/advisor`: the Advisor's menu. The session's status (active, its
//! consultations and optional budget) above the actions: enable or disable
//! the Advisor, ask it one question, configure it in the settings center,
//! and its retained outcome statistics.

use hanafubuki_agent_client_types::AdvisorSessionStatus;

use super::prompt::PromptView;
use super::{open_settings, send_session_call, send_step, CommandContext, CommandSpec};
use crate::agent_bridge::{SessionCall, SessionReply};
use crate::app_event::{AppEvent, AppEventSender};
use crate::bottom_pane::{SelectionItem, SelectionViewParams};
use crate::history_cell;

pub(super) static ADVISOR: CommandSpec = CommandSpec {
    name: "advisor",
    aliases: &[],
    description: "open the advisor menu",
    inline_args: false,
    during_task: true,
    needs_session: false,
    dispatch: |ctx, _| ctx.session_call(SessionCall::AdvisorMenu),
};

pub(super) fn on_reply(context: &mut CommandContext<'_>, reply: SessionReply) {
    match reply {
        SessionReply::AdvisorMenu(status) => show_menu(context, status),
        SessionReply::AdvisorStats(s) => {
            context.show_result(history_cell::PlainHistoryCell::new(vec![
                format!("{} retained outcomes", s.total).into(),
                format!("Adoption: {}", serde_json::json!(s.adoption)).into(),
                format!("Validation: {}", serde_json::json!(s.validation)).into(),
                format!("Unreadable records: {}", s.malformed).into(),
            ]))
        }
        SessionReply::AdvisorMessage(text) => {
            context.show_result(history_cell::new_info_event(text, None))
        }
        _ => {}
    }
}

fn status_line(status: Option<&AdvisorSessionStatus>) -> String {
    match status {
        None => "inactive · no consultations yet".to_string(),
        Some(status) => {
            let state = if status.active { "active" } else { "inactive" };
            let budget = status
                .limit
                .map(|limit| format!(" of {limit}"))
                .unwrap_or_default();
            format!("{state} · {} consultations{budget}", status.consultations)
        }
    }
}

fn show_menu(context: &mut CommandContext<'_>, status: Option<AdvisorSessionStatus>) {
    let items = vec![
        action(
            "Enable Advisor",
            "give the executor ongoing access to the configured advisor",
            |tx| set_active(tx, true),
        ),
        action(
            "Disable Advisor",
            "withdraw access and clear a repeated-tool block",
            |tx| set_active(tx, false),
        ),
        SelectionItem {
            name: "Ask the Advisor a question…".to_string(),
            description: Some("one consultation, answered in the transcript".to_string()),
            actions: vec![Box::new(|tx: &AppEventSender| {
                send_step(tx, &ADVISOR, ask_question);
            })],
            dismiss_on_select: true,
            ..Default::default()
        },
        SelectionItem {
            name: "Configure Advisor…".to_string(),
            description: Some("choose its provider, model and limits".to_string()),
            actions: vec![Box::new(|tx: &AppEventSender| {
                send_step(tx, &ADVISOR, |context| {
                    open_settings(context, "pluginOptions.advisor")
                });
            })],
            dismiss_on_select: true,
            ..Default::default()
        },
        SelectionItem {
            name: "Outcome statistics".to_string(),
            description: Some("adoption and validation of retained outcomes".to_string()),
            actions: vec![Box::new(|tx: &AppEventSender| {
                tx.send(AppEvent::Op(crate::app_event::Op::Command(
                    crate::app_event::AgentCommand::Session(SessionCall::AdvisorStats),
                )));
            })],
            dismiss_on_select: true,
            ..Default::default()
        },
    ];
    context.show_selection_view(SelectionViewParams {
        title: Some("Advisor".to_string()),
        subtitle: Some(status_line(status.as_ref())),
        items,
        ..Default::default()
    });
}

fn action(name: &str, description: &str, run: fn(&AppEventSender)) -> SelectionItem {
    SelectionItem {
        name: name.to_string(),
        description: Some(description.to_string()),
        actions: vec![Box::new(run)],
        dismiss_on_select: true,
        ..Default::default()
    }
}

fn set_active(tx: &AppEventSender, active: bool) {
    send_session_call(tx, SessionCall::AdvisorActive(active));
}

fn ask_question(context: &mut CommandContext<'_>) {
    let view = PromptView::new(
        "Ask the Advisor",
        "Type a question and press Enter",
        context.app_event_tx(),
        Box::new(|tx, question| send_session_call(tx, SessionCall::AdvisorManual(question))),
    )
    .with_subtitle("One consultation with the configured Advisor.");
    context.show_view(Box::new(view));
}

#[cfg(test)]
mod tests;
