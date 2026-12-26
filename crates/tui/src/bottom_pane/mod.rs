// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

//! The bottom pane is the interactive footer of the chat UI.
//!
//! The pane owns the [`ChatComposer`] (editable prompt input, with its slash-command and file
//! popups), the messages waiting above it ([`PendingInput`]) and a stack of transient
//! [`BottomPaneView`]s (the approval and question modals, the selection lists of `/model` and
//! `/mode`) that temporarily replace the composer for focused interactions.
//!
//! Input routing is layered: `BottomPane` decides which local surface receives a key (view vs
//! composer), while higher-level intent such as "interrupt" or "quit" is decided by the parent
//! widget (`ChatWidget`). This split matters for Ctrl+C/Ctrl+D: the bottom pane gives the active
//! view the first chance to consume Ctrl+C (typically to dismiss itself), and `ChatWidget` may
//! treat an unhandled Ctrl+C as an interrupt or as the first press of a double-press quit
//! shortcut.
//!
//! Some UI is time-based rather than input-based, such as the transient "press again to quit"
//! hint. The pane schedules redraws so those hints can expire even when the UI is otherwise idle.

mod actions;
mod approval_overlay;
mod bottom_pane_view;
mod chat_composer;
mod chat_composer_history;
mod command_popup;
mod command_scope;
pub(crate) mod footer;
mod form;
mod list_selection_view;
mod loading_line;
pub(crate) mod mentions;
mod menu_view;
mod module_view;
mod multi_select_picker;
mod paste_burst;
mod pending_input_preview;
mod popup_consts;
mod request_user_input;
mod scroll_state;
mod selection_popup_common;
pub(crate) mod skill_popup;
mod textarea;

use std::time::Duration;

use hanafubuki_agent_approval::{ApprovalRequest, ApprovalRequestId};
use hanafubuki_agent_session_types::{
    AgentReasoningSnapshot, AgentUserInputRequest, AgentUserInputRequestId,
};
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyCode;
use ratatui::crossterm::event::KeyEvent;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Line;

use crate::app_event::{AppEvent, AppEventSender, Op};

use crate::file_search::FileMatch;
use crate::key_hint;
use crate::key_hint::KeyBinding;
use crate::keymap::{self, Action};
use crate::render::renderable::FlexRenderable;
use crate::render::renderable::Renderable;
use crate::render::renderable::RenderableItem;
use crate::status_indicator_widget::StatusIndicatorWidget;
use crate::tui::FrameRequester;
use crate::user_message::UserMessage;
pub(crate) use actions::ActionButtons;
use approval_overlay::ApprovalOverlay;
pub(crate) use bottom_pane_view::BottomPaneView;
use chat_composer::ChatComposer;
pub(crate) use chat_composer::{Access, InlineInput, StartupDraft};
pub(crate) use footer::{FooterTarget, Overflow};
pub(crate) use form::{FieldId, FormEvent, FormItem, FormView, TextField};
pub(crate) use list_selection_view::{ListSelectionView, SelectionItem, SelectionViewParams};
pub(crate) use loading_line::LoadingLine;
pub(crate) use menu_view::{MenuKey, MenuModel, MenuView};
pub(crate) use module_view::ViewFailure;
use module_view::ViewFailures;
pub(crate) use multi_select_picker::{MultiSelectItem, MultiSelectPicker};
use paste_burst::PasteBurst;
pub(crate) use pending_input_preview::PendingInput;
use request_user_input::RequestUserInputOverlay;
pub(crate) use selection_popup_common::{
    menu_surface_inset, menu_surface_padding_height, render_menu_surface, GenericDisplayRow,
    RowFacts,
};
pub(crate) use textarea::{TextArea, TextAreaState};

/// How long the "press again to quit" hint stays visible.
///
/// This is shared between:
/// - `ChatWidget`: arming the double-press quit shortcut.
/// - `BottomPane`/`ChatComposer`: rendering and expiring the footer hint.
///
/// Keeping a single value ensures Ctrl+C and Ctrl+D behave identically.
pub(crate) const QUIT_SHORTCUT_TIMEOUT: Duration = Duration::from_secs(1);

