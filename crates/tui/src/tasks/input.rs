use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind};

use super::{Confirmation, Section, TaskAction, Tasks};

impl Tasks {
    pub(crate) fn key(&mut self, key: KeyEvent) -> Option<TaskAction> {
        if key.kind == KeyEventKind::Release {
            return None;
        }
        if let Some(confirm) = &mut self.confirmation {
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
        let selected = self.selected();
        match key.code {
            KeyCode::Esc if self.in_details => self.in_details = false,
            KeyCode::Esc => return Some(TaskAction::Leave),
            KeyCode::Left => self.select_section(Section::Agents),
            KeyCode::Right => self.select_section(Section::Terminals),
            KeyCode::Tab | KeyCode::BackTab => self.select_section(match self.section {
                Section::Agents => Section::Terminals,
                Section::Terminals => Section::Agents,
            }),
            KeyCode::Up | KeyCode::Char('k') => self.select(selected.saturating_sub(1)),
            KeyCode::Down | KeyCode::Char('j') => {
                self.select((selected + 1).min(self.len().saturating_sub(1)))
            }
            KeyCode::PageDown => {
                self.detail_scroll = (self.detail_scroll + usize::from(self.screen.details.height))
                    .min(self.screen.detail_max)
            }
            KeyCode::PageUp => {
                self.detail_scroll = self
                    .detail_scroll
                    .saturating_sub(usize::from(self.screen.details.height))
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
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
                if self.confirmation.is_some() =>
            {
                self.confirmation.as_mut()?.accepted = mouse.kind == MouseEventKind::ScrollDown;
                return None;
            }
            MouseEventKind::Down(MouseButton::Left) => match target? {
                super::Target::Key(key) => key,
                super::Target::Row(index) => {
                    self.select(index);
                    return None;
                }
            },
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let down = mouse.kind == MouseEventKind::ScrollDown;
                if self
                    .screen
                    .details
                    .contains((mouse.column, mouse.row).into())
                {
                    self.detail_scroll = if down {
                        (self.detail_scroll + 1).min(self.screen.detail_max)
                    } else {
                        self.detail_scroll.saturating_sub(1)
                    };
                    return None;
                }
                if down {
                    KeyCode::Down
                } else {
                    KeyCode::Up
                }
            }
            _ => return None,
        };
        self.key(KeyEvent::new(key, KeyModifiers::NONE))
    }

    fn select_section(&mut self, section: Section) {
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
        self.confirmation = Some(Confirmation {
            action,
            question,
            accepted: false,
        });
    }
}
