//! `/statusline`'s page: the status line's items as a list, each turned on
//! or off, in order, with its place and its colour. The list is the
//! editor's own: a row shows the item in its colour, where the shared list
//! would paint the selected row one colour over it.
//!
//! Space toggles the highlighted item; Left and Right move it; `l` and `r`
//! put it on a row's left or right, `1` to `9` on that row, `p` round the
//! four corners; `o` cycles the overflow rule; `c` chooses its colour from
//! the palette or a typed value, and `0` gives it back the theme's. Enter
//! saves everything at once; Esc and Ctrl-C keep what the file has.

use std::cell::RefCell;

use hanafubuki_agent_settings_types::{AgentStatusLineOverflow, AgentStatusLinePlace};
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget};
use unicode_width::UnicodeWidthStr;

use super::items::{StatusLineItem, SurfaceItem};
use super::palette::{self, PaletteColor};
use super::{pieces_line, status_line, Appearance, AppearanceEvent};
use crate::app_event::{AppEvent, AppEventSender};
use crate::bottom_pane::{
    render_menu_surface, ActionButtons, BottomPaneView, CancellationEvent, FormEvent, FormItem,
    FormView, ListSelectionView, SelectionItem, SelectionViewParams,
};
use crate::footer_hint::{Footer, Hint};
use crate::render::highlight::foreground_for_scopes;
use crate::render::renderable::Renderable;

/// Whether the items take the theme's colours, as one more row of the list.
const COLORS_ID: &str = "use-theme-colors";
const COLOUR_FIELD: &str = "color";
const COLOUR_ACTION: &str = "choose-colour";

/// The colour an item has in the editor: the theme's, or what the palette
/// gives it, as the setting writes it.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Colour {
    Theme,
    Palette(String),
}

/// One row of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    id: String,
    description: String,
    enabled: bool,
    place: AgentStatusLinePlace,
    colour: Colour,
    /// An extension's field the catalog no longer offers.
    unavailable: bool,
}

/// What the editor is doing besides listing: choosing an item's colour.
enum Stage {
    List,
    Colour { list: Box<ListSelectionView> },
    ColourText { form: Box<FormView> },
}

pub(crate) struct StatusLineEditor {
    tx: AppEventSender,
    rows: Vec<Row>,
    colors: bool,
    overflow: AgentStatusLineOverflow,
    selected: usize,
    /// Where each list row was drawn, for the pointer.
    hits: RefCell<Vec<(Rect, usize)>>,
    buttons: ActionButtons,
    stage: Stage,
    complete: bool,
}

impl StatusLineEditor {
    pub(crate) fn new(appearance: &Appearance, tx: AppEventSender) -> Self {
        let fields = crate::commands::directory::status_fields();
        let mut rows: Vec<Row> = Vec::new();
        let push = |rows: &mut Vec<Row>, id: &str, enabled: bool, unavailable: bool| {
            rows.push(Row::new(appearance, &fields, id, enabled, unavailable));
        };
        for id in appearance.status_line_items() {
            let known = StatusLineItem::parse(id).is_some()
                || crate::commands::directory::status_field(id).is_some();
            push(&mut rows, id, true, !known);
        }
        for item in StatusLineItem::ALL {
            if !rows.iter().any(|row| row.id == item.id()) {
                push(&mut rows, item.id(), false, false);
            }
        }
        for (id, _) in &fields {
            if !rows.iter().any(|row| row.id == *id) {
                push(&mut rows, id, false, false);
            }
        }
        Self {
            tx,
            rows,
            colors: appearance.status_line_colors(),
            overflow: appearance.overflow_setting(),
            selected: 0,
            hits: RefCell::new(Vec::new()),
            buttons: Default::default(),
            stage: Stage::List,
            complete: false,
        }
    }

    fn selected_row(&self) -> Option<&Row> {
        self.rows.get(self.selected)
    }

    fn move_row(&mut self, down: bool) {
        let target = if down {
            self.selected + 1
        } else {
            match self.selected.checked_sub(1) {
                Some(target) => target,
                None => return,
            }
        };
        if target >= self.rows.len() {
            return;
        }
        self.rows.swap(self.selected, target);
        self.selected = target;
    }

