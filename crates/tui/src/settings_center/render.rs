// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The center on the screen (Codex's `config_panel/render.rs`): the title
//! with the last outcome under it, the tabs, the rows as label · value ·
//! description columns (the label column as wide as the widest label, the
//! value padded), the selected row's `›`, and its own hint at the bottom.
//! Under 45 columns of description, the selected row's description wraps
//! below the list instead.

use hanafubuki_agent_client_types::SettingsCatalog;
use hanafubuki_agent_foundation::settings::{SettingKind, SettingSpec, SettingValue};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph, Widget, Wrap};
use unicode_width::UnicodeWidthStr;

use super::editor::{LineEditor, ListState};
use super::main_page::tabs;
use super::values::{group_label, value_text};
use super::{Notice, Page, SettingsCenter};
use crate::text_formatting::truncate_to_width;
use crate::wrapping::word_wrap_lines;

/// The description column's narrowest; below it, it moves under the list.
const NARROW_DESCRIPTION: u16 = 45;
const VALUE_MIN: usize = 20;
/// The lines the selected row's description takes below a narrow list.
const NARROW_LINES: u16 = 3;
/// `Search › `.
const SEARCH_PREFIX: u16 = 9;

/// One row as a page shows it.
pub(super) struct Row<'a> {
    pub(super) label: String,
    pub(super) value: String,
    /// The layer above the user's file that sets the value, dim after it.
    pub(super) source: Option<String>,
    pub(super) description: String,
    pub(super) style: RowStyle,
    pub(super) selectable: bool,
    pub(super) enter: &'static str,
    pub(super) shortcuts: Vec<(char, &'static str)>,
    /// The editor in its value column, while it is edited.
    pub(super) editor: Option<&'a LineEditor>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RowStyle {
    Plain,
    Heading,
    Issue,
    Disabled,
}

impl<'a> Row<'a> {
    pub(super) fn heading(title: &str) -> Self {
        Self {
            style: RowStyle::Heading,
            selectable: false,
            ..Self::open(title, "", "")
        }
    }

    /// A row that opens something, or does something.
    pub(super) fn open(label: &str, value: &str, description: &str) -> Self {
        Self {
            label: label.to_string(),
            value: value.to_string(),
            source: None,
            description: description.to_string(),
            style: RowStyle::Plain,
            selectable: true,
            enter: "open",
            shortcuts: Vec::new(),
            editor: None,
        }
    }

    /// A setting or a field: its value as its kind reads; `opens` when
    /// Enter opens a page of its own.
    pub(super) fn setting(
        spec: &SettingSpec,
        value: Option<&SettingValue>,
        secret_set: bool,
        opens: bool,
    ) -> Self {
        let mut text = value_text(spec, value, secret_set);
        let enter = match &spec.kind {
            _ if opens => "open",
            SettingKind::Boolean => "toggle",
            SettingKind::Choice { .. } | SettingKind::ChoiceOrText { .. } => "choose",
            SettingKind::TextList { .. } => "edit the list",
            _ => "edit",
        };
        if opens
            || matches!(
                spec.kind,
                SettingKind::Choice { .. }
                    | SettingKind::ChoiceOrText { .. }
                    | SettingKind::TextList { .. }
            )
        {
            text.push_str(" ›");
        }
        Self {
            enter,
            ..Self::open(&spec.label, &text, &spec.summary)
        }
    }
}

/// Where the last frame put what the pointer reaches.
#[derive(Debug, Default)]
pub(super) struct Layout {
    pub(super) breadcrumbs: Vec<(Rect, usize)>,
    /// Each tab's cells and its place among the tabs.
    pub(super) tabs: Vec<(Rect, usize)>,
    /// Each row drawn: its line and its index.
    pub(super) rows: Vec<(u16, usize)>,
    pub(super) list: Rect,
    pub(super) cursor: Option<(u16, u16)>,
    pub(super) footer: Vec<(Rect, ratatui::crossterm::event::KeyCode)>,
}

