// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).
// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The chat composer is the bottom-pane text input state machine.
//!
//! It is responsible for:
//!
//! - Editing the input buffer (a [`TextArea`]), including the placeholder "elements" that stand
//!   for large pastes and for images (`attachments`: Ctrl+V, pasted image paths).
//! - Handling submit vs newline on Enter, and queueing on Tab while a turn runs.
//! - Shell-style history navigation (↑/↓) over this run's messages ([`ChatComposerHistory`]),
//!   and Ctrl+R's search through them and earlier sessions' (`history_search`).
//! - Ctrl+G's edit of the draft in an external editor (`external_editor`).
//! - Routing slash commands and the Codex mention menus: unified @ and Skills/MCP $.
//! - Turning raw key streams into explicit paste operations on platforms where terminals
//!   don't provide reliable bracketed paste (notably Windows).
//!
//! Mentions are atomic while editing and keep stable identities as links in messages and history.
//! Restored image rows keep the session's attachment IDs until resubmission.
//!
//! # Non-bracketed Paste Bursts
//!
//! On some terminals (especially on Windows), pastes arrive as a rapid sequence of
//! `KeyCode::Char` and `KeyCode::Enter` key events instead of a single paste event.
//!
//! To avoid misinterpreting these bursts as real typing (and to prevent transient UI effects like
//! shortcut overlays toggling on a pasted `?`), we feed "plain" character events into
//! [`PasteBurst`](super::paste_burst::PasteBurst), which buffers bursts and later flushes them
//! through [`ChatComposer::handle_paste`].
//!
//! The burst detector intentionally treats ASCII and non-ASCII differently:
//!
//! - ASCII: we briefly hold the first fast char (flicker suppression) until we know whether the
//!   stream is paste-like.
//! - non-ASCII: we do not hold the first char (IME input would feel dropped), but we still allow
//!   burst detection for actual paste streams.

use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::HashSet;
use std::time::Instant;

use ratatui::crossterm::event::KeyCode;
use ratatui::crossterm::event::KeyEvent;
use ratatui::crossterm::event::KeyEventKind;
use ratatui::crossterm::event::KeyModifiers;

mod agents_navigation;
mod attachment_rows;
mod attachments;
mod completion_target;
mod dismissed;
mod draft;
mod edit_history;
mod external_editor;
mod history_navigation;
mod history_search;
mod inline_input;
mod mention_syntax;
mod mentions;
mod mouse;
pub(crate) use inline_input::InlineInput;
mod composer_prediction;
mod paste_input;
mod pending_paste;
mod popups;
mod register;
mod render;
mod stars;
mod startup;
pub(crate) use startup::StartupDraft;

use super::chat_composer_history::ChatComposerHistory;
use super::command_popup::CommandPopup;
use super::footer::reset_mode_after_activity;
use super::footer::toggle_shortcut_mode;
use super::footer::FooterMode;
use super::mentions::Popup as MentionPopup;
use super::paste_burst::PasteBurst;
use super::skill_popup::SkillPopup;
use super::textarea::TextArea;
use super::textarea::TextAreaState;
use super::{InputResult, KeyRedraw};
use crate::app_event::AppEventSender;
use crate::key_hint;
use crate::key_hint::KeyBinding;
use crate::keymap::{self, Action};
use crate::user_message::InputKind;
use crate::user_message::{MessageImage, UserMessage};
use history_search::HistorySearchSession;
use submission::Prefix;

mod reconnect;
pub(crate) use reconnect::Access;
mod submission;
mod vim;

/// If the pasted content exceeds this number of characters, replace it with a
/// placeholder in the UI.
const LARGE_PASTE_CHAR_THRESHOLD: usize = 1000;

