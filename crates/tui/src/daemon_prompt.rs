//! The local daemon's version prompt, including recovery before a session can connect.
use crate::app_event::{AppEvent, AppEventSender};
use crate::bottom_pane::{BottomPaneView, ListSelectionView, SelectionItem, SelectionViewParams};
use crate::render::renderable::Renderable;
use ratatui::crossterm::event::{KeyEvent, KeyModifiers};
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::widgets::{Paragraph, Wrap};
use std::sync::mpsc::channel;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DaemonRestart {
    Graceful,
    Force,
}

pub(crate) const WAIT_FOR_WORK: &str =
    "Restart waits for active work to finish, then reconnects this TUI.";
pub(crate) const FORCE_WARNING: &str = "This interrupts active turns and background terminals for all connected clients. Unsaved work may be lost.";

fn header(title: String, message: String) -> Box<dyn Renderable> {
    Box::new(
        Paragraph::new(vec![Line::from(title.bold()), Line::from(message.dim())])
            .wrap(Wrap { trim: true }),
    )
}

pub(crate) fn choices(
    server: &str,
    protocol: Option<u32>,
    pid: u32,
    allow_force: bool,
) -> SelectionViewParams {
    let cli = env!("CARGO_PKG_VERSION");
    let (message, keep) = match protocol {
        Some(version) => (format!("Protocol {version} cannot serve this TUI. Restart waits for active work to finish."), "Leave the daemon running and exit"),
        None => (WAIT_FOR_WORK.into(), "Keep using the running daemon"),
    };
    let mut prompt = SelectionViewParams {
        header: header(format!("Local daemon {server} · CLI {cli}"), message),
        items: vec![
            SelectionItem {
                name: keep.into(),
                dismiss_on_select: true,
                ..Default::default()
            },
            SelectionItem {
                name: format!("Restart daemon with CLI {cli}"),
                actions: vec![Box::new(move |tx| {
                    tx.send(AppEvent::RestartLocalDaemon(pid, DaemonRestart::Graceful))
                })],
                dismiss_on_select: true,
                ..Default::default()
            },
        ],
        footer_hint: Some(crate::key_hint::hint_line(
            "↑/↓ select · enter confirm · esc cancel",
        )),
        ..Default::default()
    };
    if allow_force {
        prompt.items.push(SelectionItem {
            name: format!("Force restart with CLI {cli} and interrupt active work…"),
            actions: vec![Box::new(move |tx| {
                tx.send(AppEvent::ConfirmForceRestart(pid))
            })],
            dismiss_on_select: true,
            ..Default::default()
        });
    }
    prompt
}

pub(crate) fn force_confirmation(pid: u32) -> SelectionViewParams {
    SelectionViewParams {
        header: header(
            "Force restart the local daemon?".into(),
            FORCE_WARNING.into(),
        ),
        items: vec![
            SelectionItem {
                name: "Cancel".into(),
                dismiss_on_select: true,
                ..Default::default()
            },
            SelectionItem {
                name: "Interrupt all work, restart and reconnect".into(),
                actions: vec![Box::new(move |tx| {
                    tx.send(AppEvent::RestartLocalDaemon(pid, DaemonRestart::Force))
                })],
                dismiss_on_select: true,
                ..Default::default()
            },
        ],
        footer_hint: Some(crate::key_hint::hint_line(
            "↑/↓ select · enter confirm · esc cancel",
        )),
        ..Default::default()
    }
}

/// Before protocol negotiation the regular chat cannot host these choices.
pub(crate) struct Recovery {
    pub(crate) view: ListSelectionView,
    actions: std::sync::mpsc::Receiver<AppEvent>,
    sender: AppEventSender,
    server: String,
    protocol: u32,
    pid: u32,
    confirming: bool,
}

pub(crate) enum Decision {
    Waiting,
    Refocus,
    Done(Option<DaemonRestart>),
}

impl Recovery {
    pub(crate) fn new(server: String, protocol: u32, pid: u32) -> Self {
        let (sender, actions) = channel();
        let sender = AppEventSender::new(sender);
        Self {
            view: ListSelectionView::new(
                choices(&server, Some(protocol), pid, true),
                sender.clone(),
            ),
            actions,
            sender,
            server,
            protocol,
            pid,
            confirming: false,
        }
    }

    pub(crate) fn input(&mut self, event: AppEvent) -> Decision {
        match event {
            AppEvent::Key(key, _) => self.view.handle_key_event(key),
            AppEvent::Mouse(mouse) => {
                if let Some(code) = self.view.pointer_key(mouse) {
                    self.view
                        .handle_key_event(KeyEvent::new(code, KeyModifiers::NONE));
                }
            }
            _ => {}
        }
        if !self.view.is_complete() {
            return Decision::Waiting;
        }
        let action = self.actions.try_iter().find(|event| {
            matches!(
                event,
                AppEvent::ConfirmForceRestart(_) | AppEvent::RestartLocalDaemon(..)
            )
        });
        let next = match action {
            Some(AppEvent::ConfirmForceRestart(pid)) => {
                self.confirming = true;
                force_confirmation(pid)
            }
            Some(AppEvent::RestartLocalDaemon(_, mode)) => return Decision::Done(Some(mode)),
            _ if self.confirming => {
                self.confirming = false;
                choices(&self.server, Some(self.protocol), self.pid, true)
            }
            _ => return Decision::Done(None),
        };
        self.view = ListSelectionView::new(next, self.sender.clone());
        Decision::Refocus
    }
}
