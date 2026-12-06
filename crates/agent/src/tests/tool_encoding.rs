//! The kinds of tool a request encodes, against a fake Provider through the
//! real transport: a gateway whose tools decoder knows `function` alone
//! refuses the `custom` tool a freeform `apply_patch` is sent as, and the
//! turn goes on with the tool as a JSON function — in the same turn, and
//! from the first request of the next, until the learned fact expires.

use hanafubuki_agent_kernel::AgentSessionMode;
use serde_json::Value;

use super::*;
use crate::test_support::{FakeServer, GatewayRefusals, TestPaths};

fn body(request: &CapturedRequest) -> Value {
    serde_json::from_slice(&request.body).unwrap()
}

/// Whether a request takes a `custom` tool, and whether it takes
/// `apply_patch` as a function with its patch argument.
fn tool_kinds(request: &CapturedRequest) -> (bool, bool) {
    let tools = body(request)["tools"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let custom = tools.iter().any(|tool| tool["type"] == "custom");
    let function = tools.iter().any(|tool| {
        tool["type"] == "function"
            && tool["name"] == "apply_patch"
            && tool["parameters"]["required"] == json!(["patch"])
    });
    (custom, function)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gateway_that_refuses_custom_tools_gets_function_tools_in_the_same_turn() {
    let server = FakeServer::refusing(
        vec![
            (assistant_events("Done."), Duration::ZERO),
            (assistant_events("Done again."), Duration::ZERO),
        ],
        GatewayRefusals {
            structured_output: false,
            tool_choice: false,
            custom_tools: true,
        },
    )
    .await;
    let (service, paths) = configured_service("tool-encoding-turn", &server.base_url);
    service.start_plugins().await;
    let session = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap();

    let outcome = service
        .start_turn(session.id, "Say done".into())
        .await
        .unwrap();
    assert_eq!(outcome.final_answer, "Done.");

    let requests = server.requests();
    let (first_custom, _) = tool_kinds(&requests[0]);
    assert!(first_custom, "the protocol's kinds came first");
    let (refused_custom, refused_function) = tool_kinds(&requests[1]);
    assert!(!refused_custom, "the retried request sends no custom tool");
    assert!(refused_function, "`apply_patch` is a JSON function");

    // The route learned it: the next turn's first request is already the
    // function one.
    service
        .start_turn(session.id, "Say done again".into())
        .await
        .unwrap();
    let requests = server.requests();
    let (custom, function) = tool_kinds(&requests[2]);
    assert!(!custom && function);
    stop(service, paths);
}

fn stop(service: AgentApplicationService, paths: TestPaths) {
    assert_eq!(
        service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}
