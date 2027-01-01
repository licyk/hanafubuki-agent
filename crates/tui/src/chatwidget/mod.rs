// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

//! The chat: the bottom pane (the composer, the status line and the
//! approval and question overlays), and the entries it hands the app's
//! transcript. A thinking or a tool call is a live entry the chat changes
//! in place, shown from its start in the conversation (Fullscreen) or in
//! the tail above the bottom pane (Scrollback), which writes it only once
//! it completes.
//!
//! What the turn does arrives as [`TurnUpdate`]s (`turn`); what the person
//! types goes to the bottom pane, and what it submits leaves as an
//! [`Op`] for the Agent through the chat's queue (`input_flow`,
//! `input_queue`), or runs as a slash command (`commands`).

mod appearance;
mod async_questions;
mod commands;
mod composer_prediction;
mod images;
mod input_flow;
mod input_queue;
mod replay;
mod second;
mod server_inputs;
mod shell;
mod shortcuts;
mod speed;
mod streaming;
mod threads;
mod turn;
mod warnings;
mod welcome;
mod work;

use std::cell::Cell;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hanafubuki_agent_session_types::{AgentReasoningId, AgentSessionMode};
use hanafubuki_agent_settings_types::AgentTuiPreferences;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::Rect;

use crate::agent_bridge::{SetupNeeded, Warning};
use crate::app_event::{AppCommand, AppEvent, AppEventSender, Op};
use crate::appearance::Appearance;
use crate::bottom_pane::{BottomPane, BottomPaneParams, CancellationEvent, InputResult};
use crate::commands::PRESETS;
use crate::file_search::FileMatch;
use crate::history_cell::{self, HistoryCell, LiveCell, ThinkingCell, ToolCallCell};
use crate::key_hint::{self, KeyBinding};
use crate::keymap::{self, Action};
use crate::render::renderable::{Renderable, RenderableExt, RenderableItem};
use crate::render::Insets;
use crate::streaming::chunking::AdaptiveChunkingPolicy;
use crate::streaming::controller::{PlanStreamController, StreamController};
use crate::tui::FrameRequester;
use crate::user_message::UserMessage;

/// How long a first Ctrl-C (or Ctrl-D) waits for the second that quits.
const QUIT_SHORTCUT_TIMEOUT: Duration = Duration::from_secs(1);

pub(crate) struct ChatWidgetInit {
    pub(crate) app_event_tx: AppEventSender,
    pub(crate) frame_requester: FrameRequester,
    pub(crate) enhanced_keys_supported: bool,
    /// The working directory, as the session header shows it.
    pub(crate) directory: String,
    /// The app's transcript view owns the screen (Fullscreen); otherwise
    /// Scrollback's tail is told when a live entry completes.
    pub(crate) owned_transcript: bool,
    /// The saved `tui.fullscreenTranscript`, which `/tui` marks.
    pub(crate) fullscreen_preference: bool,
    /// The sessions the interface creates get a model of their own (`-m`),
    /// so the model policy may leave it empty.
    pub(crate) model_override: bool,
    /// The theme, the status line and the title as `[tui]` has them.
    pub(crate) appearance: Appearance,
}

