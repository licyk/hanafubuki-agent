use super::*;
use hanafubuki_agent_contracts::{AgentToolDisplay, AgentToolPresenter};
use hanafubuki_agent_tool_contracts::ToolOutput;

#[test]
fn conversation_subject_uses_the_numeric_thread_id() {
    assert_eq!(
        ThreadPresenter.subject("read_thread", &json!({"threadId": 70})),
        Some("local · thread 70".into())
    );
    assert_eq!(ThreadPresenter.subject("read_thread", &json!({})), None);
}

#[test]
fn progress_is_bound_to_the_committed_node_and_receipt() {
    let output = ToolOutput::structured(
        json!({
            "peer":"studio","nodeId":"b".repeat(32),"threadId":42,"title":"Review",
            "state":"waitingForApproval","cursor":"c","receipt":{"operationId":"op","delivery":"queued"}
        }),
        false,
    );
    let Some(AgentToolDisplay::Threads { targets, .. }) = ThreadPresenter.display(
        "send_message_to_thread",
        &json!({"peer":"different","threadId":7}),
        &output,
    ) else {
        panic!("no thread target")
    };
    assert_eq!(
        targets[0].reference,
        format!("thread://{}/42", "b".repeat(32))
    );
    assert_eq!(targets[0].operation_id.as_deref(), Some("op"));
    assert_eq!(targets[0].label, "studio · thread 42 · Review");
    assert_eq!(targets[0].status, "Waiting for target approval · Queued");
    assert!(ThreadPresenter
        .display(
            "read_thread",
            &json!({}),
            &ToolOutput::structured(json!({"text":"thread://99"}), false)
        )
        .is_none());
}
