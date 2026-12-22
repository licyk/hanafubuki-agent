// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! Shortcut groups (Codex's `shortcut_help.rs`): each a title over its keys,
//! aligned, the groups flowing into three, two or one column by width. The
//! surface that shows them gives the keys in force and adds its title,
//! footer and height limit.

use ratatui::crossterm::event::KeyCode;
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};

use crate::key_hint::KeyBinding;
use crate::keymap::{self, Action, Binding};
use crate::style::accent_color;

const COLUMN_GAP: usize = 4;

pub(crate) struct Shortcut {
    pub(crate) key: String,
    pub(crate) action: &'static str,
}

impl Shortcut {
    pub(crate) fn new(key: KeyBinding, action: &'static str) -> Self {
        Self {
            key: label(key),
            action,
        }
    }
}

pub(crate) fn divider_keys() -> impl Iterator<Item = Shortcut> {
    let map = keymap::current();
    [
        (Action::MoveDividerLeft, "Divider left"),
        (Action::MoveDividerRight, "Divider right"),
        (Action::EqualizePaneWidths, "Equal widths"),
    ]
    .into_iter()
    .filter_map(move |(action, label)| {
        Some(Shortcut {
            key: map.primary_label(action)?,
            action: label,
        })
    })
}

/// The key an action shows with in a help group: its first binding's key
/// hint without spaces around `+` (`ctrl+j`), or the binding's spec for a
/// chord or leader chord. `None` when the action is unbound.
pub(crate) fn action_key(action: Action) -> Option<String> {
    let keymap = keymap::current();
    let binding = keymap.bindings(action).first()?;
    Some(match binding {
        Binding::Key(key) => label(key.hint()).replace(" + ", "+"),
        _ => binding.spec(),
    })
}

/// Adds `action`'s key to `group` under `label`, when it is bound.
pub(crate) fn push_action(group: &mut Group, action: Action, label: &'static str) {
    if let Some(key) = action_key(action) {
        group.entries.push(Shortcut { key, action: label });
    }
}

/// A help screen's scroll for `code`: `↑`/`k`, `↓`/`j`, the page keys and
/// `Home`/`End`, clamped to `max` (the lines past one screen). Any other
/// key is left alone (`false`).
pub(crate) fn scroll(offset: &mut usize, code: KeyCode, page: usize, max: usize) -> bool {
    *offset = match code {
        KeyCode::Up | KeyCode::Char('k') => offset.saturating_sub(1),
        KeyCode::Down | KeyCode::Char('j') => offset.saturating_add(1),
        KeyCode::PageUp => offset.saturating_sub(page),
        KeyCode::PageDown => offset.saturating_add(page),
        KeyCode::Home => 0,
        KeyCode::End => max,
        _ => return false,
    }
    .min(max);
    true
}

pub(crate) struct Group {
    pub(crate) title: &'static str,
    pub(crate) entries: Vec<Shortcut>,
}

impl Group {
    fn lines(&self) -> Vec<Line<'static>> {
        let key_width = self
            .entries
            .iter()
            .map(|entry| Span::raw(&entry.key).width())
            .max()
            .unwrap_or(0);
        let mut lines = vec![self.title.bold().into()];
        for entry in &self.entries {
            let key = entry.key.clone().fg(accent_color());
            let padding = " ".repeat(key_width.saturating_sub(key.width()) + 2);
            lines.push(vec![key, padding.into(), entry.action.into()].into());
        }
        lines
    }
}

/// A key as a hint writes it (`ctrl + j`).
pub(crate) fn label(key: KeyBinding) -> String {
    Span::from(key).content.into_owned()
}

/// The groups side by side when they fit in `width`, else stacked into
/// fewer columns: the most columns whose widths (each the widest line of
/// the groups in it, plus `COLUMN_GAP` between) fit.
pub(crate) fn group_lines(groups: &[Group], width: u16) -> Vec<Line<'static>> {
    let lines: Vec<Vec<Line<'static>>> = groups.iter().map(Group::lines).collect();
    let widths: Vec<usize> = lines
        .iter()
        .map(|group| group.iter().map(Line::width).max().unwrap_or(0))
        .collect();
    let width = usize::from(width.max(1));
    let count = (1..=lines.len()).rev().find(|&count| {
        partition(lines.len(), count)
            .iter()
            .map(|column| column.iter().map(|&i| widths[i]).max().unwrap_or(0))
            .sum::<usize>()
            + COLUMN_GAP * count.saturating_sub(1)
            <= width
    });
    // A width narrower than every column still stacks them: the caller
    // wraps the lines to the width it has.
    let count = count.unwrap_or(1);
    let columns_of = partition(lines.len(), count);
    let column_widths: Vec<usize> = columns_of
        .iter()
        .map(|column| column.iter().map(|&i| widths[i]).max().unwrap_or(0))
        .collect();
    let stacked: Vec<Vec<Line<'static>>> = columns_of
        .iter()
        .map(|column| {
            let mut column_lines = Vec::new();
            for &index in column {
                if !column_lines.is_empty() {
                    column_lines.push(Line::default());
                }
                column_lines.extend(lines[index].clone());
            }
            column_lines
        })
        .collect();
    columns(&stacked, &column_widths)
}

/// Splits `total` items into `count` runs as even as the order allows:
/// the earlier columns get the smaller share, the last takes the remainder.
fn partition(total: usize, count: usize) -> Vec<Vec<usize>> {
    let count = count.clamp(1, total.max(1));
    let per_column = total / count;
    let extra = total % count;
    let mut runs = Vec::with_capacity(count);
    let mut start = 0;
    for index in 0..count {
        let len = per_column + usize::from(index >= count - extra);
        runs.push((start..start + len).collect());
        start += len;
    }
    runs
}

fn columns(groups: &[Vec<Line<'static>>], widths: &[usize]) -> Vec<Line<'static>> {
    let height = groups.iter().map(Vec::len).max().unwrap_or(0);
    (0..height)
        .map(|row| {
            let mut line = Line::default();
            for (column, group) in groups.iter().enumerate() {
                let entry = group.get(row).cloned().unwrap_or_default();
                let padding = widths[column].saturating_sub(entry.width()) + COLUMN_GAP;
                line.extend(entry.spans);
                if column + 1 < groups.len() {
                    line.push_span(" ".repeat(padding));
                }
            }
            line
        })
        .collect()
}

#[cfg(test)]
mod tests;