pub(crate) struct ChatWidget {
    pub(crate) app_event_tx: AppEventSender,
    frame_requester: FrameRequester,
    bottom_pane: BottomPane,
    /// The tool calls that run, in the order they started, by call id with
    /// their entries.
    fold_enabled: Arc<std::sync::atomic::AtomicBool>,
    turn_tools: Option<Arc<history_cell::TurnTools>>,
    replay_turns:
        std::cell::RefCell<std::collections::HashMap<(u64, u64), Arc<history_cell::TurnTools>>>,
    completed_plan: Option<hanafubuki_agent_session_types::AgentMessageId>,
    pending_completed_answer: Option<hanafubuki_agent_session_types::AgentMessageId>,
    assistant_message: Option<hanafubuki_agent_session_types::AgentMessageId>,
    restored_commands: std::collections::HashSet<((u64, u64), String)>,
    running_tools: Vec<(String, Arc<LiveCell<ToolCallCell>>)>,
    executing_tools: Vec<(String, Arc<LiveCell<ToolCallCell>>)>,
    /// The calls that finished and wait for what they show
    /// (`TurnUpdate::ToolDisplayed`); their entries stay live until it
    /// arrives.
    awaiting_display: Vec<(String, Arc<LiveCell<ToolCallCell>>)>,
    /// The open group of consecutive calls, which the next matching call may join.
    tool_group: Option<Arc<LiveCell<ToolCallCell>>>,
    session_header: Option<history_cell::SessionHeaderHistoryCell>,
    /// The reasoning items the model is thinking in, in the order they
    /// started.
    live_thinking: Vec<(AgentReasoningId, Arc<LiveCell<ThinkingCell>>)>,
    /// The patch the model is still writing, as its own entry: it is
    /// replaced in place until the call itself starts. Several calls can be
    /// written at once (one assistant step may emit several `apply_patch`
    /// calls), each with its own entry, by its call's id.
    live_patch_preview: Vec<(String, Arc<LiveCell<history_cell::PatchPreviewCell>>)>,
    work_entries: std::collections::HashMap<String, Arc<LiveCell<history_cell::WorkCell>>>,
    stream_controller: Option<StreamController>,
    plan_stream_controller: Option<PlanStreamController>,
    /// How many queued rows the commit ticks commit.
    adaptive_chunking: AdaptiveChunkingPolicy,
    last_rendered_width: Cell<Option<usize>>,
    had_work_activity: bool,
    /// A retry temporarily replaced the working status.
    transient_status: bool,
    /// Another connection holds exclusive control of this session: the
    /// composer reads only, while the transcript keeps following it.
    session_read_only: bool,
    quit_shortcut_expires_at: Option<Instant>,
    quit_shortcut_key: Option<KeyBinding>,
    directory: String,
    /// The session's mode, which `/mode` offers to change.
    mode: AgentSessionMode,
    /// What went wrong in the interface itself in this run, such as a
    /// command turned off after it panicked, for `/warnings`.
    warnings: Vec<Warning>,
    /// The Agent's warnings as the last listing reported them: what
    /// `/warnings` merges with the chat's own, and what the footer counts.
    agent_warnings: Vec<Warning>,
    /// A compaction runs with no turn (`/compact`, an automatic one before
    /// a turn). The session takes no turn meanwhile, so what is typed
    /// queues as it does during one.
    compacting: bool,
    /// Background terminals or sub-agents are still running (or their
    /// queued wakes are still to start): Tab input waits in the local queue
    /// until they settle and the woken turns finish.
    background_hold: bool,
    appearance: Appearance,
    /// The status line's `token-speed` item: the last response's output
    /// speed, from its first output token to its message's end.
    speed: speed::SpeedClock,
    owned_transcript: bool,
    /// `[tui]` as the configuration resolves it (the saved
    /// `tui.fullscreenTranscript`, which `/tui` marks, among them).
    preferences: AgentTuiPreferences,
    /// The warnings dismissed in this run, by `Warning::key`.
    dismissed_warnings: HashSet<String>,
    /// The interface shows a session, or the first message is creating one.
    session_open: bool,
    /// With no session: what is not set up yet, so a message opens the
    /// setup instead of failing.
    setup_needed: SetupNeeded,
    model_override: bool,
    /// The hooks waiting to be trusted were looked for, once per run.
    hooks_checked: bool,
    /// What the person sent that the conversation has not taken yet.
    pub(crate) file_search: crate::file_search::FileSearchManager,
    pub(crate) opening_side: Option<(uuid::Uuid, Option<UserMessage>)>,
    input_queue: input_queue::InputQueue,
    server_inputs: Vec<server_inputs::Pending>,
    unresolved_inputs:
        std::collections::HashMap<crate::agent_bridge::InputTarget, Vec<server_inputs::Pending>>,
    acknowledging_inputs: std::collections::BTreeSet<String>,
    async_questions: async_questions::Questions,
    /// A `!command` was sent and its turn has not ended.
    footer_press: crate::interaction::Press<crate::bottom_pane::FooterTarget>,
    user_shell: bool,
    active_turn: Option<hanafubuki_agent_session_types::AgentTurnAccepted>,
    welcome: crate::welcome::Welcome,
}

