// Modified from OpenAI Codex cf3ff1530d82 (Apache-2.0).

//! Shared confirmation overlay for full-screen views and the sidebar.
use crate::footer_hint::{Footer, Hint};
use crate::line_truncation::truncate_line_with_ellipsis_if_overflow;
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::Stylize,
    text::Line,
    widgets::{Clear, Widget},
};

use ratatui::crossterm::event::KeyCode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    Choice(bool),
    Key(KeyCode),
}

impl Target {
    pub(crate) fn key(self, first: char, second: char) -> KeyCode {
        match self {
            Self::Choice(choice) => KeyCode::Char(if choice { second } else { first }),
            Self::Key(code) => code,
        }
    }
}

pub(crate) type Controls = Vec<(Rect, Target)>;

pub(crate) fn paint(
    area: Rect,
    buf: &mut Buffer,
    question: &str,
    about: &str,
    labels: [&str; 2],
    accepted: bool,
) -> Controls {
    paint_choice(area, buf, question, about, labels, accepted, "cancel")
}

pub(crate) fn paint_choice(
    area: Rect,
    buf: &mut Buffer,
    question: &str,
    about: &str,
    labels: [&str; 2],
    second: bool,
    escape: &str,
) -> Controls {
    if area.is_empty() {
        return Default::default();
    }
    let width = area.width.min(72);
    let padded = crate::bottom_pane::menu_surface_inset(Rect { width, ..area });
    let padding = padded.height >= 4 && padded.width >= 3;
    let space = if padding {
        padded
    } else {
        Rect { width, ..area }
    };
    let columns = usize::from(space.width);
    let title = textwrap::wrap(question, columns);
    let detail = if about.is_empty() {
        vec![]
    } else {
        textwrap::wrap(about, columns)
    };
    let options = labels.map(|label| textwrap::wrap(label, columns.saturating_sub(2).max(1)));
    let option_rows = options.iter().map(Vec::len).sum::<usize>();
    let text_rows = title.len() + detail.len();
    let wrap = option_rows + 2 <= usize::from(space.height);
    let button_rows = if wrap { option_rows } else { 2 };
    let max_hints = usize::from(space.height).saturating_sub(button_rows + 1);
    let budget = usize::from(space.height)
        .saturating_sub(text_rows + button_rows)
        .max(1)
        .min(max_hints);
    let footer = Footer::fit_keys(
        vec![
            Hint::keys(
                [
                    ("↑", Target::Key(KeyCode::Up)),
                    ("↓", Target::Key(KeyCode::Down)),
                ],
                "choose",
                1,
            ),
            Hint::keys([("enter", Target::Key(KeyCode::Enter))], "confirm", 7),
            Hint::keys([("esc", Target::Key(KeyCode::Esc))], escape, 9),
        ],
        space.width,
        budget as u16,
    );
    let height = (text_rows
        + button_rows
        + 2
        + usize::from(footer.height())
        + usize::from(area.height - space.height))
    .min(usize::from(area.height)) as u16;
    let modal = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    );
    Clear.render(modal, buf);
    let inset = crate::bottom_pane::render_menu_surface(modal, buf);
    let body = if padding { inset } else { modal };
    if body.height < 4 || body.width < 3 {
        return Footer::fit(
            vec![Hint::key("esc", escape, Some(Target::Key(KeyCode::Esc)), 9)],
            body.width,
            body.height,
        )
        .paint(body, buf);
    }
    let foot = Rect {
        y: body.bottom() - footer.height(),
        height: footer.height(),
        ..body
    };
    let keys = footer.paint(foot, buf);
    let mut button = Rect {
        y: foot.y - button_rows as u16,
        ..body
    };
    let lines = title
        .into_iter()
        .map(|s| Line::from(s).bold())
        .chain(detail.into_iter().map(|s| Line::from(s).dim()));
    for (row, line) in body.rows().take(usize::from(button.y - body.y)).zip(lines) {
        line.render(row, buf);
    }
    let mut buttons = Vec::new();
    for (i, parts) in options.into_iter().enumerate() {
        let selected = i == usize::from(second);
        let style = if selected {
            crate::style::selection_style()
        } else {
            Default::default()
        };
        button.height = if wrap { parts.len() as u16 } else { 1 };
        buttons.push((button, Target::Choice(i == 1)));
        buf.set_style(button, style);
        for (index, row) in button.rows().enumerate() {
            let marker = if index == 0 && selected { "› " } else { "  " };
            let label = if wrap {
                parts[index].as_ref()
            } else {
                labels[i]
            };
            truncate_line_with_ellipsis_if_overflow(
                Line::from(format!("{marker}{label}")),
                columns,
            )
            .style(style)
            .render(row, buf);
        }
        button.y = button.bottom();
    }
    buttons.extend(keys);
    buttons
}

#[cfg(test)]
mod tests;
