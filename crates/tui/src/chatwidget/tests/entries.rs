//! Thinking and tool calls: entries of the transcript from their start,
//! in both presentations, that change in place; Scrollback's tail is told
//! when each completes, so it may write it.

use crate::test_support::{message_delta, MESSAGE_ID};
use std::sync::Arc;

use hanafubuki_agent::{AgentReasoningSnapshot, AgentToolCallDisplay, AgentToolDisplay};

use super::*;
use crate::app_event::AppCommand;
use crate::history_cell::insert_before;
use crate::streaming::controller::{StreamUpdate, TailRows};
use crate::test_support::{patch_file, patch_preview};

/// A cell's lines, collapsed or expanded, as text.
fn cell_lines(cell: &dyn HistoryCell, expanded: bool) -> String {
    let lines = if expanded {
        cell.expanded_lines(80)
    } else {
        cell.display_lines(80)
    };
    lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// What the transcript holds: every cell the chat handed it, a live entry
/// as it is now; `true` if the chat said one completed, as it does to
/// Scrollback's tail.
fn transcript(events: &Receiver<AppEvent>, entries: &mut Vec<Arc<dyn HistoryCell>>) -> bool {
    let mut written = false;
    while let Ok(event) = events.try_recv() {
        match event {
            AppEvent::InsertHistoryCell(cell)
                if cell.as_any().is::<crate::history_cell::TurnToolsSummary>() => {}
            AppEvent::InsertHistoryCell(cell) => entries.push(cell.into()),
            AppEvent::InsertLiveEntry(cell) => entries.push(cell),
            AppEvent::LiveEntryCompleted(_) => written = true,
            AppEvent::StreamUpdate(update) => apply_stream_update(entries, update),
            _ => {}
        }
    }
    written
}

/// A stream's update as the app applies it: its committed rows before its
/// tail entry, which the first update inserts; the last empties it, and
/// the consolidation that follows takes it away.
fn apply_stream_update(entries: &mut Vec<Arc<dyn HistoryCell>>, update: StreamUpdate) {
    let tail: Arc<dyn HistoryCell> = update.tail.clone();
    let present = entries.iter().any(|entry| Arc::ptr_eq(entry, &tail));
    if let Some(cell) = update.committed {
        insert_before(entries, cell.into(), &tail);
    }
    if let Some(TailRows(rows)) = update.shown {
        update.tail.update(|cell| cell.show(rows));
    }
    if update.ended {
        entries.retain(|entry| !Arc::ptr_eq(entry, &tail));
    } else if !present {
        entries.push(tail);
    }
}

/// The entries' text, a live thinking's or command's clock left out (it
/// counts on).
fn texts(entries: &[Arc<dyn HistoryCell>]) -> Vec<String> {
    entries
        .iter()
        .map(|cell| {
            let text = cell_text(cell.as_ref());
            if text.starts_with("• Thinking ") {
                return "• Thinking …".to_string();
            }
            let (header, rows) = text.split_once('\n').unwrap_or((&text, ""));
            match header.rsplit_once(" · ") {
                Some((running, _)) if running.starts_with("• Running ") && rows.is_empty() => {
                    running.to_string()
                }
                Some((running, _)) if running.starts_with("• Running ") => {
                    format!("{running}\n{rows}")
                }
                _ => text,
            }
        })
        .collect()
}

fn tool_started(chat: &mut ChatWidget, call_id: &str, name: &str, subject: Option<&str>) {
    chat.handle_turn_update(TurnUpdate::ToolStarted {
        group: None,
        user_shell: false,
        call_id: call_id.to_string(),
        name: name.to_string(),
        subject: subject.map(str::to_string),
    });
}

/// The call finishes, and what it shows arrives after.
fn tool_completed(chat: &mut ChatWidget, call_id: &str, output: &str) {
    chat.handle_turn_update(TurnUpdate::ToolCompleted {
        call_id: call_id.to_string(),
        is_error: false,
    });
    tool_displayed(chat, call_id, None, output);
}

fn tool_displayed(chat: &mut ChatWidget, call_id: &str, subject: Option<&str>, output: &str) {
    chat.handle_turn_update(TurnUpdate::ToolDisplayed {
        call_id: call_id.to_string(),
        display: Some(AgentToolCallDisplay {
            group: None,
            subject: subject.map(str::to_string),
            display: Some(AgentToolDisplay::Text {
                text: output.to_string(),
            }),
        }),
    });
}

#[test]
fn a_tool_call_completes_where_it_started_in_both_presentations() {
    for owned in [true, false] {
        let (mut chat, events) = chat_in(owned);
        let mut entries = Vec::new();
        chat.handle_turn_update(TurnUpdate::Started);
        transcript(&events, &mut entries);
        entries.clear();
        tool_started(&mut chat, "call-1", "exec_command", Some("ls"));
        assert!(!transcript(&events, &mut entries));
        assert_eq!(texts(&entries), vec!["• Running ls\n  └ (running…)"]);
        // The transcript (or the tail) shows it; the chat does not draw it.
        assert!(!screen(&chat, 60).contains("Running ls"));
        let revision = entries[0].revision();
        // Finished, it keeps its shape until what it shows arrives, and
        // Scrollback's tail may not write it yet.
        chat.handle_turn_update(TurnUpdate::ToolCompleted {
            call_id: "call-1".to_string(),
            is_error: false,
        });
        assert!(!transcript(&events, &mut entries));
        assert_eq!(texts(&entries), vec!["• Ran ls\n  └ …"]);
        assert!(!chat.has_live_entries());
        tool_displayed(&mut chat, "call-1", None, "Cargo.toml");
        assert_eq!(transcript(&events, &mut entries), !owned);
        assert_eq!(
            texts(&entries),
            vec!["• Called exec_command: ls\n  └ Cargo.toml"]
        );
        assert!(entries[0].revision() > revision);
    }
}

#[test]
fn a_running_commands_output_streams_into_its_entry_and_stops_when_it_finishes() {
    for owned in [true, false] {
        let (mut chat, events) = chat_in(owned);
        let mut entries = Vec::new();
        chat.handle_turn_update(TurnUpdate::Started);
        tool_started(&mut chat, "call-1", "exec_command", Some("make"));
        transcript(&events, &mut entries);
        let output = |chat: &mut ChatWidget, call_id: &str, text: &str| {
            chat.handle_turn_update(TurnUpdate::ToolOutput {
                call_id: call_id.to_string(),
                text: text.to_string(),
                truncated: false,
            });
        };
        output(&mut chat, "call-1", "building\n");
        output(&mut chat, "call-1", "linking");
        // In place: no entry added, none completed.
        assert!(!transcript(&events, &mut entries));
        assert_eq!(
            texts(&entries),
            vec!["• Running make\n  └ building\n    linking"]
        );
        // Output for no call it runs is dropped.
        let revision = entries[0].revision();
        output(&mut chat, "call-9", "other\n");
        assert_eq!(entries[0].revision(), revision);

        chat.handle_turn_update(TurnUpdate::ToolCompleted {
            call_id: "call-1".to_string(),
            is_error: false,
        });
        // A process that goes on in the background after its call returned
        // reports under the same call: its entry shows what it returned.
        let revision = entries[0].revision();
        output(&mut chat, "call-1", "\nserving\n");
        assert_eq!(entries[0].revision(), revision);
        assert_eq!(
            texts(&entries),
            vec!["• Ran make\n  └ building\n    linking"]
        );
    }
}

#[test]
fn what_a_call_shows_arrives_after_its_turn_and_names_its_subject() {
    for owned in [true, false] {
        let (mut chat, events) = chat_in(owned);
        let mut entries = Vec::new();
        chat.handle_turn_update(TurnUpdate::Started);
        tool_started(&mut chat, "call-1", "read_file", None);
        tool_started(&mut chat, "call-2", "read_file", None);
        for call_id in ["call-1", "call-2"] {
            chat.handle_turn_update(TurnUpdate::ToolCompleted {
                call_id: call_id.to_string(),
                is_error: false,
            });
        }
        chat.handle_turn_update(TurnUpdate::Ended(TurnEnd::Completed));
        transcript(&events, &mut entries);
        entries.retain(|entry| cell_text(entry.as_ref()).contains("Explored"));

        // The two reads are one entry, complete once both show theirs.
        tool_displayed(&mut chat, "call-2", Some("b.rs"), "fn b() {}");
        assert!(!transcript(&events, &mut entries));
        // A read that failed shows the call as it stands.
        chat.handle_turn_update(TurnUpdate::ToolDisplayed {
            call_id: "call-1".to_string(),
            display: None,
        });
        assert_eq!(transcript(&events, &mut entries), !owned);
        assert_eq!(texts(&entries), vec!["• Explored\n  └ Read b.rs"]);
        assert_eq!(
            entries[0].activity_ids(),
            vec!["tool:call-1".to_string(), "tool:call-2".to_string()]
        );
    }
}

#[test]
fn an_interrupted_turn_says_so_and_completes_its_running_calls() {
    let (mut chat, events) = chat();
    drain(&events);
    chat.handle_turn_update(TurnUpdate::Started);
    tool_started(&mut chat, "call-1", "exec_command", Some("sleep 100"));
    chat.handle_turn_update(TurnUpdate::Ended(TurnEnd::Interrupted));
    let (cells, _) = drain(&events);
    assert_eq!(cells.len(), 2, "{cells:?}");
    // Ended as it stood, failed: no spinner or clock runs on.
    assert!(cells[0].contains("Ran sleep 100"), "{cells:?}");
    assert!(cells[1].contains("Conversation interrupted"), "{cells:?}");
}

#[test]
fn thinking_changes_in_place_and_ctrl_o_is_left_to_the_transcript() {
    for owned in [true, false] {
        let (mut chat, events) = chat_in(owned);
        let mut entries = Vec::new();
        chat.handle_turn_update(TurnUpdate::Started);
        transcript(&events, &mut entries);
        entries.clear();
        let first = reasoning_id(1);
        chat.handle_turn_update(TurnUpdate::ReasoningStarted(first));
        chat.handle_turn_update(TurnUpdate::ReasoningDelta {
            reasoning_id: first,
            delta: "Weighing the **options**.".to_string(),
        });
        transcript(&events, &mut entries);
        assert_eq!(texts(&entries), vec!["• Thinking …"]);
        assert_eq!(entries[0].activity_ids(), vec!["thinking:1".to_string()]);
        // Its control is in the conversation; the footer has no hint.
        assert!(!screen(&chat, 60).contains("ctrl + o"));

        crate::test_support::bind_key("chat", "toggle_thinking", "ctrl-o");
        let ctrl_o = KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL);
        chat.handle_key_event(ctrl_o);
        assert!(other_events(&events)
            .iter()
            .any(|event| matches!(event, AppEvent::Command(AppCommand::ToggleThinking))));
        chat.handle_turn_update(TurnUpdate::ReasoningCompleted {
            reasoning_id: first,
            duration_millis: 1_500,
        });
        assert_eq!(transcript(&events, &mut entries), !owned);
        assert_eq!(texts(&entries), vec!["• Thought · 1.5s"]);
        assert_eq!(
            cell_lines(entries[0].as_ref(), true),
            "• Thought · 1.5s\n  Weighing the options."
        );
        assert_eq!(entries[0].activity_ids(), vec!["thinking:1".to_string()]);
    }
}

