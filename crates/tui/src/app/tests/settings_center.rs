//! `/config`'s settings center end to end over the standalone Agent, in
//! both presentations: a toggle saved at once and taken by the interface,
//! a search across the tabs, an edit refused with its reason then saved, a
//! page that is a command's views returning to its row, a write a profile
//! overrides, and the pointer.

use ratatui::crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

use hanafubuki_agent::test_support::FakeListing;

use super::Harness;
use crate::app_event::AppEvent;
use crate::history_cell::HistoryRenderMode;
use crate::transcript_mode::TranscriptMode;

/// A models endpoint's answer listing `ids`.
fn the_models(ids: &[&str]) -> Vec<u8> {
    let data: Vec<_> = ids
        .iter()
        .map(|id| serde_json::json!({ "id": id }))
        .collect();
    serde_json::json!({ "data": data }).to_string().into_bytes()
}

impl Harness {
    /// A left press on the cell at `column` and `row`.
    pub(super) fn press_at(&mut self, column: u16, row: u16) {
        let event = AppEvent::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        });
        assert!(self.app.handle_event(&mut self.tui, event));
    }
}

/// The Model overrides' `a` is the same list `/model` is, over the
/// Providers: the model chosen is written as its own settings, and the
/// center comes back to the collection with it selected.
#[test]
fn a_model_override_is_added_from_the_list_of_the_providers_models() {
    let mut harness = Harness::listing(
        vec![FakeListing::ok(
            &String::from_utf8(the_models(&["first-model"])).unwrap(),
        )],
        TranscriptMode::Owned,
        |_| {},
    );
    harness.type_and_submit("/config providerModels");
    harness.pump_until_screen_shows("+ Add a model");
    harness.key(KeyCode::Char('a'));
    let screen = harness.pump_until_screen_shows("Add model overrides");
    assert!(
        screen.contains("Settings › Model overrides › Add a model"),
        "{screen}"
    );
    harness.pump_until_screen_shows("first-model");
    // The session's model is pinned first; the listing's follow it.
    harness.key(KeyCode::Down);
    harness.key(KeyCode::Enter);
    let screen = harness.pump_until_screen_shows("Added");
    assert!(
        screen.contains("Fixture Provider · first-model"),
        "{screen}"
    );
    let registry = harness.registry();
    let provider = registry
        .providers
        .iter()
        .find(|provider| provider.id == "provider-1")
        .unwrap();
    assert!(
        provider.models.contains_key("first-model"),
        "{:?}",
        provider.models
    );
}

#[test]
fn a_breadcrumb_leaves_the_hosted_model_picker_without_saving() {
    for mode in [TranscriptMode::Terminal, TranscriptMode::Owned] {
        let mut harness = Harness::start_with(Vec::new(), true, mode);
        harness.type_and_submit("/providers policy");
        harness.pump_until_screen_shows("Settings › Model policy");
        harness.select_setting("Model");
        let screen = harness.screen();
        let row = screen
            .lines()
            .position(|line| line.trim_start().starts_with("› Model "))
            .unwrap();
        harness.press_at(6, row as u16);
        harness.pump_until_screen_shows("Settings › Model policy › Model");
        assert!(harness.app.chat_widget.has_command_view("providers"));
        let previous = harness.registry().model_policy.model.clone();
        let (row, column) = harness.find("Model policy");
        harness.press_at(column, row);
        harness.pump_until("the model policy form", |harness| {
            !harness.app.chat_widget.has_command_view("providers")
                && harness.screen().contains("Reasoning effort")
        });
        assert_eq!(harness.registry().model_policy.model, previous);
        let (row, column) = harness.find("Settings");
        harness.press_at(column, row);
        harness.pump_until_screen_shows("esc close");
        assert!(!harness.screen().contains("Settings ›"));
    }
}

