//! The terminal half of the trajectory plugin. Only this view keeps
//! presentation state. Pages and details always come from its session owner.
mod data;
mod detail;
mod hints;
mod input;
mod navigate;
mod pane;
mod render;
mod search;
mod summary;
mod timeline;

use crate::app_event::{AppEvent, AppEventSender};
use crate::commands::Choice;
use hanafubuki_agent_session_types::trajectory::{
    DetailSection, LiveTurn, RowKind, RowStatus, TrajectoryDetail, TrajectoryDetailRequest,
    TrajectoryKey, TrajectoryPage, TrajectoryPageRequest, TrajectoryRow,
};
use hanafubuki_agent_session_types::{AgentEvent, AgentEventKind, AgentSessionId};
use hanafubuki_agent_ui_host::{ui_plugin, Command, Intent, PluginDef};
use ratatui::layout::Rect;
use std::collections::HashSet;
use std::sync::Arc;
use uuid::Uuid;

pub(crate) const OWNER: &str = "trajectory";
pub(crate) const COMMAND: &str = "trajectory:open";

// A successful tool dispatch can report a failed process. Keep the original
// tool status in the record and show the command outcome in the terminal.
fn display_status(row: &TrajectoryRow) -> Option<RowStatus> {
    match row.status {
        Some(RowStatus::Completed) if row.terminal_exit_code.is_some_and(|code| code != 0) => {
            Some(RowStatus::Failed)
        }
        status => status,
    }
}

pub(crate) fn plugin() -> PluginDef {
    ui_plugin(
        OWNER,
        vec![Command {
            name: "open".into(),
            aliases: Vec::new(),
            description: "Inspect the session timeline, context usage and compactions".into(),
            inline_args: false,
            settings_pages: Vec::new(),
            execute: Arc::new(|_| Ok(Intent::OpenTrajectory)),
        }],
    )
}

#[derive(Clone)]
pub(crate) struct Client {
    pub(crate) session: AgentSessionId,
    pub(crate) backend: Arc<dyn crate::TuiBackend>,
    pub(crate) io: tokio::runtime::Handle,
    pub(crate) events: AppEventSender,
}

pub(crate) enum Event {
    Open(Arc<Choice>),
    Availability(bool),
    ControlLost(AgentSessionId),
    Page(Uuid, Result<Option<TrajectoryPage>, String>),
    Detail(Uuid, Result<Option<Box<detail::Reply>>, String>),
}

/// A fresh id per read also separates two successive views of the same
/// session. A late reply must not revive a previous selection.
struct Pending<Q> {
    id: Uuid,
    abort: tokio::task::AbortHandle,
    query: Q,
}
impl<Q> Drop for Pending<Q> {
    fn drop(&mut self) {
        self.abort.abort();
    }
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    #[default]
    Trajectory,
    Context,
    Compaction,
}

impl Tab {
    const ALL: [Self; 3] = [Self::Trajectory, Self::Context, Self::Compaction];

    fn includes(self, row: &TrajectoryRow) -> bool {
        match self {
            Self::Trajectory => true,
            Self::Context => row.request.is_some(),
            Self::Compaction => row.kind == RowKind::Compaction,
        }
    }
}

struct Entry {
    parent: Option<usize>,
    children: bool,
    row: TrajectoryRow,
    page: Arc<TrajectoryPageRequest>,
}

#[derive(Default)]
struct Layout {
    running: bool,
    body: Rect,
    list: Rect,
    detail: Rect,
    targets: Vec<(Rect, input::Action)>,
}

pub(crate) struct View {
    pub(crate) client: Client,
    pub(crate) choice: Arc<Choice>,
    entries: Vec<Entry>,
    tab: Tab,
    timeline: timeline::Timeline,
    folded: HashSet<TrajectoryKey>,
    search: Option<search::Search>,
    editing: Option<String>,
    help: Option<usize>,
    pointer: Option<ratatui::layout::Position>,
    notice: Option<String>,
    stream: Option<&'static str>,
    visible: Vec<usize>,
    selected: usize,
    top: usize,
    follow: bool,
    recording: bool,
    items_only: bool,
    omitted: bool,
    live: Option<LiveTurn>,
    older: Option<TrajectoryPageRequest>,
    jump: Option<navigate::Jump>,
    loading: Option<Pending<data::Read>>,
    refresh: bool,
    error: Option<String>,
    unavailable: bool,
    done: bool,
    layout: Layout,
    last_frame: Option<(Rect, Tab)>,
    slide: crate::motion::Slide,
    pub(crate) divider: crate::split_pane::Divider,
    press: crate::interaction::Press<input::Action>,
    pub(crate) placement: Option<crate::sidebar_files::ImagePlacement>,
    detail: Option<detail::Inspector>,
}