#[test]
fn the_status_line_adds_the_turns_thinking_time_and_the_separator_keeps_it() {
    let (mut chat, events) = chat();
    chat.handle_turn_update(TurnUpdate::Started);
    drain(&events);
    let status = screen(&chat, 80);
    assert!(status.contains("Working 0s • esc to interrupt"), "{status}");
    assert!(!status.contains("Thinking"), "{status}");
    // A step's reset keeps what the turn thought.
    chat.handle_turn_update(TurnUpdate::Reasoning(AgentReasoningSnapshot {
        sampling_step: 2,
        turn_completed_millis: 20_790,
        ..AgentReasoningSnapshot::default()
    }));
    let status = screen(&chat, 80);
    assert!(
        status.contains("Working 0s (Thinking 20.7s) • esc to interrupt"),
        "{status}"
    );
    tool_started(&mut chat, "call-1", "exec_command", Some("ls"));
    tool_completed(&mut chat, "call-1", "Cargo.toml");
    chat.handle_turn_update(message_delta("Done.".to_string()));
    chat.handle_turn_update(TurnUpdate::MessageCompleted(MESSAGE_ID));
    chat.handle_turn_update(TurnUpdate::Ended(TurnEnd::Completed));
    let (cells, _) = drain(&events);
    assert!(
        cells
            .iter()
            .any(|cell| cell.starts_with("─ Worked for 0s · thought for 20.7s ──")),
        "{cells:?}"
    );
}

