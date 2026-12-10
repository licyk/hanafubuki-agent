use super::*;
use hanafubuki_agent::{AgentInputReceipt, AgentInputState};
use hanafubuki_agent_app_server_protocol::{
    input::{SessionInput, SubmitInput},
    method::{METHOD_INPUT_LIST, METHOD_INPUT_SUBMIT},
};

#[tokio::test(flavor = "multi_thread")]
async fn queued_shell_and_prompt_finish_offline_and_retries_recover_the_original_receipts() {
    let server = serve_responses(
        "offline-input",
        vec![
            (assistant_events("first"), Duration::from_millis(300)),
            (assistant_events("second"), Duration::ZERO),
        ],
    )
    .await;
    let first = client(server.address);
    first.connect().await.unwrap();
    let session = first.create_session(None, None).await.unwrap();
    let roots: hanafubuki_agent_app_server_protocol::FsRootsResult =
        serde_json::from_value(first.fs_roots(Some(session)).await.unwrap()).unwrap();
    let file = Path::new(&roots.roots[0]).join("once.txt");
    first.prompt(session, "first turn").await.unwrap();
    let shell = SubmitInput {
        operation_id: "write-once".into(),
        session_id: session,
        when_idle: true,
        wait_for_admission: false,
        input: SessionInput::Shell {
            command: "echo once >> once.txt".into(),
        },
    };
    let message = SubmitInput {
        operation_id: "second-turn".into(),
        session_id: session,
        when_idle: true,
        wait_for_admission: false,
        input: SessionInput::Message {
            content_blocks: vec![hanafubuki_agent_app_server_protocol::ContentBlock::Text {
                text: "second turn".into(),
            }],
        },
    };
    for input in [&shell, &message] {
        let _: AgentInputReceipt = first.request(METHOD_INPUT_SUBMIT, input).await.unwrap();
    }
    first.disconnect();
    tokio::time::timeout(Duration::from_secs(30), async {
        while server.service.has_active_work() {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await
    .unwrap();
    let second = client(server.address);
    second.connect().await.unwrap();
    second.resume(session).await.unwrap();
    let receipts: Vec<AgentInputReceipt> = second
        .request(METHOD_INPUT_LIST, &serde_json::json!({"sessionId":session}))
        .await
        .unwrap();
    assert_eq!(receipts.len(), 2);
    for input in [&shell, &message] {
        let recovered: AgentInputReceipt =
            second.request(METHOD_INPUT_SUBMIT, input).await.unwrap();
        let AgentInputState::Started { turn } = recovered.state else {
            panic!("{recovered:?}")
        };
        let original = receipts
            .iter()
            .find(|r| r.id == input.operation_id)
            .unwrap();
        assert!(matches!(original.state, AgentInputState::Started{turn:other} if other==turn));
    }
    assert_eq!(std::fs::read_to_string(file).unwrap().trim(), "once");
    second.disconnect();
    server.listening.stop();
}
