use super::*;

#[test]
fn buttons_and_cancel_stay_visible_and_still_across_selection_changes() {
    for width in [0, 1, 3, 12, 15, 24, 32, 40, 66, 120] {
        for height in 0..20 {
            let area = Rect::new(4, 7, width, height);
            let mut buf = Buffer::empty(area);
            let draw = |buf: &mut Buffer, selected| {
                paint(
                    area,
                    buf,
                    "Archive “文档”?",
                    "The session and its children leave the list.",
                    ["Cancel", "Archive session and children"],
                    selected,
                )
            };
            let controls = draw(&mut buf, false);
            assert_eq!(draw(&mut buf, true), controls);
            let buttons = controls
                .iter()
                .filter_map(|(r, a)| matches!(a, Target::Choice(_)).then_some(*r))
                .collect::<Vec<_>>();
            assert!(controls.iter().all(|(r, _)| area.intersection(*r) == *r));
            if buttons.is_empty() {
                continue;
            }
            assert!(!buttons[0].intersects(buttons[1]));
            assert!(buttons.iter().all(|r| area.intersection(*r) == *r));
            assert!(buttons[1].bottom() < area.bottom());
            assert!(area
                .rows()
                .filter(|row| row.y >= buttons[1].bottom())
                .any(|row| row
                    .positions()
                    .map(|p| buf[p].symbol())
                    .collect::<String>()
                    .contains("esc")));
        }
    }
}
