// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

use super::{
    render::{Row, RowStyle},
    Page,
};
use crate::footer_hint::{Footer, Hint};
use crate::key_hint::{ctrl, plain, shift, KeyBinding};
use ratatui::{crossterm::event::KeyCode, layout::Rect, style::Stylize, text::Line};

pub(super) fn footer(page: &Page, rows: &[Row], selected: usize, area: Rect) -> Footer<KeyBinding> {
    let total = rows.iter().filter(|row| row.selectable).count();
    let position = rows
        .iter()
        .take(selected + 1)
        .filter(|row| row.selectable)
        .count();
    let mut hints = vec![Hint {
        line: Line::from(format!("{position}/{total}")).dim(),
        action: None,
        priority: 1,
    }
    .grouped()];
    let row = rows.get(selected).filter(|row| row.selectable);
    let mut esc = "back";
    if let Some(editor) = row.and_then(|r| r.editor) {
        let field = editor.field();
        if let Some(hint) = field.visibility_hint() {
            hints.push(
                Hint {
                    line: crate::key_hint::hint_line(hint),
                    action: Some(ctrl(KeyCode::Char('r'))),
                    priority: 5,
                }
                .grouped(),
            );
        } else if field.is_multiline() {
            hints.push(
                Hint::key("shift+enter", "newline", Some(shift(KeyCode::Enter)), 5).grouped(),
            );
        }
        hints.push(Hint::key("enter", "save", Some(plain(KeyCode::Enter)), 8).grouped());
        esc = "cancel";
    } else if matches!(page, Page::Main(p) if p.search.as_ref().is_some_and(|s| s.editing)) {
        hints.push(Hint {
            line: Line::from("type to search").dim(),
            action: None,
            priority: 3,
        });
        hints.push(Hint::key("enter", "results", Some(plain(KeyCode::Enter)), 8).grouped());
        esc = "clear";
    } else {
        if let Page::Main(page) = page {
            if page.search.is_none() {
                hints.push(Hint::keys(
                    [("←", plain(KeyCode::Left)), ("→", plain(KeyCode::Right))],
                    "tab",
                    4,
                ));
                esc = "close";
            } else {
                esc = "clear search";
            }
            hints.push(Hint::key("/", "search", Some(plain(KeyCode::Char('/'))), 5).grouped());
        }
        if let Some(row) = row {
            if row.style == RowStyle::Disabled {
                hints.push(Hint {
                    line: Line::from("read-only").dim(),
                    action: None,
                    priority: 5,
                });
            } else {
                hints.push(Hint::key("enter", row.enter, Some(plain(KeyCode::Enter)), 8).grouped());
                for &(key, description) in &row.shortcuts {
                    hints.push(
                        Hint::key(
                            &key.to_string(),
                            description,
                            Some(plain(KeyCode::Char(key))),
                            3,
                        )
                        .grouped(),
                    );
                }
            }
        }
    }
    hints.push(Hint::key("esc", esc, Some(plain(KeyCode::Esc)), 9).grouped());
    let reserve = 1 + u16::from(matches!(page, Page::Main(_)));
    let height = area
        .height
        .saturating_sub(reserve)
        .max(u16::from(area.height > 1));
    Footer::fit_keys(hints, area.width, height)
}
