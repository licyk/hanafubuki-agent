use std::collections::BTreeMap;

use hanafubuki_agent::{
    SettingChoice, SettingKind, SettingPicker, SettingSpec, SettingValue, SettingsCatalog,
    SettingsRecord,
};
use ratatui::crossterm::event::KeyCode;
use serde_json::json;

use super::{calls, catalog, center_with, press, screen, select, type_text};
use crate::agent_bridge::CatalogCall;

fn role_catalog() -> SettingsCatalog {
    let mut catalog = catalog();
    let collection = &mut catalog.collections[0];
    collection.id = "roles".into();
    collection.title = "Roles".into();
    collection.record = vec![
        SettingSpec::new(
            "extends",
            "Extends role",
            SettingKind::Text {
                maximum_chars: None,
                secret: false,
                nullable: true,
            },
        )
        .with_picker(SettingPicker::Role),
        SettingSpec::new(
            "reasoningEffort",
            "Reasoning effort",
            SettingKind::ChoiceOrText {
                values: ["minimal", "low", "medium", "high", "xhigh"]
                    .into_iter()
                    .map(|level| SettingChoice::new(level, level))
                    .collect(),
                maximum_chars: Some(64),
                nullable: true,
            },
        ),
    ];
    collection.records = vec![
        SettingsRecord {
            id: "reviewer".into(),
            label: "reviewer".into(),
            summary: "user table".into(),
            state: None,
            issue: None,
            read_only: None,
            values: BTreeMap::from([(
                "description".into(),
                SettingValue::Text("Reviews changes.".into()),
            )]),
            secrets_set: Vec::new(),
        },
        SettingsRecord {
            id: "explorer".into(),
            label: "explorer".into(),
            summary: "built-in".into(),
            state: None,
            issue: None,
            read_only: Some("built-in".into()),
            values: BTreeMap::from([(
                "description".into(),
                SettingValue::Text("Explores the code.".into()),
            )]),
            secrets_set: Vec::new(),
        },
        SettingsRecord {
            id: "broken".into(),
            label: "broken".into(),
            summary: "user file".into(),
            state: Some("unusable".into()),
            issue: Some("cycle".into()),
            read_only: None,
            values: Default::default(),
            secrets_set: Vec::new(),
        },
    ];
    catalog
}

#[test]
fn role_extends_offers_roles_and_accepts_a_custom_name() {
    for (custom, expected) in [(false, "explorer"), (true, "missing-role")] {
        let mut center = center_with(role_catalog(), Some("roles"));
        press(&mut center, KeyCode::Enter);
        select(&mut center, "Extends role");
        press(&mut center, KeyCode::Enter);
        let shown = screen(&mut center, 100, 30);
        assert!(shown.contains("Choose a role"), "{shown}");
        assert!(shown.contains("explorer"), "{shown}");
        assert!(
            !shown
                .lines()
                .any(|line| line.trim_start().starts_with("› reviewer")),
            "{shown}"
        );
        assert!(
            !shown
                .lines()
                .any(|line| line.trim_start().starts_with("› broken")),
            "{shown}"
        );
        if custom {
            type_text(&mut center, expected);
        } else {
            select(&mut center, "explorer");
        }
        press(&mut center, KeyCode::Enter);
        let sent = calls(&mut center);
        let [(_, CatalogCall::Action(request))] = sent.as_slice() else {
            panic!("{sent:?}")
        };
        assert_eq!(request.values["extends"], json!(expected));
    }
}

#[test]
fn role_reasoning_effort_offers_levels_and_keeps_a_custom_effort() {
    let mut center = center_with(role_catalog(), Some("roles"));
    press(&mut center, KeyCode::Enter);
    let form = screen(&mut center, 100, 30);
    for label in ["Extends role", "Reasoning effort"] {
        assert!(
            form.lines().any(|line| {
                let line = line.trim_end();
                line.contains(label) && line.ends_with("(unset) ›")
            }),
            "{label} must open a picker: {form}"
        );
    }
    select(&mut center, "Reasoning effort");
    press(&mut center, KeyCode::Enter);
    let shown = screen(&mut center, 100, 30);
    assert!(shown.contains("1. minimal"), "{shown}");
    assert!(shown.contains("6. Default"), "{shown}");
    press(&mut center, KeyCode::Char('4'));
    let sent = calls(&mut center);
    let [(_, CatalogCall::Action(request))] = sent.as_slice() else {
        panic!("{sent:?}")
    };
    assert_eq!(request.values["reasoningEffort"], json!("high"));
}
