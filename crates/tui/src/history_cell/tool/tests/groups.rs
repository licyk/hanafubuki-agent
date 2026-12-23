// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

use super::{both, new_tool_call, render, text, AgentToolDisplay, HistoryCell, ToolGroup};

#[test]
fn skill_and_mcp_groups_are_distinct_from_exploration_and_other_plugins() {
    for name in [
        "skills_list",
        "skills_read",
        "enable_skill",
        "disable_skill",
    ] {
        assert_eq!(ToolGroup::for_name(name), Some(ToolGroup::Skills));
    }
    for name in [
        "mcp__docs__lookup",
        "list_mcp_resources",
        "list_mcp_resource_templates",
        "read_mcp_resource",
    ] {
        assert_eq!(ToolGroup::for_name(name), Some(ToolGroup::Mcp));
    }
    for name in ["plugin__skills_read", "mcp_status"] {
        assert_eq!(ToolGroup::for_name(name), None);
    }
}

/// `tool_list` was renamed `list_tools`. A conversation recorded before that
/// keeps the old name, which shows as any tool the build does not know: its
/// own cell, never an error.
#[test]
fn a_tool_renamed_since_a_conversation_was_recorded_still_shows() {
    assert_eq!(ToolGroup::for_name("tool_list"), None);
    assert_eq!(
        ToolGroup::for_name("list_tools"),
        Some(ToolGroup::Discovery)
    );
}

#[test]
fn a_single_skill_read_is_compact_and_keeps_its_instructions_in_details() {
    let mut cell = new_tool_call(
        "read".into(),
        "skills_read".into(),
        Some("user:rust".into()),
    );
    assert!(render(&cell, 80).contains("Using skills\n  └ Read skill user:rust (running)"));
    assert!(cell.transcript_animation_tick().is_some());
    cell.finish(
        "read",
        AgentToolDisplay::Text {
            text: "Full skill instructions".into(),
        },
    );
    assert_eq!(render(&cell, 80), "• Used skills\n  └ Read skill user:rust");
    assert!(text(&cell.transcript_lines(80)).contains("Full skill instructions"));
    assert!(cell.activity_disclosure(80).is_some());
    assert_eq!(cell.transcript_animation_tick(), None);
}

#[test]
fn mcp_groups_keep_namespaces_errors_and_results_when_expanded() {
    let mut cell = new_tool_call(
        "one".into(),
        "mcp__one__lookup".into(),
        Some("MCP one".into()),
    );
    cell.finish(
        "one",
        AgentToolDisplay::Text {
            text: "first result".into(),
        },
    );
    cell.join(new_tool_call(
        "two".into(),
        "mcp__two__lookup".into(),
        Some("MCP two".into()),
    ));
    assert!(render(&cell, 80).contains("Calling MCP"));
    assert!(render(&cell, 80).contains("mcp__two__lookup: MCP two (running)"));
    cell.complete("two", true);
    cell.show(
        "two",
        hanafubuki_agent::AgentToolCallDisplay {
            group: None,
            subject: None,
            display: Some(AgentToolDisplay::Text {
                text: "Access denied".into(),
            }),
        },
    );
    insta::assert_snapshot!(both(&cell, 80));
    assert_eq!(cell.activity_ids(), ["tool:one", "tool:two"]);
    assert_eq!(cell.transcript_animation_tick(), None);
}

#[test]
fn an_interrupted_skill_group_stops_animating_and_marks_unfinished_calls() {
    let mut cell = new_tool_call("list".into(), "skills_list".into(), None);
    cell.join(new_tool_call(
        "enable".into(),
        "enable_skill".into(),
        Some("user:rust".into()),
    ));
    cell.end_running();
    let shown = render(&cell, 80);
    assert!(shown.contains("Used skills · 2 failed"));
    assert!(shown.contains("List skills (failed)"));
    assert!(shown.contains("Enable skill user:rust (failed)"));
    assert_eq!(cell.transcript_animation_tick(), None);
}

