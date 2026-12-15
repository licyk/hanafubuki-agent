// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

use crate::footer_hint::{Footer, Hint};
use crate::keymap::{self, Action};
use ratatui::crossterm::event::KeyCode;

pub(in crate::bottom_pane) fn insert_hint() -> Option<Hint<KeyCode>> {
    let map = keymap::current();
    let keys = [Action::Submit, Action::Queue]
        .into_iter()
        .filter_map(|a| map.primary_label(a))
        .collect::<Vec<_>>()
        .join("/");
    (!keys.is_empty()).then(|| Hint::key(&keys, "insert", Some(KeyCode::Enter), 7))
}

pub(super) fn footer(width: u16, height: u16, has_results: bool) -> Footer<KeyCode> {
    use KeyCode::*;
    let mut hints = vec![];
    if has_results {
        hints.extend(insert_hint().map(Hint::grouped));
    }
    hints.push(Hint::keys([("esc", Esc)], "close", 9));
    if has_results {
        hints.push(Hint::keys([("↑", Up), ("↓", Down)], "select", 3));
    }
    hints.push(Hint::keys([("←", Left), ("→", Right)], "filter", 2));
    Footer::fit_keys(hints, width.saturating_sub(4), height)
}
