// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::*;
use crate::app_event::AppEventSender;

fn paint(composer: &ChatComposer, width: u16) -> (u16, String) {
    let height = composer.desired_height(width).min(27);
    let area = Rect::new(4, 30 - height, width, height);
    let mut buf = Buffer::empty(area);
    composer.render(area, &mut buf);
    let (x, y) = composer.cursor_pos(area).unwrap();
    assert!(area.contains((x, y).into()));
    let text = (area.top()..area.bottom())
        .map(|y| {
            (area.left()..area.right())
                .map(|x| buf[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    (y, text)
}

#[test]
fn completion_and_help_leave_the_editing_row_in_place() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut composer = ChatComposer::new(true, AppEventSender::new(tx), true, "Prompt".into());
    let y = paint(&composer, 100).0;
    composer.set_text_content("/mo".into());
    composer.sync_popups();
    let (command, menu) = paint(&composer, 100);
    assert_eq!(y, command, "{menu}");
    assert!(
        menu.contains("tab complete") && menu.contains("esc close"),
        "{menu}"
    );
    composer.set_text_content("".into());
    composer.footer_mode = FooterMode::ShortcutOverlay;
    let (guide, help) = paint(&composer, 100);
    assert_eq!(y, guide, "{help}");
    assert!(help.contains("esc close"));
}

#[test]
fn narrow_shell_keeps_actions_and_distinguishes_steering_from_queuing() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut composer = ChatComposer::new(true, AppEventSender::new(tx), true, "Prompt".into());
    composer.set_text_content("!pwd".into());
    composer.set_task_running(true);
    let (_, shell) = paint(&composer, 26);
    assert!(
        shell.contains("Shell") && shell.contains("enter run") && shell.contains("tab queue"),
        "{shell}"
    );
    assert!(composer.desired_height(26) <= 5, "{shell}");
    composer.set_text_content("next".into());
    let (_, msg) = paint(&composer, 56);
    assert!(
        msg.contains("enter steer") && msg.contains("tab queue"),
        "{msg}"
    );
    composer.set_compacting(true);
    let (_, held) = paint(&composer, 56);
    assert!(
        !held.contains("steer") && held.contains("enter queue"),
        "{held}"
    );
}

#[test]
fn pending_paste_moves_its_cancel_key_and_keeps_it_in_one_free_row() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut composer = ChatComposer::new(true, AppEventSender::new(tx), true, "Prompt".into());
    assert!(composer.paste_image_path("read.png"));
    let (_, screen) = paint(&composer, 15);
    assert!(
        screen.contains("Reading paste") && screen.contains("esc cancel"),
        "{screen}"
    );
    let area = Rect::new(4, 6, 15, 4);
    let mut buf = Buffer::empty(area);
    composer.render(area, &mut buf);
    let last = (area.x..area.right())
        .map(|x| buf[(x, area.bottom() - 1)].symbol())
        .collect::<String>();
    assert!(last.contains("esc cancel"), "{last}");
    assert!(composer.cancel_paste());
    assert!(!paint(&composer, 15).1.contains("esc cancel"));
}

#[test]
fn the_shortcut_overlay_scrolls_with_the_help_keys_and_the_wheel() {
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let mut composer = ChatComposer::new(
        true,
        AppEventSender::new(std::sync::mpsc::channel().0),
        false,
        "Ask Codex to do anything".to_string(),
    );
    let area = Rect::new(0, 0, 50, 14);
    let draw = |composer: &mut ChatComposer| -> String {
        let mut buf = Buffer::empty(area);
        composer.render(area, &mut buf);
        (0..area.height)
            .map(|y| {
                (0..area.width)
                    .map(|x| buf[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    composer.handle_key_event(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE));
    assert_eq!(composer.footer_mode(), FooterMode::ShortcutOverlay);
    let top = draw(&mut composer);
    assert!(top.contains("… more: /keymap"), "{top}");
    composer.handle_key_event(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE));
    let page = draw(&mut composer);
    assert_ne!(page, top, "Page Down scrolls the guide: {page}");
    assert_eq!(composer.footer_mode, FooterMode::ShortcutOverlay);
    composer.handle_key_event(KeyEvent::new(KeyCode::Home, KeyModifiers::NONE));
    assert_eq!(draw(&mut composer), top, "Home returns to the top");
    composer.scroll_shortcut_guide(KeyCode::Down);
    assert_ne!(draw(&mut composer), top, "Down scrolls one line");
    composer.handle_key_event(KeyEvent::new(KeyCode::Home, KeyModifiers::NONE));
    composer.scroll_shortcut_guide_by(true);
    assert_ne!(draw(&mut composer), top, "the wheel scrolls the guide");
    composer.scroll_shortcut_guide(KeyCode::End);
    let bottom = draw(&mut composer);
    composer.scroll_shortcut_guide(KeyCode::Up);
    let above = draw(&mut composer);
    assert_ne!(above, bottom, "Up immediately leaves the last page");
    for _ in 0..8 {
        composer.scroll_shortcut_guide_by(true);
    }
    composer.scroll_shortcut_guide(KeyCode::Up);
    assert_eq!(draw(&mut composer), above);
    composer.scroll_shortcut_guide(KeyCode::Down);
    assert_eq!(draw(&mut composer), bottom);
    composer.scroll_shortcut_guide_by(true);
    composer.scroll_shortcut_guide_by(false);
    let wheel_up = draw(&mut composer);
    composer.scroll_shortcut_guide(KeyCode::End);
    for _ in 0..3 {
        composer.scroll_shortcut_guide(KeyCode::Up);
    }
    assert_eq!(draw(&mut composer), wheel_up);
    let large = Rect::new(0, 0, 120, 80);
    composer.render(large, &mut Buffer::empty(large));
    assert_eq!(
        draw(&mut composer),
        top,
        "fitting the guide clears its offset"
    );
    composer.handle_key_event(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert_eq!(composer.footer_mode, FooterMode::ComposerEmpty);
    assert_eq!(
        composer.shortcut_scroll.get().offset,
        0,
        "closing resets the scroll"
    );
}
