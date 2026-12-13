// Modified from OpenAI Codex e03a040551 (Apache-2.0).

//! Draw sidebar tabs and hit-test the same visible cells. When space runs out,
//! keep the selected tab visible and reserve the add button at the right edge.
//! A one-column gap separates tabs and is excluded from their click targets.

use ratatui::buffer::Buffer;
use ratatui::layout::Position;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::Widget;

/// Adjacent tabs have one unpainted, noninteractive terminal column between them.
const TAB_GAP: u16 = 1;
const CLOSE_WIDTH: u16 = 3;
const MIN_TAB_WIDTH: u16 = 12;
const MAX_TAB_WIDTH: u16 = 22;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TabState {
    Absent,
    Active,
    Inactive,
}

#[derive(Clone, Copy)]
pub(crate) struct TabStrip<'a, Id> {
    pub(crate) ids: &'a [Id],
    pub(crate) selected: Option<Id>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TabTarget<Id> {
    Tab(Id),
    Close(Id),
    Overflow { tab: Id, glyph: &'static str },
    Add,
    Hide,
    Restore,
}

impl<'a, Id: Copy + Eq> TabStrip<'a, Id> {
    pub(crate) fn selected_index(self) -> Option<usize> {
        self.ids.iter().position(|id| Some(*id) == self.selected)
    }

    pub(crate) fn strip_targets(self, area: Rect) -> Vec<(TabTarget<Id>, Rect)> {
        if area.is_empty() {
            return Vec::new();
        }
        let width = area.width.saturating_sub(1);
        let hide = width.min(3);
        let plus = (width - hide).min(3);
        let available = width - plus - hide;
        let height = area.height.min(1);
        let rect = |offset, width| Rect::new(area.x + offset, area.y, width, height);
        let mut targets = Vec::new();
        if available > 0 && !self.ids.is_empty() {
            let preferred = (area.width / 4).clamp(MIN_TAB_WIDTH, MAX_TAB_WIDTH);
            let stride = preferred + TAB_GAP;
            let overflow = self.ids.len() > usize::from(((available + TAB_GAP) / stride).max(1));
            // Tiny strips spend their space on the title.
            let gutter = if overflow && available >= 7 { 2 } else { 0 };
            let space = available - 2 * gutter;
            let width = space.min(preferred);
            let count = usize::from((space + TAB_GAP) / (width + TAB_GAP)).min(self.ids.len());
            // Spend spare columns on close buttons without dropping a tab.
            let room_per_tab = (space + TAB_GAP) / count as u16 - TAB_GAP;
            let width = (width + CLOSE_WIDTH - 1).min(room_per_tab);
            let start = self
                .selected_index()
                .map_or(0, |index| (index + 1).saturating_sub(count));
            let end = start + count;

            if gutter > 0 && start > 0 {
                targets.push((
                    TabTarget::Overflow {
                        tab: self.ids[start - 1],
                        glyph: "‹",
                    },
                    rect(0, 1),
                ));
            }
            let mut x = gutter;
            for &id in &self.ids[start..end] {
                let close = CLOSE_WIDTH * u16::from(width >= CLOSE_WIDTH + 2);
                let label = width - close;
                targets.push((TabTarget::Tab(id), rect(x, label)));
                if close > 0 {
                    targets.push((TabTarget::Close(id), rect(x + label, close)));
                }
                x += width + TAB_GAP;
            }
            if gutter > 0 && end < self.ids.len() {
                targets.push((
                    TabTarget::Overflow {
                        tab: self.ids[end],
                        glyph: "›",
                    },
                    rect(available - 1, 1),
                ));
            }
        }
        if plus > 0 {
            targets.push((TabTarget::Add, rect(available, plus)));
        }
        if hide > 0 {
            targets.push((TabTarget::Hide, rect(available + plus, hide)));
        }
        targets
    }

    pub(crate) fn render(
        self,
        area: Rect,
        buf: &mut Buffer,
        add_state: TabState,
        selected_state: TabState,
        pointer: Option<Position>,
        paint: impl Fn(Id, Rect, Style, &mut Buffer),
    ) -> Vec<(TabTarget<Id>, Rect)> {
        let palette = crate::style::workspace();
        let targets = self.strip_targets(area);
        for &(target, rect) in &targets {
            let hovered = pointer.is_some_and(|p| rect.contains(p));
            let state = match target {
                TabTarget::Tab(id) | TabTarget::Close(id) if Some(id) == self.selected => {
                    selected_state
                }
                TabTarget::Add => add_state,
                _ => TabState::Absent,
            };
            let tab = matches!(target, TabTarget::Tab(_) | TabTarget::Close(_));
            let style = match (state, hovered) {
                (TabState::Active, true) => palette.selected_hover.bold(),
                (TabState::Active, false) => crate::style::selection_style().bold(),
                (TabState::Inactive, true) if tab => palette.inactive_hover.bold(),
                (TabState::Inactive, false) if tab && palette.hover.bg.is_some() => {
                    palette.hover.bold()
                }
                (TabState::Inactive, true) => palette.row_hover.bold(),
                (TabState::Inactive, false) => palette.quiet.bold(),
                (TabState::Absent, true) => palette.hover,
                (TabState::Absent, false) if tab => palette.tab,
                (TabState::Absent, false) => palette.secondary,
            };
            buf.set_style(rect, style);
            match target {
                TabTarget::Tab(id) => paint(id, rect, style, buf),
                TabTarget::Close(_) => Line::from(" × ").style(style).render(rect, buf),
                TabTarget::Overflow { glyph, .. } => {
                    Line::from(glyph).style(style).render(rect, buf)
                }
                TabTarget::Hide | TabTarget::Restore => {
                    paint_toggle(target == TabTarget::Restore, rect, hovered, buf)
                }
                TabTarget::Add => Line::from(if rect.width >= 3 { " + " } else { "+" })
                    .style(style)
                    .render(rect, buf),
            }
        }
        targets
    }
}

pub(super) fn paint_toggle(restore: bool, rect: Rect, hovered: bool, buf: &mut Buffer) {
    let glyph = if restore { "‹" } else { "›" };
    let text = if rect.width >= 3 {
        format!(" {glyph} ")
    } else {
        glyph.to_owned()
    };
    let style = if hovered {
        crate::style::workspace().hover
    } else {
        crate::style::workspace().secondary
    };
    buf.set_style(rect, style);
    Line::from(text).style(style).render(rect, buf);
}

/// Identify same-named documents by the shortest distinguishing path suffix.
pub(super) fn document_title(
    path: &std::path::Path,
    tabs: &[(super::Tab, String)],
    width: usize,
) -> String {
    use crate::line_truncation::document_label;
    let name = crate::text_formatting::strip_terminal_controls(&path.to_string_lossy());
    let parts: Vec<_> = name.rsplit(['/', '\\']).collect();
    let target = hanafubuki_agent_foundation::paths::PathKey::of(path);
    let others = tabs
        .iter()
        .filter_map(|(tab, _)| match tab {
            super::Tab::Document(other)
                if hanafubuki_agent_foundation::paths::PathKey::of(other) != target =>
            {
                Some(crate::text_formatting::strip_terminal_controls(
                    &other.to_string_lossy(),
                ))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let depth = others
        .iter()
        .map(|other| {
            1 + parts
                .iter()
                .copied()
                .zip(other.rsplit(['/', '\\']))
                .take_while(|(a, b)| a == b)
                .count()
        })
        .max()
        .unwrap_or(1)
        .min(parts.len());
    let parts = &parts[..depth];
    let label = document_label(parts, width);
    let mut index = 1;
    let mut collision = false;
    for other in others {
        let parts: Vec<_> = other.rsplit(['/', '\\']).take(depth).collect();
        if document_label(&parts, width) == label {
            collision = true;
            index += usize::from(other < name);
        }
    }
    let prefix = format!("{index}:");
    if collision && prefix.len() <= width {
        format!("{prefix}{}", document_label(parts, width - prefix.len()))
    } else {
        label
    }
}

#[cfg(test)]
mod tests;
