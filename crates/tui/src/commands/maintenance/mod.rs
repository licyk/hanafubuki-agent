// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

//! Updates and diagnostics stay on the server's settings page throughout a call.

mod render;
#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::sync::Arc;
use std::time::Instant;

use hanafubuki_agent_app_server_protocol::maintenance::MaintenanceReport;
use hanafubuki_agent_settings_types::SettingsGroup;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};

use super::{CommandReply, CommandSpec};
use crate::app_event::{AppCommand, AppEvent, AppEventSender};
use crate::bottom_pane::BottomPaneView;
use crate::settings_center::{Attach, PageOverride};
use crate::{DaemonRestart, TuiMaintenanceAction as Action};

pub(crate) static MAINTENANCE: CommandSpec = CommandSpec {
    name: "maintenance",
    aliases: &[],
    description: "version, updates and diagnostics",
    inline_args: false,
    during_task: false,
    needs_session: false,
    dispatch: |context, _| super::open_settings(context, PAGE.id),
};

pub(super) static PAGE: PageOverride = PageOverride {
    id: "maintenance",
    attach: Attach::Row {
        group: SettingsGroup::Advanced,
        label: "Updates and diagnostics",
        summary: "Check versions, install updates and diagnose the connected server",
    },
    command: &MAINTENANCE,
    open: |context, _| {
        context.show_view(Box::new(View::new(context.app_event_tx())));
        context.send(AppEvent::Maintenance(Event::Open));
    },
};

pub(crate) type Outcome = Result<Arc<MaintenanceReport>, String>;

pub(crate) enum Event {
    Open,
    Run(Action),
    Finished(Action, Outcome, Option<String>),
    Dismiss,
    RestartTui,
    RestartDaemon(DaemonRestart),
}

#[derive(Clone, Debug, Default)]
pub(crate) enum Status {
    #[default]
    Idle,
    Running(Action, Instant),
    Finished(Action, Outcome),
}

