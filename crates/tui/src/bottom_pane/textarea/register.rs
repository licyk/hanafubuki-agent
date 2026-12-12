// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::{TextArea, TextElement};
use std::ops::Range;

/// A copy uses byte offsets relative to the copied region, independent of
/// where the user moves the cursor before pasting.
#[derive(Clone, Debug)]
pub(in crate::bottom_pane) struct Fragment {
    pub(in crate::bottom_pane) text: String,
    elements: Vec<TextElement>,
}

impl Fragment {
    pub(in crate::bottom_pane) fn spans(
        &self,
    ) -> impl Iterator<Item = (Range<usize>, Option<&str>, bool)> {
        self.elements
            .iter()
            .map(|e| (e.range.clone(), e.link.as_deref(), e.command))
    }
}

impl TextArea {
    pub(in crate::bottom_pane) fn fragment(&self, range: Range<usize>) -> Fragment {
        let range = self.expand_range_to_element_boundaries(range);
        let elements = self
            .elements
            .iter()
            .filter(|e| e.range.start >= range.start && e.range.end <= range.end)
            .map(|e| {
                let mut e = e.clone();
                e.range = e.range.start - range.start..e.range.end - range.start;
                e
            })
            .collect();
        Fragment {
            text: self.text[range].to_owned(),
            elements,
        }
    }

    pub(in crate::bottom_pane) fn take_cut(&mut self) -> Option<Fragment> {
        self.kill_buffer.take()
    }

    pub(super) fn kill_range(&mut self, range: Range<usize>) {
        if !range.is_empty() {
            self.kill_buffer = Some(self.fragment(range.clone()));
            self.replace_range(range, "");
        }
    }

    pub fn yank(&mut self) {
        if let Some(clip) = self.kill_buffer.take() {
            self.insert_str(&clip.text);
            self.kill_buffer = Some(clip);
        }
    }
}
