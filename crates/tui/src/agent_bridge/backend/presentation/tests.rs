use super::*;
use hanafubuki_agent_client_types::AgentTranscriptEntry;
use hanafubuki_agent_session_types::{AgentMessageId, AgentTranscriptPage};
use serde_json::json;

#[test]
fn classic_pages_attach_identical_replies_to_their_own_turns() {
    let replies = [2_u64, 1].map(|id| json!({
        "sourceSessionId": 10, "itemId": id, "itemRevision": 1, "turnId": id,
        "logicalSegment": 0, "logicalOrder": id, "turnFinalAnswerMessageId": id,
        "turnWorkingMillis": 2_000 * id,
        "content": { "type": "assistant_message", "text": "Done", "messageId": id, "samplingStep": 1 }
    }));
    let raw: AgentTranscriptPage = serde_json::from_value(json!({
        "items": replies, "throughRevision": 12
    }))
    .unwrap();
    let mut page: AgentPresentedPage = serde_json::from_value(json!({
        "items": [{"type":"assistant","value":"Done"}, {"type":"assistant","value":"Done"}],
        "throughRevision":12, "olderCursor":null
    }))
    .unwrap();
    attach_missing_metadata(&mut page, raw, None, true);
    for (index, id) in [1, 2].into_iter().enumerate() {
        assert!(
            matches!(&page.items[index], AgentTranscriptEntry::Assistant {
            message_id:Some(message),turn:Some((10,turn)),..
        } if *message==AgentMessageId::new(id) && *turn==id)
        );
        assert!(page.items.iter().any(|entry| matches!(entry, AgentTranscriptEntry::TurnTiming {source:10,turn,timing} if *turn==id && timing.turn_working_millis==Some(2_000*id))));
        assert!(page.items.iter().any(|entry| matches!(entry, AgentTranscriptEntry::FinalAnswer {source:10,turn,message_id:Some(message)} if *turn==id && *message==AgentMessageId::new(id))));
    }
}

#[test]
fn an_older_rich_daemon_recovers_only_compaction_before_the_answer_as_turn_work() {
    let compact = json!({"type":"compaction_summary","summary":"short","sourceRevision":1,"compactedItemCount":1});
    let raw_items = [
        (3, compact.clone(), None),
        (
            2,
            json!({"type":"assistant_message","text":"answer","messageId":8,"samplingStep":1}),
            Some(8),
        ),
        (1, compact, None),
    ]
    .map(|(order, content, answer)| {
        json!({
            "sourceSessionId": 10, "itemId": order, "itemRevision": 1, "turnId": 7,
            "logicalSegment": 0, "logicalOrder": order, "turnFinalAnswerMessageId": answer,
            "content":content
        })
    });
    let raw = serde_json::from_value(json!({"items":raw_items,"throughRevision":5})).unwrap();
    let mut page = serde_json::from_value(json!({"olderCursor":null, "throughRevision":5,
        "items":[{"type":"compacted","value":{"itemId":1,"summary":"short"}},
                 {"type":"finalAnswer","value":{"source":10,"turn":7,"messageId":8}},
                 {"type":"compacted","value":{"itemId":3,"summary":"short"}}]
    }))
    .unwrap();
    attach_missing_metadata(&mut page, raw, None, false);
    assert_eq!(page.items.len(), 3);
    assert!(matches!(
        page.items[0],
        AgentTranscriptEntry::Compacted {
            turn: Some((10, 7)),
            ..
        }
    ));
    assert!(matches!(
        page.items[2],
        AgentTranscriptEntry::Compacted { turn: None, .. }
    ));
}
