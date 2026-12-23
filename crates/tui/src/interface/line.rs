//! A temporary row at the shell cursor until the server chooses the viewport.
use ratatui::crossterm::{
    cursor::{MoveRight, RestorePosition, SavePosition},
    queue,
    style::Print,
    terminal::{self, DisableLineWrap, EnableLineWrap},
};
use std::io::{self, Write};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub(super) struct Line {
    width: u16,
    compact: bool,
}

impl Default for Line {
    fn default() -> Self {
        Self {
            width: 0,
            compact: crate::terminal_detection::terminal_info()
                .multiplexer
                .is_some(),
        }
    }
}

impl Line {
    pub(super) fn draw(&mut self, stage: &str, (text, cursor): (&str, usize)) -> io::Result<()> {
        let width = terminal::size()
            .map(|size| size.0)
            .unwrap_or(80)
            .saturating_sub(1);
        let (line, cursor) = clip(stage, text, cursor, width as usize, self.compact);
        self.write(&mut io::stdout().lock(), &line, cursor)
    }

    pub(super) fn clear(&mut self) -> io::Result<()> {
        self.write(&mut io::stdout().lock(), "", 0)
    }

    fn write(&mut self, out: &mut impl Write, text: &str, cursor: u16) -> io::Result<()> {
        // The shell cursor can already be near the right edge. Anchor the
        // row without a cursor query, even when a resize clips its end.
        if self.width > 0 {
            queue!(out, RestorePosition)?;
        } else if text.is_empty() {
            return Ok(());
        } else {
            queue!(out, SavePosition)?;
        }
        let width = text.width() as u16;
        let padding = self.width.saturating_sub(width);
        queue!(
            out,
            DisableLineWrap,
            Print(text),
            Print(" ".repeat(padding as usize)),
            EnableLineWrap,
            RestorePosition
        )?;
        if cursor > 0 {
            queue!(out, MoveRight(cursor))?;
        }
        self.width = width;
        out.flush()
    }
}

fn clip(stage: &str, text: &str, cursor: usize, width: usize, compact: bool) -> (String, u16) {
    // A pane split may reflow the row into scrollback before we see the
    // resize. In a multiplexer replace the short progress prompt in place.
    let stage = if compact {
        stage.split_once(' ').map_or(stage, |(verb, _)| verb)
    } else {
        stage
    };
    let label = format!("{stage}…  › ");
    let width = if compact {
        width.min(label.width())
    } else {
        width
    };
    let label = if label.width() + text.width() <= width {
        label.as_str()
    } else {
        ""
    };
    let available = width.saturating_sub(label.width());
    let visible = |s: &str| {
        s.chars()
            .map(|ch| match ch {
                '\n' => '↵',
                c if c.is_control() => ' ',
                c => c,
            })
            .collect::<String>()
    };
    let left = visible(&text[..cursor]);
    let right = visible(&text[cursor..]);
    let next = right
        .graphemes(true)
        .next()
        .map_or(0, UnicodeWidthStr::width);
    let left_space = available.saturating_sub(next);
    let mut before = 0;
    let mut start = left.len();
    for (index, cluster) in left.grapheme_indices(true).rev() {
        if before + cluster.width() > left_space {
            break;
        }
        start = index;
        before += cluster.width();
    }
    let mut used = before;
    let mut line = format!("{label}{}", &left[start..]);
    for cluster in right.graphemes(true) {
        used += cluster.width();
        if used > available {
            break;
        }
        line.push_str(cluster);
    }
    (line, (label.width() + before) as u16)
}

#[cfg(test)]
mod tests;