#[test]
fn a_toggle_saves_at_once_in_both_presentations() {
    for mode in [TranscriptMode::Terminal, TranscriptMode::Owned] {
        let mut harness = Harness::start_with(Vec::new(), true, mode);
        harness.type_and_submit("/config interface");
        harness.pump_until_screen_shows("Terminal interface");
        harness.select_setting("Raw output");
        harness.key(KeyCode::Enter);
        harness.pump_until_screen_shows("Saved");
        assert!(harness.config_file().contains("rawOutput = true"));
        // The interface takes it at once.
        assert_eq!(harness.app.render_mode, HistoryRenderMode::Raw);
        harness.key(KeyCode::Esc);
        harness.pump_until("the center to close", |harness| {
            harness.app.workspace.settings().is_none()
        });
    }
}

#[test]
fn config_roles_saves_the_prompt_file_without_overwriting_inline_instructions() {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(
        home.path().join("config.toml"),
        "[agents.writer]\ndescription = 'Writes.'\ninstructions = 'Fallback.'\n",
    )
    .unwrap();
    std::fs::create_dir_all(home.path().join("project")).unwrap();
    std::fs::write(home.path().join("project/writer.md"), "From file.\n").unwrap();
    let mut harness =
        Harness::start_in(home, Vec::new(), true, TranscriptMode::Owned, |_| {}, None);
    harness.type_and_submit("/config roles");
    harness.pump_until_screen_shows("writer");
    harness.select_setting("writer");
    harness.key(KeyCode::Enter);
    harness.pump_until_screen_shows("Instructions file");
    harness.edit_setting("Instructions file", "writer.md");
    harness.pump_until_screen_shows("Saved");
    let file = harness.config_file();
    assert!(
        file.contains("instructionsFile = \"writer.md\"") && file.contains("Fallback."),
        "{file}"
    );
    let agent = harness.runtime.slot().agent().unwrap();
    assert_eq!(
        agent
            .roles()
            .role("writer")
            .unwrap()
            .instructions
            .as_deref(),
        Some("From file.")
    );
    harness.select_setting("Instructions file");
    harness.key(KeyCode::Char('r'));
    harness.pump_until("the role to use its inline instructions again", |_| {
        agent
            .roles()
            .role("writer")
            .and_then(|role| role.instructions.as_deref())
            == Some("Fallback.")
    });
    assert!(!harness.config_file().contains("instructionsFile"));
}

#[test]
fn log_level_is_saved_from_general_and_network_contains_the_proxy_controls() {
    let mut harness = Harness::owned(Vec::new());
    harness.type_and_submit("/config network");
    let network = harness.pump_until_screen_shows("Manual proxy address");
    assert!(
        network.contains("Network proxy") && !network.contains("Log level"),
        "{network}"
    );
    let (row, col) = harness.find("General");
    harness.press_at(col, row);
    harness.select_setting("Log level");
    harness.key(KeyCode::Enter);
    harness.pump_until_screen_shows("Debug");
    harness.key(KeyCode::Char('5'));
    harness.pump_until_screen_shows("applies at next launch");
    assert!(harness.config_file().contains("logLevel = \"debug\""));
}

#[test]
fn a_search_finds_a_setting_of_another_tab_and_an_edit_says_why_it_is_refused() {
    let mut harness = Harness::start(Vec::new());
    harness.type_and_submit("/config");
    harness.pump_until_screen_shows("esc close");
    harness.key(KeyCode::Char('/'));
    for character in "source age".chars() {
        harness.key(KeyCode::Char(character));
    }
    harness.pump_until_screen_shows("Memory · Memory");
    harness.key(KeyCode::Enter);
    harness.key(KeyCode::Enter);
    for _ in 0..4 {
        harness.key(KeyCode::Backspace);
    }
    harness.key(KeyCode::Char('0'));
    harness.key(KeyCode::Enter);
    harness.pump_until_screen_shows("is between 1 and 3650");
    harness.key(KeyCode::Backspace);
    harness.key(KeyCode::Char('4'));
    harness.key(KeyCode::Char('5'));
    harness.key(KeyCode::Enter);
    harness.pump_until_screen_shows("Saved");
    let file = harness.config_file();
    assert!(file.contains("maxSourceAgeDays = 45"), "{file}");
}

