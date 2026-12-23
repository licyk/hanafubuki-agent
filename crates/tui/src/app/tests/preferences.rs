//! `/keymap`, `/presets`, `/raw`, `/warnings` (the roles' issues among
//! them) and the memory store end to end
//! over the standalone Agent: driven by keys, with what they saved read
//! back from `config.toml` and what they changed seen on the screen. Also
//! the server's `settings.changed` and `interface.changed` notices: a new
//! preference set and the interface state are adopted whole.

use hanafubuki_agent::test_support::assistant_events;
use hanafubuki_agent::{
    AgentInterfacePatch, AgentSessionId, AgentStatusLineOverflow, AgentTuiPreferences,
    AgentTuiPreferencesPatch, AgentTuiPreset, SettingChange, SettingWriteOp, SettingsWrite,
};
use ratatui::crossterm::event::{KeyCode, KeyModifiers};
use serde_json::json;

use super::Harness;
use crate::app::preferences::shadowed;
use crate::app_event::AppEvent;
use crate::history_cell::HistoryRenderMode;
use crate::transcript_mode::TranscriptMode;

impl Harness {
    fn ctrl(&mut self, letter: char) {
        self.key_with(KeyCode::Char(letter), KeyModifiers::CONTROL);
    }

    pub(super) fn type_text(&mut self, text: &str) {
        for character in text.chars() {
            self.key(KeyCode::Char(character));
        }
    }

    /// Runs `command` and waits for its view's `title`.
    fn open(&mut self, command: &str, title: &str) -> String {
        self.type_and_submit(command);
        self.pump_until_screen_shows(title)
    }

    /// Writes `patch` as a setup step, outside the interface.
    fn write_tui_preferences(
        &self,
        patch: AgentTuiPreferencesPatch,
    ) -> Result<AgentTuiPreferences, String> {
        let agent = self.runtime.slot().agent().unwrap();
        let call = agent.clone();
        agent
            .runtime()
            .block_on(async move { call.write_tui_preferences(patch).await })
            .unwrap()
    }
}

#[test]
fn keymap_rebinds_ctrl_t_with_a_captured_key_and_refuses_a_conflict() {
    let mut harness = Harness::start(Vec::new());
    harness.open("/keymap", "Pick an action");
    harness.type_text("open_transcript");
    harness.key(KeyCode::Enter);
    harness.pump_until_screen_shows("Replace with a key");
    harness.key(KeyCode::Enter);
    harness.pump_until_screen_shows("Press the new key now");
    // Ctrl-R is reserved for history search.
    harness.ctrl('r');
    let refused = harness.pump_until_screen_shows("is bound to both");
    assert!(refused.contains("composer.history_search"), "{refused}");
    // Ctrl-Y is the editor's yank.
    harness.ctrl('y');
    harness.pump_until_screen_shows("and editor.yank");
    harness.ctrl('q');
    // The center says what its page saved: the transcript is behind it.
    harness.pump_until_screen_shows("global.open_transcript: ctrl-q.");
    assert!(harness.app.workspace.settings().is_some());
    harness.leave_settings();
    assert!(!harness
        .transcript()
        .contains("global.open_transcript: ctrl-q."));
    let file = harness.config_file();
    assert!(file.contains("open_transcript = \"ctrl-q\""), "{file}");

    // Ctrl-T no longer opens the transcript; Ctrl-Q does.
    harness.ctrl('t');
    harness.app.draw(&mut harness.tui).unwrap();
    assert!(!harness.screen().contains("T R A N S C R I P T"));
    harness.ctrl('q');
    harness.pump_until_screen_shows("T R A N S C R I P T");
    harness.key(KeyCode::Char('q'));

    // `/keymap debug` lists it as configured.
    harness.type_and_submit("/keymap debug");
    harness.pump_until_screen_shows("/keymap");
    let mut debug = String::new();
    loop {
        harness.app.draw(&mut harness.tui).unwrap();
        let page = harness.screen();
        debug.push_str(&page);
        debug.push('\n');
        if page.contains("global.open_transcript") {
            break;
        }
        harness.key(KeyCode::PageDown);
        harness.app.draw(&mut harness.tui).unwrap();
        assert_ne!(page, harness.screen(), "binding missing from report");
    }
    let line = debug
        .lines()
        .find(|line| line.trim_start().starts_with("global.open_transcript"))
        .expect(&debug);
    assert!(
        line.contains("ctrl-q") && line.contains("(configured)"),
        "{line}"
    );
}