    fn put(&mut self, place: AgentStatusLinePlace) {
        if let Some(row) = self.rows.get_mut(self.selected) {
            row.place = place;
        }
    }

    /// Starts choosing the highlighted item's colour.
    fn choose_colour(&mut self) {
        let Some(row) = self.selected_row() else {
            return;
        };
        self.stage = Stage::Colour {
            list: Box::new(colour_list(&self.tx, &row.id)),
        };
    }

    /// The colour chosen for the highlighted item, as the setting writes it.
    fn colour_chosen(&mut self, colour: String) {
        if let Some(row) = self.rows.get_mut(self.selected) {
            row.colour = Colour::Palette(colour);
        }
        self.stage = Stage::List;
    }

    /// The highlighted item goes back to the theme's colour.
    fn colour_reset(&mut self) {
        if let Some(row) = self.rows.get_mut(self.selected) {
            row.colour = Colour::Theme;
        }
    }

    fn save(&mut self) {
        let items: Vec<String> = self
            .rows
            .iter()
            .filter(|row| row.enabled && row.id != COLORS_ID)
            .map(|row| match row.place {
                AgentStatusLinePlace {
                    row: 1,
                    right: false,
                } => row.id.clone(),
                place => format!("{}:{}", row.id, place.value()),
            })
            .collect();
        let positions = self
            .rows
            .iter()
            .filter(|row| row.enabled)
            .map(|row| (row.id.clone(), row.place))
            .collect();
        let entries: Vec<String> = self
            .rows
            .iter()
            .filter_map(|row| match &row.colour {
                Colour::Theme => None,
                Colour::Palette(colour) => Some(format!("{}:{}", row.id, colour)),
            })
            .collect();
        self.tx
            .send(AppEvent::Appearance(AppearanceEvent::StatusLine {
                items: Some(items),
                colors: Some(self.colors),
                positions: Some(positions),
                overflow: Some(self.overflow),
                palette: Some(entries),
                save: true,
            }));
        self.complete = true;
    }

