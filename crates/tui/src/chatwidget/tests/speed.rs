//! The `token-speed` item's clock: the last response's output tokens over
//! the time from its first output token to its message's end.

use std::time::{Duration, Instant};

use super::super::speed::SpeedClock;
use super::chat;
use crate::test_support::MESSAGE_ID;

#[test]
fn the_speed_is_output_tokens_over_the_generation_time() {
    let mut clock = SpeedClock::default();
    let start = Instant::now();
    // A delta starts the generation clock; later deltas do not restart it.
    clock.output_token("g", start);
    clock.output_token("g", start + Duration::from_millis(500));
    clock.message_completed(start + Duration::from_secs(2));
    // 120 tokens over 2 seconds: 60 tok/s.
    assert_eq!(clock.usage(1_000, 120), Some(60.0));
}

#[test]
fn a_step_with_nothing_generated_or_no_tokens_has_no_speed() {
    let mut clock = SpeedClock::default();
    let start = Instant::now();
    // No delta at all: nothing to measure.
    clock.message_completed(start);
    assert_eq!(clock.usage(1_000, 120), None);
    // A delta and no time passed: no speed is invented.
    clock.output_token("g", start);
    clock.message_completed(start);
    assert_eq!(clock.usage(1_000, 120), None);
    // A response that reported no output tokens.
    clock.output_token("g", start);
    clock.message_completed(start + Duration::from_secs(1));
    assert_eq!(clock.usage(1_000, 0), None);
    // An empty delta is not an output token: nothing starts the clock.
    clock.output_token("", start);
    clock.message_completed(start + Duration::from_secs(1));
    assert_eq!(clock.usage(1_000, 120), None);
}

#[test]
fn a_refresh_of_the_same_usage_keeps_the_speed_it_gave() {
    let mut clock = SpeedClock::default();
    let start = Instant::now();
    clock.output_token("g", start);
    clock.message_completed(start + Duration::from_secs(1));
    assert_eq!(clock.usage(1_000, 50), Some(50.0));
    // A later refresh with the same total output is not a new response's.
    clock.output_token("g", start);
    clock.message_completed(start + Duration::from_secs(1));
    assert_eq!(
        clock.usage(1_000, 99),
        Some(50.0),
        "a stale usage is ignored"
    );
    // The next commit's usage gives the next speed.
    assert_eq!(clock.usage(1_100, 30), Some(30.0));
}

#[test]
fn a_new_turn_does_not_measure_from_an_unfinished_steps_token() {
    let mut clock = SpeedClock::default();
    let start = Instant::now();
    // A step streamed a token and never ended; the next turn starts.
    clock.output_token("g", start);
    clock.reset();
    assert_eq!(clock.usage(1_000, 50), None);
    // The new turn's own first token starts its clock.
    clock.output_token("g", start + Duration::from_secs(10));
    clock.message_completed(start + Duration::from_secs(11));
    assert_eq!(clock.usage(1_100, 40), Some(40.0));
}

#[test]
fn a_finished_response_puts_its_speed_on_the_status_line_when_configured() {
    let (mut chat, _events) = chat();
    // The clock is the event times the turn delivers, not the wall clock.
    let start = Instant::now();
    chat.observe_output_token_at("g", start);
    chat.message_completed_at(MESSAGE_ID, start + Duration::from_millis(20));
    chat.update_token_speed(Some((1_000, 100)));
    let speed = chat
        .appearance
        .values()
        .token_speed
        .expect("the response gave a speed");
    assert!(speed > 0.0 && speed.is_finite(), "{speed}");
    // The item is off by default: the status line does not carry it.
    assert!(!chat
        .appearance
        .status_line_items()
        .iter()
        .any(|item| item == "token-speed"));
}
