use super::*;
use crate::app::workspace::pane_motion::SLIDE_DURATION;

#[test]
fn center_uses_remaining_space_and_reverses_from_the_last_frame() {
    let mut dock = CenterDock {
        open: true,
        focused: true,
        ..Default::default()
    };
    let screen = Rect::new(0, 0, 86, 24);
    let start = Instant::now();
    assert!(dock.layout(screen, start).1);
    let (chat, _) = dock.layout(screen, start + SLIDE_DURATION / 2);
    assert!(chat.width > 48 && chat.width < 86);
    dock.open = false;
    assert_eq!(dock.layout(screen, start + SLIDE_DURATION / 2).0, chat);
    assert_eq!(dock.layout(screen, start + SLIDE_DURATION * 2).0, screen);
    dock.open = true;
    dock.layout(screen, start + SLIDE_DURATION * 3);
    assert_eq!(dock.layout(screen, start + SLIDE_DURATION * 4).0.width, 48);
    assert_eq!(
        dock.layout(Rect::new(0, 0, 85, 24), start + SLIDE_DURATION * 5)
            .0
            .width,
        0
    );
}
