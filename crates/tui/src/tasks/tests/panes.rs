use super::*;
use crate::split_pane::Resize;
use ratatui::crossterm::event::{MouseButton, MouseEventKind};

#[test]
fn resizing_prefers_the_chosen_columns_across_sections_and_narrow_layouts() {
    let mut tasks = fixture();
    screen_at(&mut tasks, 76, 20);
    assert!(!tasks.can_resize());
    screen_at(&mut tasks, 77, 20);
    assert!(tasks.can_resize());
    screen_at(&mut tasks, 78, 20);
    assert!(tasks.can_resize());
    screen(&mut tasks);
    let divider = tasks.divider.region().unwrap();
    let from = Rect {
        x: divider.x + 2,
        ..divider
    };
    tasks.mouse(pointer(MouseEventKind::Down(MouseButton::Left), from));
    tasks.mouse(pointer(MouseEventKind::Drag(MouseButton::Left), from));
    screen(&mut tasks);
    assert_eq!(tasks.divider.region(), Some(divider));
    let to = Rect {
        x: from.x + 9,
        ..from
    };
    assert!(tasks
        .mouse(pointer(MouseEventKind::Up(MouseButton::Left), to))
        .is_none());
    assert!(!tasks.divider.dragging());
    screen(&mut tasks);
    assert_eq!(tasks.divider.region().unwrap().x, divider.x + 9);
    press(&mut tasks, KeyCode::Right);
    screen_at(&mut tasks, 50, 16);
    assert!(!tasks.divider.adjust(Resize::Left));
    screen(&mut tasks);
    assert_eq!(tasks.divider.region().unwrap().x, divider.x + 9);
    tasks.divider.adjust(Resize::Equal);
    screen(&mut tasks);
    assert!(tasks.screen.list.width.abs_diff(tasks.screen.details.width) <= 1);
    tasks.mouse(pointer(
        MouseEventKind::Down(MouseButton::Left),
        tasks.divider.region().unwrap(),
    ));
    press(&mut tasks, KeyCode::Char('?'));
    let help = screen(&mut tasks);
    assert!(!tasks.can_resize() && !tasks.divider.dragging());
    assert!(help.contains("Divider left"), "{help}");
    press(&mut tasks, KeyCode::Esc);
    screen(&mut tasks);
    assert!(tasks.can_resize());
    press(&mut tasks, KeyCode::Char('x'));
    screen(&mut tasks);
    assert!(!tasks.can_resize());
}

#[test]
fn a_reordered_task_and_a_dragged_button_are_not_clicks() {
    let mut tasks = fixture();
    screen(&mut tasks);
    let row = |tasks: &Tasks, i| {
        tasks
            .screen
            .hits
            .iter()
            .find(|(_, t)| *t == Target::Row(i))
            .unwrap()
            .0
    };
    let second = row(&tasks, 1);
    tasks.mouse(pointer(MouseEventKind::Down(MouseButton::Left), second));
    let mut view = tasks.view.clone().unwrap();
    view.tasks.agents.swap(0, 1);
    tasks.ingest(Ok(view));
    screen(&mut tasks);
    let first = row(&tasks, 0);
    assert!(tasks
        .mouse(pointer(MouseEventKind::Up(MouseButton::Left), first))
        .is_none());
    assert_eq!(tasks.selected(), 1);
    let open = tasks
        .screen
        .hits
        .iter()
        .find(|(_, t)| *t == Target::Primary)
        .unwrap()
        .0;
    tasks.mouse(pointer(MouseEventKind::Down(MouseButton::Left), open));
    tasks.mouse(pointer(MouseEventKind::Drag(MouseButton::Left), first));
    assert!(tasks
        .mouse(pointer(MouseEventKind::Up(MouseButton::Left), open))
        .is_none());
    assert_eq!(tasks.selected(), 1);
    let mut view = tasks.view.clone().unwrap();
    screen_at(&mut tasks, 32, 12);
    press(&mut tasks, KeyCode::Enter);
    assert!(tasks.in_details);
    view.tasks.agents.clear();
    tasks.ingest(Ok(view));
    screen(&mut tasks);
    assert!(!tasks.in_details && !tasks.divider.visible());
}

use crate::motion::{SLIDE_DURATION, SLIDE_FRAME};
use std::time::Instant;

fn frame(tasks: &mut Tasks, prev: &Buffer, at: Instant) -> Buffer {
    let mut buf = Buffer::empty(prev.area);
    tasks.prepare_frame(buf.area, at, Some(prev));
    tasks.render_frame(buf.area, &mut buf, 202_000);
    buf
}

#[test]
fn quiet_details_slide_once_and_retain_the_lists_and_keys_on_the_way_out() {
    let mut tasks = fixture();
    for agent in &mut tasks.view.as_mut().unwrap().tasks.agents {
        agent.status = AgentSubagentState::Idle;
    }
    let now = Instant::now();
    let blank = Buffer::empty(Rect::new(0, 0, 120, 24));
    let first = frame(&mut tasks, &blank, now);
    let list = tasks.screen.list;
    assert_eq!(list, tasks.screen.body);
    assert!(tasks.screen.details.is_empty());
    assert_eq!(tasks.next_frame(), Some(SLIDE_FRAME));
    let half = frame(&mut tasks, &first, now + SLIDE_DURATION / 2);
    let middle = tasks.screen.list;
    assert!(middle.width < list.width && tasks.screen.details.width > 0);
    assert_eq!((middle.y, middle.height), (list.y, list.height));
    assert!(!tasks.can_resize());
    let end = frame(&mut tasks, &half, now + SLIDE_DURATION);
    assert!(tasks.screen.list.width < middle.width && tasks.can_resize());
    assert_eq!(tasks.next_frame(), None);
    press(&mut tasks, KeyCode::Down);
    let selected = frame(&mut tasks, &end, now + SLIDE_DURATION);
    assert_eq!(tasks.next_frame(), None);
    assert!(tasks.start_leaving());
    let leave = frame(&mut tasks, &selected, now + SLIDE_DURATION);
    assert!(!tasks.can_resize() && tasks.hover_targets().next().is_none());
    assert!(press(&mut tasks, KeyCode::Enter).is_none());
    let last = frame(&mut tasks, &leave, now + SLIDE_DURATION * 2);
    assert!(tasks.finished());
    assert_eq!(tasks.next_frame(), None);
    assert_eq!(first.area, last.area);
}

