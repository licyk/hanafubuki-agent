// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! What the view puts in its caller's footer: the search query with its
//! caret, and the hints of select mode, a selection, search, a focused
//! activity, and the loading of older history. Each hint has shorter
//! forms for narrow terminals.

use ratatui::style::Stylize;
use ratatui::text::Span;
use ratatui::widgets::StatefulWidget;
use unicode_width::UnicodeWidthStr;

use super::search::Progress;
use super::*;
use crate::bottom_pane::TextAreaState;

/// The footer's rows, and the caret's column on the first one while the
/// query is edited.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct TranscriptFooter {
    pub(crate) lines: Vec<Line<'static>>,
    pub(crate) cursor_column: Option<u16>,
}

impl TranscriptView {
    pub(crate) fn browsing_footer(width: u16, height: u16) -> Vec<Line<'static>> {
        use crate::footer_hint::{Footer, Hint};
        let mut hints = vec![
            Hint::<()> {
                line: Line::from("Browsing").fg(crate::style::accent_color()),
                action: None,
                priority: 6,
            },
            Hint::key("←/→", "prompt", None, 4),
            Hint::key("↑/↓", "scroll", None, 2),
        ];
        if let Some(key) =
            crate::keymap::current().primary_label(crate::keymap::Action::OpenTranscript)
        {
            hints.push(Hint::key(&key, "details", None, 3));
        }
        hints.push(Hint::key("enter", "edit", None, 7));
        hints.push(Hint::key("esc", "back", None, 9));
        Footer::fit(hints, width, height).lines
    }

    pub(crate) fn footer(&self, width: u16, height: u16) -> Option<TranscriptFooter> {
        self.footer_for(width, height, "full transcript")
    }

    pub(crate) fn footer_for(
        &self,
        width: u16,
        height: u16,
        scope: &str,
    ) -> Option<TranscriptFooter> {
        if width == 0 || height == 0 {
            return None;
        }
        let has_selected_text = self.has_selection_range();
        if let Some((query, cursor)) = self.search_footer(width) {
            let mut lines = vec![query];
            let available = height - 1;
            if has_selected_text {
                lines.extend(selection_hint(width, available));
            } else {
                lines.extend(self.search_status_lines(width, available, scope));
            }
            return Some(TranscriptFooter {
                lines,
                cursor_column: Some(cursor),
            });
        }
        if self.select_mode.is_some() {
            let hints: &[&str] = if has_selected_text {
                &[
                    "arrows/hjkl/w/b/e move · 0/$/g/G ends · pgup/pgdn page · v/V mark · o swap · / find · y copy · enter copy & latest · esc clear · q close",
                    "arrows/hjkl move · o swap · y copy · enter copy & latest · esc clear · q close",
                    "y copy · enter copy & latest · esc clear · q close",
                    "enter copy · q close",
                ]
            } else {
                &[
                    "arrows/hjkl/w/b/e move · 0/$/g/G ends · pgup/pgdn page · v/V/shift+arrows mark · / find · n/N next · enter/q/esc close",
                    "arrows/hjkl/w/b/e move · 0/$/g/G ends · v/V mark · / find · enter/q/esc close",
                    "arrows/hjkl move · v/V mark · / find · enter/q/esc close",
                    "v mark · enter/q close",
                ]
            };
            return Some(navigation(hints.iter().copied(), width, height));
        }
        if has_selected_text {
            return Some(TranscriptFooter {
                lines: selection_hint(width, height),
                cursor_column: None,
            });
        }
        if self.search.is_reading() {
            return Some(TranscriptFooter {
                lines: self.search_status_lines(width, height, scope),
                cursor_column: None,
            });
        }
        if self.is_activity_focused() {
            return Some(navigation(
                [
                    "↑/↓ previous/next · enter details · esc back",
                    "enter details · esc back",
                    "esc back",
                ],
                width,
                height,
            ));
        }
        let status = self.navigation_status();
        let can_return = self.can_return_to_latest() && !self.tail_visible;
        if status.is_none() && !can_return {
            return None;
        }
        let status = status.unwrap_or_default();
        let navigation = if self.can_return_to_latest() {
            "esc latest"
        } else {
            ""
        };
        let joined = match (status.is_empty(), navigation.is_empty()) {
            (false, false) => format!("{status} · {navigation}"),
            (false, true) => status.to_owned(),
            (true, _) => navigation.to_owned(),
        };
        Some(self::navigation(
            [joined.as_str(), navigation, status],
            width,
            height,
        ))
    }

    pub(crate) fn navigation_status(&self) -> Option<&'static str> {
        match self.history {
            TranscriptHistoryState::LoadingOlder | TranscriptHistoryState::LoadingBeginning => {
                Some("↑ Loading earlier messages…")
            }
            TranscriptHistoryState::Failed => Some("Retry history: ctrl+home"),
            _ if self.unseen_activity => Some("New activity"),
            _ => None,
        }
    }

    /// The query as the editor shows it in one row, and the caret's column.
    fn search_footer(&self, width: u16) -> Option<(Line<'static>, u16)> {
        if !self.is_search_editing() || width == 0 {
            return None;
        }
        let area = Rect::new(0, 0, width, 1);
        let mut buffer = Buffer::empty(area);
        let prefix_width = width.saturating_sub(1).min(6);
        Line::from("Find: ")
            .dim()
            .render(Rect::new(0, 0, prefix_width, 1), &mut buffer);
        let query_area = Rect::new(prefix_width, 0, width - prefix_width, 1);
        let mut state = TextAreaState::default();
        StatefulWidget::render(&self.search.editor, query_area, &mut buffer, &mut state);
        let (cursor_column, _) = self
            .search
            .editor
            .cursor_pos_with_state(query_area, state)?;
        let mut spans = Vec::new();
        let mut column = 0;
        while column < width {
            let cell = &buffer[(column, 0)];
            spans.push(Span::styled(cell.symbol().to_string(), cell.style()));
            column += cell.symbol().width().max(1) as u16;
        }
        Some((Line::from(spans), cursor_column))
    }

    fn search_status_lines(&self, width: u16, height: u16, scope: &str) -> Vec<Line<'static>> {
        let search = &self.search;
        let reading = search.is_reading();
        let next_hint = "enter accept · ctrl+p older · ctrl+n newer";
        let exhausted_hint = format!("No more matches · {next_hint}");
        let (status, compact) = match search.progress {
            Progress::Idle | Progress::Found if reading => {
                ("ctrl+p older · ctrl+n newer", "ctrl+p older")
            }
            Progress::Idle if !search.editor.is_empty() => (next_hint, "enter accept"),
            Progress::Idle => ("Type to find", "Type to find"),
            Progress::Restart | Progress::Scanning(_) => ("Searching…", "Searching…"),
            Progress::AwaitingHistory if self.history == TranscriptHistoryState::Failed => {
                ("History unavailable · ctrl+p retry", "ctrl+p retry")
            }
            Progress::AwaitingHistory => ("Searching earlier history…", "Loading…"),
            Progress::Found => (next_hint, "enter accept"),
            Progress::Exhausted if reading && search.has_match() => (
                "No more matches · ctrl+p older · ctrl+n newer",
                "ctrl+p older",
            ),
            Progress::Exhausted if search.has_match() => (exhausted_hint.as_str(), "enter accept"),
            Progress::Exhausted => ("No matches", "No matches"),
        };
        let limit = if search.query_truncated {
            " · query limited to 4 KiB"
        } else {
            ""
        };
        let hints = if reading {
            vec![
                format!("Find · {status} · esc latest"),
                format!("Find · {compact} · esc latest"),
                "esc latest".to_owned(),
            ]
        } else {
            vec![
                format!("{status} · {scope} · esc cancel{limit}"),
                format!("{status} · esc cancel{limit}"),
                format!("{compact} · esc cancel"),
                format!("{compact} · esc"),
                "esc cancel".to_owned(),
            ]
        };
        navigation(hints.iter().map(String::as_str), width, height).lines
    }
}

