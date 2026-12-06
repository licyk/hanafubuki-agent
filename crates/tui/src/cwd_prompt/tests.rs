use super::*;
use ratatui::crossterm::event::KeyModifiers;

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

/// The session's own directory is what the prompt starts on, since it is
/// the one the resumed session worked in.
#[test]
fn enter_takes_the_sessions_directory_without_a_move() {
    let mut prompt = CwdPrompt::new("/work/here".to_string(), "/work/there".to_string());
    assert_eq!(
        prompt.handle_key(key(KeyCode::Enter)),
        Some(Some(CwdChoice::Session))
    );
}

#[test]
fn an_arrow_moves_to_the_launch_directory_and_enter_takes_it() {
    let mut prompt = CwdPrompt::new("/work/here".to_string(), "/work/there".to_string());
    assert_eq!(prompt.handle_key(key(KeyCode::Up)), None);
    assert_eq!(
        prompt.handle_key(key(KeyCode::Enter)),
        Some(Some(CwdChoice::Current))
    );
}

/// Esc dismisses it without a move, which the caller tells apart from no
/// answer yet.
#[test]
fn escape_answers_that_no_directory_was_chosen() {
    let mut prompt = CwdPrompt::new("/work/here".to_string(), "/work/there".to_string());
    assert_eq!(prompt.handle_key(key(KeyCode::Esc)), Some(None));
}

/// Text is not taken, so a message typed into the prompt cannot be lost.
#[test]
fn keys_that_are_not_the_prompts_are_ignored() {
    let mut prompt = CwdPrompt::new("/work/here".to_string(), "/work/there".to_string());
    assert_eq!(prompt.handle_key(key(KeyCode::Char('a'))), None);
    assert_eq!(
        prompt.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL)),
        None
    );
}