#[test]
fn the_leader_chord_starts_select_mode_and_a_chord_can_be_captured() {
    let mut harness = Harness::owned(Vec::new());
    harness.ctrl('x');
    harness.key(KeyCode::Char('['));
    harness.pump_until_screen_shows("Nothing to select yet");

    harness.open("/keymap", "Pick an action");
    harness.type_text("toggle_thinking");
    harness.key(KeyCode::Enter);
    harness.pump_until_screen_shows("Replace with two keys");
    harness.key(KeyCode::Down);
    harness.key(KeyCode::Enter);
    harness.pump_until_screen_shows("Press the first key");
    harness.ctrl('q');
    harness.pump_until_screen_shows("First key: ctrl-q");
    harness.key(KeyCode::Char('o'));
    harness.leave_settings();
    harness.pump_until_screen_shows("chat.toggle_thinking: ctrl-q o.");
    assert!(harness
        .config_file()
        .contains("toggle_thinking = \"ctrl-q o\""));
}

#[test]
fn presets_are_written_run_edited_and_deleted() {
    let mut harness = Harness::start(Vec::new());
    harness.open("/presets", "No presets saved");
    harness.key(KeyCode::Char('n'));
    harness.pump_until_screen_shows("New preset");
    // Slot, Input, Label, Save.
    harness.key(KeyCode::Tab);
    harness.type_text("!ls");
    harness.key(KeyCode::Tab);
    harness.type_text("Status");
    harness.key(KeyCode::Tab);
    harness.key(KeyCode::Enter);
    // The error takes the focus to the input.
    harness.pump_until_screen_shows("not a shell command");
    harness.ctrl('u');
    harness.type_text("/status");
    harness.key(KeyCode::Tab);
    harness.key(KeyCode::Tab);
    harness.key(KeyCode::Enter);
    harness.leave_settings();
    harness.pump_until_screen_shows("Saved preset 1.");
    let file = harness.config_file();
    assert!(file.contains("[tui.presets.1]"), "{file}");
    assert!(file.contains("input = \"/status\""), "{file}");

    // A digit runs it through the slash commands, the center closed.
    harness.open("/presets", "1  Status");
    harness.key(KeyCode::Char('1'));
    harness.pump_until_screen_shows("Overview");
    assert!(harness.app.workspace.settings().is_none());

    // `e` edits the selected slot; the label emptied is removed.
    harness.open("/presets", "1  Status");
    harness.key(KeyCode::Char('e'));
    harness.pump_until_screen_shows("Edit preset 1");
    harness.key(KeyCode::Tab);
    harness.ctrl('e');
    harness.ctrl('u');
    harness.key(KeyCode::Tab);
    harness.key(KeyCode::Enter);
    // Saved off the loop: the second save said, the preset is taken.
    harness.leave_settings();
    harness.pump_until("the edit saved", |harness| {
        harness.screen().contains("Saved preset 1.")
    });
    assert_eq!(
        harness.app.bridge.tui_preferences().presets["1"],
        AgentTuiPreset {
            input: "/status".to_string(),
            label: None,
        }
    );

    // `d` asks, `y` deletes.
    harness.open("/presets", "1  /status");
    harness.key(KeyCode::Char('d'));
    harness.pump_until_screen_shows("Delete preset 1?");
    harness.key(KeyCode::Char('y'));
    harness.pump_until("the deletion saved", |harness| {
        harness.screen().contains("Deleted preset 1.")
    });
    assert!(harness.app.bridge.tui_preferences().presets.is_empty());
}

