use super::*;
use hanafubuki_agent_app_server_protocol::extensions::{
    ActionCatalog, ActionDescriptor, ActionId, ActionPlacement, StatusField,
};
use hanafubuki_agent_ui_host::{ui_plugin, Command, Intent, UiHost};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[tokio::test]
async fn retiring_a_ui_plugin_invalidates_its_previous_selection() {
    let command = Command {
        name: "guide".into(),
        aliases: vec!["help".into()],
        description: "Workspace guide".into(),
        inline_args: false,
        settings_pages: vec!["guide".into()],
        execute: Arc::new(|_| Ok(Intent::Builtin("pwd".into()))),
    };
    let host = Arc::new(
        UiHost::start(
            directory::builtin_plugin(),
            vec![ui_plugin("docs", vec![command])],
        )
        .await
        .unwrap(),
    );
    let _installed = directory::install(host.clone());
    let old = directory::lookup("docs:guide").unwrap();
    assert!(matches!(
        parse_input("/docs:help"),
        ParsedInput::Command(_, _)
    ));
    assert_eq!(directory::components(), vec![old.clone()]);
    let mut changes = host.subscribe();
    host.set_enabled("docs", false).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while host
            .commands()
            .iter()
            .any(|command| command.owner() == "docs")
        {
            changes.changed().await.unwrap();
        }
    })
    .await
    .unwrap();
    directory::refresh();
    assert!(directory::lookup("docs:guide").is_none());
    let directory::Target::Native(handle) = &old.target else {
        panic!("expected a native UI command");
    };
    assert!(handle
        .run(hanafubuki_agent_ui_host::UiContext {
            session_id: None,
            arguments: String::new()
        })
        .is_err());
    host.shutdown(Instant::now() + Duration::from_secs(5))
        .await
        .unwrap();
}

#[test]
fn server_placements_and_visibility_follow_the_active_catalog() {
    let action = ActionDescriptor {
        id: ActionId {
            owner: "pkg@local".into(),
            local_id: "guide".into(),
        },
        title: "Workspace".into(),
        input: Default::default(),
        placements: vec![ActionPlacement::Sidebar],
        status_pages: vec![],
        status_field: Some(StatusField::CurrentDir),
    };
    let catalog = ActionCatalog {
        revision: 1,
        actions: vec![action],
    };
    directory::replace_peer(catalog.clone());
    let id = "pkg@local:guide";
    directory::replace_peer(ActionCatalog {
        revision: 0,
        actions: vec![],
    });
    assert_eq!(directory::sidebar()[0].name, id);
    assert!(!choices().iter().any(|c| c.name == id));
    assert_eq!(directory::status_field(id), Some(StatusField::CurrentDir));
    directory::set_hidden(&[id.into()]);
    assert!(directory::lookup(id).is_none());
    directory::replace_peer(ActionCatalog {
        revision: 2,
        actions: vec![],
    });
    directory::reset_peer(true);
    directory::replace_peer(catalog);
    assert!(directory::sidebar().is_empty());
    directory::set_hidden(&[]);
    assert_eq!(directory::sidebar()[0].name, id);
    directory::replace_peer(ActionCatalog {
        revision: 2,
        actions: vec![],
    });
}