#[test]
fn progress_messages_keep_streaming_and_only_the_completed_turn_gets_a_time_summary() {
    for owned in [true, false] {
        let (mut chat, events) = chat_in(owned);
        let mut entries = Vec::new();
        chat.handle_turn_update(TurnUpdate::Started);
        transcript(&events, &mut entries);
        entries.clear();
        for step in 0..3 {
            let call_id = format!("call-{step}");
            tool_started(&mut chat, &call_id, "exec_command", Some("ls"));
            tool_completed(&mut chat, &call_id, "Cargo.toml");
            chat.handle_turn_update(message_delta(format!("Progress {step}.")));
            chat.handle_turn_update(TurnUpdate::MessageCompleted(MESSAGE_ID));
            transcript(&events, &mut entries);
            let text = texts(&entries);
            assert_eq!(text.last(), Some(&format!("• Progress {step}.")));
            assert!(
                !text.iter().any(|line| line.contains("Worked for")),
                "{text:?}"
            );
        }
        chat.handle_turn_update(message_delta("Done.".to_string()));
        chat.handle_turn_update(TurnUpdate::Ended(TurnEnd::Completed));
        transcript(&events, &mut entries);
        let text = texts(&entries);
        assert_eq!(text[text.len() - 2], "• Done.");
        assert!(text.last().unwrap().starts_with("─ Worked for"), "{text:?}");
        assert_eq!(
            text.iter()
                .filter(|line| line.contains("Worked for"))
                .count(),
            1
        );

        entries.clear();
        chat.handle_turn_update(TurnUpdate::Started);
        chat.handle_turn_update(message_delta("Next answer.".to_string()));
        chat.handle_turn_update(TurnUpdate::Ended(TurnEnd::Completed));
        transcript(&events, &mut entries);
        assert_eq!(texts(&entries), vec!["• Next answer."]);
    }
}