#[test]
fn a_message_preset_is_sent_and_one_starts_from_the_current_settings() {
    let mut harness = Harness::start(vec![assistant_events("Preset answered.")]);
    harness
        .write_tui_preferences(AgentTuiPreferencesPatch {
            presets: [(
                "3".to_string(),
                Some(AgentTuiPreset {
                    input: "Say hello".to_string(),
                    label: None,
                }),
            )]
            .into(),
            ..AgentTuiPreferencesPatch::default()
        })
        .map(|preferences| harness.app.apply_preferences(preferences))
        .unwrap();
    // The keymap's chat.open_presets: the leader, then p.
    harness.ctrl('x');
    harness.key(KeyCode::Char('p'));
    harness.pump_until_screen_shows("3  Say hello");
    harness.key(KeyCode::Char('3'));
    harness.pump_until_screen_shows("Preset answered.");
    assert_eq!(harness.server.requests().len(), 1);
    harness.pump_until_turn_ends();

    harness.open("/presets", "3  Say hello");
    harness.key(KeyCode::Char('s'));
    let choices = harness.pump_until_screen_shows("Start a preset from the current settings");
    assert!(
        choices.contains("/title activity session-title project-name"),
        "{choices}"
    );
    assert!(choices.contains("/model takes no argument"), "{choices}");
    assert!(choices.contains("/permissions manual"), "{choices}");
    // The terminal title's, under the permissions'.
    harness.key(KeyCode::Down);
    harness.key(KeyCode::Enter);
    harness.pump_until_screen_shows("New preset");
    // Its slot is the first free one; Save.
    harness.key(KeyCode::BackTab);
    harness.key(KeyCode::Enter);
    harness.leave_settings();
    harness.pump_until_screen_shows("Saved preset 1.");
    assert_eq!(
        harness.app.bridge.tui_preferences().presets["1"].input,
        "/title activity session-title project-name"
    );
}

#[test]
fn a_preset_a_higher_layer_replaces_is_shadowed() {
    let preset = |input: &str| AgentTuiPreset {
        input: input.to_string(),
        label: None,
    };
    let preferences = AgentTuiPreferences {
        presets: [("1".to_string(), preset("/status"))].into(),
        ..AgentTuiPreferences::default()
    };
    let same = AgentTuiPreferencesPatch {
        presets: [("1".to_string(), Some(preset("/status")))].into(),
        ..AgentTuiPreferencesPatch::default()
    };
    assert!(!shadowed(&same, &preferences));
    let replaced = AgentTuiPreferencesPatch {
        presets: [("1".to_string(), Some(preset("/diff")))].into(),
        ..AgentTuiPreferencesPatch::default()
    };
    assert!(shadowed(&replaced, &preferences));
}

#[test]
fn warnings_are_merged_counted_deduplicated_and_dismissed() {
    let mut harness = Harness::start(Vec::new());
    // A key the configuration does not know, read again after a write.
    let mut file = harness.config_file();
    file.push_str("\nunknownSetting = 1\n");
    std::fs::write(harness.home.path().join("config.toml"), file).unwrap();
    harness
        .write_tui_preferences(AgentTuiPreferencesPatch::default())
        .unwrap();
    let config = harness.app.bridge.config_warnings();
    assert!(
        config
            .iter()
            .any(|warning| warning.text.contains("unknownSetting")),
        "{config:?}"
    );
    harness.app.chat_widget.add_startup_warnings(
        vec![
            "tui.theme: no theme `missing`".to_string(),
            "tui.theme: no theme `missing`".to_string(),
        ],
        config,
    );
    harness.pump_until_screen_shows("2 warnings: /warnings");

    let list = harness.open("/warnings", "d dismiss");
    assert!(list.contains("1 configuration · 1 interface"), "{list}");
    assert!(
        list.contains("[interface] tui.theme: no theme `missing`"),
        "{list}"
    );
    // Newest first: the configuration's, read again for the view.
    let config = list.find("unknownSetting").expect(&list);
    assert!(config < list.find("[interface]").unwrap(), "{list}");
    harness.key(KeyCode::Char('d'));
    harness.pump_until_screen_shows("1 interface");
    harness.key(KeyCode::Esc);

    let list = harness.open("/warnings", "d dismiss");
    assert!(!list.contains("unknownSetting"), "{list}");
    harness.key(KeyCode::Char('d'));
    harness.pump_until("the view to close", |harness| {
        harness.app.chat_widget.no_modal_or_popup_active()
    });
    harness.type_and_submit("/warnings");
    harness.pump_until_screen_shows("No warnings.");
}