#[derive(Clone, Debug)]
pub(crate) struct ServerVersion {
    pub(crate) version: String,
    pub(crate) local: bool,
    pub(crate) restart_pid: Option<u32>,
    pub(crate) allow_force: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Snapshot {
    pub(crate) server: Option<ServerVersion>,
    pub(crate) installed_cli: Option<String>,
    pub(crate) status: Status,
}

pub(crate) const TUI_VERSION: &str = env!("CARGO_PKG_VERSION");

pub(crate) fn newer(version: &str, than: &str) -> bool {
    semver::Version::parse(version)
        .ok()
        .zip(semver::Version::parse(than).ok())
        .is_some_and(|(a, b)| a.cmp_precedence(&b).is_gt())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Next {
    Install,
    RestartTui,
    RestartDaemon(DaemonRestart),
}

impl Snapshot {
    pub(crate) fn local(&self) -> bool {
        self.server.as_ref().is_some_and(|server| server.local)
    }

    pub(crate) fn restart(&self) -> Option<Next> {
        let server = self.server.as_ref().filter(|s| s.local)?;
        if self
            .installed_cli
            .as_ref()
            .is_some_and(|v| newer(v, TUI_VERSION))
        {
            Some(Next::RestartTui)
        } else if server.restart_pid.is_some() && newer(TUI_VERSION, &server.version) {
            Some(Next::RestartDaemon(DaemonRestart::Graceful))
        } else {
            None
        }
    }

    fn follow_up(&self) -> Option<Next> {
        match &self.status {
            Status::Finished(Action::Doctor, _) | Status::Finished(_, Err(_)) => None,
            Status::Finished(action, Ok(report)) if report.code == 0 => {
                if *action == Action::CheckUpdates && report.notice.is_some() {
                    return report
                        .update
                        .as_ref()
                        .is_none_or(|u| u.manual.is_none())
                        .then_some(Next::Install);
                }
                self.restart()
            }
            _ => None,
        }
    }
}

#[derive(Default)]
struct Geometry {
    area: Rect,
    page_height: usize,
    hits: Vec<(Rect, usize)>,
    offset: usize,
    max: usize,
}

struct View {
    tx: AppEventSender,
    snapshot: Snapshot,
    selected: usize,
    confirm: Option<Next>,
    choice: usize,
    geometry: RefCell<Geometry>,
    press: crate::interaction::Press<usize>,
    done: bool,
}

impl View {
    fn new(tx: AppEventSender) -> Self {
        Self {
            tx,
            snapshot: Default::default(),
            selected: 0,
            confirm: None,
            choice: 0,
            geometry: Default::default(),
            press: Default::default(),
            done: false,
        }
    }

    fn send(&self, event: Event) {
        self.tx.send(AppEvent::Maintenance(event));
    }

    fn follow(&mut self, action: Next) {
        self.confirm = Some(action);
        self.choice = 0;
        self.geometry.get_mut().hits.clear();
    }

    fn choices(&self, action: Next) -> &'static [&'static str] {
        match action {
            Next::RestartTui => &["Cancel", "Restart TUI"],
            Next::RestartDaemon(DaemonRestart::Graceful) => {
                if self.snapshot.server.as_ref().is_some_and(|s| s.allow_force) {
                    &["Keep running", "Restart when idle", "Force restart…"]
                } else {
                    &["Keep running", "Restart when idle"]
                }
            }
            Next::RestartDaemon(DaemonRestart::Force) => &["Cancel", "Interrupt all work"],
            Next::Install if self.snapshot.local() => &["Cancel", "Install update"],
            Next::Install => &["Cancel", "Install on server"],
        }
    }

    fn confirm_key(&mut self, action: Next, key: KeyCode) {
        let count = self.choices(action).len();
        match (key, self.choice) {
            (KeyCode::Up | KeyCode::Left, _) => self.choice = (self.choice + count - 1) % count,
            (KeyCode::Down | KeyCode::Right, _) => self.choice = (self.choice + 1) % count,
            (KeyCode::Esc, _) | (KeyCode::Enter, 0) => {
                self.confirm = None;
                self.geometry.get_mut().hits.clear();
                if action == Next::RestartDaemon(DaemonRestart::Force) {
                    self.follow(Next::RestartDaemon(DaemonRestart::Graceful));
                }
            }
            (KeyCode::Enter, 2) => self.follow(Next::RestartDaemon(DaemonRestart::Force)),
            (KeyCode::Enter, _) => {
                self.confirm = None;
                self.send(match action {
                    Next::Install => Event::Run(Action::Update),
                    Next::RestartTui => Event::RestartTui,
                    Next::RestartDaemon(mode) => Event::RestartDaemon(mode),
                });
            }
            _ => {}
        }
    }

    fn activate(&mut self) {
        match self.selected {
            0 => self.send(Event::Run(Action::CheckUpdates)),
            1 => self.follow(Next::Install),
            2 => self.send(Event::Run(Action::Doctor)),
            _ => {
                if let Some(next) = self.snapshot.restart() {
                    self.follow(next);
                }
            }
        }
    }

    fn menu_key(&mut self, key: KeyCode) {
        let count = 3 + usize::from(self.snapshot.restart().is_some());
        match key {
            KeyCode::Down | KeyCode::Char('j') => self.selected = (self.selected + 1) % count,
            KeyCode::Up | KeyCode::Char('k') => self.selected = (self.selected + count - 1) % count,
            KeyCode::Home => self.selected = 0,
            KeyCode::End => self.selected = count - 1,
            KeyCode::Enter => self.activate(),
            KeyCode::Char(c @ '1'..='4') => {
                let index = (c as u8 - b'1') as usize;
                if index < count {
                    self.selected = index;
                    self.activate();
                }
            }
            KeyCode::Esc => self.done = true,
            _ => {}
        }
    }

    fn report_key(&mut self, key: KeyCode, action: Action) {
        match key {
            KeyCode::Esc => self.send(Event::Dismiss),
            KeyCode::Enter => {
                if let Some(next) = self.snapshot.follow_up() {
                    self.follow(next);
                }
            }
            KeyCode::Char('r') => {
                if matches!(
                    self.snapshot.status,
                    Status::Finished(Action::Update, Err(_))
                ) {
                    self.follow(Next::Install);
                } else {
                    self.send(Event::Run(if action == Action::Doctor {
                        action
                    } else {
                        Action::CheckUpdates
                    }));
                }
            }
            KeyCode::Char('y') => {
                if let Status::Finished(_, result) = &self.snapshot.status {
                    let text = match result {
                        Ok(report) => report.output.clone(),
                        Err(error) => error.clone(),
                    };
                    self.tx.send(AppEvent::Command(AppCommand::Copy(text)));
                }
            }
            _ => {
                let geo = self.geometry.get_mut();
                let page = geo.page_height;
                geo.offset = match key {
                    KeyCode::Up | KeyCode::Char('k') => geo.offset.saturating_sub(1),
                    KeyCode::Down | KeyCode::Char('j') => (geo.offset + 1).min(geo.max),
                    KeyCode::PageUp => geo.offset.saturating_sub(page),
                    KeyCode::PageDown => (geo.offset + page).min(geo.max),
                    KeyCode::Home => 0,
                    KeyCode::End => geo.max,
                    _ => geo.offset,
                };
            }
        }
    }
}

impl BottomPaneView for View {
    fn next_deadline(&self) -> Option<Instant> {
        let Status::Running(_, started) = self.snapshot.status else {
            return None;
        };
        Some(started + std::time::Duration::from_secs(started.elapsed().as_secs() + 1))
    }

