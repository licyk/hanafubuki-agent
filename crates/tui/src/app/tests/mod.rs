//! The bridge end to end: a scripted model behind the standalone Agent,
//! its events through the bridge into the chat widget, and the chat drawn
//! on a vt100 screen.

use crate::appearance::Appearance;
use hanafubuki_agent::AgentTuiPreferences;
use std::sync::mpsc::channel;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hanafubuki_agent::test_support::{
    assistant_events, configure_test_provider, reasoning_answer_events, reasoning_tool_events,
    tool_events, FakeListing, FakeServer, MemorySecretStore,
};
use hanafubuki_agent::{
    AgentConfig, AgentDirs, AgentRuntime, AgentRuntimeHost, AgentRuntimeOptions, AgentStartOptions,
    ConfigOverrides, AGENT_SHUTDOWN_BUDGET,
};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::App;
use crate::agent_bridge::{AgentBridge, AgentReply, BackgroundSink, StatusSink};
use crate::app_event::{AppEvent, AppEventSender};
use crate::chatwidget::{ChatWidget, ChatWidgetInit};
use crate::custom_terminal::Terminal;
use crate::history_cell::HistoryRenderMode;
use crate::test_support::VT100Backend;
use crate::transcript_mode::TranscriptMode;
use crate::tui::{FrameRequester, Tui};

const WIDTH: u16 = 100;
const HEIGHT: u16 = 40;
const DEADLINE: Duration = Duration::from_secs(60);

/// The standalone Agent over a temporary home, with the scripted model as
/// its one Provider, and the interface on a vt100 screen, started as
/// `hanafubuki-agent` starts it: with no session.
struct Harness {
    home: tempfile::TempDir,
    _model_runtime: tokio::runtime::Runtime,
    server: FakeServer,
    runtime: Arc<AgentRuntime>,
    app: App,
    tui: Tui<VT100Backend>,
    events: crate::app::InputReceiver,
    text_sender: AppEventSender,
    frames: FrameRequester,
    frame_wakes: usize,
}

impl Harness {
    fn restart(mut self) -> Self {
        // The Provider stays at the same URL while only the Agent restarts.
        let model_runtime = std::mem::replace(
            &mut self._model_runtime,
            crate::test_support::model_runtime(),
        );
        let placeholder = self
            ._model_runtime
            .block_on(hanafubuki_agent::test_support::FakeServer::start(Vec::new()));
        let server = std::mem::replace(&mut self.server, placeholder);
        let home = std::mem::replace(&mut self.home, tempfile::tempdir().unwrap());
        drop(self);
        Self::serving(
            home,
            model_runtime,
            server,
            false,
            TranscriptMode::Terminal,
            |_| {},
            None,
        )
    }

    fn start(responses: Vec<Vec<u8>>) -> Self {
        Self::start_with(responses, true, TranscriptMode::Terminal)
    }

    /// The interface as it starts by default: owning the transcript on the
    /// alternate screen.
    fn owned(responses: Vec<Vec<u8>>) -> Self {
        Self::start_with(responses, true, TranscriptMode::Owned)
    }

    /// `with_provider: false` leaves the configuration with no Provider.
    fn start_with(responses: Vec<Vec<u8>>, with_provider: bool, mode: TranscriptMode) -> Self {
        let responses = responses
            .into_iter()
            .map(|body| (body, Duration::ZERO))
            .collect();
        Self::start_timed(responses, with_provider, mode)
    }

    /// Each response is sent after its delay.
    fn start_timed(
        responses: Vec<(Vec<u8>, Duration)>,
        with_provider: bool,
        mode: TranscriptMode,
    ) -> Self {
        Self::start_configured(responses, with_provider, mode, |_| {})
    }

    /// `configure` changes the configuration before the Agent starts.
    fn start_configured(
        responses: Vec<(Vec<u8>, Duration)>,
        with_provider: bool,
        mode: TranscriptMode,
        configure: impl FnOnce(&AgentConfig),
    ) -> Self {
        Self::start_layered(responses, with_provider, mode, configure, None)
    }

    /// [`Self::start_configured`], under the profile `profile` (`-p`).
    fn start_layered(
        responses: Vec<(Vec<u8>, Duration)>,
        with_provider: bool,
        mode: TranscriptMode,
        configure: impl FnOnce(&AgentConfig),
        profile: Option<&str>,
    ) -> Self {
        let home = tempfile::tempdir().unwrap();
        Self::start_in(home, responses, with_provider, mode, configure, profile)
    }

