// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The settings center over a catalog made of the configuration's sections
//! (each at its default) and hand-built collections: what it draws at 140
//! and 50 columns, a row for every setting, an untouched center writing
//! nothing, and what each key and click asks of the Agent.

mod interaction;
mod navigation;
mod proxy;
mod role_picker;
mod secrets;
mod server_picker;

use std::collections::BTreeMap;

use hanafubuki_agent::{
    config_sections, SettingKind, SettingSource, SettingSpec, SettingState, SettingValue,
    SettingsAction, SettingsActionScope, SettingsCatalog, SettingsCollection, SettingsGroup,
    SettingsRecord, SettingsSection,
};
use insta::assert_snapshot;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;

use super::editor::ListState;
use super::render::Row;
use super::{CenterRequest, SettingsCenter};
use crate::agent_bridge::{CatalogCall, CatalogOutcome, CatalogReply};
use crate::custom_terminal::Terminal;
use crate::test_support::VT100Backend;

/// Every section of `config.toml` at its default, with one issue.
fn catalog() -> SettingsCatalog {
    let mut sections = config_sections();
    sections.push(plugin_options());
    for section in &mut sections {
        section.values = section
            .settings
            .iter()
            .map(|spec| SettingState {
                secret_set: false,
                key: spec.key.clone(),
                value: spec.default.clone(),
                source: SettingSource::Default,
                issue: (spec.key == "memory.maxUnusedDays")
                    .then(|| "the project's value is not a number".to_string()),
            })
            .collect();
    }
    SettingsCatalog {
        tool_choices: Default::default(),
        sections,
        collections: vec![providers(), policy(), provider_models()],
    }
}

/// A plugin's options, as the Plugins tab has them: its name labels the
/// settings under it, so the tab's first row cannot be selected.
fn plugin_options() -> SettingsSection {
    SettingsSection {
        id: "pluginOptions.sample".to_string(),
        title: "Sample plugin".to_string(),
        group: SettingsGroup::Plugins,
        order: 0,
        settings: vec![
            SettingSpec::new(
                "pluginOptions.sample.enabled",
                "Enabled",
                SettingKind::Boolean,
            ),
            SettingSpec::new(
                "pluginOptions.sample.retries",
                "Retries",
                SettingKind::Integer {
                    minimum: Some(0),
                    maximum: None,
                },
            ),
            SettingSpec::new(
                "pluginOptions.sample.timeout",
                "Timeout",
                SettingKind::Integer {
                    minimum: Some(1),
                    maximum: None,
                },
            ),
            SettingSpec::new(
                "pluginOptions.sample.endpoint",
                "Endpoint",
                text(false, false),
            ),
            SettingSpec::new(
                "pluginOptions.sample.verbose",
                "Verbose",
                SettingKind::Boolean,
            ),
            SettingSpec::new(
                "pluginOptions.sample.profile",
                "Profile",
                text(false, false),
            ),
            SettingSpec::new("pluginOptions.sample.cache", "Cache", text(false, false)),
            SettingSpec::new(
                "pluginOptions.sample.workers",
                "Workers",
                SettingKind::Boolean,
            ),
        ],
        values: Vec::new(),
    }
}

fn text(secret: bool, nullable: bool) -> SettingKind {
    SettingKind::Text {
        maximum_chars: None,
        secret,
        nullable,
    }
}

fn action(id: &str, label: &str, scope: SettingsActionScope, confirm: bool) -> SettingsAction {
    SettingsAction {
        id: id.to_string(),
        label: label.to_string(),
        scope,
        confirm,
        names_record: None,
    }
}

