//! `/control`: who may write a session several connections follow. `shared`
//! (the default) lets every connection following the session write it;
//! `exclusive` makes this connection the controller and the others read
//! only, until this connection leaves or gives control back to `shared`.

use hanafubuki_agent_app_server_protocol::payload::SessionControlMode;

use super::{CommandContext, CommandSpec};
use crate::app_event::AgentCommand;
use crate::history_cell;

pub(crate) static CONTROL: CommandSpec = CommandSpec {
    name: "control",
    aliases: &[],
    description: "who may write this session: shared, or exclusive to this terminal",
    inline_args: true,
    during_task: true,
    needs_session: true,
    dispatch,
};

fn dispatch(context: &mut CommandContext<'_>, args: &str) {
    use SessionControlMode::{Exclusive, Shared};
    let mode = match args.trim().to_ascii_lowercase().as_str() {
        "shared" => Shared,
        "exclusive" | "exclusive-control" => Exclusive,
        other => {
            context.show_result(history_cell::new_error_event(format!(
                "Unknown control mode '{other}'. Usage: /control shared|exclusive"
            )));
            return;
        }
    };
    context.agent_command(AgentCommand::SetControl(mode));
}