    /// [`Self::start_layered`] over `home`, which an earlier run may have
    /// used.
    fn start_in(
        home: tempfile::TempDir,
        responses: Vec<(Vec<u8>, Duration)>,
        with_provider: bool,
        mode: TranscriptMode,
        configure: impl FnOnce(&AgentConfig),
        profile: Option<&str>,
    ) -> Self {
        let model_runtime = crate::test_support::model_runtime();
        let server = model_runtime.block_on(FakeServer::start(responses));
        Self::serving(
            home,
            model_runtime,
            server,
            with_provider,
            mode,
            configure,
            profile,
        )
    }

    /// The test Provider answers `GET …/models` with `listings`, in order
    /// ([`FakeServer::with_listings`]), and nothing else.
    fn listing(
        listings: Vec<FakeListing>,
        mode: TranscriptMode,
        configure: impl FnOnce(&AgentConfig),
    ) -> Self {
        let model_runtime = crate::test_support::model_runtime();
        let server = model_runtime.block_on(FakeServer::with_listings(Vec::new(), listings));
        let home = tempfile::tempdir().unwrap();
        Self::serving(home, model_runtime, server, true, mode, configure, None)
    }

    fn serving(
        home: tempfile::TempDir,
        model_runtime: tokio::runtime::Runtime,
        server: FakeServer,
        with_provider: bool,
        mode: TranscriptMode,
        configure: impl FnOnce(&AgentConfig),
        profile: Option<&str>,
    ) -> Self {
        let cwd = home.path().join("project");
        std::fs::create_dir_all(cwd.join(".git")).unwrap();
        let settings_path = home.path().join("config.toml");
        if !settings_path.exists() {
            std::fs::write(settings_path, "disabledPlugins = [\"titles\"]\n").unwrap();
        }
        let config = AgentConfig::new(home.path());
        if with_provider {
            configure_test_provider(&config, &server.base_url, None);
        }
        configure(&config);

        let (sender, events) = channel();
        let (input_sender, input_events) = channel();
        let sender = AppEventSender::with_input(sender, Some(input_sender));
        let runtime = AgentRuntime::standalone(
            AgentRuntimeOptions {
                dirs: AgentDirs {
                    config_dir: home.path().to_path_buf(),
                    data_dir: home.path().join("data"),
                },
                bundled_skills: None,
                cwd,
                add_dirs: Vec::new(),
                profile: profile.map(str::to_string),
                overrides: ConfigOverrides::default(),
                start: AgentStartOptions::default(),
            },
            AgentRuntimeHost {
                secrets: Some(Arc::new(MemorySecretStore::default())),
                status: Arc::new(StatusSink(sender.clone())),
                background: Arc::new(BackgroundSink(sender.clone())),
                ..AgentRuntimeHost::default()
            },
        )
        .unwrap();
        let runtime = Arc::new(runtime);
        runtime.start();
        let agent = runtime.wait_until_started(DEADLINE).unwrap();

        let bridge = AgentBridge::new(runtime.clone(), agent, None, None, sender.clone());
        let frames = FrameRequester::new(sender.clone());
        let chat_widget = ChatWidget::new(ChatWidgetInit {
            app_event_tx: sender.clone(),
            frame_requester: frames.clone(),
            enhanced_keys_supported: false,
            directory: "/project".to_string(),
            owned_transcript: mode.is_owned(),
            fullscreen_preference: true,
            model_override: false,
            appearance: Appearance::new(&AgentTuiPreferences::default(), "/project".to_string()).0,
        });
        let state = bridge.interface_state();
        let mut app = App::new(
            chat_widget,
            bridge,
            sender.clone(),
            mode,
            HistoryRenderMode::Rich,
            state,
        );
        let mut terminal = Terminal::with_options(VT100Backend::new(WIDTH, HEIGHT)).unwrap();
        terminal.set_viewport_area(ratatui::layout::Rect::new(0, HEIGHT - 1, WIDTH, 1));
        let mut tui = Tui::new(terminal);
        if mode.is_owned() {
            app.enter_owned_screen(&mut tui).unwrap();
        }
        let opened = app.bridge.no_session().unwrap();
        if let Some(update) = app
            .bridge
            .reply(AgentReply::SessionOpened(Box::new(opened)))
        {
            app.show_update(update);
        }
        Self {
            home,
            _model_runtime: model_runtime,
            server,
            runtime,
            app,
            tui,
            events: crate::app::InputReceiver::from_receivers(input_events, events)
                .with_input_wake(sender.input_wake()),
            text_sender: sender,
            frames,
            frame_wakes: 0,
        }
    }

