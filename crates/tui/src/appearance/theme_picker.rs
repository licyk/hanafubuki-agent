// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! `/theme`'s picker: the bundled themes and the custom `.tmTheme` files
//! of the themes directory. Moving through the list makes the highlighted
//! theme the one in use, shown on a sample diff beside the list (under
//! it in a narrow terminal); Enter keeps it and saves `tui.theme`, Esc and
//! Ctrl-C put back the theme the picker opened with.

use crate::agent_bridge::SettingsReply;
use crate::commands::CommandReply;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::widgets::{Paragraph, Widget, Wrap};
use syntect::highlighting::Theme;
use unicode_width::UnicodeWidthStr;

use super::AppearanceEvent;
use crate::app_event::{AppEvent, AppEventSender};
use crate::bottom_pane::{
    BottomPaneView, CancellationEvent, ListSelectionView, SelectionItem, SelectionViewParams,
};
use crate::diff_render::{
    current_diff_render_style_context, highlight_lines, push_wrapped_diff_line, DiffLineType,
};
use crate::render::highlight::{
    current_syntax_theme, custom_themes, default_theme_name, list_available_themes,
    resolve_theme_by_name, set_syntax_theme,
};
use crate::render::renderable::Renderable;

/// The sample: one line removed and one added between two kept.
const PREVIEW_ROWS: [(DiffLineType, &str); 4] = [
    (DiffLineType::Context, "fn greet(name: &str) -> String {"),
    (DiffLineType::Delete, "    format!(\"Hello, {}!\", name)"),
    (
        DiffLineType::Insert,
        "    format!(\"Hello, {name}!\") // 42",
    ),
    (DiffLineType::Context, "}"),
];
const TITLE: &str = "Select Syntax Theme";
const THEME_LOCATION: &str = "Custom .tmTheme files go in the server data directory under themes/.";
const FILTER: &str = "Type to filter themes...";
const GAP: u16 = 2;

pub(crate) struct ThemePicker {
    loading: Option<(uuid::Uuid, Option<String>, AppEventSender)>,
    error: Option<String>,
    list: ListSelectionView,
    list_width: u16,
    /// The theme of each item.
    names: Vec<String>,
    /// The theme in use when the picker opened.
    original: Theme,
    previewed: Option<usize>,
}

impl ThemePicker {
    /// The picker, the saved `tui.theme` (`current`) highlighted.
    pub(crate) fn new(current: Option<&str>, tx: AppEventSender) -> Self {
        let entries = list_available_themes(&custom_themes().unwrap_or_default());
        let current = current
            .filter(|name| entries.iter().any(|entry| entry.name == *name))
            .unwrap_or_else(|| default_theme_name());
        let initial = entries.iter().position(|entry| entry.name == current);
        let items: Vec<_> = entries
            .iter()
            .map(|entry| {
                let name = entry.name.clone();
                SelectionItem {
                    name: if entry.is_custom {
                        format!("{} (custom)", entry.name)
                    } else {
                        entry.name.clone()
                    },
                    is_current: entry.name == current,
                    search_value: Some(entry.name.clone()),
                    dismiss_on_select: true,
                    actions: vec![Box::new(move |tx| {
                        tx.send(AppEvent::Appearance(AppearanceEvent::ThemeSaved(
                            name.clone(),
                        )))
                    })],
                    ..Default::default()
                }
            })
            .collect();
        let list_width = items
            .iter()
            .map(|item| {
                let marker = if item.is_current { " (current)" } else { "" };
                2 + item.name.width() + marker.len()
            })
            .max()
            .unwrap_or_default()
            .max(FILTER.len());
        let list = ListSelectionView::new_page(
            SelectionViewParams {
                items,
                is_searchable: true,
                search_placeholder: Some(FILTER.to_string()),
                initial_selected_idx: initial,
                ..Default::default()
            },
            tx,
        );
        let previewed = list.selected_index();
        Self {
            loading: None,
            error: None,
            list,
            list_width: u16::try_from(list_width).unwrap_or(u16::MAX),
            names: entries.into_iter().map(|entry| entry.name).collect(),
            original: current_syntax_theme(),
            previewed,
        }
    }

    pub(crate) fn open(current: Option<&str>, tx: AppEventSender) -> (Self, Option<uuid::Uuid>) {
        let mut picker = Self::new(current, tx.clone());
        let request = custom_themes().is_none().then(uuid::Uuid::new_v4);
        picker.loading = request.map(|id| (id, current.map(str::to_owned), tx));
        (picker, request)
    }

    /// Leave room for the whole diff line when the filter and sample fit side by side.
    fn columns(&self, width: u16) -> Option<(u16, u16)> {
        let sample = PREVIEW_ROWS
            .iter()
            .map(|(_, line)| line.len() as u16 + 1)
            .max()
            .unwrap_or_default();
        let available = width.saturating_sub(sample + GAP);
        if available < FILTER.len() as u16 {
            return None;
        }
        let list = self.list_width.min(available);
        Some((list, width - list - GAP))
    }

    /// After a key: the highlighted theme is the one in use; a picker
    /// closed without a choice puts the first one back.
    fn follow_selection(&mut self) {
        if self.loading.is_some() {
            return;
        }
        if self.list.is_complete() {
            match self.list.take_last_selected_index() {
                Some(index) => self.preview(Some(index)),
                None => set_syntax_theme(self.original.clone()),
            }
            return;
        }
        let selected = self.list.selected_index();
        if selected != self.previewed {
            self.preview(selected);
        }
    }

