use std::collections::BTreeMap;

use hanafubuki_agent::{
    SettingKind, SettingPicker, SettingSpec, SettingValue, SettingsActionScope, SettingsCatalog,
    SettingsCollection, SettingsGroup, SettingsRecord,
};
use ratatui::crossterm::event::KeyCode;
use serde_json::json;

use super::super::{CenterRequest, SettingsCenter};
use super::{action, calls, catalog, center_with, press, screen, select, type_text};
use crate::agent_bridge::remote_servers::{ServerChoice, ServerOptions};
use crate::agent_bridge::CatalogCall;

/// A catalog whose `remoteServers` collection holds one server record whose
/// `provider` and `model` are the pickers the Agent declares.
fn servers_catalog(provider: &str) -> SettingsCatalog {
    let mut catalog = catalog();
    catalog.collections.push(SettingsCollection {
        id: "remoteServers".into(),
        title: "Remote servers".into(),
        group: SettingsGroup::Plugins,
        record: vec![
            SettingSpec::new(
                "provider",
                "Provider",
                SettingKind::Text {
                    maximum_chars: None,
                    secret: false,
                    nullable: false,
                },
            )
            .with_picker(SettingPicker::Provider),
            SettingSpec::new(
                "model",
                "Model",
                SettingKind::Text {
                    maximum_chars: None,
                    secret: false,
                    nullable: false,
                },
            )
            .with_picker(SettingPicker::Model {
                provider_key: "provider".into(),
            }),
        ],
        records: vec![SettingsRecord {
            id: "office".into(),
            label: "office".into(),
            summary: "tunnel · ws://127.0.0.1:8765/".into(),
            state: None,
            issue: None,
            read_only: None,
            values: BTreeMap::from([("provider".into(), SettingValue::Text(provider.into()))]),
            secrets_set: Vec::new(),
        }],
        actions: vec![action("save", "Save", SettingsActionScope::Record, false)],
        revision: None,
        issues: Vec::new(),
    });
    catalog
}

/// The server asks for `provider`'s choices; the list the server would
/// answer with.
fn answer(center: &mut SettingsCenter, provider: Option<&str>, choices: &[(&str, &str)]) {
    let options = ServerOptions {
        server: "office".into(),
        provider: provider.map(str::to_string),
        result: Ok(choices
            .iter()
            .map(|(value, label)| ServerChoice {
                value: (*value).into(),
                label: (*label).into(),
                disabled: None,
            })
            .collect()),
    };
    center.server_options(options);
}

fn asks(center: &mut SettingsCenter) -> Vec<(String, Option<String>)> {
    center
        .take_requests()
        .into_iter()
        .filter_map(|request| match request {
            CenterRequest::AskServer { server, provider } => Some((server, provider)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_remote_servers_provider_offers_what_the_server_lists_and_a_typed_id() {
    let mut center = center_with(servers_catalog(""), Some("remoteServers"));
    select(&mut center, "Provider");
    press(&mut center, KeyCode::Enter);
    assert_eq!(asks(&mut center), [("office".to_string(), None)]);
    answer(
        &mut center,
        None,
        &[("main", "Main endpoint"), ("lab", "Lab")],
    );
    let shown = screen(&mut center, 100, 30);
    assert!(shown.contains("Choose from the server"), "{shown}");
    assert!(shown.contains("main"), "{shown}");
    assert!(shown.contains("lab"), "{shown}");
    select(&mut center, "main");
    press(&mut center, KeyCode::Enter);
    let sent = calls(&mut center);
    let [(_, CatalogCall::Action(request))] = sent.as_slice() else {
        panic!("{sent:?}")
    };
    assert_eq!(request.values["provider"], json!("main"));

    // An id the server did not list is typed and taken.
    let mut center = center_with(servers_catalog("main"), Some("remoteServers"));
    select(&mut center, "Provider");
    press(&mut center, KeyCode::Enter);
    let _ = asks(&mut center);
    answer(&mut center, None, &[("main", "Main endpoint")]);
    type_text(&mut center, "unlisted");
    press(&mut center, KeyCode::Enter);
    let sent = calls(&mut center);
    let [(_, CatalogCall::Action(request))] = sent.as_slice() else {
        panic!("{sent:?}")
    };
    assert_eq!(request.values["provider"], json!("unlisted"));
}

#[test]
fn a_remote_servers_model_asks_the_servers_provider_and_keeps_a_typed_id() {
    let mut center = center_with(servers_catalog("main"), Some("remoteServers"));
    select(&mut center, "Model");
    press(&mut center, KeyCode::Enter);
    assert_eq!(
        asks(&mut center),
        [("office".to_string(), Some("main".to_string()))]
    );
    answer(
        &mut center,
        Some("main"),
        &[("deepseek-chat", "deepseek-chat")],
    );
    let shown = screen(&mut center, 100, 30);
    assert!(shown.contains("deepseek-chat"), "{shown}");
    select(&mut center, "deepseek-chat");
    press(&mut center, KeyCode::Enter);
    let sent = calls(&mut center);
    let [(_, CatalogCall::Action(request))] = sent.as_slice() else {
        panic!("{sent:?}")
    };
    assert_eq!(request.values["model"], json!("deepseek-chat"));
}

#[test]
fn a_server_that_answered_nothing_still_takes_a_typed_id() {
    let mut center = center_with(servers_catalog(""), Some("remoteServers"));
    select(&mut center, "Provider");
    press(&mut center, KeyCode::Enter);
    let _ = asks(&mut center);
    center.server_options(ServerOptions {
        server: "office".into(),
        provider: None,
        result: Err("the connection was refused".into()),
    });
    let shown = screen(&mut center, 100, 30);
    assert!(shown.contains("the connection was refused"), "{shown}");
    type_text(&mut center, "main");
    press(&mut center, KeyCode::Enter);
    let sent = calls(&mut center);
    let [(_, CatalogCall::Action(request))] = sent.as_slice() else {
        panic!("{sent:?}")
    };
    assert_eq!(request.values["provider"], json!("main"));
}

#[test]
fn a_model_field_with_no_provider_is_typed_directly() {
    let mut center = center_with(servers_catalog(""), Some("remoteServers"));
    select(&mut center, "Model");
    press(&mut center, KeyCode::Enter);
    assert!(
        asks(&mut center).is_empty(),
        "no server is asked without a provider"
    );
    type_text(&mut center, "deepseek-chat");
    press(&mut center, KeyCode::Enter);
    let sent = calls(&mut center);
    let [(_, CatalogCall::Action(request))] = sent.as_slice() else {
        panic!("{sent:?}")
    };
    assert_eq!(request.values["model"], json!("deepseek-chat"));
}