    fn unfold_tools(&mut self) {
        self.pump_until_screen_shows("▸ Worked for");
        self.click_on("▸ Worked for");
        self.app.draw(&mut self.tui).unwrap();
    }

    fn type_and_submit(&mut self, text: &str) {
        while self.app.chat_widget.report_open() && !self.app.workspace.settings_open() {
            self.key(KeyCode::Esc);
        }
        for character in text.chars() {
            self.key(KeyCode::Char(character));
        }
        // The user paused after typing. Advance the input clock without
        // sleeping or waiting for a terminal redraw.
        self.key_at(
            KeyCode::Enter,
            KeyModifiers::NONE,
            Instant::now() + Duration::from_secs(1),
        );
    }

    fn key(&mut self, code: KeyCode) {
        self.key_with(code, KeyModifiers::NONE);
    }

    fn key_with(&mut self, code: KeyCode, modifiers: KeyModifiers) {
        self.key_at(code, modifiers, Instant::now());
    }

    fn key_at(&mut self, code: KeyCode, modifiers: KeyModifiers, at: Instant) {
        let event = AppEvent::Key(KeyEvent::new(code, modifiers), at);
        assert!(self.app.handle_event(&mut self.tui, event));
    }

    fn wait_for_picker(&mut self) -> String {
        self.pump_until("the first resume page", |harness| {
            let screen = harness.screen();
            screen.contains("Resume a previous session") && !screen.contains("Loading sessions")
        });
        self.screen()
    }

    /// Runs the app loop's steps until the screen shows `text`.
    fn pump_until_screen_shows(&mut self, text: &str) -> String {
        self.pump_until(&format!("the screen to show {text:?}"), |harness| {
            harness.screen().contains(text)
        });
        self.screen()
    }

    /// Runs the app loop's steps until the conversation shows `text`, which
    /// may be scrolled off the screen.
    fn pump_until_transcript_shows(&mut self, text: &str) {
        self.pump_until(&format!("the transcript to show {text:?}"), |harness| {
            harness.transcript().contains(text)
        });
    }

    /// Down in the settings center until the selected row is `label`, then
    /// up when it is above.
    ///
    /// The walk is bounded by the screen no longer changing rather than by a
    /// count of keystrokes: the settings center grows a tab or a row every so
    /// often, and a fixed 80 steps quietly became too few to reach the rows
    /// past the middle — which failed on a runner and not here.
    fn select_setting(&mut self, label: &str) {
        let selected = format!("› {label}");
        // Down to the end of the list, then up until the row is found: the
        // list grows, so how far down it is cannot be a fixed number.
        let mut previous = String::new();
        for _ in 0..400 {
            self.app.draw(&mut self.tui).unwrap();
            let screen = self.screen();
            if screen
                .lines()
                .any(|line| line.trim_start().starts_with(&selected))
            {
                return;
            }
            // Nothing moved: this is the last row.
            if screen == previous {
                break;
            }
            previous = screen;
            self.key(KeyCode::Down);
        }
        for _ in 0..400 {
            self.app.draw(&mut self.tui).unwrap();
            let screen = self.screen();
            if screen
                .lines()
                .any(|line| line.trim_start().starts_with(&selected))
            {
                return;
            }
            self.key(KeyCode::Up);
        }
        panic!("no row {label}:\n{}", self.screen());
    }

    /// The text row `label` of the settings center edited to `text`, and
    /// saved when it saves at once.
    fn edit_setting(&mut self, label: &str, text: &str) {
        self.select_setting(label);
        self.key(KeyCode::Enter);
        for character in text.chars() {
            self.key(KeyCode::Char(character));
        }
        self.key(KeyCode::Enter);
        self.pump_until("the change to be saved", |harness| {
            !harness.screen().contains("Saving…")
        });
    }

    /// Waits for the settings center's page to close (its views done), then
    /// closes the center, a page at a time.
    fn leave_settings(&mut self) {
        self.pump_until("the page to close", |harness| {
            harness
                .app
                .workspace
                .settings()
                .is_some_and(|center| center.hosted_command().is_none())
        });
        for _ in 0..8 {
            if self.app.workspace.settings().is_none() {
                return;
            }
            self.key(KeyCode::Esc);
        }
        panic!("the center stays open:\n{}", self.screen());
    }

