// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! `/side [message]` (`/btw`): the side conversation of the session, a
//! quick question beside the main one (Codex's `app/side.rs`). It opens
//! (or the open one is shown again) and the message, when there is one,
//! is its next. `/side close` closes it. The app does the work
//! (`app::workspace`): in fullscreen the side conversation is a pane
//! beside the transcript, in scrollback mode the interface switches to it.

use super::{CommandContext, CommandSpec};
use crate::app::WorkspaceEvent;
use crate::app_event::AppEvent;

/// The commands a second conversation (the side conversation, a subagent
/// shown) runs: Codex's `available_in_side_conversation`, those this
/// interface has, plus `/close` and navigation through `/subagents`.
pub(crate) const SECOND_CONVERSATION_COMMANDS: &[&str] = &[
    "copy",
    "agents",
    "tasks",
    "export",
    "raw",
    "vim",
    "diff",
    "mention",
    "status",
    "warnings",
    "pwd",
    "close",
    "subagents",
    "sidebar",
];

pub(crate) fn side_commands(saved: bool) -> Vec<&'static str> {
    let mut scope = SECOND_CONVERSATION_COMMANDS.to_vec();
    scope.push("rename");
    if saved {
        scope.push("archive");
    }
    scope
}

pub(super) static SIDEBAR: CommandSpec = CommandSpec {
    name: "sidebar",
    aliases: &[],
    description: "open side chats, subagents and files in the sidebar",
    inline_args: false,
    during_task: true,
    needs_session: false,
    dispatch: |context, _| context.send(AppEvent::Workspace(WorkspaceEvent::OpenSidebar)),
};

pub(super) static CLOSE: CommandSpec = CommandSpec {
    name: "close",
    aliases: &[],
    description: "close this side conversation or return from an agent to main",
    inline_args: false,
    during_task: true,
    needs_session: false,
    dispatch: |context, _| context.send(AppEvent::Workspace(WorkspaceEvent::CloseSide)),
};

pub(super) static SIDE: CommandSpec = CommandSpec {
    name: "side",
    aliases: &["btw"],
    description: "ask a quick side question without derailing the conversation",
    inline_args: true,
    during_task: true,
    needs_session: false,
    dispatch,
};

fn dispatch(context: &mut CommandContext<'_>, args: &str) {
    context.send(AppEvent::Workspace(side_event(
        crate::user_message::UserMessage::from_text(args.trim()),
    )));
}

pub(crate) fn side_event(message: crate::user_message::UserMessage) -> WorkspaceEvent {
    match message.text.as_str() {
        "close" if message.images.is_empty() => WorkspaceEvent::CloseSide,
        "" if message.images.is_empty() => WorkspaceEvent::OpenSide(None),
        _ => WorkspaceEvent::OpenSide(Some(message)),
    }
}