pub(crate) struct ChatComposer {
    pub(crate) access: Access,
    before_switch: Option<Access>,
    prefix: Prefix,
    prediction: composer_prediction::PredictionState,
    prediction_hint_area: std::cell::Cell<Option<ratatui::layout::Rect>>,
    prediction_press: std::cell::RefCell<crate::interaction::Press<ratatui::layout::Rect>>,
    vim: vim::Vim,
    edits: edit_history::EditHistory,
    sessions: draft::Sessions,
    command: Option<std::sync::Arc<crate::commands::Choice>>,
    pub(crate) has_pending_input: bool,
    pub(crate) queue_on_enter: std::cell::Cell<bool>,
    textarea: TextArea,
    register: Option<std::sync::Arc<register::Register>>,
    textarea_state: RefCell<TextAreaState>,
    active_popup: ActivePopup,
    dismissed_command: Option<String>,
    app_event_tx: AppEventSender,
    history: ChatComposerHistory,
    quit_shortcut_expires_at: Option<Instant>,
    quit_shortcut_key: KeyBinding,
    use_shift_enter_hint: bool,
    pending_pastes: Vec<(String, String)>,
    /// The draft's images, `[Image #N]` each in the text (`attachments`).
    images: Vec<MessageImage>,
    attachment_rows: attachment_rows::Rows,
    large_paste_counters: HashMap<usize, usize>,
    has_focus: bool,
    pub(crate) composer_stars: bool,
    disable_paste_burst: bool,
    placeholder_text: String,
    is_task_running: bool,
    /// A compaction runs with no turn: what is typed queues, and Esc has
    /// nothing to interrupt.
    is_compacting: bool,
    /// Background terminals/sub-agents are still running or waking the
    /// session, so Tab queues for them even with no turn running.
    background_tab_queues: bool,
    /// The status line's rows the footer shows (`/statusline`), each its
    /// left side and what sits at its right.
    status_rows: Vec<crate::appearance::StatusRow>,
    /// The named remote servers `/remote` may switch to, as the
    /// connection's profile names them: the argument completion's choices.
    remote_servers: Vec<String>,
    /// What the footer does when a row does not fit beside what shares it.
    overflow: super::footer::Overflow,
    /// Where the footer drew each piece a click opens, for a click on it.
    footer_hits: std::cell::RefCell<Vec<(ratatui::layout::Rect, super::FooterTarget)>>,
    /// Where the text was drawn last, for a click or a wheel turn in it.
    textarea_area: std::cell::Cell<ratatui::layout::Rect>,
    goal_status: super::footer::GoalStatus,
    navigation_footer: Option<crate::footer_hint::KeyFooter>,
    /// A newer release, on the right of the footer's row.
    /// Non-bracketed paste burst tracker (see `bottom_pane/paste_burst.rs`).
    paste_burst: PasteBurst,
    footer_mode: FooterMode,
    shortcut_view: super::footer::ShortcutView,
    /// The first guide line shown: the shortcut overlay's scroll.
    shortcut_scroll: usize,
    /// The guide rows the overlay showed last, its page for Page Up/Down.
    shortcut_page: std::cell::Cell<usize>,
    /// The `@` query the file search was last asked for.
    current_file_query: Option<String>,
    /// The mention occurrence Esc dismissed, until its query changes.
    dismissed_mention_token: Option<dismissed::DismissedToken>,
    mention_catalog: crate::mentions::Catalog,
    mention_catalog_requested: bool,
    skill_completion_space: Option<usize>,
    mention_usage: HashMap<String, usize>,
    /// The commands turned off after they panicked.
    windows_setup: bool,
    disabled_commands: Vec<&'static str>,
    /// In a second conversation (a side conversation, a subagent shown):
    /// the only commands it runs.
    command_scope: Option<Vec<&'static str>>,
    /// Ctrl+R's search, while it is open.
    history_search: Option<HistorySearchSession>,
    /// Ctrl+G's editor has the draft.
    external_editor_open: bool,
    /// Under WSL: a pasted Windows path is read as WSL's, and the shortcuts
    /// show Ctrl+Alt+V for pasting an image.
    wsl: bool,
}

/// Popup state – at most one can be visible at any time.
enum ActivePopup {
    None,
    Command(CommandPopup),
    Mention(MentionPopup),
    Skill(SkillPopup),
}

