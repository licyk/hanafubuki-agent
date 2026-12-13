// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

use crate::footer_hint::{Footer, Hint};
use crate::keymap::{self, Action};

pub(in crate::bottom_pane) fn insert_hint() -> Option<Hint<()>> {
    let map = keymap::current();
    let keys = [Action::Submit, Action::Queue]
        .into_iter()
        .filter_map(|a| map.primary_label(a))
        .collect::<Vec<_>>()
        .join("/");
    (!keys.is_empty()).then(|| Hint::key(&keys, "insert", None, 7))
}

pub(super) fn footer(width: u16, height: u16) -> Footer<()> {
    let mut hints: Vec<_> = insert_hint().into_iter().collect();
    hints.extend([
        Hint::key("esc", "close", None, 9),
        Hint::key("↑/↓", "select", None, 3),
        Hint::key("←/→", "filter", None, 2),
    ]);
    Footer::fit(hints, width.saturating_sub(4), height)
}
