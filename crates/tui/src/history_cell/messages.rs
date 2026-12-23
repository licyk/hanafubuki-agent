// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).
// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The messages of the conversation: yours, and the model's answer.
//!
//! An answer streams as [`AgentMessageCell`]s, rows rendered at the width
//! the stream started at and committed as they complete. When the stream
//! ends, the app replaces them with one [`AgentMarkdownCell`] holding the
//! answer's Markdown, which renders itself for the width it is shown at
//! (Codex's consolidation): a resize lays its tables, lists and prose out
//! again. A replayed answer is an [`AgentMarkdownCell`] from the start.

use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use ratatui::style::Stylize;
use ratatui::text::Line;

use super::markdown_cache::MarkdownRenderCache;
use super::{
    next_activity_id, plain_lines, raw_lines_from_source, ActivityDisclosure, HistoryCell,
};
use crate::markdown_render::ListSpacing;
use crate::render::line_utils::prefix_lines;
use crate::style::user_message_style;
use crate::terminal_hyperlinks::{adaptive_wrap_hyperlink_lines, visible_lines, HyperlinkLine};
use crate::ui_consts::LIVE_PREFIX_COLS;
use crate::user_message::UserMessage;
use crate::wrapping::{word_wrap_lines, RtOptions};

/// The wrapped rows of a message of yours shown collapsed; a longer one has
/// a control.
const USER_MESSAGE_MAX_ROWS: usize = 12;

#[derive(Debug)]
pub(crate) struct UserHistoryCell {
    /// The text as sent, image labels and all.
    pub message: String,
    /// `[Image #N: name]` for each of its images.
    images: Vec<String>,
    /// Whether it started its turn. A message sent into a running turn
    /// (steering) is shown as a prompt but has no turn of its own.
    starts_turn: bool,
    activity_id: String,
}

impl UserHistoryCell {
    pub(crate) fn prompt_preview(&self) -> Option<String> {
        crate::user_message::prompt_preview(&self.message, !self.images.is_empty())
    }

    /// Whether the message started a turn, which an edit restarts.
    pub(crate) fn starts_turn(&self) -> bool {
        self.starts_turn
    }

    /// The message wrapped at `width`, behind its `›`, then a row for each
    /// image.
    fn rows(&self, width: u16) -> Vec<Line<'static>> {
        let wrap_width = width
            .saturating_sub(
                LIVE_PREFIX_COLS + 1, /* keep a one-column right margin for wrapping */
            )
            .max(1);
        let style = user_message_style();
        let wrapped = word_wrap_lines(
            crate::user_message::display_text(&self.message)
                .split('\n')
                .map(|l| Line::from(l.to_owned()).style(style)),
            // Wrap algorithm matches textarea.rs.
            RtOptions::new(usize::from(wrap_width))
                .wrap_algorithm(textwrap::WrapAlgorithm::FirstFit),
        );
        let mut rows = prefix_lines(wrapped, "› ".bold().dim(), "  ".into());
        rows.extend(
            self.images
                .iter()
                .map(|image| Line::from(vec!["  ".into(), image.clone().cyan()]).style(style)),
        );
        rows
    }

    /// `rows` between a blank row above and below, in the message's style.
    fn framed(rows: Vec<Line<'static>>) -> Vec<Line<'static>> {
        let style = user_message_style();
        let mut lines = vec![Line::from("").style(style)];
        lines.extend(rows);
        lines.push(Line::from("").style(style));
        lines
    }
}

impl HistoryCell for UserHistoryCell {
    fn display_lines(&self, width: u16) -> Vec<Line<'static>> {
        Self::framed(self.rows(width))
    }

    /// A long message shows its first rows.
    fn compact_lines(&self, width: u16) -> Vec<Line<'static>> {
        let mut rows = self.rows(width);
        rows.truncate(USER_MESSAGE_MAX_ROWS);
        Self::framed(rows)
    }

    fn raw_lines(&self) -> Vec<Line<'static>> {
        raw_lines_from_source(&self.message)
    }

    fn copy_source(&self) -> Option<String> {
        Some(self.message.clone())
    }

    fn activity_ids(&self) -> Vec<String> {
        vec![self.activity_id.clone()]
    }

    fn activity_disclosure(&self, width: u16) -> Option<ActivityDisclosure> {
        let rows = self.rows(width).len();
        (rows > USER_MESSAGE_MAX_ROWS)
            .then(|| ActivityDisclosure::OutputLines(rows - USER_MESSAGE_MAX_ROWS))
    }
}

pub(crate) fn new_user_prompt(message: &UserMessage) -> UserHistoryCell {
    user_prompt(message.text.clone(), message.image_rows())
}

/// A message sent into a running turn, `images` its images' rows.
pub(crate) fn new_steering_prompt(message: &UserMessage) -> UserHistoryCell {
    steering_prompt(message.text.clone(), message.image_rows())
}

/// A message as sent, `images` its images' rows.
pub(crate) fn user_prompt(message: String, images: Vec<String>) -> UserHistoryCell {
    prompt(message, images, true)
}

