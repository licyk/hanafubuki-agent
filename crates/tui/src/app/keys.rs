// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).
// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! Where a key goes: the resume picker and the command center take them
//! all while open (the center's chords read in its own context, none while
//! a search or a rename is typed); then a chord's first key waits for its
//! second (`keymap::chords`), and a completed chord goes on as its action's
//! token;
//! then the panes' keys (`workspace`), editing an earlier message, an
//! overlay, the owned transcript's keys and the app's own
//! actions (Ctrl+T, select mode), and the chat last. A view that captures
//! keys (`/keymap`'s) gets every key as it is.

use std::io::{self, Write};
use std::time::Instant;

use ratatui::backend::Backend;
use ratatui::crossterm::event::KeyEvent;

use super::App;
use crate::app_event::{AgentCommand, AppCommand, AppEvent, Op};
use crate::keymap::{self, Action, ChordStep, Context};
use crate::pager_overlay::{Overlay, TranscriptOverlay};
use crate::resume_picker::SessionSelection;
use crate::tui::Tui;

/// The contexts read beside the composer.
const MAIN: [Context; 5] = [
    Context::Global,
    Context::Chat,
    Context::Composer,
    Context::Editor,
    Context::Transcript,
];
const PAGER: [Context; 2] = [Context::Global, Context::Pager];
const AGENTS: [Context; 2] = [Context::Agents, Context::Global];

impl App {
    /// Pasted text goes to the composer, or to a transcript search being
    /// edited; the other overlays take none.
    pub(super) fn handle_paste(&mut self, text: String) {
        self.cancel_primed_backtrack();
        // Pasted text arrives with `\r` line endings in many terminals.
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        if let Some(Overlay::Trajectory(view)) = self.overlay.as_mut() {
            if view.paste_search(&text) {
                self.schedule_frame(Instant::now());
            }
            return;
        }
        if self.workspace.tasks.is_some()
            || self.handle_settings_paste(&text)
            || (self.overlay.is_none()
                && self.resume_picker.is_none()
                && !self.workspace.center_dock.focused
                && self.sidebar_paste(&text))
        {
            return;
        }
        let owned = self.using_owned_view();
        let to_search = match self.overlay.as_mut() {
            Some(Overlay::Transcript(transcript)) => transcript.handle_paste(&text),
            Some(Overlay::Static(_) | Overlay::Trajectory(_)) => false,
            None if self.workspace.center_dock.focused => self
                .workspace
                .agents_mut()
                .is_some_and(|center| center.paste(&text)),
            None if self.resume_picker.is_some() => false,
            None if owned && self.transcript_view.is_search_editing() => {
                self.transcript_view.paste_search(&text)
            }
            None => {
                self.transcript_view.clear_activity_focus();
                if text.is_empty() {
                    return self
                        .chat_widget
                        .paste_clipboard(crate::clipboard::reading::Trigger::EmptyPaste);
                }
                self.chat_widget.handle_paste(text);
                return;
            }
        };
        if to_search {
            self.schedule_frame(Instant::now());
        }
    }

