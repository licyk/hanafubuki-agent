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
