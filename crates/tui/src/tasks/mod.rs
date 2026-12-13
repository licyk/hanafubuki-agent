//! The background task manager over the Agent's task snapshot and change feed.

mod help;
mod input;
mod links;
mod render;
mod status;

pub(crate) use hanafubuki_agent_client_types::AgentTaskView as TaskView;

use hanafubuki_agent_client_types::{
    AgentBackgroundTerminal, AgentSubagentState, AgentTerminalTarget,
};
use hanafubuki_agent_session_types::AgentSessionId;
use ratatui::layout::Rect;
use uuid::Uuid;

#[derive(Clone, Debug)]
pub(crate) enum TaskAction {
    Leave,
    Open(AgentSessionId),
    CloseAgent(AgentSessionId),
    CloseTerminal(AgentTerminalTarget),
    CloseTerminals,
    Resume,
}

#[derive(Debug)]
pub(crate) enum TasksEvent {
    /// The footer selects a section. A command chooses from the first successful snapshot.
    Open(Option<Section>),
    Read {
        page: Uuid,
        result: Result<TaskView, String>,
    },
    Done {
        page: Uuid,
        result: Result<(), String>,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Section {
    #[default]
    Agents,
    Terminals,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Row(usize),
    Primary,
    Related(links::Related),
    Key(ratatui::crossterm::event::KeyCode),
}

#[derive(Default)]
struct Screen {
    hits: Vec<(Rect, Target)>,
    links: Vec<(links::Related, String)>,
    list: Rect,
    details: Rect,
    split: bool,
    detail_max: usize,
    active: bool,
}

struct Confirmation {
    action: TaskAction,
    question: String,
    accepted: bool,
}

#[derive(Default)]
struct Cursor {
    index: usize,
    first: usize,
}

impl Cursor {
    fn restore<T, K: Eq>(&mut self, old: &[T], new: &[T], key: impl Fn(&T) -> K) -> bool {
        let previous = self.index;
        let found = old.get(previous).and_then(|selected| {
            let id = key(selected);
            new.iter().position(|row| key(row) == id)
        });
        self.index = found.unwrap_or_else(|| previous.min(new.len().saturating_sub(1)));
        let offset = previous.saturating_sub(self.first);
        self.first = self.index.saturating_sub(offset);
        found.is_some()
    }
}

pub(crate) struct Tasks {
    pub(crate) root: AgentSessionId,
    /// The same conversation can be reopened before a previous read returns.
    pub(crate) page: Uuid,
    pub(crate) view: Option<TaskView>,
    screen: Screen,
    section: Section,
    auto_section: bool,
    agents: Cursor,
    terminals: Cursor,
    expanded: bool,
    in_details: bool,
    detail_scroll: usize,
    focus: Option<links::Related>,
    help: Option<usize>,
    confirmation: Option<Confirmation>,
    pub(crate) loading: bool,
    pub(crate) refresh_pending: bool,
    pub(crate) error: Option<String>,
    pub(crate) action_error: Option<String>,
}

impl Tasks {
    pub(crate) fn new(root: AgentSessionId, section: Option<Section>) -> Self {
        Self {
            root,
            page: Uuid::new_v4(),
            view: None,
            screen: Screen::default(),
            section: section.unwrap_or_default(),
            auto_section: section.is_none(),
            agents: Cursor::default(),
            terminals: Cursor::default(),
            expanded: false,
            in_details: false,
            detail_scroll: 0,
            focus: None,
            help: None,
            confirmation: None,
            loading: false,
            refresh_pending: false,
            error: None,
            action_error: None,
        }
    }

    pub(crate) fn ingest(&mut self, result: Result<TaskView, String>) {
        self.loading = false;
        let mut view = match result {
            Ok(view) => view,
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        // Completed executions can retain unread output for a later write_stdin.
        let rows = &mut view.tasks;
        rows.terminals
            .retain(|row| !row.terminal.status.is_terminal() || row.terminal.cleanup_required);
        if std::mem::take(&mut self.auto_section)
            && rows.agents.is_empty()
            && !rows.terminals.is_empty()
        {
            self.section = Section::Terminals;
        }
        if let Some(previous) = &self.view {
            let agents = self
                .agents
                .restore(&previous.tasks.agents, &rows.agents, |row| row.session_id);
            let terminals = self.terminals.restore(
                &previous.tasks.terminals,
                &rows.terminals,
                AgentBackgroundTerminal::target,
            );
            if !(match self.section {
                Section::Agents => agents,
                Section::Terminals => terminals,
            }) {
                self.reset_details();
            }
        }
        if let Some(confirm) = &self.confirmation {
            let current = match confirm.action {
                TaskAction::CloseTerminal(target) => {
                    rows.terminals.iter().any(|row| row.target() == target)
                }
                TaskAction::CloseAgent(id) => rows
                    .agents
                    .iter()
                    .any(|row| row.session_id == id && row.status != AgentSubagentState::Closed),
                TaskAction::CloseTerminals => {
                    rows.terminals.iter().any(|row| row.owner == self.root)
                }
                _ => false,
            };
            if !current {
                self.confirmation = None;
                self.action_error = Some("The selected task is no longer available.".into());
            }
        }
        self.screen.hits.clear();
        if self.len() == 0 {
            self.in_details = false;
        }
        self.view = Some(view);
        self.error = None;
    }

    pub(crate) fn hover_targets(&self) -> impl Iterator<Item = Rect> + '_ {
        self.screen.hits.iter().map(|(area, _)| *area)
    }

    fn cursor(&self) -> &Cursor {
        match self.section {
            Section::Agents => &self.agents,
            Section::Terminals => &self.terminals,
        }
    }

    fn selected(&self) -> usize {
        self.cursor().index
    }

    fn select(&mut self, index: usize) {
        if index == self.selected() {
            return;
        }
        match self.section {
            Section::Agents => self.agents.index = index,
            Section::Terminals => self.terminals.index = index,
        }
        self.reset_details();
    }

    fn reset_details(&mut self) {
        self.screen.links.clear();
        self.focus = None;
        self.expanded = false;
        self.detail_scroll = 0;
    }

    fn can_stop_root(&self) -> bool {
        self.section == Section::Terminals
            && self.view.as_ref().is_some_and(|view| {
                view.tasks
                    .terminals
                    .iter()
                    .any(|row| row.owner == self.root)
            })
    }

    fn can_close(&self) -> bool {
        self.view.as_ref().is_some_and(|view| match self.section {
            Section::Agents => view
                .tasks
                .agents
                .get(self.selected())
                .is_some_and(|agent| agent.status != AgentSubagentState::Closed),
            Section::Terminals => self.selected() < view.tasks.terminals.len(),
        })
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
