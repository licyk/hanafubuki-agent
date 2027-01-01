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
        execute: Arc::new(|context| {
            if let Some(value) = context.selection.or(context.page) {
                return Ok(Intent::Report(hanafubuki_agent_ui_host::ExtensionReport {
                    title: value,
                    pages: vec![],
                }));
            }
            Ok(Intent::Select {
                title: "Choose a project".into(),
                items: vec![hanafubuki_agent_ui_host::Selection {
                    label: "My project".into(),
                    value: "project-1".into(),
                }],
            })
        }),
    };
    let host = Arc::new(
        UiHost::start(
            directory::builtin_plugin(),
            vec![ui_plugin("docs", vec![command])],
            false,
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
    assert_eq!(directory::components()[0].name, "docs:guide/guide");
    directory::replace_peer(ActionCatalog {
        revision: 1,
        actions: vec![ActionDescriptor {
            id: ActionId {
                owner: "docs".into(),
                local_id: "help".into(),
            },
            title: "Remote help".into(),
            input: Default::default(),
            placements: vec![ActionPlacement::Slash],
            status_pages: vec![],
            status_field: None,
        }],
    });
    assert!(directory::lookup("docs:help").is_none());
    assert!(directory::conflicts()[0].contains("docs:help"));
    let directory::Target::Native(handle, _) = &old.target else {
        panic!("expected a native UI command");
    };
    let invoke = |selection, page| {
        handle.run(hanafubuki_agent_ui_host::UiContext {
            session_id: None,
            arguments: String::new(),
            selection,
            page,
        })
    };
    let Intent::Select { items, .. } = invoke(None, None).unwrap() else {
        panic!("expected a selector");
    };
    let Intent::Report(report) = invoke(Some(items[0].value.clone()), None).unwrap() else {
        panic!("expected a report");
    };
    assert_eq!(report.title, "project-1");
    let Intent::Report(report) = invoke(None, Some("guide".into())).unwrap() else {
        panic!("expected a settings page");
    };
    assert_eq!(report.title, "guide");
    let aliases = ["guide=docs:guide".into(), "pwd=docs:guide".into()];
    directory::set_preferences(&[], &aliases);
    let ParsedInput::Command(short, _) = parse_input("/guide") else {
        panic!("expected the user alias")
    };
    assert!(short.is_current());
    assert!(matches!(parse_input("/pwd"), ParsedInput::Command(c, _) if c.name == "pwd"));
    assert!(directory::conflicts()
        .iter()
        .any(|issue| issue.contains("/pwd")));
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
    assert!(directory::lookup("docs:help").is_some());
    assert!(directory::conflicts().is_empty());
    assert!(invoke(Some("project-1".into()), None).is_err());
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
    let held = directory::lookup(id).unwrap();
    let (appearance, warnings) = crate::appearance::Appearance::new(
        &hanafubuki_agent_settings_types::AgentTuiPreferences {
            status_line: vec![format!("{id}:right-2")],
            ..Default::default()
        },
        "/work/project".into(),
    );
    assert!(warnings.is_empty());
    let rows = appearance.status_rows();
    assert!(rows[1].right.is_some(), "the second row's right");
    assert!(
        crate::appearance::pieces_line(rows[1].right.as_ref().unwrap())
            .to_string()
            .contains("project")
    );
    directory::replace_peer(catalog.clone());
    assert!(held.is_current());
    directory::replace_peer(ActionCatalog {
        revision: 0,
        actions: vec![],
    });
    assert_eq!(directory::sidebar()[0].name, id);
    assert!(!choices().iter().any(|c| c.name == id));
    assert_eq!(directory::status_field(id), Some(StatusField::CurrentDir));
    // Without a place, the extension's id keeps its own colon: it is not
    // read as `id:place`, and sits on the left of the first row.
    let (plain, warnings) = crate::appearance::Appearance::new(
        &hanafubuki_agent_settings_types::AgentTuiPreferences {
            status_line: vec![id.to_string()],
            ..Default::default()
        },
        "/work/project".into(),
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(plain.status_line_items(), &[id]);
    assert_eq!(plain.place_label(id).as_deref(), Some("left-1"));
    let first = plain.status_rows().remove(0);
    assert!(first.right.is_none());
    assert!(crate::appearance::pieces_line(&first.left)
        .to_string()
        .contains("project"));
    directory::set_preferences(&[id.into()], &[]);
    assert!(directory::lookup(id).is_none());
    assert!(appearance.status_rows()[1].right.is_none());
    assert_eq!(appearance.status_line_items(), &[id]);
    assert_eq!(appearance.place_label(id).as_deref(), Some("right-2"));
    directory::replace_peer(ActionCatalog {
        revision: 2,
        actions: vec![],
    });
    directory::reset_peer(true);
    directory::replace_peer(catalog);
    assert!(directory::sidebar().is_empty());
    directory::set_preferences(&[], &[]);
    assert_eq!(directory::sidebar()[0].name, id);
    directory::replace_peer(ActionCatalog {
        revision: 2,
        actions: vec![],
    });
}

#[tokio::test]
async fn safe_mode_mounts_the_builtin_terminal_commands_only() {
    let host = UiHost::start(
        directory::builtin_plugin(),
        vec![ui_plugin("docs", vec![])],
        true,
    )
    .await
    .unwrap();
    assert!(host.commands().iter().any(|c| c.spec().name == "config"));
    assert!(host.set_enabled("docs", true).await.is_err());
    host.shutdown(Instant::now() + Duration::from_secs(5))
        .await
        .unwrap();
}

#[tokio::test]
async fn trajectory_has_one_registration_and_the_default_short_name_yields_to_the_user() {
    use crate::plugins::trajectory::{plugin, COMMAND, OWNER};
    let fixture = ui_plugin(
        "guide",
        vec![Command {
            name: "open".into(),
            aliases: vec![],
            description: "guide".into(),
            inline_args: false,
            settings_pages: vec![],
            execute: Arc::new(|_| Ok(Intent::Builtin("help".into()))),
        }],
    );
    for safe_mode in [true, false] {
        let host = Arc::new(
            UiHost::start(
                directory::builtin_plugin(),
                vec![plugin(), fixture.clone()],
                safe_mode,
            )
            .await
            .unwrap(),
        );
        let _installed = directory::install(host.clone());
        if safe_mode {
            assert!(directory::lookup(COMMAND).is_none());
        } else {
            let old = directory::lookup(COMMAND).unwrap();
            assert!(old.is_current());
            let parsed =
                |name| matches!(parse_input(name),ParsedInput::Command(c,_) if c.name==COMMAND);
            assert!(parsed("/trajectory") && parsed("/trajectory:open"));
            assert_eq!(
                directory::choices()
                    .iter()
                    .filter(|c| c.name == COMMAND)
                    .count(),
                1
            );
            directory::set_preferences(&[], &["trajectory=guide:open".into()]);
            assert!(
                matches!(parse_input("/trajectory"), ParsedInput::Command(c,_) if c.name=="guide:open")
            );
            assert!(parsed("/trajectory:open"));
            directory::set_preferences(&[COMMAND.to_string()], &[]);
            assert!(!old.is_current());
            assert!(!parsed("/trajectory") && !parsed("/trajectory:open"));
            directory::set_preferences(&[], &[]);
            directory::trajectory_available(false);
            assert!(!parsed("/trajectory"));
            directory::trajectory_available(true);
            assert!(parsed("/trajectory"));
            let mut changed = host.subscribe();
            host.set_enabled(OWNER, false).await.unwrap();
            tokio::time::timeout(Duration::from_secs(5), async {
                while host.commands().iter().any(|c| c.owner() == OWNER) {
                    changed.changed().await.unwrap();
                }
            })
            .await
            .unwrap();
            directory::refresh();
            assert!(!old.is_current());
        }
        host.shutdown(Instant::now() + Duration::from_secs(5))
            .await
            .unwrap();
    }
}

#[test]
fn queued_server_command_never_runs_a_replacement_with_the_same_name() {
    use crate::agent_bridge::{TurnEnd, TurnUpdate};

    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let action = ActionDescriptor {
        id: ActionId {
            owner: "test".into(),
            local_id: "guide".into(),
        },
        title: "Guide".into(),
        input: Default::default(),
        placements: vec![ActionPlacement::Slash],
        status_pages: vec![],
        status_field: None,
    };
    directory::replace_peer(ActionCatalog {
        revision: 1,
        actions: vec![action.clone()],
    });
    let (mut chat, events) = session::chat(true);
    chat.handle_turn_update(TurnUpdate::Started);
    chat.set_composer_text("/test:guide ".to_owned());
    chat.handle_key_event(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert!(chat.has_pending_input());
    directory::replace_peer(ActionCatalog {
        revision: 2,
        actions: vec![action],
    });
    chat.handle_turn_update(TurnUpdate::Ended(TurnEnd::Completed));
    assert!(session::sent(&events)
        .iter()
        .any(|e| matches!(e, session::Sent::Cell(cell) if cell.contains("no longer available"))));
    directory::reset_peer(true);
}

#[test]
fn an_extension_chord_cannot_trigger_a_replacement_registration() {
    use crate::keymap::{ChordState, ChordStep, Context, Keymap};
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use std::collections::BTreeMap;

    let catalog = |revision| ActionCatalog {
        revision,
        actions: vec![ActionDescriptor {
            id: ActionId {
                owner: "test".into(),
                local_id: "guide".into(),
            },
            title: "Guide".into(),
            input: Default::default(),
            placements: vec![ActionPlacement::Slash],
            status_pages: vec![],
            status_field: None,
        }],
    };
    directory::replace_peer(catalog(1));
    let (map, warnings) = Keymap::resolve(&BTreeMap::from([(
        "composer".into(),
        BTreeMap::from([("test:guide".into(), vec!["ctrl-q g".into()])]),
    )]));
    assert!(warnings.is_empty(), "{warnings:?}");
    let mut chords = ChordState::default();
    let mut press = |key, modifiers| {
        chords.feed(
            &map,
            &KeyEvent::new(KeyCode::Char(key), modifiers),
            &[Context::Composer],
            Instant::now(),
        )
    };
    assert_eq!(press('q', KeyModifiers::CONTROL), ChordStep::Wait);
    directory::replace_peer(catalog(2));
    assert_eq!(press('g', KeyModifiers::NONE), ChordStep::Cancelled);
    assert_eq!(press('q', KeyModifiers::CONTROL), ChordStep::Wait);
    assert!(matches!(
        press('g', KeyModifiers::NONE),
        ChordStep::Extension(_)
    ));
    directory::reset_peer(true);
}

#[test]
fn a_shortcut_or_plugin_cannot_dispatch_an_out_of_scope_builtin() {
    let (mut chat, events) = session::chat(true);
    chat.allow_side_commands(false);
    chat.dispatch_command(find("new").unwrap(), String::new());
    assert!(
        matches!(session::sent(&events).as_slice(), [session::Sent::Cell(cell)] if cell.contains("unavailable"))
    );
}

#[test]
fn extension_status_widgets_render_in_status_line_and_clear() {
    use hanafubuki_agent_ui_host::{StatusTone, StatusWidget, StatusWidgetCatalog};

    crate::commands::status_widgets::clear();
    let changed = crate::commands::status_widgets::replace(StatusWidgetCatalog {
        revision: 1,
        widgets: vec![StatusWidget {
            owner: "demo".into(),
            id: "sync".into(),
            label: Some("Sync".into()),
            text: "clean".into(),
            tooltip: None,
            tone: Some(StatusTone::Success),
        }],
    });
    assert!(changed);
    let rendered = crate::appearance::status_line(&[], true, &|_| None, |_| None)
        .expect("status line should include extension widget");
    assert!(
        rendered
            .iter()
            .any(|item| item.span.content.contains("Sync: clean")),
        "missing status widget in {rendered:?}"
    );
    crate::commands::status_widgets::clear();
    assert!(crate::commands::status_widgets::widgets().is_empty());
}
