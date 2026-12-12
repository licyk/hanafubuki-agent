//! A temporary row at the shell cursor until the server chooses the viewport.
use ratatui::crossterm::{cursor::MoveLeft, queue, style::Print, terminal};
use std::io::{self, Write};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Default)]
pub(super) struct Line {
    width: u16,
    cursor: u16,
}

impl Line {
    pub(super) fn draw(&mut self, stage: &str, (text, cursor): (&str, usize)) -> io::Result<()> {
        let width = terminal::size()?.0.saturating_sub(1);
        let (line, cursor) = clip(stage, text, cursor, width as usize);
        self.write(&mut io::stdout().lock(), &line, cursor)
    }

    pub(super) fn clear(&mut self) -> io::Result<()> {
        self.write(&mut io::stdout().lock(), "", 0)
    }

    fn write(&mut self, out: &mut impl Write, text: &str, cursor: u16) -> io::Result<()> {
        if self.cursor > 0 {
            queue!(out, MoveLeft(self.cursor))?;
        }
        let width = text.width() as u16;
        let end = width.max(self.width);
        queue!(out, Print(text), Print(" ".repeat((end - width) as usize)))?;
        if end > cursor {
            queue!(out, MoveLeft(end - cursor))?;
        }
        self.width = width;
        self.cursor = cursor;
        out.flush()
    }
}

fn clip(stage: &str, text: &str, cursor: usize, width: usize) -> (String, u16) {
    let label = format!("{stage}…  › ");
    let label = if label.width() < width {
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