    /// Runs the app loop's steps until `done` holds.
    fn pump_until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + DEADLINE;
        loop {
            self.draw_frame();
            if done(self) {
                return;
            }
            let wait = deadline.saturating_duration_since(Instant::now());
            assert!(
                !wait.is_zero(),
                "waited in vain for {what}:\n{}\n-- transcript --\n{}",
                self.screen(),
                self.transcript()
            );
            // Wake for the app's scheduled frame as the app loop does: an
            // animation's deadline must not wait behind the event queue.
            let until_frame = self.app.next_frame.map_or(wait, |at| {
                wait.min(at.saturating_duration_since(Instant::now()))
            });
            let wait = until_frame.min(Duration::from_millis(100));
            if wait.is_zero() {
                continue;
            }
            let Ok(first) = self.events.recv_timeout(wait) else {
                continue;
            };
            // Coalesce queued frame requests as the app loop does; painting the
            // welcome animation for every typed character can starve replies.
            let mut next = Some(first);
            while let Some(event) = next.take() {
                let frame_request = matches!(event, AppEvent::Redraw | AppEvent::ScheduleFrame(_));
                if matches!(event, AppEvent::ScheduleFrame(_)) {
                    self.frame_wakes += 1;
                }
                assert!(self.app.handle_event(&mut self.tui, event));
                self.app.consume_scheduled_frame(Some(&self.frames));
                if !frame_request {
                    break;
                }
                next = self.events.try_recv().ok();
            }
        }
    }

    /// Waits until the chat has seen the session's turn end, so the
    /// commands a running turn forbids run.
    fn pump_until_turn_ends(&mut self) {
        self.pump_until("the turn to end", |harness| {
            !harness.app.chat_widget.is_task_running()
        });
        // What the turn's end sent (its answer's last rows and their
        // consolidation) is taken too, as the loop would before a key.
        while let Ok(event) = self.events.try_recv() {
            assert!(self.app.handle_event(&mut self.tui, event));
        }
        self.draw_frame();
    }

    /// One frame as the app loop draws it: the shared pending deadline is
    /// scheduled first, then the frame that is due now is painted.
    fn draw_frame(&mut self) {
        self.app.consume_scheduled_frame(Some(&self.frames));
        self.app.draw(&mut self.tui).unwrap();
    }

    fn screen(&self) -> String {
        self.tui.terminal.backend().vt100().screen().contents()
    }

    /// The text of the cells the session's transcript holds.
    fn transcript(&self) -> String {
        self.app
            .transcript_cells
            .iter()
            .flat_map(|cell| cell.display_lines(WIDTH))
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = self.runtime.shutdown(AGENT_SHUTDOWN_BUDGET);
    }
}

fn command_call(command: &str) -> Vec<u8> {
    tool_events("exec_command", &command_arguments(command))
}

fn command_arguments(command: &str) -> String {
    serde_json::json!({
        "cmd": command,
        "shell": null,
        "login": null,
        "tty": null,
        "yield_time_ms": 30_000,
        "max_output_bytes": 32_768,
        "workdir": null
    })
    .to_string()
}

