// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! `/hooks`: the settings center at the browser of the configured hooks
//! (Codex's hooks browser):
//! by event, each hook with its matcher, command, source, trust and
//! whether it is on; it turns hooks on and off, trusts one or every one
//! waiting, and lists what in the configuration was skipped. At start,
//! hooks waiting to be trusted are reported by a line and a warning, not by
//! Codex's blocking prompt (`startup_hooks_review.rs`).

mod browser;

use super::{CommandContext, CommandReply, CommandSpec};
use crate::agent_bridge::{HooksCall, HooksReply};
use crate::app_event::AgentCommand;
use crate::history_cell;
use crate::settings_center::{Attach, PageOverride};
use browser::HooksBrowser;
use hanafubuki_agent_settings_types::SettingsGroup;

pub(crate) static HOOKS: CommandSpec = CommandSpec {
    name: "hooks",
    aliases: &[],
    description: "review, trust and turn on or off the configured hooks",
    inline_args: false,
    during_task: true,
    needs_session: false,
    dispatch: |context, _args| super::open_settings(context, PAGE.id),
};

/// The settings center's page of `/hooks`.
pub(crate) static PAGE: PageOverride = PageOverride {
    id: "hook-review",
    attach: Attach::Row {
        group: SettingsGroup::Tools,
        label: "Hook review",
        summary: "Each hook's command, to trust it",
    },
    command: &HOOKS,
    open: |context, _| {
        context.show_view(Box::new(HooksBrowser::new(context.app_event_tx())));
        context.agent_command(AgentCommand::Hooks(HooksCall::Load));
    },
};

/// The warning the chat keeps for hooks found waiting at start.
pub(crate) fn startup_warning(reply: &HooksReply) -> Option<String> {
    match reply {
        HooksReply::NeedReview(count) => Some(need_review(*count)),
        _ => None,
    }
}

/// The start's line goes into the transcript; the rest goes to the open
/// browser, and a failure none takes into the transcript.
pub(crate) fn on_reply(context: &mut CommandContext<'_>, reply: HooksReply) {
    if let HooksReply::NeedReview(count) = reply {
        return context.send(crate::app_event::AppEvent::InsertHistoryCell(Box::new(
            history_cell::new_info_event(need_review(count), None),
        )));
    }
    if let Some(CommandReply::Hooks(HooksReply::Failed(error))) =
        context.offer_reply(CommandReply::Hooks(reply))
    {
        context.show_result(history_cell::new_error_event(format!("/hooks: {error}")));
    }
}

fn need_review(count: usize) -> String {
    match count {
        1 => "1 hook needs review: /hooks".to_string(),
        count => format!("{count} hooks need review: /hooks"),
    }
}

#[cfg(test)]
mod tests;