#[test]
fn warnings_list_the_issues_of_the_roles() {
    let mut harness = Harness::start(Vec::new());
    let agents = harness.home.path().join("agents");
    std::fs::create_dir_all(&agents).unwrap();
    std::fs::write(
        agents.join("orphan.toml"),
        "description = \"Lost.\"\nextends = \"nobody\"\n",
    )
    .unwrap();
    // A settings publication reads the roles again.
    let agent = harness.runtime.slot().agent().unwrap();
    harness
        .runtime
        .slot()
        .agent()
        .unwrap()
        .runtime()
        .block_on(async move { agent.reload_packages().await })
        .unwrap()
        .unwrap();

    let list = harness.open("/warnings", "d dismiss");
    // The file's path is long on some systems, so the line wraps.
    let flat = list.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("[roles] Role `orphan`:") && flat.contains("which no source defines"),
        "{list}"
    );
}

#[test]
fn memories_opens_the_memory_tab_whose_store_resets_after_asking() {
    let mut harness = Harness::start(Vec::new());
    let tab = harness.open("/memories", "Memory store");
    assert!(tab.contains("Use memories"), "{tab}");
    harness.app.close_settings_center(&mut harness.tui);

    harness.open("/config memory-store", "Reset memory");
    // Without a session, its contribution cannot change.
    assert!(harness.screen().contains("no session yet"));
    harness.key(KeyCode::Down);
    harness.key(KeyCode::Enter);
    let asked = harness.pump_until_screen_shows("Reset memory?");
    assert!(asked.contains("› Yes, reset memory"), "{asked}");
    harness.key(KeyCode::Enter);
    harness.pump_until_screen_shows("Memory was reset");
    // Esc goes back to the tab, whose row opened the page.
    harness.key(KeyCode::Esc);
    harness.pump_until_screen_shows("Use memories");
}

#[test]
fn the_contribution_follows_the_session() {
    let mut harness = Harness::start(vec![assistant_events("Hello.")]);
    harness.type_and_submit("Hi");
    harness.pump_until_screen_shows("Hello.");
    harness.pump_until_turn_ends();
    harness.open("/config memory-store", "This session contributes");
    let screen = harness.screen();
    assert!(!screen.contains("no session yet"), "{screen}");
    let session = harness.app.bridge.session_id().unwrap();
    let agent = harness.runtime.slot().agent().unwrap();
    let (before, _) = agent.memory_session_contribution(session).unwrap();
    harness.key(KeyCode::Char(' '));
    harness.pump_until("the contribution to change", |_| {
        agent.memory_session_contribution(session).unwrap().0 != before
    });
}

#[test]
fn a_rebound_key_takes_effect_in_owned_mode_and_the_old_one_types_nothing() {
    let mut harness = Harness::start_with(Vec::new(), true, TranscriptMode::Owned);
    harness
        .app
        .chat_widget
        .add_info_message("before".to_string());
    let preferences = harness
        .write_tui_preferences(AgentTuiPreferencesPatch {
            keymap: [(
                "global".to_string(),
                [("open_transcript".to_string(), Some(vec!["f6".to_string()]))].into(),
            )]
            .into(),
            ..AgentTuiPreferencesPatch::default()
        })
        .unwrap();
    assert!(harness.app.apply_preferences(preferences).is_empty());
    harness.key(KeyCode::F(6));
    assert!(harness.app.transcript_view.is_detailed());
    harness.ctrl('t');
    assert!(harness.app.transcript_view.is_detailed());
}

