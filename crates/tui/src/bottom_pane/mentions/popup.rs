// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! Own live mention candidates and asynchronous file search while reserving a stable picker viewport.

use crate::file_search::FileMatch;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::Widget;

use super::candidate::Candidate;
use super::candidate::SearchResult;
use super::candidate::Selection;
use super::filter::filtered_candidates;
use super::render::render_popup;
use super::render::POPUP_HEIGHT;
use super::search_mode::SearchMode;
use crate::bottom_pane::popup_consts::MAX_POPUP_ROWS;
use crate::bottom_pane::scroll_state::ScrollState;

pub(crate) struct Popup {
    query: String,
    file_search: FileSearch,
    candidates: Vec<Candidate>,
    usage: std::collections::HashMap<String, usize>,
    rows: Vec<SearchResult>,
    search_mode: SearchMode,
    tab_press: crate::interaction::Press<usize>,
    tabs: std::cell::RefCell<Vec<(usize, Rect)>>,
    state: ScrollState,
}

impl Popup {
    pub(in crate::bottom_pane) fn hover_targets(&self, out: &mut Vec<Rect>) {
        self.state.hover_targets(out);
        out.extend(self.tabs.borrow().iter().map(|(_, rect)| *rect));
    }

    pub(crate) fn pointer_key(
        &mut self,
        mouse: ratatui::crossterm::event::MouseEvent,
    ) -> Option<ratatui::crossterm::event::KeyCode> {
        use ratatui::crossterm::event::{KeyCode, MouseButton, MouseEventKind};
        let row = self.state.pointer(mouse, KeyCode::Enter);
        let tab = self
            .tabs
            .borrow()
            .iter()
            .find(|(_, rect)| rect.contains((mouse.column, mouse.row).into()))
            .map(|(i, _)| *i);
        let release = self.tab_press.update(mouse, tab);
        if let Some(index) = tab {
            let mode = [
                SearchMode::Results,
                SearchMode::FilesystemOnly,
                SearchMode::Tools,
            ][index];
            return match mouse.kind {
                MouseEventKind::ScrollUp => Some(KeyCode::Left),
                MouseEventKind::ScrollDown => Some(KeyCode::Right),
                MouseEventKind::Up(MouseButton::Left)
                    if release.is_some() && mode != self.search_mode =>
                {
                    Some(if mode == self.search_mode.next() {
                        KeyCode::Right
                    } else {
                        KeyCode::Left
                    })
                }
                _ => None,
            };
        }
        row
    }
    pub(crate) fn new(candidates: Vec<Candidate>, query: &str) -> Self {
        let mut file_search = FileSearch::default();
        file_search.set_query(query);
        let mut popup = Self {
            query: query.to_string(),
            file_search,
            candidates,
            usage: Default::default(),
            rows: Vec::new(),
            search_mode: SearchMode::Results,
            tabs: Default::default(),
            tab_press: Default::default(),
            state: ScrollState::new(),
        };
        popup.refresh_rows();
        popup
    }

    pub(crate) fn set_usage(&mut self, usage: std::collections::HashMap<String, usize>) {
        self.usage = usage;
        self.refresh_rows();
    }

    pub(crate) fn set_candidates(&mut self, candidates: Vec<Candidate>) {
        let selection = self.selected();
        self.candidates = candidates;
        self.refresh_rows();
        if let Some(index) = selection
            .and_then(|selection| self.rows.iter().position(|row| row.selection == selection))
        {
            self.state.selected_idx = Some(index);
            self.state
                .ensure_visible(self.rows.len(), MAX_POPUP_ROWS.min(self.rows.len()));
        }
    }

    pub(crate) fn set_query(&mut self, query: &str) {
        if self.query == query {
            return;
        }
        self.query = query.to_string();
        self.file_search.set_query(query);
        self.refresh_rows();
    }

    pub(crate) fn set_file_matches(&mut self, query: &str, matches: Vec<FileMatch>) {
        self.file_search.set_matches(query, matches);
        self.refresh_rows();
    }

    pub(crate) fn selected(&self) -> Option<Selection> {
        let idx = self.state.selected_idx?;
        self.rows.get(idx).map(|row| row.selection.clone())
    }

    pub(crate) fn move_up(&mut self) {
        let len = self.rows.len();
        self.state.move_up_wrap(len);
        self.state.ensure_visible(len, MAX_POPUP_ROWS.min(len));
    }

    pub(crate) fn move_down(&mut self) {
        let len = self.rows.len();
        self.state.move_down_wrap(len);
        self.state.ensure_visible(len, MAX_POPUP_ROWS.min(len));
    }

    pub(crate) fn previous_search_mode(&mut self) {
        self.search_mode = self.search_mode.previous();
        self.refresh_rows();
    }

    pub(crate) fn next_search_mode(&mut self) {
        self.search_mode = self.search_mode.next();
        self.refresh_rows();
    }

    pub(crate) fn calculate_required_height(&self, width: u16) -> u16 {
        POPUP_HEIGHT - 1 + super::footer::footer(width, u16::MAX, !self.rows.is_empty()).height()
    }

    /// Rebuilds cached rows and keeps selection valid after search inputs change.
    fn refresh_rows(&mut self) {
        self.tab_press.cancel();
        self.rows = filtered_candidates(
            &self.candidates,
            &self.file_search.matches,
            &self.query,
            self.search_mode,
            self.file_search.should_show_matches(),
            &self.usage,
        );
        let len = self.rows.len();
        self.state.clamp_selection(len);
        self.state.ensure_visible(len, MAX_POPUP_ROWS.min(len));
    }
}

impl Widget for &Popup {
    fn render(self, area: Rect, buf: &mut Buffer) {
        *self.tabs.borrow_mut() = render_popup(
            area,
            buf,
            &self.rows,
            &self.state,
            self.file_search.empty_message(),
            self.search_mode,
            &self.query,
        );
    }
}

#[derive(Default)]
struct FileSearch {
    pending_query: String,
    display_query: String,
    waiting: bool,
    matches: Vec<FileMatch>,
}

impl FileSearch {
    fn set_query(&mut self, query: &str) {
        if query.is_empty() {
            self.pending_query.clear();
            self.display_query.clear();
            self.waiting = false;
            self.matches.clear();
        } else if query != self.pending_query {
            self.pending_query = query.to_string();
            self.waiting = true;
        }
    }

    fn set_matches(&mut self, query: &str, matches: Vec<FileMatch>) {
        if query != self.pending_query {
            return;
        }

        self.display_query = query.to_string();
        self.matches = matches.into_iter().take(MAX_POPUP_ROWS).collect();
        self.waiting = false;
    }

    fn should_show_matches(&self) -> bool {
        self.pending_query == self.display_query && !self.matches.is_empty()
    }

    fn empty_message(&self) -> &'static str {
        if self.waiting {
            "loading..."
        } else {
            "no matches"
        }
    }
}
