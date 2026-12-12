//! The background task manager over the Agent's task snapshot and change feed.

mod input;
mod render;

pub(crate) use hanafubuki_agent_client_types::AgentTaskView as TaskView;

use hanafubuki_agent_client_types::AgentBackgroundTerminal;
use hanafubuki_agent_session_types::AgentSessionId;

#[derive(Clone, Debug)]
pub(crate) enum TaskAction {
    Leave,
    Open(AgentSessionId),
    CloseAgent(AgentSessionId),
    CloseTerminal(AgentBackgroundTerminal),
    CloseTerminals,
    Resume,
}

#[derive(Debug)]
pub(crate) enum TasksEvent {
    /// Opens the task manager at a section: the Agents' by default, the
    /// Terminals' when the footer's count of them is clicked.
    Open(Section),
    Read {
        root: AgentSessionId,
        result: Result<TaskView, String>,
    },
    Done {
        root: AgentSessionId,
        result: Result<(), String>,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Section {
    #[default]
    Agents,
    Terminals,
}

#[derive(Clone, Copy)]
enum Target {
    Row(usize),
    Details,
    Key(ratatui::crossterm::event::KeyCode),
}

struct Confirmation {
    action: TaskAction,
    question: String,
    accepted: bool,
}

pub(crate) struct Tasks {
    pub(crate) root: AgentSessionId,
    pub(crate) view: Option<TaskView>,
    hits: std::cell::RefCell<Vec<(ratatui::layout::Rect, Target)>>,
    section: Section,
    selected: usize,
    expanded: bool,
    detail_scroll: u16,
    confirmation: Option<Confirmation>,
    pub(crate) loading: bool,
    pub(crate) refresh_pending: bool,
    pub(crate) error: Option<String>,
    pub(crate) action_error: Option<String>,
}

impl Tasks {
    pub(crate) fn new(root: AgentSessionId, section: Section) -> Self {
        Self {
            root,
            view: None,
            hits: Default::default(),
            section,
            selected: 0,
            expanded: false,
            detail_scroll: 0,
            confirmation: None,
            loading: false,
            refresh_pending: false,
            error: None,
            action_error: None,
        }
    }

    pub(crate) fn ingest(&mut self, result: Result<TaskView, String>) {
        self.loading = false;
        match result {
            Ok(mut view) => {
                // Completed executions can retain unread output for a later write_stdin.
                view.tasks.terminals.retain(|row| {
                    !row.terminal.status.is_terminal() || row.terminal.cleanup_required
                });
                if let Some(Confirmation {
                    action: TaskAction::CloseTerminal(target),
                    ..
                }) = &self.confirmation
                {
                    if !view.tasks.terminals.iter().any(|row| {
                        row.owner == target.owner
                            && row.terminal.execution_id == target.terminal.execution_id
                            && row.terminal.generation == target.terminal.generation
                    }) {
                        self.confirmation = None;
                    }
                }
                self.view = Some(view);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
        self.selected = self.selected.min(self.len().saturating_sub(1));
    }

    fn len(&self) -> usize {
        self.view.as_ref().map_or(0, |view| match self.section {
            Section::Agents => view.tasks.agents.len(),
            Section::Terminals => view.tasks.terminals.len(),
        })
    }
}

#[cfg(test)]
mod tests;
