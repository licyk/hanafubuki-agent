//! Rows select first, then open. Buttons and shortcuts share the action.

use hanafubuki_agent_session_types::AgentSessionId;
use ratatui::crossterm::event::{KeyCode, KeyEvent, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};

use super::{status::Filter, AgentsCenter, CenterAction, Mode};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Target {
    Extensions,
    Grouping(hanafubuki_agent_settings_types::AgentAgentsGrouping),
    Filter(Filter),
    Row(AgentSessionId),
    Child(AgentSessionId),
    Confirm {
        session: AgentSessionId,
        delete: bool,
        choice: crate::confirmation::Target,
    },
    Submit(AgentSessionId),
    New,
    Stop(AgentSessionId),
    Help,
    Back,
    /// A key a footer control sends, as the help's scroll keys.
    Key(KeyCode),
}

const WHEEL_ROWS: usize = 3;

impl AgentsCenter {
    pub(crate) fn hover_targets(&self, targets: &mut Vec<Rect>) {
        targets.extend(self.layout.controls.iter().map(|(rect, _)| *rect));
        targets.extend(self.divider.region());
    }

    pub(crate) fn cancel_press(&mut self) {
        self.press.cancel();
    }

    pub(crate) fn handle_mouse(&mut self, mouse: MouseEvent) -> Option<CenterAction> {
        if self.browsing() && self.divider.mouse(mouse) {
            self.cancel_press();
            return None;
        }
        if let Some(target) = self.press.click(mouse, &self.layout.controls) {
            self.notice = None;
            return self.activate(target);
        }
        let down = match mouse.kind {
            MouseEventKind::ScrollUp => false,
            MouseEventKind::ScrollDown => true,
            _ => return None,
        };
        let at = Position::new(mouse.column, mouse.row);
        match &mut self.mode {
            Mode::Confirm(confirm)
                if crate::interaction::target_at(&self.layout.controls, at).is_some() =>
            {
                confirm.accept = down
            }
            Mode::Help if self.layout.help.contains(at) => {
                self.help_scroll = step(self.help_scroll, usize::MAX, down);
            }
            Mode::Browse if self.layout.list.contains(at) => {
                let rows = self.rows();
                if !rows.is_empty() {
                    let next = step(self.selected_index(&rows), rows.len() - 1, down);
                    self.selected = Some(rows[next].summary.session_id);
                    self.child_selected = None;
                }
            }
            Mode::Browse if self.layout.details.contains(at) => {
                let root = self.selected_row()?.summary.session_id;
                let children = self.children_of(root);
                if let Some(index) = children
                    .iter()
                    .position(|item| Some(item.session_id) == self.child_selected)
                {
                    let next = step(index, children.len() - 1, down);
                    self.child_selected = Some(children[next].session_id);
                } else if let Some(first) = children.first() {
                    self.child_selected = Some(first.session_id);
                }
            }
            _ => {}
        }
        None
    }

    fn activate(&mut self, target: Target) -> Option<CenterAction> {
        match target {
            Target::Back => return self.handle_key(KeyEvent::from(KeyCode::Esc)),
            Target::Key(code) if self.mode == Mode::Help => {
                return self.handle_key(KeyEvent::from(code))
            }
            Target::Confirm {
                session,
                delete,
                choice,
            } => {
                if let Mode::Confirm(confirm) = &mut self.mode {
                    if (confirm.session_id, confirm.delete) == (session, delete) {
                        let code = match choice {
                            crate::confirmation::Target::Choice(accept) => {
                                confirm.accept = accept;
                                KeyCode::Enter
                            }
                            crate::confirmation::Target::Key(key) => key,
                        };
                        return self.confirm_key(KeyEvent::from(code));
                    }
                }
            }
            Target::Submit(id) => {
                let active = match &self.mode {
                    Mode::Rename { session_id, .. } => Some(*session_id),
                    Mode::Browse if self.child_selected.is_some() => {
                        self.selected_child().map(|s| s.session_id)
                    }
                    Mode::Browse | Mode::Search(_) => {
                        self.selected_row().map(|r| r.summary.session_id)
                    }
                    _ => None,
                };
                if active == Some(id) {
                    return self.handle_key(KeyEvent::from(KeyCode::Enter));
                }
            }
            _ if !self.browsing() => {}
            Target::Help => return self.handle_key(KeyEvent::from(KeyCode::Char('?'))),
            Target::New => return self.session_action(crate::keymap::Action::AgentsNewTask),
            Target::Stop(child) => {
                if self.child_selected == Some(child) {
                    return self.stop_child();
                }
            }
            Target::Grouping(previous) => {
                if self.grouping == previous && self.child_selected.is_none() {
                    return self.session_action(crate::keymap::Action::AgentsToggleGrouping);
                }
            }
            Target::Extensions => return Some(CenterAction::Extensions),
            Target::Filter(filter) => self.set_filter(filter),
            Target::Child(child) => {
                if self.child_selected == Some(child) {
                    return Some(CenterAction::Open(Box::new(self.selected_child()?.clone())));
                }
                self.child_selected = Some(child);
            }
            Target::Row(session) => {
                if self.selected == Some(session) && self.child_selected.is_none() {
                    if self.selected_row()?.summary.session_id == session {
                        return self.open_selected();
                    }
                } else {
                    self.selected = Some(session);
                    self.child_selected = None;
                }
            }
            Target::Key(_) => {}
        }
        None
    }
}

fn step(index: usize, last: usize, down: bool) -> usize {
    if down {
        index.saturating_add(WHEEL_ROWS).min(last)
    } else {
        index.saturating_sub(WHEEL_ROWS)
    }
}
