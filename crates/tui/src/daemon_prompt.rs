//! The local daemon's version prompt, including recovery before a session can connect.
use crate::app_event::{AppEvent, AppEventSender};
use crate::bottom_pane::{BottomPaneView, ListSelectionView, SelectionItem, SelectionViewParams};
use crate::render::renderable::Renderable;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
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

/// Asks before replacing an older local daemon whose protocol cannot open the chat.
pub fn confirm_daemon_recovery(server: &str, protocol: u32, pid: u32) -> Result<bool, String> {
    recovery(server, protocol, pid, false).map(|choice| choice.is_some())
}

/// Only returns Force after a second explicit selection.
pub fn daemon_recovery_choice(
    server: &str,
    protocol: u32,
    pid: u32,
) -> Result<Option<DaemonRestart>, String> {
    recovery(server, protocol, pid, true)
}

fn recovery(
    server: &str,
    protocol: u32,
    pid: u32,
    allow_force: bool,
) -> Result<Option<DaemonRestart>, String> {
    let _restore = crate::tui::init().map_err(|e| e.to_string())?;
    let terminal = crate::tui::terminal(false).map_err(|e| e.to_string())?;
    let mut tui = crate::tui::Tui::new(terminal);
    let (sender, actions) = channel();
    let mut view = ListSelectionView::new(
        choices(server, Some(protocol), pid, allow_force),
        AppEventSender::new(sender.clone()),
    );
    let choice = (|| -> std::io::Result<Option<DaemonRestart>> {
        tui.set_inline_mouse_capture(true)?;
        crate::tui::discard_input();
        loop {
            tui.draw(u16::MAX, |frame| {
                view.render(frame.area(), frame.buffer_mut())
            })?;
            match event::read()? {
                Event::Key(k) if k.kind != KeyEventKind::Release => {
                    if k.modifiers.contains(KeyModifiers::CONTROL)
                        && matches!(k.code, KeyCode::Char('c' | 'd'))
                    {
                        return Ok(None);
                    }
                    view.handle_key_event(k);
                }
                Event::Mouse(mouse) => {
                    if let Some(code) = view.pointer_key(mouse) {
                        view.handle_key_event(KeyEvent::new(code, KeyModifiers::NONE));
                    }
                }
                _ => {}
            }
            if view.is_complete() {
                match actions.try_iter().find(|event| {
                    matches!(
                        event,
                        AppEvent::ConfirmForceRestart(_) | AppEvent::RestartLocalDaemon(..)
                    )
                }) {
                    Some(AppEvent::ConfirmForceRestart(pid)) => {
                        view = ListSelectionView::new(
                            force_confirmation(pid),
                            AppEventSender::new(sender.clone()),
                        )
                    }
                    Some(AppEvent::RestartLocalDaemon(_, mode)) => return Ok(Some(mode)),
                    _ => return Ok(None),
                }
            }
        }
    })();
    let left = tui.leave();
    choice
        .and_then(|restart| left.map(|_| restart))
        .map_err(|e| e.to_string())
}
