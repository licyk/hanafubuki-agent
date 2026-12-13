use super::super::{Page, Sidebar};
use super::*;
use ratatui::{
    crossterm::event::{KeyModifiers, MouseEvent, MouseEventKind},
    style::Modifier,
};

fn chooser(count: u64) -> Chooser {
    let mut chooser = Chooser::default();
    let chats = (2..2 + count)
        .map(|i| (AgentSessionId::new(i), format!("聊天 {i}")))
        .collect::<Vec<_>>();
    chooser.update(
        Some(AgentSessionId::new(1)),
        &chats,
        &[],
        &[],
        &SidebarFiles::default(),
        &HashMap::from([(AgentSessionId::new(2), Some("摘要 🧑‍💻".into()))]),
    );
    chooser
}

fn moved(pos: Position) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Moved,
        column: pos.x,
        row: pos.y,
        modifiers: KeyModifiers::NONE,
    }
}

#[test]
fn wrapped_record_has_one_hover_and_never_moves_keyboard_selection() {
    let mut sidebar = Sidebar {
        page: Some(Page::Chooser),
        chooser: chooser(2),
        ..Default::default()
    };
    for width in [57, 58, 59] {
        let area = Rect::new(8, 4, width + 3, 26);
        sidebar.observe_pointer(moved(Position::new(area.x, area.y)));
        let mut buf = Buffer::empty(area);
        sidebar.chooser.paint(area, &mut buf, None, true, None);
        let a = sidebar.chooser.hits[0].1;
        let b = sidebar.chooser.hits[1].1;
        let chat = sidebar.chooser.hits[2].1;
        assert_eq!(a.height, if width < 58 { 2 } else { 1 });
        assert_eq!(chat.height, 2);
        assert!(buf[(a.x, a.y)].modifier.contains(Modifier::BOLD));
        assert!(!buf[(chat.x, chat.y + 1)].modifier.contains(Modifier::BOLD));
        let pad = Position::new(chat.right() - 1, chat.y + 1);
        let heading = Position::new(chat.x, chat.y - 2);
        assert!(sidebar.observe_pointer(moved(pad)));
        assert!(!sidebar.observe_pointer(moved(Position::new(chat.x + 4, chat.y))));
        assert!(sidebar.chooser.at(pad) == Some(Choice::Chat(AgentSessionId::new(2))));
        assert!(sidebar.chooser.at(heading).is_none());
        let mut hovered = Buffer::empty(area);
        sidebar
            .chooser
            .paint(area, &mut hovered, sidebar.pointer, true, None);
        for row in chat.rows() {
            use ratatui::buffer::CellWidth;
            let mut x = row.x;
            while x < row.right() {
                let p = Position::new(x, row.y);
                assert_ne!(buf[p], hovered[p], "{p:?}");
                x += buf[p].cell_width().max(1);
            }
        }
        for p in a.positions().chain(b.positions()) {
            assert_eq!(buf[p], hovered[p]);
        }
        assert!(sidebar.observe_pointer(moved(heading)));
        assert!(!sidebar.observe_pointer(moved(Position::new(chat.right(), chat.y))));
        assert!(sidebar.chooser.visible_choice() == Some(Choice::New));
        let mut quiet = Buffer::empty(area);
        sidebar.chooser.paint(area, &mut quiet, None, false, None);
        assert_ne!(buf[(a.x, a.y)], quiet[(a.x, a.y)]);
        let footer = sidebar
            .chooser
            .footer
            .iter()
            .map(|(rect, _)| {
                rect.positions()
                    .map(|p| quiet[p].symbol())
                    .collect::<String>()
            })
            .collect::<String>();
        assert!(
            !footer.contains("Enter") && !footer.contains("Esc"),
            "{footer}"
        );
        assert!(footer.contains("focus") && footer.contains("open"));
    }
}

#[test]
fn wheel_removes_offscreen_actions_and_short_frames_cannot_reuse_a_hit() {
    let mut chooser = chooser(25);
    let area = Rect::new(4, 3, 32, 13);
    chooser.paint(area, &mut Buffer::empty(area), None, true, None);
    chooser.step(1);
    chooser.step(1);
    chooser.paint(area, &mut Buffer::empty(area), None, true, None);
    assert!(chooser
        .footer
        .iter()
        .any(|(_, a)| matches!(a, FooterAction::Archive)));
    chooser.scroll(15);
    chooser.paint(area, &mut Buffer::empty(area), None, true, None);
    assert!(chooser.visible_choice().is_none());
    assert!(!chooser.footer.iter().any(|(_, a)| matches!(
        a,
        FooterAction::Open | FooterAction::Archive | FooterAction::Path
    )));
    chooser.step(1);
    chooser.paint(area, &mut Buffer::empty(area), None, true, None);
    assert!(chooser.visible_choice().is_some());
    for width in [0, 1, 4, 15, 32, 40, 66, 120] {
        for height in 0..=9 {
            let rect = Rect::new(13, 7, width, height);
            let mut first = Buffer::empty(rect);
            chooser.paint(rect, &mut first, None, true, None);
            let mut second = Buffer::empty(rect);
            chooser.paint(rect, &mut second, None, true, None);
            assert_eq!(first, second);
            for (_, hit) in &chooser.hits {
                assert_eq!(hit.intersection(rect), *hit);
                assert!(chooser.footer.iter().all(|(r, _)| !r.intersects(*hit)));
            }
            if rect.is_empty() {
                assert!(chooser.hits.is_empty() && chooser.footer.is_empty());
            }
        }
    }
}