    fn handle_list_key(&mut self, key: KeyEvent) {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let last = self.rows.len().saturating_sub(1);
        match key.code {
            KeyCode::Up | KeyCode::Char('k') if !control => {
                self.selected = self.selected.saturating_sub(1)
            }
            KeyCode::Char('p') if control => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') if !control => {
                self.selected = (self.selected + 1).min(last)
            }
            KeyCode::Char('n') if control => self.selected = (self.selected + 1).min(last),
            KeyCode::Char(' ') => {
                if let Some(row) = self.rows.get_mut(self.selected) {
                    row.enabled = !row.enabled;
                }
            }
            KeyCode::Left | KeyCode::Right => self.move_row(key.code == KeyCode::Right),
            KeyCode::Char('l') | KeyCode::Char('r') => {
                let right = key.code == KeyCode::Char('r');
                let place = self.selected_row().map_or_default(|row| row.place);
                self.put(AgentStatusLinePlace { right, ..place });
            }
            KeyCode::Char(digit) if ('1'..='9').contains(&digit) => {
                let row = digit.to_digit(10).unwrap_or(1) as u8;
                let place = self.selected_row().map_or_default(|row| row.place);
                self.put(AgentStatusLinePlace { row, ..place });
            }
            KeyCode::Char('p') => {
                let place = self.selected_row().map_or_default(|row| row.place);
                self.put(match (place.right, place.row) {
                    (false, 1) => AgentStatusLinePlace {
                        row: 2,
                        right: false,
                    },
                    (false, _) => AgentStatusLinePlace {
                        row: 1,
                        right: true,
                    },
                    (true, 1) => AgentStatusLinePlace {
                        row: 2,
                        right: true,
                    },
                    (true, _) => AgentStatusLinePlace::default(),
                });
            }
            KeyCode::Char('o') => {
                self.overflow = match self.overflow {
                    AgentStatusLineOverflow::WrapAll => AgentStatusLineOverflow::WrapLeft,
                    AgentStatusLineOverflow::WrapLeft => AgentStatusLineOverflow::Truncate,
                    AgentStatusLineOverflow::Truncate => AgentStatusLineOverflow::WrapAll,
                };
            }
            KeyCode::Char('c') => self.choose_colour(),
            KeyCode::Char('0') => self.colour_reset(),
            KeyCode::Enter => self.save(),
            KeyCode::Esc => self.complete = true,
            _ => {}
        }
    }

    fn handle_colour_key(&mut self, key: KeyEvent) {
        let offered = palette::offered_colors().len();
        match &mut self.stage {
            Stage::Colour { list } => {
                list.handle_key_event(key);
                let selected = list.take_last_selected_index();
                match selected {
                    Some(index) => match palette::offered_colors().get(index) {
                        Some(colour) => self.colour_chosen(colour.clone()),
                        None if index == offered => {
                            let item = self
                                .selected_row()
                                .map(|row| row.id.clone())
                                .unwrap_or_default();
                            self.stage = Stage::ColourText {
                                form: Box::new(colour_form(&item)),
                            };
                        }
                        None => {}
                    },
                    None => {
                        if list.is_complete() {
                            self.stage = Stage::List;
                        }
                    }
                }
            }
            Stage::ColourText { form } => match form.handle_key(key) {
                FormEvent::Cancel => self.stage = Stage::List,
                FormEvent::Action(_) => {
                    let colour = form.text(COLOUR_FIELD).trim().to_ascii_lowercase();
                    if colour.is_empty() {
                        form.set_error(COLOUR_FIELD, "Enter the colour.");
                    } else if palette::parse_color(&colour).is_none() {
                        form.set_error(
                            COLOUR_FIELD,
                            "A colour is an ANSI name, `#rrggbb`, or `@scope`.",
                        );
                    } else {
                        self.colour_chosen(colour);
                    }
                }
                FormEvent::None => {}
            },
            Stage::List => {}
        }
    }

    /// The list as drawn: the title, its subtitle, a gap, then each row with
    /// the marker, the item in its colour, its place and what it shows, and
    /// last the colours switch.
    fn lines(&self) -> Vec<Line<'static>> {
        let mut lines = vec![
            Line::from("Configure Status Line".bold()),
            Line::from(
                "The items under the composer, in order; where each sits; its colour.".dim(),
            ),
            Line::default(),
        ];
        let name_width = self
            .rows
            .iter()
            .map(|row| row.id.width())
            .max()
            .unwrap_or(0)
            .max(COLORS_ID.len());
        for (index, row) in self.rows.iter().enumerate() {
            let cursor = if index == self.selected { '›' } else { ' ' };
            let marker = if row.enabled { 'x' } else { ' ' };
            let colour = row
                .colour()
                .map_or_else(Style::default, |color| Style::default().fg(color));
            let mut spans = vec![
                Span::raw(format!("{cursor} [{marker}] ")),
                Span::styled(format!("{:<name_width$}", row.id), colour),
                Span::raw("  "),
                Span::styled(row.place.value(), Style::default().dim()),
                Span::raw("  "),
                Span::styled(
                    row.description.clone(),
                    if row.unavailable {
                        Style::default().dim()
                    } else {
                        Style::default()
                    },
                ),
            ];
            if index == self.selected {
                spans
                    .iter_mut()
                    .for_each(|span| span.style = span.style.bold());
            }
            lines.push(Line::from(spans));
        }
        lines.push(Line::from(format!(
            "  [{}] {:<name_width$}          The theme's colours, else dimmed",
            if self.colors { "x" } else { " " },
            COLORS_ID
        )));
        lines
    }

    /// The preview under the list: the rows as the footer lays them out,
    /// each item with a sample of its value.
    fn preview(&self, width: u16) -> Vec<Line<'static>> {
        let palette: std::collections::BTreeMap<String, PaletteColor> = self
            .rows
            .iter()
            .filter_map(|row| match &row.colour {
                Colour::Theme => None,
                Colour::Palette(colour) => Some((row.id.clone(), palette::parse_color(colour)?)),
            })
            .collect();
        let shown: Vec<&Row> = self
            .rows
            .iter()
            .filter(|row| row.enabled && row.id != COLORS_ID)
            .collect();
        let highest = shown.iter().map(|row| row.place.row).max().unwrap_or(1);
        let mut lines: Vec<Line<'static>> = Vec::new();
        for row in 1..=highest {
            let at = |right: bool| -> Vec<_> {
                let here: Vec<&str> = shown
                    .iter()
                    .filter(|item| item.place.row == row && item.place.right == right)
                    .map(|item| item.id.as_str())
                    .collect();
                status_line(
                    &here,
                    self.colors,
                    &|id| palette.get(id).and_then(PaletteColor::resolve),
                    |item| Some(item.sample().to_string()),
                )
                .unwrap_or_default()
            };
            let left = pieces_line(&at(false));
            let right = pieces_line(&at(true));
            let mut line = left;
            if !right.spans.is_empty() {
                let used = line.width() + right.width();
                if used + 2 <= usize::from(width) {
                    line.push_span(" ".repeat(usize::from(width) - used));
                    line.spans.extend(right.spans);
                } else {
                    lines.push(line);
                    line = right;
                }
            }
            lines.push(line);
        }
        lines
    }

    fn controls(&self, width: u16) -> Footer<KeyCode> {
        let hints = vec![
            Hint::key("space", "toggle", Some(KeyCode::Char(' ')), 6),
            Hint::key("←", "earlier", Some(KeyCode::Left), 3),
            Hint::key("→", "later", Some(KeyCode::Right), 3),
            Hint::key("c", "colour", Some(KeyCode::Char('c')), 5),
            Hint::key("l/r", "side", None, 4),
            Hint::key("1-9", "row", None, 4),
            Hint::key("p", "around", None, 3),
            Hint::key("o", "overflow", None, 3),
            Hint::key("enter", "save", Some(KeyCode::Enter), 7),
            Hint::key("esc", "cancel", Some(KeyCode::Esc), 9),
        ];
        Footer::fit_keys(
            hints.into_iter().map(Hint::grouped).collect(),
            width.saturating_sub(2),
            u16::MAX,
        )
    }
}

