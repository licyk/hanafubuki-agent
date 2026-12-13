// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

use ratatui::{buffer::Buffer, layout::Rect, text::Span, widgets::Widget};
use unicode_width::UnicodeWidthStr;

/// Keep the selected tab on screen. A partial neighbor can look like a
/// different action, so only the selected label itself may need clipping.
pub(crate) fn paint<T: Copy + PartialEq>(
    area: Rect,
    buf: &mut Buffer,
    tabs: &[(T, Span<'_>)],
    selected: T,
    gap: u16,
) -> Vec<(Rect, T)> {
    if area.is_empty() || tabs.is_empty() {
        return vec![];
    }
    let active = tabs
        .iter()
        .position(|(key, _)| *key == selected)
        .unwrap_or(0);
    let available = usize::from(area.width);
    let spacing = tabs.len() - 1;
    let compact = tabs.iter().map(|(_, label)| label.width()).sum::<usize>()
        + spacing * usize::from(gap)
        > available
        && tabs
            .iter()
            .map(|(_, label)| label.content.trim().width())
            .sum::<usize>()
            + spacing
            <= available;
    let gap = if compact { 1 } else { gap };
    let text = |i: usize| {
        let raw = tabs[i].1.content.as_ref();
        if compact {
            raw.trim()
        } else {
            raw
        }
    };
    let mut start = active;
    let mut used = text(active).width();
    while start > 0 {
        used += text(start - 1).width() + usize::from(gap);
        if used > available {
            break;
        }
        start -= 1;
    }
    let mut hits = Vec::new();
    let mut x = area.x;
    for (i, (key, tab)) in tabs.iter().enumerate().skip(start) {
        let label = text(i);
        let clipped;
        let label = if i == active && label.width() > available {
            clipped = crate::text_formatting::truncate_to_width(label.trim(), available);
            &clipped
        } else {
            label
        };
        let width = label.width();
        if width > usize::from(area.right().saturating_sub(x)) {
            break;
        }
        if width == 0 {
            continue;
        }
        let rect = Rect::new(x, area.y, width as u16, 1);
        let style = crate::style::section_tab_style(i == active);
        Span::styled(
            label,
            if i == active {
                style
            } else {
                style.patch(tab.style)
            },
        )
        .render(rect, buf);
        hits.push((rect, *key));
        x = rect.right().saturating_add(gap);
    }
    hits
}