#[test]
fn an_unsuccessful_turn_has_no_completed_work_time_summary() {
    for owned in [true, false] {
        for end in [
            TurnEnd::Interrupted,
            TurnEnd::Failed("provider failed".to_string()),
        ] {
            let (mut chat, events) = chat_in(owned);
            let mut entries = Vec::new();
            chat.handle_turn_update(TurnUpdate::Started);
            tool_started(&mut chat, "call-1", "exec_command", Some("ls"));
            tool_completed(&mut chat, "call-1", "Cargo.toml");
            chat.handle_turn_update(message_delta("Working.".to_string()));
            chat.handle_turn_update(TurnUpdate::Ended(end));
            transcript(&events, &mut entries);
            assert!(!texts(&entries)
                .iter()
                .any(|line| line.contains("Worked for")));
        }
    }
}

#[test]
fn thinking_completes_before_the_answer_of_its_step() {
    let (mut chat, events) = chat();
    chat.handle_turn_update(TurnUpdate::Started);
    drain(&events);
    think(&mut chat, 1, "First part.", 2_000);
    think(&mut chat, 2, "Second part.", 3_000);
    chat.handle_turn_update(message_delta("The answer.".to_string()));
    chat.handle_turn_update(TurnUpdate::MessageCompleted(MESSAGE_ID));
    chat.handle_turn_update(TurnUpdate::Ended(TurnEnd::Completed));
    assert_eq!(
        drain(&events).0,
        vec!["• Thought · 2.0s", "• Thought · 3.0s", "• The answer."]
    );
}

#[test]
fn a_turn_that_ends_while_thinking_completes_the_thinking_so_far() {
    let (mut chat, events) = chat();
    chat.handle_turn_update(TurnUpdate::Started);
    drain(&events);
    let reasoning_id = reasoning_id(1);
    chat.handle_turn_update(TurnUpdate::ReasoningStarted(reasoning_id));
    chat.handle_turn_update(TurnUpdate::ReasoningDelta {
        reasoning_id,
        delta: "Halfway".to_string(),
    });
    chat.handle_turn_update(TurnUpdate::Ended(TurnEnd::Failed(
        "the provider went away".to_string(),
    )));
    let (cells, _) = drain(&events);
    assert_eq!(cells.len(), 2, "{cells:?}");
    // With the time so far.
    assert!(cells[0].starts_with("• Thought · 0."), "{cells:?}");
    assert_eq!(cells[1], "■ the provider went away");
    assert!(chat.live_thinking.is_empty());
    assert!(!screen(&chat, 60).contains("Thinking"));
}

fn replay(chat: &mut ChatWidget, transcript: Vec<ReplayedItem>) {
    chat.handle_turn_update(TurnUpdate::SessionOpened(OpenedSession {
        transcript,
        ..opened(Some(hanafubuki_agent::AgentSessionId::new(7)))
    }));
}

#[test]
fn a_replayed_reasoning_item_is_a_completed_cell() {
    let (mut chat, events) = chat();
    drain(&events);
    replay(
        &mut chat,
        vec![
            ReplayedItem::User {
                text: "Why?".to_string(),
                images: Vec::new(),
                starts_turn: true,
            },
            ReplayedItem::Reasoning {
                turn: None,
                item_id: 4,
                text: "Because.".to_string(),
                duration_millis: 12_000,
                truncated: false,
            },
            replayed_assistant("Here is why."),
        ],
    );
    let (cells, _) = drain(&events);
    assert_eq!(cells[2], "• Thought · 12.0s", "{cells:?}");
    assert_eq!(cells[3], "• Here is why.", "{cells:?}");
}

#[test]
fn an_entry_that_starts_while_a_message_streams_goes_in_its_place_at_once() {
    for owned in [true, false] {
        let (mut chat, events) = chat_in(owned);
        let mut entries = Vec::new();
        chat.handle_turn_update(TurnUpdate::Started);
        transcript(&events, &mut entries);
        entries.clear();
        chat.handle_turn_update(message_delta("Looking.".to_string()));
        chat.handle_turn_update(TurnUpdate::ReasoningStarted(reasoning_id(1)));
        tool_started(&mut chat, "call-1", "read_file", None);
        transcript(&events, &mut entries);
        assert_eq!(
            texts(&entries),
            vec!["• Looking.", "• Thinking …", "• Running read_file\n  └ …"]
        );
        chat.handle_turn_update(TurnUpdate::ReasoningCompleted {
            reasoning_id: reasoning_id(1),
            duration_millis: 2_000,
        });
        tool_completed(&mut chat, "call-1", "fn main() {}");
        chat.handle_turn_update(message_delta("Found it.".to_string()));
        chat.handle_turn_update(TurnUpdate::MessageCompleted(MESSAGE_ID));
        chat.handle_turn_update(TurnUpdate::Ended(TurnEnd::Completed));
        assert_eq!(transcript(&events, &mut entries), !owned);
        let texts = texts(&entries);
        assert_eq!(
            texts[..3],
            [
                "• Looking.",
                "• Thought · 2.0s",
                "• Called read_file\n  └ fn main() {}"
            ]
        );
        assert_eq!(texts[3], "• Found it.");
        assert!(texts[4].starts_with("─ Worked for"), "{texts:?}");
    }
}