#[test]
fn esc_from_a_page_returns_to_the_row_that_opened_it() {
    let mut harness = Harness::owned(Vec::new());
    harness.type_and_submit("/config interface");
    harness.pump_until_screen_shows("Terminal interface");
    harness.select_setting("Syntax theme");
    harness.key(KeyCode::Enter);
    harness.pump_until_screen_shows("Select Syntax Theme");
    assert!(harness.screen().contains("Settings › Syntax theme"));
    harness.key(KeyCode::Esc);
    harness.pump_until("the tab again", |harness| {
        harness
            .app
            .workspace
            .settings()
            .is_some_and(|center| center.hosted_command().is_none())
            && harness.screen().contains("› Syntax theme")
    });

    // A page of its own row, and Esc from it.
    harness.select_setting("Keymap");
    harness.key(KeyCode::Enter);
    harness.pump_until_screen_shows("Pick an action");
    harness.key(KeyCode::Esc);
    harness.pump_until("the tab again", |harness| {
        harness
            .app
            .workspace
            .settings()
            .is_some_and(|center| center.hosted_command().is_none())
            && harness.screen().contains("› Keymap")
    });
}

#[test]
fn a_write_a_profile_overrides_says_so() {
    let mut harness = Harness::start_layered(
        Vec::new(),
        true,
        TranscriptMode::Terminal,
        |config| {
            config
                .set_user_json("profiles.work.memory.useMemories", false.into())
                .unwrap()
        },
        Some("work"),
    );
    harness.type_and_submit("/config memory");
    harness.pump_until_screen_shows("Use memories");
    harness.select_setting("Use memories");
    assert!(
        harness.screen().contains("· profile work"),
        "{}",
        harness.screen()
    );
    harness.key(KeyCode::Enter);
    harness.pump_until_screen_shows("Saved · the profile work layer overrides it");
    assert!(harness.config_file().contains("useMemories = true"));
}

#[test]
fn a_click_selects_a_tab_and_a_row_and_a_second_click_toggles_it() {
    let mut harness = Harness::owned(Vec::new());
    harness.type_and_submit("/config");
    harness.pump_until_screen_shows("esc close");
    let (row, column) = harness.find(" Memory ");
    harness.press_at(column + 2, row);
    harness.pump_until_screen_shows("Generate memories");
    let (row, _) = harness.find("Generate memories");
    harness.press_at(6, row);
    harness.pump_until_screen_shows("› Generate memories");
    harness.press_at(6, row);
    harness.pump_until_screen_shows("Saved");
    assert!(harness.config_file().contains("generateMemories = false"));
}

/// The `remote` row's peer provider and model are the repository's own
/// choices: a Provider row offers the Providers, and the model after it the
/// models that Provider serves.
#[test]
fn the_remote_rows_provider_and_model_open_the_repository_pickers() {
    let listing = || FakeListing::ok(r#"{"data":[{"id":"peer-model","context_window":200000}]}"#);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let peer = runtime.block_on(hanafubuki_agent::test_support::FakeServer::with_listings(
        Vec::new(),
        vec![listing()],
    ));
    let mut harness = Harness::listing(Vec::new(), TranscriptMode::Owned, |config| {
        hanafubuki_agent::test_support::add_test_provider(
            config,
            "peer",
            "Peer Provider",
            &peer.base_url,
        )
    });
    harness.type_and_submit("/config pluginOptions.remote");
    harness.pump_until_screen_shows("Endpoint");
    harness.select_setting("Provider");
    harness.key(KeyCode::Enter);
    harness.pump_until_screen_shows("Peer Provider");
    harness.key(KeyCode::Down);
    harness.key(KeyCode::Enter);
    harness.pump_until("the peer's provider is saved", |harness| {
        harness.config_file().contains(r#"provider = "peer""#)
    });
    // The settings center refuses a second edit while the first is still
    // being written — it says `Wait for the last change to be saved.` — and
    // the file reaches the disk before the center has finished with it.
    // Waiting for `Saved` is waiting for the center.
    harness.pump_until_screen_shows("Saved");
    harness.select_setting("Model");
    harness.key(KeyCode::Enter);
    let screen = harness.pump_until_screen_shows("peer-model");
    assert!(screen.contains("200K"), "{screen}");
    harness.key(KeyCode::Enter);
    harness.pump_until("the peer's model is saved", |harness| {
        harness.config_file().contains(r#"model = "peer-model""#)
    });
}