impl ChatWidget {
    pub(crate) fn new(init: ChatWidgetInit) -> Self {
        let ChatWidgetInit {
            app_event_tx,
            frame_requester,
            enhanced_keys_supported,
            directory,
            owned_transcript,
            fullscreen_preference,
            model_override,
            appearance,
        } = init;
        let bottom_pane = BottomPane::new(BottomPaneParams {
            app_event_tx: app_event_tx.clone(),
            frame_requester: frame_requester.clone(),
            has_input_focus: true,
            enhanced_keys_supported,
            placeholder_text: "Ask the Agent to do anything".to_string(),
        });
        Self {
            welcome: crate::welcome::Welcome::new(true),
            app_event_tx,
            frame_requester,
            bottom_pane,
            fold_enabled: Arc::new(true.into()),
            turn_tools: None,
            replay_turns: Default::default(),
            completed_plan: None,
            pending_completed_answer: None,
            assistant_message: None,
            running_tools: Vec::new(),
            restored_commands: Default::default(),
            executing_tools: Vec::new(),
            awaiting_display: Vec::new(),
            tool_group: None,
            session_header: None,
            live_thinking: Vec::new(),
            live_patch_preview: Vec::new(),
            work_entries: std::collections::HashMap::new(),
            stream_controller: None,
            plan_stream_controller: None,
            adaptive_chunking: AdaptiveChunkingPolicy::default(),
            last_rendered_width: Cell::new(None),
            had_work_activity: false,
            transient_status: false,
            session_read_only: false,
            quit_shortcut_expires_at: None,
            quit_shortcut_key: None,
            directory,
            mode: AgentSessionMode::Default,
            warnings: Vec::new(),
            agent_warnings: Vec::new(),
            compacting: false,
            background_hold: false,
            appearance,
            speed: speed::SpeedClock::default(),
            owned_transcript,
            preferences: AgentTuiPreferences {
                fullscreen_transcript: fullscreen_preference,
                ..AgentTuiPreferences::default()
            },
            dismissed_warnings: HashSet::new(),
            session_open: false,
            setup_needed: SetupNeeded::default(),
            model_override,
            hooks_checked: false,
            file_search: Default::default(),
            opening_side: None,
            input_queue: input_queue::InputQueue::default(),
            server_inputs: Vec::new(),
            unresolved_inputs: Default::default(),
            acknowledging_inputs: Default::default(),
            async_questions: Default::default(),
            footer_press: Default::default(),
            user_shell: false,
            active_turn: None,
        }
    }

    pub(crate) fn popup_hover(&self, out: &mut Vec<ratatui::layout::Rect>) {
        self.bottom_pane.hover_targets(out);
    }

    pub(crate) fn handle_picker_mouse(
        &mut self,
        mouse: ratatui::crossterm::event::MouseEvent,
    ) -> bool {
        self.bottom_pane.composer.has_pending_input = self.has_pending_input();
        if let Some(input) = self.bottom_pane.handle_composer_mouse(mouse) {
            self.apply_composer_input(input);
            self.reap_failed_views();
            self.request_redraw();
            return true;
        }
        if self
            .with_question_input(|draft| draft.mouse(mouse))
            .unwrap_or(false)
        {
            self.request_redraw();
            return true;
        }
        let Some(key) = self.bottom_pane.pointer_event(mouse) else {
            // The view may have changed state without asking for a frame
            // (a wheel over a hosted page's own list moves its highlight).
            // The pointer's owner draws; the footer only says whether it
            // took the event.
            let handled = self.handle_footer_mouse(mouse);
            self.request_redraw();
            return handled;
        };
        self.handle_key_event(key);
        true
    }

