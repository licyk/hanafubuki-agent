use std::sync::mpsc::channel;

use super::*;

/// A reply comes even when the read never ran or panicked, so the call's
/// entry is never left waiting.
#[test]
fn a_display_reply_is_sent_when_dropped_with_or_without_a_display() {
    let (sender, events) = channel();
    let reply = |call_id: &str| DisplayReply {
        app_event_tx: AppEventSender::new(sender.clone()),
        session_id: AgentSessionId::new(3),
        call_id: call_id.to_string(),
        command_only: false,
        display: None,
    };

    drop(reply("never-read"));
    let mut read = reply("read");
    read.shows(Some(AgentToolCallDisplay {
        group: None,
        subject: Some("notes.txt".to_string()),
        display: None,
    }));
    drop(read);
    let unwound = reply("panicked");
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let _reply = unwound;
        panic!("the read panicked");
    }));

    let replies: Vec<_> = events
        .try_iter()
        .map(|event| match event {
            AppEvent::AgentReply(AgentReply::ToolDisplayed {
                session_id,
                call_id,
                display,
            }) => (
                session_id.value(),
                call_id,
                display.and_then(|shown| shown.subject),
            ),
            _ => panic!("not a display reply"),
        })
        .collect();
    assert_eq!(
        replies,
        vec![
            (3, "never-read".to_string(), None),
            (3, "read".to_string(), Some("notes.txt".to_string())),
            (3, "panicked".to_string(), None),
        ]
    );
}

use hanafubuki_agent_session_types::{AgentEvent, AgentEventKind, AgentMessageId};
use serde_json::json;

fn event(sequence: u64, turn: u64, kind: serde_json::Value) -> AgentEvent {
    serde_json::from_value(
        json!({"sessionId":1,"turnId":turn,"generation":1,"sequence":sequence,"kind":kind}),
    )
    .unwrap()
}

#[test]
fn a_refresh_keeps_only_uncommitted_streams_from_the_running_turn() {
    let turn = Some((1, 3));
    let items = [
        ReplayedItem::Assistant {
            message_id: Some(AgentMessageId::new(5)),
            turn,
            text: "done".into(),
            phase: None,
        },
        ReplayedItem::Tool {
            turn,
            call_id: "done".into(),
            name: "read".into(),
            subject: None,
            group: None,
            is_error: false,
            display: None,
        },
    ];
    let mut replay = Replay::at(5, 12, &items, turn);
    let delta = |id| json!({"type":"assistant_text_delta","messageId":id,"delta":"text"});
    assert!(!replay.accepts(&event(4, 3, delta(6))));
    assert!(!replay.accepts(&event(5, 3, delta(5))));
    assert!(!replay.accepts(&event(6, 2, delta(6))));
    assert!(!replay.accepts(&event(
        7,
        3,
        json!({"type":"tool_completed","callId":"done","isError":false})
    )));
    assert!(replay.accepts(&event(8, 3, delta(6))));
    assert!(replay.accepts(&event(
        9,
        3,
        json!({"type":"tool_completed","callId":"new","isError":false})
    )));
    assert!(replay.accepts(&event(
        12,
        4,
        json!(AgentEventKind::TurnStarted { role: None })
    )));
}

#[test]
fn a_turn_finished_while_reading_history_is_not_finished_twice() {
    let mut replay = Replay::at(2, 5, &[], None);
    assert!(!replay.accepts(&event(
        4,
        1,
        json!({"type":"assistant_message_completed","messageId":1})
    )));
    assert!(replay.accepts(&event(5, 2, json!({"type":"sampling_started","step":1}))));
}

#[test]
fn refresh_replaces_only_the_running_shell_placeholder_and_keeps_its_completion() {
    use super::super::resume::{RunningCommand, RunningCommands};
    let turn = Some((1, 3));
    let entries = ["complete", "active"].map(|id| ReplayedItem::UserShellCommand {
        turn,
        call_id: id.into(),
        display: AgentToolCallDisplay {
            group: None,
            subject: Some("same".into()),
            display: None,
        },
    });
    let mut replay = Replay::at(2, 10, &entries, turn).with_running(&RunningCommands {
        standalone: true,
        calls: vec![RunningCommand {
            id: "active".into(),
            user: true,
            subject: Some("same".into()),
            started_at: 1,
        }],
    });
    for id in ["complete", "active"] {
        let started = json!({"type":"tool_started","name":"exec_command","callId":id,"presentation":{"action":"user_shell_command","subject":"same"}});
        assert!(!replay.accepts(&event(3, 3, started)));
        let completed = json!({"type":"tool_completed","callId":id,"isError":false});
        assert_eq!(replay.accepts(&event(4, 3, completed)), id == "active");
    }
}
