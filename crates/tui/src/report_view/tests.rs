use super::*;
use ratatui::crossterm::event::{KeyModifiers, MouseButton};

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
    let close = view
        .geometry
        .borrow()
        .hits
        .iter()
        .find(|(_, a)| *a == Control::Close)
        .unwrap()
        .0;
    assert_eq!(close.y, 8);
    assert!(buffer[(2, close.y)].modifier.contains(Modifier::BOLD));
    assert!(buffer[(6, close.y)].modifier.contains(Modifier::DIM));
    let mouse = |kind, column, row| MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    view.pointer_key(mouse(MouseEventKind::Down(MouseButton::Left), 10, 4));
    assert_eq!(view.tab, 0);
    view.pointer_key(mouse(MouseEventKind::Up(MouseButton::Left), 10, 4));
    assert_eq!(view.tab, 1);
    view.render(area, &mut buffer);
    view.pointer_key(mouse(MouseEventKind::ScrollDown, 12, 6));
    assert_eq!(view.selected.get(), 3);
    view.handle_key_event(KeyEvent::from(KeyCode::End));
    view.render(area, &mut buffer);
    assert_eq!(view.geometry.borrow().copy, "项目 14");
    view.pointer_key(mouse(MouseEventKind::Down(MouseButton::Left), 3, close.y));
    view.pointer_key(mouse(MouseEventKind::Up(MouseButton::Left), 3, close.y));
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

#[test]
fn the_report_uses_its_measured_height_and_rejects_a_click_across_reflow() {
    let mut view = ReportView::new(
        "status",
        vec![
            ReportPage::lines("First", vec!["hello 👋 中文".into()]),
            ReportPage::lines("Next", vec!["world".into()]),
        ],
        AppEventSender::new(std::sync::mpsc::channel().0),
    );
    let req = view.desired_height(16);
    assert!(req > view.desired_height(120));
    let show = |view: &ReportView, w, h| {
        let rect = Rect::new(11, 4, w, h);
        view.render(rect, &mut Buffer::empty(rect));
    };
    show(&view, 16, req);
    let area = view.geometry.borrow().body;
    assert_eq!(area.height, 1);
    let old_copy = view
        .geometry
        .borrow()
        .hits
        .iter()
        .find(|(_, act)| *act == Control::Copy)
        .unwrap()
        .0;
    let mut targets = vec![];
    view.hover_targets(&mut targets);
    assert!(targets.contains(&old_copy));
    let event = |kind| MouseEvent {
        kind,
        column: old_copy.x,
        row: old_copy.y,
        modifiers: KeyModifiers::NONE,
    };
    assert!(view
        .pointer_key(event(MouseEventKind::Down(MouseButton::Left)))
        .is_none());
    show(&view, 120, req);
    assert!(view
        .pointer_key(event(MouseEventKind::Up(MouseButton::Left)))
        .is_none());
    assert_eq!(view.tab, 0);
    assert!(!view.complete);
    for (w, h) in [(1, 1), (0, 1), (1, 0)] {
        show(&view, w, h);
        assert!(view.geometry.borrow().hits.is_empty());
    }
}
#[test]
fn narrow_tabs_keep_the_selected_report_without_a_half_drawn_neighbor() {
    let mut view = ReportView::new(
        "status",
        ["Overview", "Configuration", "Session"]
            .map(|title| ReportPage::lines(title, vec![title.into()]))
            .into(),
        AppEventSender::new(std::sync::mpsc::channel().0),
    );
    let render = |view: &ReportView, width| {
        let area = Rect::new(5, 2, width, 9);
        let mut buffer = Buffer::empty(area);
        view.render(area, &mut buffer);
        let labels = view
            .geometry
            .borrow()
            .hits
            .iter()
            .filter(|(rect, _)| rect.y == area.y + 1)
            .filter_map(|(rect, action)| {
                let Control::Tab(index) = action else {
                    return None;
                };
                let label = (rect.x..rect.right())
                    .map(|x| buffer[(x, rect.y)].symbol())
                    .collect::<String>();
                Some((*index, label.trim().to_string()))
            })
            .collect::<Vec<_>>();
        labels
    };
    assert_eq!(
        render(&view, 32),
        [
            (0, "Overview".into()),
            (1, "Configuration".into()),
            (2, "Session".into())
        ]
    );
    assert_eq!(render(&view, 15), [(0, "Overview".into())]);
    view.handle_key_event(KeyEvent::from(KeyCode::Tab));
    assert_eq!(render(&view, 15), [(1, "Configuration".into())]);
    view.handle_key_event(KeyEvent::from(KeyCode::Tab));
    assert_eq!(render(&view, 15), [(2, "Session".into())]);
    assert_eq!(render(&view, 34).len(), 3);
}
