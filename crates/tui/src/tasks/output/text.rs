use hanafubuki_agent_execution::{
    AgentExecutionOutput, TerminalScreen, EXEC_RETAINED_OUTPUT_BYTES,
};
use hanafubuki_agent_foundation::terminal_text::{
    aligned_start, complete_prefix_len, render_plain_text,
};
use ratatui::crossterm::event::KeyCode;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// Wrapped rows and the paused viewport refer to byte positions in the plain
/// text, so changing the terminal width keeps the same passage in view.
#[derive(Default)]
pub(in crate::tasks) struct OutputText {
    text: String,
    starts: Vec<usize>,
    width: usize,
    anchor: Option<usize>,
    pub(in crate::tasks) gap: bool,
    screen: Option<TerminalScreen>,
    pending: String,
}

impl OutputText {
    pub(super) fn push(&mut self, page: &AgentExecutionOutput, expected: u64) {
        if page.truncated || page.start_offset > expected {
            self.gap = true;
            self.screen = None;
            self.pending.clear();
            self.text.clear();
            self.starts.clear();
            self.anchor = self.anchor.map(|_| 0);
        }
        if page.chunks.is_empty() {
            return;
        }
        let changed = if let Some(size) = page.terminal_size {
            let screen = self.screen.get_or_insert_with(|| TerminalScreen::new(size));
            screen.push_output(page);
            let update = screen.take();
            if update.rewrites_last_line {
                self.text.truncate(self.last_line());
            }
            let changed = self.text.len();
            self.text.push_str(&update.text);
            changed
        } else {
            self.push_pipe(page)
        };
        self.starts
            .truncate(self.starts.partition_point(|at| *at < changed));
        let removed = trim(&mut self.text);
        if removed != 0 {
            self.gap = true;
            self.anchor = self.anchor.map(|at| at.saturating_sub(removed));
            // Keep the wraps of the surviving rows. A cut inside a long
            // logical line leaves part of its first display row visible.
            let first = self
                .starts
                .partition_point(|at| *at <= removed)
                .saturating_sub(1);
            self.starts.drain(..first);
            for at in &mut self.starts {
                *at = at.saturating_sub(removed);
            }
        }
        if self.width > 0 {
            self.index_tail();
        }
    }

    fn last_line(&self) -> usize {
        self.text.rfind('\n').map_or(0, |p| p + 1)
    }

    /// Plain lines can be appended directly. A redraw needs the cursor and
    /// unfinished escapes from the previous read, up to the last newline.
    fn push_pipe(&mut self, page: &AgentExecutionOutput) -> usize {
        if self.pending.is_empty()
            && page
                .chunks
                .iter()
                .all(|chunk| chunk.text.chars().all(|c| c == '\n' || !c.is_control()))
        {
            let start = self.text.len();
            for chunk in &page.chunks {
                self.text.push_str(&chunk.text);
            }
            return start;
        }
        let start = self.last_line();
        if self.pending.is_empty() {
            self.pending.push_str(&self.text[start..]);
        }
        self.text.truncate(start);
        for chunk in &page.chunks {
            self.pending.push_str(&chunk.text);
        }
        self.gap |= trim(&mut self.pending) != 0;
        let raw = self.pending.as_bytes();
        let complete = complete_prefix_len(raw);
        self.text
            .push_str(&render_plain_text(&raw[..complete]).replace('\t', "    "));
        if let Some(end) = self.pending[..complete].rfind('\n') {
            self.pending.drain(..=end);
        }
        start
    }

    pub(in crate::tasks) fn reflow(&mut self, width: u16) {
        let width = usize::from(width.max(1));
        if self.width != width {
            self.width = width;
            self.starts.clear();
            self.index_tail();
        }
    }

    fn index_tail(&mut self) {
        let from = self.starts.pop().unwrap_or(0);
        let tail = &self.text[from..];
        if tail.is_ascii() {
            let mut start = from;
            for line in tail.split_inclusive('\n') {
                let len = line.trim_end_matches('\n').len().max(1);
                self.starts.extend((start..start + len).step_by(self.width));
                start += line.len();
            }
            return;
        }
        let mut column = 0;
        let mut new_line = true;
        for (i, g) in tail.grapheme_indices(true) {
            let width = if g == "\n" { 0 } else { g.width() };
            if new_line || (column > 0 && column + width > self.width) {
                self.starts.push(from + i);
                column = 0;
            }
            new_line = g == "\n";
            column += width;
        }
    }

    pub(in crate::tasks) fn rows(&self, height: usize) -> impl Iterator<Item = &str> {
        let first = self.top(height);
        (first..self.starts.len().min(first + height)).map(|i| {
            let end = self.starts.get(i + 1).copied().unwrap_or(self.text.len());
            self.text[self.starts[i]..end].trim_end_matches('\n')
        })
    }

    pub(super) fn max_scroll(&self, height: usize) -> usize {
        self.starts.len().saturating_sub(height)
    }

    pub(super) fn top(&self, height: usize) -> usize {
        let max = self.max_scroll(height);
        self.anchor.map_or(max, |anchor| {
            self.starts
                .partition_point(|&at| at <= anchor)
                .saturating_sub(1)
                .min(max)
        })
    }

    pub(in crate::tasks) fn following(&self) -> bool {
        self.anchor.is_none()
    }

    pub(super) fn scroll(&mut self, key: KeyCode, top: usize) {
        match key {
            KeyCode::End => self.anchor = None,
            KeyCode::Up | KeyCode::Char('k') | KeyCode::Home | KeyCode::PageUp => {
                self.anchor = Some(self.starts.get(top).copied().unwrap_or_default())
            }
            KeyCode::Down | KeyCode::Char('j') | KeyCode::PageDown if !self.following() => {
                self.anchor = self.starts.get(top).copied()
            }
            _ => {}
        }
    }
}

fn trim(text: &mut String) -> usize {
    let cut = aligned_start(
        text.as_bytes(),
        text.len().saturating_sub(EXEC_RETAINED_OUTPUT_BYTES),
    );
    text.drain(..cut);
    cut
}