impl ChatComposer {
    pub(crate) fn new(
        has_input_focus: bool,
        app_event_tx: AppEventSender,
        enhanced_keys_supported: bool,
        placeholder_text: String,
    ) -> Self {
        Self {
            access: Access::Ready,
            before_switch: None,
            prefix: Prefix::Normal,
            prediction: Default::default(),
            prediction_hint_area: std::cell::Cell::new(None),
            prediction_press: Default::default(),
            vim: Default::default(),
            edits: Default::default(),
            sessions: Default::default(),
            command: None,
            has_pending_input: false,
            queue_on_enter: Default::default(),
            textarea: TextArea::new(),
            register: None,
            textarea_state: RefCell::new(TextAreaState::default()),
            active_popup: ActivePopup::None,
            dismissed_command: None,
            app_event_tx,
            history: ChatComposerHistory::new(),
            quit_shortcut_expires_at: None,
            quit_shortcut_key: key_hint::ctrl(KeyCode::Char('c')),
            use_shift_enter_hint: enhanced_keys_supported,
            pending_pastes: Vec::new(),
            images: Vec::new(),
            attachment_rows: Default::default(),
            large_paste_counters: HashMap::new(),
            has_focus: has_input_focus,
            composer_stars: true,
            disable_paste_burst: false,
            placeholder_text,
            is_task_running: false,
            is_compacting: false,
            background_tab_queues: false,
            status_rows: Vec::new(),
            remote_servers: Vec::new(),
            overflow: super::footer::Overflow::default(),
            footer_hits: Default::default(),
            textarea_area: Default::default(),
            goal_status: Default::default(),
            navigation_footer: None,
            paste_burst: PasteBurst::default(),
            footer_mode: FooterMode::ComposerEmpty,
            shortcut_view: super::footer::ShortcutView::List,
            shortcut_scroll: 0,
            shortcut_page: Default::default(),
            current_file_query: None,
            dismissed_mention_token: None,
            mention_catalog: Default::default(),
            mention_catalog_requested: false,
            skill_completion_space: None,
            mention_usage: HashMap::new(),
            windows_setup: cfg!(windows),
            disabled_commands: Vec::new(),
            command_scope: None,
            history_search: None,
            external_editor_open: false,
            wsl: crate::clipboard::paste::is_probably_wsl(),
        }
    }

    /// Returns true if the composer currently contains no user input.
    pub(crate) fn is_empty(&self) -> bool {
        self.prefix != Prefix::Shell
            && self.textarea.is_empty()
            && self.images.is_empty()
            && !self.paste_pending()
    }

    /// Replace the composer content, dropping pending pastes and images, with the cursor
    /// at the end.
    pub(crate) fn set_text_content(&mut self, text: String) {
        self.set_message(UserMessage::interactive(text));
    }

    /// Puts `message` on lines of its own before the draft, whose pastes
    /// and images stay, with the cursor at the end; behind a history
    /// search's match, into the draft the search gives back.
    pub(crate) fn restore_draft(&mut self, message: UserMessage) {
        self.edit_draft(|composer| {
            if composer.is_empty() {
                return composer.set_message(message);
            }
            composer.prepend_message(message);
            composer.textarea.set_cursor(composer.textarea.text().len());
            composer.sync_popups();
        });
    }

    /// Ctrl+C: the draft goes, into the history.
    pub(crate) fn clear_for_ctrl_c(&mut self) {
        if self.is_empty() {
            return;
        }
        let previous = self.draft_message();
        self.set_text_content(String::new());
        self.history.reset_navigation();
        self.history.record_local_submission(previous);
    }

    /// The composer's text with the large pastes it stands for put back.
    pub(crate) fn current_text_with_pending(&self) -> String {
        self.expanded_message().text
    }

    /// Returns whether the composer is currently in any paste-burst related transient state.
    ///
    /// This includes actively buffering, having a non-empty burst buffer, or holding the first
    /// ASCII char for flicker suppression.
    pub(crate) fn typing_preview(&self) -> Option<char> {
        self.paste_burst.pending_char().filter(|c| {
            c.is_ascii() && *c != '!' && self.textarea.cursor() == self.textarea.text().len()
        })
    }