#[test]
fn a_save_does_not_repeat_what_the_keymap_cannot_use() {
    let mut harness = Harness::start(Vec::new());
    let mut file = harness.config_file();
    file.push_str("\n[tui.keymap.chat]\nnothing = \"ctrl-q\"\n");
    std::fs::write(harness.home.path().join("config.toml"), file).unwrap();
    harness.type_and_submit("/raw");
    harness.pump_until_screen_shows("Raw output on");
    harness.type_and_submit("/raw");
    harness.pump_until_screen_shows("Raw output off");
    let transcript = harness.transcript();
    assert!(!transcript.contains("no such action"), "{transcript}");
}

#[test]
fn clearing_the_display_keeps_the_session_and_the_copy_action_skips_the_picker() {
    let mut h = Harness::owned(vec![assistant_events("retained answer")]);
    let id = h.exchange("question", "retained answer");
    h.ctrl('l');
    h.pump_until("empty display", |h| !h.screen().contains("retained answer"));
    assert_eq!(h.app.bridge.session_id(), Some(id));
    h.ctrl('o');
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let event = h
            .events
            .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
            .expect("copy of last answer");
        if let crate::app_event::AppEvent::Command(crate::app_event::AppCommand::Copy(text)) =
            &event
        {
            assert_eq!(text, "retained answer");
            break;
        }
        assert!(h.app.handle_event(&mut h.tui, event));
    }
}

#[test]
fn the_copy_notice_sits_at_the_row_end_in_the_accent_colour_and_failure_in_red() {
    use crate::app_event::{AppCommand, AppEvent};
    let mut h = Harness::owned(vec![]);
    h.app.clipboard.capture_copies();
    h.app.handle_paste("draft".into());
    h.settle_events();

    assert!(h.app.handle_event(
        &mut h.tui,
        AppEvent::Command(AppCommand::Copy("private".into()))
    ));
    h.settle_events();
    let screen = h.screen();
    let (row, line) = screen
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("Copied 7 characters"))
        .unwrap_or_else(|| panic!("{screen}"));
    let column = line.find("Copied 7 characters").unwrap() as u16;
    let width = unicode_width::UnicodeWidthStr::width(line.trim_end()) as u16;
    assert!(
        column + "Copied 7 characters".len() as u16 >= width.saturating_sub(1),
        "the notice ends the row: {line:?}"
    );
    let cell = h.tui.terminal.previous_buffer()[(column, row as u16)].style();
    assert_eq!(cell.fg, Some(crate::style::accent_color()), "{line:?}");
    let expired = h.app.copy_notice.as_ref().unwrap().until;
    assert!(
        expired.duration_since(std::time::Instant::now()) > std::time::Duration::from_secs(4),
        "the notice lasts about five seconds"
    );

    h.app.expire_copy_feedback(expired);
    h.settle_events();
    assert!(h.app.handle_event(
        &mut h.tui,
        AppEvent::Command(AppCommand::Copy(String::new()))
    ));
    h.settle_events();
    let screen = h.screen();
    let (row, line) = screen
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("Copy failed"))
        .unwrap_or_else(|| panic!("{screen}"));
    let column = line.find("Copy failed").unwrap() as u16;
    let cell = h.tui.terminal.previous_buffer()[(column, row as u16)].style();
    assert_eq!(cell.fg, Some(ratatui::style::Color::Red), "{line:?}");
}

