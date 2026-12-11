use super::*;
use ratatui::crossterm::event::KeyModifiers;

#[test]
fn only_the_open_request_accepts_its_pages_and_pointer_uses_painted_geometry() {
    let tx = AppEventSender::new(std::sync::mpsc::channel().0);
    let id = uuid::Uuid::new_v4();
    let mut view = ReportView::pending("context", id, tx);
    assert!(view
        .take_command_reply(CommandReply::Report(uuid::Uuid::new_v4(), vec![]))
        .is_some());
    let pages = vec![
        ReportPage::lines("请求", vec!["first".into()]),
        ReportPage::lines(
            "缓存",
            (0..15).map(|n| Line::from(format!("项目 {n}"))).collect(),
        ),
    ];
    assert!(view
        .take_command_reply(CommandReply::Report(id, pages))
        .is_none());
    let area = Rect::new(2, 3, 40, 7);
    let mut buffer = Buffer::empty(area);
    view.render(area, &mut buffer);
    use ratatui::style::Modifier;
    assert!(buffer[(2, 9)].modifier.contains(Modifier::BOLD));
    assert!(buffer[(6, 9)].modifier.contains(Modifier::DIM));
    let mouse = |kind, column, row| MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    view.pointer_key(mouse(MouseEventKind::Down(MouseButton::Left), 10, 4));
    assert_eq!(view.tab, 1);
    view.render(area, &mut buffer);
    view.pointer_key(mouse(MouseEventKind::ScrollDown, 12, 6));
    assert_eq!(view.selected.get(), 4);
    view.handle_key_event(KeyEvent::from(KeyCode::End));
    view.render(area, &mut buffer);
    assert_eq!(view.geometry.borrow().copy, "项目 14");
    view.pointer_key(mouse(MouseEventKind::Down(MouseButton::Left), 3, 9));
    assert!(view.is_complete());
}

#[test]
fn a_long_diff_line_pans_and_keeps_its_whole_value_for_copy() {
    let source = "+0123456789ABCDEFGHIJK";
    let mut view = ReportView::new(
        "diff",
        vec![ReportPage::lines("", vec![source.into()])],
        AppEventSender::new(std::sync::mpsc::channel().0),
    );
    let area = Rect::new(0, 0, 10, 4);
    let mut buffer = Buffer::empty(area);
    view.render(area, &mut buffer);
    for _ in 0..3 {
        view.handle_key_event(KeyEvent::from(KeyCode::Right));
    }
    view.render(area, &mut buffer);
    assert_eq!(buffer[(9, 1)].symbol(), "K");
    assert_eq!(view.geometry.borrow().copy, source);
}
