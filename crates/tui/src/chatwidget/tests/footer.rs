//! What a click on a footer count opens, and what it leaves alone.

use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use super::{chat, screen};
use crate::app::WorkspaceEvent;
use crate::app_event::{AgentCommand, AppEvent, Op};
use crate::appearance::SideItem;
use crate::tasks::{Section, TasksEvent};

/// A click with the left button at `column`, `row`.
fn click(column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        modifiers: ratatui::crossterm::event::KeyModifiers::NONE,
    }
}

/// Gives `chat`'s footer one count at `rect`.
fn place(chat: &mut crate::chatwidget::ChatWidget, rect: Rect, item: SideItem) {
    chat.set_footer_hits_for_test(vec![(rect, item)]);
}

#[test]
fn a_click_on_the_terminals_opens_the_task_manager_at_its_terminals_section() {
    let (mut chat, events) = chat();
    place(&mut chat, Rect::new(10, 4, 11, 1), SideItem::Terminals);
    let mut mouse = click(12, 4);
    assert!(chat.handle_picker_mouse(mouse));
    mouse.kind = MouseEventKind::Up(MouseButton::Left);
    assert!(chat.handle_picker_mouse(mouse));
    let opened = events
        .try_iter()
        .find_map(|event| match event {
            AppEvent::Workspace(WorkspaceEvent::Tasks(event)) => Some(*event),
            _ => None,
        })
        .expect("the click opened the task manager");
    assert!(
        matches!(opened, TasksEvent::Open(Some(Section::Terminals))),
        "{opened:?}"
    );
}

#[test]
fn a_click_on_the_agents_opens_the_task_manager_at_its_agents_section() {
    let (mut chat, events) = chat();
    place(&mut chat, Rect::new(10, 4, 9, 1), SideItem::Agents);
    let mut mouse = click(11, 4);
    assert!(chat.handle_picker_mouse(mouse));
    mouse.kind = MouseEventKind::Up(MouseButton::Left);
    assert!(chat.handle_picker_mouse(mouse));
    let opened = events
        .try_iter()
        .find_map(|event| match event {
            AppEvent::Workspace(WorkspaceEvent::Tasks(event)) => Some(*event),
            _ => None,
        })
        .expect("the click opened the task manager");
    assert!(
        matches!(opened, TasksEvent::Open(Some(Section::Agents))),
        "{opened:?}"
    );
}

#[test]
fn the_startup_warnings_are_counted_in_the_footer_and_a_dismissal_removes_one() {
    let (mut chat, events) = chat();
    assert!(!screen(&chat, 100).contains("warning"), "none yet");

    chat.add_startup_warnings(
        Vec::new(),
        vec![crate::agent_bridge::Warning::new(
            crate::agent_bridge::WarningSource::Configuration,
            "config.toml has the unknown key `thisKeyDoesNotExist`; it is ignored".to_string(),
        )],
    );
    let shown = screen(&chat, 100);
    assert!(shown.contains("1 warning"), "the footer counts it: {shown}");
    assert!(
        events
            .try_iter()
            .any(|event| matches!(event, AppEvent::InsertHistoryCell(_))),
        "the transcript is told once"
    );

    let key = chat
        .agent_warnings
        .first()
        .map(|warning| warning.key())
        .unwrap();
    chat.dismiss_warning(key);
    assert!(!screen(&chat, 100).contains("1 warning"), "dismissed");
}

#[test]
fn a_click_on_the_warnings_asks_for_them_as_slash_warnings_does() {
    let (mut chat, events) = chat();
    place(&mut chat, Rect::new(10, 4, 9, 1), SideItem::Warnings);
    let mut mouse = click(11, 4);
    assert!(chat.handle_picker_mouse(mouse));
    mouse.kind = MouseEventKind::Up(MouseButton::Left);
    assert!(chat.handle_picker_mouse(mouse));
    let asked = events.try_iter().any(|event| {
        matches!(
            event,
            AppEvent::Op(Op::Command(AgentCommand::Settings(
                crate::agent_bridge::SettingsCall::Warnings
            )))
        )
    });
    assert!(asked, "the click asked for the warnings");
}

#[test]
fn a_click_beside_the_counts_opens_nothing() {
    let (mut chat, events) = chat();
    place(&mut chat, Rect::new(10, 4, 9, 1), SideItem::Warnings);
    assert!(!chat.handle_picker_mouse(click(1, 4)), "not on a count");
    assert!(
        !events
            .try_iter()
            .any(|event| matches!(event, AppEvent::Op(Op::Command(_)))),
        "nothing was asked"
    );
}

#[test]
fn a_repaint_between_press_and_release_cannot_redirect_a_count_click() {
    let (mut chat, events) = chat();
    let rect = Rect::new(10, 4, 9, 1);
    let mut mouse = click(11, 4);
    place(&mut chat, rect, SideItem::Agents);
    assert!(chat.handle_picker_mouse(mouse));
    assert!(events
        .try_iter()
        .all(|e| !matches!(e, AppEvent::Workspace(WorkspaceEvent::Tasks(_)))));
    place(&mut chat, rect, SideItem::Terminals);
    mouse.kind = MouseEventKind::Up(MouseButton::Left);
    assert!(!chat.handle_picker_mouse(mouse));
    assert!(events
        .try_iter()
        .all(|e| !matches!(e, AppEvent::Workspace(WorkspaceEvent::Tasks(_)))));
}