    fn preview(&mut self, index: Option<usize>) {
        self.previewed = index;
        let theme = index
            .and_then(|index| self.names.get(index))
            .and_then(|name| resolve_theme_by_name(name, custom_themes().as_deref()));
        if let Some(theme) = theme {
            set_syntax_theme(theme);
        }
    }
}

impl BottomPaneView for ThemePicker {
    fn hover_targets(&self, out: &mut Vec<ratatui::layout::Rect>) {
        if self.loading.is_none() {
            self.list.hover_targets(out);
        }
    }

    fn pointer_key(
        &mut self,
        mouse: ratatui::crossterm::event::MouseEvent,
    ) -> Option<ratatui::crossterm::event::KeyCode> {
        if self.loading.is_some() {
            return None;
        }
        self.list.pointer_key(mouse)
    }

    fn handle_key_event(&mut self, key: KeyEvent) {
        if self.loading.is_some() && key.code != KeyCode::Esc {
            return;
        }
        self.list.handle_key_event(key);
        self.follow_selection();
    }

    fn take_command_reply(&mut self, reply: CommandReply) -> Option<CommandReply> {
        let CommandReply::Settings(SettingsReply::Themes(id, result)) = reply else {
            return Some(reply);
        };
        if self.is_complete() {
            return None;
        }
        let (_, current, tx) = self.loading.take_if(|(request, ..)| *request == id)?;
        match result {
            Ok(catalog) => {
                crate::render::highlight::cache_themes(Some(catalog));
                *self = Self::new(current.as_deref(), tx);
            }
            Err(error) => self.error = Some(error),
        }
        None
    }

    fn is_complete(&self) -> bool {
        self.list.is_complete()
    }

    fn on_ctrl_c(&mut self) -> CancellationEvent {
        let event = self.list.on_ctrl_c();
        self.follow_selection();
        event
    }
}

impl Renderable for ThemePicker {
    fn desired_height(&self, width: u16) -> u16 {
        if self.loading.is_some() {
            return 1;
        }
        let help = Paragraph::new(self.error.as_deref().unwrap_or(THEME_LOCATION))
            .wrap(Wrap { trim: true })
            .line_count(width.max(1)) as u16;
        let body = if let Some((list, _)) = self.columns(width) {
            self.list
                .desired_height(list)
                .max(PREVIEW_ROWS.len() as u16)
        } else {
            self.list
                .desired_height(width)
                .saturating_add(1 + preview_height(width))
        };
        body.saturating_add(1 + help)
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            self.list.render(area, buf);
            return;
        }
        if self.loading.is_some() {
            Widget::render(Line::from("Loading themes…"), area, buf);
            return;
        }
        let mut body = area;
        // On short screens the list takes priority over the title and help.
        if body.height > 2 {
            Widget::render(Line::from(TITLE.bold()), Rect { height: 1, ..body }, buf);
            body.y += 1;
            body.height -= 1;
        }
        let help = Paragraph::new(self.error.as_deref().unwrap_or(THEME_LOCATION).dim())
            .wrap(Wrap { trim: true });
        let help_height = help.line_count(body.width) as u16;
        if help_height.saturating_add(3) <= body.height {
            help.render(
                Rect {
                    height: help_height,
                    ..body
                },
                buf,
            );
            body.y += help_height;
            body.height -= help_height;
        }

        let (list, preview) = if let Some((list, sample)) = self.columns(body.width) {
            (
                Rect {
                    width: list,
                    ..body
                },
                Rect::new(body.x + list + GAP, body.y, sample, body.height),
            )
        } else {
            let room_after_list = body
                .height
                .saturating_sub(self.list.desired_height(body.width).saturating_add(1));
            let sample = preview_height(body.width)
                .min((body.height / 2).max(room_after_list))
                .min(body.height.saturating_sub(3));
            let gap = u16::from(sample > 0);
            let list = body.height - sample - gap;
            (
                Rect {
                    height: list,
                    ..body
                },
                Rect::new(body.x, body.bottom() - sample, body.width, sample),
            )
        };
        self.list.render(list, buf);
        if !preview.is_empty() {
            Paragraph::new(preview_lines(preview.width)).render(preview, buf);
        }
    }
}

// The sample is ASCII, with one column for the diff sign on every wrapped row.
fn preview_height(width: u16) -> u16 {
    let columns = usize::from(width.saturating_sub(1).max(1));
    PREVIEW_ROWS
        .iter()
        .map(|(_, text)| text.len().div_ceil(columns) as u16)
        .sum()
}

/// The sample diff in the active theme, wrapped to its pane.
pub(crate) fn preview_lines(width: u16) -> Vec<Line<'static>> {
    let texts: Vec<String> = PREVIEW_ROWS
        .iter()
        .map(|(_, text)| text.to_string())
        .collect();
    let highlighted = highlight_lines("preview.rs", &texts).unwrap_or_default();
    let mut highlighted = highlighted.into_iter();
    let style = current_diff_render_style_context();
    PREVIEW_ROWS
        .iter()
        .flat_map(|(kind, text)| {
            let spans = highlighted.next();
            push_wrapped_diff_line(
                *kind,
                text,
                spans.as_deref(),
                None,
                usize::from(width),
                style,
            )
        })
        .collect()
}

#[cfg(test)]
mod tests;