    pub(crate) fn is_in_paste_burst(&self) -> bool {
        self.paste_burst.is_active()
    }

    /// Time until a pending burst needs its flush frame.
    pub(crate) fn paste_burst_deadline(&self, now: Instant) -> Option<std::time::Duration> {
        self.paste_burst.next_flush_delay(now)
    }

    /// Show the transient "press again to quit" hint for `key`.
    ///
    /// The owner (`BottomPane`/`ChatWidget`) is responsible for scheduling a
    /// redraw after [`super::QUIT_SHORTCUT_TIMEOUT`] so the hint can disappear
    /// even when the UI is otherwise idle.
    pub(crate) fn set_has_focus(&mut self, has_focus: bool) {
        if !has_focus {
            self.clear_composer_prediction();
            self.flush_pending_paste();
        }
        self.has_focus = has_focus;
    }

    pub fn show_quit_shortcut_hint(&mut self, key: KeyBinding, has_focus: bool) {
        self.quit_shortcut_expires_at = Instant::now()
            .checked_add(super::QUIT_SHORTCUT_TIMEOUT)
            .or_else(|| Some(Instant::now()));
        self.quit_shortcut_key = key;
        self.footer_mode = FooterMode::QuitShortcutReminder;
        self.has_focus = has_focus;
    }

    /// Clear the "press again to quit" hint immediately.
    pub fn clear_quit_shortcut_hint(&mut self, has_focus: bool) -> bool {
        let had_hint = self.quit_shortcut_expires_at.is_some()
            || self.footer_mode == FooterMode::QuitShortcutReminder;
        self.quit_shortcut_expires_at = None;
        self.footer_mode = reset_mode_after_activity(self.footer_mode);
        self.has_focus = has_focus;
        had_hint
    }

    /// Shows that a second Esc browses the prompts to edit one.
    pub(crate) fn show_esc_backtrack_hint(&mut self) {
        self.footer_mode = FooterMode::EscHint;
    }

    pub(crate) fn clear_esc_backtrack_hint(&mut self) {
        if self.footer_mode == FooterMode::EscHint {
            self.footer_mode = FooterMode::ComposerEmpty;
        }
    }

    /// Whether the quit shortcut hint should currently be shown.
    ///
    /// This is time-based rather than event-based: it may become false without
    /// any additional user input, so the UI schedules a redraw when the hint
    /// expires.
    pub(crate) fn quit_shortcut_hint_visible(&self) -> bool {
        self.quit_shortcut_expires_at
            .is_some_and(|expires_at| Instant::now() < expires_at)
    }

    fn next_large_paste_placeholder(&mut self, char_count: usize) -> String {
        let base = format!("[Pasted Content {char_count} chars]");
        let next_suffix = self.large_paste_counters.entry(char_count).or_insert(0);
        *next_suffix += 1;
        if *next_suffix == 1 {
            base
        } else {
            format!("{base} #{next_suffix}")
        }
    }

    /// Handle a key event coming from the main UI.
    #[cfg(test)]
    pub fn handle_key_event(&mut self, key_event: KeyEvent) -> (InputResult, KeyRedraw) {
        self.handle_key_event_at(key_event, Instant::now())
    }

    #[cfg(test)]
    pub(crate) fn handle_key_event_at(
        &mut self,
        key_event: KeyEvent,
        now: Instant,
    ) -> (InputResult, KeyRedraw) {
        if keymap::ignore_key(&key_event) {
            return (InputResult::None, KeyRedraw::NONE);
        }
        self.prepare_key(key_event, now);
        self.handle_prepared_key(key_event, now)
    }