    /// Lets the active modal act on what it announced as due.
    pub(crate) fn tick_active_view(&mut self) -> bool {
        if let Some(remaining) = self
            .async_questions
            .deadline()
            .and_then(|at| at.checked_duration_since(std::time::Instant::now()))
        {
            let delay = remaining.saturating_sub(std::time::Duration::from_secs(20));
            self.frame_requester.schedule_frame_in(if delay.is_zero() {
                std::time::Duration::from_secs(1).min(remaining)
            } else {
                delay
            });
        }
        let changed = self.bottom_pane.tick_active_view();
        self.fold_completed_turn_if_settled();
        changed
    }

    /// A click on a footer count opens what it counts: the task manager at
    /// the terminals' or the agents' section, or `/warnings`.
    fn handle_footer_mouse(&mut self, mouse: ratatui::crossterm::event::MouseEvent) -> bool {
        use crate::bottom_pane::FooterTarget;
        use ratatui::crossterm::event::{MouseButton, MouseEventKind};
        if self.bottom_pane.wheel_scrolls_shortcut_help(mouse) {
            return true;
        }
        let hit = self.bottom_pane.footer_target_at(mouse);
        let action = self.footer_press.update(mouse, hit);
        if mouse.kind == MouseEventKind::Down(MouseButton::Left) {
            return hit.is_some();
        }
        let Some(side) = action.filter(|_| mouse.kind == MouseEventKind::Up(MouseButton::Left))
        else {
            return false;
        };
        let side = match side {
            FooterTarget::Count(item) => item,
            FooterTarget::Command(name) => {
                if self.bottom_pane.shortcut_help_open() {
                    self.handle_key_event(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
                    if let Some(command) = crate::commands::find(name) {
                        self.dispatch_command(command, String::new());
                    }
                }
                return true;
            }
            FooterTarget::Key(key) => {
                self.app_event_tx
                    .send(AppEvent::Key(key.event(), std::time::Instant::now()));
                return true;
            }
        };
        match side {
            crate::appearance::SideItem::Terminals | crate::appearance::SideItem::Agents => {
                let section = if matches!(side, crate::appearance::SideItem::Terminals) {
                    crate::tasks::Section::Terminals
                } else {
                    crate::tasks::Section::Agents
                };
                self.app_event_tx
                    .send(AppEvent::Workspace(crate::app::WorkspaceEvent::Tasks(
                        Box::new(crate::tasks::TasksEvent::Open(Some(section))),
                    )));
            }
            crate::appearance::SideItem::Warnings => {
                self.dispatch_command(&crate::commands::WARNINGS, String::new());
            }
        }
        true
    }

    pub(crate) fn buffering_paste(&self) -> bool {
        self.bottom_pane.is_in_paste_burst()
    }

    pub(crate) fn prepare_composer_key(&mut self, key: KeyEvent, at: Instant) {
        self.bottom_pane.composer.prepare_key(key, at);
    }

    pub(crate) fn handle_key_event(&mut self, key_event: KeyEvent) {
        let at = Instant::now();
        self.prepare_composer_key(key_event, at);
        self.handle_key_event_at(key_event, at)
    }

    pub(crate) fn handle_key_event_at(&mut self, key_event: KeyEvent, at: Instant) {
        if keymap::ignore_key(&key_event) {
            return;
        }
        if self.bottom_pane.shortcut_help_open() || self.vim_owns(&key_event, at) {
            self.bottom_pane.handle_key_event_at(key_event, at);
            return;
        }
        if key_event.kind == KeyEventKind::Press
            && key_event.modifiers.contains(KeyModifiers::CONTROL)
            && !crate::key_hint::is_altgr(key_event.modifiers)
        {
            match key_event.code {
                KeyCode::Char(c) if c.eq_ignore_ascii_case(&'c') => {
                    self.on_ctrl_c();
                    self.reap_failed_views();
                    return;
                }
                KeyCode::Char(c)
                    if c.eq_ignore_ascii_case(&'d')
                        && !self.bottom_pane.captures_keys()
                        && self.on_ctrl_d() =>
                {
                    return
                }
                _ => {}
            }
        }
        if key_event.kind == KeyEventKind::Press {
            self.bottom_pane.clear_quit_shortcut_hint();
            self.quit_shortcut_expires_at = None;
            self.quit_shortcut_key = None;
        }
        if !self.bottom_pane.captures_keys() {
            // The entries' disclosure is the transcript view's.
            if keymap::matches(Action::ToggleThinking, &key_event) {
                self.app_event_tx
                    .send(AppEvent::Command(AppCommand::ToggleThinking));
                return;
            }
            if keymap::matches(Action::OpenPresets, &key_event)
                && self.bottom_pane.no_modal_or_popup_active()
            {
                self.dispatch_command(&PRESETS, String::new());
                return;
            }
            if self.handle_session_key(&key_event) {
                self.request_redraw();
                return;
            }
            if key_event.kind == KeyEventKind::Press
                && self.bottom_pane.no_modal_or_popup_active()
                && ((keymap::matches(Action::EditQueuedMessage, &key_event)
                    && (self.open_async_question() || self.edit_queued_message()))
                    || (keymap::matches(Action::InterruptTurn, &key_event)
                        && self.bottom_pane.is_task_running()
                        && self.esc_handled())
                    || (keymap::matches(Action::InterruptTurn, &key_event)
                        && !self.bottom_pane.is_task_running()
                        && self.cancel_background_queue()))
            {
                self.request_redraw();
                return;
            }
        }
        let question_open = self.async_questions.expanded();
        self.bottom_pane.composer.has_pending_input = self.has_pending_input();
        let (input, _) = self.bottom_pane.handle_key_event_at(key_event, at);
        self.apply_composer_input(input);
        if question_open {
            self.take_async_answer();
            self.request_redraw();
        }
        self.reap_failed_views();
    }

    fn apply_composer_input(&mut self, input: InputResult) {
        if matches!(input, InputResult::Submitted(_) | InputResult::Queued(_)) {
            self.app_event_tx
                .send(AppEvent::Command(AppCommand::FollowLatest));
        }
        match input {
            InputResult::Submitted(text) => self.submit_user_message(text),
            InputResult::Queued(message) => self.queue_user_message(message),
            InputResult::Command(command, args) => self.dispatch_choice(command, args),
            InputResult::None => {}
        }
    }

    pub(crate) fn handle_paste(&mut self, text: String) {
        self.bottom_pane.handle_paste(text);
        self.request_redraw();
    }

    /// Advances the paste-burst state machine at `now`; `true` when a
    /// flush produced visible content. A still-pending burst schedules
    /// its own flush frame, and the current frame is never skipped.
    pub(crate) fn on_paste_burst_deadline(&mut self, now: Instant) -> bool {
        let flushed = self.bottom_pane.on_paste_burst_deadline(now);
        if self.bottom_pane.is_in_paste_burst() {
            let delay = self
                .bottom_pane
                .composer
                .paste_burst_deadline(now)
                .unwrap_or_else(BottomPane::paste_burst_flush_delay);
            self.frame_requester.schedule_frame_in(delay);
        }
        flushed
    }

    pub(crate) fn can_show_shortcuts(&self) -> bool {
        self.no_modal_or_popup_active() && self.bottom_pane.composer.can_show_shortcuts()
    }

    /// `[tui]` as the configuration resolves it.
    pub(crate) fn preferences(&self) -> &AgentTuiPreferences {
        &self.preferences
    }

    /// `[tui]` as the configuration resolves it after a change.
    pub(crate) fn set_preferences(&mut self, preferences: AgentTuiPreferences) {
        if preferences.group_tool_calls != self.preferences.group_tool_calls {
            self.close_tool_group();
        }
        self.fold_enabled.store(
            preferences.collapse_turn_details,
            std::sync::atomic::Ordering::Relaxed,
        );
        if preferences.vim_mode_default != self.preferences.vim_mode_default {
            self.set_vim_enabled(preferences.vim_mode_default);
        }
        self.bottom_pane.composer.composer_stars = preferences.composer_stars;
        self.bottom_pane
            .composer
            .set_disable_paste_burst(preferences.disable_paste_burst);
        self.async_questions
            .set_esc_back(preferences.question_esc_back);
        self.welcome.configure(&preferences);
        self.preferences = preferences;
    }

    /// Whether the open view takes every key as it is (`/keymap`'s
    /// capture).
    pub(crate) fn captures_keys(&self) -> bool {
        self.bottom_pane.captures_keys()
    }

    /// Adds a dim note to the transcript.
    /// Whether this conversation has the keys, of two panes.
    pub(crate) fn set_input_focus(&mut self, focused: bool) {
        self.bottom_pane.set_input_focus(focused);
    }

    pub(crate) fn add_info_message(&mut self, message: String) {
        self.add_to_history(history_cell::new_info_event(message, None));
        self.request_redraw();
    }

    pub(crate) fn add_error_message(&mut self, message: String) {
        self.add_to_history(history_cell::new_error_event(message));
        self.request_redraw();
    }

    pub(crate) fn is_task_running(&self) -> bool {
        self.bottom_pane.is_task_running() || self.compacting
    }

    /// A compaction started or ended: the composer queues what is typed
    /// while it runs, as it does during a turn, and the queue moves on once
    /// it ended.
    pub(super) fn set_compacting(&mut self, compacting: bool) {
        if self.compacting == compacting {
            return;
        }
        self.compacting = compacting;
        self.bottom_pane.set_compacting(compacting);
        if !compacting {
            // What was queued while it ran starts once it is over, as after
            // a turn's end; a steer never waited, since no turn ran.
            self.input_queue.compaction_ended();
            self.advance_input_queue();
        }
        self.request_redraw();
    }

    /// The footer says a second Esc browses the prompts to edit one.
    pub(crate) fn show_esc_backtrack_hint(&mut self) {
        self.bottom_pane.show_esc_backtrack_hint();
    }

    pub(crate) fn clear_esc_backtrack_hint(&mut self) {
        self.bottom_pane.clear_esc_backtrack_hint();
    }

    /// Puts `message` in the composer, for the person to edit and send.
    pub(crate) fn set_composer_message(&mut self, message: UserMessage) {
        self.bottom_pane.set_composer_message(message);
    }

    pub(crate) fn reset_mention_search(&mut self) {
        self.file_search.clear();
        self.bottom_pane.composer.reset_mention_search();
    }

    /// Matches for the `@` token being typed, from the file search.
    pub(crate) fn apply_file_search_result(&mut self, query: String, matches: Vec<FileMatch>) {
        self.bottom_pane.on_file_search_result(query, matches);
    }

    /// What the person sent in the Agent's sessions, for the composer's
    /// history search.
    pub(crate) fn apply_recent_messages(&mut self, messages: Vec<UserMessage>) {
        self.bottom_pane.on_recent_messages(messages);
    }

    pub(crate) fn external_editor_seed(&self) -> String {
        self.bottom_pane.external_editor_seed()
    }

    pub(crate) fn set_external_editor_open(&mut self, open: bool) {
        self.bottom_pane.set_external_editor_open(open);
    }

    pub(crate) fn apply_external_edit(&mut self, text: String) {
        self.bottom_pane.apply_external_edit(text);
    }

    fn on_ctrl_c(&mut self) {
        let key = key_hint::ctrl(KeyCode::Char('c'));
        let modal_or_popup_active = !self.bottom_pane.no_modal_or_popup_active();
        if self.bottom_pane.on_ctrl_c() == CancellationEvent::Handled {
            if modal_or_popup_active {
                self.quit_shortcut_expires_at = None;
                self.quit_shortcut_key = None;
                self.bottom_pane.clear_quit_shortcut_hint();
            } else {
                self.arm_quit_shortcut(key);
            }
            return;
        }
        if self.quit_shortcut_active_for(key) {
            self.app_event_tx.send(AppEvent::Exit);
            return;
        }
        self.arm_quit_shortcut(key);
        if self.bottom_pane.is_task_running() && !self.interrupt_active_turn() {
            self.app_event_tx.send(AppEvent::Op(Op::Interrupt));
        }
    }

    /// Ctrl-D quits only from an empty composer with no overlay open.
    fn on_ctrl_d(&mut self) -> bool {
        let key = key_hint::ctrl(KeyCode::Char('d'));
        if self.quit_shortcut_active_for(key) {
            self.app_event_tx.send(AppEvent::Exit);
            return true;
        }
        if !self.bottom_pane.composer_is_empty() || !self.bottom_pane.no_modal_or_popup_active() {
            return false;
        }
        self.arm_quit_shortcut(key);
        true
    }

    fn quit_shortcut_active_for(&self, key: KeyBinding) -> bool {
        self.quit_shortcut_key == Some(key)
            && self
                .quit_shortcut_expires_at
                .is_some_and(|expires_at| Instant::now() < expires_at)
    }

    fn arm_quit_shortcut(&mut self, key: KeyBinding) {
        self.quit_shortcut_expires_at = Some(Instant::now() + QUIT_SHORTCUT_TIMEOUT);
        self.quit_shortcut_key = Some(key);
        self.bottom_pane.show_quit_shortcut_hint(key);
        self.frame_requester
            .schedule_frame_in(QUIT_SHORTCUT_TIMEOUT);
    }

    pub(super) fn add_to_history(&mut self, cell: impl HistoryCell + 'static) {
        self.add_boxed_history(Box::new(cell));
    }

    fn add_boxed_history(&mut self, cell: Box<dyn HistoryCell>) {
        self.close_tool_group();
        self.app_event_tx.send(AppEvent::InsertHistoryCell(cell));
    }

    /// Hands the transcript an entry that changes in place from its start.
    fn insert_live_entry(&mut self, entry: Arc<dyn HistoryCell>) {
        self.close_tool_group();
        self.app_event_tx.send(AppEvent::InsertLiveEntry(entry));
    }

    /// A live entry completed: Scrollback's tail may write it.
    fn complete_live_entry(&self, entry: Arc<dyn HistoryCell>) {
        if !self.owned_transcript {
            self.app_event_tx.send(AppEvent::LiveEntryCompleted(entry));
        }
    }

    /// Whether an answer or a plan is streaming.
    pub(crate) fn has_active_stream(&self) -> bool {
        self.stream_controller.is_some() || self.plan_stream_controller.is_some()
    }

    pub(super) fn request_redraw(&self) {
        self.frame_requester.schedule_frame();
    }

    fn as_renderable(&self) -> RenderableItem<'_> {
        self.bottom_pane
            .composer
            .queue_on_enter
            .set(self.queue_on_enter());
        RenderableItem::Borrowed(&self.bottom_pane).inset(Insets::tlbr(1, 0, 0, 0))
    }
}

#[cfg(test)]
impl ChatWidget {
    pub(crate) fn set_footer_hits_for_test(
        &mut self,
        hits: Vec<(ratatui::layout::Rect, crate::appearance::SideItem)>,
    ) {
        self.bottom_pane.set_footer_hits_for_test(hits);
    }

    pub(crate) fn appearance(&self) -> &Appearance {
        &self.appearance
    }

    pub(crate) fn is_compacting(&self) -> bool {
        self.compacting
    }

    pub(crate) fn set_composer_text(&mut self, text: String) {
        self.set_composer_message(UserMessage::interactive(text));
    }

    pub(crate) fn has_live_entries(&self) -> bool {
        !self.live_thinking.is_empty()
            || !self.live_patch_preview.is_empty()
            || !self.running_tools.is_empty()
            || !self.executing_tools.is_empty()
            || self
                .work_entries
                .values()
                .any(|cell| !cell.cell().finished())
    }
}

impl Renderable for ChatWidget {
    fn render(&self, area: Rect, buf: &mut Buffer) {
        self.as_renderable().render(area, buf);
        self.last_rendered_width.set(Some(area.width as usize));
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
