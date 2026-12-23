// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! Width-specific layouts, kept only for recently displayed entries.
//!
//! A layout is kept for an entry's revision, width and presentation: an
//! entry that changes in place is laid out again at its next revision, and
//! one that animates (a spinner, a timer) when its tick changes, at most
//! once a frame, so measuring and painting share it.

use std::collections::HashMap;
use std::sync::Weak;

use super::*;

const MAX_CACHED_ENTRIES: usize = 64;
const MAX_CACHED_LAYOUT_BYTES: usize = 8 * 1024 * 1024;

/// An activity's lines in the compact presentation, and what its details
/// would add.
pub(super) struct ActivityTranscriptLines {
    pub(super) activity: Vec<Line<'static>>,
    pub(super) disclosure: Option<ActivityDisclosure>,
}

/// The activity's lines with a control row that discloses or hides its
/// details, outside the selectable text.
pub(super) fn activity_layout(
    lines: ActivityTranscriptLines,
    width: u16,
    expanded: bool,
) -> TextLayout {
    let has_details = !lines.activity.is_empty() && (expanded || lines.disclosure.is_some());
    let layout = TextLayout::new(lines.activity, width);
    if !has_details {
        return layout;
    }
    if matches!(lines.disclosure, Some(ActivityDisclosure::Header)) {
        return layout.with_header_disclosure();
    }
    let label = match (expanded, lines.disclosure) {
        (true, Some(ActivityDisclosure::OutputLines(_))) => "− Show less".to_owned(),
        (true, Some(ActivityDisclosure::Generic | ActivityDisclosure::Header) | None) => {
            "− Hide details".to_owned()
        }
        (false, Some(ActivityDisclosure::OutputLines(count))) => {
            let noun = if count == 1 { "line" } else { "lines" };
            format!("+ {count} {noun}")
        }
        (false, Some(ActivityDisclosure::Generic | ActivityDisclosure::Header) | None) => {
            "+ Show details".to_owned()
        }
    };
    layout.with_disclosure_control(label)
}

fn cell_content_layout(
    cell: &dyn HistoryCell,
    width: u16,
    mode: HistoryRenderMode,
    presentation: CellPresentation,
    members: &std::collections::HashSet<String>,
) -> TextLayout {
    if presentation.disclosure {
        let group = (presentation.expanded && !presentation.detailed)
            .then(|| cell.open_tool_group(width, members))
            .flatten();
        let (activity, headers) = match group {
            Some(group) => (group.lines, group.headers),
            None => (
                if presentation.expanded {
                    cell.expanded_lines(width)
                } else {
                    cell.compact_lines(width)
                },
                Vec::new(),
            ),
        };
        activity_layout(
            ActivityTranscriptLines {
                activity,
                disclosure: cell.activity_disclosure(width),
            },
            width,
            presentation.expanded,
        )
        .with_member_headers(headers)
    } else {
        TextLayout::linked(
            transcript_entry_lines(
                cell,
                width,
                presentation.detailed,
                mode,
                presentation.retained,
            ),
            width,
        )
    }
}

#[derive(Default)]
pub(super) struct LayoutCache {
    entries: HashMap<usize, CachedLayout>,
    bytes: usize,
    frame: u64,
    clock: u64,
    /// Bumped when everything is cleared, for the tail's own measurement cache.
    generation: u64,
}

struct CachedLayout {
    theme_revision: u64,
    source: Weak<dyn HistoryCell>,
    revision: u64,
    width: u16,
    presentation: CellPresentation,
    layout: Arc<TextLayout>,
    rendered_frame: u64,
    animation_tick: Option<u64>,
    last_used: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct CellPresentation {
    separated: bool,
    expanded: bool,
    disclosure: bool,
    detailed: bool,
    /// Laid out to be laid out again, not written into the scrollback.
    retained: bool,
}

impl TranscriptView {
    /// Use the painted rows, not every live entry in the session. A held
    /// selection or a scrolled view keeps its frozen revision.
    pub(crate) fn needs_animation(&self) -> bool {
        self.is_following()
            && self.snapshot().is_none()
            && self.visible.iter().any(|visible| visible.layout.animated)
    }

    fn content_presentation(
        &mut self,
        cell: &dyn HistoryCell,
        full_content: bool,
        mode: HistoryRenderMode,
    ) -> CellPresentation {
        let ids = cell.activity_ids();
        let disclosure = !self.detailed && mode == HistoryRenderMode::Rich && !ids.is_empty();
        let manually_expanded = self.disclosure.is_expanded(&ids);
        if manually_expanded {
            self.disclosure.expanded.extend(ids);
        }
        CellPresentation {
            separated: false,
            expanded: disclosure && (full_content || manually_expanded),
            disclosure,
            detailed: full_content,
            retained: !self.scrollback_tail,
        }
    }

    /// The layout an entry is shown with: search's match, a pinned
    /// revision, or the current one.
    pub(super) fn layout(
        &mut self,
        cells: &[Arc<dyn HistoryCell>],
        index: usize,
    ) -> Option<Arc<TextLayout>> {
        let snapshot = self.snapshot_cells();
        let cells = snapshot.as_deref().unwrap_or(cells);
        if index >= cells.len() {
            return None;
        }
        let key = self.entry_key(cells, index);
        if let Some(layout) = self.search.match_layout(key) {
            return Some(layout);
        }
        self.base_layout(cells, index)
    }

