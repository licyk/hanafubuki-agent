use super::*;

mod completion;
mod context;
mod fixed;
mod handler;
mod hooks;
mod images;
mod list;
mod plan;
mod rejection;
mod scheduler;
mod search;
mod shell_patch;
mod shell_results;
mod skills;
mod user_shell;

pub(in crate::service) use rejection::unavailable_tool_identity;
use rejection::CallDisposition;

pub(in crate::service) use skills::active_skills;
#[cfg(test)]
use skills::turn_has_skill_context;
pub(in crate::service) use user_shell::{
    is_user_shell_call_id, unfinished_user_shell_command, user_shell_call_id,
    user_shell_command_display,
};

#[cfg(test)]
mod tests;
