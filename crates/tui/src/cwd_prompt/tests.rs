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

#[test]
fn wrapped_paths_are_selectable_and_a_press_cannot_cross_directories() {
    use ratatui::crossterm::event::{
        MouseButton::Left,
        MouseEventKind::{Down, Up},
    };
    let mut prompt = CwdPrompt::new(
        "/work/这里/with a long name".into(),
        "/work/there/another name".into(),
    );
    let area = Rect::new(4, 7, 32, 15);
    let mut hover = Vec::new();
    let mut buf = Buffer::empty(area);
    prompt.render(area, &mut buf, &mut hover);
    let [first, second, ..] = hover.as_slice() else {
        panic!("both choices should be visible");
    };
    assert!(first.height > 1 && second.height > 1);
    let click = |kind, rect: Rect| MouseEvent {
        kind,
        column: rect.x + 1,
        row: rect.bottom() - 1,
        modifiers: KeyModifiers::NONE,
    };
    assert_eq!(prompt.mouse_key(click(Down(Left), *first)), None);
    assert_eq!(prompt.mouse_key(click(Up(Left), *second)), None);
    assert_eq!(prompt.mouse_key(click(Down(Left), *first)), None);
    let key = prompt.mouse_key(click(Up(Left), *first)).unwrap();
    assert_eq!(prompt.handle_key(key), Some(Some(CwdChoice::Current)));
}

#[test]
fn footer_changes_the_choice_then_confirms_or_cancels_only_on_release() {
    use ratatui::crossterm::event::{MouseButton::Left, MouseEvent, MouseEventKind::*};
    let mut prompt = CwdPrompt::new("here".into(), "there".into());
    let area = Rect::new(0, 0, 72, 12);
    let event = |kind, rect: Rect| MouseEvent {
        kind,
        column: rect.right() - 1,
        row: rect.y,
        modifiers: KeyModifiers::NONE,
    };
    let draw = |prompt: &CwdPrompt, area| {
        let mut hover = Vec::new();
        prompt.render(area, &mut Buffer::empty(area), &mut hover);
        hover
    };
    let controls = draw(&prompt, area);
    let [_, _, _, choose, confirm, cancel] = controls.as_slice() else {
        panic!("missing controls")
    };
    assert_eq!(prompt.mouse_key(event(Down(Left), *confirm)), None);
    draw(&prompt, Rect::new(0, 0, 1, 1));
    assert_eq!(prompt.mouse_key(event(Up(Left), *confirm)), None);
    draw(&prompt, area);
    assert_eq!(prompt.mouse_key(event(Down(Left), *cancel)), None);
    assert_eq!(prompt.mouse_key(event(Drag(Left), *confirm)), None);
    assert_eq!(prompt.mouse_key(event(Up(Left), *cancel)), None);
    for (rect, expected) in [
        (*choose, None),
        (*confirm, Some(Some(CwdChoice::Current))),
        (*cancel, Some(None)),
    ] {
        assert_eq!(prompt.mouse_key(event(Down(Left), rect)), None);
        draw(&prompt, area);
        let key = prompt.mouse_key(event(Up(Left), rect)).unwrap();
        assert_eq!(prompt.handle_key(key), expected);
        assert_eq!(prompt.mouse_key(event(Up(Left), rect)), None);
    }
}
