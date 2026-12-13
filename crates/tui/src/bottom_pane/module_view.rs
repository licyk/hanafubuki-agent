//! A command's view in the bottom pane, run inside `catch_panic`: its key
//! handling and its drawing. A view that panics is done (the pane drops
//! it), draws nothing more, and is reported to the pane's failures, from
//! which the chat turns its command off.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use hanafubuki_agent_foundation::panic::catch_panic;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyEvent;
use ratatui::layout::Rect;

use super::bottom_pane_view::BottomPaneView;
use super::CancellationEvent;
use crate::commands::CommandReply;
use crate::render::renderable::Renderable;

/// A command whose view panicked, and the panic's message.
#[derive(Debug)]
pub(crate) struct ViewFailure {
    pub(crate) command: &'static str,
    pub(crate) message: String,
}

/// Where the pane's command views report their panics; the pane reads it.
pub(super) type ViewFailures = Rc<RefCell<Vec<ViewFailure>>>;

pub(super) struct ModuleView {
    guard: Guard,
    view: Box<dyn BottomPaneView>,
}

impl ModuleView {
    pub(super) fn new(
        command: &'static str,
        view: Box<dyn BottomPaneView>,
        failures: ViewFailures,
    ) -> Self {
        Self {
            guard: Guard {
                command,
                failed: Cell::new(false),
                failures,
            },
            view,
        }
    }
}

impl BottomPaneView for ModuleView {
    fn next_deadline(&self) -> Option<std::time::Instant> {
        self.guard.run(None, || self.view.next_deadline())
    }

    fn on_deadline(&mut self) -> bool {
        self.guard.run(false, || self.view.on_deadline())
    }

    fn settings_hints(&self) -> Vec<crate::footer_hint::Hint<ratatui::crossterm::event::KeyCode>> {
        self.guard.run(Vec::new(), || self.view.settings_hints())
    }

    fn hover_targets(&self, out: &mut Vec<ratatui::layout::Rect>) {
        self.guard.run((), || self.view.hover_targets(out));
    }

    fn pointer_key(
        &mut self,
        mouse: ratatui::crossterm::event::MouseEvent,
    ) -> Option<ratatui::crossterm::event::KeyCode> {
        self.guard.run(None, || self.view.pointer_key(mouse))
    }

    fn handle_key_event(&mut self, key_event: KeyEvent) {
        self.guard.run((), || self.view.handle_key_event(key_event));
    }

    fn report_request(&self) -> Option<uuid::Uuid> {
        self.view.report_request()
    }

    fn is_report(&self) -> bool {
        self.view.is_report()
    }

    fn is_complete(&self) -> bool {
        self.guard.failed.get() || self.guard.run(true, || self.view.is_complete())
    }

    fn handle_paste(&mut self, pasted: String) -> bool {
        self.guard.run(true, || self.view.handle_paste(pasted))
    }

    /// A view that panics on a reply took it: it is dropped.
    fn take_command_reply(&mut self, reply: CommandReply) -> Option<CommandReply> {
        self.guard.run(None, || self.view.take_command_reply(reply))
    }

    /// A view that panics on Ctrl-C took the key: it is dropped.
    fn on_ctrl_c(&mut self) -> CancellationEvent {
        self.guard
            .run(CancellationEvent::Handled, || self.view.on_ctrl_c())
    }

    fn command(&self) -> Option<&'static str> {
        Some(self.guard.command)
    }

    fn captures_keys(&self) -> bool {
        self.guard.run(false, || self.view.captures_keys())
    }
}

impl Renderable for ModuleView {
    fn render(&self, area: Rect, buf: &mut Buffer) {
        self.guard.run((), || self.view.render(area, buf));
    }

    fn desired_height(&self, width: u16) -> u16 {
        self.guard.run(0, || self.view.desired_height(width))
    }

    fn cursor_pos(&self, area: Rect) -> Option<(u16, u16)> {
        self.guard.run(None, || self.view.cursor_pos(area))
    }
}

struct Guard {
    command: &'static str,
    failed: Cell<bool>,
    failures: ViewFailures,
}

