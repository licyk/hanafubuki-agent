//! Command execution for the Agent: binds `hanafubuki-agent-execution` to the tool
//! registry as `exec_command`, `write_stdin` and `resize_execution`, and
//! streams each execution's output into the turn's activity monitor, and
//! presents their calls (`presenter`). A
//! `git clone` it runs always needs a person's approval. Its option
//! `commandTimeoutMinutes` bounds each command from its start. It tells
//! the model that a background terminal's end resumes it (`prompt`).

mod approval;
mod arguments;
mod monitor;
mod options;
mod plugin;
mod presenter;
mod prompt;
mod specs;
mod tool;

pub use options::{
    DEFAULT_COMMAND_TIMEOUT_MINUTES, DEFAULT_USER_COMMAND_TIMEOUT_MINUTES,
    MIN_COMMAND_TIMEOUT_MINUTES,
};
pub use plugin::execution_plugin;
