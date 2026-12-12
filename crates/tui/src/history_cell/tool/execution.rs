// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! A command's process can keep running after its tool call has returned.

use hanafubuki_agent_contracts::AgentToolDisplay;
use hanafubuki_agent_session_types::AgentExecutionProgressStatus;
use ratatui::style::Stylize;
use ratatui::text::Line;
use std::time::Duration;

use super::{command, text, Extent, LiveOutput, Outcome, ToolCall, ToolCallCell, View};
use crate::history_cell::ActivityDisclosure;
use crate::status_indicator_widget::fmt_elapsed_tenths;

#[derive(Debug)]
pub(super) struct Execution {
    status: AgentExecutionProgressStatus,
    exit_code: Option<i32>,
    elapsed: Duration,
}

impl Execution {
    pub(super) fn failed(&self) -> bool {
        self.status.is_terminal()
            && (self.status != AgentExecutionProgressStatus::Exited
                || self.exit_code.is_some_and(|code| code != 0))
    }

    pub(super) fn interrupt(&mut self, elapsed: Duration) {
        if !self.status.is_terminal() {
            self.status = AgentExecutionProgressStatus::Cancelled;
            self.elapsed = elapsed;
        }
    }
}

impl ToolCallCell {
    pub(crate) fn detach(&mut self) {
        for shared in &self.calls {
            let mut call = shared.write();
            if call.is_running() {
                call.revision = call.revision.wrapping_add(1);
                call.detached = true;
            }
        }
    }

    /// The turn ended before the calls still running finished: they end
    /// as they stood, failed, so no spinner or clock runs on.
    pub(crate) fn end_running(&mut self) {
        for shared in &self.calls {
            let mut guard = shared.write();
            let call = &mut *guard;
            call.revision = call.revision.wrapping_add(1);
            if call.outcome.is_none() {
                if let Some(execution) = &mut call.execution {
                    execution.interrupt(call.start_time.elapsed());
                }
            }
            call.outcome.get_or_insert(Outcome {
                is_error: true,
                display: None,
                shown: true,
            });
        }
    }

    pub(crate) fn call_running(&self, call_id: &str) -> bool {
        self.calls.iter().any(|shared| {
            let call = shared.read();
            call.call_id == call_id && call.is_running()
        })
    }

    pub(crate) fn execution_status(
        &mut self,
        call_id: &str,
        status: AgentExecutionProgressStatus,
        exit_code: Option<i32>,
    ) {
        let Some(mut call) = self.call_mut(call_id) else {
            return;
        };
        if !call
            .execution
            .as_ref()
            .is_some_and(|execution| execution.status.is_terminal())
        {
            call.execution = Some(Execution {
                status,
                exit_code,
                elapsed: call.start_time.elapsed(),
            });
        }
    }
}

impl ToolCall {
    pub(super) fn command_exit_code(&self) -> Option<i32> {
        match self.outcome.as_ref()?.display.as_ref()? {
            AgentToolDisplay::Command { exit_code, .. } => *exit_code,
            _ => None,
        }
    }

    pub(super) fn is_running(&self) -> bool {
        !self.detached
            && self.command_exit_code().is_none()
            && self
                .execution
                .as_ref()
                .map_or(self.outcome.is_none(), |execution| {
                    !execution.status.is_terminal()
                })
    }

    pub(super) fn execution_view(&self, extent: Extent) -> Option<View> {
        let execution = self.execution.as_ref()?;
        // A foreground command has a final result and a known exit code.
        // A yielded result is only a slice; keep the monitor's stream instead.
        if self.command_exit_code().is_some() {
            return None;
        }
        let failed = execution.failed();
        let header = if self.is_running() {
            text::running(self)
        } else {
            text::called(self, failed)
        };
        let empty = LiveOutput::default();
        let mut view =
            command::streamed(self, header, self.live.as_ref().unwrap_or(&empty), extent);
        if view.preview.is_empty() {
            view.preview.push(if self.is_running() {
                self.placeholder()
            } else {
                Line::from("(no output)".dim())
            });
        }
        if execution.status.is_terminal() {
            let status = match execution.exit_code {
                Some(0) => "✓".to_string(),
                Some(code) => format!("exit {code}"),
                None => match execution.status {
                    AgentExecutionProgressStatus::TimedOut => "timed out",
                    AgentExecutionProgressStatus::Cancelled => "cancelled",
                    AgentExecutionProgressStatus::Failed => "failed",
                    _ => "exited",
                }
                .to_string(),
            };
            let ending = format!("{status} · {}", fmt_elapsed_tenths(execution.elapsed));
            let ending = Line::from(if failed { ending.red() } else { ending.dim() });
            if failed {
                view.preview.push(ending.clone());
            }
            view.details.push(ending);
        }
        view.hidden = Some(ActivityDisclosure::Generic);
        Some(view)
    }
}
