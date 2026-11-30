use super::*;
use serde_json::json;

fn json_output(value: Value) -> ToolOutput {
    hanafubuki_agent_contracts::ToolResult::success(value).output
}

#[test]
fn memory_presentations_keep_resources_matches_and_readable_text() {
    let output = json_output(json!({"entries": [
        {"entry_type":"file","path": "MEMORY.md", "bytes": 256, "future": true}, null,
        {"entry_type":"file","path": "notes/build.md", "bytes": 64}
    ]}));
    let Some(AgentToolDisplay::Listing { entries, .. }) =
        MemoryPresenter.display("memories__list", &json!({}), &output)
    else {
        panic!("listing")
    };
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].path, "MEMORY.md");
    assert_eq!(entries[1].size, None);

    let output = json_output(json!({"matches": [
        {"path": "notes/build.md", "match_line_number": 8, "content": "Use cargo xtask"}, false
    ]}));
    let Some(AgentToolDisplay::Search { matches, query, .. }) =
        MemoryPresenter.display("memories__search", &json!({"queries":["cargo"]}), &output)
    else {
        panic!("search")
    };
    assert_eq!(query, "cargo");
    assert_eq!(
        matches,
        vec![AgentSearchMatch {
            path: "notes/build.md".into(),
            line: 8,
            text: "Use cargo xtask".into()
        }]
    );

    let output = json_output(
        json!({"generation": 2, "path": "MEMORY.md", "start_line_number": 4, "endLine": 5, "content": "first\nsecond", "truncated": true}),
    );
    assert_eq!(
        MemoryPresenter.display("memories__read", &json!({}), &output),
        Some(AgentToolDisplay::FileRead {
            path: "MEMORY.md".into(),
            start_line: Some(4),
            text: "first\nsecond".into(),
            truncated: true
        })
    );
}

#[test]
fn memory_note_reports_queueing_and_errors_use_the_fallback() {
    let mut output = json_output(
        json!({"operation": "forget", "noteId": "note-1", "status": "queued_for_consolidation"}),
    );
    let Some(AgentToolDisplay::Text { text }) = MemoryPresenter.display(
        "memories__add_ad_hoc_note",
        &json!({"filename":"forget-note-1.md"}),
        &output,
    ) else {
        panic!("note")
    };
    assert!(
        text.contains("queued for consolidation")
            && text.contains("forget")
            && text.contains("note-1")
    );
    output.is_error = true;
    assert!(MemoryPresenter
        .display("memories__add_ad_hoc_note", &json!({}), &output)
        .is_none());
    assert!(MemoryPresenter
        .display(
            "memories__read",
            &json!({}),
            &json_output(json!({"unrecognized": true}))
        )
        .is_none());
}