impl SettingsCenter {
    /// Draws the center; the area a command's views take, when they are
    /// the page on top.
    pub(crate) fn render(&mut self, area: Rect, buf: &mut Buffer) -> Option<Rect> {
        self.expire_notice(std::time::Instant::now());
        Clear.render(area, buf);
        let margin = crate::ui_consts::LIVE_PREFIX_COLS;
        let inset = if usize::from(area.width.saturating_sub(2 * margin)) >= "Settings".width() {
            margin
        } else {
            0
        };
        let area = Rect {
            x: area.x + inset,
            width: area.width - 2 * inset,
            ..area
        };
        let mut layout = Layout::default();
        if area.is_empty() {
            self.layout = layout;
            return None;
        }
        let Some(catalog) = self.catalog.as_ref() else {
            let mut rows = area.rows();
            if area.height >= 4 {
                rows.next();
            }
            if area.height >= 3 {
                Line::from("Settings".bold()).render(rows.next().unwrap_or_default(), buf);
            }
            let text = match &self.read_error {
                Some(error) => format!("The settings could not be read: {error}").red(),
                None => "Reading the settings…".dim(),
            };
            Line::from(text).render(rows.next().unwrap_or_default(), buf);
            if area.height > 1 {
                let footer = crate::footer_hint::Footer::fit(
                    vec![crate::footer_hint::Hint::key(
                        "esc",
                        "back",
                        Some(ratatui::crossterm::event::KeyCode::Esc),
                        1,
                    )],
                    area.width,
                    1,
                );
                layout.footer = footer.paint(
                    Rect {
                        y: area.bottom() - 1,
                        height: 1,
                        ..area
                    },
                    buf,
                );
            }
            self.layout = layout;
            return None;
        };
        let top = self.pages.len() - 1;
        let page = &self.pages[top];
        let items = self.list_items(top);
        let (view, mut list) = match page {
            Page::Main(page) => (page.view(catalog, &page.rows(catalog)), page.list),
            Page::Collection(page) => (page.view(catalog), page.list),
            Page::Form(page) => (page.view(catalog), page.list),
            Page::Choice(page) => (page.view(), page.list),
            Page::Tool(page) => (page.view(&items), page.list),
            Page::List(page) => (page.view(&items), page.list),
            Page::Hosted { .. } => {
                let body = self.page_body(area, catalog, &mut layout, buf);
                self.layout = layout;
                return Some(body);
            }
        };
        let footer = super::hints::footer(page, &view, list.selected, area);
        let buttons = Rect {
            y: area.bottom() - footer.height(),
            height: footer.height(),
            ..area
        };
        let body = self.page_body(
            Rect {
                height: area.height - buttons.height,
                ..area
            },
            catalog,
            &mut layout,
            buf,
        );
        let empty = if matches!(page, Page::Main(p) if p.search.is_some()) {
            "Nothing matches."
        } else {
            ""
        };
        let header = match page {
            Page::Tool(page) => Some(page.columns()),
            Page::List(page) => page.columns(),
            _ => None,
        };
        render_list(&mut layout, &view, &mut list, body, buf, empty, header);
        layout.footer = footer.paint(buttons, buf);
        drop(view);
        if let Some(state) = self.pages[top].list_mut() {
            *state = list;
        }
        self.layout = layout;
        None
    }

