use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind};

use super::{Confirmation, Section, Target, TaskAction, Tasks};

impl Tasks {
    pub(crate) fn key(&mut self, key: KeyEvent) -> Option<TaskAction> {
        if key.kind == KeyEventKind::Release {
            return None;
        }
        if let Some(confirm) = &mut self.confirmation {
            if matches!(
                key.code,
                KeyCode::Enter | KeyCode::Char('y' | 'n') | KeyCode::Esc
            ) {
                self.screen.hits.clear();
            }
            match key.code {
                KeyCode::Esc | KeyCode::Char('n') => self.confirmation = None,
                KeyCode::Left
                | KeyCode::Right
                | KeyCode::Up
                | KeyCode::Down
                | KeyCode::BackTab
                | KeyCode::Tab => confirm.accepted = !confirm.accepted,
                KeyCode::Char('y') => return self.confirmation.take().map(|c| c.action),
                KeyCode::Enter if confirm.accepted => {
                    return self.confirmation.take().map(|c| c.action)
                }
                KeyCode::Enter => self.confirmation = None,
                _ => {}
            }
            return None;
        }
        let page = usize::from(self.screen.details.height).max(1);
        if let Some(scroll) = &mut self.help {
            match key.code {
                KeyCode::Esc | KeyCode::Char('?') => {
                    self.help = None;
                    self.screen.hits.clear();
                }
                code => scroll_text(scroll, code, page, self.screen.detail_max),
            }
            return None;
        }
        let selected = self.selected();
        match key.code {
            KeyCode::Char('?') => {
                self.help = Some(0);
                self.screen.hits.clear();
            }
            KeyCode::Esc if self.focus.is_some() => self.focus = None,
            KeyCode::Esc if self.in_details => self.in_details = false,
            KeyCode::Esc => return Some(TaskAction::Leave),
            KeyCode::Left => self.select_section(Section::Agents),
            KeyCode::Right => self.select_section(Section::Terminals),
            KeyCode::Tab | KeyCode::BackTab => self.select_section(match self.section {
                Section::Agents => Section::Terminals,
                Section::Terminals => Section::Agents,
            }),
            KeyCode::Char('[' | ']') => self.cycle_link(key.code == KeyCode::Char('[')),
            KeyCode::Up | KeyCode::Char('k') if !self.in_details => {
                self.select(selected.saturating_sub(1))
            }
            KeyCode::Down | KeyCode::Char('j') if !self.in_details => {
                self.select((selected + 1).min(self.len().saturating_sub(1)))
            }
            KeyCode::PageUp | KeyCode::PageDown | KeyCode::Home | KeyCode::End
                if self.screen.details.is_empty() =>
            {
                let per_page = usize::from(self.screen.list.height / 2).max(1);
                let mut index = selected;
                scroll_text(&mut index, key.code, per_page, self.len().saturating_sub(1));
                self.select(index);
            }
            KeyCode::Up
            | KeyCode::Down
            | KeyCode::Char('k' | 'j')
            | KeyCode::PageUp
            | KeyCode::PageDown
            | KeyCode::Home
            | KeyCode::End => {
                self.focus = None;
                scroll_text(
                    &mut self.detail_scroll,
                    key.code,
                    page,
                    self.screen.detail_max,
                );
            }
            KeyCode::Char('r')
                if self.view.as_ref().is_some_and(|view| {
                    matches!(
                        view.tasks.wake,
                        hanafubuki_agent_client_types::AgentWakeState::Paused { .. }
                    )
                }) =>
            {
                return Some(TaskAction::Resume)
            }
            KeyCode::Enter if self.focus.is_some() => self.jump(self.focus?),
            KeyCode::Enter if self.len() == 0 => {}
            KeyCode::Enter
                if !self.screen.split && !self.in_details && self.screen.list.height > 0 =>
            {
                self.in_details = true;
            }
            KeyCode::Enter if self.section == Section::Agents => {
                return self
                    .view
                    .as_ref()?
                    .tasks
                    .agents
                    .get(self.selected())
                    .map(|agent| TaskAction::Open(agent.session_id));
            }
            KeyCode::Enter => {
                self.expanded = !self.expanded;
                self.detail_scroll = 0;
            }
            KeyCode::Char('x') if self.can_close() => self.confirm_close(),
            KeyCode::Char('X') if self.can_stop_root() => {
                self.screen.hits.clear();
                self.confirmation = Some(Confirmation {
                    action: TaskAction::CloseTerminals,
                    question: "Stop every terminal of this conversation? Its agent is told.".into(),
                    accepted: false,
                });
            }
            _ => {}
        }
        None
    }

