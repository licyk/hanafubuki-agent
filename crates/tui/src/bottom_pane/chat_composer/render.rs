// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

// Modified from OpenAI Codex e03a040551 (Apache-2.0).

//! Popup rows grow upwards. The caret and the pointer use the same draft viewport.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::text::Span;
use ratatui::widgets::Block;
use ratatui::widgets::StatefulWidget;
use ratatui::widgets::Widget;

use super::ActivePopup;
use super::ChatComposer;
use crate::bottom_pane::footer::footer_height;
use crate::bottom_pane::footer::render_footer;
use crate::bottom_pane::footer::FooterMode;
use crate::bottom_pane::footer::FooterProps;
use crate::footer_hint::{Footer, Hint};
use crate::key_hint::{plain, KeyBinding};
use crate::render::renderable::Renderable;
use crate::render::Insets;
use crate::render::RectExt;
use crate::style::user_message_style;
use crate::ui_consts::{FOOTER_INDENT_COLS, LIVE_PREFIX_COLS};

impl ChatComposer {
    pub(crate) fn paint_parked(&self, area: Rect, buf: &mut Buffer) -> Rect {
        let available = area.height.saturating_sub(1);
        let composer = available.min(3);
        let mut above = available - composer;
        let footer = FooterProps {
            mode: FooterMode::ComposerEmpty,
            navigation: Some(&crate::footer_hint::KeyFooter::plain(vec![])),
            ..self.footer_props()
        };
        let height = footer_height(footer, area.width)
            .min(above)
            .min(crate::ui_consts::pane_composer_height_limit(area.height).saturating_sub(1));
        above -= height;
        let status = Rect::new(area.x, area.y + above + composer, area.width, height);
        render_footer(status, buf, footer);
        let composer = Rect::new(area.x, area.y + above, area.width, composer);
        buf.set_style(composer, ratatui::style::Style::default().dim());
        let text = composer.inset(Insets::tlbr(u16::from(composer.height > 1), 2, 0, 0));
        if !text.is_empty() {
            buf[(composer.x, text.y)].set_symbol("›");
            StatefulWidget::render(&self.textarea, text, buf, &mut Default::default());
        }
        Rect {
            height: above.saturating_sub(1),
            ..area
        }
    }

    fn layout_areas(&self, area: Rect) -> [Rect; 4] {
        let (above, below) = self.surrounding_rows(area.width);
        // Leave at least one editable row, even in a split pane. A popup
        // uses the remaining space above the input, never its bottom row.
        let spare = area.height.saturating_sub(3);
        let below = below.min(spare);
        let above = above.min(spare - below);
        let composer = Rect::new(
            area.x,
            area.y + above,
            area.width,
            area.height - above - below,
        );
        let footer = Rect::new(area.x, composer.bottom(), area.width, below);
        let popup = if self.popup_above() {
            Rect {
                height: above,
                ..area
            }
        } else {
            footer
        };
        let mut textarea = composer.inset(Insets::tlbr(1, LIVE_PREFIX_COLS, 1, 1));
        let rows = self
            .attachment_height()
            .min(textarea.height.saturating_sub(1));
        textarea.y = textarea.y.saturating_add(rows);
        textarea.height = textarea.height.saturating_sub(rows);
        [composer, textarea, popup, footer]
    }

    fn popup_above(&self) -> bool {
        !matches!(self.active_popup, ActivePopup::None)
            || self.footer_mode() == FooterMode::ShortcutOverlay
    }

    fn surrounding_rows(&self, width: u16) -> (u16, u16) {
        if let Some((rows, _)) = self.transient_footer(width, u16::MAX) {
            return (0, rows.height());
        }
        let footer = footer_height(self.footer_props(), width);
        let above = match &self.active_popup {
            ActivePopup::None if self.footer_mode() == FooterMode::ShortcutOverlay => {
                return (footer, 1)
            }
            ActivePopup::None => 0,
            ActivePopup::Command(popup) => popup.calculate_required_height(width),
            ActivePopup::Mention(popup) => popup.calculate_required_height(width),
            ActivePopup::Skill(popup) => popup.calculate_required_height(width),
        };
        (above, footer)
    }