#[test]
fn copy_picker_reports_the_whole_answer_in_both_transcript_modes() {
    for mode in [TranscriptMode::Terminal, TranscriptMode::Owned] {
        let mut h = Harness::start_with(vec![assistant_events("ready")], true, mode);
        h.app.clipboard.capture_copies();
        h.exchange("question", "ready");
        h.open("/copy", "Whole answer");
        h.key(KeyCode::Enter);
        h.pump_until("answer copied", |h| {
            h.app.clipboard.captured.as_ref().unwrap().len() == 1
        });
        h.settle_events();
        let screen = h.screen();
        assert!(screen.contains("Copied 5 characters"), "{screen}");
        assert!(!h.transcript().contains("Copied"));
        assert_eq!(h.app.clipboard.captured.as_ref().unwrap(), &["ready"]);
        assert!(h.written().iter().all(|line| !line.contains("Copied")));
        let deadline = h.app.copy_notice.as_ref().unwrap().until;
        assert!(h.app.next_frame.is_some_and(|t| t <= deadline));
        h.app.expire_copy_feedback(deadline);
        h.settle_events();
        assert!(!h.screen().contains("Copied"));
        assert!(h.transcript().contains("ready"));
    }
}

#[test]
fn copy_feedback_rearms_after_failure_and_never_repeats_the_payload() {
    use crate::app_event::{AppCommand, AppEvent};
    let mut h = Harness::owned(vec![]);
    h.app.clipboard.capture_copies();
    h.app.handle_paste("draft".into());
    h.settle_events();
    let mut deadline = None;
    for (text, expected) in [
        ("", "Copy failed: nothing to copy"),
        ("private", "Copied 7 characters"),
        ("猫", "Copied 1 character"),
    ] {
        assert!(h
            .app
            .handle_event(&mut h.tui, AppEvent::Command(AppCommand::Copy(text.into()))));
        if let Some(old) = deadline {
            h.app.expire_copy_feedback(old);
        }
        h.settle_events();
        let screen = h.screen();
        assert!(screen.contains(expected), "{screen}");
        assert!(!screen.contains("private"));
        assert!(!screen.contains("猫"));
        assert_eq!(h.app.chat_widget.composer_text(), "draft");
        deadline = Some(h.app.copy_notice.as_ref().unwrap().until);
    }
    assert!(!h.transcript().contains("Copy"));
}

#[test]
fn copying_the_side_answer_only_notifies_the_focused_side() {
    let mut h = Harness::owned(vec![
        assistant_events("main answer"),
        assistant_events("other"),
    ]);
    h.app.clipboard.capture_copies();
    let parent = h.answered("hello", "main answer");
    h.type_and_submit("/side discussion");
    h.pump_until_screen_shows("other");
    h.pump_until_turn_ends();
    h.settle_sidebar();
    h.open("/copy", "Whole answer");
    h.key(KeyCode::Enter);
    let screen = h.pump_until_screen_shows("Copied 5 characters");
    let pane = h.app.workspace.last_layout().unwrap().focused;
    let (y, line) = screen
        .lines()
        .enumerate()
        .find(|(_, l)| l.contains("Copied"))
        .unwrap();
    let x = unicode_width::UnicodeWidthStr::width(&line[..line.find("Copied").unwrap()]);
    assert!(pane.contains((x as u16, y as u16).into()), "{screen}");
    assert_eq!(h.app.clipboard.captured.as_ref().unwrap(), &["other"]);
    h.key(KeyCode::Esc);
    h.pump_until("back on main", |h| {
        h.app.bridge.session_id() == Some(parent)
    });
    h.settle_events();
    assert!(!h.screen().contains("Copied"));
    assert!(h.app.copy_notice.is_none());
}

/// The server's `settings.changed` and `interface.changed` notices end to
/// end: another client writes the settings or the interface state on the
/// server, and the running terminal takes the new state whole through the
/// one entry (`adopt_tui_preferences` / `install_interface_state`).
impl Harness {
    /// Applies `write` on the server, as another client would have it.
    pub(super) fn write_server_settings(&self, write: SettingsWrite) {
        let agent = self.runtime.slot().agent().unwrap();
        let call = agent.clone();
        agent
            .runtime()
            .block_on(async move { call.write_setting_values(write).await })
            .unwrap()
            .unwrap();
    }