impl Row {
    fn new(
        appearance: &Appearance,
        fields: &[(String, String)],
        id: &str,
        enabled: bool,
        unavailable: bool,
    ) -> Self {
        let place = appearance
            .place_label(id)
            .as_deref()
            .and_then(AgentStatusLinePlace::parse)
            .unwrap_or_default();
        let colour = appearance
            .palette_entries()
            .iter()
            .find_map(|entry| {
                entry
                    .rsplit_once(':')
                    .filter(|(item, _)| *item == id)
                    .map(|(_, colour)| Colour::Palette(colour.to_string()))
            })
            .unwrap_or(Colour::Theme);
        let description = StatusLineItem::parse(id)
            .map(|item| item.description().to_string())
            .unwrap_or_else(|| {
                fields
                    .iter()
                    .find(|(field, _)| field == id)
                    .map_or_else(|| "Extension field".to_string(), |(_, title)| title.clone())
            });
        Self {
            id: id.to_string(),
            description,
            enabled,
            place,
            colour,
            unavailable,
        }
    }

    /// The item's colour as drawn: the palette's, resolved; the theme's
    /// accent otherwise.
    fn colour(&self) -> Option<ratatui::style::Color> {
        match &self.colour {
            Colour::Theme => StatusLineItem::parse(&self.id)
                .and_then(|item| foreground_for_scopes(item.accent().0)),
            Colour::Palette(value) => match palette::parse_color(value)? {
                PaletteColor::Fixed(color) => Some(color),
                PaletteColor::Scope(scope) => foreground_for_scopes(&[&scope]),
            },
        }
    }
}