    pub(crate) fn handle_prepared_key(
        &mut self,
        key_event: KeyEvent,
        now: Instant,
    ) -> (InputResult, KeyRedraw) {
        if key_event.kind != KeyEventKind::Release {
            if self.handle_composer_prediction_key(key_event, now) {
                return (InputResult::None, KeyRedraw::REPAINT);
            }
            self.clear_composer_prediction();
        }
        if self.capture_separator(key_event, now) {
            return (InputResult::None, KeyRedraw::new(false, true));
        }
        if !matches!(key_event.code, KeyCode::Char(_)) && key_event.kind != KeyEventKind::Release {
            self.skill_completion_space = None;
        }
        if key_event.code == KeyCode::Enter && key_event.modifiers == KeyModifiers::SHIFT {
            self.use_shift_enter_hint = true;
        }
        if self.footer_mode == FooterMode::ShortcutOverlay {
            let mut guide = self.shortcut_view;
            if guide.handle_key(key_event, &self.footer_props()) {
                self.shortcut_view = guide;
            } else if key_event.kind == KeyEventKind::Press
                && (key_event.code == KeyCode::Esc
                    || keymap::matches(Action::ShowShortcuts, &key_event)
                    || (key_event.code == KeyCode::Char('c')
                        && key_event.modifiers.contains(KeyModifiers::CONTROL)))
            {
                self.footer_mode = FooterMode::ComposerEmpty;
                self.shortcut_scroll = 0;
            } else if key_event.kind == KeyEventKind::Press {
                self.scroll_shortcut_guide(key_event.code);
            }
            return (InputResult::None, KeyRedraw::REPAINT);
        }
        if self.history_search_active() {
            let result = self.handle_history_search_key(key_event);
            if !self.history_search_active() {
                self.sync_popups();
            }
            return result;
        }
        if key_event.code == KeyCode::Esc && self.textarea.clear_selection() {
            return (InputResult::None, KeyRedraw::REPAINT);
        }
        if self.paste_pending()
            && (keymap::matches(Action::Submit, &key_event)
                || keymap::matches(Action::Queue, &key_event)
                || keymap::matches(Action::ExternalEditor, &key_event))
        {
            return (InputResult::None, KeyRedraw::REPAINT);
        }
        if key_event.code == KeyCode::Esc && self.cancel_paste() {
            return (InputResult::None, KeyRedraw::REPAINT);
        }
        if self.attachment_key(&key_event) {
            return (InputResult::None, KeyRedraw::REPAINT);
        }
        if self.vim_key(key_event, now) {
            return (InputResult::None, KeyRedraw::REPAINT);
        }
        if self.handle_edit_history_key(key_event) {
            return (InputResult::None, KeyRedraw::REPAINT);
        }
        if key_event.kind != KeyEventKind::Release
            && !keymap::matches(Action::HistoryPrevious, &key_event)
            && !keymap::matches(Action::HistoryNext, &key_event)
        {
            self.history.cancel_pending_navigation();
        }
        if self.handle_external_editor_key(&key_event) || self.handle_paste_image_key(&key_event) {
            return (InputResult::None, KeyRedraw::REPAINT);
        }
        let completion = self.popup_active()
            && (keymap::matches(Action::Queue, &key_event)
                || keymap::matches(Action::Submit, &key_event)
                || key_event.code == KeyCode::Char('/'));
        let result = if completion {
            self.direct_edit(|composer| composer.dispatch_input_key(key_event, now))
        } else {
            self.dispatch_input_key(key_event, now)
        };
        self.sync_popups();
        result
    }

    fn dispatch_input_key(
        &mut self,
        key_event: KeyEvent,
        now: Instant,
    ) -> (InputResult, KeyRedraw) {
        match &self.active_popup {
            _ if self.takes_history_search_key(&key_event) => {
                self.handle_history_search_key(key_event)
            }
            ActivePopup::Command(_) => self.handle_key_event_with_slash_popup(key_event, now),
            ActivePopup::Mention(_) | ActivePopup::Skill(_) => {
                self.handle_key_event_with_mention_popup(key_event, now)
            }
            ActivePopup::None => self.handle_key_event_without_popup(key_event, now),
        }
    }