#[test]
fn a_turn_that_ends_leaves_its_entries_where_they_are() {
    for owned in [true, false] {
        let (mut chat, events) = chat_in(owned);
        let mut entries = Vec::new();
        chat.handle_turn_update(TurnUpdate::Started);
        chat.handle_turn_update(TurnUpdate::ReasoningStarted(reasoning_id(1)));
        tool_started(&mut chat, "call-1", "exec_command", Some("sleep 100"));
        transcript(&events, &mut entries);
        let count = entries.len();
        chat.handle_turn_update(TurnUpdate::Ended(TurnEnd::Interrupted));
        assert_eq!(transcript(&events, &mut entries), !owned);
        let texts = texts(&entries);
        assert!(texts[count - 2].starts_with("• Thought · 0."), "{texts:?}");
        assert!(texts[count - 1].contains("Ran sleep 100"), "{texts:?}");
        assert!(
            texts[count].contains("Conversation interrupted"),
            "{texts:?}"
        );
        assert!(!chat.has_live_entries());
    }
}

#[test]
fn exploring_calls_in_a_row_share_an_entry_until_another_comes() {
    for owned in [true, false] {
        let (mut chat, events) = chat_in(owned);
        let mut entries = Vec::new();
        chat.handle_turn_update(TurnUpdate::Started);
        transcript(&events, &mut entries);
        entries.clear();
        tool_started(&mut chat, "read-1", "read_file", Some("a.rs"));
        tool_completed(&mut chat, "read-1", "fn a() {}");
        tool_started(&mut chat, "list-1", "list_directory", Some("src"));
        // The run is open: nothing is complete until another entry comes.
        assert!(!transcript(&events, &mut entries));
        tool_completed(&mut chat, "list-1", "lib.rs");
        assert!(!transcript(&events, &mut entries));
        tool_started(&mut chat, "exec-1", "exec_command", Some("ls"));
        assert_eq!(transcript(&events, &mut entries), !owned);
        // A thinking between two reads ends the run.
        chat.handle_turn_update(TurnUpdate::ReasoningStarted(reasoning_id(1)));
        tool_started(&mut chat, "read-2", "read_file", Some("b.rs"));
        transcript(&events, &mut entries);
        let texts = texts(&entries);
        assert_eq!(
            texts,
            vec![
                "• Explored\n  └ Read a.rs\n    List src",
                "• Running ls\n  └ (running…)",
                "• Thinking …",
                "• Running read_file: b.rs\n  └ …",
            ]
        );
    }
}

#[test]
fn skill_and_mcp_runs_are_separate_and_replay_as_they_did_live() {
    for owned in [true, false] {
        let (mut chat, events) = chat_in(owned);
        let mut entries = Vec::new();
        chat.handle_turn_update(TurnUpdate::Started);
        transcript(&events, &mut entries);
        entries.clear();
        let calls = [
            ("read-1", "read_file", Some("a.rs")),
            ("read-2", "read_file", Some("b.rs")),
            ("skill-1", "skills_list", None),
            ("skill-2", "skills_read", Some("user:rust")),
            ("mcp-1", "mcp__one__lookup", Some("MCP one")),
            ("mcp-2", "mcp__two__lookup", Some("MCP two")),
            ("skill-3", "enable_skill", Some("user:rust")),
            ("exec", "exec_command", Some("pwd")),
            ("mcp-3", "read_mcp_resource", Some("file:///docs")),
        ];
        let mut replay = Vec::new();
        for (id, name, subject) in calls {
            tool_started(&mut chat, id, name, subject);
            tool_completed(&mut chat, id, "result");
            transcript(&events, &mut entries);
            replay.push(ReplayedItem::Tool {
                group: None,
                turn: None,
                call_id: id.into(),
                name: name.into(),
                subject: subject.map(str::to_string),
                is_error: false,
                display: Some(AgentToolDisplay::Text {
                    text: "result".into(),
                }),
            });
        }
        let live = texts(&entries);
        assert_eq!(live.len(), 6);
        assert!(live[0].starts_with("• Explored"));
        assert_eq!(
            live[1],
            "• Used skills\n  └ List skills\n    Read skill user:rust"
        );
        assert_eq!(
            live[2],
            "• Called MCP\n  └ mcp__one__lookup: MCP one\n    mcp__two__lookup: MCP two"
        );
        assert!(live[3].starts_with("• Used skills"));
        assert!(live[4].starts_with("• Called exec_command: pwd"));
        assert_eq!(live[5], "• Called MCP\n  └ Read resource: file:///docs");
        let replayed = chat.replayed_cells(replay);
        assert_eq!(
            live,
            replayed
                .iter()
                .map(|cell| cell_text(cell.as_ref()))
                .collect::<Vec<_>>()
        );
        for (live, replayed) in entries.iter().zip(&replayed) {
            assert_eq!(
                cell_lines(live.as_ref(), true),
                cell_lines(replayed.as_ref(), true)
            );
        }
    }
}