fn colour_list(tx: &AppEventSender, item: &str) -> ListSelectionView {
    let items = palette::offered_colors()
        .into_iter()
        .map(|name| SelectionItem {
            name,
            description: None,
            ..Default::default()
        })
        .chain(std::iter::once(SelectionItem {
            name: "Type a colour…".to_string(),
            description: Some("`#rrggbb`, a name, or `@scope`".to_string()),
            ..Default::default()
        }))
        .collect();
    ListSelectionView::new(
        SelectionViewParams {
            title: Some("Status line colour".to_string()),
            subtitle: Some(format!(
                "Which colour for {item}? A name is fixed; @scope follows the theme."
            )),
            items,
            is_searchable: true,
            ..Default::default()
        },
        tx.clone(),
    )
}

fn colour_form(item: &str) -> FormView {
    FormView::new(
        "Status line colour",
        vec![
            FormItem::text(COLOUR_FIELD, "Colour", "").placeholder("#ff8800"),
            FormItem::action(COLOUR_ACTION, "Colour this item"),
        ],
    )
    .with_subtitle(format!(
        "The colour for {item}: an ANSI name, `#rrggbb`, or a theme scope as `@entity.name.type`."
    ))
}

impl BottomPaneView for StatusLineEditor {
    fn hover_targets(&self, out: &mut Vec<Rect>) {
        out.extend(self.hits.borrow().iter().map(|(rect, _)| *rect));
        self.buttons.hover_targets(out);
    }

    fn pointer_key(&mut self, mouse: ratatui::crossterm::event::MouseEvent) -> Option<KeyCode> {
        self.buttons.key(mouse).or_else(|| {
            crate::interaction::target_at(&self.hits.borrow(), (mouse.column, mouse.row).into())
                .map(|index| {
                    self.selected = *index;
                    KeyCode::Char(' ')
                })
        })
    }

    fn handle_key_event(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        self.buttons.cancel();
        if matches!(self.stage, Stage::List) {
            self.handle_list_key(key);
        } else {
            self.handle_colour_key(key);
        }
    }

    fn is_complete(&self) -> bool {
        self.complete
    }

    fn on_ctrl_c(&mut self) -> CancellationEvent {
        self.complete = true;
        CancellationEvent::Handled
    }

    fn command(&self) -> Option<&str> {
        Some("statusline")
    }
}

impl Renderable for StatusLineEditor {
    fn desired_height(&self, width: u16) -> u16 {
        match &self.stage {
            Stage::List => {
                2 + self.lines().len() as u16
                    + 1
                    + self.preview(width).len() as u16
                    + self.controls(width).height()
            }
            Stage::Colour { list } => list.desired_height(width),
            Stage::ColourText { form } => form.desired_height(width),
        }
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        self.hits.borrow_mut().clear();
        match &self.stage {
            Stage::Colour { list } => list.render(render_menu_surface(area, buf), buf),
            Stage::ColourText { form } => form.render(render_menu_surface(area, buf), buf),
            Stage::List => {
                let controls = self.controls(area.width);
                let area = self.buttons.render(area, buf, 2, controls);
                let content = render_menu_surface(area, buf);
                if content.is_empty() {
                    return;
                }
                let preview = self.preview(content.width.saturating_sub(2));
                let [body, preview_area] = Layout::vertical([
                    Constraint::Fill(1),
                    Constraint::Length(preview.len() as u16),
                ])
                .areas(content);
                let lines = self.lines();
                for (index, line) in lines.iter().enumerate() {
                    let y = body.y + index as u16;
                    if y >= body.bottom() {
                        break;
                    }
                    let row = Rect {
                        x: body.x,
                        y,
                        width: body.width,
                        height: 1,
                    };
                    Widget::render(line, row, buf);
                    // The list's rows come after the title, subtitle and gap.
                    if index >= 3 && index - 3 < self.rows.len() {
                        self.hits.borrow_mut().push((row, index - 3));
                    }
                }
                Paragraph::new(preview).render(
                    Rect {
                        x: preview_area.x + 2,
                        width: preview_area.width.saturating_sub(2),
                        ..preview_area
                    },
                    buf,
                );
            }
        }
    }
}
