use hanafubuki_agent_client_types::{AgentPresentedPage, AgentTranscriptEntry};
use serde_json::json;

#[test]
fn released_and_future_entries_keep_the_page_readable() {
    let page: AgentPresentedPage = serde_json::from_value(json!({
        "items": [
            {"type":"assistant","value":"old reply"},
            {"type":"finalAnswer","value":{"source":7,"turn":3}},
            {"type":"futureEvent","value":{"secret":"unrecognized body"}},
            {"type":"reasoning","value":"bad shape"},
            {"type":"assistant","value":{"text":"new reply","turn":[7,4],"messageId":9}}
        ],
        "olderCursor":"older", "throughRevision":31
    }))
    .unwrap();
    assert_eq!(page.older_cursor.as_deref(), Some("older"));
    assert_eq!(page.items.len(), 5);
    assert!(
        matches!(&page.items[0], AgentTranscriptEntry::Assistant { text, turn: None, .. } if text == "old reply")
    );
    assert!(
        matches!(&page.items[4], AgentTranscriptEntry::Assistant { text, turn: Some((7,4)), .. } if text == "new reply")
    );
    assert!(matches!(
        page.items[1],
        AgentTranscriptEntry::FinalAnswer {
            message_id: None,
            ..
        }
    ));
    assert!(
        matches!(&page.items[2], AgentTranscriptEntry::Unavailable {position:3,kind} if kind=="unknown")
    );
    assert!(
        matches!(&page.items[3], AgentTranscriptEntry::Unavailable {position:4,kind} if kind=="reasoning")
    );
    assert!(!serde_json::to_string(&page)
        .unwrap()
        .contains("unrecognized body"));
}

#[test]
fn a_missing_page_boundary_is_an_error() {
    assert!(
        serde_json::from_value::<AgentPresentedPage>(json!({"items":[],"throughRevision":5}))
            .is_err()
    );
}
