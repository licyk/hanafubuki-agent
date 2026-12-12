//! Blocking one-shot runs for callers that only need output and an exit code.

use std::time::Duration;

use super::{
    dispose_executor, read_executor_output, start_executor, terminate_executor, ExecutorManager,
};
use crate::executor::model::{ExecutorOutput, ExecutorStartRequest, ExecutorStatus};

/// The final outcome of a blocking one-shot run.
pub struct RunOutcome {
    /// Terminal status of the run.
    pub status: ExecutorStatus,
    pub exit_code: Option<i32>,
    /// All output (all streams) decoded lossily, in arrival order.
    pub output: String,
}

/// Start an execution and block until it finishes (or `wait` elapses), returning
/// the final status, exit code, and combined output, then dispose the session.
/// Ordinary Rust helper for backend callers that only need argv + output + exit
/// code (e.g. a `python --version` check); it never touches Tauri.
pub fn run_and_wait(
    manager: &ExecutorManager,
    request: ExecutorStartRequest,
    wait: Duration,
) -> Result<RunOutcome, String> {
    let info = start_executor(manager, request)?;
    let id = info.executor_id;
    // Take a session reference under the registry lock, then let the waiter
    // signal after both output readers have drained.
    if !manager.get(&id)?.wait_for_completion(wait) {
        if let Err(error) = terminate_executor(manager, &id) {
            log::warn!("terminate timed-out executor {id} failed: {error}");
        }
    }
    let outcome = outcome_from(&read_executor_output(manager, &id, Some(0), None)?);

    if let Err(error) = dispose_executor(manager, &id) {
        log::warn!("dispose executor {id} after run_and_wait failed: {error}");
    }
    Ok(outcome)
}

fn outcome_from(out: &ExecutorOutput) -> RunOutcome {
    let mut bytes = Vec::new();
    for chunk in &out.chunks {
        bytes.extend_from_slice(&chunk.data);
    }
    RunOutcome {
        status: out.status,
        exit_code: out.exit_code,
        output: String::from_utf8_lossy(&bytes).into_owned(),
    }
}
