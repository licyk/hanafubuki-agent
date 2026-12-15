//! The background task manager over the Agent's task snapshot and change feed.

mod control;
mod help;
mod input;
mod links;
mod output;
mod render;
mod status;
mod transition;

pub(crate) use hanafubuki_agent_client_types::AgentTaskView as TaskView;

use control::{Confirmation, Feedback};
use hanafubuki_agent_client_types::{
    AgentBackgroundTerminal, AgentTaskAction, AgentTerminalTarget,
};
use hanafubuki_agent_session_types::AgentSessionId;
pub(crate) use output::OutputRead;
use ratatui::layout::Rect;
use uuid::Uuid;

#[derive(Debug)]
pub(crate) enum TaskAction {
    Leave,
    Open(AgentSessionId),
    Control(AgentTaskAction),
    ReadOutput(OutputRead),
}

#[derive(Debug)]
pub(crate) enum TasksEvent {
    /// The footer selects a section. A command chooses from the first successful snapshot.
    Open(Option<Section>),
    Read {
        page: Uuid,
        result: Result<TaskView, String>,
    },
    Output {
        id: Uuid,
        result: Result<Option<hanafubuki_agent_execution::AgentExecutionOutput>, String>,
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
    /// A breadcrumb above the open output, at its place in the trail.
    Ancestor(usize),
    Row(usize),
    Primary,
    Related(links::Related),
    Key(ratatui::crossterm::event::KeyCode),
}

#[derive(Default)]
struct Screen {
    hits: Vec<(Rect, Target)>,
    links: Vec<(links::Related, String)>,
    body: Rect,
    list: Rect,
    details: Rect,
    split: bool,
    detail_max: usize,
    active: bool,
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
    pub(crate) side: bool,
    /// The same conversation can be reopened before a previous read returns.
    pub(crate) page: Uuid,
    pub(crate) view: Option<TaskView>,
    screen: Screen,
    motion: transition::Transitions,
    pub(crate) divider: crate::split_pane::Divider,
    press: crate::interaction::Press<(Target, Option<links::Related>)>,
    section: Section,
    auto_section: bool,
    agents: Cursor,
    terminals: Cursor,
    output: Option<output::Output>,
    in_details: bool,
    detail_scroll: usize,
    detail_layout: Option<render::details::Details>,
    focus: Option<links::Related>,
    help: Option<usize>,
    confirmation: Option<Confirmation>,
    pub(crate) loading: bool,
    pub(crate) refresh_pending: bool,
    pub(crate) error: Option<String>,
    feedback: Option<Feedback>,
}

impl Tasks {
    pub(crate) fn new(root: AgentSessionId, section: Option<Section>) -> Self {
        Self {
            root,
            page: Uuid::new_v4(),
            side: false,
            view: None,
            screen: Screen::default(),
            motion: Default::default(),
            divider: Default::default(),
            press: Default::default(),
            section: section.unwrap_or_default(),
            auto_section: section.is_none(),
            agents: Cursor::default(),
            terminals: Cursor::default(),
            output: None,
            in_details: false,
            detail_scroll: 0,
            detail_layout: None,
            focus: None,
            help: None,
            confirmation: None,
            loading: false,
            refresh_pending: false,
            error: None,
            feedback: None,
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
        let rows = &mut view.tasks;
        rows.terminals.retain(|row| row.terminal.is_task());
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
        self.validate_confirmation(rows);
        self.screen.hits.clear();
        if let Some(layout) = self.detail_layout.as_mut() {
            layout.invalidate();
        }
        self.view = Some(view);
        if self.len() == 0 {
            self.in_details = false;
        }
        self.error = None;
    }

    pub(crate) fn hover_targets(&self) -> impl Iterator<Item = Rect> + '_ {
        self.screen
            .hits
            .iter()
            .map(|(area, _)| *area)
            .chain(self.divider.region())
    }

    pub(crate) fn can_resize(&self) -> bool {
        self.help.is_none()
            && self.confirmation.is_none()
            && self.output.is_none()
            && self.divider.visible()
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
        self.detail_scroll = 0;
        self.detail_layout = None;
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
