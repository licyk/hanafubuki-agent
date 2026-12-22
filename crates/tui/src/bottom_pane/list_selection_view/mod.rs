// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyCode;
use ratatui::crossterm::event::KeyEvent;
use ratatui::crossterm::event::KeyModifiers;
use ratatui::layout::Constraint;
use ratatui::layout::Layout;
use ratatui::layout::Rect;
use ratatui::style::{Color, Stylize};
use ratatui::text::Line;
use ratatui::text::Span;
use ratatui::widgets::Widget;

use super::selection_popup_common::column_header;
use super::selection_popup_common::menu_surface_inset;
use super::selection_popup_common::render_menu_surface;
mod footer;
mod page;

use crate::app_event::AppEventSender;
use crate::key_hint::KeyBinding;
use crate::render::renderable::ColumnRenderable;
use crate::render::renderable::Renderable;
use footer::Footer;

use super::bottom_pane_view::BottomPaneView;
use super::popup_consts::MAX_POPUP_ROWS;
use super::scroll_state::ScrollState;
use super::selection_popup_common::measure_rows_height;
use super::selection_popup_common::render_rows;
use super::selection_popup_common::GenericDisplayRow;
use super::selection_popup_common::RowFacts;
use super::CancellationEvent;
use unicode_width::UnicodeWidthStr;

/// One selectable item in the generic selection list.
pub(crate) type SelectionAction = Box<dyn Fn(&AppEventSender) + Send + Sync>;

#[derive(Default)]
pub(crate) struct SelectionItem {
    pub name: String,
    pub display_shortcut: Option<KeyBinding>,
    pub description: Option<String>,
    pub selected_description: Option<String>,
    pub is_current: bool,
    pub is_default: bool,
    pub is_disabled: bool,
    pub actions: Vec<SelectionAction>,
    pub dismiss_on_select: bool,
    pub search_value: Option<String>,
    pub disabled_reason: Option<String>,
    /// Shown at the row's right edge, in columns ([`RowFacts`]).
    pub facts: Option<RowFacts>,
    /// The row that opens a field for a value the list does not name, so
    /// the caller tells it by this rather than by its place or its name.
    pub is_typed_entry: bool,
    /// A colour the row shows before its name, as a list of colours does.
    pub swatch: Option<Color>,
}

pub(crate) struct SelectionViewParams {
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub footer_note: Option<Line<'static>>,
    pub footer_hint: Option<String>,
    pub items: Vec<SelectionItem>,
    pub is_searchable: bool,
    pub search_placeholder: Option<String>,
    pub header: Box<dyn Renderable>,
    pub initial_selected_idx: Option<usize>,
    /// Name, description and fact column labels, aligned with their rows.
    pub facts_header: Option<[String; 3]>,
    /// Whether the list paints the shared menu surface behind itself. A
    /// page of the settings center sits on the composer's own area and
    /// leaves it off; a popup over the composer leaves it on.
    pub plain_surface: bool,
}

impl Default for SelectionViewParams {
    fn default() -> Self {
        Self {
            title: None,
            subtitle: None,
            footer_note: None,
            footer_hint: None,
            items: Vec::new(),
            is_searchable: false,
            search_placeholder: None,
            header: Box::new(()),
            initial_selected_idx: None,
            facts_header: None,
            plain_surface: false,
        }
    }
}

pub(crate) struct ListSelectionView {
    pub(super) extension: Option<String>,
    footer_note: Option<Line<'static>>,
    footer_hint: Option<String>,
    items: Vec<SelectionItem>,
    state: ScrollState,
    complete: bool,
    app_event_tx: AppEventSender,
    is_searchable: bool,
    page_list: bool,
    search_query: String,
    search_placeholder: Option<String>,
    filtered_indices: Vec<usize>,
    last_selected_actual_idx: Option<usize>,
    header: Box<dyn Renderable>,
    initial_selected_idx: Option<usize>,
    facts_header: Option<[String; 3]>,
    plain_surface: bool,
}

impl ListSelectionView {
    /// The list's footer at `width`: its note and its keys, wrapped.
    fn footer(&self, width: u16, height: u16) -> Footer {
        Footer::new(
            self.footer_note.clone(),
            self.footer_hint.as_deref(),
            Self::rows_width(width),
            height,
        )
    }

