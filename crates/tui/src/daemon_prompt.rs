//! The local daemon's version prompt, including recovery before a session can connect.
use crate::app_event::{AppEvent, AppEventSender};
use crate::bottom_pane::{BottomPaneView, ListSelectionView, SelectionItem, SelectionViewParams};
use crate::render::renderable::Renderable;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::sync::mpsc::channel;

pub(crate) fn choices(server: &str, protocol: Option<u32>, pid: u32) -> SelectionViewParams {
    let cli = env!("CARGO_PKG_VERSION");
    let (message, keep) = match protocol {
        Some(version) => (format!("Protocol {version} cannot serve this TUI. Restart waits for active work to finish."), "Leave the daemon running and exit"),
        None => ("The daemon waits for active work to finish, then restarts and reconnects this TUI.".into(), "Keep using the running daemon"),
    };
    SelectionViewParams {
        title: Some(format!("Local daemon {server} · CLI {cli}")),
        subtitle: Some(message),
        items: vec![
            SelectionItem {
                name: keep.into(),
                dismiss_on_select: true,
                ..Default::default()
            },
            SelectionItem {
                name: format!("Restart daemon with CLI {cli}"),
                actions: vec![Box::new(move |tx| {
                    tx.send(AppEvent::RestartLocalDaemon(pid))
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
    let terminal = crate::tui::init().map_err(|e| e.to_string())?;
    let _restore = crate::tui::RestoreOnDrop;
    let mut tui = crate::tui::Tui::new(terminal);
    let (sender, actions) = channel();
    let mut view = ListSelectionView::new(
        choices(server, Some(protocol), pid),
        AppEventSender::new(sender),
    );
    let choice = (|| -> std::io::Result<bool> {
        tui.set_inline_mouse_capture(true)?;
        crate::tui::discard_input();
        while !view.is_complete() {
            tui.draw(u16::MAX, |frame| {
                view.render(frame.area(), frame.buffer_mut())
            })?;
            match event::read()? {
                Event::Key(k) if k.kind != KeyEventKind::Release => {
                    if k.modifiers.contains(KeyModifiers::CONTROL)
                        && matches!(k.code, KeyCode::Char('c' | 'd'))
                    {
                        break;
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
        }
        Ok(actions
            .try_iter()
            .any(|event| matches!(event, AppEvent::RestartLocalDaemon(_))))
    })();
    let left = tui.leave();
    choice
        .and_then(|restart| left.map(|_| restart))
        .map_err(|e| e.to_string())
}