fn providers() -> SettingsCollection {
    let record = |id: &str, label: &str, state: Option<&str>, token: bool| SettingsRecord {
        id: id.to_string(),
        label: label.to_string(),
        summary: format!("responses · https://{id}.example.test/v1"),
        state: state.map(str::to_string),
        issue: None,
        read_only: None,
        values: BTreeMap::from([
            (
                "displayName".to_string(),
                SettingValue::Text(label.to_string()),
            ),
            ("enabled".to_string(), SettingValue::Boolean(true)),
            (
                "baseUrl".to_string(),
                SettingValue::Text(format!("https://{id}.example.test/v1")),
            ),
        ]),
        secrets_set: if token {
            vec!["apiToken".to_string()]
        } else {
            Vec::new()
        },
    };
    SettingsCollection {
        id: "providers".to_string(),
        title: "Providers".to_string(),
        group: SettingsGroup::Model,
        record: vec![
            SettingSpec::new("displayName", "Name", text(false, false)),
            SettingSpec::new("enabled", "Enabled", SettingKind::Boolean),
            SettingSpec::new("baseUrl", "Base URL", text(false, false)),
            SettingSpec::new("apiToken", "API token", text(true, true)),
        ],
        records: vec![
            record("main", "Main", Some("default"), true),
            record("spare", "Spare", None, false),
        ],
        actions: vec![
            action(
                "add",
                "Add a Provider",
                SettingsActionScope::Collection,
                false,
            ),
            action("save", "Save", SettingsActionScope::Record, false),
            action("delete", "Delete", SettingsActionScope::Record, true),
            action(
                "set_default",
                "Make default",
                SettingsActionScope::Record,
                false,
            ),
        ],
        revision: Some(7),
        issues: Vec::new(),
    }
}

/// One record and no `add`: it opens as its form.
fn policy() -> SettingsCollection {
    SettingsCollection {
        id: "modelPolicy".to_string(),
        title: "Model".to_string(),
        group: SettingsGroup::Model,
        record: vec![SettingSpec::new("model", "Model", text(false, false))],
        records: vec![SettingsRecord {
            id: "policy".to_string(),
            label: "Model policy".to_string(),
            summary: "gpt-test".to_string(),
            state: None,
            issue: None,
            read_only: None,
            values: BTreeMap::from([(
                "model".to_string(),
                SettingValue::Text("gpt-test".to_string()),
            )]),
            secrets_set: Vec::new(),
        }],
        actions: vec![action("save", "Save", SettingsActionScope::Record, false)],
        revision: Some(7),
        issues: Vec::new(),
    }
}

/// The collection whose `add` is a page of its own (`providers`' picker of
/// a Provider and model), with a field named like the longest label there
/// is.
fn provider_models() -> SettingsCollection {
    SettingsCollection {
        id: "providerModels".to_string(),
        title: "Model overrides".to_string(),
        group: SettingsGroup::Model,
        record: vec![
            SettingSpec::new(
                "contextWindowTokens",
                "Provider and model (PROVIDER/MODEL)",
                text(false, false),
            ),
            SettingSpec::new("reasoningEfforts", "Reasoning levels", text(false, true)),
        ],
        records: vec![SettingsRecord {
            id: "main/claude-sonnet-4-5".to_string(),
            label: "Main · claude-sonnet-4-5".to_string(),
            summary: "1 setting".to_string(),
            state: None,
            issue: None,
            read_only: None,
            values: BTreeMap::from([
                (
                    "contextWindowTokens".to_string(),
                    SettingValue::Integer(200_000),
                ),
                (
                    "reasoningEfforts".to_string(),
                    SettingValue::TextList(
                        ["low", "high", "medium", "minimal", "none"]
                            .map(str::to_string)
                            .to_vec(),
                    ),
                ),
            ]),
            secrets_set: Vec::new(),
        }],
        actions: vec![
            action("add", "Add a model", SettingsActionScope::Collection, false),
            action("save", "Save", SettingsActionScope::Record, false),
            action("delete", "Delete", SettingsActionScope::Record, true),
        ],
        revision: Some(7),
        issues: Vec::new(),
    }
}

/// The center once `catalog` is read.
fn center_with(catalog: SettingsCatalog, target: Option<&str>) -> SettingsCenter {
    let mut center = SettingsCenter::new(target.map(str::to_string), None);
    let read = calls(&mut center);
    assert!(matches!(read.as_slice(), [(_, CatalogCall::Read)]));
    reply(&mut center, read[0].0, Ok(CatalogOutcome::Read), catalog);
    center
}