    pub fn new(params: SelectionViewParams, app_event_tx: AppEventSender) -> Self {
        let mut header = params.header;
        if params.title.is_some() || params.subtitle.is_some() {
            let title = params.title.map(|title| Line::from(title.bold()));
            let subtitle = params.subtitle.map(|subtitle| Line::from(subtitle.dim()));
            header = Box::new(ColumnRenderable::with([
                header,
                Box::new(title),
                Box::new(subtitle),
            ]));
        }
        let mut s = Self {
            extension: None,
            footer_note: params.footer_note,
            footer_hint: params.footer_hint,
            items: params.items,
            state: ScrollState::new(),
            complete: false,
            app_event_tx,
            is_searchable: params.is_searchable,
            page_list: false,
            search_query: String::new(),
            search_placeholder: if params.is_searchable {
                params.search_placeholder
            } else {
                None
            },
            filtered_indices: Vec::new(),
            last_selected_actual_idx: None,
            header,
            initial_selected_idx: params.initial_selected_idx,
            facts_header: params.facts_header,
            plain_surface: params.plain_surface,
        };
        s.apply_filter();
        s
    }

    fn visible_len(&self) -> usize {
        self.filtered_indices.len()
    }

    fn apply_filter(&mut self) {
        let previously_selected = self
            .state
            .selected_idx
            .and_then(|visible_idx| self.filtered_indices.get(visible_idx).copied())
            .or_else(|| {
                (!self.is_searchable)
                    .then(|| self.items.iter().position(|item| item.is_current))
                    .flatten()
            })
            .or_else(|| self.initial_selected_idx.take());

        if self.is_searchable && !self.search_query.is_empty() {
            let query_lower = self.search_query.to_lowercase();
            self.filtered_indices = self
                .items
                .iter()
                .enumerate()
                .filter(|(_, item)| {
                    item.search_value
                        .as_ref()
                        .is_some_and(|v| v.to_lowercase().contains(&query_lower))
                })
                .map(|(idx, _)| idx)
                .collect();
        } else {
            self.filtered_indices = (0..self.items.len()).collect();
        }

        let len = self.filtered_indices.len();
        self.state.selected_idx = self
            .state
            .selected_idx
            .and_then(|visible_idx| {
                self.filtered_indices
                    .get(visible_idx)
                    .and_then(|idx| self.filtered_indices.iter().position(|cur| cur == idx))
            })
            .or_else(|| {
                previously_selected.and_then(|actual_idx| {
                    self.filtered_indices
                        .iter()
                        .position(|idx| *idx == actual_idx)
                })
            })
            .or_else(|| (len > 0).then_some(0));

        let visible = self.visible_rows(len);
        self.state.clamp_selection(len);
        self.state.ensure_visible(len, visible);
    }

    fn build_rows(&self, width: u16) -> Vec<GenericDisplayRow> {
        self.filtered_indices
            .iter()
            .enumerate()
            .filter_map(|(visible_idx, actual_idx)| {
                self.items.get(*actual_idx).map(|item| {
                    let is_selected = self.state.selected_idx == Some(visible_idx);
                    let prefix = if is_selected { '›' } else { ' ' };
                    let name = item.name.as_str();
                    let marker = if item.is_current {
                        " (current)"
                    } else if item.is_default {
                        " (default)"
                    } else {
                        ""
                    };
                    let name_with_marker = format!("{name}{marker}");
                    let n = visible_idx + 1;
                    let mut wrap_prefix = format!("{prefix} ");
                    if !self.is_searchable {
                        let number = format!("{n}. ");
                        // The first visible line must identify the choice, even when
                        // it is the only line the list has room to paint.
                        let word = name.split_whitespace().next().unwrap_or_default();
                        if wrap_prefix.width() + number.len() + word.width() <= usize::from(width) {
                            wrap_prefix.push_str(&number);
                        }
                    }
                    let wrap_prefix_width = wrap_prefix.width();
                    let display_name = format!("{wrap_prefix}{name_with_marker}");
                    let description = is_selected
                        .then(|| item.selected_description.clone())
                        .flatten()
                        .or_else(|| item.description.clone());
                    let wrap_indent = description.is_none().then_some(wrap_prefix_width);
                    let is_disabled = item.is_disabled || item.disabled_reason.is_some();
                    GenericDisplayRow {
                        name: display_name,
                        display_shortcut: item.display_shortcut,
                        match_indices: None,
                        description,
                        wrap_indent,
                        is_disabled,
                        disabled_reason: item.disabled_reason.clone(),
                        facts: item.facts.clone(),
                        swatch: item.swatch,
                    }
                })
            })
            .collect()
    }