    fn transient_footer(
        &self,
        width: u16,
        height: u16,
    ) -> Option<(Footer<KeyBinding>, Option<u16>)> {
        let inner = width.saturating_sub(FOOTER_INDENT_COLS as u16);
        let status = self.first_status_line().filter(|_| height > 1);
        let limit = height - u16::from(status.is_some());
        let (rows, cursor) = if let Some((lines, x)) = self.history_search_footer(inner, limit) {
            (lines, Some(x))
        } else if let Some((line, x)) = self.vim_query_line(inner) {
            (Footer::plain(vec![line]), Some(x))
        } else if let Some(line) = self.external_editor_line() {
            (Footer::plain(vec![line]), None)
        } else if self.paste_pending() {
            let hints = vec![
                Hint::<KeyBinding> {
                    line: Line::from("Reading paste").dim(),
                    action: None,
                    priority: 2,
                },
                Hint::key(
                    "esc",
                    "cancel",
                    Some(plain(ratatui::crossterm::event::KeyCode::Esc)),
                    9,
                ),
            ];
            (Footer::fit(hints, inner, limit), None)
        } else {
            return None;
        };
        if let Some(status) = status {
            let mut all = Footer::plain(vec![status]);
            all.stack(rows);
            return Some((all, cursor));
        }
        Some((rows, cursor))
    }

    pub(super) fn footer_props(&self) -> FooterProps<'_> {
        let mode = self.footer_mode();
        FooterProps {
            mode,
            shortcut_view: self.shortcut_view,
            shortcut_scroll: self.shortcut_scroll,
            use_shift_enter_hint: self.use_shift_enter_hint,
            quit_shortcut_key: self.quit_shortcut_key,
            rows: &self.status_rows,
            goal: Some(&self.goal_status),
            navigation: self.navigation_footer.as_ref(),
            task_running: self.is_task_running,
            agents_hint: self.agents_navigation_available(),
            second_conversation: self.command_scope.is_some(),
            vim: self.vim.label(),
            draft: self.draft_hints(),
            wsl: self.wsl,
            hits: &self.footer_hits,
            overflow: self.overflow,
        }
    }

    /// The first status row's left side as one line, for the transient
    /// footer above it and the cursor's place.
    fn first_status_line(&self) -> Option<Line<'static>> {
        self.status_rows
            .first()
            .filter(|row| !row.left.is_empty())
            .map(|row| crate::appearance::pieces_line(&row.left))
    }

    /// Resolve the effective footer mode via a small priority waterfall.
    ///
    /// The base mode is derived solely from whether the composer is empty:
    /// `ComposerEmpty` iff empty, otherwise `ComposerHasDraft`. Transient
    /// modes (overlay, quit reminder) can override that base when their
    /// conditions are active.
    pub(in crate::bottom_pane) fn footer_mode(&self) -> FooterMode {
        let base_mode = if self.is_empty() && self.access.notice().is_none() {
            FooterMode::ComposerEmpty
        } else {
            FooterMode::ComposerHasDraft
        };

        match self.footer_mode {
            FooterMode::ShortcutOverlay => FooterMode::ShortcutOverlay,
            _ if self.quit_shortcut_hint_visible() => FooterMode::QuitShortcutReminder,
            FooterMode::EscHint if self.is_empty() => FooterMode::EscHint,
            FooterMode::QuitShortcutReminder
            | FooterMode::ComposerEmpty
            | FooterMode::ComposerHasDraft
            | FooterMode::EscHint => base_mode,
        }
    }
}

impl Renderable for ChatComposer {
    fn cursor_pos(&self, area: Rect) -> Option<(u16, u16)> {
        if !self.has_focus || self.attachment_selected() {
            return None;
        }
        let [_, textarea_rect, popup_rect, _] = self.layout_areas(area);
        if self.history_search_active() || self.vim.search.input.is_some() {
            if popup_rect.is_empty() {
                return None;
            }
            let (_, x) = self.transient_footer(popup_rect.width, popup_rect.height)?;
            let col = (FOOTER_INDENT_COLS as u16)
                .saturating_add(x?)
                .min(popup_rect.width - 1);
            let y = popup_rect.y
                + u16::from(self.first_status_line().is_some() && popup_rect.height > 1);
            return Some((popup_rect.x + col, y));
        }
        let state = *self.textarea_state.borrow();
        let (x, y) = self.textarea.cursor_pos_with_state(textarea_rect, state)?;
        Some((
            if self.typing_preview().is_some() && x + 1 < textarea_rect.right() {
                x + 1
            } else {
                x
            },
            y,
        ))
    }