    /// Handle key event when no popup is visible.
    fn handle_key_event_without_popup(
        &mut self,
        key_event: KeyEvent,
        now: Instant,
    ) -> (InputResult, KeyRedraw) {
        if self.prefix == Prefix::Shell
            && key_event.code == KeyCode::Esc
            && self.textarea.is_empty()
            && !self.is_in_paste_burst()
        {
            self.direct_edit(|composer| composer.prefix = Prefix::Normal);
            return (InputResult::None, KeyRedraw::REPAINT);
        }
        if self.handle_shortcut_overlay_key(&key_event) {
            return (InputResult::None, KeyRedraw::REPAINT);
        }
        if self.handle_agents_navigation(&key_event) {
            return (InputResult::None, KeyRedraw::NONE);
        }
        self.footer_mode = reset_mode_after_activity(self.footer_mode);
        match key_event {
            KeyEvent {
                code: KeyCode::Char('d'),
                modifiers: KeyModifiers::CONTROL,
                kind: KeyEventKind::Press,
                ..
            } if self.is_empty() => (InputResult::None, KeyRedraw::NONE),
            // History navigation – only when the composer is not empty or
            // the cursor is at the correct position, to avoid interfering
            // with normal cursor movement.
            key if keymap::matches(Action::HistoryPrevious, &key)
                || keymap::matches(Action::HistoryNext, &key) =>
            {
                if self.navigate_history(&key) {
                    return (InputResult::None, KeyRedraw::REPAINT);
                }
                self.handle_input_basic_with_time(key_event, now)
            }
            key if keymap::matches(Action::Queue, &key) => self.submit_key(true),
            key if keymap::matches(Action::Submit, &key) => self.submit_key(false),
            input => self.handle_input_basic_with_time(input, now),
        }
    }

    fn input_keeping_elements(&mut self, input: KeyEvent) {
        if self.vim.enabled() && !self.vim.normal() {
            return self.input_vim(input);
        }
        if keymap::matches(Action::Yank, &input) {
            self.paste_register(1);
            return;
        }
        if self.edit_selection(input) {
            return;
        }
        let elements_before = (!self.pending_pastes.is_empty() || !self.images.is_empty())
            .then(|| self.textarea.element_payloads());
        if self.prefix == Prefix::Shell
            && self.textarea.cursor() == 0
            && keymap::matches(Action::DeleteBackward, &input)
        {
            self.prefix = Prefix::Normal;
            return;
        }
        if let Some(ch) = keymap::editor_char(&input) {
            self.consume_completion_space(ch);
        }
        self.skill_completion_space = None;
        let at_start = self.textarea.cursor() == 0;
        let len = self.textarea.text().len();
        self.textarea.input(input);
        if let Some(fragment) = self.textarea.take_cut() {
            self.remember_fragment(fragment);
        }
        if at_start && self.textarea.text().len() > len && self.textarea.cursor() > 0 {
            self.absorb_prefix();
        }
        if let Some(elements_before) = elements_before {
            self.reconcile_deleted_elements(elements_before);
        }
    }

    fn reconcile_deleted_elements(&mut self, elements_before: Vec<String>) {
        let elements_after: HashSet<String> =
            self.textarea.element_payloads().into_iter().collect();
        let removed: Vec<String> = elements_before
            .into_iter()
            .filter(|payload| !elements_after.contains(payload))
            .collect();
        self.pending_pastes
            .retain(|(placeholder, _)| !removed.contains(placeholder));
        if !removed.is_empty() && !self.images.is_empty() {
            self.drop_deleted_images(&removed);
        }
    }

    pub(crate) fn can_show_shortcuts(&self) -> bool {
        self.is_empty() && !self.is_in_paste_burst()
    }

    fn handle_shortcut_overlay_key(&mut self, key_event: &KeyEvent) -> bool {
        if key_event.kind != KeyEventKind::Press {
            return false;
        }

        let toggles =
            keymap::matches(Action::ShowShortcuts, key_event) && self.can_show_shortcuts();

        if !toggles {
            return false;
        }

        let next = toggle_shortcut_mode(
            self.footer_mode,
            self.quit_shortcut_hint_visible(),
            self.is_empty(),
        );
        let changed = next != self.footer_mode;
        self.shortcut_view = super::footer::ShortcutView::List;
        self.shortcut_scroll = 0;
        self.footer_mode = next;
        changed
    }