    fn move_up(&mut self) {
        let len = self.visible_len();
        self.state.move_up_wrap(len);
        let visible = self.visible_rows(len);
        self.state.ensure_visible(len, visible);
        self.skip_disabled(len, true);
    }

    fn move_down(&mut self) {
        let len = self.visible_len();
        self.state.move_down_wrap(len);
        let visible = self.visible_rows(len);
        self.state.ensure_visible(len, visible);
        self.skip_disabled(len, false);
    }

    fn accept(&mut self) {
        let selected_item = self
            .state
            .selected_idx
            .and_then(|idx| self.filtered_indices.get(idx))
            .and_then(|actual_idx| self.items.get(*actual_idx));
        let enabled =
            selected_item.filter(|item| item.disabled_reason.is_none() && !item.is_disabled);
        if let Some(item) = enabled {
            if let Some(actual_idx) = self
                .state
                .selected_idx
                .and_then(|idx| self.filtered_indices.get(idx))
            {
                self.last_selected_actual_idx = Some(*actual_idx);
            }
            for act in &item.actions {
                act(&self.app_event_tx);
            }
            if item.dismiss_on_select {
                self.complete = true;
            }
        } else if selected_item.is_none() {
            self.complete = true;
        }
    }

    pub(crate) fn set_header(&mut self, header: Box<dyn Renderable>) {
        self.header = header;
    }

    /// The highlighted item, by its index in the items given.
    pub(crate) fn selected_index(&self) -> Option<usize> {
        self.state
            .selected_idx
            .and_then(|idx| self.filtered_indices.get(idx).copied())
    }

    pub(crate) fn take_last_selected_index(&mut self) -> Option<usize> {
        self.last_selected_actual_idx.take()
    }

    /// The item last chosen from the list.
    pub(crate) fn selected_item(&self, index: usize) -> Option<&SelectionItem> {
        self.items.get(index)
    }

    /// The list's items replaced by `items`, the search kept: `selected`
    /// (an index in `items`) is selected when the search shows it, else the
    /// first row, and kept on the line the selected row was on while the
    /// rows below fill the list.
    pub(crate) fn replace_items(&mut self, items: Vec<SelectionItem>, selected: Option<usize>) {
        let line = self
            .state
            .selected_idx
            .map(|idx| idx.saturating_sub(self.state.scroll_top));
        self.items = items;
        self.apply_filter();
        let len = self.visible_len();
        let visible = self.visible_rows(len);
        self.state.selected_idx = selected
            .and_then(|actual| self.filtered_indices.iter().position(|idx| *idx == actual))
            .or_else(|| (len > 0).then_some(0));
        if let (Some(line), Some(idx)) = (line, self.state.selected_idx) {
            self.state.scroll_top = idx.saturating_sub(line).min(len.saturating_sub(visible));
        }
        self.state.ensure_visible(len, visible);
    }

    /// The header of the fact columns, when the rows show them at `width`.
    fn facts_header(&self, rows: &[GenericDisplayRow], width: u16) -> Option<Line<'static>> {
        let header = self.facts_header.as_ref()?;
        column_header(
            rows,
            &self.state,
            self.row_limit(),
            Self::rows_width(width),
            header,
        )
    }

    /// Whether the fact columns have a header at `width`.
    fn rows_width(total_width: u16) -> u16 {
        if total_width > 4 {
            total_width - 2
        } else {
            total_width
        }
    }

    /// Steps past the rows that cannot be selected, `up` or down: a moved
    /// selection lands on the next row that can be.
    fn skip_disabled(&mut self, len: usize, up: bool) {
        for _ in 0..len {
            let disabled = self
                .state
                .selected_idx
                .and_then(|idx| self.filtered_indices.get(idx))
                .and_then(|actual_idx| self.items.get(*actual_idx))
                .is_some_and(|item| item.disabled_reason.is_some() || item.is_disabled);
            if !disabled {
                return;
            }
            if up {
                self.state.move_up_wrap(len);
            } else {
                self.state.move_down_wrap(len);
            }
        }
    }
}