/// A message sent into a running turn, as [`user_prompt`].
pub(crate) fn steering_prompt(message: String, images: Vec<String>) -> UserHistoryCell {
    prompt(message, images, false)
}

fn prompt(message: String, images: Vec<String>, starts_turn: bool) -> UserHistoryCell {
    UserHistoryCell {
        message,
        images,
        starts_turn,
        activity_id: next_activity_id("user:"),
    }
}

/// One stream of an answer or a plan: its cells until it is consolidated.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct StreamId(u64);

impl StreamId {
    pub(crate) fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// Rows of a streaming answer, rendered at the width its stream started at,
/// with their links.
#[derive(Debug)]
pub(crate) struct AgentMessageCell {
    pub(crate) work: Option<super::MessageWork>,
    lines: Vec<HyperlinkLine>,
    is_first_line: bool,
    stream: StreamId,
}

impl AgentMessageCell {
    pub(crate) fn new(lines: Vec<HyperlinkLine>, is_first_line: bool, stream: StreamId) -> Self {
        Self {
            lines,
            is_first_line,
            work: None,
            stream,
        }
    }
}

impl HistoryCell for AgentMessageCell {
    fn tool_turn(&self) -> Option<Arc<super::TurnTools>> {
        self.work.as_ref()?.parent()
    }
    fn display_lines(&self, width: u16) -> Vec<Line<'static>> {
        visible_lines(self.display_hyperlink_lines(width))
    }

    fn display_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        adaptive_wrap_hyperlink_lines(
            &self.lines,
            RtOptions::new(width as usize)
                .initial_indent(if self.is_first_line {
                    "• ".dim().into()
                } else {
                    "  ".into()
                })
                .subsequent_indent("  ".into()),
        )
    }

    fn transcript_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        self.display_hyperlink_lines(width)
    }

    fn compact_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        self.display_hyperlink_lines(width)
    }

    fn retained_hyperlink_lines(&self, width: u16, _detailed: bool) -> Vec<HyperlinkLine> {
        self.display_hyperlink_lines(width)
    }

    fn raw_lines(&self) -> Vec<Line<'static>> {
        plain_lines(visible_lines(self.lines.clone()))
    }

    fn is_stream_continuation(&self) -> bool {
        !self.is_first_line
    }

    fn stream_id(&self) -> Option<StreamId> {
        Some(self.stream)
    }
}

/// A stream's mutable tail: the rows it does not commit yet (a table
/// arriving, a ```` ```md ```` fence, the line still arriving), shown after
/// its committed rows as they would be committed now. A live entry, which
/// the stream's end empties and its consolidation takes away.
#[derive(Debug)]
pub(crate) struct StreamTailCell {
    shown: Option<Box<dyn HistoryCell>>,
    stream: StreamId,
}

impl StreamTailCell {
    pub(crate) fn new(stream: StreamId) -> Self {
        Self {
            shown: None,
            stream,
        }
    }

    /// From now on the tail shows `shown`'s rows, or nothing.
    pub(crate) fn show(&mut self, shown: Option<Box<dyn HistoryCell>>) {
        self.shown = shown;
    }
}

impl HistoryCell for StreamTailCell {
    fn tool_turn(&self) -> Option<Arc<super::TurnTools>> {
        self.shown.as_ref()?.tool_turn()
    }
    fn display_lines(&self, width: u16) -> Vec<Line<'static>> {
        self.shown
            .as_ref()
            .map_or_else(Vec::new, |shown| shown.display_lines(width))
    }

    fn display_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        self.shown
            .as_ref()
            .map_or_else(Vec::new, |shown| shown.display_hyperlink_lines(width))
    }

    fn transcript_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        self.display_hyperlink_lines(width)
    }

    fn compact_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        self.display_hyperlink_lines(width)
    }

    fn retained_hyperlink_lines(&self, width: u16, _detailed: bool) -> Vec<HyperlinkLine> {
        self.display_hyperlink_lines(width)
    }

    fn raw_lines(&self) -> Vec<Line<'static>> {
        self.shown
            .as_ref()
            .map_or_else(Vec::new, |shown| shown.raw_lines())
    }

    fn is_stream_continuation(&self) -> bool {
        self.shown
            .as_ref()
            .is_some_and(|shown| shown.is_stream_continuation())
    }

    fn stream_id(&self) -> Option<StreamId> {
        Some(self.stream)
    }
}

/// A finished answer: its Markdown, rendered for the width it is shown at.
/// Scrollback writes it with Codex's spacing of the terminal's scrollback;
/// a view that lays entries out again spaces its lists uniformly.
///
/// The session's directory is kept with it, so its local file links read
/// the same after a resize.
#[derive(Debug)]
pub(crate) struct AgentMarkdownCell {
    pub(crate) work: Option<super::MessageWork>,
    source: String,
    cwd: String,
    rendered: MarkdownRenderCache,
}

impl AgentMarkdownCell {
    /// `source` is the answer's Markdown as the model wrote it, not its
    /// rendered rows.
    pub(crate) fn new(source: String, cwd: String) -> Self {
        Self {
            source,
            work: None,
            cwd,
            rendered: MarkdownRenderCache::default(),
        }
    }

