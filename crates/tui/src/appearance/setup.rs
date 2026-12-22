// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! `/title`'s setup view (Codex's `bottom_pane/title_setup.rs` and
//! `status_surface_preview.rs`): the items to turn on and order, with a
//! preview line that shows each item's value, or a sample of it until the
//! session has one. Enter saves; the title is previewed in the terminal
//! while the view is open, and Esc puts it back. `/statusline`'s page is
//! the editor beside ([`super::editor`]), which also sets colours.

use std::time::Instant;

use ratatui::text::Line;

use super::items::{parse_items, SurfaceItem, TerminalTitleItem};
use super::{terminal_title_text, Appearance, AppearanceEvent, SurfaceValues};
use crate::app_event::{AppEvent, AppEventSender};
use crate::bottom_pane::{MultiSelectItem, MultiSelectPicker};

pub(crate) fn terminal_title_setup(
    appearance: &Appearance,
    tx: AppEventSender,
) -> MultiSelectPicker {
    let values = appearance.values().clone();
    let change_tx = tx.clone();
    let cancel_tx = tx.clone();
    MultiSelectPicker::new(
        "Configure Terminal Title".to_string(),
        Some("Select which items to display in the terminal title.".to_string()),
        select_items(appearance.terminal_title_items()),
    )
    .plain_surface()
    .on_preview(Box::new(move |items, width| {
        let (selected, _) = parse_items::<TerminalTitleItem>(&enabled_ids(items));
        let now = Instant::now();
        let title = terminal_title_text(&selected, |item| title_preview(&values, item, now));
        if title.is_empty() {
            return Vec::new();
        }
        let line = Line::from(title);
        // The title is one row in the terminal; the preview wraps it to what
        // the view has, as the status line's does.
        match width {
            0 => vec![line],
            width => crate::wrapping::word_wrap_lines([line], usize::from(width)),
        }
    }))
    .on_change(Box::new(move |items| {
        let (selected, _) = parse_items(&enabled_ids(items));
        change_tx.send(AppEvent::Appearance(AppearanceEvent::PreviewTerminalTitle(
            Some(selected),
        )));
    }))
    .on_confirm(Box::new(move |ids| {
        let ids = enabled_ids(ids);
        let (items, _) = parse_items(&ids);
        tx.send(AppEvent::Appearance(AppearanceEvent::TerminalTitle {
            items,
            save: true,
        }));
    }))
    .on_cancel(Box::new(move || {
        cancel_tx.send(AppEvent::Appearance(AppearanceEvent::PreviewTerminalTitle(
            None,
        )));
    }))
}

/// The items shown, in their order and turned on, then the others.
fn select_items<T: SurfaceItem>(selected: &[T]) -> Vec<MultiSelectItem> {
    let item = |item: T, enabled| MultiSelectItem {
        id: item.id().to_string(),
        name: item.id().to_string(),
        description: Some(item.description().to_string()),
        enabled,
        note: None,
    };
    selected
        .iter()
        .map(|selected| item(*selected, true))
        .chain(
            T::ALL
                .iter()
                .filter(|known| !selected.contains(known))
                .map(|other| item(*other, false)),
        )
        .collect()
}

fn enabled_ids(items: &[MultiSelectItem]) -> Vec<String> {
    items
        .iter()
        .filter(|item| item.enabled)
        .map(|item| item.id.clone())
        .collect()
}

fn title_preview(values: &SurfaceValues, item: TerminalTitleItem, now: Instant) -> Option<String> {
    values.title_value(item, now).or_else(|| {
        let sample = match item {
            TerminalTitleItem::Activity => "⠋",
            TerminalTitleItem::SessionTitle => "Fix the build",
            TerminalTitleItem::Model => "gpt-5",
            TerminalTitleItem::TaskProgress => "Tasks 2/5",
            TerminalTitleItem::ProjectName => "project",
            TerminalTitleItem::AppName
            | TerminalTitleItem::CurrentDir
            | TerminalTitleItem::RunState => return None,
        };
        Some(sample.to_string())
    })
}