/// What a key the composer handled amounts to.
#[derive(Debug, PartialEq)]
pub(crate) enum InputResult {
    /// The message the person sent, trimmed, with large pastes put back,
    /// and its images.
    Submitted(UserMessage),
    /// The message the person queued (Tab) while a turn runs, and what it is.
    Queued(UserMessage),
    /// A command, with the text after its name when it takes any.
    Command(std::sync::Arc<crate::commands::Choice>, UserMessage),
    None,
}

/// What a handled key means for the next frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct KeyRedraw {
    /// Visible composer content or state changed: draw now.
    pub(crate) repaint: bool,
    /// A paste burst is pending: keep a frame at its flush deadline.
    pub(crate) deadline: bool,
}

impl KeyRedraw {
    pub(crate) const NONE: Self = Self {
        repaint: false,
        deadline: false,
    };
    pub(crate) const REPAINT: Self = Self {
        repaint: true,
        deadline: false,
    };

    pub(crate) const fn new(repaint: bool, deadline: bool) -> Self {
        Self { repaint, deadline }
    }
}

/// The result of offering a cancellation key to a bottom-pane surface.
///
/// This is primarily used for Ctrl+C routing: active views can consume the key to dismiss
/// themselves, and the caller can decide what higher-level action (if any) to take when the key is
/// not handled locally.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CancellationEvent {
    Handled,
    NotHandled,
}

pub(crate) struct BottomPane {
    pub(super) composer: ChatComposer,

    pub(super) view_stack: Vec<Box<dyn BottomPaneView>>,

    app_event_tx: AppEventSender,
    frame_requester: FrameRequester,

    has_input_focus: bool,
    is_task_running: bool,

    status: Option<StatusIndicatorWidget>,
    /// What the session waits on while no turn runs, shown in the status
    /// indicator's place.
    waiting: Option<String>,
    /// The messages waiting for the turn, shown above the composer.
    pending_input: pending_input_preview::Preview,

    /// What the commands' views reported when they panicked.
    view_failures: ViewFailures,
}

pub(crate) struct BottomPaneParams {
    pub(crate) app_event_tx: AppEventSender,
    pub(crate) frame_requester: FrameRequester,
    pub(crate) has_input_focus: bool,
    pub(crate) enhanced_keys_supported: bool,
    pub(crate) placeholder_text: String,
}

impl BottomPane {
    pub(crate) fn new(params: BottomPaneParams) -> Self {
        let BottomPaneParams {
            app_event_tx,
            frame_requester,
            has_input_focus,
            enhanced_keys_supported,
            placeholder_text,
        } = params;
        Self {
            composer: ChatComposer::new(
                has_input_focus,
                app_event_tx.clone(),
                enhanced_keys_supported,
                placeholder_text,
            ),
            view_stack: Vec::new(),
            app_event_tx,
            frame_requester,
            has_input_focus,
            is_task_running: false,
            status: None,
            waiting: None,
            pending_input: Default::default(),
            view_failures: ViewFailures::default(),
        }
    }

    pub(crate) fn status_widget(&self) -> Option<&StatusIndicatorWidget> {
        self.status.as_ref()
    }

    /// Whether the open view takes every key as it is (`/keymap`'s
    /// capture): no binding of the chat or the app applies.
    pub(crate) fn captures_keys(&self) -> bool {
        self.shortcut_help_open()
            || self
                .active_view()
                .is_some_and(BottomPaneView::captures_keys)
    }

    pub(crate) fn shortcut_help_open(&self) -> bool {
        self.view_stack.is_empty()
            && self.composer.footer_mode() == footer::FooterMode::ShortcutOverlay
    }

    /// The wheel over the open shortcut overlay: it scrolls the guide.
    pub(crate) fn wheel_scrolls_shortcut_help(
        &mut self,
        mouse: ratatui::crossterm::event::MouseEvent,
    ) -> bool {
        use ratatui::crossterm::event::MouseEventKind;
        if !self.shortcut_help_open()
            || !matches!(
                mouse.kind,
                MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
            )
        {
            return false;
        }
        self.composer
            .scroll_shortcut_guide_by(mouse.kind == MouseEventKind::ScrollDown);
        self.request_redraw();
        true
    }

    fn active_view(&self) -> Option<&dyn BottomPaneView> {
        self.view_stack.last().map(std::convert::AsRef::as_ref)
    }

