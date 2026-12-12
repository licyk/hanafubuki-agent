use super::*;

#[test]
fn older_and_unknown_entries_are_literal_and_bad_records_do_not_break_the_page() {
    let entries = decode_recent(serde_json::json!([
        "!old",
        {"type":"extension", "text":"!unknown"},
        {"type":"shell", "command":null}, false,
        {"type":"shell", "command":"!explicit", "future":true},
        {"type":"message", "text":"!explicit"}
    ]));
    assert_eq!(
        entries,
        [
            AgentRecentInput::Message {
                text: "!old".into()
            },
            AgentRecentInput::Message {
                text: "!unknown".into()
            },
            AgentRecentInput::Shell {
                command: "!explicit".into()
            },
            AgentRecentInput::Message {
                text: "!explicit".into()
            },
        ]
    );
}
