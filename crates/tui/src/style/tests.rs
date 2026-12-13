use super::*;
#[test]
fn selections_have_distinct_light_and_dark_fills_and_follow_terminal_depth() {
    assert_eq!(
        Palette::new(StdoutColorLevel::TrueColor, true).selection.bg,
        Some(Color::Rgb(164, 205, 251))
    );
    assert_eq!(
        Palette::new(StdoutColorLevel::TrueColor, false)
            .selection
            .bg,
        Some(Color::Rgb(99, 168, 248))
    );
    assert!(matches!(
        Palette::new(StdoutColorLevel::Ansi256, false).selection.bg,
        Some(Color::Indexed(_))
    ));
    assert!(Palette::new(StdoutColorLevel::Unknown, true)
        .selection
        .add_modifier
        .contains(Modifier::REVERSED));
}

#[test]
fn workspace_depth_preserves_focus_and_hover_on_both_backgrounds() {
    use StdoutColorLevel::*;
    for (light, tab, hover, quiet, selected) in [
        (
            false,
            (48, 48, 48),
            (72, 72, 72),
            (31, 31, 31),
            (133, 187, 248),
        ),
        (
            true,
            (228, 231, 236),
            (218, 221, 226),
            (234, 237, 242),
            (150, 188, 230),
        ),
    ] {
        let styles = WorkspaceStyles::new(TrueColor, light);
        for (style, expected) in [
            (styles.tab, tab),
            (styles.hover, hover),
            (styles.quiet, quiet),
            (styles.selected_hover, selected),
        ] {
            assert_eq!(style.bg, Some(crate::terminal_palette::rgb_color(expected)));
        }
        if !light {
            assert_eq!(styles.row_hover.bg, Some(Color::Rgb(80, 80, 80)));
        }
        for depth in [TrueColor, Ansi256] {
            let styles = WorkspaceStyles::new(depth, light);
            let active = Palette::new(depth, light).selection;
            for (style, rest) in [
                (styles.hover, styles.tab),
                (styles.row_hover, styles.quiet),
                (styles.selected_hover, active),
                (styles.inactive_hover, styles.hover),
            ] {
                assert!(style.bg != rest.bg || style.add_modifier.contains(Modifier::UNDERLINED));
                for s in [style, rest] {
                    let foreground = s.fg.unwrap();
                    if depth == Ansi256 {
                        assert!(matches!(foreground, Color::Indexed(16..)));
                        assert!(matches!(s.bg, Some(Color::Indexed(16..))));
                    }
                    assert_eq!(
                        foreground,
                        crate::color::readable_color_on(foreground, s.bg, depth)
                    );
                }
            }
        }
        for depth in [Unknown, Ansi16] {
            let styles = WorkspaceStyles::new(depth, light);
            assert!(styles
                .selected_hover
                .add_modifier
                .contains(Modifier::UNDERLINED | Modifier::REVERSED));
            assert!(styles.row_hover.add_modifier.contains(Modifier::UNDERLINED));
            assert!(styles.quiet.add_modifier.contains(Modifier::BOLD));
            assert!(styles.row_hover.fg.is_none());
        }
    }
}
