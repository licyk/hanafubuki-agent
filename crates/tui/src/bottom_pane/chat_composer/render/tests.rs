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