fn selection_hint(width: u16, height: u16) -> Vec<Line<'static>> {
    navigation(
        [
            "ctrl+c copy · enter copy & follow · esc clear",
            "enter copy & follow · esc clear",
            "enter copy+↓ · esc",
            "esc clear",
        ],
        width,
        height,
    )
    .lines
}

/// Keep whole controls on separate rows before falling back to shorter labels.
fn navigation<'a>(
    variants: impl IntoIterator<Item = &'a str>,
    width: u16,
    height: u16,
) -> TranscriptFooter {
    use crate::footer_hint::{Footer, Hint};
    let mut lines = Vec::new();
    let mut variants = variants.into_iter().filter(|v| !v.is_empty()).peekable();
    while let Some(variant) = variants.next() {
        let last = variants.peek().is_none();
        // Compact variants put their return control last.
        let groups = variant
            .split(" · ")
            .enumerate()
            .map(|(i, g)| Hint::<()> {
                line: crate::key_hint::hint_line(g),
                action: None,
                priority: i as u8,
            })
            .collect::<Vec<_>>();
        if !last
            && groups.iter().any(|h| {
                h.line
                    .spans
                    .first()
                    .is_some_and(|s| s.width() > usize::from(width))
            })
        {
            continue;
        }
        let expanded = Footer::fit(groups, width, if last { height } else { u16::MAX });
        if expanded.height() <= height {
            lines = expanded.lines;
            break;
        }
    }
    TranscriptFooter {
        lines,
        cursor_column: None,
    }
}

#[cfg(test)]
mod tests;