    fn push_view(&mut self, view: Box<dyn BottomPaneView>) {
        self.view_stack.push(view);
        self.request_redraw();
    }

    #[cfg(test)]
    pub(crate) fn handle_key_event(&mut self, key_event: KeyEvent) -> InputResult {
        let at = std::time::Instant::now();
        self.composer.prepare_key(key_event, at);
        self.handle_key_event_at(key_event, at).0
    }
    pub(crate) fn handle_key_event_at(
        &mut self,
        key_event: KeyEvent,
        at: std::time::Instant,
    ) -> (InputResult, KeyRedraw) {
        // If a modal/view is active, handle it here; otherwise forward to composer.
        if let Some(view) = self.view_stack.last_mut() {
            view.handle_key_event(key_event);
            if view.is_complete() {
                self.view_stack.pop();
                self.on_active_view_complete();
            }
            self.request_redraw();
            return (InputResult::None, KeyRedraw::REPAINT);
        }
        // While a task runs Esc interrupts it, even while the answer streams
        // and the status line is hidden; with a popup open, Esc closes the
        // popup.
        if !self.composer.vim_owns(&key_event, at)
            && keymap::matches(Action::InterruptTurn, &key_event)
            && self.is_task_running
            && self.no_modal_or_popup_active()
        {
            match &self.status {
                Some(status) => status.interrupt(),
                None => self.app_event_tx.send(AppEvent::Op(Op::Interrupt)),
            }
            self.request_redraw();
            return (InputResult::None, KeyRedraw::REPAINT);
        }
        let (input_result, mut redraw) = self.composer.handle_prepared_key(key_event, at);
        if self.composer.is_in_paste_burst() {
            redraw.deadline = true;
        }
        if redraw.repaint {
            self.request_redraw();
        }
        if redraw.deadline {
            self.request_redraw_in(
                self.composer
                    .paste_burst_deadline(at)
                    .unwrap_or_else(PasteBurst::recommended_flush_delay),
            );
        }
        (input_result, redraw)
    }

    pub(crate) fn on_ctrl_c(&mut self) -> CancellationEvent {
        if let Some(view) = self.view_stack.last_mut() {
            let event = view.on_ctrl_c();
            if matches!(event, CancellationEvent::Handled) {
                if view.is_complete() {
                    self.view_stack.pop();
                    self.on_active_view_complete();
                }
                self.show_quit_shortcut_hint(key_hint::ctrl(KeyCode::Char('c')));
                self.request_redraw();
            }
            event
        } else if self.composer.cancel_history_search()
            || self.composer.clear_attachment_focus()
            || self.composer.cancel_paste()
        {
            self.request_redraw();
            CancellationEvent::Handled
        } else if self.composer_is_empty() {
            CancellationEvent::NotHandled
        } else {
            self.composer.clear_for_ctrl_c();
            self.show_quit_shortcut_hint(key_hint::ctrl(KeyCode::Char('c')));
            self.request_redraw();
            CancellationEvent::Handled
        }
    }

    /// Pasted text goes to the open view (a command's form takes it, the
    /// modals take none), or to the composer.
    pub(crate) fn handle_paste(&mut self, pasted: String) {
        if self.shortcut_help_open() {
            return;
        }
        let taken = match self.view_stack.last_mut() {
            Some(view) => view.handle_paste(pasted),
            None => self.composer.handle_paste(pasted),
        };
        if taken {
            self.request_redraw();
        }
    }

    /// Inserts `text` at the composer's cursor (`/mention` inserts `@`).
    pub(crate) fn insert_str(&mut self, text: &str) {
        self.composer.insert_str(text);
        self.request_redraw();
    }

    pub(crate) fn on_file_search_result(&mut self, query: String, matches: Vec<FileMatch>) {
        self.composer.on_file_search_result(query, matches);
        self.request_redraw();
    }

    pub(crate) fn on_recent_messages(&mut self, messages: Vec<UserMessage>) {
        self.composer.on_recent_messages(messages);
        self.request_redraw();
    }

    /// The draft as the external editor gets it, its large pastes written
    /// out.
    pub(crate) fn external_editor_seed(&self) -> String {
        self.composer.current_text_with_pending()
    }

