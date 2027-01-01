use super::*;
use hanafubuki_agent_session_types::{
    AgentComposerPrediction, AgentGeneration, AgentSessionId, AgentTurnId,
};
use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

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

fn ready_prediction(harness: &mut Harness, candidates: &[&str]) {
    let request = harness
        .app
        .chat_widget
        .begin_composer_prediction(
            AgentSessionId::new(1),
            AgentTurnId::new(2),
            AgentGeneration::new(3),
        )
        .unwrap();
    harness.app.chat_widget.composer_prediction_ready(
        request,
        Some(AgentComposerPrediction {
            request,
            candidates: candidates.iter().map(|s| (*s).to_string()).collect(),
        }),
    );
    harness.app.draw(&mut harness.tui).unwrap();
}

fn hint_position(harness: &Harness) -> (u16, u16) {
    for (row, line) in harness.screen().lines().enumerate() {
        if let Some(col) = line.find("[Tab/") {
            return (col as u16, row as u16);
        }
    }
    panic!("hint row on screen:\n{}", harness.screen());
}

fn mouse(harness: &mut Harness, kind: MouseEventKind, column: u16, row: u16) {
    assert!(harness.app.handle_event(
        &mut harness.tui,
        crate::app_event::AppEvent::Mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        })
    ));
    harness.app.draw(&mut harness.tui).unwrap();
}

#[test]
fn clicking_the_hint_accepts_cycles_and_cancels_when_released_away() {
    let mut harness = Harness::owned(vec![assistant_events("The answer")]);
    harness.pump_until_screen_shows("fixture-model");
    ready_prediction(&mut harness, &["Check the tests", "Show changes"]);

    let (col, row) = hint_position(&harness);
    mouse(&mut harness, MouseEventKind::Moved, col, row);
    // Hovering over the hint highlights its cells (removes DIM).
    let screen = harness.tui.terminal.backend().vt100().screen();
    let cell = screen.cell(row, col).unwrap();
    assert!(!cell.dim(), "hovered hint is not dimmed: {cell:?}");

    // Press and drag away before release: the prediction is neither accepted nor dismissed.
    mouse(
        &mut harness,
        MouseEventKind::Down(MouseButton::Left),
        col,
        row,
    );
    mouse(
        &mut harness,
        MouseEventKind::Drag(MouseButton::Left),
        col,
        0,
    );
    mouse(&mut harness, MouseEventKind::Up(MouseButton::Left), col, 0);
    assert!(harness.app.chat_widget.composer_is_empty());
    assert!(harness.screen().contains("Check the tests"));

    // A full click inserts the first candidate without submitting it.
    let (col, row) = hint_position(&harness);
    mouse(
        &mut harness,
        MouseEventKind::Down(MouseButton::Left),
        col,
        row,
    );
    mouse(
        &mut harness,
        MouseEventKind::Up(MouseButton::Left),
        col,
        row,
    );
    assert!(!harness.app.chat_widget.composer_is_empty());
    assert!(!harness.app.chat_widget.is_task_running());
    assert!(harness.screen().contains("Check the tests"));

    // Pressing Tab cycles to the alternative, and Tab again wraps around.
    harness.key(KeyCode::Tab);
    harness.app.draw(&mut harness.tui).unwrap();
    assert!(harness.screen().contains("Show changes"));
}

#[test]
fn clicking_transcript_keeps_prediction_while_dialogs_and_focus_loss_clear_it() {
    let mut harness = Harness::owned(vec![assistant_events("The answer")]);
    harness.pump_until_screen_shows("fixture-model");
    ready_prediction(&mut harness, &["Check the tests"]);

    // Click on the transcript above the composer and on empty screen area.
    mouse(&mut harness, MouseEventKind::Down(MouseButton::Left), 3, 1);
    mouse(&mut harness, MouseEventKind::Up(MouseButton::Left), 3, 1);
    assert!(
        harness.screen().contains("Check the tests"),
        "prediction kept after transcript click:\n{}",
        harness.screen()
    );

    // The hint is still live after that click.
    let (col, row) = hint_position(&harness);
    mouse(
        &mut harness,
        MouseEventKind::Down(MouseButton::Left),
        col,
        row,
    );
    mouse(
        &mut harness,
        MouseEventKind::Up(MouseButton::Left),
        col,
        row,
    );
    assert!(!harness.app.chat_widget.composer_is_empty());

    // Losing composer focus (switching panes) clears the prediction.
    harness.key_with(KeyCode::Char('u'), KeyModifiers::CONTROL);
    harness.app.draw(&mut harness.tui).unwrap();
    assert!(
        harness.app.chat_widget.composer_is_empty(),
        "draft cleared: {}",
        harness.screen()
    );
    ready_prediction(&mut harness, &["Check the tests"]);
    harness.app.chat_widget.set_input_focus(false);
    harness.app.draw(&mut harness.tui).unwrap();
    assert!(!harness.screen().contains("Check the tests"));
}

#[test]
fn opening_a_dialog_clears_a_ready_prediction() {
    let mut harness = Harness::owned(vec![assistant_events("The answer")]);
    harness.pump_until_screen_shows("fixture-model");
    ready_prediction(&mut harness, &["Check the tests"]);
    assert!(harness.screen().contains("Check the tests"));
    harness.key(KeyCode::Char('?'));
    harness.app.draw(&mut harness.tui).unwrap();
    assert!(!harness.screen().contains("Check the tests"));
}
