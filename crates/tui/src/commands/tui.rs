// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! `/tui`: the settings center at the terminal interface's section, where
//! `tui.fullscreenTranscript` picks Scrollback or Fullscreen for the next
//! launch. The running interface keeps its mode.

use super::{CommandContext, CommandSpec};

pub(super) static TUI: CommandSpec = CommandSpec {
    name: "tui",
    aliases: &[],
    description: "choose the interface mode for the next launch",
    inline_args: false,
    during_task: false,
    needs_session: false,
    dispatch,
};

fn dispatch(context: &mut CommandContext<'_>, _args: &str) {
    super::open_settings(context, "tui");
}

pub(super) static VIM: CommandSpec = CommandSpec {
    name: "vim",
    aliases: &[],
    description: "toggle Vim editing for this TUI",
    inline_args: false,
    during_task: false,
    needs_session: false,
    dispatch: |context, _| {
        context.send(crate::app_event::AppEvent::Command(
            crate::app_event::AppCommand::ToggleVim,
        ))
    },
};