    /// `false` when the app should exit.
    pub(super) fn handle_key_event<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        key: KeyEvent,
        at: Instant,
    ) -> bool {
        if keymap::ignore_key(&key) {
            return true;
        }
        self.cancel_workspace_gesture();
        self.chat_widget.prepare_composer_key(key, at);
        self.tail_mouse.released = false;
        if self.claim_prediction_key(key, at) {
            return true;
        }
        if let Some(Overlay::Trajectory(view)) = &self.overlay {
            let key = if view.captures_keys() || key.code == ratatui::crossterm::event::KeyCode::Esc
            {
                self.feed_chord(key, &[], at)
            } else if view.can_resize() {
                self.feed_split_key(key, &[Context::Pager, Context::Global], at)
            } else {
                self.feed_chord(key, &[Context::Pager], at)
            };
            if let Some(key) = key {
                if let Some(Overlay::Trajectory(view)) = &mut self.overlay {
                    view.key_event(key, &mut self.clipboard);
                }
            }
            self.sync_trajectory(tui);
            self.schedule_frame(Instant::now());
            return true;
        }
        if let Some(tasks) = self.workspace.tasks.as_ref() {
            let key = if tasks.can_resize() {
                self.feed_split_key(key, &[Context::Global], at)
            } else {
                self.chords.clear();
                Some(key)
            };
            if let Some(key) = key {
                self.handle_tasks_key(tui, key);
            }
            return true;
        }
        if self.resume_picker.is_some() {
            return self.handle_picker_key(tui, key);
        }
        if self.handle_settings_key(tui, key) {
            return true;
        }
        if self.mode.is_owned() && self.chat_widget.has_blocking_request() {
            self.workspace.center_dock.focused = false;
        }
        if matches!(self.overlay, Some(Overlay::Static(_))) {
            return self.dispatch_key(tui, key, at);
        }
        let center_focused = self.workspace.center_dock.focused && self.overlay.is_none();
        if let Some(center) = self.workspace.agents_mut().filter(|_| center_focused) {
            if !center.takes_text()
                && key.kind == ratatui::crossterm::event::KeyEventKind::Repeat
                && keymap::ACTIONS.iter().any(|spec| {
                    spec.context == Context::Agents && keymap::matches(spec.action, &key)
                })
            {
                return true;
            }
            let contexts: &[Context] = if center.browsing() { &AGENTS } else { &[] };
            return match self.feed_chord(key, contexts, at) {
                Some(key) => self.handle_agents_key(tui, key),
                None => true,
            };
        }

        let contexts: &[Context] = if self.overlay.is_some() {
            &PAGER
        } else if self.workspace.sidebar.owns_input() {
            if self.sidebar_help_available(key) {
                &[Context::Global, Context::Composer]
            } else {
                &[Context::Global]
            }
        } else if self.chat_widget.captures_keys() {
            &[]
        } else {
            &MAIN
        };
        let Some(key) = self.feed_chord(key, contexts, at) else {
            return true;
        };
        if self.overlay.is_none()
            && !self.workspace.sidebar.owns_input()
            && self.chat_widget.selected_text(None).is_some()
        {
            if crate::text_selection::is_copy_key(key) {
                let kept = self.copy_composer_selection(None);
                self.collect_copy_feedback();
                return kept;
            }
            if key.code == ratatui::crossterm::event::KeyCode::Esc {
                self.chat_widget.clear_selection();
                self.schedule_frame(Instant::now());
                return true;
            }
        }
        if self.overlay.is_none()
            && !self.workspace.sidebar.owns_input()
            && self.chat_widget.paste_pending()
            && key.code == ratatui::crossterm::event::KeyCode::Esc
            && self.chat_widget.cancel_paste()
        {
            return true;
        }
        if contexts.is_empty()
            || (self.overlay.is_none()
                && !self.workspace.sidebar.owns_input()
                && self.chat_widget.vim_owns(&key, at))
        {
            self.chat_widget.handle_key_event_at(key, at);
            return true;
        }
        self.dispatch_key(tui, key, at)
    }

    fn feed_split_key(
        &mut self,
        key: KeyEvent,
        contexts: &[Context],
        at: Instant,
    ) -> Option<KeyEvent> {
        let step = self
            .chords
            .feed_split(&keymap::current(), &key, contexts, at);
        self.chord_key(step, key)
    }

    /// `key` through the chords read in `contexts`: the key, a completed
    /// chord's token, or `None` while a chord waits or was dropped.
    fn feed_chord(&mut self, key: KeyEvent, contexts: &[Context], at: Instant) -> Option<KeyEvent> {
        let map = keymap::current();
        let step = if contexts.contains(&Context::Editor) {
            self.chords
                .feed_editor(&map, &key, contexts, self.chat_widget.vim_contexts(), at)
        } else {
            self.chords.feed(&map, &key, contexts, at)
        };
        self.chord_key(step, key)
    }

    fn chord_key(&mut self, step: ChordStep, key: KeyEvent) -> Option<KeyEvent> {
        match step {
            ChordStep::Extension(choice) => {
                self.chat_widget
                    .dispatch_choice(choice, crate::user_message::UserMessage::from_text(""));
                None
            }
            ChordStep::Pass => Some(key),
            ChordStep::Complete(token) => Some(token),
            ChordStep::Wait | ChordStep::Cancelled => {
                self.schedule_frame(Instant::now());
                None
            }
        }
    }

    fn handle_picker_key<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        key: KeyEvent,
    ) -> bool {
        let Some(picker) = self.resume_picker.as_mut() else {
            return true;
        };
        let selection = picker.handle_key(key);
        self.schedule_frame(Instant::now());
        let Some(selection) = selection else {
            self.load_picker_pages();
            return true;
        };
        self.resume_picker = None;
        self.leave_alt_screen(tui);
        match selection {
            SessionSelection::StartFresh => {}
            SessionSelection::Resume(session_id) => self
                .app_event_tx
                .send(AppEvent::Op(Op::Command(AgentCommand::Resume(session_id)))),
            SessionSelection::Exit => return false,
        }
        true
    }

    fn dispatch_key<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        key: KeyEvent,
        at: Instant,
    ) -> bool {
        if self.overlay.is_none() && self.sidebar_key(tui, key) {
            return true;
        }
        if self.handle_workspace_key(tui, key) {
            return true;
        }
        // An earlier message of a second conversation is not edited.
        if !matches!(self.overlay, Some(Overlay::Static(_)))
            && !self.workspace.second_focused()
            && self.handle_backtrack_key(tui, key)
        {
            return true;
        }
        if let Some(overlay) = self.overlay.as_mut() {
            let action = match overlay {
                Overlay::Transcript(transcript) => transcript.handle_key(key),
                Overlay::Trajectory(view) => {
                    view.key_event(key, &mut self.clipboard);
                    None
                }
                Overlay::Static(pager) => {
                    pager.handle_key_event(key, tui.terminal.viewport_area);
                    None
                }
            };
            if overlay.is_done() {
                self.overlay = None;
                self.reset_backtrack();
                self.leave_alt_screen(tui);
            } else if let Some(action) = action {
                self.apply_view_action(action);
            }
            self.schedule_frame(Instant::now());
            return true;
        }
        if self.using_owned_view() {
            if self.handle_owned_key(key) {
                self.schedule_frame(Instant::now());
                return true;
            }
            if keymap::matches(Action::SelectTranscript, &key)
                && self.chat_widget.no_modal_or_popup_active()
            {
                self.run_app_command(tui, AppCommand::SelectTranscript);
                return true;
            }
        } else if is_transcript_key(key) {
            let overlay = TranscriptOverlay::new(self.transcript_cells.clone(), self.render_mode);
            self.open_overlay(tui, Overlay::Transcript(overlay));
            return true;
        } else if self.chat_widget.no_modal_or_popup_active()
            && self
                .transcript_view
                .handle_tail_key(key, self.tail.cells())
                .is_some()
        {
            self.schedule_frame(Instant::now());
            return true;
        }
        self.chat_widget.handle_key_event_at(key, at);
        true
    }
}

/// The transcript overlay's key in terminal mode, the detailed
/// presentation's in owned mode.
pub(super) fn is_transcript_key(key: KeyEvent) -> bool {
    keymap::matches(Action::OpenTranscript, &key)
}