    /// Applies `patch` to the server's interface state, as another client
    /// would have it.
    fn patch_server_interface(&self, patch: AgentInterfacePatch) {
        let agent = self.runtime.slot().agent().unwrap();
        let call = agent.clone();
        agent
            .runtime()
            .block_on(async move { call.patch_interface_state(patch) })
            .unwrap()
            .unwrap();
    }

    /// Delivers `event` to the app and draws one frame.
    pub(super) fn deliver(&mut self, event: AppEvent) {
        assert!(self.app.handle_event(&mut self.tui, event));
        self.app.draw(&mut self.tui).unwrap();
    }
}

/// `settings.changed`: the new preferences take effect whole — the status
/// line (items, colours, overflow, palette), the terminal title, raw
/// output, rendering and the keymap.
#[test]
fn settings_changed_adopts_the_new_preferences_whole() {
    let mut harness = Harness::start(Vec::new());
    harness.pump_until_screen_shows("fixture-model");
    assert_eq!(harness.app.render_mode, HistoryRenderMode::Rich);

    harness.write_server_settings(SettingsWrite {
        changes: vec![
            SettingChange {
                key: "tui.statusLine".into(),
                op: SettingWriteOp::Set(json!(["current-dir", "model"])),
            },
            SettingChange {
                key: "tui.statusLineColors".into(),
                op: SettingWriteOp::Set(json!(false)),
            },
            SettingChange {
                key: "tui.statusLineOverflow".into(),
                op: SettingWriteOp::Set(json!("truncate")),
            },
            SettingChange {
                key: "tui.statusLinePalette".into(),
                op: SettingWriteOp::Set(json!(["model:cyan"])),
            },
            SettingChange {
                key: "tui.terminalTitle".into(),
                op: SettingWriteOp::Set(json!(["app-name"])),
            },
            SettingChange {
                key: "tui.rawOutput".into(),
                op: SettingWriteOp::Set(json!(true)),
            },
            SettingChange {
                key: "tui.rendering.tables".into(),
                op: SettingWriteOp::Set(json!(false)),
            },
        ],
    });
    harness.deliver(AppEvent::SettingsChanged { revision: 0 });

    let preferences = harness.app.chat_widget.preferences().clone();
    assert_eq!(
        preferences.status_line,
        vec!["current-dir".to_string(), "model".to_string()]
    );
    assert!(!preferences.status_line_colors);
    assert_eq!(
        preferences.status_line_overflow,
        AgentStatusLineOverflow::Truncate
    );
    assert_eq!(
        preferences.status_line_palette,
        vec!["model:cyan".to_string()]
    );
    assert_eq!(preferences.terminal_title, vec!["app-name".to_string()]);
    assert!(preferences.raw_output);

    // The appearance follows the preferences it was adopted with.
    let appearance = harness.app.chat_widget.appearance();
    assert_eq!(appearance.status_line_items(), ["current-dir", "model"]);
    assert!(!appearance.status_line_colors());
    assert_eq!(
        appearance.overflow_setting(),
        AgentStatusLineOverflow::Truncate
    );
    assert_eq!(appearance.palette_entries(), ["model:cyan"]);
    assert!(!appearance.terminal_title_items().is_empty());

    // Raw output and rendering took effect.
    assert_eq!(harness.app.render_mode, HistoryRenderMode::Raw);
    assert!(!crate::markdown_render::preferences::current().tables);

    // The terminal title was written from the new items.
    assert_eq!(
        harness.app.terminal_title.written().map(str::to_string),
        Some("hanafubuki-agent".to_string()),
        "the app name is the title now"
    );
}

