// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

use super::*;
use crate::commands::{directory, parse_input, ParsedInput};
use hanafubuki_agent_app_server_protocol::extensions::{
    ActionCatalog, ActionDescriptor, ActionId, ActionPlacement,
};
use hanafubuki_agent_ui_host::UiHost;
use std::time::{Duration, Instant};

fn filtered(text: &str) -> Vec<String> {
    filtered_without(text, Vec::new())
}

fn filtered_without(text: &str, disabled: Vec<&'static str>) -> Vec<String> {
    let mut popup = CommandPopup::new(disabled.into_iter().map(str::to_owned).collect());
    popup.on_composer_text_change(text.to_string());
    popup
        .filtered_items()
        .into_iter()
        .map(|matched| matched.name)
        .collect()
}

#[test]
fn filter_includes_compact_when_typing_prefix() {
    assert!(
        filtered("/co").contains(&"compact".into()),
        "expected '/compact' to appear among filtered commands"
    );
}

#[test]
fn selecting_compact_by_exact_match() {
    let mut popup = CommandPopup::new(Vec::new());
    popup.on_composer_text_change("/compact".to_string());

    // When an exact match exists, the selected command should be that
    // command by default.
    assert_eq!(
        popup
            .selected_item()
            .map(|matched| matched.command.name.clone()),
        Some("compact".into())
    );
}

#[test]
fn model_is_first_suggestion_for_mo() {
    assert_eq!(filtered("/mo").first(), Some(&"model".into()));
}

#[test]
fn filtered_commands_keep_presentation_order_for_prefix() {
    assert_eq!(
        filtered("/m"),
        vec!["model", "mode", "maintenance", "mention", "mcp", "memories"]
    );
}

#[test]
fn prefix_filter_limits_matches_for_ac() {
    let cmds = filtered("/ac");
    assert!(
        !cmds.contains(&"compact".into()),
        "expected prefix search for '/ac' to exclude 'compact', got {cmds:?}"
    );
}

#[test]
fn quit_hidden_in_empty_filter_but_shown_for_prefix() {
    assert!(!filtered("/").contains(&"quit".into()));
    assert!(filtered("/qu").contains(&"quit".into()));
}

#[tokio::test]
async fn trajectory_completes_once_and_uses_the_spelling_the_user_requested() {
    let host = Arc::new(
        UiHost::start(
            directory::builtin_plugin(),
            vec![crate::plugins::trajectory::plugin()],
            false,
        )
        .await
        .unwrap(),
    );
    let _installed = directory::install(host.clone());
    let names = filtered("/");
    assert!(names.contains(&"trajectory".into()));
    assert!(!names.contains(&"trajectory:open".into()));
    for filter in ["/tra", "/TRAJ", "/trajectory"] {
        assert_eq!(filtered(filter), ["trajectory"]);
    }
    for filter in ["/trajectory:", "/trajectory:o", "/trajectory:open"] {
        assert_eq!(filtered(filter), ["trajectory:open"]);
    }
    assert!(filtered_without("/tra", vec!["trajectory:open"]).is_empty());
    host.shutdown(Instant::now() + Duration::from_secs(5))
        .await
        .unwrap();
}

#[test]
fn server_aliases_complete_once_per_action_and_respect_reserved_names() {
    let action = |local_id: &str| ActionDescriptor {
        id: ActionId {
            owner: "guide@local".into(),
            local_id: local_id.into(),
        },
        title: local_id.into(),
        input: Default::default(),
        placements: vec![ActionPlacement::Slash],
        status_pages: vec![],
        status_field: None,
    };
    directory::replace_peer(ActionCatalog {
        revision: 1,
        actions: vec![action("show"), action("edit")],
    });
    directory::set_preferences(
        &[],
        &[
            "guidebook=guide@local:show".into(),
            "guide=guide@local:show".into(),
            "pwd=guide@local:edit".into(),
        ],
    );
    let names = filtered("/");
    assert!(names.contains(&"guidebook".into()));
    assert!(!names.contains(&"guide@local:show".into()));
    assert!(names.contains(&"guide@local:edit".into()));
    assert_eq!(filtered("/guid"), ["guidebook", "guide@local:edit"]);
    assert_eq!(filtered("/guide"), ["guide", "guide@local:edit"]);
    assert_eq!(filtered("/guide@local:s"), ["guide@local:show"]);
    assert_eq!(filtered("/pwd"), ["pwd"]);
    assert!(directory::conflicts().iter().any(|s| s.contains("/pwd")));
    for name in ["/guide", "/guidebook", "/guide@local:show"] {
        assert!(matches!(parse_input(name), ParsedInput::Command(command, _)
            if command.name == "guide@local:show" && command.is_current()));
    }
    directory::set_preferences(&[], &[]);
    directory::reset_peer(true);
}

#[test]
fn the_unfiltered_list_is_the_registry_in_order() {
    let expected = vec![
        "advisor",
        "advisor-off",
        "advisor-manual",
        "advisor-settings",
        "advisor-stats",
        "model",
        "effort",
        "providers",
        "mode",
        "plan",
        "role",
        "permissions",
        "approve",
        "setup-default-sandbox",
        "skills",
        "rename",
        "new",
        "archive",
        "delete",
        "resume",
        "fork",
        "worktree",
        "init",
        "compact",
        "compression",
        "control",
        "recap",
        "review",
        "side",
        "sidebar",
        "close",
        "maintenance",
        "subagents",
        "tasks",
        "threads",
        "agents",
        "goal",
        "copy",
        "export",
        "diff",
        "mention",
        "status",
        "context",
        "pwd",
        "cd",
        "plugins",
        "remote",
        "mcp",
        "hooks",
        "raw",
        "theme",
        "statusline",
        "title",
        "tui",
        "vim",
        "config",
        "keymap",
        "presets",
        "memories",
        "warnings",
        "ps",
        "stop",
        "clear",
        "exit",
    ];
    assert_eq!(filtered("/"), expected);
}

#[test]
fn a_command_turned_off_is_left_out() {
    assert_eq!(
        filtered_without("/m", vec!["mode"]),
        vec!["model", "maintenance", "mention", "mcp", "memories"]
    );
    assert!(!filtered_without("/", vec!["mode"]).contains(&"mode".into()));
    assert!(filtered_without("/qu", vec!["exit"]).is_empty());
}