#[test]
fn narrow_details_and_output_reverse_without_waiting_for_another_read() {
    let mut tasks = fixture();
    press(&mut tasks, KeyCode::Right);
    let now = Instant::now();
    let blank = Buffer::empty(Rect::new(0, 0, 50, 16));
    let first = frame(&mut tasks, &blank, now);
    assert!(tasks.motion.list.moving());
    let mid = frame(&mut tasks, &first, now + SLIDE_DURATION / 2);
    let list = frame(&mut tasks, &mid, now + SLIDE_DURATION);
    assert_eq!(tasks.screen.list, tasks.screen.body);
    let now = now + SLIDE_DURATION;
    press(&mut tasks, KeyCode::Enter);
    let first = frame(&mut tasks, &list, now);
    let mid = frame(&mut tasks, &first, now + SLIDE_DURATION / 2);
    let width = tasks.screen.details.width;
    assert!(width > 0 && width < tasks.screen.body.width);
    press(&mut tasks, KeyCode::Esc);
    let back = frame(&mut tasks, &mid, now + SLIDE_DURATION / 2);
    assert!(tasks.motion.details.closing());
    assert_eq!(tasks.screen.list.width + width, tasks.screen.body.width);
    press(&mut tasks, KeyCode::Enter);
    let reverse = frame(&mut tasks, &back, now + SLIDE_DURATION / 2);
    assert_eq!(tasks.screen.details.width, width);
    let now = now + SLIDE_DURATION * 2;
    let details = frame(&mut tasks, &reverse, now);
    let Some(TaskAction::ReadOutput(mut read)) = press(&mut tasks, KeyCode::Enter) else {
        panic!()
    };
    let first = frame(&mut tasks, &details, now);
    let mid = frame(&mut tasks, &first, now + SLIDE_DURATION / 2);
    assert!(tasks.motion.output.moving() && tasks.screen.details.width > 0);
    press(&mut tasks, KeyCode::Esc);
    assert_eq!(
        read.cancelled.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Closed)
    );
    assert!(tasks
        .output_page(read.id, Ok(Some(output_chunk(&read, "late"))))
        .is_none());
    let back = frame(&mut tasks, &mid, now + SLIDE_DURATION / 2);
    assert!(tasks.motion.output.closing() && tasks.in_details && tasks.output.is_none());
    let _ = frame(&mut tasks, &back, now + SLIDE_DURATION * 2);
    assert!(!tasks.motion.moving());
    assert_eq!(tasks.screen.details, tasks.screen.body);
}

#[test]
fn dragging_the_divider_keeps_the_same_fragment_of_a_long_assignment_in_view() {
    let mut tasks = fixture();
    let long = (0..300).map(|n| format!("片段{n:03} ")).collect::<String>();
    tasks
        .view
        .as_mut()
        .unwrap()
        .details
        .get_mut(&AgentSessionId::new(2))
        .unwrap()
        .task = long;
    let mut buf = Buffer::empty(Rect::new(0, 0, 164, 14));
    let mut first_detail = |tasks: &mut Tasks| {
        tasks.render(buf.area, &mut buf, 123);
        row_text(&buf, tasks.screen.details)
    };
    first_detail(&mut tasks);
    press(&mut tasks, KeyCode::PageDown);
    press(&mut tasks, KeyCode::PageDown);
    let initial = first_detail(&mut tasks);
    let first = initial.split_whitespace().next().unwrap();
    assert!(first.starts_with("片段"), "{initial}");
    for _ in 0..8 {
        tasks.divider.adjust(Resize::Right);
        assert!(first_detail(&mut tasks).contains(first));
    }
    for _ in 0..8 {
        tasks.divider.adjust(Resize::Left);
        first_detail(&mut tasks);
    }
    assert_eq!(first_detail(&mut tasks), initial);
}
#[test]
fn a_tiny_task_header_keeps_the_active_section_and_its_target() {
    let mut tasks = fixture();
    screen_at(&mut tasks, 15, 12);
    press(&mut tasks, KeyCode::Right);
    let text = screen_at(&mut tasks, 15, 12);
    assert_eq!(text.lines().nth(1), Some("Terminals 1"), "{text}");
    let tabs = tasks
        .screen
        .hits
        .iter()
        .filter(|(rect, _)| rect.y == 1)
        .collect::<Vec<_>>();
    assert!(matches!(
        tabs.as_slice(),
        [(_, Target::Key(KeyCode::Right))]
    ));
    let text = screen_at(&mut tasks, 32, 12);
    assert!(
        text.contains("Agents (2)") && text.contains("Terminals (1)"),
        "{text}"
    );
}
