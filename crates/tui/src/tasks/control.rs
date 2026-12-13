use std::collections::HashSet;

use hanafubuki_agent_client_types::{
    AgentBackgroundTasks, AgentBackgroundTerminal, AgentSubagentState, AgentTaskAction,
    AgentWakeState,
};
use ratatui::crossterm::event::KeyCode;

use super::{AgentSessionId, Section, TaskAction, Tasks};

pub(super) struct Confirmation {
    pub(super) action: AgentTaskAction,
    pub(super) question: String,
    pub(super) about: String,
    pub(super) accepted: bool,
}

pub(super) enum Feedback {
    Pending(String),
    Success(String),
    Failed(String),
}

impl Tasks {
    pub(super) fn can_resume(&self) -> bool {
        !self.busy()
            && self
                .view
                .as_ref()
                .is_some_and(|view| matches!(view.tasks.wake, AgentWakeState::Paused { .. }))
    }

    pub(super) fn can_stop_root(&self) -> bool {
        !self.busy()
            && self.section == Section::Terminals
            && self
                .view
                .as_ref()
                .is_some_and(|view| root_targets(&view.tasks, self.root).next().is_some())
    }

    pub(super) fn can_close(&self) -> bool {
        !self.busy()
            && self.view.as_ref().is_some_and(|view| match self.section {
                Section::Agents => view
                    .tasks
                    .agents
                    .get(self.selected())
                    .is_some_and(|agent| agent.status != AgentSubagentState::Closed),
                Section::Terminals => {
                    view.tasks
                        .terminals
                        .get(self.selected())
                        .is_some_and(|row| {
                            self.output.as_ref().is_none_or(|output| {
                                output.target == row.target()
                                    && (output.active() || row.terminal.cleanup_required)
                            })
                        })
                }
            })
    }

    pub(super) fn busy(&self) -> bool {
        matches!(self.feedback, Some(Feedback::Pending(_)))
    }

    pub(super) fn confirm_close(&mut self, all: bool) {
        let Some(view) = &self.view else { return };
        let rows = &view.tasks;
        let (action, question, about) = match self.section {
            Section::Agents => {
                let agent = &rows.agents[self.selected()];
                let mut tree = HashSet::from([agent.session_id]);
                // The service lists ancestors before their children.
                for child in &rows.agents {
                    if tree.contains(&child.parent_session_id) {
                        tree.insert(child.session_id);
                    }
                }
                let question = match tree.len() - 1 {
                    0 => format!("Close {}?", agent.title),
                    1 => format!("Close {} and its sub-agent?", agent.title),
                    n => format!("Close {} and its {n} sub-agents?", agent.title),
                };
                (
                    AgentTaskAction::CloseAgent {
                        session_id: agent.session_id,
                    },
                    question,
                    "Their work stops and the parent is notified.".into(),
                )
            }
            Section::Terminals if all => {
                let targets = root_targets(rows, self.root).collect::<Vec<_>>();
                let question = if targets.len() == 1 {
                    "Stop the main conversation’s terminal?".into()
                } else {
                    format!(
                        "Stop all {} terminals in the main conversation?",
                        targets.len()
                    )
                };
                (
                    AgentTaskAction::CloseRootTerminals { targets },
                    question,
                    "Sub-agent terminals keep running. The main agent is notified.".into(),
                )
            }
            Section::Terminals => {
                let terminal = &rows.terminals[self.selected()];
                (
                    AgentTaskAction::CloseTerminal(terminal.target()),
                    format!("Stop terminal #{}?", terminal.terminal.execution_id),
                    format!("{} will be notified.", self.owner_title(terminal)),
                )
            }
        };
        self.screen.hits.clear();
        self.confirmation = Some(Confirmation {
            action,
            question,
            about,
            accepted: false,
        });
    }

    pub(super) fn validate_confirmation(&mut self, rows: &AgentBackgroundTasks) {
        let Some(confirm) = &self.confirmation else {
            return;
        };
        let current = match &confirm.action {
            AgentTaskAction::CloseTerminal(target) => {
                rows.terminals.iter().any(|row| row.target() == *target)
            }
            AgentTaskAction::CloseAgent { session_id } => rows.agents.iter().any(|row| {
                row.session_id == *session_id && row.status != AgentSubagentState::Closed
            }),
            AgentTaskAction::CloseRootTerminals { targets } => {
                root_targets(rows, self.root).eq(targets.iter().copied())
            }
            AgentTaskAction::Resume => false,
        };
        if !current {
            self.confirmation = None;
            self.feedback = Some(Feedback::Failed(
                "Tasks changed. Review the selection before trying again.".into(),
            ));
        }
    }

    pub(super) fn confirmation_key(&mut self, key: KeyCode) -> Option<TaskAction> {
        let confirm = self.confirmation.as_mut()?;
        match key {
            KeyCode::Left
            | KeyCode::Right
            | KeyCode::Up
            | KeyCode::Down
            | KeyCode::BackTab
            | KeyCode::Tab => {
                confirm.accepted = !confirm.accepted;
                None
            }
            KeyCode::Esc | KeyCode::Char('n' | 'y') | KeyCode::Enter => {
                self.screen.hits.clear();
                let confirm = self.confirmation.take()?;
                if key == KeyCode::Char('y') || (key == KeyCode::Enter && confirm.accepted) {
                    return Some(self.start_control(confirm.action));
                }
                None
            }
            _ => None,
        }
    }

    pub(super) fn start_control(&mut self, action: AgentTaskAction) -> TaskAction {
        let success = match &action {
            AgentTaskAction::CloseAgent { session_id } => self
                .view
                .as_ref()
                .and_then(|v| {
                    v.tasks
                        .agents
                        .iter()
                        .find(|row| row.session_id == *session_id)
                })
                .map_or_else(
                    || "Agent closed.".into(),
                    |row| format!("Closed {}.", row.title),
                ),
            AgentTaskAction::CloseTerminal(target) => {
                format!("Stopped terminal #{}.", target.execution_id)
            }
            AgentTaskAction::CloseRootTerminals { .. } => {
                "Stopped main conversation terminals.".into()
            }
            AgentTaskAction::Resume => "Background wakes resumed.".into(),
        };
        self.feedback = Some(Feedback::Pending(success));
        TaskAction::Control(action)
    }

    pub(crate) fn control_done(&mut self, result: Result<(), String>) {
        if let Some(Feedback::Pending(success)) = self.feedback.take() {
            self.feedback = Some(match result {
                Ok(()) => Feedback::Success(success),
                Err(error) => Feedback::Failed(error),
            });
        }
    }
}

fn root_targets(
    rows: &AgentBackgroundTasks,
    root: AgentSessionId,
) -> impl Iterator<Item = super::AgentTerminalTarget> + '_ {
    rows.terminals
        .iter()
        .filter(move |row| row.owner == root)
        .map(AgentBackgroundTerminal::target)
}
