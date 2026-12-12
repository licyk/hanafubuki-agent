// Modified from OpenAI Codex e03a040551 (Apache-2.0).

//! Search the current draft literally, never the labels of atomic elements.

use super::{ChatComposer, Command, Pending, Target};
use crate::bottom_pane::textarea::TextArea;
use crate::keymap::Action;
use ratatui::{
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    style::Stylize,
    text::Line,
};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Default)]
pub(in crate::bottom_pane::chat_composer) struct Search {
    pub(in crate::bottom_pane::chat_composer) input: Option<Box<TextArea>>,
    backward: bool,
    last: Query,
}

#[derive(Clone, Default)]
pub(super) struct Query {
    text: String,
    backward: bool,
}

fn ranges<'a>(t: &'a TextArea, query: &'a str) -> impl Iterator<Item = Range<usize>> + 'a {
    let text = if query.is_empty() { "" } else { t.text() };
    text.grapheme_indices(true)
        .filter(move |(pos, _)| text[*pos..].starts_with(query) && t.is_vim_command_target(*pos))
        .map(move |(start, _)| {
            let end = text[start..]
                .grapheme_indices(true)
                .map(|(p, g)| start + p + g.len())
                .find(|&end| end >= start + query.len())
                .unwrap_or(text.len());
            start..end
        })
}

impl Query {
    pub(super) fn target(&self, t: &TextArea) -> Option<usize> {
        ranges(t, &self.text).map(|r| r.start).min_by_key(|&pos| {
            if self.backward {
                (pos >= t.cursor(), usize::MAX - pos)
            } else {
                (pos <= t.cursor(), pos)
            }
        })
    }
}

impl ChatComposer {
    pub(super) fn start_vim_search(&mut self, action: Option<Action>) -> bool {
        let search = &mut self.vim.search;
        match action {
            Some(Action::VimSearchForward | Action::VimSearchBackward) => {
                search.input = Some(Box::new(TextArea::new_single_line()));
                search.backward = action == Some(Action::VimSearchBackward);
            }
            Some(Action::VimSearchNext | Action::VimSearchPrevious) => {
                let mut query = search.last.clone();
                query.backward ^= action == Some(Action::VimSearchPrevious);
                self.submit_query(query);
            }
            _ => return false,
        }
        true
    }

    fn submit_query(&mut self, query: Query) {
        let op = match self.vim.pending.take() {
            Some(Pending::Operator(op)) => Some(op),
            _ => None,
        };
        self.run_vim(Command::Apply(op, Target::Search(query)));
    }

    pub(super) fn vim_query_key(&mut self, key: KeyEvent) {
        let search = &mut self.vim.search;
        let Some(mut input) = search.input.take() else {
            return;
        };
        match (key.code, key.modifiers) {
            (KeyCode::Esc, _) | (KeyCode::Char('c'), KeyModifiers::CONTROL) => {}
            (KeyCode::Backspace, KeyModifiers::NONE) if input.is_empty() => {}
            (KeyCode::Enter, KeyModifiers::NONE) => {
                if !input.is_empty() {
                    search.last.text = input.text().to_owned();
                }
                search.last.backward = search.backward;
                let query = search.last.clone();
                self.submit_query(query);
                return;
            }
            _ => {
                input.input(key);
                search.input = Some(input);
                return;
            }
        }
        self.vim.pending = None;
        self.vim.counts = Default::default();
    }

    pub(in crate::bottom_pane::chat_composer) fn update_vim_matches(&mut self) {
        let search = &self.vim.search;
        let query = search
            .input
            .as_ref()
            .map_or(search.last.text.as_str(), |input| input.text());
        let matches = if self.vim.normal() {
            ranges(&self.textarea, query).collect()
        } else {
            Vec::new()
        };
        self.textarea.set_highlights(matches);
    }
    pub(in crate::bottom_pane::chat_composer) fn vim_query_line(
        &self,
        width: u16,
    ) -> Option<(Line<'static>, u16)> {
        let query = self.vim.search.input.as_ref()?;
        let (start, x) = query.single_line_viewport(width.saturating_sub(1));
        let marker = if self.vim.search.backward { "?" } else { "/" };
        Some((
            Line::from(vec![marker.bold(), query.text()[start..].to_owned().into()]),
            x.saturating_add(1),
        ))
    }
}
