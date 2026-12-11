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
    attach_classic_metadata(&mut page, raw, None);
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