fn reply(
    center: &mut SettingsCenter,
    request: u64,
    outcome: Result<CatalogOutcome, String>,
    catalog: SettingsCatalog,
) {
    center.on_reply(CatalogReply {
        request,
        outcome,
        catalog: Ok(catalog),
        preferences: None,
        registry: None,
        remote_servers: None,
    });
}

/// The calls the center asked for since the last look.
fn calls(center: &mut SettingsCenter) -> Vec<(u64, CatalogCall)> {
    center
        .take_requests()
        .into_iter()
        .filter_map(|request| match request {
            CenterRequest::Call(id, call) => Some((id, call)),
            _ => None,
        })
        .collect()
}

fn click(center: &mut SettingsCenter, column: u16, row: u16) {
    use ratatui::crossterm::event::{MouseButton::Left, MouseEvent, MouseEventKind};
    for kind in [MouseEventKind::Down(Left), MouseEventKind::Up(Left)] {
        assert!(matches!(
            center.handle_mouse(MouseEvent {
                kind,
                column,
                row,
                modifiers: KeyModifiers::NONE
            }),
            super::MouseRoute::Center
        ));
    }
}

fn press(center: &mut SettingsCenter, code: KeyCode) {
    center.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn type_text(center: &mut SettingsCenter, text: &str) {
    for character in text.chars() {
        press(center, KeyCode::Char(character));
    }
}

/// Right until the tab `label` shows.
fn show_tab(center: &mut SettingsCenter, label: &str) {
    for _ in 0..10 {
        if screen(center, 140, 12).contains(&format!("{label} ")) && selected_tab(center) == label {
            return;
        }
        press(center, KeyCode::Right);
    }
    panic!("no tab {label}");
}

fn selected_tab(center: &SettingsCenter) -> &'static str {
    let catalog = center.catalog.as_ref().unwrap();
    let Some(super::Page::Main(page)) = center.pages.first() else {
        unreachable!();
    };
    super::render::tab_labels(catalog)[page.tab]
}