    /// The manual disclosure and retained revisions, without search's
    /// expansion of its match. Called with the snapshot's cells, if any.
    pub(super) fn base_layout(
        &mut self,
        cells: &[Arc<dyn HistoryCell>],
        index: usize,
    ) -> Option<Arc<TextLayout>> {
        let key = self.entry_key(cells, index);
        if let Some(layout) = self
            .snapshot()
            .and_then(|snapshot| snapshot.pinned.get(&key))
        {
            return Some(Arc::clone(layout));
        }
        self.current_layout(cells, index)
    }

    /// The current revision, without a reader's retained snapshot.
    pub(super) fn current_layout(
        &mut self,
        cells: &[Arc<dyn HistoryCell>],
        index: usize,
    ) -> Option<Arc<TextLayout>> {
        self.entry_layout(cells, index, self.detailed)
    }

    pub(super) fn entry_layout(
        &mut self,
        cells: &[Arc<dyn HistoryCell>],
        index: usize,
        full_content: bool,
    ) -> Option<Arc<TextLayout>> {
        let width = self.area.width.max(1);
        let (hidden, presentation) = self.layout_presentation(cells, index, full_content)?;
        if hidden {
            return Some(Arc::new(TextLayout::new(Vec::new(), width)));
        }
        Some(self.layout_for(&cells[index], width, presentation))
    }

    /// The layout condition of entry `index`: whether it is hidden, and its
    /// presentation.
    pub(super) fn layout_presentation(
        &mut self,
        cells: &[Arc<dyn HistoryCell>],
        index: usize,
        full_content: bool,
    ) -> Option<(bool, CellPresentation)> {
        let cell = cells.get(index)?;
        let mode = self.mode;
        if !full_content && mode == HistoryRenderMode::Rich && self.tool_hidden(cell.as_ref()) {
            return Some((
                true,
                CellPresentation {
                    separated: false,
                    expanded: false,
                    disclosure: false,
                    detailed: full_content,
                    retained: !self.scrollback_tail,
                },
            ));
        }
        let mut presentation = self.content_presentation(cell.as_ref(), full_content, mode);
        let after_header = index.checked_sub(1).is_some_and(|i| {
            cells[i]
                .as_any()
                .is::<crate::history_cell::SessionHeaderHistoryCell>()
        });
        let prompt_padding = after_header
            && mode == HistoryRenderMode::Rich
            && cell.as_any().is::<crate::history_cell::UserHistoryCell>();
        presentation.separated = (index > 0 || self.leading_separator)
            && !cell.is_stream_continuation()
            && !prompt_padding;
        Some((false, presentation))
    }

    /// Lays `cell` out for `presentation` at `width`, reusing its cached
    /// layout while the condition holds.
    pub(super) fn layout_for(
        &mut self,
        cell: &Arc<dyn HistoryCell>,
        width: u16,
        presentation: CellPresentation,
    ) -> Arc<TextLayout> {
        let mode = self.mode;
        self.cache.get(cell, width, presentation, || {
            cell_content_layout(
                cell.as_ref(),
                width,
                mode,
                presentation,
                &self.disclosure.members,
            )
        })
    }
}

impl LayoutCache {
    pub(super) fn begin_frame(&mut self) {
        self.frame = self.frame.wrapping_add(1);
    }

    pub(super) fn generation(&self) -> u64 {
        self.generation
    }

    pub(super) fn get(
        &mut self,
        cell: &Arc<dyn HistoryCell>,
        width: u16,
        presentation: CellPresentation,
        render: impl FnOnce() -> TextLayout,
    ) -> Arc<TextLayout> {
        let key = Arc::as_ptr(cell).cast::<()>() as usize;
        let source = Arc::downgrade(cell);
        let revision = cell.revision();
        let theme_revision = crate::render::highlight::syntax_theme_revision();
        let animation_tick = cell.transcript_animation_tick();
        let frame = self.frame;
        self.clock = self.clock.wrapping_add(1);
        let clock = self.clock;
        if let Some(entry) = self.entries.get_mut(&key).filter(|entry| {
            entry.source.strong_count() > 0
                && entry.source.ptr_eq(&source)
                && entry.theme_revision == theme_revision
                && entry.width == width
                && entry.presentation == presentation
                && entry.revision == revision
                && (entry.rendered_frame == frame || entry.animation_tick == animation_tick)
        }) {
            entry.last_used = clock;
            return Arc::clone(&entry.layout);
        }
        let mut layout = render();
        layout.animated = animation_tick.is_some();
        let layout = Arc::new(if presentation.separated {
            layout.with_leading_separator()
        } else {
            layout
        });
        let bytes = layout.text().len();
        if let Some(old) = self.entries.insert(
            key,
            CachedLayout {
                theme_revision,
                source,
                revision,
                width,
                presentation,
                layout,
                rendered_frame: frame,
                animation_tick,
                last_used: clock,
            },
        ) {
            self.bytes -= old.layout.text().len();
        }
        self.bytes += bytes;
        let layout = Arc::clone(&self.entries[&key].layout);
        self.evict();
        layout
    }

    pub(super) fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
        self.generation = self.generation.wrapping_add(1);
    }

    fn evict(&mut self) {
        // A single oversized entry stays rather than be laid out again on
        // every frame it is visible.
        while self.entries.len() > 1
            && (self.entries.len() > MAX_CACHED_ENTRIES || self.bytes > MAX_CACHED_LAYOUT_BYTES)
        {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(key, _)| *key)
                .expect("entries is not empty");
            let entry = self.entries.remove(&oldest).expect("key came from entries");
            self.bytes -= entry.layout.text().len();
        }
    }
}

#[cfg(test)]
mod tests;