    fn render(&self, width: u16, list_spacing: ListSpacing) -> Vec<HyperlinkLine> {
        self.rendered.render(width, list_spacing, || {
            // Two columns for the `• ` or `  ` in front of each row.
            let wrap_width = usize::from(width.saturating_sub(2)).max(1);
            let lines = crate::markdown::render_markdown_agent_with_list_spacing(
                &self.source,
                Some(wrap_width),
                Some(&self.cwd),
                list_spacing,
            );
            // As the stream's rows show (`AgentMessageCell`), so the
            // answer keeps its rows when its stream is consolidated.
            adaptive_wrap_hyperlink_lines(
                &lines,
                RtOptions::new(usize::from(width))
                    .initial_indent("• ".dim().into())
                    .subsequent_indent("  ".into()),
            )
        })
    }
}

impl HistoryCell for AgentMarkdownCell {
    fn tool_turn(&self) -> Option<Arc<super::TurnTools>> {
        self.work.as_ref()?.parent()
    }
    fn display_lines(&self, width: u16) -> Vec<Line<'static>> {
        visible_lines(self.display_hyperlink_lines(width))
    }

    fn retained_lines(&self, width: u16, detailed: bool) -> Vec<Line<'static>> {
        visible_lines(self.retained_hyperlink_lines(width, detailed))
    }

    fn display_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        self.render(width, ListSpacing::AfterMultiline)
    }

    fn transcript_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        self.display_hyperlink_lines(width)
    }

    fn compact_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        self.display_hyperlink_lines(width)
    }

    fn retained_hyperlink_lines(&self, width: u16, _detailed: bool) -> Vec<HyperlinkLine> {
        self.render(width, ListSpacing::Uniform)
    }

    fn raw_lines(&self) -> Vec<Line<'static>> {
        raw_lines_from_source(&self.source)
    }

    fn copy_source(&self) -> Option<String> {
        Some(self.source.clone())
    }
}

/// The span of `cells` that `stream`'s cells take: from its first to its
/// last, with whatever was inserted among them.
pub(crate) fn stream_span(
    cells: &[Arc<dyn HistoryCell>],
    stream: StreamId,
) -> Option<Range<usize>> {
    let first = cells
        .iter()
        .position(|cell| cell.stream_id() == Some(stream))?;
    let last = cells
        .iter()
        .rposition(|cell| cell.stream_id() == Some(stream))?;
    Some(first..last + 1)
}

/// The last index of each stream's tail entry in a transcript's cells.
/// An entry is used only while `cells` still holds the same cell there;
/// after a change that moved it without telling the index, the index is
/// found again by scanning, once.
#[derive(Default)]
pub(crate) struct TailIndex {
    tails: Vec<(Arc<dyn HistoryCell>, usize)>,
}

impl TailIndex {
    /// Drops what is cached: `cells` was rebuilt, spliced or cleared.
    pub(crate) fn invalidate(&mut self) {
        self.tails.clear();
    }

    /// The last index of `tail` in `cells`; a cached index counts only
    /// while `cells` still holds `tail` there.
    pub(crate) fn find(
        &mut self,
        cells: &[Arc<dyn HistoryCell>],
        tail: &Arc<dyn HistoryCell>,
    ) -> Option<usize> {
        self.tails.retain(|(cached, index)| {
            cells
                .get(*index)
                .is_some_and(|cell| Arc::ptr_eq(cell, cached))
        });
        if let Some((_, index)) = self
            .tails
            .iter()
            .find(|(cached, _)| Arc::ptr_eq(cached, tail))
        {
            return Some(*index);
        }
        let index = cells.iter().rposition(|cell| Arc::ptr_eq(cell, tail))?;
        self.tails.push((Arc::clone(tail), index));
        Some(index)
    }

    /// `cell` before `tail`, whose last entry `cells` holds; last when it
    /// no longer holds it.
    pub(crate) fn insert_before(
        &mut self,
        cells: &mut Vec<Arc<dyn HistoryCell>>,
        cell: Arc<dyn HistoryCell>,
        tail: &Arc<dyn HistoryCell>,
    ) {
        let Some(index) = self.find(cells, tail) else {
            cells.push(cell);
            return;
        };
        cells.insert(index, cell);
        for (_, at) in &mut self.tails {
            if *at >= index {
                *at += 1;
            }
        }
    }
}

/// `stream`'s cells in `span` replaced by `consolidated`; a cell inserted
/// among them follows it.
pub(crate) fn splice_stream(
    cells: &mut Vec<Arc<dyn HistoryCell>>,
    span: Range<usize>,
    stream: StreamId,
    consolidated: Arc<dyn HistoryCell>,
) {
    let others = cells[span.clone()]
        .iter()
        .filter(|cell| cell.stream_id() != Some(stream))
        .cloned()
        .collect::<Vec<_>>();
    cells.splice(span, std::iter::once(consolidated).chain(others));
}

#[cfg(test)]
mod tests;
