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
use crate::footer_hint::{Footer, Hint, KeyFooter, Keys};
use crate::key_hint::{ctrl, plain, shift, KeyBinding};
use crate::keymap::Action;
use ratatui::crossterm::event::KeyCode::*;

/// The footer's rows, and the caret's column on the first one while the
/// query is edited.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct TranscriptFooter {
    pub(crate) hints: KeyFooter,
    pub(crate) cursor_column: Option<u16>,
}

impl TranscriptView {
    pub(crate) fn browsing_footer(width: u16, height: u16) -> KeyFooter {
        let mut hints = vec![
            Hint {
                line: Line::from("Browsing").fg(crate::style::accent_color()),
                action: None,
                priority: 6,
            },
            Hint::keys([("←", plain(Left)), ("→", plain(Right))], "prompt", 4),
            Hint::keys([("↑", plain(Up)), ("↓", plain(Down))], "scroll", 2),
        ];
        hints.extend(Hint::bound(Action::OpenTranscript, "details", 3).map(Hint::grouped));
        hints.push(Hint::keys([("enter", plain(Enter))], "edit", 7));
        hints.push(Hint::keys([("esc", plain(Esc))], "back", 9));
        Footer::fit_keys(hints, width, height)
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
            let mut hints = Footer::plain(vec![query]);
            let available = height - 1;
            if has_selected_text {
                hints.stack(selection_hint(width, available));
            } else {
                hints.stack(self.search_status_lines(width, available, scope));
            }
            return Some(TranscriptFooter {
                hints,
                cursor_column: Some(cursor),
            });
        }
        if self.select_mode.is_some() {
            let hints: &[&str] = if has_selected_text {
                &[
                    "←/↓/↑/→/h/j/k/l/w/b/e move · 0/$/g/G ends · pgup/pgdn page · v/V mark · o swap · / find · y copy · enter copy & latest · esc clear · q close",
                    "←/↓/↑/→/h/j/k/l move · o swap · y copy · enter copy & latest · esc clear · q close",
                    "y copy · enter copy & latest · esc clear · q close",
                    "enter copy · q close",
                ]
            } else {
                &[
                    "←/↓/↑/→/h/j/k/l/w/b/e move · 0/$/g/G ends · pgup/pgdn page · v/V/shift+arrows mark · / find · n/N next · enter/q/esc close",
                    "←/↓/↑/→/h/j/k/l/w/b/e move · 0/$/g/G ends · v/V mark · / find · enter/q/esc close",
                    "←/↓/↑/→/h/j/k/l move · v/V mark · / find · enter/q/esc close",
                    "v mark · enter/q close",
                ]
            };
            return Some(navigation(hints.iter().copied(), width, height));
        }
        if has_selected_text {
            return Some(TranscriptFooter {
                hints: selection_hint(width, height),
                cursor_column: None,
            });
        }
        if self.search.is_reading() {
            return Some(TranscriptFooter {
                hints: self.search_status_lines(width, height, scope),
                cursor_column: None,
            });
        }
        if self.is_activity_focused() {
            return Some(navigation(
                [
                    "↑ previous · ↓ next · enter details · esc back",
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

    pub(crate) fn status_hint(&self, width: u16) -> KeyFooter {
        navigation(self.navigation_status(), width, 1).hints
    }

    fn navigation_status(&self) -> Option<&'static str> {
        match self.history {
            TranscriptHistoryState::LoadingOlder | TranscriptHistoryState::LoadingBeginning => {
                Some("↑ Loading earlier messages…")
            }
            TranscriptHistoryState::Failed => Some("Retry history"),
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

    fn search_status_lines(&self, width: u16, height: u16, scope: &str) -> KeyFooter {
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
        navigation(hints.iter().map(String::as_str), width, height).hints
    }
}

fn selection_hint(width: u16, height: u16) -> KeyFooter {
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
    .hints
}

/// These are the fixed search and selection commands. Keymap actions
/// use their configured label and stroke together.
fn control(group: &str, priority: u8) -> Hint<Keys<KeyBinding>> {
    let (keys, label) = group.split_once(' ').unwrap_or((group, ""));
    let single = |k| Hint::keys([(keys, k)], label, priority);
    let letter = |c| plain(Char(c));
    match keys {
        "↑" if label == "previous" => single(plain(Up)),
        "↓" => single(plain(Down)),
        "enter" | "enter/q" | "enter/q/esc" => single(plain(Enter)),
        "esc" => single(plain(Esc)),
        "ctrl+p" => single(ctrl(Char('p'))),
        "ctrl+n" => single(ctrl(Char('n'))),
        "ctrl+c" => single(ctrl(Char('c'))),
        "q" | "v" | "y" | "o" | "/" => single(letter(keys.chars().next().unwrap())),
        "v/V" => Hint::keys(
            [("v", letter('v')), ("V", shift(Char('v')))],
            label,
            priority,
        ),
        "v/V/shift+arrows" => Hint::keys(
            [
                ("v", letter('v')),
                ("V", shift(Char('v'))),
                ("shift+arrows", shift(Right)),
            ],
            label,
            priority,
        ),
        "0/$/g/G" => Hint::keys(
            [
                ("0", letter('0')),
                ("$", letter('$')),
                ("g", letter('g')),
                ("G", shift(Char('g'))),
            ],
            label,
            priority,
        ),
        "n/N" => Hint::keys(
            [("n", letter('n')), ("N", shift(Char('n')))],
            label,
            priority,
        ),
        "pgup/pgdn" => Hint::keys(
            [("pgup", plain(PageUp)), ("pgdn", plain(PageDown))],
            label,
            priority,
        ),
        "←/↓/↑/→/h/j/k/l" | "←/↓/↑/→/h/j/k/l/w/b/e" => {
            let mut pairs = vec![
                ("←", plain(Left)),
                ("↓", plain(Down)),
                ("↑", plain(Up)),
                ("→", plain(Right)),
                ("h", letter('h')),
                ("j", letter('j')),
                ("k", letter('k')),
                ("l", letter('l')),
            ];
            if keys.ends_with("/e") {
                pairs.extend([("w", letter('w')), ("b", letter('b')), ("e", letter('e'))]);
            }
            Hint::keys(pairs, label, priority)
        }
        "Retry" => Hint::bound(Action::TranscriptTop, "retry history", priority)
            .map(Hint::grouped)
            .unwrap_or_else(|| Hint {
                line: "History unavailable".dim().into(),
                action: None,
                priority,
            }),
        _ => Hint {
            line: crate::key_hint::hint_line(group),
            action: None,
            priority,
        },
    }
}

/// Keep whole controls on separate rows before falling back to shorter labels.
fn navigation<'a>(
    variants: impl IntoIterator<Item = &'a str>,
    width: u16,
    height: u16,
) -> TranscriptFooter {
    let mut hints = KeyFooter::plain(vec![]);
    let mut variants = variants.into_iter().filter(|v| !v.is_empty()).peekable();
    while let Some(variant) = variants.next() {
        let last = variants.peek().is_none();
        // Compact variants put their return control last.
        let groups = variant
            .split(" · ")
            .enumerate()
            .map(|(i, g)| control(g, i as u8))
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
        let expanded = Footer::fit_keys(groups, width, if last { height } else { u16::MAX });
        if expanded.height() <= height {
            hints = expanded;
            break;
        }
    }
    TranscriptFooter {
        hints,
        cursor_column: None,
    }
}

#[cfg(test)]
mod tests;