impl View {
    pub(crate) fn new(client: Client, choice: Arc<Choice>) -> Self {
        let mut view = Self {
            client,
            choice,
            entries: Vec::new(),
            tab: Tab::default(),
            timeline: timeline::Timeline::default(),
            folded: HashSet::new(),
            search: None,
            editing: None,
            help: None,
            pointer: None,
            notice: None,
            stream: None,
            visible: Vec::new(),
            selected: 0,
            top: 0,
            follow: true,
            recording: true,
            items_only: false,
            omitted: false,
            live: None,
            older: None,
            jump: None,
            loading: None,
            refresh: false,
            error: None,
            unavailable: false,
            done: false,
            layout: Layout::default(),
            last_frame: None,
            slide: crate::motion::Slide::default(),
            divider: crate::split_pane::Divider::default(),
            press: crate::interaction::Press::default(),
            placement: None,
            detail: None,
        };
        view.tail();
        view
    }

    pub(crate) fn is_done(&self) -> bool {
        self.done || self.unavailable
    }
    pub(crate) fn unavailable(&self) -> bool {
        self.unavailable
    }

    pub(crate) fn receive(&mut self, event: Event) {
        match event {
            Event::Page(id, result) => self.page_received(id, result),
            Event::Detail(id, result) => self.detail_received(id, result),
            Event::Availability(enabled) => self.unavailable = !enabled,
            Event::ControlLost(id) if self.client.session == id => self.done = true,
            Event::Open(_) | Event::ControlLost(_) => {}
        }
    }

    pub(crate) fn reload(&mut self) {
        let width = self.divider.width;
        *self = Self::new(self.client.clone(), self.choice.clone());
        self.divider.width = width;
    }

    pub(crate) fn invalidate(&mut self) {
        self.refresh = true;
    }

    pub(crate) fn observe(&mut self, event: &AgentEvent) {
        if self.client.session != event.session_id {
            return;
        }
        match &event.kind {
            AgentEventKind::ReasoningDelta { .. } => self.stream = Some("thinking"),
            AgentEventKind::AssistantTextDelta { .. }
            | AgentEventKind::ProposedPlanDelta { .. } => self.stream = Some("writing"),
            AgentEventKind::ToolInputPreview { .. } => self.stream = Some("preparing a call"),
            AgentEventKind::CompactionUpdated { compaction }
                if compaction.status
                    == hanafubuki_agent_session_types::AgentCompactionStatus::Running
                    && compaction.summary.is_some() => {}
            AgentEventKind::TurnStarted { .. }
            | AgentEventKind::SamplingStarted { .. }
            | AgentEventKind::ResponseStarted { .. }
            | AgentEventKind::HistoryCommitted { .. }
            | AgentEventKind::ToolStarted { .. }
            | AgentEventKind::ToolExecutionFinished { .. }
            | AgentEventKind::ToolCompleted { .. }
            | AgentEventKind::ModelRetryScheduled { .. }
            | AgentEventKind::CompactionUpdated { .. }
            | AgentEventKind::ContextCompressed { .. }
            | AgentEventKind::ContextCompressionFailed { .. }
            | AgentEventKind::UserInputRequested { .. }
            | AgentEventKind::ApprovalRequested { .. }
            | AgentEventKind::TurnCompleted { .. }
            | AgentEventKind::TurnFailed { .. }
            | AgentEventKind::TurnCancelled { .. } => {
                self.stream = None;
                self.invalidate();
            }
            _ => {}
        }
    }

    fn selected_entry(&self) -> Option<&Entry> {
        self.entries.get(*self.visible.get(self.selected)?)
    }
    fn key(&self) -> Option<TrajectoryKey> {
        self.selected_entry().map(|x| x.row.key)
    }
    fn reveal(&mut self) {
        self.selected = self.selected.min(self.visible.len().saturating_sub(1));
        if self.layout.list.is_empty() || self.help.is_some() {
            return;
        }
        let height = usize::from(self.layout.list.height);
        self.top = self
            .top
            .min(self.selected)
            .min(self.visible.len().saturating_sub(height));
        if self.selected >= self.top + height {
            self.top = self.selected + 1 - height;
        }
    }
}