#[test]
fn categorized_tool_runs_match_replay_in_fullscreen_and_scrollback() {
    for owned in [true, false] {
        let (mut chat, events) = chat_in(owned);
        let mut entries = Vec::new();
        chat.handle_turn_update(TurnUpdate::Started);
        transcript(&events, &mut entries);
        entries.clear();
        let calls = [
            ("image-1", "view_image", "first.png"),
            ("image-2", "view_image", "second.png"),
            ("list", "list_tools", "mcp.docs"),
            ("search", "search_tools", "mcp__docs__lookup"),
            ("web", "web_search", "ratatui"),
            ("page", "fetch_web_page", "https://ratatui.rs"),
            ("get", "get_goal", "ship"),
            ("update", "update_goal", "complete"),
            ("question-1", "request_user_input", "target"),
            ("question-2", "request_user_input", "scope"),
            ("poll", "write_stdin", "session 3"),
            ("resize", "resize_execution", "session 3 to 80×24"),
            ("memory-list", "memories__list", ""),
            ("memory-read", "memories__read", "MEMORY.md"),
            ("memory-search", "memories__search", "cargo"),
            ("memory-note", "memories__add_ad_hoc_note", "remember"),
            ("thread", "read_thread", "session 70"),
            ("context", "search_context", "cargo"),
            ("restore", "decompress", "block 1"),
            ("image-3", "view_image", "last.png"),
        ];
        let mut replay = Vec::new();
        for (id, name, subject) in calls {
            tool_started(&mut chat, id, name, Some(subject));
            tool_completed(&mut chat, id, "full result");
            transcript(&events, &mut entries);
            replay.push(ReplayedItem::Tool {
                group: None,
                turn: None,
                call_id: id.into(),
                name: name.into(),
                subject: Some(subject.into()),
                is_error: false,
                display: Some(AgentToolDisplay::Text {
                    text: "full result".into(),
                }),
            });
        }
        let live = texts(&entries);
        let headers = live
            .iter()
            .map(|cell| cell.lines().next().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            headers,
            [
                "• Viewed images",
                "• Discovered tools",
                "• Searched the web",
                "• Managed goal",
                "• Asked user",
                "• Interacted with terminals",
                "• Used memory",
                "• Read conversations",
                "• Managed context",
                "• Viewed image",
            ]
        );
        let replayed = chat.replayed_cells(replay);
        assert_eq!(
            live,
            replayed
                .iter()
                .map(|cell| cell_text(cell.as_ref()))
                .collect::<Vec<_>>()
        );
        for (live, restored) in entries.iter().zip(&replayed) {
            assert_eq!(
                cell_lines(live.as_ref(), true),
                cell_lines(restored.as_ref(), true)
            );
            assert_eq!(live.activity_ids(), restored.activity_ids());
            assert_eq!(live.transcript_animation_tick(), None);
            assert!(live.activity_disclosure(80).is_some());
        }
    }
}

#[test]
fn a_retired_tool_replays_with_its_recorded_name_and_output() {
    let (chat, _) = chat();
    let cells = chat.replayed_cells(vec![ReplayedItem::Tool {
        group: None,
        turn: None,
        call_id: "old-list".into(),
        name: "list_tool".into(),
        subject: None,
        is_error: false,
        display: Some(AgentToolDisplay::Text {
            text: "mcp__docs__lookup".into(),
        }),
    }]);
    assert_eq!(cells.len(), 1);
    let rendered = cell_lines(cells[0].as_ref(), true);
    assert!(rendered.contains("list_tool"), "{rendered}");
    assert!(rendered.contains("mcp__docs__lookup"), "{rendered}");
}

#[test]
fn a_replayed_run_of_exploring_calls_is_one_entry_as_it_was_live() {
    let (mut chat, events) = chat();
    drain(&events);
    let tool = |call_id: &str, name: &str, subject: &str| ReplayedItem::Tool {
        group: None,
        turn: None,
        call_id: call_id.to_string(),
        name: name.to_string(),
        subject: Some(subject.to_string()),
        is_error: false,
        display: None,
    };
    replay(
        &mut chat,
        vec![
            tool("read-1", "read_file", "a.rs"),
            tool("read-2", "read_file", "b.rs"),
            tool("exec-1", "exec_command", "ls"),
            tool("search-1", "search_text", "\"x\" in src"),
        ],
    );
    let (cells, _) = drain(&events);
    assert_eq!(
        cells[1..],
        [
            "• Explored\n  └ Read a.rs, b.rs",
            "• Ran ls",
            "• Called search_text: \"x\" in src",
        ]
    );
}

