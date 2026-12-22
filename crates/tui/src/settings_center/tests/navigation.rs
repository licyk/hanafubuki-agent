// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

use std::time::Duration;

use hanafubuki_agent::{SettingChoice, SettingKind};
use ratatui::crossterm::event::KeyCode;

use super::{calls, catalog, center_with, click, press, screen};
use crate::settings_center::{MouseRoute, Page};

#[test]
fn nested_paths_return_to_each_ancestor_at_wide_and_narrow_widths() {
    for width in [20, 50, 140] {
        let mut catalog = catalog();
        catalog.collections[1].record[0].kind = SettingKind::Choice {
            values: vec![SettingChoice::new("gpt-test", "Test")],
        };
        let mut center = center_with(catalog, Some("modelPolicy"));
        press(&mut center, KeyCode::Enter);
        let shown = screen(&mut center, width, 30);
        if width == 140 {
            assert!(shown.contains("Settings › Model policy › Model"), "{shown}");
        }
        assert_eq!(center.layout.breadcrumbs.len(), 3, "{shown}");
        for ancestor in [1, 0] {
            let (rect, index) = center.layout.breadcrumbs[ancestor];
            assert_eq!(index, ancestor);
            assert!(rect.right() <= width, "{rect:?}");
            super::click(&mut center, rect.x, rect.y);
            assert_eq!(center.pages.len(), ancestor + 1);
            screen(&mut center, width, 30);
        }
        assert!(calls(&mut center).is_empty());
    }
}

#[test]
fn successful_notices_expire_to_blank_but_errors_remain() {
    let mut center = center_with(catalog(), Some("modelPolicy"));
    assert!(!screen(&mut center, 140, 20).contains("Changes save automatically"));
    center.report(Ok("Saved".into()));
    let deadline = center.notice_deadline().unwrap();
    center.expire_notice(deadline - Duration::from_millis(1));
    assert!(screen(&mut center, 140, 20).contains("Saved"));
    center.expire_notice(deadline);
    assert!(!screen(&mut center, 140, 20).contains("Saved"));
    assert!(center.notice_deadline().is_none());
    center.report(Err("Could not save".into()));
    center.expire_notice(deadline + Duration::from_secs(60));
    assert!(screen(&mut center, 140, 20).contains("Could not save"));
    assert!(center.notice_deadline().is_none());
}

#[test]
fn a_short_settings_page_keeps_search_focus_and_return_keys_inside_its_bounds() {
    use ratatui::{buffer::Buffer, layout::Rect};
    let mut center = center_with(catalog(), None);
    let mut buf = Buffer::empty(Rect::new(0, 0, 150, 36));
    for (w, h) in [(0, 0), (1, 1), (15, 3), (32, 12), (50, 16), (120, 26)] {
        let area = Rect::new(4, 3, w, h);
        buf.reset();
        center.render(area, &mut buf);
        let mut hover = Vec::new();
        center.hover_targets(&mut hover);
        assert!(hover
            .iter()
            .all(|r| !r.is_empty() && r.intersection(area) == *r));
        assert!(buf
            .area
            .positions()
            .filter(|pos| !area.contains(*pos))
            .all(|pos| buf[pos].symbol() == " "));
        if w >= 15 {
            assert!(!center.layout.rows.is_empty(), "{area:?}");
            let &(back, _) = center
                .layout
                .footer
                .iter()
                .find(|(_, code)| code.parts().0 == KeyCode::Esc)
                .unwrap();
            assert!(back.y >= center.layout.list.bottom());
        }
    }
    press(&mut center, KeyCode::Char('/'));
    super::type_text(&mut center, "终点🌸");
    for (w, h) in [(50, 16), (1, 1), (15, 4), (32, 12)] {
        let area = Rect::new(3, 2, w, h);
        center.render(area, &mut buf);
        assert!(area.contains(center.cursor().unwrap().into()));
        if w > 1 {
            let mut hover = Vec::new();
            center.hover_targets(&mut hover);
            assert_eq!(hover.len(), center.layout.footer.len());
        }
    }
    let (cancel, _) = *center
        .layout
        .footer
        .iter()
        .find(|(_, code)| code.parts().0 == KeyCode::Esc)
        .unwrap();
    super::click(&mut center, cancel.x, cancel.y);
    let shown = screen(&mut center, 80, 22);
    assert!(
        !shown.contains("终点") && shown.contains("esc close"),
        "{shown}"
    );
    assert!(calls(&mut center).is_empty());
}

#[test]
fn page_navigation_uses_the_rows_left_after_the_footer_and_description() {
    let mut center = center_with(catalog(), Some("memory"));
    for (width, height) in [(50, 13), (32, 12), (140, 16)] {
        press(&mut center, KeyCode::Home);
        screen(&mut center, width, height);
        let count = usize::from(center.layout.list.height);
        let first = center
            .pages
            .last_mut()
            .unwrap()
            .list_mut()
            .unwrap()
            .selected;
        press(&mut center, KeyCode::PageDown);
        let selected = center
            .pages
            .last_mut()
            .unwrap()
            .list_mut()
            .unwrap()
            .selected;
        assert_eq!(selected, first + count);
        press(&mut center, KeyCode::PageUp);
        assert_eq!(
            center
                .pages
                .last_mut()
                .unwrap()
                .list_mut()
                .unwrap()
                .selected,
            first
        );
    }
}

/// A hosted page's own page within it, as the status line's colour stages
/// are, is a last breadcrumb: the command's title leads back to the
/// command's page, by the view's own Esc, and Settings still closes both.
#[test]
fn a_hosted_page_within_its_command_is_a_breadcrumb_that_esc_leaves() {
    use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

    let mut center = center_with(catalog(), Some("statusline"));
    assert!(matches!(
        center.pages.last(),
        Some(Page::Hosted { subpage: None, .. })
    ));
    center.show_hosted_subpage(Some("Status line colour"));
    for width in [140, 50, 20] {
        let shown = screen(&mut center, width, 24);
        if width == 140 {
            assert!(
                shown.contains("Settings › Status line › Status line colour"),
                "{shown}"
            );
        }
        let crumbs = center.layout.breadcrumbs.clone();
        assert_eq!(crumbs.len(), 3, "{shown}");
        // The command's title returns to its page: the view's own Esc.
        let (rect, index) = crumbs[1];
        assert_eq!(index, 1);
        center.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: rect.x,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        });
        let route = center.handle_mouse(MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: rect.x,
            row: rect.y,
            modifiers: KeyModifiers::NONE,
        });
        match route {
            MouseRoute::HostedKey(key) => {
                assert_eq!(key.code, KeyCode::Esc, "the view's own Esc");
            }
            _ => panic!("the route is the view's key: {shown}"),
        }
        assert_eq!(center.pages.len(), 2, "the hosted page stays open");
    }
    // Settings closes the hosted page with its views.
    let (rect, _) = center.layout.breadcrumbs[0];
    click(&mut center, rect.x, rect.y);
    assert_eq!(center.pages.len(), 1);
    assert!(calls(&mut center).is_empty());
}