#[test]
fn in_fullscreen_a_tool_call_is_one_entry_in_every_frame_from_its_start() {
    let labelled = String::from_utf8(assistant_events("The command ran.")).unwrap();
    let unlabelled = labelled.replace(r#","phase":"final_answer""#, "");
    for answer in [labelled, unlabelled] {
        // Hold the provider after the message has streamed, before the turn succeeds.
        let boundary = answer
            .find(r#"data: {"type":"response.completed""#)
            .unwrap();
        let (message, completion) = answer.split_at(boundary);
        let mut harness = Harness::owned(vec![
            command_call("echo in-place-output"),
            [message, hanafubuki_agent::test_support::HOLD, completion]
                .concat()
                .into_bytes(),
        ]);
        harness.type_and_submit("Run the command.");
        harness.pump_until_screen_shows("Yes, proceed");
        harness.key(KeyCode::Char('y'));
        // The approval's decision names the command too.
        let shows_call = |text: &str| {
            text.contains("Running echo in-place-output")
                || text.contains("Ran echo in-place-output")
        };
        let calls = |harness: &Harness| {
            harness
                .app
                .transcript_cells
                .iter()
                .filter(|cell| shows_call(&cell_text(cell.as_ref())))
                .count()
        };
        let started = std::cell::Cell::new(false);
        harness.pump_until("the answer", |harness| {
            let screen = harness.screen();
            if started.get() {
                assert!(shows_call(&screen), "a frame lost the call:\n{screen}");
            }
            started.set(shows_call(&screen));
            assert!(calls(harness) <= 1, "{}", harness.transcript());
            screen.contains("The command ran.")
        });
        let screen = harness.screen();
        assert!(
            shows_call(&screen) && !screen.contains("▸ Worked for"),
            "{screen}"
        );
        harness.server.hold.notify_one();
        harness.unfold_tools();
        harness.pump_until("the output", |harness| {
            has_output_row(&harness.screen(), "in-place-output")
        });
        assert!(!harness.screen().contains("Running echo"));
        assert_eq!(calls(&harness), 1);
    }
}

/// Whether a row of `screen` is `output` alone, as a call's output row
/// is, under the header that names the command.
fn has_output_row(screen: &str, output: &str) -> bool {
    screen
        .lines()
        .any(|row| row.trim().trim_start_matches("└").trim() == output)
}

fn cell_text(cell: &dyn crate::history_cell::HistoryCell) -> String {
    cell.display_lines(WIDTH)
        .iter()
        .flat_map(|line| line.spans.iter().map(|span| span.content.as_ref()))
        .collect()
}

impl Harness {
    fn disable_composer_stars_for_snapshot(&mut self) {
        let mut preferences = self.app.chat_widget.preferences().clone();
        preferences.composer_stars = false;
        self.app.apply_preferences(preferences);
        self.app.draw(&mut self.tui).unwrap();
    }

    /// The last `rows` rows of the screen.
    fn bottom_rows(&self, rows: usize) -> String {
        let screen = self.screen();
        let lines: Vec<&str> = screen.lines().collect();
        lines[lines.len().saturating_sub(rows)..].join("\n")
    }

    fn config_file(&self) -> String {
        std::fs::read_to_string(self.home.path().join("config.toml")).unwrap()
    }
}

#[test]
fn owned_mode_draws_the_conversation_on_the_alternate_screen() {
    let mut harness = Harness::owned(vec![assistant_events("The answer is 42.")]);
    harness.pump_until_screen_shows("fixture-model");
    assert!(harness
        .tui
        .terminal
        .backend()
        .vt100()
        .screen()
        .alternate_screen());
    harness.type_and_submit("What is the answer?");
    let screen = harness.pump_until_screen_shows("The answer is 42.");
    assert!(screen.contains("› What is the answer?"), "{screen}");
    // The composer stays at the bottom, below the conversation.
    let composer = screen.find("Ask the Agent to do anything").expect(&screen);
    assert!(
        composer > screen.find("The answer is 42.").unwrap(),
        "{screen}"
    );
}

#[test]
fn a_scrolled_owned_transcript_offers_the_way_back_to_the_latest() {
    let mut harness = Harness::owned(Vec::new());
    harness.pump_until_screen_shows("fixture-model");
    for note in 0..60 {
        harness
            .app
            .chat_widget
            .add_info_message(format!("note {note:02}"));
    }
    harness.pump_until_screen_shows("note 59");
    harness.key(KeyCode::PageUp);
    harness.disable_composer_stars_for_snapshot();
    let scrolled = harness.screen();
    assert!(!scrolled.contains("note 59"), "{scrolled}");
    let rows: Vec<_> = scrolled.lines().collect();
    let status = rows
        .iter()
        .rposition(|row| row.contains("fixture-model"))
        .unwrap();
    assert!(rows[status + 1].contains("esc latest"), "{scrolled}");
    insta::assert_snapshot!(harness.bottom_rows(6));

    // Esc returns to the latest output, and so does Enter on an empty
    // composer.
    harness.key(KeyCode::Esc);
    let latest = harness.pump_until_screen_shows("note 59");
    assert!(!latest.contains("Back to bottom"), "{latest}");
    harness.key(KeyCode::PageUp);
    harness.app.draw(&mut harness.tui).unwrap();
    assert!(harness.screen().contains("Back to bottom"));
    harness.key(KeyCode::Enter);
    harness.pump_until_screen_shows("note 59");
    assert_eq!(harness.app.bridge.session_id(), None);
}

#[test]
fn ctrl_t_shows_the_owned_transcript_in_detail_in_place() {
    let mut harness = Harness::owned(vec![reasoning_answer_events(
        "Weighing the **question**.",
        "The answer is 42.",
    )]);
    harness.type_and_submit("What is the answer?");
    harness.pump_until_screen_shows("The answer is 42.");
    harness.pump_until_turn_ends();
    let compact = harness.pump_until_screen_shows("▸ Worked for");
    assert!(!compact.contains("• Thought ·"), "{compact}");
    assert!(!compact.contains("Weighing the question."), "{compact}");

    harness.key_with(KeyCode::Char('t'), KeyModifiers::CONTROL);
    let detailed = harness.pump_until_screen_shows("Weighing the question.");
    assert!(harness.app.transcript_view.is_detailed());
    // Still the conversation's screen, with the composer below.
    assert!(
        detailed.contains("Ask the Agent to do anything"),
        "{detailed}"
    );

    harness.key(KeyCode::Esc);
    harness.app.draw(&mut harness.tui).unwrap();
    assert!(!harness.app.transcript_view.is_detailed());
    assert!(!harness.screen().contains("Weighing the question."));
    harness.key_with(KeyCode::Char('t'), KeyModifiers::CONTROL);
    harness.key_with(KeyCode::Char('t'), KeyModifiers::CONTROL);
    assert!(!harness.app.transcript_view.is_detailed());
}

#[test]
fn the_terminal_transcript_overlay_holds_the_tail_until_it_closes() {
    let mut harness = Harness::start(Vec::new());
    harness.pump_until_screen_shows("fixture-model");
    harness.key_with(KeyCode::Char('t'), KeyModifiers::CONTROL);
    harness.pump_until_screen_shows("T R A N S C R I P T");
    harness
        .app
        .chat_widget
        .add_info_message("written while open".to_string());
    harness.pump_until_screen_shows("written while open");
    let in_tail = |harness: &Harness| {
        harness
            .app
            .tail
            .cells()
            .iter()
            .any(|cell| cell_text(cell.as_ref()).contains("written while open"))
    };
    assert!(in_tail(&harness));

    harness.key(KeyCode::Char('q'));
    harness.app.draw(&mut harness.tui).unwrap();
    assert!(in_tail(&harness));
    let screen = harness.screen();
    assert!(!screen.contains("T R A N S C R I P T"), "{screen}");
    assert!(screen.contains("written while open"), "{screen}");
}

#[test]
fn raw_and_tui_save_the_interface_preferences() {
    let mut harness = Harness::owned(Vec::new());
    harness.pump_until_screen_shows("fixture-model");
    harness.type_and_submit("/raw on");
    harness.pump_until_screen_shows("Raw output on.");
    assert_eq!(harness.app.render_mode, HistoryRenderMode::Raw);
    assert!(harness.config_file().contains("rawOutput = true"));
    harness.type_and_submit("/raw");
    harness.pump_until_screen_shows("Raw output off.");
    assert_eq!(harness.app.render_mode, HistoryRenderMode::Rich);

    // `/tui` is the center's section, at its first row.
    harness.type_and_submit("/tui");
    harness.pump_until_screen_shows("› Fullscreen");
    harness.key(KeyCode::Enter);
    harness.pump_until_screen_shows("Saved · applies at next launch");
    let config = harness.config_file();
    assert!(config.contains("fullscreenTranscript = false"), "{config}");
    assert!(config.contains("rawOutput = false"), "{config}");
}

mod agents;
mod appearance;
mod backtrack;
mod colour;
mod compaction;
mod composer_prediction;
mod compression;
mod context;
mod diffs;
mod external_editor;
mod features;
mod history_search;
mod hyperlinks;
mod math;
mod mermaid;
mod model_list;
mod paste_image;
mod phase0;
mod phase1;
mod phase2;
mod phase3;
mod phase5;
mod plugins;
mod preferences;
mod queue;
mod rendering;
mod resize;
mod scrollback;
mod session;
mod session_commands;
mod settings;
mod settings_center;
mod shell;
mod shortcuts;
mod side;
mod side_agents;
mod sidebar;
mod sidebar_files;
mod stability;
mod streaming;
mod subagents;
mod tasks;
mod thinking;
mod tools;
mod update_notice;
mod update_prompt;
mod vim;
mod wake;
mod welcome;
mod workspace_commands;

mod trajectory;