#[test]
fn a_command_the_turns_end_overtakes_stops_its_clock_and_keeps_its_output() {
    for owned in [true, false] {
        let (mut chat, events) = chat_in(owned);
        let mut entries = Vec::new();
        chat.handle_turn_update(TurnUpdate::Started);
        tool_started(&mut chat, "call-1", "exec_command", Some("sleep 9"));
        chat.handle_turn_update(TurnUpdate::ToolOutput {
            call_id: "call-1".to_string(),
            text: "waiting\n".to_string(),
            truncated: false,
        });
        transcript(&events, &mut entries);
        chat.handle_turn_update(TurnUpdate::Ended(TurnEnd::Interrupted));
        assert_eq!(transcript(&events, &mut entries), !owned);
        // Ended as it stood: no clock or spinner runs on, what it printed stays.
        assert_eq!(entries[0].transcript_animation_tick(), None);
        assert_eq!(texts(&entries)[0], "• Ran sleep 9\n  └ waiting");
        let header = entries[0].display_lines(80).remove(0);
        assert_eq!(header.spans[0].style.fg, Some(ratatui::style::Color::Red));
    }
}

/// A replayed answer and plan are the cells a live stream ends with: their
/// Markdown, laid out for the width they are shown at.
#[test]
fn a_replayed_answer_and_plan_keep_their_markdown() {
    let (chat, _events) = chat();
    let cells = chat.replayed_cells(vec![
        replayed_assistant("Two files **changed**."),
        ReplayedItem::Plan {
            text: "1. Read\n2. Write".to_string(),
            turn: None,
            message_id: None,
        },
        replayed_assistant("  \n"),
    ]);
    assert_eq!(cells.len(), 2);
    let answer = cells[0].as_ref() as &dyn HistoryCell;
    assert!(answer.as_any().is::<history_cell::AgentMarkdownCell>());
    assert_eq!(
        answer.copy_source().as_deref(),
        Some("Two files **changed**.")
    );
    let plan = cells[1].as_ref() as &dyn HistoryCell;
    assert!(plan.as_any().is::<history_cell::ProposedPlanCell>());
    assert_eq!(cell_lines(answer, false), "• Two files changed.");
}

/// A resumed answer and plan link their web links as the live ones do, in
/// every presentation.
#[test]
fn a_replayed_answer_and_plan_keep_their_links() {
    let (chat, _events) = chat();
    let cells = chat.replayed_cells(vec![
        replayed_assistant("See [docs](https://example.com/docs)."),
        ReplayedItem::Plan {
            text: "1. Read https://example.com/plan".to_string(),
            turn: None,
            message_id: None,
        },
    ]);
    for (cell, destination) in cells
        .iter()
        .zip(["https://example.com/docs", "https://example.com/plan"])
    {
        let cell = cell.as_ref() as &dyn HistoryCell;
        for lines in [
            cell.display_hyperlink_lines(60),
            cell.compact_hyperlink_lines(60),
            cell.transcript_hyperlink_lines(60),
            cell.retained_hyperlink_lines(60, false),
            cell.retained_hyperlink_lines(60, true),
        ] {
            assert!(
                lines
                    .iter()
                    .flat_map(|line| &line.hyperlinks)
                    .any(|link| link.destination == destination),
                "{destination}: {lines:?}"
            );
        }
    }
}

/// A streamed answer's cells, and then the cell of its Markdown, which the
/// app puts in their place; an answer cut by an entry is two.
#[test]
fn a_finished_stream_hands_over_the_cell_of_its_markdown() {
    let (mut chat, events) = chat();
    chat.handle_turn_update(TurnUpdate::Started);
    chat.handle_turn_update(message_delta("First **part**.\n".to_string()));
    tool_started(&mut chat, "call-1", "read_file", None);
    chat.handle_turn_update(message_delta("Second part.".to_string()));
    chat.handle_turn_update(TurnUpdate::MessageCompleted(MESSAGE_ID));
    let mut streams = Vec::new();
    let mut consolidated = Vec::new();
    while let Ok(event) = events.try_recv() {
        match event {
            AppEvent::StreamUpdate(update) => streams.extend(update.tail.stream_id()),
            AppEvent::ConsolidateStream(consolidation) => consolidated.push((
                consolidation.stream,
                consolidation.cell.copy_source().unwrap_or_default(),
            )),
            _ => {}
        }
    }
    streams.dedup();
    assert_eq!(streams.len(), 2);
    assert_eq!(
        consolidated,
        vec![
            (streams[0], "First **part**.\n".to_string()),
            (streams[1], "Second part.".to_string()),
        ]
    );
}