    pub(crate) fn set_external_editor_open(&mut self, open: bool) {
        self.composer.set_external_editor_open(open);
        self.request_redraw();
    }

    pub(crate) fn apply_external_edit(&mut self, text: String) {
        self.composer.apply_external_edit(text);
        self.request_redraw();
    }

    /// The commands whose views panicked since the last call; their views
    /// are dropped.
    pub(crate) fn take_view_failures(&mut self) -> Vec<ViewFailure> {
        let failures = std::mem::take(&mut *self.view_failures.borrow_mut());
        if !failures.is_empty() {
            self.remove_completed_views();
        }
        failures
    }

    pub(crate) fn enhanced_keys_supported(&self) -> bool {
        self.composer.enhanced_keys_supported()
    }

    /// The draft becomes `message`, with its images.
    pub(crate) fn set_composer_message(&mut self, message: UserMessage) {
        // A message to edit replaces the draft a search would give back.
        self.composer.cancel_history_search();
        self.composer.set_message(message);
        self.request_redraw();
    }

    #[cfg(test)]
    pub(crate) fn set_composer_text(&mut self, text: String) {
        self.set_composer_message(UserMessage::interactive(text));
    }

    /// Puts messages that did not reach the turn back in the composer,
    /// before the draft.
    pub(crate) fn restore_draft(&mut self, message: UserMessage) {
        self.composer.restore_draft(message);
        self.request_redraw();
    }

    /// Whether the clipboard's image would go into the composer's draft:
    /// no view is open, and the composer has the keys with no popup.
    pub(crate) fn composer_takes_images(&self) -> bool {
        self.view_stack.is_empty() && self.composer.takes_images()
    }

    pub(crate) fn set_pending_input(&mut self, pending_input: PendingInput) -> bool {
        if self.pending_input.input == pending_input {
            return false;
        }
        self.pending_input.input = pending_input;
        self.pending_input.controls.get_mut().clear();
        self.request_redraw();
        true
    }

    pub(crate) fn update_status(&mut self, header: String, details: Option<String>) {
        if let Some(status) = self.status.as_mut() {
            status.update_header(header);
            status.update_details(details);
            self.request_redraw();
        }
    }

    /// Whether this pane's conversation has the keys (the other of two
    /// panes does not).
    pub(crate) fn set_input_focus(&mut self, focused: bool) {
        self.has_input_focus = focused;
        self.composer.set_has_focus(focused);
    }

    pub(crate) fn show_quit_shortcut_hint(&mut self, key: KeyBinding) {
        self.composer
            .show_quit_shortcut_hint(key, self.has_input_focus);
        // The hint expires with no input to redraw for it.
        let frame_requester = self.frame_requester.clone();
        std::thread::spawn(move || {
            std::thread::sleep(QUIT_SHORTCUT_TIMEOUT);
            frame_requester.schedule_frame();
        });
        self.request_redraw();
    }

    pub(crate) fn show_esc_backtrack_hint(&mut self) {
        self.composer.show_esc_backtrack_hint();
        self.request_redraw();
    }

    pub(crate) fn clear_esc_backtrack_hint(&mut self) {
        self.composer.clear_esc_backtrack_hint();
        self.request_redraw();
    }

    pub(crate) fn clear_quit_shortcut_hint(&mut self) {
        if self.composer.clear_quit_shortcut_hint(self.has_input_focus) {
            self.request_redraw();
        }
    }

    pub(crate) fn restore_elapsed(&mut self, started: u128) {
        if let Some(status) = self.status.as_mut() {
            status.restore_elapsed(started);
        }
    }

    /// The turn's thinking time, for the status line.
    pub(crate) fn update_reasoning(&mut self, reasoning: &AgentReasoningSnapshot) {
        if let Some(status) = self.status.as_mut() {
            status.update_reasoning(reasoning);
            self.request_redraw();
        }
    }

    /// The status line under the composer; `None` for the shortcuts hint.
    pub(crate) fn set_navigation_footer(&mut self, lines: Option<crate::footer_hint::KeyFooter>) {
        self.composer.set_navigation_footer(lines);
    }

