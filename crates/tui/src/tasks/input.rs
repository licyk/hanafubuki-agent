use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind};

use super::{AgentTaskAction, Section, Target, TaskAction, Tasks};

impl Tasks {
    pub(crate) fn key(&mut self, key: KeyEvent) -> Option<TaskAction> {
        if key.kind == KeyEventKind::Release || self.leaving() {
            return None;
        }
        self.press.cancel();
        self.divider.cancel_drag();
        if self.can_resize() {
            if let Some(change) = crate::split_pane::Resize::of(&key) {
                self.divider.adjust(change);
                return None;
            }
        }
        if self.confirmation.is_some() {
            return self.confirmation_key(key.code);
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
        if !self.busy() {
            self.feedback = None;
        }
        if self.output.is_some() && key.code != KeyCode::Char('?') {
            self.output_key(key.code);
            return None;
        }
        let selected = self.selected();
        match key.code {
            KeyCode::Char('?') => {
                self.help = Some(0);
                self.screen.hits.clear();
            }
            KeyCode::Esc if self.focus.is_some() => self.focus = None,
            KeyCode::Esc if self.single_detail() => self.in_details = false,
            KeyCode::Esc => return Some(TaskAction::Leave),
            KeyCode::Left => self.select_section(Section::Agents),
            KeyCode::Right => self.select_section(Section::Terminals),
            KeyCode::Tab | KeyCode::BackTab => self.select_section(match self.section {
                Section::Agents => Section::Terminals,
                Section::Terminals => Section::Agents,
            }),
            KeyCode::Char('[' | ']') => self.cycle_link(key.code == KeyCode::Char('[')),
            KeyCode::Up | KeyCode::Char('k') if !self.single_detail() => {
                self.select(selected.saturating_sub(1))
            }
            KeyCode::Down | KeyCode::Char('j') if !self.single_detail() => {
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
            KeyCode::Char('r') if self.can_resume() => {
                return Some(self.start_control(AgentTaskAction::Resume))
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
            KeyCode::Enter => return self.open_output(),
            KeyCode::Char('x') if self.can_close() => self.confirm_close(false),
            KeyCode::Char('X') if self.can_stop_root() => self.confirm_close(true),
            _ => {}
        }
        None
    }

    pub(crate) fn mouse(
        &mut self,
        mouse: ratatui::crossterm::event::MouseEvent,
    ) -> Option<TaskAction> {
        use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEventKind};
        if self.leaving() {
            return None;
        }
        if self.can_resize() && self.divider.mouse(mouse) {
            self.press.cancel();
            return None;
        }
        let point = (mouse.column, mouse.row).into();
        let hit = crate::interaction::target_at(&self.screen.hits, point).copied();
        let target = match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) | MouseEventKind::Up(MouseButton::Left) => {
                hit.map(|target| (target, self.action_owner(target)))
            }
            _ => None,
        };
        let click = self.press.update(mouse, target);
        let key = match mouse.kind {
            MouseEventKind::Up(MouseButton::Left) => match click?.0 {
                Target::Ancestor(_) => {
                    // The list is where both ancestors of an output live.
                    self.output_key(KeyCode::Esc);
                    return None;
                }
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
                    if hit.is_some() {
                        confirm.accepted = down;
                    }
                    return None;
                }
                if self.help.is_some() && !self.screen.details.contains(point) {
                    return None;
                }
                let key = if down { KeyCode::Down } else { KeyCode::Up };
                if self.output.is_some() && self.help.is_none() {
                    if self.screen.details.contains(point) {
                        self.output_key(key);
                    }
                    return None;
                }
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

    fn action_owner(&self, target: Target) -> Option<super::links::Related> {
        use super::links::Related;
        if let Some(output) = &self.output {
            return Some(Related::Terminal(output.target));
        }
        let index = match target {
            Target::Row(index) => index,
            Target::Related(task) => return Some(task),
            _ => self.selected(),
        };
        let rows = &self.view.as_ref()?.tasks;
        match self.section {
            Section::Agents => rows.agents.get(index).map(|r| Related::Agent(r.session_id)),
            Section::Terminals => rows
                .terminals
                .get(index)
                .map(|r| Related::Terminal(r.target())),
        }
    }

    pub(super) fn select_section(&mut self, section: Section) {
        self.auto_section = false;
        if self.section != section {
            self.section = section;
            self.in_details = false;
            self.reset_details();
        }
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
