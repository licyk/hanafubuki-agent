// Modified from OpenAI Codex cf3ff1530d82 (Apache-2.0).

use super::*;
use ratatui::style::Modifier;

fn hints() -> Vec<Hint<char>> {
    vec![
        Hint::key("?", "help", Some('?'), 2),
        Hint::key("Enter", "open", Some('o'), 3),
        Hint::key("Esc", "back", Some('b'), 4),
        Hint::key("↑/↓", "move", None, 1),
        Hint::key("ctrl-x x", "hide pane", Some('x'), 1),
    ]
}

#[test]
fn whole_groups_wrap_at_the_last_column_and_move_their_targets() {
    for width in [120, 66, 40, 32, 15] {
        let footer = Footer::fit(hints(), width, 20);
        assert!(footer
            .lines
            .iter()
            .all(|line| line.width() <= usize::from(width)));
        assert_eq!(footer.height() == 1, width >= 66);
        if width != 40 {
            continue;
        }
        assert_eq!(
            footer.lines[0].to_string(),
            "? help · Enter open · Esc back"
        );
        assert_eq!(footer.lines[1].to_string(), "↑/↓ move · ctrl-x x hide pane");
        let area = Rect::new(24, 7, width, footer.height());
        let mut buf = Buffer::empty(area);
        let hits = footer.paint(area, &mut buf);
        let at = |x: u16, y: u16| {
            hits.iter()
                .find_map(|(rect, key)| rect.contains((24 + x, 7 + y).into()).then_some(*key))
        };
        assert_eq!(at(23, 0), Some('b'));
        assert_eq!(at(23, 1), Some('x'));
        assert_eq!(at(1, 1), None);
        assert_eq!(at(6, 0), None);
        assert!(buf[(35, 8)].modifier.contains(Modifier::BOLD));
    }
    assert_eq!(
        Footer::fit(hints(), 30, 20).lines[0].to_string(),
        "? help · Enter open · Esc back"
    );
    assert_eq!(
        Footer::fit(hints(), 29, 20).lines[0].to_string(),
        "? help · Enter open"
    );
}

#[test]
fn oversize_bindings_are_omitted_without_stealing_the_next_action() {
    let hints = vec![
        Hint::key("ctrl-x ctrl-alt-a", "impossible", Some('a'), 1),
        Hint::key("f5 g", "内容e\u{301} 👪 详情", Some('g'), 2),
        Hint::key("Esc", "back", Some('b'), 3),
    ];
    let footer = Footer::fit(hints, 8, 20);
    assert!(footer
        .lines
        .iter()
        .all(|line| line.width() <= 8 && !line.to_string().contains("ctrl")));
    assert!(footer
        .lines
        .iter()
        .any(|line| line.to_string().contains("e\u{301}")));
    assert_eq!(footer.lines[0].to_string(), "…");
    assert!(footer
        .hits
        .iter()
        .all(|(rect, key)| rect.y > 0 && *key != 'a'));
    assert!(footer.hits.iter().filter(|(_, key)| *key == 'g').count() >= 2);
    assert_eq!(footer.hits.last().unwrap().1, 'b');
}

#[test]
fn short_pages_keep_the_exit_without_phantom_hits() {
    for (w, h) in [(0, 8), (20, 0)] {
        let footer = Footer::fit(hints(), w, h);
        assert!(footer.lines.is_empty() && footer.hits.is_empty());
    }
    let footer = Footer::fit(hints(), 8, 1);
    assert_eq!(footer.lines[0].to_string(), "Esc back");
    assert_eq!(footer.hits, vec![(Rect::new(0, 0, 8, 1), 'b')]);
    let footer = Footer::fit(hints(), 1, 1);
    assert_eq!(footer.lines[0].to_string(), "…");
    assert!(footer.hits.is_empty());
}
#[test]
fn a_wrapped_control_in_an_unfocused_pane_keeps_its_affordance_and_action() {
    let footer = Footer::fit(
        vec![Hint::control(false, "ctrl-x x", "hide pane", 'x', 1)],
        4,
        2,
    );
    let area = Rect::new(7, 3, 4, 2);
    let mut buf = Buffer::empty(area);
    let hits = footer.paint(area, &mut buf);
    assert_eq!(
        hits,
        [(Rect::new(7, 3, 4, 1), 'x'), (Rect::new(7, 4, 4, 1), 'x')]
    );
    for cell in buf.content {
        assert!(cell.modifier.contains(Modifier::UNDERLINED));
    }
}

#[test]
fn compact_keys_split_on_display_columns_and_the_label_keeps_working_when_wrapped() {
    let area = Rect::new(7, 6, 6, 3);
    let hints = Footer::fit_keys(
        vec![Hint::keys([("前", 1), ("后", 2)], "下一个结果", 5)],
        area.width,
        area.height,
    );
    let hits = hints.paint(area, &mut ratatui::buffer::Buffer::empty(area));
    let at = |x, y| crate::interaction::target_at(&hits, (x, y).into()).copied();
    assert_eq!(at(8, 6), Some(1));
    assert_eq!(at(10, 6), Some(2));
    assert_eq!(at(7, 7), Some(2));
    assert_eq!(at(7, 8), Some(2));
    assert_eq!(at(7, 9), None);
}
