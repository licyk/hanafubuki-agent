use std::time::Duration;

use hanafubuki_agent_client_types::{AgentBackgroundTerminal, AgentSubagentState};
use hanafubuki_agent_execution::{AgentBackgroundTerminalSnapshot, AgentExecutionStatus};
use ratatui::{
    style::{Color, Stylize},
    text::Span,
};

use super::Tasks;
use crate::shimmer;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Status {
    Running,
    Starting,
    Waiting,
    Idle,
    Closed,
    Failed,
    Cleanup,
}

impl From<AgentSubagentState> for Status {
    fn from(value: AgentSubagentState) -> Self {
        match value {
            AgentSubagentState::Running => Self::Running,
            AgentSubagentState::Waiting => Self::Waiting,
            AgentSubagentState::Idle => Self::Idle,
            AgentSubagentState::Closed => Self::Closed,
            AgentSubagentState::Failed => Self::Failed,
        }
    }
}

impl Status {
    pub(super) fn terminal(row: &AgentBackgroundTerminalSnapshot) -> Self {
        if row.cleanup_required {
            Self::Cleanup
        } else if row.status == AgentExecutionStatus::Starting {
            Self::Starting
        } else {
            Self::Running
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Starting => "Starting",
            Self::Waiting => "Waiting",
            Self::Idle => "Idle",
            Self::Closed => "Closed",
            Self::Failed => "Failed",
            Self::Cleanup => "Cleanup required",
        }
    }

    pub(super) fn active(self) -> bool {
        matches!(self, Self::Running | Self::Starting | Self::Waiting)
    }

    pub(super) fn dot(self, now: u128) -> Span<'static> {
        let color = match self {
            Self::Running | Self::Starting => Color::Green,
            Self::Waiting | Self::Cleanup => Color::Yellow,
            Self::Idle => Color::Gray,
            Self::Closed => return "•".dim(),
            Self::Failed => Color::Red,
        };
        if self.active() && shimmer::supports_color_pulse() {
            let rgb = if self == Self::Waiting {
                (236, 178, 63)
            } else {
                (73, 190, 120)
            };
            return "•".fg(shimmer::pulsing_color(
                Duration::from_millis(now as u64),
                rgb,
            ));
        }
        "•".fg(color)
    }
}

pub(super) fn elapsed(ms: u128) -> String {
    let seconds = ms / 1000;
    if seconds >= 3600 {
        format!(
            "{}h {:02}m {:02}s",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    } else if seconds >= 60 {
        format!("{}m {:02}s", seconds / 60, seconds % 60)
    } else {
        format!("{seconds}s")
    }
}

impl Tasks {
    pub(crate) fn next_frame(&self) -> Option<Duration> {
        if self.motion.moving() {
            return Some(crate::motion::SLIDE_FRAME);
        }
        (self.confirmation.is_none() && self.screen.active).then(|| {
            if shimmer::supports_color_pulse() {
                shimmer::FRAME_INTERVAL
            } else {
                Duration::from_secs(1)
            }
        })
    }

    pub(super) fn owner_title(&self, terminal: &AgentBackgroundTerminal) -> String {
        let id = terminal.owner;
        if id == self.root && !self.side {
            return "Main conversation".into();
        }
        let kind = if self
            .view
            .as_ref()
            .is_some_and(|v| v.tasks.agents.iter().any(|a| a.session_id == id))
        {
            "Sub-agent"
        } else {
            "Side chat"
        };
        let mut label = format!("{kind} #{id}");
        if let Some(title) = terminal.owner_title.as_deref().filter(|s| !s.is_empty()) {
            label.push_str(" · ");
            label.push_str(title);
        }
        label
    }
}
