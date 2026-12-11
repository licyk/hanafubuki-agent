//! The frames: how a request, a notification and a response look on the
//! wire, and how a byte stream that arrives in pieces becomes them.

use hanafubuki_agent_app_server_protocol::error::{INVALID_PARAMS, PROTOCOL_VERSION};
use hanafubuki_agent_app_server_protocol::{
    Frame, RpcError, SessionPromptParams, SessionPromptResult,
};

fn json(value: serde_json::Value) -> Option<serde_json::Value> {
    Some(value)
}

#[test]
fn a_request_a_notification_and_a_response_are_json_rpc_2_0_lines() {
    let request = Frame::request(
        hanafubuki_agent_app_server_protocol::RequestId::Number(1),
        "session/prompt",
        json(serde_json::json!({ "sessionId": 7 })),
    );
    assert_eq!(
        request.to_line().unwrap(),
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"session/prompt\",\"params\":{\"sessionId\":7}}\n"
    );
    let notification = Frame::notification("session.event", json(serde_json::json!({"a": 1})));
    assert_eq!(
        notification.to_line().unwrap(),
        "{\"jsonrpc\":\"2.0\",\"method\":\"session.event\",\"params\":{\"a\":1}}\n",
        "a notification carries no id"
    );
    let response = Frame::response(
        hanafubuki_agent_app_server_protocol::RequestId::Number(1),
        serde_json::json!({ "turnId": "t", "generation": 2 }),
    );
    assert_eq!(
        response.to_line().unwrap(),
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"generation\":2,\"turnId\":\"t\"}}\n"
    );
}

#[test]
fn every_line_round_trips_through_a_decoder_that_gets_one_byte_at_a_time() {
    let lines = [
        Frame::request(
            hanafubuki_agent_app_server_protocol::RequestId::Text("a".into()),
            "initialize",
            json(serde_json::json!({"cwd": "/w", "protocolVersion": PROTOCOL_VERSION})),
        ),
        Frame::notification(
            "server.shutdown",
            json(serde_json::json!({"reason": "bye"})),
        ),
        Frame::error(
            hanafubuki_agent_app_server_protocol::RequestId::Number(3),
            RpcError::invalid_params("sessionId", "no such session"),
        ),
    ];
    let bytes = lines
        .iter()
        .map(|frame| frame.to_line().unwrap())
        .collect::<String>();
    let mut decoder = hanafubuki_agent_app_server_protocol::frame::LineDecoder::new();
    let mut frames = Vec::new();
    for byte in bytes.as_bytes() {
        let (decoded, skipped) = decoder.push(&[*byte]);
        assert!(skipped.is_empty(), "{skipped:?}");
        frames.extend(decoded);
    }
    assert_eq!(frames, lines);
    assert!(!decoder.has_partial());
}

#[test]
fn a_frame_cut_short_stays_pending_and_a_bad_line_is_skipped() {
    let mut decoder = hanafubuki_agent_app_server_protocol::frame::LineDecoder::new();
    let line = Frame::notification("session.status", json(serde_json::json!({"sessionId": 1})))
        .to_line()
        .unwrap();
    let (frames, skipped) = decoder.push(&line.as_bytes()[..line.len() / 2]);
    assert!(frames.is_empty() && skipped.is_empty());
    assert!(decoder.has_partial(), "half a frame is kept");
    let (frames, skipped) = decoder.push(&line.as_bytes()[line.len() / 2..]);
    assert_eq!(frames.len(), 1);
    assert!(skipped.is_empty(), "{skipped:?}");

    let (frames, skipped) = decoder.push(b"not a frame\n\r\n");
    assert!(frames.is_empty());
    assert_eq!(skipped.len(), 1, "one bad line, and the blank one skipped");
    assert!(skipped[0].contains("was not understood"), "{skipped:?}");
}

#[test]
fn the_payloads_carry_what_the_methods_need() {
    let prompt = SessionPromptParams {
        session_id: 4,
        content_blocks: vec![hanafubuki_agent_app_server_protocol::ContentBlock::Text {
            text: "hello".into(),
        }],
        time_zone: None,
    };
    assert_eq!(
        serde_json::to_value(&prompt).unwrap(),
        serde_json::json!({
            "sessionId": 4,
            "contentBlocks": [{"type": "text", "text": "hello"}]
        })
    );
    let result: SessionPromptResult =
        serde_json::from_value(serde_json::json!({"turnId": "t-1", "generation": 3})).unwrap();
    assert_eq!((result.turn_id.as_str(), result.generation), ("t-1", 3));
    assert_eq!(
        RpcError::invalid_params("sessionId", "no such session").code,
        INVALID_PARAMS
    );
}

#[test]
fn a_future_action_input_does_not_hide_other_server_commands() {
    use hanafubuki_agent_app_server_protocol::extensions::{ActionCatalog, ActionPlacement};
    let catalog: ActionCatalog = serde_json::from_value(serde_json::json!({
        "revision": 9,
        "actions": [
            {"id":{"owner":"demo","localId":"edit"},"title":"Edit","input":"form","placements":["slash"]},
            {"id":{"owner":"demo","localId":"show"},"title":"Show","input":"none","placements":["slash","futurePanel"]}
        ]
    })).unwrap();
    assert_eq!(catalog.actions.len(), 1);
    assert_eq!(catalog.actions[0].id.local_id, "show");
    assert_eq!(
        catalog.actions[0].placements,
        [ActionPlacement::Slash, ActionPlacement::Unknown]
    );
}
