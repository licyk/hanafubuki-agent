//! A turn compacts at the session's threshold of the window it runs in. What
//! the Provider counted is that context's size; the Agent's own estimate
//! covers only what the count does not.

use super::*;

/// The window and threshold a `deepseek-v4.1-flash` route reports, as the
/// session that compacted at 55% recorded them.
fn wide_config() -> AgentSessionConfig {
    AgentSessionConfig {
        context_window_tokens: Some(1_048_576),
        ..config()
    }
}

/// A Provider that counts 55% of a window at the session's 80% threshold
/// has not reached it, so the turn must not compact: the recorded session it
/// reproduces compacted here because the estimate overran the count.
#[tokio::test]
async fn a_reported_count_below_the_threshold_does_not_compact() {
    let model = ScriptedModel::new([
        tool_response_with_usage(583_807),
        response("answer", "done", 583_807),
    ]);
    let service = AgentService::new(
        Arc::new(model.clone()),
        FakeTools::new([]).await.registries(),
    );
    let session = service.create_session(wide_config()).unwrap();

    service
        .start_turn(session.id, "work".to_string())
        .await
        .unwrap();
    let view = test_session_view(&service, session.id).unwrap();
    assert!(
        view.runtime.compaction.is_none(),
        "55% of the window is below the 80% threshold, so nothing compacts"
    );
}
