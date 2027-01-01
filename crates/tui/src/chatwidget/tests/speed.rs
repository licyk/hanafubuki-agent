//! The `token-speed` item: the generation speed the response's commit
//! reports reaches the status line.

use super::chat;
use crate::agent_bridge::TurnUpdate;

#[test]
fn a_finished_response_puts_its_speed_on_the_status_line_when_configured() {
    let (mut chat, _events) = chat();
    chat.handle_turn_update(TurnUpdate::TokenSpeed {
        tokens: 100,
        generation_millis: 2_000,
    });
    let speed = chat
        .appearance
        .values()
        .token_speed
        .expect("the response gave a speed");
    assert!((speed - 50.0).abs() < f64::EPSILON, "{speed}");

    chat.handle_turn_update(TurnUpdate::TokenSpeed {
        tokens: 0,
        generation_millis: 2_000,
    });
    chat.handle_turn_update(TurnUpdate::TokenSpeed {
        tokens: 500,
        generation_millis: 0,
    });
    let unchanged = chat
        .appearance
        .values()
        .token_speed
        .expect("keeps the last measured speed");
    assert!((unchanged - 50.0).abs() < f64::EPSILON);

    // The item is off by default: the status line does not carry it.
    assert!(!chat
        .appearance
        .status_line_items()
        .iter()
        .any(|item| item == "token-speed"));
}