impl Guard {
    /// `call`'s result; `fallback` once the view has panicked, in `call` or
    /// before.
    fn run<R>(&self, fallback: R, call: impl FnOnce() -> R) -> R {
        if self.failed.get() {
            return fallback;
        }
        match catch_panic(call) {
            Ok(result) => result,
            Err(message) => {
                self.failed.set(true);
                self.failures.borrow_mut().push(ViewFailure {
                    command: self.command,
                    message,
                });
                fallback
            }
        }
    }
}

impl super::BottomPane {
    /// Shows a list to pick from over the composer, as `command`'s view.
    pub(crate) fn show_command_selection_view(
        &mut self,
        command: &'static str,
        params: super::SelectionViewParams,
    ) {
        self.show_selection_via(command, params, self.app_event_tx.for_selection());
    }

    pub(crate) fn show_selection_via(
        &mut self,
        command: &'static str,
        params: super::SelectionViewParams,
        tx: crate::app_event::AppEventSender,
    ) {
        let view = super::ListSelectionView::new(params, tx);
        self.push_view(Box::new(ModuleView::new(
            command,
            Box::new(view),
            self.view_failures.clone(),
        )));
    }

    /// Shows `view` over the composer, as `command`'s, in place of the
    /// command's view already open.
    pub(crate) fn show_command_view(
        &mut self,
        command: &'static str,
        view: Box<dyn BottomPaneView>,
    ) {
        self.view_stack
            .retain(|open| open.command() != Some(command));
        self.push_report(command, view);
    }

    pub(crate) fn has_blocking_request(&self) -> bool {
        self.view_stack.iter().any(|view| view.command().is_none())
    }

    pub(crate) fn discard_reports(&mut self) {
        self.view_stack.retain(|v| !v.is_report());
    }

    pub(crate) fn report_request(&self, name: &str) -> Option<uuid::Uuid> {
        self.view_stack
            .iter()
            .rev()
            .find(|v| v.command() == Some(name))
            .and_then(|v| v.report_request())
    }

    pub(crate) fn report_open(&self) -> bool {
        self.active_view().is_some_and(|v| v.is_report())
    }

    pub(crate) fn push_report(&mut self, command: &'static str, view: Box<dyn BottomPaneView>) {
        if view.is_report() {
            self.view_stack
                .retain(|old| old.command() != Some(command) || !old.is_report());
            let at = self
                .view_stack
                .iter()
                .position(|v| v.command().is_none())
                .unwrap_or(self.view_stack.len());
            self.view_stack.insert(
                at,
                Box::new(ModuleView::new(command, view, self.view_failures.clone())),
            );
            self.request_redraw();
        } else {
            self.push_view(Box::new(ModuleView::new(
                command,
                view,
                self.view_failures.clone(),
            )));
        }
    }

    /// Whether a view of `command` is open.
    pub(crate) fn has_command_view(&self, command: &str) -> bool {
        self.view_stack
            .iter()
            .any(|view| view.command() == Some(command))
    }

    pub(crate) fn close_command_views(&mut self, command: &str) {
        self.view_stack.retain_mut(|view| {
            if view.command() != Some(command) {
                return true;
            }
            view.on_ctrl_c();
            false
        });
        if self.view_stack.is_empty() {
            self.on_active_view_complete();
        }
        self.request_redraw();
    }

    /// `command`'s view, when it is the one open (the settings center
    /// shows it as its page).
    pub(crate) fn command_view(&self, command: &str) -> Option<&dyn BottomPaneView> {
        self.active_view()
            .filter(|view| view.command() == Some(command))
    }

    /// Hands `reply` to `command`'s latest view; it comes back when no
    /// view of the command takes it.
    pub(crate) fn offer_command_reply(
        &mut self,
        command: &'static str,
        reply: CommandReply,
    ) -> Option<CommandReply> {
        let Some(view) = self
            .view_stack
            .iter_mut()
            .rev()
            .find(|view| view.command() == Some(command))
        else {
            return Some(reply);
        };
        let left = view.take_command_reply(reply);
        self.remove_completed_views();
        self.request_redraw();
        left
    }
}
