// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::TextArea;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::bottom_pane) enum Find {
    Forward,
    Backward,
    TillForward,
    TillBackward,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::bottom_pane) enum Motion {
    Left,
    Right,
    Up,
    Down,
    WordForward,
    WordBackward,
    WordEnd,
    LineStart,
    LineEnd,
}

impl TextArea {
    pub(in crate::bottom_pane) fn first_non_blank_of_current_line(&self) -> usize {
        let bol = self.beginning_of_current_line();
        let eol = self.end_of_current_line();
        self.text[bol..eol]
            .char_indices()
            .find_map(|(offset, ch)| (!ch.is_whitespace()).then_some(bol + offset))
            .unwrap_or(eol)
    }

    pub(in crate::bottom_pane) fn current_line_range_with_newline(&self) -> Range<usize> {
        let bol = self.beginning_of_current_line();
        let eol = self.end_of_current_line();
        let end = if eol < self.text.len() { eol + 1 } else { eol };
        bol..end
    }

    fn vim_word_end_exclusive(&self) -> usize {
        let end = self.end_of_next_word();
        let target = if end > self.cursor_pos {
            self.prev_atomic_boundary(end)
        } else {
            end
        };
        if target == self.cursor_pos && end < self.text.len() {
            self.end_of_next_word_from(end)
        } else {
            end
        }
    }

    fn vim_word_end_cursor(&self) -> usize {
        let end = self.vim_word_end_exclusive();
        if end > self.cursor_pos {
            self.prev_atomic_boundary(end)
        } else {
            end
        }
    }

    pub(in crate::bottom_pane) fn vim_line_end_cursor(&self) -> usize {
        let bol = self.beginning_of_current_line();
        let eol = self.end_of_current_line();
        if eol > bol {
            self.prev_atomic_boundary(eol).max(bol)
        } else {
            eol
        }
    }

    pub(crate) fn beginning_of_next_word(&self) -> usize {
        let Some(first_non_ws) = self.text[self.cursor_pos..].find(|c: char| !c.is_whitespace())
        else {
            return self.text.len();
        };
        let word_start = self.cursor_pos + first_non_ws;
        if word_start != self.cursor_pos {
            return self.adjust_pos_out_of_elements(word_start, /*prefer_start*/ true);
        }
        let end = self.end_of_next_word();
        if end >= self.text.len() {
            return self.text.len();
        }
        let Some(next_non_ws) = self.text[end..].find(|c: char| !c.is_whitespace()) else {
            return self.text.len();
        };
        self.adjust_pos_out_of_elements(end + next_non_ws, /*prefer_start*/ true)
    }

    pub(in crate::bottom_pane) fn move_vim_counted(&mut self, motion: Motion, count: usize) {
        if motion == Motion::LineEnd {
            if count > 1 {
                self.set_cursor(self.vim_counted_lines(count - 1).end);
            }
            self.set_cursor(self.vim_line_end_cursor());
            return;
        }
        let horizontal_boundary = match motion {
            Motion::Left => self.beginning_of_current_line(),
            Motion::Right => self.vim_line_end_cursor(),
            Motion::Up
            | Motion::Down
            | Motion::WordForward
            | Motion::WordBackward
            | Motion::WordEnd
            | Motion::LineStart
            | Motion::LineEnd => 0,
        };
        for _ in 0..count.min(self.text.len().saturating_add(1)) {
            let before = self.cursor_pos;
            match motion {
                Motion::Left => {
                    self.set_cursor(
                        self.prev_atomic_boundary(self.cursor_pos)
                            .max(horizontal_boundary),
                    );
                }
                Motion::Right => {
                    let next = self.next_atomic_boundary(self.cursor_pos);
                    self.set_cursor(next.min(horizontal_boundary).max(self.cursor_pos));
                }
                Motion::Up => self.move_cursor_up(),
                Motion::Down => self.move_cursor_down(),
                Motion::WordForward => self.set_cursor(self.beginning_of_next_word()),
                Motion::WordBackward => self.set_cursor(self.beginning_of_previous_word()),
                Motion::WordEnd => self.set_cursor(self.vim_word_end_cursor()),
                Motion::LineStart => self.set_cursor(self.beginning_of_current_line()),
                Motion::LineEnd => unreachable!(),
            }
            if before == self.cursor_pos {
                break;
            }
        }
    }