#[test]
fn compact_groups_keep_commands_readable_and_mutations_independent() {
    let mut first = crate::history_cell::new_tool_call(
        "1".into(),
        "exec_command".into(),
        Some("echo first".into()),
    )
    .with_grouping(true);
    let second = crate::history_cell::new_tool_call(
        "2".into(),
        "exec_command".into(),
        Some("echo second".into()),
    )
    .with_grouping(true);
    assert_eq!(first.group(), second.group());
    first.join(second);
    let summary = first.display_lines(80);
    assert_eq!(summary.len(), 1);
    assert!(summary[0]
        .to_string()
        .starts_with("    ▸ Running commands · 2"));
    assert!(first.expanded_lines(80)[0]
        .to_string()
        .starts_with("    ▾ Running commands · 2"));
    let full = first
        .transcript_lines(80)
        .into_iter()
        .map(|l| l.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(full.contains("echo first") && full.contains("echo second"));
    // The summary line names the newest call, not the first one.
    assert!(
        summary[0].to_string().ends_with("echo second"),
        "{:?}",
        summary[0].to_string()
    );
    for standalone in [
        "apply_patch",
        "delete_path",
        "enable_skill",
        "request_user_input",
        "mcp__custom__run",
    ] {
        assert_eq!(ToolGroup::compact_category(standalone), None);
    }
}

#[test]
fn the_collapsed_summary_names_the_latest_call_that_has_a_subject() {
    let mut group = new_tool_call("1".into(), "write_stdin".into(), Some("session 7".into()))
        .with_grouping(true);
    group.join(
        new_tool_call("2".into(), "write_stdin".into(), Some("session 9".into()))
            .with_grouping(true),
    );
    group.join(new_tool_call("3".into(), "write_stdin".into(), None).with_grouping(true));
    let line = group.display_lines(80)[0].to_string();
    assert!(line.ends_with("session 9"), "{line}");
}

#[test]
fn changing_grouping_preserves_live_receipts_and_can_restore_separate_commands() {
    use crate::history_cell::{regroup_tools, LiveCell};
    use std::sync::Arc;

    let first = LiveCell::new(new_tool_call(
        "a".into(),
        "exec_command".into(),
        Some("echo first".into()),
    ));
    let second = LiveCell::new(new_tool_call(
        "b".into(),
        "exec_command".into(),
        Some("echo second".into()),
    ));
    let entries: Vec<Arc<dyn HistoryCell>> = vec![first.clone(), second.clone()];
    let grouped = regroup_tools(&entries, true);
    assert_eq!(grouped.len(), 1);
    let before = grouped[0].revision();
    second.update(|c| {
        c.push_output("b", "later output\n", false);
        c.complete("b", true);
    });
    assert_ne!(before, grouped[0].revision());
    assert!(grouped[0].display_lines(80)[0]
        .to_string()
        .contains("1 failed"));
    let separate = regroup_tools(&grouped, false);
    assert_eq!(separate.len(), 2);
    assert_eq!(separate[1].activity_ids(), ["tool:b"]);
    assert!(text(&separate[1].expanded_lines(80)).contains("later output"));
}

#[test]
fn a_page_continues_only_a_group_from_the_same_turn_in_reading_order() {
    use crate::history_cell::{LiveCell, ToolCallCell, TurnTools};
    use std::sync::{atomic::AtomicBool, Arc};
    let enabled = Arc::new(AtomicBool::new(true));
    let turn = TurnTools::new(enabled.clone());
    let entry = |id: &str, turn: Arc<TurnTools>| -> Arc<dyn HistoryCell> {
        let mut cell =
            new_tool_call(id.into(), "read_file".into(), Some(id.into())).with_grouping(true);
        cell.turn = Some(turn);
        LiveCell::new(cell)
    };
    let newer = entry("second", turn.clone());
    let revision = newer.revision();
    let mut page = vec![entry("first", turn)];
    ToolCallCell::join_page_boundary(&mut page, Some(&newer));
    assert!(page.is_empty());
    assert_ne!(newer.revision(), revision);
    assert_eq!(newer.activity_ids(), ["tool:first", "tool:second"]);
    let mut previous_turn = vec![entry("other", TurnTools::new(enabled))];
    ToolCallCell::join_page_boundary(&mut previous_turn, Some(&newer));
    assert_eq!(previous_turn.len(), 1);
    assert_eq!(newer.activity_ids(), ["tool:first", "tool:second"]);
}