    fn is_complete(&self) -> bool {
        self.done
    }

    fn captures_keys(&self) -> bool {
        self.confirm.is_some()
    }

    fn settings_hints(&self) -> Vec<crate::footer_hint::KeyHint> {
        use crate::footer_hint::Hint;
        use crate::key_hint::plain;
        let mut hints = Vec::new();
        let mut esc = "back";
        if self.confirm.is_some() {
            hints.push(Hint::keys(
                [("↑", plain(KeyCode::Up)), ("↓", plain(KeyCode::Down))],
                "choose",
                4,
            ));
            hints.push(Hint::keys([("enter", plain(KeyCode::Enter))], "confirm", 8));
            esc = "cancel";
        } else {
            match &self.snapshot.status {
                Status::Idle => {
                    hints.push(Hint::keys(
                        [("↑", plain(KeyCode::Up)), ("↓", plain(KeyCode::Down))],
                        "select",
                        4,
                    ));
                    hints.push(Hint::keys([("enter", plain(KeyCode::Enter))], "run", 8));
                }
                Status::Running(..) => {}
                Status::Finished(action, result) => {
                    let next = self.snapshot.follow_up();
                    if let Some(next) = next {
                        let label = match next {
                            Next::Install => "install…",
                            Next::RestartTui => {
                                esc = "later";
                                "restart TUI…"
                            }
                            Next::RestartDaemon(_) => {
                                esc = "later";
                                "review restart"
                            }
                        };
                        hints.push(Hint::keys([("enter", plain(KeyCode::Enter))], label, 8));
                    }
                    hints.push(Hint::keys(
                        [
                            ("pgup", plain(KeyCode::PageUp)),
                            ("pgdn", plain(KeyCode::PageDown)),
                        ],
                        "scroll",
                        2,
                    ));
                    hints.push(Hint::keys([("y", plain(KeyCode::Char('y')))], "copy", 4));
                    if next.is_none() {
                        let label = if result.is_err() {
                            "retry"
                        } else if *action == Action::Doctor {
                            "rerun"
                        } else {
                            "recheck"
                        };
                        hints.push(Hint::keys([("r", plain(KeyCode::Char('r')))], label, 6));
                    }
                }
            }
        }
        hints.push(Hint::keys([("esc", plain(KeyCode::Esc))], esc, 9));
        hints
    }

    fn hover_targets(&self, out: &mut Vec<Rect>) {
        out.extend(self.geometry.borrow().hits.iter().map(|(rect, _)| *rect));
    }

    fn take_command_reply(&mut self, reply: CommandReply) -> Option<CommandReply> {
        let CommandReply::Maintenance(snapshot) = reply else {
            return Some(reply);
        };
        self.press.cancel();
        self.snapshot = *snapshot;
        self.confirm = None;
        *self.geometry.get_mut() = Geometry::default();
        None
    }

    fn handle_key_event(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        self.press.cancel();
        if let Some(action) = self.confirm {
            self.confirm_key(action, key.code);
            return;
        }
        match self.snapshot.status {
            Status::Idle => self.menu_key(key.code),
            Status::Running(..) => self.done = key.code == KeyCode::Esc,
            Status::Finished(action, _) => self.report_key(key.code, action),
        }
    }

    fn pointer_key(&mut self, mouse: MouseEvent) -> Option<KeyCode> {
        let at = Position::new(mouse.column, mouse.row);
        let geo = self.geometry.get_mut();
        let target = self.press.click(mouse, &geo.hits);
        if !geo.area.contains(at) {
            return None;
        }
        let scrolling =
            self.confirm.is_none() && matches!(self.snapshot.status, Status::Finished(..));
        Some(match mouse.kind {
            MouseEventKind::ScrollUp if scrolling => KeyCode::PageUp,
            MouseEventKind::ScrollDown if scrolling => KeyCode::PageDown,
            MouseEventKind::ScrollUp => KeyCode::Up,
            MouseEventKind::ScrollDown => KeyCode::Down,
            MouseEventKind::Up(_) => {
                let index = target?;
                if self.confirm.is_some() {
                    self.choice = index;
                } else if scrolling {
                    return Some(KeyCode::Enter);
                } else {
                    self.selected = index;
                }
                KeyCode::Enter
            }
            _ => return None,
        })
    }
}