    pub(in crate::bottom_pane) fn vim_counted_lines(&self, count: usize) -> Range<usize> {
        let start = self.beginning_of_current_line();
        let mut end = start;
        for _ in 0..count.min(self.text.len().saturating_add(1)) {
            let eol = self.end_of_line(end);
            end = eol + usize::from(eol < self.text.len());
            if end == self.text.len() {
                break;
            }
        }
        start..end
    }
    pub(in crate::bottom_pane) fn linewise_range_for_vertical_motion(
        &self,
        motion: Motion,
        count: usize,
    ) -> Option<Range<usize>> {
        let current = self.current_line_range_with_newline();
        let range = match motion {
            Motion::Up => {
                let mut start = current.start;
                for _ in 0..count.min(self.text.len()) {
                    if start == 0 {
                        break;
                    }
                    start = self.beginning_of_line(start - 1);
                }
                start..current.end
            }
            Motion::Down => self.vim_counted_lines(count.saturating_add(1)),
            Motion::Left
            | Motion::Right
            | Motion::WordForward
            | Motion::WordBackward
            | Motion::WordEnd
            | Motion::LineStart
            | Motion::LineEnd => return None,
        };
        (!range.is_empty()).then_some(range)
    }

    pub(in crate::bottom_pane) fn target_for_motion(
        &mut self,
        motion: Motion,
        count: usize,
    ) -> usize {
        let original_cursor = self.cursor_pos;
        let original_preferred = self.preferred_col;
        if count > 1 {
            let target = if motion == Motion::Right {
                let line_end = self.end_of_current_line();
                for _ in 0..count.min(self.text.len()) {
                    let before = self.cursor_pos;
                    self.set_cursor(self.next_atomic_boundary(self.cursor_pos).min(line_end));
                    if before == self.cursor_pos {
                        break;
                    }
                }
                self.cursor_pos
            } else if motion == Motion::WordForward {
                self.move_vim_counted(motion, count - 1);
                // Only the final word of an operator stops at the line break.
                self.beginning_of_next_word()
                    .min(self.end_of_current_line())
            } else {
                self.move_vim_counted(motion, count);
                if motion == Motion::LineEnd {
                    self.end_of_current_line()
                } else if motion == Motion::WordEnd {
                    self.next_atomic_boundary(self.cursor_pos)
                        .min(self.text.len())
                } else {
                    self.cursor_pos
                }
            };
            self.cursor_pos = original_cursor;
            self.preferred_col = original_preferred;
            return target;
        }
        match motion {
            Motion::Left => self.set_cursor(
                self.prev_atomic_boundary(self.cursor_pos)
                    .max(self.beginning_of_current_line()),
            ),
            Motion::Right => self.move_cursor_right(),
            Motion::Up => self.move_cursor_up(),
            Motion::Down => self.move_cursor_down(),
            Motion::WordForward => self.set_cursor(self.beginning_of_next_word()),
            Motion::WordBackward => self.set_cursor(self.beginning_of_previous_word()),
            Motion::WordEnd => self.set_cursor(self.vim_word_end_exclusive()),
            Motion::LineStart => self.set_cursor(self.beginning_of_current_line()),
            Motion::LineEnd => self.set_cursor(self.end_of_current_line()),
        }
        let target = self.cursor_pos;
        self.cursor_pos = original_cursor;
        self.preferred_col = original_preferred;
        target
    }

    // ####### Input Functions #######
    pub(in crate::bottom_pane) fn find_vim_character(
        &self,
        motion: Find,
        target: char,
    ) -> Option<Range<usize>> {
        let origin = self.cursor_pos;
        match motion {
            Find::Forward | Find::TillForward => {
                let line_end = self.end_of_current_line();
                if origin >= line_end {
                    return None;
                }
                let start = self.next_atomic_boundary(origin);
                self.text[start..line_end]
                    .grapheme_indices(/*is_extended*/ true)
                    .find(|(offset, grapheme)| {
                        grapheme.starts_with(target) && self.is_vim_command_target(start + offset)
                    })
                    .map(|(offset, grapheme)| start + offset..start + offset + grapheme.len())
            }
            Find::Backward | Find::TillBackward => {
                let line_start = self.beginning_of_current_line();
                self.text[line_start..origin]
                    .grapheme_indices(/*is_extended*/ true)
                    .rev()
                    .find(|(offset, grapheme)| {
                        grapheme.starts_with(target)
                            && self.is_vim_command_target(line_start + offset)
                    })
                    .map(|(offset, grapheme)| {
                        let start = line_start + offset;
                        start..start + grapheme.len()
                    })
            }
        }
    }

    pub(in crate::bottom_pane) fn is_vim_command_target(&self, position: usize) -> bool {
        !self.elements.iter().any(|e| e.range.contains(&position))
    }
}