    pub(crate) fn set_goal(&mut self, goal: Option<&hanafubuki_agent_session_types::AgentGoal>) {
        self.composer.set_goal(goal);
        self.request_redraw();
    }

    /// The status line's rows under the composer, and what the footer does
    /// when a row does not fit beside what shares it.
    pub(crate) fn set_status_rows(
        &mut self,
        rows: Vec<crate::appearance::StatusRow>,
        overflow: footer::Overflow,
    ) {
        self.composer.set_status_rows(rows, overflow);
        self.request_redraw();
    }

    /// What the session waits on while no turn runs, if anything.
    pub(crate) fn set_waiting(&mut self, waiting: Option<String>) {
        if self.waiting != waiting {
            self.waiting = waiting;
            self.request_redraw();
        }
    }

    pub(crate) fn set_task_running(&mut self, running: bool) {
        let was_running = self.is_task_running;
        self.is_task_running = running;
        self.composer.set_task_running(running);
        if !running {
            // Hide the status indicator when a task completes, but keep other modal views.
            self.hide_status_indicator();
        } else if !was_running {
            self.ensure_status_indicator();
            self.request_redraw();
        }
    }

    /// A compaction runs with no turn to interrupt: the composer queues what
    /// is typed, and Esc stops nothing.
    pub(crate) fn set_compacting(&mut self, compacting: bool) {
        self.composer.set_compacting(compacting);
    }

    pub(crate) fn hide_status_indicator(&mut self) {
        if self.status.take().is_some() {
            self.request_redraw();
        }
    }

    pub(crate) fn ensure_status_indicator(&mut self) {
        if self.status.is_none() {
            self.status = Some(StatusIndicatorWidget::new(
                self.app_event_tx.clone(),
                self.frame_requester.clone(),
                true,
            ));
            self.request_redraw();
        }
    }

    pub(crate) fn mention_usage(&mut self, recent: &[String]) {
        self.composer.set_mention_usage(recent);
    }
    pub(crate) fn mention_catalog(&mut self, catalog: crate::mentions::Catalog) {
        self.composer.set_mention_catalog(catalog);
    }
    pub(crate) fn mention_tasks(
        &mut self,
        query: String,
        candidates: Vec<crate::bottom_pane::mentions::Candidate>,
    ) {
        self.composer.set_mention_tasks(query, candidates);
    }

