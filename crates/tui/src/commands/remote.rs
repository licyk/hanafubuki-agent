//! `/remote [URL|NAME|local]`: drive the Agent another installation serves.
//!
//! With no argument it says which Agent the interface is driving; with an
//! endpoint or a configured server's name it connects to that peer and
//! drives it from then on, and with `local` it drives this machine's Agent
//! again. The token, the mode and the SSH forward are `[pluginOptions.remote]`'s,
//! so a credential never has to be typed into a command line.

use super::CommandSpec;
use crate::agent_bridge::SessionCall;

pub(super) static REMOTE: CommandSpec = CommandSpec {
    name: "remote",
    aliases: &[],
    description: "drive another Agent by URL or a configured server's name, or this one again",
    inline_args: true,
    during_task: false,
    needs_session: false,
    dispatch: |ctx, args| {
        let target = args.trim();
        ctx.session_call(SessionCall::Remote(
            (!target.is_empty()).then(|| target.to_string()),
        ))
    },
};