    /// Scrolls the shortcut overlay by `code`: the help's own keys (↑/k,
    /// ↓/j, Page Up/Down, Home/End). The overlay is drawn clamped, so a
    /// large offset settles at the last page.
    pub(crate) fn scroll_shortcut_guide(&mut self, code: KeyCode) {
        let page = self.shortcut_page.get().max(1);
        crate::shortcut_help::scroll(&mut self.shortcut_scroll, code, page, usize::MAX);
    }

    /// The guide's scroll, for the wheel over the open overlay.
    pub(crate) fn scroll_shortcut_guide_by(&mut self, down: bool) {
        let step = 3usize;
        if down {
            self.shortcut_scroll = self.shortcut_scroll.saturating_add(step);
        } else {
            self.shortcut_scroll = self.shortcut_scroll.saturating_sub(step);
        }
    }

    pub fn set_task_running(&mut self, running: bool) {
        self.goal_status.set_running(running, Instant::now());
        if running {
            self.clear_composer_prediction();
        }
        self.is_task_running = running;
    }

    /// [`Self::set_task_running`]'s queueing without its interrupt: a
    /// compaction takes no turn, and nothing to stop, but the session takes
    /// no new turn until it ends.
    pub(crate) fn set_compacting(&mut self, compacting: bool) {
        if compacting {
            self.clear_composer_prediction();
        }
        self.is_compacting = compacting;
    }

    pub(crate) fn set_background_tab_queues(&mut self, queues: bool) {
        self.background_tab_queues = queues;
    }

    pub(super) fn tab_queues(&self) -> bool {
        self.is_task_running || self.is_compacting || self.background_tab_queues
    }

    pub(crate) fn set_goal(&mut self, goal: Option<&hanafubuki_agent_session_types::AgentGoal>) {
        self.goal_status.update(goal, Instant::now());
    }

    pub(super) fn allows_interrupt_hint(&self) -> bool {
        !self.is_compacting
            && self.navigation_footer.is_none()
            && !self.history_search_active()
            && crate::keymap::current()
                .primary_stroke(crate::keymap::Action::InterruptTurn)
                .is_some_and(|key| !self.vim_owns(&key.event(), std::time::Instant::now()))
    }

    pub(crate) fn set_navigation_footer(&mut self, lines: Option<crate::footer_hint::KeyFooter>) {
        self.navigation_footer = lines;
    }

    /// The status line's rows, and what the footer does when a row does not
    /// fit beside what shares it.
    pub(crate) fn set_status_rows(
        &mut self,
        rows: Vec<crate::appearance::StatusRow>,
        overflow: super::footer::Overflow,
    ) {
        self.status_rows = rows;
        self.overflow = overflow;
    }

    /// The configured servers `/remote` may switch to, by name.
    pub(crate) fn set_remote_servers(&mut self, servers: Vec<String>) {
        self.remote_servers = servers;
    }

    pub(crate) fn footer_target_at(
        &self,
        mouse: ratatui::crossterm::event::MouseEvent,
    ) -> Option<super::FooterTarget> {
        self.footer_hits
            .borrow()
            .iter()
            .find(|(rect, _)| rect.contains((mouse.column, mouse.row).into()))
            .map(|(_, item)| *item)
    }

    /// Records `hits` as where the footer's counts are, for a test of what a
    /// click on them does.
    #[cfg(test)]
    pub(crate) fn set_footer_hits_for_test(
        &mut self,
        hits: Vec<(ratatui::layout::Rect, crate::appearance::SideItem)>,
    ) {
        self.footer_hits.replace(
            hits.into_iter()
                .map(|(r, item)| (r, super::FooterTarget::Count(item)))
                .collect(),
        );
    }

    /// Whether the terminal reports Shift+Enter apart from Enter.
    pub(crate) fn enhanced_keys_supported(&self) -> bool {
        self.use_shift_enter_hint
    }
}

#[cfg(test)]
mod tests;
