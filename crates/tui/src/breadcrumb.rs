// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! A path of titles, each a link back to the place it names, as the
//! settings center draws its page stack and the task manager draws the
//! route to an open terminal.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::widgets::Widget;
use unicode_width::UnicodeWidthStr;

use crate::text_formatting::truncate_to_width;

/// The separator between two titles, and its width.
const SEPARATOR: &str = " › ";
const SEPARATOR_WIDTH: u16 = 3;

/// Paints `titles` across `area`, wrapping to the next row when a title
/// would not fit, and returns each title's cells and its index: every title
/// but the last is a link back to the place it names. The caller decides
/// what going back to an index does.
///
/// Returns the links and the row the last title ended on, so a caller can
/// lay out what follows the trail.
pub(crate) fn paint(area: Rect, buf: &mut Buffer, titles: &[String]) -> (Vec<(Rect, usize)>, u16) {
    let mut hits = Vec::new();
    let mut x = area.x;
    let mut y = area.y;
    for (index, title) in titles.iter().enumerate() {
        let title = truncate_to_width(title, usize::from(area.width));
        let width = title.width() as u16;
        if index > 0 {
            if x.saturating_add(SEPARATOR_WIDTH).saturating_add(width) > area.right() {
                x = area.x;
                if y + 1 >= area.bottom() {
                    break;
                }
                y += 1;
            } else {
                Line::from(SEPARATOR.dim()).render(
                    Rect {
                        x,
                        y,
                        width: SEPARATOR_WIDTH,
                        height: 1,
                    },
                    buf,
                );
                x += SEPARATOR_WIDTH;
            }
        }
        let rect = Rect {
            x,
            y,
            width,
            height: 1,
        };
        let title = if index + 1 < titles.len() {
            title.fg(crate::style::accent_color()).underlined()
        } else {
            title.bold()
        };
        Line::from(title).render(rect, buf);
        hits.push((rect, index));
        x += width;
    }
    (hits, y)
}