impl BottomPaneView for ListSelectionView {
    fn command(&self) -> Option<&str> {
        self.extension.as_deref()
    }
    fn hover_targets(&self, out: &mut Vec<ratatui::layout::Rect>) {
        self.state.hover_targets(out);
    }

    fn pointer_key(
        &mut self,
        mouse: ratatui::crossterm::event::MouseEvent,
    ) -> Option<ratatui::crossterm::event::KeyCode> {
        self.state.pointer(mouse, KeyCode::Enter)
    }

    fn handle_key_event(&mut self, key_event: KeyEvent) {
        if key_event.kind != ratatui::crossterm::event::KeyEventKind::Release {
            self.state.cancel_press();
        }
        match key_event {
            // Some terminals (or configurations) send Control key chords as
            // C0 control characters without reporting the CONTROL modifier.
            // Handle fallbacks for Ctrl-P/N here so navigation works everywhere.
            KeyEvent {
                code: KeyCode::Up, ..
            }
            | KeyEvent {
                code: KeyCode::Char('p'),
                modifiers: KeyModifiers::CONTROL,
                ..
            }
            | KeyEvent {
                code: KeyCode::Char('\u{0010}'),
                modifiers: KeyModifiers::NONE,
                ..
            } /* ^P */ => self.move_up(),
            KeyEvent {
                code: KeyCode::Char('k'),
                modifiers: KeyModifiers::NONE,
                ..
            } if !self.is_searchable => self.move_up(),
            KeyEvent {
                code: KeyCode::Down,
                ..
            }
            | KeyEvent {
                code: KeyCode::Char('n'),
                modifiers: KeyModifiers::CONTROL,
                ..
            }
            | KeyEvent {
                code: KeyCode::Char('\u{000e}'),
                modifiers: KeyModifiers::NONE,
                ..
            } /* ^N */ => self.move_down(),
            KeyEvent {
                code: KeyCode::Char('j'),
                modifiers: KeyModifiers::NONE,
                ..
            } if !self.is_searchable => self.move_down(),
            KeyEvent {
                code: KeyCode::PageUp,
                ..
            } => self.page(true),
            KeyEvent {
                code: KeyCode::PageDown,
                ..
            } => self.page(false),
            KeyEvent {
                code: KeyCode::Backspace,
                ..
            } if self.is_searchable => {
                self.search_query.pop();
                self.apply_filter();
            }
            KeyEvent {
                code: KeyCode::Esc, ..
            } => {
                self.on_ctrl_c();
            }
            KeyEvent {
                code: KeyCode::Char(c),
                modifiers,
                ..
            } if self.is_searchable
                && !modifiers.contains(KeyModifiers::CONTROL)
                && !modifiers.contains(KeyModifiers::ALT) =>
            {
                self.search_query.push(c);
                self.apply_filter();
            }
            KeyEvent {
                code: KeyCode::Char(c),
                modifiers,
                ..
            } if !self.is_searchable
                && !modifiers.contains(KeyModifiers::CONTROL)
                && !modifiers.contains(KeyModifiers::ALT) =>
            {
                let idx = c
                    .to_digit(10)
                    .map(|d| d as usize)
                    .and_then(|d| d.checked_sub(1))
                    .filter(|idx| {
                        self.items
                            .get(*idx)
                            .is_some_and(|item| item.disabled_reason.is_none() && !item.is_disabled)
                    });
                if let Some(idx) = idx {
                    self.state.selected_idx = Some(idx);
                    self.accept();
                }
            }
            KeyEvent {
                code: KeyCode::Enter,
                modifiers: KeyModifiers::NONE,
                ..
            } => self.accept(),
            _ => {}
        }
    }

    fn is_complete(&self) -> bool {
        self.complete
    }

    fn on_ctrl_c(&mut self) -> CancellationEvent {
        self.complete = true;
        CancellationEvent::Handled
    }
}

