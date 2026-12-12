//! Fixtures for tests of the Agent and of a host's integration with it: a
//! scripted model provider and MCP servers, plugins mounted on their own
//! root, and an Agent built over temporary paths with a host's ports.

mod gemini;
mod mcp_server;
mod model_server;
mod plugins;
mod service;
mod user_actions;
mod wake;
pub use user_actions::summary_row;

pub use gemini::{gemini_content_events, gemini_interaction_events};
pub use mcp_server::{annotated_tool, scripted_tool, McpCallHold, ScriptedMcpServers};
pub use model_server::{
    anthropic_assistant_events, anthropic_thinking_tool_events, anthropic_tool_events,
    assistant_events, chat_reasoning_answer_events, chat_reasoning_tool_events, http_error,
    late_reasoning_answer_events, namespace_tool_events, reasoning_answer_events,
    reasoning_tool_events, tool_calls_events, tool_events, tool_search_events, with_input_tokens,
    CapturedRequest, FakeListing, FakeServer, GatewayRefusals, HOLD,
};
pub use plugins::{mount, mount_tool_plugin, test_tool_context, MountedPlugin, MountedToolPlugin};
pub use service::{
    add_test_provider, configure_test_provider, enable_memory, enable_two_skills, reopen_service,
    service_with_host, shutdown_service, test_host, test_paths, FixedProxy, FixedWorkspaceRoots,
    NoHostContext, TestBlockingOperationPort, TestPaths, TEST_SHUTDOWN_DEADLINE, TEST_WAIT,
};
pub use wake::{
    queue_wake_event, reopen_service_waking, set_wake_policy, RecordedBackgroundEvents,
};

/// A secure store in memory.
pub use hanafubuki_agent_foundation::secrets::MemorySecretStore;
/// A turn's world state from a registry's contributors, as admission
/// collects it.
pub use hanafubuki_agent_kernel::collect_world_state;
/// What a host's tests configure MCP servers with.
pub use hanafubuki_agent_mcp::test_support::panic_on_call;
pub use hanafubuki_agent_mcp::{McpApprovalPolicy, McpExposurePolicy};

pub use hanafubuki_agent_foundation::oauth_callback::BrowserCallback;
pub use hanafubuki_agent_mcp::test_support::oauth::{oauth_config, start_oauth_fixture};

pub fn waiting_for_user_commands(
    service: &crate::AgentApplicationService,
    id: crate::AgentSessionId,
) -> bool {
    hanafubuki_agent_kernel::test_support::waiting_for_user_commands(&service.core, id)
}
