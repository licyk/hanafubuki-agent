// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! A message that starts with `!` (Codex's `submit_shell_command`): the
//! rest runs in the session sandbox. Enter runs it now, Tab queues it.

use super::ChatWidget;
use crate::app_event::{AppEvent, Op};
use crate::history_cell;
use crate::user_message::UserMessage;

const USER_SHELL_COMMAND_HELP_TITLE: &str =
    "Prefix a command with ! to run it in the session workspace";
const USER_SHELL_COMMAND_HELP_HINT: &str = "Example: !ls";
const NO_IMAGES: &str = "A `!` command takes no images; remove them first.";

impl ChatWidget {
    /// Sends `message` as a command when it starts with `!`; gives it
    /// back when it does not, and it is a message.
    pub(super) fn submit_shell_command(&mut self, message: UserMessage) -> Option<UserMessage> {
        let Some(command) = message.text.strip_prefix('!') else {
            return Some(message);
        };
        if !message.images.is_empty() {
            self.add_error_message(NO_IMAGES.to_string());
            self.bottom_pane.restore_draft(message);
            return None;
        }
        let command = command.trim();
        if command.is_empty() {
            self.add_to_history(history_cell::new_info_event(
                USER_SHELL_COMMAND_HELP_TITLE.to_string(),
                Some(USER_SHELL_COMMAND_HELP_HINT.to_string()),
            ));
            return None;
        }
        self.user_shell |= !self.bottom_pane.is_task_running();
        self.welcome.dismiss();
        self.session_open = true;
        self.app_event_tx
            .send(AppEvent::Op(Op::UserShellCommand(command.to_string())));
        None
    }
}