impl Renderable for ListSelectionView {
    fn desired_height(&self, width: u16) -> u16 {
        let rows_height = if self.page_list {
            return self.page_height();
        } else if self.plain_surface {
            self.page_rows_height(width)
        } else {
            // Measure wrapped height for up to MAX_POPUP_ROWS items at the
            // given width, from the same display rows the renderer draws.
            let rows_width = Self::rows_width(width);
            measure_rows_height(
                &self.build_rows(rows_width),
                &self.state,
                self.row_limit(),
                rows_width.saturating_add(1),
            )
        };

        // Subtract 4 for the padding on the left and right of the header.
        let mut height = self.header.desired_height(width.saturating_sub(4));
        height = height.saturating_add(rows_height + 3);
        if self.has_facts_header(width) {
            height = height.saturating_add(1);
        }
        if self.is_searchable {
            height = height.saturating_add(1);
        }
        height = height.saturating_add(self.footer(width, u16::MAX).height());
        height
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        self.state.hits.borrow_mut().clear();
        self.state.controls.clear();
        if area.height == 0 || area.width == 0 {
            return;
        }

        if self.page_list {
            self.render_page_list(area, buf);
            return;
        }
        let footer = self.footer(
            area.width,
            area.height
                .saturating_sub(1 + u16::from(self.is_searchable)),
        );
        let footer_rows = footer.height();
        let [content_area, footer_area] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(footer_rows)]).areas(area);

        let outer_content_area = content_area;
        // A page of the settings center keeps the composer's own background;
        // a popup paints the shared menu surface. Either way the content is
        // laid out inside the same inset.
        let content_area = if self.plain_surface {
            menu_surface_inset(outer_content_area)
        } else {
            render_menu_surface(outer_content_area, buf)
        };

        let header_height = self
            .header
            // Subtract 4 for the padding on the left and right of the header.
            .desired_height(outer_content_area.width.saturating_sub(4));
        let rows_width = Self::rows_width(outer_content_area.width);
        let rows = self.build_rows(rows_width);
        let rows_height = measure_rows_height(
            &rows,
            &self.state,
            self.row_limit(),
            rows_width.saturating_add(1),
        );
        let facts_header = self.facts_header(&rows, outer_content_area.width);
        let spare = content_area.height.saturating_sub(1);
        let search = u16::from(self.is_searchable && spare > 0);
        let facts = u16::from(facts_header.is_some() && spare > search);
        // A popup's rows are few, so their length yields the last row to
        // the header when the area is short; a page's are as many as the
        // search leaves, so they take what the header and the search leave
        // and scroll within it.
        let list = if self.plain_surface {
            Constraint::Fill(1)
        } else {
            Constraint::Length(rows_height.min(content_area.height - search - facts))
        };
        let [header_area, position_area, search_area, facts_header_area, list_area] =
            Layout::vertical([
                Constraint::Max(header_height),
                Constraint::Max(1),
                Constraint::Length(search),
                Constraint::Length(facts),
                list,
            ])
            .areas(content_area);

        Line::from(self.state.position(rows.len()).dim()).render(position_area, buf);
        self.header.render(header_area, buf);

        if self.is_searchable {
            let query_span: Span<'static> = if self.search_query.is_empty() {
                self.search_placeholder
                    .as_ref()
                    .map(|placeholder| placeholder.clone().dim())
                    .unwrap_or_else(|| "".into())
            } else {
                self.search_query.clone().into()
            };
            Line::from(query_span).render(search_area, buf);
        }

        if let Some(facts_header) = facts_header {
            // Over the rows, which are drawn from two columns further left.
            let facts_header_area = Rect {
                x: area.x,
                width: rows_width,
                ..facts_header_area
            };
            facts_header.render(facts_header_area, buf);
        }

        if list_area.height > 0 {
            let render_area = Rect {
                x: area.x,
                y: list_area.y,
                width: rows_width.max(1),
                height: list_area.height,
            };
            render_rows(
                render_area,
                buf,
                &rows,
                &self.state,
                self.row_limit(),
                "no matches",
            );
        }

        footer.render(footer_area, buf, &self.state.controls);
    }
}

#[cfg(test)]
mod tests;
