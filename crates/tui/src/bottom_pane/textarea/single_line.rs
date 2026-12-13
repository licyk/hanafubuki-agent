// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! Single-line editing strips line breaks and keeps a grapheme-aligned cursor viewport.

use std::borrow::Cow;

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use super::TextArea;

impl TextArea {
    pub(crate) fn is_multiline(&self) -> bool {
        !self.single_line
    }

    pub(crate) fn new_single_line() -> Self {
        Self {
            single_line: true,
            ..Self::new()
        }
    }

    pub(super) fn filter_line_breaks<'a>(&self, text: &'a str) -> Cow<'a, str> {
        if self.single_line && text.contains(['\r', '\n']) {
            Cow::Owned(text.replace(['\r', '\n'], ""))
        } else {
            Cow::Borrowed(text)
        }
    }

    /// Where the visible part of the line starts when `width` columns show
    /// it with the cursor in view, and the cursor's column in it.
    pub(crate) fn single_line_viewport(&self, width: u16) -> (usize, u16) {
        Self::line_viewport(&self.text, self.cursor_pos, width)
    }

    pub(in crate::bottom_pane) fn line_viewport(
        text: &str,
        cursor: usize,
        width: u16,
    ) -> (usize, u16) {
        let cursor_width = text[cursor..]
            .graphemes(true)
            .next()
            .map_or(1, UnicodeWidthStr::width)
            .max(1)
            .min(usize::from(width));
        let mut start = cursor;
        let mut column = 0;
        for (offset, grapheme) in text[..cursor].grapheme_indices(true).rev() {
            if grapheme.ends_with('\n') {
                break;
            }
            let grapheme_width = grapheme.width();
            if column + grapheme_width > usize::from(width).saturating_sub(cursor_width) {
                break;
            }
            start = offset;
            column += grapheme_width;
        }
        (start, column as u16)
    }
}
