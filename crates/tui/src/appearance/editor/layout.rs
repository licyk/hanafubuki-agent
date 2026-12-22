//! How `/statusline`'s list is laid out at a width: the columns the items,
//! their places and their descriptions take, a row's lines with the
//! description beside its item or under it, the preview broken at the items'
//! edges, and the rows that fit so the highlighted one shows.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;
use unicode_width::UnicodeWidthStr;

use super::{Colour, Row, StatusLineEditor, COLORS_ID, COLUMN_GAP, ROW_PREFIX_WIDTH};
use crate::appearance::palette::{self, PaletteColor};
use crate::appearance::{
    pieces_line, pieces_width, status_line, wrap_pieces, PlacedRow, StatusSpan,
};

/// The list's columns at a width.
struct Columns {
    name_width: usize,
    place_width: usize,
    /// Where each description starts, or `None` when it goes under its item.
    desc_col: Option<usize>,
}

/// The narrowest a description beside its item is; with less room it goes
/// under the item.
const MIN_DESCRIPTION_WIDTH: usize = 10;

/// The rows the list keeps for itself before the preview under it takes any.
pub(super) const LIST_MIN_ROWS: u16 = 3;

/// The list's first lines at `width`: the title, its subtitle, a gap.
pub(super) fn header_lines(width: u16) -> Vec<Line<'static>> {
    let header = vec![
        Line::from("Configure Status Line".bold()),
        Line::from("The items under the composer, in order; where each sits; its colour.".dim()),
        Line::default(),
    ];
    crate::wrapping::word_wrap_lines(header, usize::from(width))
}

/// A row from its leading spans, the item's marker, id and place: with the
/// description beside them at `desc_col`, or under them, indented to where
/// the description column would start. Either is wrapped to `width` with
/// its continuation lines indented the same way.
fn description_lines(
    lead: Vec<Span<'static>>,
    desc_col: Option<usize>,
    description: &str,
    dim: bool,
    width: usize,
) -> Vec<Line<'static>> {
    let style = if dim {
        Style::default().dim()
    } else {
        Style::default()
    };
    let Some(desc_col) = desc_col else {
        // The description goes under the item, indented to its id, and wraps
        // there: the first line is the item and its place alone.
        let lead_line = crate::wrapping::word_wrap_lines(
            [Line::from(lead)],
            crate::wrapping::RtOptions::new(width),
        );
        let indent = " ".repeat(ROW_PREFIX_WIDTH);
        let under = Line::from(vec![
            Span::raw(indent.clone()),
            Span::styled(description.to_string(), style),
        ]);
        return lead_line
            .into_iter()
            .chain(crate::wrapping::word_wrap_lines(
                [under],
                crate::wrapping::RtOptions::new(width)
                    .initial_indent(Line::default())
                    .subsequent_indent(Line::from(indent)),
            ))
            .collect();
    };
    let mut line = Line::from(lead);
    {
        let at = line.width();
        line.push_span(Span::raw(" ".repeat(desc_col.saturating_sub(at))));
    }
    line.push_span(Span::styled(description.to_string(), style));
    let options = crate::wrapping::RtOptions::new(width)
        .initial_indent(Line::default())
        .subsequent_indent(Line::from(" ".repeat(desc_col)));
    crate::wrapping::word_wrap_lines([line], options)
}

/// The rows that fit from `first`: where they end, and the rows they take.
fn fit(first: usize, heights: &[usize], room: usize) -> (usize, usize) {
    let mut end = first;
    let mut used = 0;
    while end < heights.len() && used + heights[end] <= room {
        used += heights[end];
        end += 1;
    }
    (end, used)
}

