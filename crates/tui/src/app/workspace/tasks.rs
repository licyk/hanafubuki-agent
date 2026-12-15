use std::io::{self, Write};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use hanafubuki_agent_session_types::AgentSessionId;
use ratatui::{backend::Backend, crossterm::event::KeyEvent};

use crate::app::App;
use crate::tasks::{TaskAction, Tasks, TasksEvent};
use crate::tui::Tui;

impl App {
    fn tasks_root(&self) -> Option<AgentSessionId> {
        if self.workspace.second_focused() {
            if let Some(side) = self.active_sidebar_chat() {
                return Some(side);
            }
        }
        self.main_session_id()
    }

    pub(super) fn tasks_event<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        event: TasksEvent,
    ) {
        match event {
            TasksEvent::Open(section) => {
                let Some(root) = self.tasks_root() else {
                    self.chat_widget.show_result(
                        "tasks",
                        crate::history_cell::new_error_event(
                            "Start a conversation before opening /tasks.".into(),
                        ),
                    );
                    return;
                };
                self.enter_alt_screen(tui, true);
                let mut tasks = Tasks::new(root, section);
                tasks.side = self.active_sidebar_chat() == Some(root);
                tasks.divider.width = self.workspace.task_width;
                self.workspace.tasks = Some(tasks);
                self.refresh_tasks(root);
            }
            TasksEvent::Read { page, result } => {
                let Some(tasks) = self
                    .workspace
                    .tasks
                    .as_mut()
                    .filter(|tasks| tasks.page == page && !tasks.leaving())
                else {
                    return;
                };
                let root = tasks.root;
                tasks.ingest(result);
                if std::mem::take(&mut tasks.refresh_pending) {
                    self.refresh_tasks(root);
                }
            }
            TasksEvent::Output { id, result } => {
                if let Some(tasks) = self.workspace.tasks.as_mut() {
                    if let Some(read) = tasks.output_page(id, result) {
                        self.bridge.read_terminal_output(tasks.root, read);
                    }
                }
            }
            TasksEvent::Done { page, result } => {
                self.bridge.send_session_status();
                if let Some(tasks) = self
                    .workspace
                    .tasks
                    .as_mut()
                    .filter(|tasks| tasks.page == page && !tasks.leaving())
                {
                    let root = tasks.root;
                    tasks.control_done(result);
                    self.refresh_tasks(root);
                }
            }
        }
        self.schedule_frame(Instant::now());
    }

    pub(crate) fn refresh_tasks(&mut self, root: AgentSessionId) {
        // Background change events name the parent even for a side task.
        let parent = self.main_session_id();
        let Some(tasks) = self.workspace.tasks.as_mut().filter(|tasks| {
            !tasks.leaving() && (tasks.root == root || (tasks.side && parent == Some(root)))
        }) else {
            return;
        };
        if tasks.loading {
            tasks.refresh_pending = true;
            return;
        }
        tasks.loading = true;
        self.bridge
            .read_tasks(tasks.root, tasks.page, self.bridge.workspace_sender());
    }

    pub(crate) fn handle_tasks_key<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        key: KeyEvent,
    ) {
        let Some(tasks) = self.workspace.tasks.as_mut() else {
            return;
        };
        let root = tasks.root;
        let page = tasks.page;
        let action = tasks.key(key);
        self.workspace.task_width = tasks.divider.width;
        self.apply_tasks_action(tui, root, page, action);
    }

    pub(crate) fn handle_tasks_mouse<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        mouse: ratatui::crossterm::event::MouseEvent,
    ) -> bool {
        let Some(tasks) = self.workspace.tasks.as_mut() else {
            return false;
        };
        let root = tasks.root;
        let page = tasks.page;
        let action = tasks.mouse(mouse);
        self.workspace.task_width = tasks.divider.width;
        self.apply_tasks_action(tui, root, page, action);
        true
    }

    fn apply_tasks_action<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        root: AgentSessionId,
        page: uuid::Uuid,
        action: Option<TaskAction>,
    ) {
        match action {
            Some(TaskAction::Leave) => {
                self.chords.clear();
                if !self
                    .workspace
                    .tasks
                    .as_mut()
                    .is_some_and(Tasks::start_leaving)
                {
                    self.workspace.tasks = None;
                    self.leave_alt_screen(tui);
                }
            }
            Some(TaskAction::Open(child)) => {
                self.chords.clear();
                self.workspace.tasks = None;
                self.leave_alt_screen(tui);
                self.open_child(tui, child);
            }
            Some(TaskAction::ReadOutput(read)) => self.bridge.read_terminal_output(root, read),
            Some(TaskAction::Control(action)) => {
                self.bridge
                    .task_action(root, page, action, self.bridge.workspace_sender())
            }
            None => {}
        }
        self.schedule_frame(Instant::now());
    }

    pub(crate) fn draw_tasks<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
    ) -> io::Result<bool> {
        if self.workspace.tasks.as_ref().is_some_and(|tasks| {
            self.chat_widget.has_blocking_request() || self.tasks_root() != Some(tasks.root)
        }) {
            self.workspace.tasks = None;
            self.chords.clear();
            self.leave_alt_screen(tui);
        }
        let Some(tasks) = self.workspace.tasks.as_mut() else {
            return Ok(false);
        };
        let start = Instant::now();
        let size = tui.terminal.size()?;
        let area = ratatui::layout::Rect::new(0, 0, size.width, size.height);
        tasks.prepare_frame(area, start, Some(tui.terminal.previous_buffer()));
        if tasks.finished() {
            self.workspace.tasks = None;
            self.leave_alt_screen(tui);
            return Ok(true);
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        tui.draw(u16::MAX, |frame| {
            tasks.render_frame(frame.area(), frame.buffer_mut(), now);
            frame.hover_targets.extend(tasks.hover_targets());
        })?;
        if let Some(delay) = tasks.next_frame() {
            self.schedule_frame(start + delay);
        }
        Ok(true)
    }
}