    fn page_body(
        &self,
        area: Rect,
        catalog: &SettingsCatalog,
        layout: &mut Layout,
        buf: &mut Buffer,
    ) -> Rect {
        let page = &self.pages[self.pages.len() - 1];
        let hosted = matches!(page, Page::Hosted { .. });
        let minimum = match page {
            // Question, choices and return shortcut of a hosted page.
            Page::Hosted { .. } => 4,
            Page::Main(_) => 2,
            _ => 1,
        };
        let notice = notice_line(&self.notice, self.editor_error());
        let mut notice = if notice.width() == 0 {
            Vec::new()
        } else {
            word_wrap_lines([notice], usize::from(area.width))
        };
        let spare = area.height.saturating_sub(minimum);
        // Blank rows around the title, status, controls and footer disappear first.
        let spacious = spare >= 7 + NARROW_LINES && !hosted;
        let top = area.y + u16::from(spacious || (hosted && spare >= 3));
        let header = Rect {
            y: top,
            height: spare
                .saturating_sub(top - area.y)
                .saturating_sub(u16::from(!notice.is_empty())),
            ..area
        };
        let mut y = top;
        if !header.is_empty() {
            let (links, last) = self.render_breadcrumbs(catalog, header, buf);
            layout.breadcrumbs = links;
            y = last + 1;
        }
        let line = |y| Rect {
            y,
            height: 1,
            ..area
        };
        notice.truncate(usize::from(
            area.bottom().saturating_sub(y).saturating_sub(minimum),
        ));
        for text in &notice {
            text.render(line(y), buf);
            y += 1;
        }
        if hosted {
            y += u16::from(area.height >= 16 && area.bottom() - y > minimum);
            return Rect {
                y,
                height: area.bottom() - y,
                ..area
            };
        }
        let bottom = area.bottom() - u16::from(spacious && area.bottom() - y > minimum);
        if spacious && bottom - y >= minimum + 2 {
            y += 1 + u16::from(notice.is_empty());
        }
        if let Page::Main(main) = page {
            if let Some(search) = &main.search {
                if spacious && bottom - y > 4 {
                    y += 2;
                }
                if bottom - y > 1 || search.editing {
                    let prefix = if area.width > SEARCH_PREFIX {
                        "Search › "
                    } else {
                        ""
                    };
                    let indent = prefix.width() as u16;
                    let (query, cursor) = search.query.line(
                        "type to search every tab",
                        search.query.display(true),
                        area.width - indent,
                    );
                    let mut spans = vec![prefix.dim()];
                    spans.extend(query.spans);
                    Line::from(spans).render(line(y), buf);
                    if search.editing {
                        layout.cursor =
                            cursor.map(|x| ((area.x + indent + x).min(area.right() - 1), y));
                    }
                    y += 1;
                }
            } else if bottom - y > 1 {
                layout.tabs = render_tabs(catalog, main.tab, line(y), buf);
                y += 1;
            }
            if spacious && bottom - y > 1 {
                y += 1;
            }
        } else if bottom - y > 1 {
            let subtitle = match page {
                Page::Form(form) => form.subtitle(catalog),
                Page::Choice(choice) => choice.subtitle.clone(),
                Page::Tool(page) => page.subtitle(),
                Page::List(list) => list.spec.summary.clone(),
                _ => String::new(),
            };
            if !subtitle.is_empty() {
                let height = (bottom - y - 1).min(2);
                Paragraph::new(subtitle.dim())
                    .wrap(Wrap { trim: true })
                    .render(Rect { y, height, ..area }, buf);
                y += height;
                if spacious && bottom - y > 1 {
                    y += 1;
                }
            }
        }
        Rect {
            y,
            height: bottom - y,
            ..area
        }
    }

    /// Where the frame's cursor goes: in the field being edited.
    pub(crate) fn cursor(&self) -> Option<(u16, u16)> {
        self.layout.cursor
    }

    /// Why the field being edited was refused.
    fn editor_error(&self) -> Option<&str> {
        let editor = match self.pages.last()? {
            Page::Main(page) => page.editor.as_ref(),
            Page::Form(page) => page.editor.as_ref(),
            Page::Tool(page) => page.editor.as_ref(),
            Page::List(page) => page.editor.as_ref().map(|(_, editor)| editor),
            _ => None,
        };
        editor?.error.as_deref()
    }
}

fn notice_line(notice: &Notice, editor_error: Option<&str>) -> Line<'static> {
    if let Some(error) = editor_error {
        return Line::from(format!("✗ {error}").red());
    }
    match notice {
        Notice::Ready => Line::default(),
        Notice::Busy(text) => Line::from(text.clone().dim()),
        Notice::Done(text, _) => Line::from(text.clone().green()),
        Notice::Failed(text) => Line::from(text.clone().red()),
    }
}

