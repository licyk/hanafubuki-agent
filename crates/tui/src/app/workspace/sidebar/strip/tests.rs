use super::*;
use ratatui::style::Modifier;

#[test]
fn title_close_overflow_and_gap_own_disjoint_cells_even_in_tiny_strips() {
    let ids = [0, 1, 2, 3, 4, 5, 6, 7, 8];
    let tabs = TabStrip {
        ids: &ids,
        selected: Some(5),
    };
    for width in 0..=100 {
        let area = Rect::new(10, 4, width, 1);
        let targets = tabs.strip_targets(area);
        let mut previous = None;
        for (i, (target, rect)) in targets.iter().enumerate() {
            assert!(!rect.is_empty());
            assert_eq!(area.intersection(*rect), *rect);
            assert!(targets[..i].iter().all(|(_, r)| !r.intersects(*rect)));
            match target {
                TabTarget::Tab(id) => {
                    if let Some(end) = previous {
                        assert_eq!(rect.x, end + 1);
                        assert!(targets
                            .iter()
                            .all(|(_, r)| !r.contains(Position::new(end, area.y))));
                    }
                    previous = Some(rect.right());
                    if let Some((TabTarget::Close(close), r)) = targets.get(i + 1) {
                        assert_eq!(id, close);
                        assert_eq!(r.width, 3);
                        assert_eq!(rect.right(), r.x);
                        previous = Some(r.right());
                    }
                }
                TabTarget::Close(_) => assert!(matches!(targets[i - 1].0, TabTarget::Tab(_))),
                _ => {}
            }
        }
        if width >= 8 {
            assert!(targets.iter().any(|(t, _)| *t == TabTarget::Tab(5)));
        }
    }
    assert!(tabs.strip_targets(Rect::new(0, 0, 99, 0)).is_empty());
}

#[test]
fn hovering_a_close_button_only_highlights_its_three_cells() {
    let tabs = TabStrip {
        ids: &[7, 8],
        selected: Some(7),
    };
    let area = Rect::new(5, 3, 44, 1);
    let targets = tabs.strip_targets(area);
    let render = |add, selected, pointer| {
        let mut buf = Buffer::empty(area);
        tabs.render(
            area,
            &mut buf,
            add,
            selected,
            pointer,
            |_, rect, style, b| {
                Line::from(" chat").style(style).render(rect, b);
            },
        );
        buf
    };
    use TabState::*;
    for (add, selected) in [
        (Absent, Active),
        (Absent, Inactive),
        (Active, Absent),
        (Inactive, Absent),
    ] {
        let rest = render(add, selected, None);
        for (target, rect) in &targets {
            let active = if *target == TabTarget::Add {
                add != Absent
            } else {
                selected != Absent && matches!(target, TabTarget::Tab(7) | TabTarget::Close(7))
            };
            if active {
                assert!(rest[(rect.x, area.y)].modifier.contains(Modifier::BOLD));
            }
            if matches!(target, TabTarget::Close(_)) {
                assert_eq!(rest[(rect.x + 1, area.y)].symbol(), "×");
            }
            for pos in rect.positions() {
                let hovered = render(add, selected, Some(pos));
                for p in area.positions() {
                    assert_eq!(hovered[p] != rest[p], rect.contains(p), "{target:?} {p:?}");
                }
            }
        }
        assert_eq!(rest, render(add, selected, None));
    }
}
