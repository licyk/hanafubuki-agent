use hanafubuki_agent_app_server_protocol::{
    method,
    threads::{ThreadCall, ThreadChange, ThreadRequest, ThreadRights},
};
use serde_json::json;

#[test]
fn collaboration_grants_are_independent_and_send_only_includes_its_receipt() {
    let grant = ThreadRights {
        send: true,
        ..Default::default()
    };
    let request = ThreadCall {
        source_thread_id: 37,
        request: ThreadRequest::Change {
            change: ThreadChange::Send {
                thread_id: 12,
                prompt: "proceed".into(),
            },
            commit: None,
        },
    };
    let wire = serde_json::to_value(request).unwrap();
    assert_eq!(
        wire,
        json!({"sourceThreadId":37,"type":"change","change":{"action":"send","threadId":12,"prompt":"proceed"},"commit":null})
    );
    let decoded: ThreadCall = serde_json::from_value(wire).unwrap();
    assert_eq!(decoded.request.method(), method::METHOD_THREAD_SEND);
    assert!(grant.allows(decoded.request.method()));
    assert!(grant.allows(method::METHOD_THREAD_RECEIPT));
    for name in [
        method::METHOD_THREAD_READ,
        method::METHOD_THREAD_WAIT,
        method::METHOD_THREAD_FORK,
        method::METHOD_THREAD_LIST,
        method::METHOD_SESSION_RESUME,
        method::METHOD_SERVER_SHUTDOWN,
    ] {
        assert!(!grant.allows(name));
    }
}