fn screen(center: &mut SettingsCenter, width: u16, height: u16) -> String {
    let mut terminal = Terminal::with_options(VT100Backend::new(width, height)).unwrap();
    terminal.set_viewport_area(Rect::new(0, 0, width, height));
    {
        let mut frame = terminal.get_frame();
        let area = frame.area();
        center.render(area, frame.buffer_mut());
    }
    terminal.flush().unwrap();
    terminal
        .backend()
        .to_string()
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_memory_tab_at_140_and_50_columns() {
    let mut center = center_with(catalog(), None);
    show_tab(&mut center, "Memory");
    assert_snapshot!("memory_140", screen(&mut center, 140, 22));
    assert_snapshot!("memory_50", screen(&mut center, 50, 26));
    show_tab(&mut center, "Interface");
    let narrow = screen(&mut center, 50, 26);
    assert!(
        narrow.contains(" Interface"),
        "the selected tab shows:\n{narrow}"
    );
}

#[test]
fn the_interface_tab_lists_its_pages_at_140_columns() {
    let mut center = center_with(catalog(), Some("interface"));
    assert_snapshot!("interface_140", screen(&mut center, 140, 25));
}

#[test]
fn a_collection_and_a_record_at_140_and_50_columns() {
    let mut center = center_with(catalog(), Some("providers"));
    assert_snapshot!("providers_140", screen(&mut center, 140, 14));
    press(&mut center, KeyCode::Enter);
    assert_snapshot!("provider_record_50", screen(&mut center, 50, 24));
}

/// A label and a value wider than a column used to be are shown whole
/// when the terminal has the room, and cut only when it has not: the
/// columns ask what their rows need.
#[test]
fn a_wide_terminal_shows_a_long_label_and_value_whole() {
    let mut center = center_with(catalog(), Some("providerModels"));
    press(&mut center, KeyCode::Enter);
    let wide = screen(&mut center, 140, 20);
    assert!(
        wide.contains("Provider and model (PROVIDER/MODEL)"),
        "the label whole:\n{wide}"
    );
    assert!(
        wide.contains("low, high, medium, minimal, none"),
        "the value whole:\n{wide}"
    );
    let usual = screen(&mut center, 100, 20);
    assert!(
        usual.contains("Provider and model (PROVIDER/MODEL)"),
        "the label whole at 100 columns too:\n{usual}"
    );
    assert_snapshot!("overrides_100", usual);
    let narrow = screen(&mut center, 50, 20);
    assert!(
        narrow.contains("Provider and model (") && !narrow.contains("(PROVIDER/MODEL)"),
        "the label cut where the width has no room:\n{narrow}"
    );
    assert!(
        !narrow.contains("low, high, medium, minimal, none"),
        "the value cut too:\n{narrow}"
    );
}

/// A section's heading labels the settings under it and cannot be
/// selected, so a scroll that only followed the selection would leave it
/// above the window for good once the list was scrolled down.
#[test]
fn a_heading_comes_back_when_the_selection_returns_to_its_first_row() {
    let mut center = center_with(catalog(), Some("interface"));
    let top = screen(&mut center, 100, 30);
    assert!(top.contains("Terminal interface"), "{top}");
    press(&mut center, KeyCode::End);
    let scrolled = screen(&mut center, 100, 14);
    assert!(
        !scrolled.contains("Terminal interface"),
        "the heading is above the window:\n{scrolled}"
    );
    press(&mut center, KeyCode::Home);
    let back = screen(&mut center, 100, 14);
    assert!(
        back.contains("Terminal interface"),
        "the heading again:\n{back}"
    );
    assert!(back.contains("Fullscreen"), "with its first row:\n{back}");
}

/// The Plugins tab's first row is a plugin's name, over its options: the
/// shape the report was about.
#[test]
fn a_plugin_s_name_comes_back_over_its_options() {
    let mut center = center_with(catalog(), None);
    show_tab(&mut center, "Plugins");
    press(&mut center, KeyCode::Home);
    let top = screen(&mut center, 100, 16);
    assert!(
        top.lines().any(|line| line == "  Sample plugin"),
        "its name is a heading of its own:\n{top}"
    );
    assert!(
        top.contains("› Enabled"),
        "the options under it, the first selected:\n{top}"
    );
    press(&mut center, KeyCode::End);
    let scrolled = screen(&mut center, 100, 16);
    assert!(!scrolled.contains("Sample plugin"), "{scrolled}");
    press(&mut center, KeyCode::Home);
    let back = screen(&mut center, 100, 16);
    assert!(back.contains("Sample plugin"), "its name again:\n{back}");
    assert!(back.contains("› Enabled"), "with its first option:\n{back}");
}

/// A search is left with a row that can be selected, over a section's
/// heading if it is the one above: the keys' line counts it, not nothing.
#[test]
fn leaving_a_search_selects_a_row_not_the_heading_above_it() {
    let mut center = center_with(catalog(), None);
    show_tab(&mut center, "Memory");
    press(&mut center, KeyCode::Char('/'));
    type_text(&mut center, "memory");
    press(&mut center, KeyCode::Enter);
    press(&mut center, KeyCode::Esc);
    let screen = screen(&mut center, 100, 26);
    assert!(
        screen.contains("› Memory"),
        "the first setting is selected, under its heading:\n{screen}"
    );
    assert!(screen.contains("1/"), "counted among the rows:\n{screen}");
}

/// A window too short for both shows the selection: the heading above it
/// is what gives way.
#[test]
fn a_window_of_one_row_shows_the_selection_not_the_heading_above_it() {
    let rows = vec![
        Row::heading("A plugin"),
        Row::open("Its first option", "on", ""),
    ];
    let mut list = ListState::at(1);
    list.keep_visible(1, &rows);
    assert_eq!((list.selected, list.scroll), (1, 1));
}

/// What a write said is wrapped under the breadcrumbs, not cut at the
/// right edge: a long refusal is read whole.
#[test]
fn a_long_notice_wraps_instead_of_being_cut() {
    let error = "the record was refused because another change overtook this write, \
                 and what was read again is what it stands on";
    let mut center = center_with(catalog(), Some("providers"));
    center.report(Err(error.to_string()));
    let screen = screen(&mut center, 50, 24);
    let flattened = screen.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(flattened.contains(error), "{screen}");
}

#[test]
fn a_search_across_the_tabs_at_50_columns() {
    let mut center = center_with(catalog(), None);
    press(&mut center, KeyCode::Char('/'));
    type_text(&mut center, "model");
    assert_snapshot!("search_50", screen(&mut center, 50, 20));
}

/// Every setting of every section is a row of its tab, a conditional one
/// while its condition holds.
#[test]
fn every_setting_has_a_row() {
    let base = catalog();
    for section in &base.sections {
        for spec in &section.settings {
            let mut catalog = base.clone();
            if let Some(condition) = &spec.visible_if {
                for state in catalog
                    .sections
                    .iter_mut()
                    .flat_map(|section| &mut section.values)
                {
                    if state.key == condition.key {
                        state.value = Some(condition.equals.clone());
                    }
                }
            }
            let shown = super::main_page::group_rows(&catalog, section.group)
                .into_iter()
                .any(|row| {
                    matches!(row, super::main_page::MainRow::Setting { section: index, index: setting }
                        if catalog.sections[index].settings[setting].key == spec.key)
                });
            assert!(shown, "{} has no row", spec.key);
        }
    }
}

/// Walking every tab and row, searching and closing writes nothing.
#[test]
fn an_untouched_center_writes_nothing() {
    let mut center = center_with(catalog(), None);
    for _ in 0..10 {
        for _ in 0..40 {
            press(&mut center, KeyCode::Down);
        }
        screen(&mut center, 140, 30);
        press(&mut center, KeyCode::Right);
    }
    press(&mut center, KeyCode::Char('/'));
    type_text(&mut center, "memory");
    press(&mut center, KeyCode::Esc);
    press(&mut center, KeyCode::Esc);
    let requests = center.take_requests();
    assert!(
        matches!(requests.as_slice(), [CenterRequest::Close]),
        "{requests:?}"
    );
}

/// Settings changes while a read is in flight coalesce: the dirty flag
/// issues exactly one more read when the pending call is answered.
#[test]
fn refreshes_while_a_call_is_pending_coalesce_into_one_final_read() {
    let mut center = SettingsCenter::new(None, None);
    let initial = calls(&mut center);
    assert!(matches!(initial.as_slice(), [(_, CatalogCall::Read)]));
    let first = initial[0].0;
    center.refresh();
    let read = calls(&mut center);
    assert!(read.is_empty(), "the first read is still pending: {read:?}");

    for _ in 0..4 {
        center.refresh();
    }
    assert!(
        calls(&mut center).is_empty(),
        "no read while one is pending"
    );

    reply(&mut center, first, Ok(CatalogOutcome::Read), catalog());
    let reads = calls(&mut center);
    assert!(
        matches!(reads.as_slice(), [(id, CatalogCall::Read)] if *id > first),
        "one final read after the pending answer: {reads:?}"
    );
    let second = reads[0].0;
    reply(&mut center, second, Ok(CatalogOutcome::Read), catalog());
    assert!(
        calls(&mut center).is_empty(),
        "the coalesced refresh is done"
    );
}

#[test]
fn a_refresh_with_nothing_pending_reads_at_once() {
    let mut center = center_with(catalog(), None);
    center.refresh();
    let read = calls(&mut center);
    assert!(matches!(read.as_slice(), [(_, CatalogCall::Read)]));
}

/// Down until the selected row shows `label`.
fn select(center: &mut SettingsCenter, label: &str) {
    for _ in 0..60 {
        let screen = screen(center, 140, 40);
        if screen
            .lines()
            .any(|line| line.starts_with(&format!("  › {label}")))
        {
            return;
        }
        press(center, KeyCode::Down);
    }
    panic!("no row {label}:\n{}", screen(center, 140, 40));
}
