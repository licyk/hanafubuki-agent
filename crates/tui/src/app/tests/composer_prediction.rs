use super::*;
use hanafubuki_agent_session_types::{
    AgentComposerPrediction, AgentGeneration, AgentSessionId, AgentTurnId,
};

#[test]
fn ghost_escape_is_claimed_before_backtrack_and_tab_only_edits_draft() {
    let mut harness = Harness::owned(vec![assistant_events("The answer")]);
    harness.pump_until_screen_shows("fixture-model");
    let begin = |h: &mut Harness| {
        let request = h
            .app
            .chat_widget
            .begin_composer_prediction(
                AgentSessionId::new(1),
                AgentTurnId::new(2),
                AgentGeneration::new(3),
            )
            .unwrap();
        h.app.chat_widget.composer_prediction_ready(
            request,
            Some(AgentComposerPrediction {
                request,
                candidates: vec!["Check the tests".into(), "Show changes".into()],
            }),
        );
        h.app.draw(&mut h.tui).unwrap();
        assert!(h.screen().contains("Check the tests"));
        assert!(h.app.chat_widget.composer_is_empty());
    };
    begin(&mut harness);
    harness.key(KeyCode::Esc);
    assert!(!harness.app.backtrack.is_primed());
    harness.app.draw(&mut harness.tui).unwrap();
    assert!(!harness.screen().contains("Check the tests"));
    harness.key(KeyCode::Esc);
    assert!(harness.app.backtrack.is_primed());
    harness.app.reset_backtrack();
    begin(&mut harness);
    harness.key(KeyCode::Tab);
    assert!(!harness.app.chat_widget.composer_is_empty());
    assert!(!harness.app.chat_widget.is_task_running());
    harness.app.draw(&mut harness.tui).unwrap();
    assert!(harness.screen().contains("Check the tests"));
    harness.key(KeyCode::Tab);
    harness.app.draw(&mut harness.tui).unwrap();
    assert!(harness.screen().contains("Show changes"));
}

#[test]
fn invisible_pending_prediction_cancels_without_swallowing_backtrack_escape() {
    let mut harness = Harness::owned(vec![assistant_events("The answer")]);
    harness.pump_until_screen_shows("fixture-model");
    let request = harness
        .app
        .chat_widget
        .begin_composer_prediction(
            AgentSessionId::new(1),
            AgentTurnId::new(2),
            AgentGeneration::new(3),
        )
        .unwrap();
    harness.key(KeyCode::Esc);
    assert!(harness.app.backtrack.is_primed());
    harness.app.chat_widget.composer_prediction_ready(
        request,
        Some(AgentComposerPrediction {
            request,
            candidates: vec!["Late prediction".into()],
        }),
    );
    harness.app.draw(&mut harness.tui).unwrap();
    assert!(!harness.screen().contains("Late prediction"));
    assert!(harness.app.chat_widget.composer_is_empty());
}