/// `interface.changed`: the interface state is installed through
/// `install_interface_state` — mention usage and command usage and the
/// `/agents` marks are kept from the server's state, not cleared.
#[test]
fn interface_changed_installs_usage_and_marks_instead_of_clearing_them() {
    let mut harness = Harness::start(Vec::new());
    harness.pump_until_screen_shows("fixture-model");
    let pinned = AgentSessionId::new(7);

    harness.patch_server_interface(AgentInterfacePatch {
        pinned: vec![(pinned, true)],
        mention: Some("skill://one".into()),
        command: Some("model".into()),
        ..Default::default()
    });
    harness.deliver(AppEvent::InterfaceChanged { revision: 0 });

    assert!(harness.app.tui_state.agents.pinned.contains(&pinned));
    assert!(
        harness
            .app
            .tui_state
            .mention_usage
            .iter()
            .any(|identity| identity == "skill://one"),
        "mention usage installed: {:?}",
        harness.app.tui_state.mention_usage
    );

    // A `settings.changed` reload keeps the installed interface state: the
    // usage is not cleared as the old reload_server_preferences did.
    harness.deliver(AppEvent::SettingsChanged { revision: 0 });
    assert!(
        harness
            .app
            .tui_state
            .mention_usage
            .iter()
            .any(|identity| identity == "skill://one"),
        "mention usage survives a settings reload: {:?}",
        harness.app.tui_state.mention_usage
    );
    assert!(harness.app.tui_state.agents.pinned.contains(&pinned));
}

/// The `/keymap` page's stages are breadcrumbs of their own: the list is
/// `Settings › Keymap`, an action's menu adds its path, the capture adds
/// its row's name; Esc goes back one stage, and the command's crumb goes
/// back to its list.
#[test]
fn keymap_stages_are_breadcrumbs_and_escape_goes_back_one_stage() {
    let mut harness = Harness::start(Vec::new());
    harness.pump_until_screen_shows("fixture-model");
    harness.open("/keymap", "Pick an action");
    let screen = harness.screen();
    assert!(screen.contains("Settings › Keymap"), "{screen}");
    // The page is as tall as the settings center's body: more than the
    // popup's 8 rows are listed.
    assert!(
        screen
            .lines()
            .filter(|line| line.contains("global."))
            .count()
            > 8,
        "{screen}"
    );

    // Pick an action: its menu is a deeper page in the breadcrumbs.
    harness.type_text("open_transcript");
    harness.key(KeyCode::Enter);
    let screen = harness.pump_until_screen_shows("Replace with a key");
    assert!(
        screen.contains("Settings › Keymap › global.open_transcript"),
        "{screen}"
    );

    // Entering the capture names its own stage.
    harness.key(KeyCode::Enter);
    let screen = harness.pump_until_screen_shows("Press the new key now");
    assert!(
        screen.contains("Settings › Keymap › Replace with a key"),
        "{screen}"
    );
    // Esc in the capture goes back to the action's menu, not out.
    harness.key(KeyCode::Esc);
    let screen = harness.pump_until_screen_shows("Replace with a key");
    assert!(
        screen.contains("Settings › Keymap › global.open_transcript"),
        "{screen}"
    );
    assert!(harness.app.chat_widget.has_command_view("keymap"));

    // The command's own crumb goes back to the list: the view's Esc.
    let (row, column) = harness.find("Keymap");
    harness.click(column + 1, row);
    let screen = harness.pump_until_screen_shows("Pick an action");
    assert!(
        screen.lines().any(|line| {
            line.contains("Settings › Keymap") && !line.contains("global.open_transcript")
        }),
        "the breadcrumb is back on the command's own page: {screen}"
    );
    assert!(harness.app.chat_widget.has_command_view("keymap"));

    // Esc on the list leaves the page, back to Settings' own tabs.
    harness.key(KeyCode::Esc);
    harness.pump_until("the settings tabs", |harness| {
        !harness.app.chat_widget.has_command_view("keymap")
            && harness.screen().contains("esc close")
    });
    assert!(harness.app.workspace.settings().is_some());
}
