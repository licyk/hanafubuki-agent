use super::*;

fn fixture() -> (ChatComposer, std::sync::mpsc::Receiver<AppEvent>) {
    let (tx, rx) = std::sync::mpsc::channel();
    (
        ChatComposer::new(
            true,
            crate::app_event::AppEventSender::new(tx),
            true,
            "Type a message".into(),
        ),
        rx,
    )
}

fn begin(composer: &mut ChatComposer) -> AgentComposerPredictionRequest {
    composer
        .begin_composer_prediction(
            AgentSessionId::new(1),
            AgentTurnId::new(2),
            AgentGeneration::new(3),
        )
        .unwrap()
}

fn complete(composer: &mut ChatComposer, request: AgentComposerPredictionRequest) {
    composer.composer_prediction_ready(
        request,
        Some(AgentComposerPrediction {
            request,
            candidates: vec!["Check the tests".into(), "Show changes".into()],
        }),
    );
}

#[test]
fn ghost_is_not_draft_and_tab_insert_cycles_without_submission() {
    let (mut composer, _) = fixture();
    let request = begin(&mut composer);
    complete(&mut composer, request);
    assert_eq!(
        composer.prediction_ghost().as_deref(),
        Some("Check the tests")
    );
    assert!(composer.current_text_with_pending().is_empty());
    let (result, _) = composer.handle_key_event(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert!(matches!(result, InputResult::None));
    assert_eq!(composer.current_text_with_pending(), "Check the tests");
    assert!(composer.prediction_ghost().is_none());
    let (result, _) = composer.handle_key_event(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert!(matches!(result, InputResult::None));
    assert_eq!(composer.current_text_with_pending(), "Show changes");
}

#[test]
fn edit_invalidates_inflight_prediction_and_rejects_late_result() {
    let (mut composer, rx) = fixture();
    let request = begin(&mut composer);
    composer.set_text_content("my draft".into());
    assert!(rx.try_iter().any(
        |event| matches!(event, AppEvent::ComposerPredictionCancel(value) if value == request)
    ));
    complete(&mut composer, request);
    assert!(composer.prediction_ghost().is_none());
    assert_eq!(composer.current_text_with_pending(), "my draft");
    composer.set_text_content(String::new());
    let request = begin(&mut composer);
    complete(&mut composer, request);
    let (result, _) = composer.handle_key_event(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
    assert!(matches!(result, InputResult::None));
    assert_eq!(composer.current_text_with_pending(), "Check the tests");
}

#[test]
fn pending_escape_cancels_request_but_is_not_claimed() {
    let (mut composer, rx) = fixture();
    let request = begin(&mut composer);
    assert!(!composer.handle_composer_prediction_key(
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        Instant::now()
    ));
    assert!(rx.try_iter().any(
        |event| matches!(event, AppEvent::ComposerPredictionCancel(value) if value == request)
    ));
    complete(&mut composer, request);
    assert!(composer.prediction_ghost().is_none());
}

#[test]
fn wide_ghost_still_shows_the_clickable_hint_inside_the_composer_width() {
    use ratatui::buffer::Buffer;
    use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    use ratatui::layout::Rect;

    let (mut composer, _) = fixture();
    let request = begin(&mut composer);
    composer.composer_prediction_ready(
        request,
        Some(AgentComposerPrediction {
            request,
            candidates: vec!["很长的一段预测内容".repeat(20)],
        }),
    );
    let area = Rect::new(0, 0, 44, 1);
    let mut buf = Buffer::empty(area);
    composer.render_prediction_row(area, &mut buf);
    let hint = composer.prediction_hint_rect().expect("hint fits");
    assert!(hint.right() <= area.right());

    let click = |kind| MouseEvent {
        kind,
        column: hint.x + 1,
        row: hint.y,
        modifiers: KeyModifiers::NONE,
    };
    assert!(composer.prediction_mouse(click(MouseEventKind::Down(MouseButton::Left))));
    assert!(composer.prediction_mouse(click(MouseEventKind::Up(MouseButton::Left))));
    assert!(composer.prediction_ghost().is_none());
}