    pub(crate) fn mouse(
        &mut self,
        mouse: ratatui::crossterm::event::MouseEvent,
    ) -> Option<TaskAction> {
        use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEventKind};
        let target = self
            .screen
            .hits
            .iter()
            .find(|(rect, _)| rect.contains((mouse.column, mouse.row).into()))
            .map(|(_, target)| *target);
        let key = match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => match target? {
                Target::Key(key) => key,
                Target::Primary => {
                    self.focus = None;
                    KeyCode::Enter
                }
                Target::Row(index) => {
                    self.focus = None;
                    self.select(index);
                    return None;
                }
                Target::Related(task) => {
                    self.jump(task);
                    return None;
                }
            },
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let down = mouse.kind == MouseEventKind::ScrollDown;
                if let Some(confirm) = &mut self.confirmation {
                    confirm.accepted = down;
                    return None;
                }
                let point = (mouse.column, mouse.row).into();
                let key = if down { KeyCode::Down } else { KeyCode::Up };
                if self.help.is_none() && self.screen.details.contains(point) {
                    self.focus = None;
                    scroll_text(&mut self.detail_scroll, key, 1, self.screen.detail_max);
                    return None;
                }
                if self.help.is_none() && !self.screen.list.contains(point) {
                    return None;
                }
                key
            }
            _ => return None,
        };
        self.key(KeyEvent::new(key, KeyModifiers::NONE))
    }

    pub(super) fn select_section(&mut self, section: Section) {
        self.auto_section = false;
        if self.section != section {
            self.section = section;
            self.in_details = false;
            self.reset_details();
        }
    }

    fn confirm_close(&mut self) {
        let Some(view) = &self.view else {
            return;
        };
        let (action, question) = match self.section {
            Section::Agents => {
                let Some(agent) = view.tasks.agents.get(self.selected()) else {
                    return;
                };
                let children = view
                    .tasks
                    .agents
                    .iter()
                    .filter(|child| child.parent_session_id == agent.session_id)
                    .count();
                (
                    TaskAction::CloseAgent(agent.session_id),
                    format!(
                        "Close {} and its {children} sub-agents? Its parent is told it was closed.",
                        agent.title
                    ),
                )
            }
            Section::Terminals => {
                let Some(terminal) = view.tasks.terminals.get(self.selected()) else {
                    return;
                };
                (
                    TaskAction::CloseTerminal(terminal.target()),
                    format!(
                        "Close terminal #{}? Its agent is told it was stopped.",
                        terminal.terminal.execution_id.value()
                    ),
                )
            }
        };
        self.screen.hits.clear();
        self.confirmation = Some(Confirmation {
            action,
            question,
            accepted: false,
        });
    }
}

pub(super) fn scroll_text(scroll: &mut usize, key: KeyCode, page: usize, max: usize) {
    *scroll = match key {
        KeyCode::Up | KeyCode::Char('k') => scroll.saturating_sub(1),
        KeyCode::Down | KeyCode::Char('j') => scroll.saturating_add(1),
        KeyCode::PageDown => scroll.saturating_add(page),
        KeyCode::PageUp => scroll.saturating_sub(page),
        KeyCode::Home => 0,
        KeyCode::End => max,
        _ => return,
    }
    .min(max);
}