/// The tabs, each with how many of its values have an issue; when they
/// do not fit, from the first that lets the selected one show.
fn render_tabs(
    catalog: &SettingsCatalog,
    selected: usize,
    area: Rect,
    buf: &mut Buffer,
) -> Vec<(Rect, usize)> {
    let labels = tabs(catalog)
        .into_iter()
        .map(|group| match issues_in(catalog, group) {
            0 => (format!(" {} ", group_label(group)), false),
            count => (format!(" {} ({count}) ", group_label(group)), true),
        })
        .collect::<Vec<_>>();
    let selected = selected.min(labels.len().saturating_sub(1));
    let width = |range: &[(String, bool)]| {
        range
            .iter()
            .map(|(label, _)| label.width() + 1)
            .sum::<usize>()
    };
    let first = (0..=selected)
        .find(|first| width(&labels[*first..=selected]) <= usize::from(area.width))
        .unwrap_or(selected);
    let mut x = area.x;
    let mut hits = Vec::new();
    for (index, (label, issues)) in labels.into_iter().enumerate().skip(first) {
        let label = if index == selected && label.width() > usize::from(area.width) {
            truncate_to_width(label.trim(), usize::from(area.width))
        } else {
            label
        };
        let width = label.width() as u16;
        if width > area.right().saturating_sub(x) {
            break;
        }
        let span = if index == selected {
            Span::styled(label, crate::style::section_tab_style(true))
        } else if issues {
            label.yellow()
        } else {
            label.dim()
        };
        let cell = Rect { x, width, ..area };
        Line::from(span).render(cell, buf);
        hits.push((cell, index));
        x = cell.right().saturating_add(1);
    }
    hits
}

/// The values, collections and records of `group` that have an issue.
fn issues_in(
    catalog: &SettingsCatalog,
    group: hanafubuki_agent_settings_types::SettingsGroup,
) -> usize {
    let values = catalog
        .sections
        .iter()
        .filter(|section| section.group == group)
        .flat_map(|section| &section.values)
        .filter(|state| state.issue.is_some())
        .count();
    let collections = catalog
        .collections
        .iter()
        .filter(|collection| collection.group == group)
        .map(|collection| {
            collection.issues.len()
                + collection
                    .records
                    .iter()
                    .filter(|record| record.issue.is_some())
                    .count()
        })
        .sum::<usize>();
    values + collections
}

/// The rows in `area`, scrolled to the selected one; under a narrow
/// description column, the selected row's description below them. The
/// label and value columns are as wide as their rows ask for, so a wide
/// terminal shows both whole: the label takes at most half of it, and the
/// value what the description leaves.
fn render_list(
    layout: &mut Layout,
    rows: &[Row],
    list: &mut ListState,
    mut area: Rect,
    buf: &mut Buffer,
    empty: &str,
    header: Option<(&str, &str)>,
) {
    if area.is_empty() {
        return;
    }
    let width = usize::from(area.width);
    let label_width = rows
        .iter()
        .filter(|row| row.style != RowStyle::Heading)
        .map(|row| row.label.width())
        .max()
        .unwrap_or(0)
        .max(header.map_or(0, |(label, _)| label.width()))
        .min(width / 2);
    let wanted_value = rows
        .iter()
        .map(|row| row.value.width() + row.source.as_ref().map_or(0, |source| source.width() + 3))
        .max()
        .unwrap_or(0);
    // What the value and the description share once the label has its own;
    // the value takes what it asks for, but no more than half of it, and
    // leaves the description its narrowest.
    let rest = width.saturating_sub(2 + label_width + 2 + 2);
    let value_width = wanted_value
        .min(rest / 2)
        .min(rest.saturating_sub(usize::from(NARROW_DESCRIPTION)))
        .max(VALUE_MIN.min(rest));
    let used = 2 + label_width + 2 + value_width + 2;
    let narrow = width.saturating_sub(used) < usize::from(NARROW_DESCRIPTION);
    // Tool tables have only two columns, even on a wide terminal.
    let (value_width, description_width) = if header.is_some() || narrow {
        (width.saturating_sub(2 + label_width + 2), 0)
    } else {
        (value_width, width - used)
    };
    let columns = Columns {
        label: label_width,
        value: value_width,
        description: description_width,
    };
    if let Some((label, value)) = header.filter(|_| area.height > 1) {
        let (line, _) = row_line(&Row::open(label, value, ""), false, &columns);
        line.dim().render(Rect { height: 1, ..area }, buf);
        area.y += 1;
        area.height -= 1;
    }
    layout.list = area;
    if rows.is_empty() {
        Line::from(empty.dim().italic()).render(Rect { height: 1, ..area }, buf);
        return;
    }
    let show_description = narrow && header.is_none() && area.height > NARROW_LINES + 1;
    let list_height = if show_description {
        area.height.saturating_sub(NARROW_LINES + 1)
    } else {
        area.height
    };
    layout.list.height = list_height;
    list.keep_visible(usize::from(list_height), rows);
    for (offset, (index, row)) in rows
        .iter()
        .enumerate()
        .skip(list.scroll)
        .take(usize::from(list_height))
        .enumerate()
    {
        let y = area.y + offset as u16;
        let selected = index == list.selected && row.selectable;
        let cell = Rect {
            y,
            height: 1,
            ..area
        };
        let (line, cursor) = if let Some(editor) = row
            .editor
            .filter(|_| area.width <= 4 + columns.label as u16)
        {
            let field = editor.field();
            field.line("", field.display(true), area.width)
        } else {
            row_line(row, selected, &columns)
        };
        line.render(cell, buf);
        if let Some(cursor) = cursor {
            layout.cursor = Some(((area.x + cursor).min(area.right() - 1), y));
        }
        if row.selectable && row.style != RowStyle::Disabled {
            layout.rows.push((y, index));
        }
    }
    if show_description {
        let description = rows
            .get(list.selected)
            .filter(|row| row.selectable)
            .map_or("", |row| row.description.as_str());
        let below = Rect {
            y: area.y + list_height + 1,
            height: NARROW_LINES,
            ..area
        };
        Paragraph::new(description.to_string().dim())
            .wrap(Wrap { trim: true })
            .render(below, buf);
    }
}