/// The patch being written is its own entry, so the status line keeps
/// **Working**: one update repaints the entry in place, and the call that
/// starts takes that entry over rather than standing beside it.
#[test]
fn a_patch_preview_is_an_entry_of_its_own_beside_working() {
    let (mut chat, events) = chat_in(false);
    let mut entries = Vec::new();
    chat.handle_turn_update(TurnUpdate::Started);
    transcript(&events, &mut entries);
    entries.clear();

    let preview = patch_preview(vec![patch_file(
        "update",
        "src/lib.rs",
        None,
        "@@ 1 1\n context\n-old\n+new",
    )]);
    chat.handle_turn_update(TurnUpdate::PatchPreview {
        call_id: "call-patch".to_string(),
        preview: preview.clone(),
    });
    assert!(!transcript(&events, &mut entries));
    assert_eq!(entries.len(), 1);
    let text = cell_text(entries[0].as_ref());
    assert!(text.contains("Previewing src/lib.rs (+1 -1)"), "{text}");
    assert!(text.contains("+new"), "{text}");
    assert!(text.contains("-old"), "{text}");
    // The status line still says Working, with nothing added under it.
    let shown = screen(&chat, 80);
    assert!(shown.contains("Working"), "{shown}");
    assert!(!shown.contains("Previewing"), "{shown}");

    // The next frame replaces the same entry, which the transcript keeps once.
    let revision = entries[0].revision();
    chat.handle_turn_update(TurnUpdate::PatchPreview {
        call_id: "call-patch".to_string(),
        preview: patch_preview(vec![patch_file(
            "update",
            "src/lib.rs",
            None,
            "@@ 1 1\n context\n-old\n+new\n+another",
        )]),
    });
    assert!(!transcript(&events, &mut entries));
    assert_eq!(entries.len(), 1);
    assert_ne!(entries[0].revision(), revision);
    let text = cell_text(entries[0].as_ref());
    assert!(text.contains("(+2 -1)"), "{text}");
    assert!(text.contains("+another"), "{text}");

    // Its call started: the same entry is the call's now, the preview's
    // `Previewing` header gone with it.
    let preview_entry = entries[0].clone();
    tool_started(&mut chat, "call-patch", "apply_patch", None);
    assert!(!transcript(&events, &mut entries));
    assert_eq!(entries.len(), 1, "the call takes the preview's entry over");
    assert!(Arc::ptr_eq(&entries[0], &preview_entry));
    let text = cell_text(entries[0].as_ref());
    assert!(text.contains("Editing files"), "{text}");
    assert!(!text.contains("Previewing"), "{text}");
}

/// A server may name a call only once it is done, so the preview's frames
/// went out under no id: the call still takes the preview's entry over,
/// which is what a `Previewing` header standing above `Added` would mean it
/// did not.
#[test]
fn an_apply_patch_call_ends_the_preview_it_runs() {
    let (mut chat, events) = chat_in(false);
    let mut entries = Vec::new();
    chat.handle_turn_update(TurnUpdate::Started);
    transcript(&events, &mut entries);
    entries.clear();
    chat.handle_turn_update(TurnUpdate::PatchPreview {
        call_id: String::new(),
        preview: patch_preview(vec![patch_file("update", "src/lib.rs", None, "+new")]),
    });
    transcript(&events, &mut entries);
    assert_eq!(entries.len(), 1);
    assert!(entries[0].transcript_animation_tick().is_some());

    tool_started(&mut chat, "call-served", "apply_patch", Some("src/lib.rs"));
    transcript(&events, &mut entries);
    assert_eq!(entries.len(), 1);
    let text = cell_text(entries[0].as_ref());
    assert!(!text.contains("Previewing"), "{text}");
    assert!(text.contains("src/lib.rs"), "{text}");

    // The call's own entry is live under the preview's: the call finishing
    // shows under it.
    tool_completed(
        &mut chat,
        "call-served",
        "Updated the following files: M src/lib.rs",
    );
    let text = cell_text(entries[0].as_ref());
    assert!(text.contains("Called apply_patch: src/lib.rs"), "{text}");
    assert!(text.contains("M src/lib.rs"), "{text}");
}

#[test]
fn losing_the_connection_freezes_the_tool_without_inventing_a_cancellation() {
    let (mut chat, _events) = chat();
    chat.handle_turn_update(TurnUpdate::Started);
    chat.on_tool_started(
        "shell".into(),
        "exec_command".into(),
        Some("cargo test".into()),
        true,
        None,
    );
    let cell = chat.running_tools[0].1.clone();
    cell.update(|cell| {
        cell.execution_status(
            "shell",
            hanafubuki_agent::AgentExecutionProgressStatus::Running,
            None,
        );
        cell.push_output("shell", "compiling", false);
    });
    chat.handle_turn_update(TurnUpdate::Ended(TurnEnd::Disconnected));
    let text = cell_lines(cell.as_ref(), true);
    assert!(
        text.contains("Status unknown") && text.contains("cargo test"),
        "{text}"
    );
    assert!(
        text.contains("compiling") && !text.contains("cancelled"),
        "{text}"
    );
    assert!(!chat.is_task_running());
}