impl StatusLineEditor {
    /// The columns of the list at `width`: the id column, as wide as the
    /// widest id; the place column; and where the description starts, or
    /// `None` when the width leaves it less than half the row, so each
    /// description goes under its item, where it has the row to itself.
    fn columns(&self, width: u16) -> Columns {
        let name_width = self
            .rows
            .iter()
            .map(|row| row.id.width())
            .max()
            .unwrap_or(0)
            .max(COLORS_ID.width());
        let place_width = self
            .rows
            .iter()
            .map(|row| row.place.value().width())
            .max()
            .unwrap_or(0);
        let stacked_at = ROW_PREFIX_WIDTH + name_width + COLUMN_GAP + place_width + COLUMN_GAP;
        let width = usize::from(width);
        let desc_col = (stacked_at + MIN_DESCRIPTION_WIDTH <= width && stacked_at * 2 <= width)
            .then_some(stacked_at);
        Columns {
            name_width,
            place_width,
            desc_col,
        }
    }

    /// The list as drawn at `width`: the title, its subtitle, a gap, each
    /// row, and last the colours switch.
    pub(super) fn list_lines(&self, width: u16) -> Vec<Line<'static>> {
        let columns = self.columns(width);
        let mut lines = header_lines(width);
        for (index, row) in self.rows.iter().enumerate() {
            lines.extend(row.lines(index == self.selected, &columns, usize::from(width)));
        }
        lines.extend(self.switch_lines(&columns, usize::from(width)));
        lines
    }

    /// The colours switch as a row: on or off, then what it does.
    fn switch_lines(&self, columns: &Columns, width: usize) -> Vec<Line<'static>> {
        let marker = if self.colors { 'x' } else { ' ' };
        let name = Span::raw(format!("{:<width$}", COLORS_ID, width = columns.name_width));
        description_lines(
            vec![
                Span::raw(format!("  [{marker}] ")),
                name,
                Span::raw(" ".repeat(columns.place_width + COLUMN_GAP)),
            ],
            columns.desc_col,
            "The theme's colours, else dimmed",
            false,
            width,
        )
    }

    /// The preview under the list: the rows as the footer lays them out,
    /// each item with a sample of its value, a row that does not fit
    /// broken at its items' edges.
    pub(super) fn preview(&self, width: u16) -> Vec<Line<'static>> {
        let palette: std::collections::BTreeMap<String, PaletteColor> = self
            .rows
            .iter()
            .filter_map(|row| match &row.colour {
                Colour::Theme => None,
                Colour::Palette(colour) => Some((row.id.clone(), palette::parse_color(colour)?)),
            })
            .collect();
        let shown: Vec<&Row> = self
            .rows
            .iter()
            .filter(|row| row.enabled && row.id != COLORS_ID)
            .collect();
        let highest = shown.iter().map(|row| row.place.row).max().unwrap_or(1);
        let width = usize::from(width);
        let mut lines: Vec<Line<'static>> = Vec::new();
        for row in 1..=highest {
            let at = |right: bool| -> Vec<_> {
                let here: Vec<&str> = shown
                    .iter()
                    .filter(|item| item.place.row == row && item.place.right == right)
                    .map(|item| item.id.as_str())
                    .collect();
                status_line(
                    &here,
                    self.colors,
                    &|id| palette.get(id).and_then(PaletteColor::resolve),
                    |item| Some(item.sample().to_string()),
                )
                .unwrap_or_default()
            };
            let left = PlacedRow { pieces: at(false) };
            let right = at(true);
            if left.width() + pieces_width(&right) + COLUMN_GAP <= width {
                let pad = width - left.width() - pieces_width(&right);
                let mut one = left.pieces;
                one.push(StatusSpan::plain(" ".repeat(pad).into()));
                one.extend(right);
                lines.push(pieces_line(&one));
                continue;
            }
            lines.extend(
                wrap_pieces(left, width)
                    .into_iter()
                    .map(|row| pieces_line(&row.pieces)),
            );
            lines.extend(
                wrap_pieces(PlacedRow { pieces: right }, width)
                    .into_iter()
                    .map(|row| pieces_line(&row.pieces)),
            );
        }
        lines
    }

    /// The list in `body`: the title, then the rows from the first that
    /// fits, so the highlighted row shows, and the colours switch under them
    /// when it fits. Each drawn row's rectangle is kept for the pointer.
    pub(super) fn render_list(&self, body: Rect, buf: &mut Buffer) {
        let header = header_lines(body.width);
        if body.height == 0 {
            return;
        }
        let width = usize::from(body.width);
        let columns = self.columns(body.width);
        let heights: Vec<usize> = self
            .rows
            .iter()
            .map(|row| row.lines(false, &columns, width).len())
            .collect();
        let switch_height = self.switch_lines(&columns, width).len();
        let room = usize::from(body.height).saturating_sub(header.len());
        // The rows that fit from where the list was scrolled to, moved so
        // the highlighted row is among them; the switch takes the rest.
        let scrolled = self.scroll_top.get().min(self.rows.len());
        let (first, end, used) = self.window(scrolled, &heights, room);
        self.scroll_top.set(first);

        let mut y = body.y;
        for line in &header {
            if y >= body.bottom() {
                return;
            }
            Widget::render(line, Rect::new(body.x, y, body.width, 1), buf);
            y += 1;
        }
        for index in first..end {
            let lines = self.rows[index].lines(index == self.selected, &columns, width);
            let start = y;
            for line in &lines {
                Widget::render(line, Rect::new(body.x, y, body.width, 1), buf);
                y += 1;
            }
            self.hits
                .borrow_mut()
                .push((Rect::new(body.x, start, body.width, y - start), index));
        }
        if end == self.rows.len() && used + switch_height <= room {
            for line in self.switch_lines(&columns, width) {
                Widget::render(line, Rect::new(body.x, y, body.width, 1), buf);
                y += 1;
            }
        }
    }

    /// The rows drawn, `first..end`, and the rows they take: from `scrolled`
    /// when that shows the highlighted row; from the highlight when it is
    /// above; and from as far above the highlight as the room allows when it
    /// is below, so moving down keeps it in view.
    fn window(&self, scrolled: usize, heights: &[usize], room: usize) -> (usize, usize, usize) {
        let (end, used) = fit(scrolled, heights, room);
        if scrolled <= self.selected && self.selected < end {
            return (scrolled, end, used);
        }
        if self.selected >= end && fit(self.selected, heights, room).0 == self.selected {
            // The highlight alone is taller than the room: it starts the window.
            return (self.selected, self.selected, 0);
        }
        let mut first = self.selected.min(scrolled);
        loop {
            let (end, used) = fit(first, heights, room);
            if self.selected < end {
                return (first, end, used);
            }
            first += 1;
        }
    }
}

impl Row {
    /// The row's lines at the list's columns: the cursor, the marker, the
    /// item in its colour and its place, then what it shows beside or under
    /// them; bold when it is the highlighted row.
    fn lines(&self, selected: bool, columns: &Columns, width: usize) -> Vec<Line<'static>> {
        let cursor = if selected { '›' } else { ' ' };
        let marker = if self.enabled { 'x' } else { ' ' };
        let colour = self
            .colour()
            .map_or_else(Style::default, |color| Style::default().fg(color));
        let lead = vec![
            Span::raw(format!("{cursor} [{marker}] ")),
            Span::styled(
                format!("{:<width$}", self.id, width = columns.name_width),
                colour,
            ),
            Span::raw(" ".repeat(COLUMN_GAP)),
            Span::styled(self.place.value(), Style::default().dim()),
            Span::raw(" ".repeat(COLUMN_GAP)),
        ];
        let mut lines = description_lines(
            lead,
            columns.desc_col,
            &self.description,
            self.unavailable,
            width,
        );
        if selected {
            lines.iter_mut().for_each(|line| {
                line.spans
                    .iter_mut()
                    .for_each(|span| span.style = span.style.bold());
            });
        }
        lines
    }
}
