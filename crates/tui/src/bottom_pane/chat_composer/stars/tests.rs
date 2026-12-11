// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::*;

#[test]
fn stars_twinkle_and_leave_cursor_placeholder_and_occupied_cells_intact() {
    let style = Style::default()
        .fg(Color::Rgb(238, 238, 238))
        .bg(Color::Rgb(44, 48, 54));
    let palette = StarPalette::new(style).unwrap();
    let area = Rect::new(5, 3, 100, 3);
    let empty = Buffer::filled(
        area,
        ratatui::buffer::Cell::default().set_style(style).clone(),
    );
    let mut first = empty.clone();
    paint(
        area,
        None,
        Rect::default(),
        Duration::ZERO,
        &palette,
        &mut first,
    );
    let mut later = empty.clone();
    paint(
        area,
        None,
        Rect::default(),
        FRAME_TICK,
        &palette,
        &mut later,
    );
    let stars: Vec<_> = area
        .positions()
        .filter(|p| DOTS.contains(&first[*p].symbol()))
        .collect();
    assert!(stars.len() >= 5 && stars.len() < empty.content.len() / 5);
    assert!(stars
        .iter()
        .any(|p| first[*p].symbol() == later[*p].symbol() && first[*p].fg != later[*p].fg));

    let mut protected = empty.clone();
    let placeholder = Rect::new(stars[1].x, stars[1].y, 1, 1);
    let wide = *stars[4..]
        .iter()
        .find(|p| p.x > area.x && !stars.contains(&Position::new(p.x - 1, p.y)))
        .unwrap();
    protected[(wide.x - 1, wide.y)].set_symbol("界");
    protected[stars[2]].set_style(Style::default().dim());
    protected[stars[3]].set_diff_option(CellDiffOption::Skip);
    let expected = protected.clone();
    paint(
        area,
        Some((stars[0].x, stars[0].y)),
        placeholder,
        Duration::ZERO,
        &palette,
        &mut protected,
    );
    for position in [wide, stars[0], stars[1], stars[2], stars[3]]
        .into_iter()
        .chain(placeholder.positions())
    {
        assert_eq!(protected[position], expected[position]);
    }
}

#[test]
fn indexed_surfaces_use_terminal_shades_and_plain_surfaces_do_not_animate() {
    assert!(StarPalette::new(Style::default()).is_none());
    let palette = StarPalette::new(
        Style::default()
            .fg(Color::Indexed(255))
            .bg(Color::Indexed(237)),
    )
    .unwrap();
    assert!(matches!(palette.color(0.55), Color::Indexed(_)));
    assert_ne!(palette.color(0.04), palette.color(0.55));
}