    fn desired_height(&self, width: u16) -> u16 {
        const COLS_WITH_MARGIN: u16 = LIVE_PREFIX_COLS + 1;
        let (above, below) = self.surrounding_rows(width);
        self.textarea
            .desired_height(width.saturating_sub(COLS_WITH_MARGIN))
            .saturating_add(2)
            .saturating_add(self.attachment_height())
            .saturating_add(above)
            .saturating_add(below)
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        let [composer_rect, textarea_rect, popup_rect, footer_rect] = self.layout_areas(area);
        self.textarea_area.set(textarea_rect);
        if self.footer_mode() == FooterMode::ShortcutOverlay {
            self.shortcut_page.set(usize::from(popup_rect.height));
        }
        self.footer_hits.borrow_mut().clear();
        match &self.active_popup {
            ActivePopup::Command(popup) => popup.render(popup_rect, buf),
            ActivePopup::Mention(popup) => popup.render(popup_rect, buf),
            ActivePopup::Skill(popup) => popup.render(popup_rect, buf),
            ActivePopup::None => match self.transient_footer(popup_rect.width, popup_rect.height) {
                Some((footer, _)) => {
                    let mut inner = popup_rect;
                    let indent = inner.width.min(FOOTER_INDENT_COLS as u16);
                    inner.x += indent;
                    inner.width -= indent;
                    self.footer_hits.replace(
                        footer
                            .paint(inner, buf)
                            .into_iter()
                            .map(|(rect, key)| (rect, crate::bottom_pane::FooterTarget::Key(key)))
                            .collect(),
                    );
                }
                None => {
                    // The footer hides while a paste burst buffers, so a pasted `?` does
                    // not flash "? for shortcuts" away and back.
                    let mut props = self.footer_props();
                    if props.mode == FooterMode::ComposerEmpty && self.is_in_paste_burst() {
                        props.mode = FooterMode::ComposerHasDraft;
                    }
                    render_footer(popup_rect, buf, props);
                }
            },
        }
        if !matches!(self.active_popup, ActivePopup::None) {
            render_footer(footer_rect, buf, self.footer_props());
        }
        Block::default()
            .style(user_message_style())
            .render(composer_rect, buf);
        self.paint_attachments(composer_rect, textarea_rect, buf);
        if !textarea_rect.is_empty() {
            let prefix = if self.prefix == super::Prefix::Shell {
                "!".light_red().bold()
            } else {
                "›".bold()
            };
            buf.set_span(
                textarea_rect.x - LIVE_PREFIX_COLS,
                textarea_rect.y,
                &prefix,
                textarea_rect.width,
            );
        }

        let mut state = self.textarea_state.borrow_mut();
        StatefulWidget::render(&self.textarea, textarea_rect, buf, &mut state);
        if let Some(ch) = self.typing_preview() {
            if let Some((x, y)) = self.textarea.cursor_pos_with_state(textarea_rect, *state) {
                if let Some(cell) = buf.cell_mut((x, y)) {
                    cell.set_char(ch);
                }
            }
        } else if self.is_empty()
            && !self.history_search_active()
            && self.vim.search.input.is_none()
            && !textarea_rect.is_empty()
        {
            if let Some(ghost) = self.prediction_ghost() {
                Line::from(vec![
                    Span::from(ghost).dim(),
                    Span::from("  [Tab/→ insert]").dim(),
                ])
                .render(textarea_rect, buf);
            } else {
                let placeholder = Span::from(self.placeholder_text.clone()).dim();
                Line::from(vec![placeholder]).render(textarea_rect, buf);
                let cursor = self.textarea.cursor_pos_with_state(textarea_rect, *state);
                self.render_stars(composer_rect, textarea_rect, cursor, buf);
            }
        }
    }
}

#[cfg(test)]
mod tests;