    pub(crate) fn composer_is_empty(&self) -> bool {
        self.composer.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn composer_text(&self) -> String {
        self.composer.current_text_with_pending()
    }

    pub(crate) fn is_task_running(&self) -> bool {
        self.is_task_running
    }

    pub(crate) fn composer_focused(&self) -> bool {
        self.view_stack.is_empty() && !self.shortcut_help_open()
    }

    pub(crate) fn no_modal_or_popup_active(&self) -> bool {
        self.view_stack.is_empty()
            && !self.composer.popup_active()
            && !self.composer.attachment_selected()
            && !self.shortcut_help_open()
    }

    pub(crate) fn push_approval_request(&mut self, request: ApprovalRequest) {
        let request = match self.view_stack.last_mut() {
            Some(view) => match view.try_consume_approval_request(request) {
                Some(request) => request,
                None => {
                    self.request_redraw();
                    return;
                }
            },
            None => request,
        };

        // Otherwise create a new approval modal overlay.
        let modal = ApprovalOverlay::new(request, self.app_event_tx.clone());
        self.pause_status_timer_for_modal();
        self.push_view(Box::new(modal));
    }

    pub(crate) fn dismiss_approval(&mut self, request_id: ApprovalRequestId) {
        for view in &mut self.view_stack {
            view.dismiss_approval(request_id);
        }
        self.remove_completed_views();
    }

    pub(crate) fn push_user_input_request(&mut self, request: AgentUserInputRequest) {
        let request = match self.view_stack.last_mut() {
            Some(view) => match view.try_consume_user_input_request(request) {
                Some(request) => request,
                None => {
                    self.request_redraw();
                    return;
                }
            },
            None => request,
        };

        let modal = RequestUserInputOverlay::new(request, self.app_event_tx.clone());
        self.pause_status_timer_for_modal();
        let deadline = modal.next_deadline();
        self.push_view(Box::new(modal));
        if let Some(at) = deadline {
            self.frame_requester
                .schedule_frame_in(at.saturating_duration_since(std::time::Instant::now()));
        }
    }

    pub(crate) fn dismiss_user_input(&mut self, request_id: AgentUserInputRequestId) {
        for view in &mut self.view_stack {
            view.dismiss_user_input(request_id);
        }
        self.remove_completed_views();
    }

    /// The turn ended: whatever it was waiting for is no longer asked. The
    /// commands' views stay.
    pub(crate) fn dismiss_all_requests(&mut self) {
        let before = self.view_stack.len();
        self.view_stack.retain(|view| view.command().is_some());
        if self.view_stack.len() != before {
            if self.view_stack.is_empty() {
                self.on_active_view_complete();
            }
            self.request_redraw();
        }
    }

    fn remove_completed_views(&mut self) {
        let before = self.view_stack.len();
        self.view_stack.retain(|view| !view.is_complete());
        if self.view_stack.len() != before {
            if self.view_stack.is_empty() {
                self.on_active_view_complete();
            }
            self.request_redraw();
        }
    }

    fn on_active_view_complete(&mut self) {
        if let Some(status) = self.status.as_mut() {
            status.resume_timer();
        }
    }

    fn pause_status_timer_for_modal(&mut self) {
        if let Some(status) = self.status.as_mut() {
            status.pause_timer();
        }
    }

    fn request_redraw(&self) {
        self.frame_requester.schedule_frame();
    }

    fn request_redraw_in(&self, dur: Duration) {
        self.frame_requester.schedule_frame_in(dur);
    }

    pub(crate) fn on_paste_burst_deadline(&mut self, now: std::time::Instant) -> bool {
        self.composer.handle_paste_burst_flush(now)
    }

    /// The same, evaluated at the caller's time instead of the wall clock.
    #[cfg(test)]
    pub(crate) fn flush_paste_burst_if_due_at(&mut self, now: std::time::Instant) -> bool {
        self.on_paste_burst_deadline(now)
    }

    pub(crate) fn is_in_paste_burst(&self) -> bool {
        self.composer.is_in_paste_burst()
    }

    /// When to look again at a paste burst being captured.
    pub(crate) fn paste_burst_flush_delay() -> Duration {
        PasteBurst::recommended_flush_delay()
    }

    fn as_renderable(&'_ self) -> RenderableItem<'_> {
        if let Some(view) = self.active_view() {
            RenderableItem::Borrowed(view)
        } else {
            let mut flex = FlexRenderable::new();
            if let Some(status) = &self.status {
                status.set_interrupt_hint_visible(
                    self.is_task_running
                        && self.no_modal_or_popup_active()
                        && self.composer.allows_interrupt_hint(),
                );
                flex.push(0, RenderableItem::Borrowed(status));
                flex.push(0, RenderableItem::Owned("".into()));
            } else if let Some(waiting) = &self.waiting {
                flex.push(
                    0,
                    RenderableItem::Owned(Box::new(Line::from(format!("• {waiting}")).dim())),
                );
                flex.push(0, RenderableItem::Owned("".into()));
            }
            if !self.pending_input.input.is_empty() {
                self.pending_input
                    .shortcuts
                    .set(self.no_modal_or_popup_active() && !self.composer.history_search_active());
                flex.push(0, RenderableItem::Borrowed(&self.pending_input));
                flex.push(0, RenderableItem::Owned("".into()));
            }
            let mut flex2 = FlexRenderable::new();
            flex2.push(1, RenderableItem::Owned(flex.into()));
            flex2.push(0, RenderableItem::Borrowed(&self.composer));
            RenderableItem::Owned(Box::new(flex2))
        }
    }
}

impl Renderable for BottomPane {
    fn render(&self, area: Rect, buf: &mut Buffer) {
        self.pending_input.controls.borrow_mut().clear();
        if let Some(status) = &self.status {
            status.controls.borrow_mut().clear();
        }
        self.as_renderable().render(area, buf);
    }
    fn desired_height(&self, width: u16) -> u16 {
        self.as_renderable().desired_height(width)
    }
    fn cursor_pos(&self, area: Rect) -> Option<(u16, u16)> {
        self.as_renderable().cursor_pos(area)
    }
}

#[cfg(test)]
mod tests;
