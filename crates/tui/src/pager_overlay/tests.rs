// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

use super::*;
use insta::assert_snapshot;
use ratatui::backend::TestBackend;
use ratatui::Terminal;

fn paragraph_block(label: &str, lines: usize) -> Box<dyn Renderable> {
    let text = Text::from(
        (0..lines)
            .map(|i| Line::from(format!("{label}{i}")))
            .collect::<Vec<_>>(),
    );
    Box::new(Paragraph::new(text)) as Box<dyn Renderable>
}

#[test]
fn static_overlay_snapshot_basic() {
    // Prepare a static overlay with a few lines and a title
    let mut overlay = StaticOverlay::with_title(
        vec!["one".into(), "two".into(), "three".into()],
        "S T A T I C".to_string(),
    );
    let mut term = Terminal::new(TestBackend::new(40, 10)).expect("term");
    term.draw(|f| overlay.render(f.area(), f.buffer_mut()))
        .expect("draw");
    assert_snapshot!(term.backend());
}

#[test]
fn static_overlay_wraps_long_lines() {
    let mut overlay = StaticOverlay::with_title(
        vec![
            "a very long line that should wrap when rendered within a narrow pager overlay width"
                .into(),
        ],
        "S T A T I C".to_string(),
    );
    let mut term = Terminal::new(TestBackend::new(24, 8)).expect("term");
    term.draw(|f| overlay.render(f.area(), f.buffer_mut()))
        .expect("draw");
    assert_snapshot!(term.backend());
}

#[test]
fn pager_view_content_height_counts_renderables() {
    let pv = PagerView::new(
        vec![paragraph_block("a", 2), paragraph_block("b", 3)],
        "T".to_string(),
        0,
    );

    assert_eq!(pv.content_height(80), 5);
}

#[test]
fn help_closes_only_on_matching_release_over_the_visible_close_label() {
    use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    let mut help = StaticOverlay::with_title(
        (1..=50).map(|i| Line::from(format!("Row {i}"))).collect(),
        "Help".into(),
    );
    let area = Rect::new(8, 3, 32, 13);
    help.render(area, &mut Buffer::empty(area));
    let (button, _) = *help
        .controls
        .iter()
        .find(|(_, k)| k.parts().0 == KeyCode::Esc)
        .unwrap();
    let down = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: button.x,
        row: button.y,
        modifiers: KeyModifiers::NONE,
    };
    let up = MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        ..down
    };
    assert_eq!(help.mouse(down), None);
    assert_eq!(
        help.mouse(MouseEvent {
            column: button.right(),
            ..up
        }),
        None
    );
    assert_eq!(help.mouse(down), None);
    assert_eq!(
        help.mouse(MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            ..down
        }),
        None
    );
    assert_eq!(help.mouse(up), None);
    assert_eq!(help.mouse(down), None);
    assert_eq!(help.mouse(up), Some(KeyCode::Esc.into()));
    let height = help.view.last_content_height.unwrap();
    help.handle_key_event(KeyEvent::from(KeyCode::PageDown), area);
    assert_eq!(help.view.scroll_offset, height);
    for width in [0, 1, 3, 6, 15, 32, 40, 66, 120] {
        for height in 0..=8 {
            let rect = Rect::new(0, 1, width, height);
            help.render(rect, &mut Buffer::empty(rect));
            for (r, _) in &help.controls {
                assert_eq!(rect.intersection(*r), *r);
            }
            if rect.is_empty() {
                assert!(help.controls.is_empty());
            }
        }
    }
}
