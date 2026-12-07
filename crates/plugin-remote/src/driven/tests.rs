use super::Driven;

#[test]
fn a_driven_session_is_resumed_from_where_it_was_followed_to() {
    let mut driven = Driven::default();
    driven.drive(7);
    driven.advance(7, 12);
    assert_eq!(driven.entries(), vec![(7, 12)]);
}

/// The read loop moves the watermark with each live event, so a reconnect
/// resumes after what was already handed on: replaying it would show the same
/// turn twice.
#[test]
fn the_watermark_moves_forward_and_never_back() {
    let mut driven = Driven::default();
    driven.drive(3);
    driven.advance(3, 5);
    driven.advance(3, 4);
    assert_eq!(driven.entries(), vec![(3, 5)]);
}

/// A session nobody drives has no watermark to move: an event from before it
/// was taken over must not put it on the reconnect list.
#[test]
fn a_session_nobody_drives_is_not_added_by_an_event() {
    let mut driven = Driven::default();
    driven.advance(9, 4);
    assert!(driven.entries().is_empty());
}

/// A peer that no longer has the session drops it, so it is not retried on
/// every reconnect.
#[test]
fn a_forgotten_session_is_not_resumed_again() {
    let mut driven = Driven::default();
    driven.drive(2);
    driven.drive(4);
    driven.forget(2);
    assert_eq!(driven.entries(), vec![(4, 0)]);
}