struct Columns {
    label: usize,
    value: usize,
    /// None under a narrow width.
    description: usize,
}

/// A row's line, and the column of its editor's cursor.
fn row_line(row: &Row, selected: bool, columns: &Columns) -> (Line<'static>, Option<u16>) {
    if row.style == RowStyle::Heading {
        return (Line::from(row.label.clone().dim().bold()), None);
    }
    let marker = if selected { "› " } else { "  " };
    let label = pad(&truncate_to_width(&row.label, columns.label), columns.label);
    let mut spans = vec![Span::raw(marker), Span::raw(label), Span::raw("  ")];
    let mut cursor = None;
    if let Some(editor) = row.editor {
        let width = columns.value
            + if columns.description > 0 {
                2 + columns.description
            } else {
                0
            };
        let field = editor.field();
        let (line, column) = field.line("", field.display(true), width as u16);
        cursor = column.map(|column| (2 + columns.label + 2) as u16 + column);
        spans.extend(line.spans);
        return (Line::from(spans), cursor);
    }
    let source = row.source.as_ref().map(|source| format!(" · {source}"));
    let source_width = source.as_ref().map_or(0, |source| source.width());
    let value = truncate_to_width(
        &row.value,
        columns.value.saturating_sub(source_width).max(1),
    );
    let value_width = value.width() + source_width;
    spans.push(Span::raw(value));
    if let Some(source) = source {
        spans.push(source.dim());
    }
    if columns.description > 0 {
        spans.push(Span::raw(
            " ".repeat(columns.value.saturating_sub(value_width) + 2),
        ));
        let description = truncate_to_width(&row.description, columns.description);
        spans.push(match row.style {
            RowStyle::Issue => description.yellow(),
            _ if selected => Span::raw(description),
            _ => description.dim(),
        });
    }
    let mut line = Line::from(spans);
    if selected {
        line = line.style(Style::new().fg(crate::style::accent_color()).bold());
    } else if row.style == RowStyle::Disabled {
        line = line.style(Style::new().dim());
    }
    (line, cursor)
}

fn pad(text: &str, width: usize) -> String {
    format!("{text}{}", " ".repeat(width.saturating_sub(text.width())))
}

/// The settings center's text of a value, for tests.
#[cfg(test)]
pub(super) fn tab_labels(catalog: &SettingsCatalog) -> Vec<&'static str> {
    tabs(catalog).into_iter().map(group_label).collect()
}
