//! A child that inherits its parent's history is measured by what that
//! history costs, not by the parent's byte count: a session whose parent
//! wrote hundreds of megabytes compacts at once otherwise, at a fraction of
//! the threshold it was given.

use super::*;

use hanafubuki_agent_kernel::{
    AgentChildSessionBase, AgentChildSessionRequest, AgentSessionOrigin, AgentSessionPersistence,
};

/// A window wide enough that 80% of it is far above what this history costs.
fn wide_config() -> AgentSessionConfig {
    AgentSessionConfig {
        context_window_tokens: Some(1_048_576),
        ..config()
    }
}

/// The parent's turn reports a count well under the threshold; a child at
/// its head starts from that count rather than from the byte count of the
/// history it inherits.
#[tokio::test]
async fn a_child_at_its_parents_head_starts_from_the_parents_count() {
    let model = ScriptedModel::new([
        tool_response_with_usage(583_807),
        response("answer", "done", 583_807),
    ]);
    let service = AgentService::new(
        Arc::new(model.clone()),
        FakeTools::new([]).await.registries(),
    );
    let parent = service.create_session(wide_config()).unwrap();
    service
        .start_turn(parent.id, "work".to_string())
        .await
        .unwrap();

    let child = service
        .create_child_session(AgentChildSessionRequest {
            parent_session_id: parent.id,
            origin: AgentSessionOrigin::Subagent,
            persistence: AgentSessionPersistence::Ephemeral,
            base: AgentChildSessionBase::ParentHead,
            context: Vec::new(),
            scope: Default::default(),
            role_instructions: None,
        })
        .unwrap();

    let snapshot = service.snapshot(child.id).unwrap();
    let usage = snapshot.usage.expect("a child inherits its parent's count");
    assert_eq!(
        usage.last_response_input_tokens, 583_807,
        "the count the parent's turn reported"
    );
}

/// A turn in the child at 55% of its window does not compact, because the
/// inherited count says the history costs what the parent measured.
#[tokio::test]
async fn a_child_below_its_threshold_does_not_compact() {
    let model = ScriptedModel::new([
        tool_response_with_usage(583_807),
        response("answer", "done", 583_807),
        response("child", "child answer", 585_000),
    ]);
    let service = AgentService::new(
        Arc::new(model.clone()),
        FakeTools::new([]).await.registries(),
    );
    let parent = service.create_session(wide_config()).unwrap();
    service
        .start_turn(parent.id, "work".to_string())
        .await
        .unwrap();
    let child = service
        .create_child_session(AgentChildSessionRequest {
            parent_session_id: parent.id,
            origin: AgentSessionOrigin::Subagent,
            persistence: AgentSessionPersistence::Ephemeral,
            base: AgentChildSessionBase::ParentHead,
            context: Vec::new(),
            scope: Default::default(),
            role_instructions: None,
        })
        .unwrap();

    service
        .start_turn(child.id, "child work".to_string())
        .await
        .unwrap();

    let view = test_session_view(&service, child.id).unwrap();
    assert!(
        view.runtime.compaction.is_none(),
        "55% of the window is below the child's 80% threshold"
    );
}
